//! Predict owner-only inventory changes against the negotiated content.
use crate::session::SessionResources;
use bevy::{
    ecs::system::SystemParam, input::mouse::AccumulatedMouseScroll, prelude::*,
};
use typed_builder::TypedBuilder;
use voxelith_core::{
    Content, GameMode, Inventory, InventoryAction, ItemContext,
};
use voxelith_protocol::{InventoryRequest, InventorySnapshot};

use crate::{ClientSet, ClientState};

/// Keep the full negotiated item and recipe tables available to gameplay and the UI.
#[derive(Resource)]
pub struct ClientContent(pub Content);

/// Keep requests in send order until the server acknowledges them, including rejections.
#[derive(Resource, TypedBuilder)]
pub struct ClientInventory {
    #[builder(default)]
    pub inventory: Inventory,
    pub mode: GameMode,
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
                    // The open screen owns wheel input for the creative block list.
                    ClientInventory::hotkeys
                        .run_if(not(crate::InventoryScreen::is_open))
                        .in_set(ClientSet::Input),
                )
                    .run_if(in_state(ClientState::Playing)),
            );
    }
}

/// Bundle the negotiated context with the prediction and request endpoints.
#[derive(SystemParam)]
pub(crate) struct Actions<'w> {
    content: Res<'w, ClientContent>,
    pub(crate) player: ResMut<'w, ClientInventory>,
    requests: MessageWriter<'w, InventoryRequest>,
}

impl Actions<'_> {
    /// Route keyboard and pointer actions through the same ordered predictions.
    pub(crate) fn send(&mut self, action: InventoryAction) {
        self.requests
            .write(self.player.act(action, &self.content.0));
    }
}

impl ClientInventory {
    const KEYS: [KeyCode; 10] = [
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
        KeyCode::Digit5,
        KeyCode::Digit6,
        KeyCode::Digit7,
        KeyCode::Digit8,
        KeyCode::Digit9,
        KeyCode::Digit0,
    ];

    /// Resolve crafting and prediction against the last authoritative game mode.
    pub(crate) fn context<'a>(&self, content: &'a Content) -> ItemContext<'a> {
        ItemContext {
            content,
            mode: self.mode,
        }
    }

    /// Queue even locally rejected clicks because a newer snapshot may make them valid.
    fn act(
        &mut self,
        action: InventoryAction,
        content: &Content,
    ) -> InventoryRequest {
        let _ = self.inventory.apply(&action, &self.context(content));
        self.seq = self.seq.wrapping_add(1);
        let request = InventoryRequest {
            seq: self.seq,
            action,
        };
        self.pending.push(request);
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
            player.pending.retain(|request| {
                (1..=i32::MAX as u32)
                    .contains(&request.seq.wrapping_sub(snapshot.ack))
            });
            // Server snapshots own all side effects, including drops and placement costs.
            let ctx = player.context(&content.0);
            for request in &player.pending {
                let _ = player.inventory.apply(&request.action, &ctx);
            }
        }
    }

    /// Select before dropping so simultaneous inputs use the same slot on both peers.
    pub(crate) fn hotkeys(
        keys: Res<'_, ButtonInput<KeyCode>>,
        scroll: Res<'_, AccumulatedMouseScroll>,
        mut actions: Actions<'_>,
    ) {
        let current = usize::from(actions.player.inventory.selected);
        let count = actions.player.inventory.hotbar.len();
        let selected = Self::KEYS
            .iter()
            .position(|key| keys.just_pressed(*key))
            .or_else(|| {
                if scroll.delta.y > 0. {
                    Some((current + count - 1) % count)
                } else if scroll.delta.y < 0. {
                    Some((current + 1) % count)
                } else {
                    None
                }
            });
        if let Some(index) = selected {
            actions.send(InventoryAction::Select(index as u8));
        }
        if keys.just_pressed(KeyCode::KeyQ) {
            let all =
                keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
            actions.send(InventoryAction::Drop { all });
        }
    }
}
