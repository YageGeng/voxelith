//! Predict owner-only inventory changes against the negotiated content.
use crate::session::SessionResources;
use bevy::{ecs::system::SystemParam, prelude::*};
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockPos, ContainerMenu, Content, GameMode, Inventory, InventoryAction,
    ItemContext, ItemStack, SlotRef,
};
use voxelith_protocol::{ChestView, InventoryRequest, InventorySnapshot};

use crate::{
    ClientSet, ClientState,
    input::{Action, Fact, Input},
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
}

impl Actions<'_> {
    /// Route keyboard and pointer actions through the same ordered predictions.
    pub(crate) fn send(&mut self, action: InventoryAction) {
        self.requests
            .write(self.player.act(action, &self.content.0));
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

    /// Return the exact slot charged for this placement on its separate protocol channel.
    pub fn predict_place(&mut self, content: &Content) -> Option<u8> {
        let slot = self.inventory.selected;
        let stack = self.inventory.selected_stack()?;
        content.items.def(stack.item)?.block?;
        self.inventory
            .consume_selected(&self.context(content))
            .then_some(slot)
    }

    /// Accept equal revisions for rejections without rolling back acknowledged requests.
    fn reconcile(
        mut player: ResMut<'_, Self>,
        content: Res<'_, ClientContent>,
        mut snapshots: MessageReader<'_, '_, InventorySnapshot>,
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
                Action::Drop | Action::DropStack => {
                    // Both peers must throw from the slot chosen before.
                    actions.select(selected);
                    let all = action == Action::DropStack;
                    actions.send(InventoryAction::Drop { all });
                },
                _ => {},
            }
        }
        actions.select(selected);
    }
}
