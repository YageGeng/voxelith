//! Age food by whole game hours in bags, on racks, in chests and on the ground.
use std::collections::BTreeMap;

use bevy::{math::DVec3, platform::collections::HashSet, prelude::*};
use typed_builder::TypedBuilder;
use voxelith_climate::GameTime;
use voxelith_core::{
    BlockPos, Chunk, ChunkPos, Content, FireState, FoodDef, ItemStack,
};
use voxelith_protocol::{DroppedItem, ItemPosition, PlayerPose};
use voxelith_worldgen::EnvironmentModel;

use crate::{
    ChunkMap, PlayerInventory, PlayerVitals, WorldClock,
    environment::Environment, fire::Fires, rooms::ServerRooms, world::Registry,
};

/// Track live decay independently of the asynchronous overlay scheduler.
#[derive(Resource)]
pub(crate) struct SpoilageHour(pub i64);

/// Apply the weather of every hour in one interval of live or suspended game time.
#[derive(TypedBuilder)]
pub(crate) struct Spoilage<'a> {
    model: &'a EnvironmentModel,
    content: &'a Content,
    time: GameTime,
    start: i64,
}

impl<'a> Spoilage<'a> {
    /// Out of any container, where nothing slows the decay.
    pub(crate) const OPEN: (f32, Option<f32>) = (1., None);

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
    /// The factor slows or speeds up the weather, as some containers do. In a cellar the
    /// weather itself does not count for more than the given rate.
    ///
    /// Every hour counts with its own weather. Food in a loaded chunk therefore ages like
    /// the food in one that somebody comes back to much later.
    pub(crate) fn age<'s>(
        &self,
        pos: DVec3,
        (factor, cellar): (f32, Option<f32>),
        stacks: impl IntoIterator<Item = &'s mut ItemStack>,
    ) -> bool {
        // Food that keeps equally well ages by the same minutes.
        let mut kinds = BTreeMap::new();
        let fresh: Vec<_> = stacks
            .into_iter()
            .filter_map(|stack| {
                let food = self.content.items.def(stack.item)?.food?;
                kinds.insert(food.keeps.to_bits(), 0_u32);
                Some((stack, food))
            })
            .collect();
        let cell = BlockPos(pos.floor().as_ivec3());
        let hours = self.start + 1..=self.time.whole_hours();
        let mut left = fresh.iter().peekable();
        // Only an owner of food needs the temperature.
        if left.peek().is_none() {
            return false;
        }
        for (hour, temperature) in self.model.temperatures(cell, hours) {
            for (keeps, minutes) in &mut kinds {
                let factor = factor * f32::from_bits(*keeps);
                let rate = FoodDef::decay(temperature, cellar, factor);
                let more = FoodDef::minutes(hour - 1..hour, rate);
                *minutes = minutes.saturating_add(more);
            }
            // Whatever has rotted needs no more weather, so go on to the next that has not.
            let rotten = |(stack, food): &&(&mut ItemStack, FoodDef)| {
                let more = kinds.get(&food.keeps.to_bits()).copied();
                let age = stack.spoil.unwrap_or_default();
                food.expired(age.saturating_add(more.unwrap_or_default()))
            };
            while left.next_if(rotten).is_some() {}
            if left.peek().is_none() {
                break;
            }
        }
        // Rot is never food, so all the hours may count at once.
        fresh.into_iter().fold(false, |changed, (stack, food)| {
            let minutes = kinds.get(&food.keeps.to_bits()).copied();
            stack.age(minutes.unwrap_or_default(), self.content) | changed
        })
    }

    /// Age what is over a fire, where a meal that has gone bad leaves an empty pot.
    pub(crate) fn fire(&self, pos: BlockPos, fire: &mut FireState) -> bool {
        let changed = self.age(pos.0.as_dvec3(), Self::OPEN, fire.food_mut());
        if changed {
            fire.settle_pot(self.content);
        }
        changed
    }

    /// Age what the containers of one chunk store, and report each one with changes. The
    /// notes in the chunk tell which of them stand in a cellar.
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
            let place = (factor, chunk.cellars.get(&index).copied());
            let at = pos.block(index);
            let stacks = chest.0.iter_mut().flatten();
            if self.age(at.0.as_dvec3(), place, stacks) {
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
            chunk.dirty |= self.age(item.pos, Self::OPEN, [&mut item.stack]);
        }
    }

    /// Settle the previous hour before the loader publishes any caught-up stacks.
    pub(crate) fn hourly(
        environment: Res<'_, Environment>,
        (clock, mut settled): (Res<'_, WorldClock>, ResMut<'_, SpoilageHour>),
        // Pair the resident index with the chunks it addresses.
        (mut chunks, mut rooms, fires): (
            ResMut<'_, ChunkMap>,
            ResMut<'_, ServerRooms>,
            Res<'_, Fires>,
        ),
        registry: Res<'_, Registry>,
        mut players: Query<
            '_,
            '_,
            (&PlayerPose, &mut PlayerInventory, &PlayerVitals),
        >,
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
        rooms.note_cellars(&mut chunks, &registry.0.blocks, |_| true);
        for (&layer, chunk) in &mut chunks.0 {
            decay.containers(layer, chunk, |pos| {
                spoiled.insert(pos);
            });
        }
        let passed = time.whole_hours() - hour;
        for (pose, mut player, state) in &mut players {
            // Nobody wears anything out while waiting for a new life.
            if state.vitals.dead.is_none() {
                player.wear_garments(
                    u16::try_from(passed).unwrap_or(u16::MAX),
                    &registry.0,
                );
            }
            let stacks = player.inventory.slots_mut().flatten();
            let own = decay.age(pose.position, Spoilage::OPEN, stacks);
            if own || player.chest.is_some_and(|pos| spoiled.contains(&pos)) {
                player.queue_snapshot();
            }
        }
        for (pos, mut drop) in &mut drops {
            // Avoid dirtying replicated components without food.
            let mut aged = *drop;
            if decay.age(pos.0, Spoilage::OPEN, [&mut aged.stack]) {
                *drop = aged;
            }
        }
    }
}
