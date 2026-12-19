//! Server-timed mining. Clients supply a target but never the time or reward.
use std::time::Duration;

use bevy::{
    ecs::{entity::EntityHashMap, system::SystemParam},
    math::DVec3,
    prelude::*,
};
use bevy_replicon::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::{BlockId, BlockPos, GameMode, ItemId};
use voxelith_protocol::MiningTarget;

use crate::{
    DropSpawn, Edits, PlayerInventory, session::Session, world::Registry,
};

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
        mut effects: MiningEffects<'_, '_>,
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
            edits.apply(mining.pos, None);
            effects.complete(&mining, &mut player);
        }
    }
}

/// Resolve rewards and wear from the same authoritative content.
#[derive(SystemParam)]
pub(crate) struct MiningEffects<'w, 's> {
    registry: Res<'w, Registry>,
    drops: MessageWriter<'w, DropSpawn>,
    rng: Local<'s, fastrand::Rng>,
}

impl MiningEffects<'_, '_> {
    const BLOCK_CENTER: DVec3 = DVec3::splat(0.5);
    const HALF_SPREAD: f32 = 0.5;

    /// Roll each entry independently and charge only a matching survival tool.
    fn complete(&mut self, mining: &Mining, player: &mut PlayerInventory) {
        if player.mode != GameMode::Survival {
            return;
        }
        let content = &self.registry.0;
        let def = content
            .blocks
            .def(mining.block)
            .expect("validated mining target");
        let center = mining.pos.0.as_dvec3() + Self::BLOCK_CENTER;
        for entry in &def.drops {
            if let Some(stack) = entry.roll(&mut self.rng) {
                let velocity = Vec3::new(
                    self.rng.f32() - Self::HALF_SPREAD,
                    1. + self.rng.f32(),
                    self.rng.f32() - Self::HALF_SPREAD,
                );
                self.drops.write(
                    DropSpawn::builder()
                        .pos(center)
                        .stack(stack)
                        .velocity(velocity)
                        .build(),
                );
            }
        }
        // A world drop alone does not change private inventory state.
        let held = mining.held.and_then(|(item, _)| content.items.def(item));
        if def.wears(held) {
            player.inventory.damage_selected();
            player.changed();
        }
    }
}
