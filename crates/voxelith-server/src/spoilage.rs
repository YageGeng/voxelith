//! Age food by whole game hours in bags, on racks, in chests and on the ground.
use bevy::{math::DVec3, prelude::*};
use typed_builder::TypedBuilder;
use voxelith_climate::GameTime;
use voxelith_core::{BlockPos, Chunk, ChunkPos, Content, FoodDef, ItemStack};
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
    hours: i64,
}

impl<'a> Spoilage<'a> {
    const MINUTES_PER_HOUR: f32 = 60.;

    /// Cover the hours since an earlier one. A clock that was set back spoils nothing.
    pub(crate) fn since(
        hour: i64,
        time: GameTime,
        environment: &'a Environment,
        content: &'a Content,
    ) -> Option<Self> {
        let hours = time.whole_hours().saturating_sub(hour);
        (hours > 0).then(|| {
            Self::builder()
                .model(&environment.simulation.model)
                .content(content)
                .time(time)
                .hours(hours)
                .build()
        })
    }

    /// Age the food of one owner and report whether any stack changed.
    pub(crate) fn age<'s>(
        &self,
        pos: DVec3,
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
                // Multiply in floating point before the stack saturates to u32.
                self.hours as f32
                    * Self::MINUTES_PER_HOUR
                    * FoodDef::rate(temperature)
            });
            changed |= stack.age(minutes, self.content);
        }
        changed
    }

    /// Age suspended food before restoring or appending live entities.
    pub(crate) fn chunk(&self, pos: ChunkPos, chunk: &mut Chunk) {
        let at = |index| pos.block(index).0.as_dvec3();
        let mut changed = false;
        // Loaded snapshots are not yet indexed, so visit their own sparse maps.
        for (&index, fire) in &mut chunk.fires {
            changed |= self.age(at(index), fire.rack_mut());
        }
        for (&index, chest) in &mut chunk.chests {
            changed |= self.age(at(index), chest.0.iter_mut().flatten());
        }
        for item in &mut chunk.items {
            changed |= self.age(item.pos, [&mut item.stack]);
        }
        chunk.dirty |= changed;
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
        // Only resident racks participate here. The loader settles new ones separately.
        for pos in fires.pits() {
            if let Some((fire, dirty)) = chunks.fire_mut(pos) {
                *dirty |= decay.age(pos.0.as_dvec3(), fire.rack_mut());
            }
        }
        let mut spoiled = Vec::new();
        for (&layer, chunk) in &mut chunks.0 {
            for (&index, chest) in &mut chunk.chests {
                let pos = layer.block(index);
                if decay.age(pos.0.as_dvec3(), chest.0.iter_mut().flatten()) {
                    chunk.dirty = true;
                    spoiled.push(pos);
                }
            }
        }
        for (pose, mut player) in &mut players {
            let stacks = player.inventory.slots_mut().flatten();
            let own = decay.age(pose.position, stacks);
            if own || player.chest.is_some_and(|pos| spoiled.contains(&pos)) {
                player.queue_snapshot();
            }
        }
        for (pos, mut drop) in &mut drops {
            // Avoid dirtying replicated components without food.
            let mut aged = *drop;
            if decay.age(pos.0, [&mut aged.stack]) {
                *drop = aged;
            }
        }
    }
}
