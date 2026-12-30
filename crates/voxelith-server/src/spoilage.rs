//! Age food by whole game hours in bags, on racks, in chests and on the ground.
use std::{collections::BTreeMap, ops::Range};

use bevy::{math::DVec3, platform::collections::HashSet, prelude::*};
use voxelith_climate::GameTime;
use voxelith_core::{
    BlockPos, CellNote, Chunk, ChunkPos, Content, FireState, FoodDef, ItemStack,
};
use voxelith_protocol::{DroppedItem, ItemPosition, PlayerPose};
use voxelith_worldgen::PastWeather;

use crate::{
    ChunkMap, PlayerInventory, WorldClock,
    ducts::Ducts,
    environment::{Environment, Simulation},
    fire::Fires,
    rooms::ServerRooms,
    world::Registry,
};

/// The last hour that has passed over all food and clothes in memory. The overlay scheduler
/// counts on its own.
#[derive(Resource)]
pub(crate) struct SettledHour(pub i64);

/// What some hours have made of the food of one owner.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Aged {
    /// There was none, or they were too short.
    #[default]
    Not,
    /// All of it is older, which a reload works out again from the time of the last save.
    Older,
    /// Something has rotted.
    Turned,
}

/// How well food keeps where it lies.
#[derive(Clone, Copy)]
pub(crate) struct Storage {
    /// Slows down or speeds up the weather, as some containers do.
    factor: f32,
    /// In a cellar the weather itself does not count for more than this rate.
    cellar: Option<f32>,
}

impl Storage {
    /// Out of any container, where nothing slows the decay.
    pub(crate) const OPEN: Self = Self {
        factor: 1.,
        cellar: None,
    };
}

/// Apply the weather of every hour in one interval of live or suspended game time.
pub(crate) struct Spoilage<'a, 'w> {
    weather: &'a PastWeather<'w>,
    content: &'a Content,
    /// Everything after the first one counts, up to the last one.
    hours: Range<i64>,
}

impl<'a, 'w> Spoilage<'a, 'w> {
    /// Cover the hours since an earlier one. A clock that was set back spoils nothing.
    ///
    /// Whoever shares the weather looks at each hour once.
    pub(crate) fn since(
        hour: i64,
        time: GameTime,
        weather: &'a PastWeather<'w>,
        content: &'a Content,
    ) -> Option<Self> {
        let hours = hour..time.whole_hours();
        (!hours.is_empty()).then_some(Self {
            weather,
            content,
            hours,
        })
    }

    /// Tell whether a chunk has to be saved with what has become of its food.
    ///
    /// Between two checkpoints the age alone never needs the disk. The hours since the last
    /// save pass again after a crash, with the same weather, containers and cellars, since
    /// every change of those is saved.
    pub(crate) fn is_durable(&self, chunk: ChunkPos, aged: Aged) -> bool {
        let Range { start, end } = self.hours;
        match aged {
            Aged::Not => false,
            Aged::Older => {
                Simulation::is_checkpoint(chunk.column(), start, end)
            },
            Aged::Turned => true,
        }
    }

    /// Age the food of one owner and report what has become of it.
    ///
    /// Every hour counts with its own weather. Food in a loaded chunk therefore ages like
    /// the food in one that somebody comes back to much later.
    pub(crate) fn age<'s>(
        &self,
        pos: DVec3,
        Storage { factor, cellar }: Storage,
        stacks: impl IntoIterator<Item = &'s mut ItemStack>,
    ) -> Aged {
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
        let cell = BlockPos::from(pos);
        let hours = self.hours.start + 1..=self.hours.end;
        let mut left = fresh.iter().peekable();
        // Only an owner of food needs the temperature.
        if left.peek().is_none() {
            return Aged::Not;
        }
        for (hour, temperature) in self.weather.temperatures(cell, hours) {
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
        let ages = fresh.into_iter().map(|(stack, food)| {
            let minutes = kinds.get(&food.keeps.to_bits()).copied();
            let kind = stack.item;
            let older = stack.age(minutes.unwrap_or_default(), self.content);
            match older {
                _ if stack.item != kind => Aged::Turned,
                true => Aged::Older,
                false => Aged::Not,
            }
        });
        ages.max().unwrap_or_default()
    }

    /// Age what is over a fire, where a meal that has gone bad leaves an empty pot.
    pub(crate) fn fire(&self, pos: BlockPos, fire: &mut FireState) -> Aged {
        let aged = self.age(pos.0.as_dvec3(), Storage::OPEN, fire.food_mut());
        if aged == Aged::Turned {
            fire.settle_pot(self.content);
        }
        aged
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
            let place = Storage {
                factor: container.map_or(1., |container| container.spoilage),
                cellar: chunk.cellars.get(&index).copied(),
            };
            let at = pos.block(index);
            let stacks = chest.0.iter_mut().flatten();
            let aged = self.age(at.0.as_dvec3(), place, stacks);
            if aged != Aged::Not {
                chunk.dirty |= self.is_durable(pos, aged);
                spoiled(at);
            }
        }
        // Whatever is in an open barrel gets as old as in a chest.
        for (&index, note) in &mut chunk.notes {
            let CellNote::Barrel(barrel) = note else {
                continue;
            };
            let at = pos.block(index);
            let place = at.0.as_dvec3();
            let aged = self.age(place, Storage::OPEN, barrel.exposed());
            chunk.dirty |= self.is_durable(pos, aged);
            if aged == Aged::Turned {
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
            let aged = self.age(item.pos, Storage::OPEN, [&mut item.stack]);
            chunk.dirty |= self.is_durable(pos, aged);
        }
    }

    /// Settle the previous hour before the loader publishes any caught-up stacks.
    pub(crate) fn hourly(
        environment: Res<'_, Environment>,
        (clock, mut settled): (Res<'_, WorldClock>, ResMut<'_, SettledHour>),
        // Pair the resident index with the chunks it addresses.
        (mut chunks, mut rooms, fires, registry): (
            ResMut<'_, ChunkMap>,
            ResMut<'_, ServerRooms>,
            Res<'_, Fires>,
            Res<'_, Registry>,
        ),
        mut players: Query<'_, '_, (&PlayerPose, &mut PlayerInventory)>,
        mut drops: Query<'_, '_, (&ItemPosition, &mut DroppedItem)>,
        mut ducts: ResMut<'_, Ducts>,
    ) {
        let time = clock.time();
        let hour = std::mem::replace(&mut settled.0, time.whole_hours());
        let weather = environment.simulation.model.past_weather();
        let Some(decay) = Spoilage::since(hour, time, &weather, &registry.0)
        else {
            return;
        };
        let mut spoiled = HashSet::new();
        // Only resident pits participate here. The loader settles new ones separately.
        for pos in fires.pits() {
            let Some((fire, dirty)) = chunks.fire_mut(pos) else {
                continue;
            };
            let aged = decay.fire(pos, fire);
            *dirty |= decay.is_durable(pos.chunk(), aged);
            if aged != Aged::Not {
                spoiled.insert(pos);
            }
        }
        rooms.note_cellars(&mut chunks, &registry.0.blocks, |_| true);
        for (&layer, chunk) in &mut chunks.0 {
            decay.containers(layer, chunk, |pos| {
                spoiled.insert(pos);
            });
        }
        // Everybody around sees that milk has gone off, not only whoever has a screen open.
        for &pos in &spoiled {
            if !chunks.barrel(pos).is_empty() {
                ducts.stir(pos);
            }
        }
        for (pose, mut player) in &mut players {
            let stacks = player.inventory.slots_mut().flatten();
            let aged = decay.age(pose.position, Storage::OPEN, stacks);
            if aged != Aged::Not
                || player.chest.is_some_and(|pos| spoiled.contains(&pos))
            {
                player.queue_snapshot();
            }
        }
        for (pos, mut drop) in &mut drops {
            // Avoid dirtying replicated components without food.
            let mut aged = *drop;
            let stack = [&mut aged.stack];
            if decay.age(pos.0, Storage::OPEN, stack) != Aged::Not {
                *drop = aged;
            }
        }
    }
}
