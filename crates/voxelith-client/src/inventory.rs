//! Predict owner-only inventory changes against the negotiated content.
use crate::session::SessionResources;
use bevy::{ecs::system::SystemParam, prelude::*};
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockPos, ContainerMenu, Content, GameMode, HeldSlot, Inventory,
    InventoryAction, ItemContext, ItemStack, SlotRef,
};
use voxelith_protocol::{ChestView, InventoryRequest, InventorySnapshot};

use crate::{
    ClientSet, ClientState,
    input::{Action, Fact, Input},
    interaction::ActiveUse,
};

/// Keep the full negotiated item and recipe tables available to gameplay and the UI.
#[derive(Resource)]
pub struct ClientContent(pub Content);

/// Keep requests in send order until the server acknowledges them, including rejections.
#[derive(Resource, TypedBuilder)]
pub struct ClientInventory {
    #[builder(default)]
    pub inventory: Inventory,
    pub mode: GameMode,
    /// The chest the server opened for this player, cleared by a predicted close.
    #[builder(default)]
    pub(crate) chest: Option<ChestView>,
    #[builder(default)]
    pending: Vec<InventoryRequest>,
    #[builder(default)]
    seq: u32,
    #[builder(default)]
    ack: u32,
    #[builder(default)]
    revision: u32,
}

pub(crate) struct ClientInventoryPlugin;

impl Plugin for ClientInventoryPlugin {
    /// Correct predictions before this frame's input and update slots afterwards.
    fn build(&self, app: &mut App) {
        app.session_cleanup::<ClientContent>()
            .session_cleanup::<ClientInventory>()
            .add_systems(
                Update,
                (
                    ClientInventory::reconcile.in_set(ClientSet::Mirror),
                    ClientInventory::hotkeys.in_set(ClientSet::Input),
                )
                    .run_if(in_state(ClientState::Playing)),
            );
    }
}

/// Bundle the negotiated context with the prediction and request endpoints.
#[derive(SystemParam)]
pub(crate) struct Actions<'w> {
    pub(crate) content: Res<'w, ClientContent>,
    pub(crate) player: ResMut<'w, ClientInventory>,
    requests: MessageWriter<'w, InventoryRequest>,
    // Headless inventory clients need no world pointer or ongoing hold.
    active: Option<ActiveUse<'w>>,
}

impl Actions<'_> {
    /// Route keyboard and pointer actions through the same ordered predictions.
    pub(crate) fn send(&mut self, action: InventoryAction) {
        self.requests
            .write(self.player.act(action, &self.content.0));
        // Do not let a later prediction in the same frame undo a cancellation.
        if let Some(active) = &mut self.active {
            active.check_hand(&self.player.inventory);
        }
    }

    /// Select a hotbar slot unless it already is.
    fn select(&mut self, index: usize) {
        if index != usize::from(self.player.inventory.selected) {
            self.send(InventoryAction::Select(index as u8));
        }
    }
}

impl ClientInventory {
    /// Resolve crafting and prediction against the last authoritative game mode.
    pub(crate) fn context<'a>(&self, content: &'a Content) -> ItemContext<'a> {
        ItemContext {
            content,
            mode: self.mode,
        }
    }

    /// Read a cell from the current prediction, including the recipe preview.
    pub(crate) fn stack(
        &self,
        slot: SlotRef,
        content: &Content,
    ) -> Option<ItemStack> {
        let Inventory {
            hotbar,
            backpack,
            craft,
            ..
        } = &self.inventory;
        match slot {
            SlotRef::Hotbar(i) => *hotbar.get(usize::from(i))?,
            // The snapshot includes the equipped slot even on chest screens.
            SlotRef::Offhand => self.inventory.offhand,
            SlotRef::Backpack(i) => *backpack.get(usize::from(i))?,
            SlotRef::Craft(i) => *craft.get(usize::from(i))?,
            SlotRef::Chest(i) => {
                *self.chest.as_ref()?.slots.0.get(usize::from(i))?
            },
            SlotRef::CraftOutput => {
                self.inventory.craft_output(&self.context(content))
            },
        }
    }

    /// Name the chest on the screen, which every request carries.
    pub(crate) fn viewed(&self) -> Option<BlockPos> {
        self.chest.map(|chest| chest.pos)
    }

    /// A hold samples its stack before the server applies this tick's inventory edits.
    pub(crate) fn awaiting_stack(&self, hand: HeldSlot) -> bool {
        self.pending.iter().any(|request| match request.action {
            InventoryAction::Swap { slot, with } => {
                with == hand || slot == SlotRef::from(hand)
            },
            // The server checks an active hold after every selection, including intermediate ones.
            InventoryAction::Select(_) => matches!(hand, HeldSlot::Hotbar(_)),
            // Opening a chest or dropping cannot equip a replacement.
            InventoryAction::OpenChest(_) | InventoryAction::Drop { .. } => {
                false
            },
            // Menu transfers and returning the cursor on close can populate a hand.
            _ => true,
        })
    }

    /// Run one action on the inventory and the open chest together.
    fn predict(&mut self, action: &InventoryAction, content: &Content) {
        let ctx = self.context(content);
        // The server owns side effects, and its snapshot corrects local rejections.
        let _ = ContainerMenu {
            inventory: &mut self.inventory,
            chest: self.chest.as_mut().map(|chest| &mut chest.slots),
            ctx: &ctx,
        }
        .apply(action);
        if *action == InventoryAction::Close {
            self.chest = None;
        }
    }

    /// Show the result of an action that has not been sent yet.
    pub(crate) fn predicted(
        &self,
        action: &InventoryAction,
        content: &Content,
    ) -> Self {
        let mut copy = Self::builder()
            .inventory(self.inventory.clone())
            .mode(self.mode)
            .chest(self.chest)
            .build();
        copy.predict(action, content);
        copy
    }

    /// Queue even locally rejected clicks because a newer snapshot may make them valid.
    pub(crate) fn act(
        &mut self,
        action: InventoryAction,
        content: &Content,
    ) -> InventoryRequest {
        let chest = self.viewed();
        self.predict(&action, content);
        self.seq = self.seq.wrapping_add(1);
        let request = InventoryRequest {
            seq: self.seq,
            action,
            chest,
        };
        self.pending.push(request.clone());
        request
    }

    /// Charge the same hand as the placement request, leaving creative stacks intact.
    pub fn predict_place(&mut self, slot: HeldSlot, content: &Content) -> bool {
        // Selection can change independently of the placement channel.
        if !self.inventory.held(slot).is_some_and(|stack| {
            stack.count > 0
                && content
                    .items
                    .def(stack.item)
                    .is_some_and(|def| def.block.is_some())
        }) {
            return false;
        }
        self.mode == GameMode::Creative
            || self.inventory.take_held(slot).is_some()
    }

    /// Accept equal revisions for rejections without rolling back acknowledged requests.
    fn reconcile(
        mut player: ResMut<'_, Self>,
        content: Res<'_, ClientContent>,
        mut snapshots: MessageReader<'_, '_, InventorySnapshot>,
        mut active: Option<ActiveUse<'_>>,
    ) {
        for snapshot in snapshots.read() {
            // Both serial numbers wrap. An older reply must not revive a rejected prediction.
            if snapshot.revision.wrapping_sub(player.revision) > i32::MAX as u32
                || snapshot.ack.wrapping_sub(player.ack) > i32::MAX as u32
            {
                continue;
            }
            let player = &mut *player;
            player.ack = snapshot.ack;
            player.revision = snapshot.revision;
            player.inventory.clone_from(&snapshot.inventory);
            player.mode = snapshot.mode;
            player.chest = snapshot.chest;
            player.pending.retain(|request| {
                (1..=i32::MAX as u32)
                    .contains(&request.seq.wrapping_sub(snapshot.ack))
            });
            // Replay unanswered requests on top of the authoritative state.
            let pending = std::mem::take(&mut player.pending);
            for request in &pending {
                // The server rejects a click that was aimed at another screen.
                if !request.action.uses_container()
                    || request.chest == player.viewed()
                {
                    player.predict(&request.action, &content.0);
                }
            }
            player.pending = pending;
            // Check each corrected prediction, not the pre-replay snapshot or just
            // the last reply in a frame. A later refill cannot restart a stopped bite.
            if let Some(active) = &mut active {
                active.check_hand(&player.inventory);
            }
        }
    }

    /// Turn world actions into requests, in the order they were pressed.
    pub(crate) fn hotkeys(input: Res<'_, Input>, mut actions: Actions<'_>) {
        // An open screen applies the same actions to its own cells.
        if !input.facts.has(Fact::World) {
            return;
        }
        let count = actions.player.inventory.hotbar.len();
        let mut selected = usize::from(actions.player.inventory.selected);
        for (action, notches) in input.started() {
            let notches = usize::from(notches) % count;
            match action {
                Action::Hotbar(index) => selected = usize::from(index),
                Action::HotbarPrevious => {
                    selected = (selected + count - notches) % count;
                },
                Action::HotbarNext => selected = (selected + notches) % count,
                Action::SwapOffhand
                    if actions.player.inventory.cursor.is_none() =>
                {
                    // Resolve earlier digit and wheel events before swapping the named cell.
                    actions.select(selected);
                    actions.send(InventoryAction::Swap {
                        slot: SlotRef::Hotbar(selected as u8),
                        with: HeldSlot::Offhand,
                    });
                },
                Action::Drop | Action::DropStack => {
                    // Both peers must throw from the slot chosen before.
                    actions.select(selected);
                    let all = action == Action::DropStack;
                    actions.send(InventoryAction::Drop { all });
                },
                _ => {},
            }
            // Changing away and back before the final selection still ends a main-hand hold.
            if let Some(active) = &mut actions.active {
                active.check_selection(selected as u8);
            }
        }
        actions.select(selected);
    }
}
