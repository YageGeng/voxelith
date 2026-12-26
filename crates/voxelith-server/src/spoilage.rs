//! Age food by whole game hours in bags, on racks, in chests and on the ground.
use bevy::{math::DVec3, platform::collections::HashSet, prelude::*};
use typed_builder::TypedBuilder;
use voxelith_climate::GameTime;
use voxelith_core::{
    BlockPos, Chunk, ChunkPos, Content, FireState, FoodDef, ItemStack,
};
use voxelith_protocol::{DroppedItem, ItemPosition, PlayerPose};
use voxelith_worldgen::EnvironmentModel;

use crate::{
    ChunkMap, PlayerInventory, WorldClock, environment::Environment,
    fire::Fires, world::Registry,
};

/// Track live decay independently of the asynchronous overlay scheduler.
#[derive(Resource)]
pub(crate) struct SpoilageHour(pub i64);

/// Apply the current weather to one interval of live or suspended game time.
#[derive(TypedBuilder)]
pub(crate) struct Spoilage<'a> {
    model: &'a EnvironmentModel,
    content: &'a Content,
    time: GameTime,
    start: i64,
}

impl<'a> Spoilage<'a> {
    /// Cover the hours since an earlier one. A clock that was set back spoils nothing.
    pub(crate) fn since(
        hour: i64,
        time: GameTime,
        environment: &'a Environment,
        content: &'a Content,
    ) -> Option<Self> {
        (time.whole_hours() > hour).then(|| {
            Self::builder()
                .model(&environment.simulation.model)
                .content(content)
                .time(time)
                .start(hour)
                .build()
        })
    }

    /// Age the food of one owner and report whether any stack changed.
    ///
    /// The factor slows or speeds up the weather, as some containers do.
    pub(crate) fn age<'s>(
        &self,
        pos: DVec3,
        factor: f32,
        stacks: impl IntoIterator<Item = &'s mut ItemStack>,
    ) -> bool {
        // Only an owner of food needs the temperature.
        let mut minutes = None;
        let mut changed = false;
        for stack in stacks {
            if stack.spoil.is_none() {
                continue;
            }
            let minutes = *minutes.get_or_insert_with(|| {
                let cell = BlockPos(pos.floor().as_ivec3());
                let temperature = self.model.temperature(cell, self.time);
                let hours = self.start..self.time.whole_hours();
                FoodDef::minutes(hours, temperature, factor)
            });
            changed |= stack.age(minutes, self.content);
        }
        changed
    }

    /// Age what is over a fire, where a meal that has gone bad leaves an empty pot.
    pub(crate) fn fire(&self, pos: BlockPos, fire: &mut FireState) -> bool {
        let changed = self.age(pos.0.as_dvec3(), 1., fire.food_mut());
        if changed {
            fire.settle_pot(self.content);
        }
        changed
    }

    /// Age what the containers of one chunk store, and report each one with changes.
    fn containers(
        &self,
        pos: ChunkPos,
        chunk: &mut Chunk,
        mut spoiled: impl FnMut(BlockPos),
    ) {
        for (&index, chest) in &mut chunk.chests {
            let cell = chunk.cells.cell(index);
            // The container may stand in water.
            let def = self.content.blocks.def(cell.occupant());
            let container = def.and_then(|def| def.container);
            let factor = container.map_or(1., |container| container.spoilage);
            let at = pos.block(index);
            let stacks = chest.0.iter_mut().flatten();
            if self.age(at.0.as_dvec3(), factor, stacks) {
                chunk.dirty = true;
                spoiled(at);
            }
        }
    }

    /// Age suspended food before restoring or appending live entities. The food over
    /// fires has had its share while they burnt.
    pub(crate) fn chunk(&self, pos: ChunkPos, chunk: &mut Chunk) {
        // Nobody can look into a container before its chunk is there.
        self.containers(pos, chunk, |_| {});
        for item in &mut chunk.items {
            chunk.dirty |= self.age(item.pos, 1., [&mut item.stack]);
        }
    }

    /// Settle the previous hour before the loader publishes any caught-up stacks.
    pub(crate) fn hourly(
        environment: Res<'_, Environment>,
        (clock, mut settled): (Res<'_, WorldClock>, ResMut<'_, SpoilageHour>),
        // Pair the resident index with the chunks it addresses.
        (mut chunks, fires): (ResMut<'_, ChunkMap>, Res<'_, Fires>),
        registry: Res<'_, Registry>,
        mut players: Query<'_, '_, (&PlayerPose, &mut PlayerInventory)>,
        mut drops: Query<'_, '_, (&ItemPosition, &mut DroppedItem)>,
    ) {
        let time = clock.time();
        let hour = std::mem::replace(&mut settled.0, time.whole_hours());
        let Some(decay) =
            Spoilage::since(hour, time, &environment, &registry.0)
        else {
            return;
        };
        let mut spoiled = HashSet::new();
        // Only resident pits participate here. The loader settles new ones separately.
        for pos in fires.pits() {
            if let Some((fire, dirty)) = chunks.fire_mut(pos)
                && decay.fire(pos, fire)
            {
                *dirty = true;
                spoiled.insert(pos);
            }
        }
        for (&layer, chunk) in &mut chunks.0 {
            decay.containers(layer, chunk, |pos| {
                spoiled.insert(pos);
            });
        }
        for (pose, mut player) in &mut players {
            let stacks = player.inventory.slots_mut().flatten();
            let own = decay.age(pose.position, 1., stacks);
            if own || player.chest.is_some_and(|pos| spoiled.contains(&pos)) {
                player.queue_snapshot();
            }
        }
        for (pos, mut drop) in &mut drops {
            // Avoid dirtying replicated components without food.
            let mut aged = *drop;
            if decay.age(pos.0, 1., [&mut aged.stack]) {
                *drop = aged;
            }
        }
    }
}
