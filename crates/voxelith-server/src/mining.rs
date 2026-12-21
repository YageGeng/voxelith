//! Server-timed mining. Clients supply a target but never the time or reward.
use std::time::Duration;

use bevy::{ecs::entity::EntityHashMap, prelude::*};
use bevy_replicon::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::{BlockId, BlockPos, GameMode, ItemId};
use voxelith_protocol::MiningTarget;

use crate::{Edits, PlayerInventory, session::Session, terrain::TerrainWriter};

/// Bind progress to the original block, slot and tool, independently of stack count.
#[derive(Component, TypedBuilder)]
pub(crate) struct Mining {
    pos: BlockPos,
    block: BlockId,
    #[builder(default)]
    elapsed: Duration,
    required: f32,
    selected: u8,
    #[builder(default)]
    held: Option<(ItemId, Option<u16>)>,
}

impl PlayerInventory {
    /// A pickup changes the count without changing the tool used for mining.
    fn held(&self) -> Option<(ItemId, Option<u16>)> {
        self.inventory
            .selected_stack()
            .map(|stack| (stack.item, stack.durability))
    }
}

impl Mining {
    /// Collapse a tick's targets before validating even an instant break.
    pub(crate) fn receive(
        mut commands: Commands<'_, '_>,
        edits: Edits<'_, '_>,
        sessions: Query<'_, '_, &Session>,
        players: Query<'_, '_, &PlayerInventory>,
        mut targets: MessageReader<'_, '_, FromClient<MiningTarget>>,
        mut latest: Local<'_, EntityHashMap<Option<BlockPos>>>,
    ) {
        for target in targets.read() {
            if let ClientId::Client(client) = target.client_id
                && let Ok(session) = sessions.get(client)
            {
                latest.insert(session.player, target.message.0);
            }
        }
        for (id, pos) in latest.drain() {
            let Ok(player) = players.get(id) else {
                continue;
            };
            // Invalid retargets also cancel progress on the previous block.
            let mut entity = commands.entity(id);
            entity.remove::<Self>();
            let Some(pos) = pos else {
                continue;
            };
            let Ok(block) = edits.target(id, pos) else {
                continue;
            };
            let Some(def) = edits.content().blocks.def(block) else {
                continue;
            };
            if block == BlockId::AIR || def.fluid {
                continue;
            }
            let held = player.held();
            let tool =
                held.and_then(|(item, _)| edits.content().items.def(item));
            if let Some(required) = def.mining_seconds(tool, player.mode) {
                entity.insert(
                    Self::builder()
                        .pos(pos)
                        .block(block)
                        .required(required)
                        .selected(player.inventory.selected)
                        .held(held)
                        .build(),
                );
            }
        }
    }

    /// Revalidate against live terrain and held items before advancing or paying out.
    pub(crate) fn tick(
        mut commands: Commands<'_, '_>,
        time: Res<'_, Time<Fixed>>,
        mut edits: Edits<'_, '_>,
        mut players: Query<'_, '_, (Entity, &mut Self, &mut PlayerInventory)>,
    ) {
        for (id, mut mining, mut player) in &mut players {
            if edits.target(id, mining.pos) != Ok(mining.block)
                || mining.selected != player.inventory.selected
                || mining.held != player.held()
            {
                commands.entity(id).remove::<Self>();
                continue;
            }
            // Accumulate exact fixed durations and round only once for the content comparison.
            mining.elapsed += time.delta();
            if mining.elapsed.as_secs_f32() < mining.required {
                continue;
            }
            commands.entity(id).remove::<Self>();
            let blocks = &edits.content().blocks;
            if blocks.def(mining.block).is_some_and(|def| def.container) {
                tracing::debug!("{id} broke the chest at {:?}", mining.pos);
            }
            edits.apply(mining.pos, None);
            mining.complete(&mut edits.terrain, &mut player);
        }
    }

    /// Use the shared terrain drop table, charging only matching survival tools.
    fn complete(
        &self,
        terrain: &mut TerrainWriter<'_, '_>,
        player: &mut PlayerInventory,
    ) {
        if player.mode != GameMode::Survival {
            return;
        }
        let content = &terrain.registry.0;
        let def = content
            .blocks
            .def(self.block)
            .expect("validated mining target");
        terrain.drops.spill(self.pos, def, true);
        // A world drop alone does not change private inventory state.
        let held = self.held.and_then(|(item, _)| content.items.def(item));
        if def.wears(held) {
            player.inventory.damage_selected();
            player.changed();
        }
    }
}
