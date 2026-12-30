//! Look after the hives that people have put up, and let their bees loose on thieves.
use std::{sync::Arc, time::Duration};

use bevy::{
    ecs::system::SystemParam,
    platform::collections::{HashMap, HashSet},
    prelude::*,
};
use typed_builder::TypedBuilder;
use voxelith_climate::{GameTime, Latitude};
use voxelith_core::{
    Apiary, BlockPos, ChunkPos, ColumnPos, DamageCause, Force, GameMode, Hive,
    HiveStage, Meadow, Spell,
};
use voxelith_protocol::{Noise, PlayerPose};

use super::{Chore, Packs, Voices, Wildlife};
use crate::{
    ColumnLoader, PlayerInventory, PlayerVitals, WorldClock,
    environment::Environment, movement::Gait, vitals::Assault,
    weather::Weather, world::Terrain,
};

/// Somebody has put up, emptied or broken a hive, or it is another one now by itself.
#[derive(Message)]
pub(crate) struct HiveChanged(pub(crate) BlockPos);

/// A hive on its way through the hours that nobody has worked out yet.
#[derive(TypedBuilder)]
struct Visit {
    column: ColumnPos,
    /// Its place in the list of the column.
    index: usize,
    hive: Hive,
    meadow: Meadow,
    /// What the temperature depends on besides the hour.
    mean: f32,
    rain: f32,
    latitude: Latitude,
}

impl Packs {
    /// Take up all hives that stand in the column, and forget those that are gone.
    ///
    /// One that is not the same any more starts anew.
    fn search(&mut self, found: impl Iterator<Item = Hive>) {
        let known: HashMap<_, _> =
            self.hives.iter().map(|it| (it.pos, *it)).collect();
        let hives: Vec<_> = found
            .map(|new| {
                let old = known.get(&new.pos);
                let old = old.filter(|old| old.stage == new.stage);
                old.copied().unwrap_or(new)
            })
            .collect();
        if hives != self.hives {
            self.touch();
        }
        self.hives = hives;
        self.searched = true;
    }
}

/// Everything that lets hives fill up.
#[derive(SystemParam)]
pub(crate) struct Hives<'w> {
    wildlife: ResMut<'w, Wildlife>,
    world: Terrain<'w>,
    loader: Res<'w, ColumnLoader>,
    environment: Res<'w, Environment>,
    clock: Res<'w, WorldClock>,
}

impl Hives<'_> {
    /// Hives have their turn once per second.
    const TURN: Duration = Duration::from_secs(1);
    /// So many new columns are searched for hives in one roll call.
    const SEARCHED: usize = 64;
    /// So many hives look around in one roll call, and get so far through the hours that
    /// they have missed. Whatever is left goes on in the next one.
    const VISITED: usize = 64;
    const STEPS: usize = 4096;

    /// Let the hours pass that the hives of all columns have not seen yet.
    pub(crate) fn tend(mut hives: Hives<'_>, mut last: Local<'_, Duration>) {
        let elapsed = hives.clock.elapsed;
        if elapsed.saturating_sub(*last) < Self::TURN {
            return;
        }
        *last = elapsed;
        let content = Arc::clone(hives.world.shared());
        let Some(bees) = &content.bees else {
            return;
        };
        hives.search(bees);
        let now = hives.clock.time().total_hours.floor();
        let mut visits = hives.visits(bees, now);
        hives.pass_hours(bees, &mut visits, now);
        let wildlife = &mut *hives.wildlife;
        for Visit {
            column,
            index,
            hive,
            ..
        } in visits
        {
            let Some(packs) = wildlife.columns.get_mut(&column) else {
                continue;
            };
            let Some(known) = packs.hives.get_mut(index) else {
                continue;
            };
            let before = std::mem::replace(known, hive).stage;
            packs.touch();
            if hive.stage != before {
                let at = hive.pos;
                tracing::debug!("a hive at {at:?} is {:?} now", hive.stage);
                wildlife.chores.push(Chore::Shift {
                    at,
                    from: bees.block(before),
                    to: bees.block(hive.stage),
                });
            }
        }
    }

    /// Look for hives in some of the columns that have come into memory.
    fn search(&mut self, bees: &Apiary) {
        let time = self.clock.time().total_hours;
        let chunks = &self.world.chunks().0;
        let columns = self.wildlife.columns.iter_mut();
        let new = columns.filter(|(_, packs)| !packs.searched);
        for (&column, packs) in new.take(Self::SEARCHED) {
            let layers = ChunkPos::column_layers(column)
                .filter_map(|pos| Some((pos, &chunks.get(&pos)?.cells)));
            let blocks = layers.flat_map(|(pos, cells)| {
                let hives = cells.find(|id| bees.stage(id).is_some());
                hives.map(move |(index, id)| (pos.block(index), id))
            });
            packs.search(blocks.filter_map(|(pos, block)| {
                let hive = Hive::builder().pos(pos).stage(bees.stage(block)?);
                Some(hive.hour(time).build())
            }));
        }
    }

    /// Choose the hives that have waited longest, and let them look around. Nothing gets any
    /// fuller than full, however long that takes, and nobody can tell what goes on while
    /// some of the land around is missing.
    fn visits(&self, bees: &Apiary, now: f64) -> Vec<Visit> {
        let all = self.wildlife.columns.iter().flat_map(|(&column, packs)| {
            let hives = packs.hives.iter().enumerate();
            hives.map(move |(index, hive)| (column, index, *hive))
        });
        let mut due: Vec<_> = all
            .filter(|(.., hive)| {
                hive.stage != HiveStage::Full && hive.hour < now
            })
            .collect();
        if due.is_empty() {
            return Vec::new();
        }
        let chunks = &self.world.chunks().0;
        // Nobody can tell what happened more than a year ago.
        let oldest = now - self.clock.calendar().hours_per_year();
        // Hives that share their flowers have to wait for each other.
        let layer = |pos| Some(&chunks.get(&pos)?.cells);
        let mut waiting = Vec::new();
        // Whoever is near lives in the same box of this size or right beside it.
        let boxed = |at: BlockPos| at.0.div_euclid(bees.reach);
        let mut ready: HashMap<_, Vec<BlockPos>> = HashMap::default();
        for (.., hive) in &due {
            if bees.is_known(hive.pos, layer) {
                ready.entry(boxed(hive.pos)).or_default().push(hive.pos);
            } else {
                waiting.push(hive.pos);
            }
        }
        while let Some(at) = waiting.pop() {
            for step in 0..27 {
                let side = IVec3::new(step % 3, step / 3 % 3, step / 9) - 1;
                if let Some(hives) = ready.get_mut(&(boxed(at) + side)) {
                    waiting.extend(
                        hives.extract_if(.., |it| bees.is_near(at, *it)),
                    );
                }
            }
        }
        let ready: HashSet<_> = ready.into_values().flatten().collect();
        due.retain(|(.., hive)| ready.contains(&hive.pos));
        // All of the others go on waiting, in whatever order.
        if due.len() > Self::VISITED {
            due.select_nth_unstable_by(Self::VISITED, |(.., a), (.., b)| {
                a.hour.total_cmp(&b.hour)
            });
            due.truncate(Self::VISITED);
        }
        let ready = due.into_iter().filter_map(|(column, index, mut hive)| {
            let climate = self.loader.climate(column)?;
            let meadow = bees.survey(hive.pos, layer)?;
            let (mean, rain) = climate.annual_at(hive.pos);
            hive.hour = hive.hour.max(oldest);
            let visit = Visit::builder()
                .column(column)
                .index(index)
                .hive(hive)
                .meadow(meadow)
                .mean(mean)
                .rain(rain)
                .latitude(Latitude::at(hive.pos.0.z));
            Some(visit.build())
        });
        ready.collect()
    }

    /// Let the hours pass for some hives at once. A swarm that moves in somewhere needs
    /// flowers of its own from then on, and can send another one to the next hive.
    fn pass_hours(&self, bees: &Apiary, visits: &mut [Visit], now: f64) {
        let hours = visits.iter().map(|it| it.hive.hour);
        let mut hour = hours.fold(now, f64::min);
        let mut steps = 0;
        while hour < now && steps + visits.len() <= Self::STEPS {
            hour = (hour + Spell::LONGEST).min(now);
            steps += visits.len();
            let time = GameTime { total_hours: hour };
            // Bees do not mind the rain, which takes longer to work out.
            let instant = self.environment.simulation.model.weather(&time);
            let mut swarms = Vec::new();
            for visit in &mut *visits {
                let hive = &mut visit.hive;
                if hive.hour >= hour || hive.stage == HiveStage::Full {
                    continue;
                }
                let temperature = instant.temperature(
                    visit.mean,
                    visit.rain,
                    &visit.latitude,
                );
                let before = hive.stage;
                let hours = hour - hive.hour;
                hive.pass(bees, &visit.meadow, temperature, hours);
                if before == HiveStage::Empty && hive.stage != before {
                    swarms.push(hive.pos);
                }
            }
            for swarm in swarms {
                for visit in &mut *visits {
                    let at = visit.hive.pos;
                    if at != swarm && bees.is_near(swarm, at) {
                        visit.meadow.colonies += 1;
                    }
                }
            }
        }
    }
}

impl Wildlife {
    /// Write down at once since when a hive is what it is now. The column can be out of
    /// memory before the next roll call.
    pub(crate) fn notice_hives(
        mut wildlife: ResMut<'_, Self>,
        world: Terrain<'_>,
        clock: Res<'_, WorldClock>,
        mut changed: MessageReader<'_, '_, HiveChanged>,
    ) {
        let Some(bees) = &world.content().bees else {
            return;
        };
        for &HiveChanged(at) in changed.read() {
            let Some(packs) = wildlife.columns.get_mut(&at.column()) else {
                continue;
            };
            let block = world.chunks().block(at);
            let stage = block.and_then(|block| bees.stage(block));
            let known = packs.hives.iter().position(|it| it.pos == at);
            let old = known.and_then(|index| packs.hives.get(index));
            // The roll call knows already what has become of it by itself.
            if old.map(|it| it.stage) == stage {
                continue;
            }
            if let Some(index) = known {
                packs.hives.remove(index);
            }
            packs.hives.extend(stage.map(|stage| {
                let hour = clock.time().total_hours;
                Hive::builder().pos(at).stage(stage).hour(hour).build()
            }));
            packs.touch();
        }
    }
}

/// Somebody has taken the honey or the home of a colony.
#[derive(Message)]
pub(crate) struct Stirred {
    pub player: Entity,
    pub at: BlockPos,
}

/// Everything that decides whom angry bees sting.
#[derive(SystemParam)]
pub(crate) struct Swarm<'w, 's> {
    world: Terrain<'w>,
    weather: Weather<'w>,
    clock: Res<'w, WorldClock>,
    voices: Voices<'w, 's>,
}

impl Swarm<'_, '_> {
    /// Tell whether bees leave their hive in this weather.
    fn is_awake(&self, at: BlockPos) -> bool {
        let weather = self.weather.now(at);
        weather.is_none_or(|it| it.temperature >= Hive::COLD)
    }

    /// Sting whoever has stirred up a colony, unless a straw man stands closer to it.
    pub(crate) fn attack(
        mut swarm: Swarm<'_, '_>,
        mut stirred: MessageReader<'_, '_, Stirred>,
        mut players: Query<
            '_,
            '_,
            (&PlayerPose, &mut PlayerInventory, &mut PlayerVitals, &Gait),
        >,
    ) {
        for &Stirred { player, at } in stirred.read() {
            let content = swarm.world.content();
            let Some(bees) = &content.bees else { continue };
            let Ok((pose, mut inventory, mut state, gait)) =
                players.get_mut(player)
            else {
                continue;
            };
            if inventory.mode != GameMode::Survival || !swarm.is_awake(at) {
                continue;
            }
            let chunks = swarm.world.chunks();
            let lured = bees.decoy.is_some_and(|decoy| {
                !chunks
                    .find(at, bees.decoy_reach, |id| id == decoy)
                    .is_empty()
            });
            let hive = at.0.as_dvec3() + 0.5;
            if !lured {
                tracing::debug!("the bees at {at:?} sting {player}");
                let assault = Assault::builder()
                    // Stings find every gap, but hardly get through anything.
                    .force(Force {
                        damage: bees.sting,
                        level: 0,
                    })
                    .cause(DamageCause::Bees)
                    .from(hive)
                    .now(swarm.clock.elapsed);
                let body = (pose, gait.is_low());
                state.take(&assault.build(), body, &mut inventory, content);
            }
            swarm.voices.noise(Noise::AngryBees, hive);
        }
    }
}
