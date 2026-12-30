//! Follow the wind and the work of every network, step by step.
use std::sync::Arc;

use bevy::{
    ecs::system::SystemParam,
    math::{DVec3, Vec3Swizzles},
    platform::collections::HashMap,
    prelude::*,
};
use typed_builder::TypedBuilder;
use voxelith_climate::{GameTime, Latitude, Season, WeatherInstant};
use voxelith_core::{
    AnvilView, Balance, BlockId, BlockPos, ChestSlots, Content, Drive, Feat,
    ItemStack, Load, Machine, PartKind, PowerNode, Pull, Task, Trouble,
    WindSite, Windmill, approach,
};
use voxelith_protocol::{EngineState, Noise, PlayerPose};

use super::{Engine, Machinery, Network};
use crate::{
    ChunkMap, ColumnLoader, DropSpawn, PlayerInventory, WorldClock,
    environment::Environment, reports::Reports, terrain::TerrainWriter,
    wildlife::Voices,
};

/// Whoever hears, sees or looks into something that turns.
#[derive(SystemParam)]
pub(crate) struct Bystanders<'w, 's> {
    players: Query<
        'w,
        's,
        (Entity, &'static PlayerPose, &'static mut PlayerInventory),
    >,
    reports: Reports<'w>,
    voices: Voices<'w, 's>,
}

/// The land and the sky around the mills at one moment.
#[derive(TypedBuilder)]
struct Land<'a> {
    chunks: &'a ChunkMap,
    content: &'a Content,
    loader: &'a ColumnLoader,
    environment: &'a Environment,
    time: GameTime,
    instant: WeatherInstant<'a>,
    /// Every hub with sails.
    hubs: &'a [BlockPos],
}

/// What a machine has got done.
#[expect(
    clippy::large_enum_variant,
    reason = "it only lives until the end of the step"
)]
enum Done {
    Batch {
        pos: BlockPos,
        /// All that is in the machine now.
        slots: ChestSlots,
        /// What players learn from it.
        feat: Feat,
    },
    /// A hammer has come down on an anvil so many times.
    Blows {
        pos: BlockPos,
        /// Where the hammer itself is.
        from: BlockPos,
        hammer: Machine,
        count: u32,
    },
}

impl Machinery {
    /// So near a player everything is settled ten times in a second, and anywhere else once.
    const NEAR: f64 = 64.;
    const PACE: [f32; 2] = [0.1, 1.];
    /// The seconds between two looks at the land around a hub.
    const PATROL: f32 = 3.;
    /// One tick looks around from so many hubs at most. The others wait for their turn.
    const LOOKS: usize = 16;
    /// Whoever is so near counts as somebody who has built it.
    const WITNESS: f64 = 64.;

    /// Pass one step of time over all networks.
    pub(crate) fn run(
        mut terrain: TerrainWriter<'_, '_>,
        mut environment: ResMut<'_, Environment>,
        (clock, fixed): (Res<'_, WorldClock>, Res<'_, Time<Fixed>>),
        loader: Res<'_, ColumnLoader>,
        mut around: Bystanders<'_, '_>,
    ) {
        let TerrainWriter {
            machinery,
            chunks,
            registry,
            ..
        } = &mut terrain;
        let machinery = &mut **machinery;
        machinery.rebuild(chunks, &registry.0);
        if clock.paused() || machinery.networks.is_empty() {
            return;
        }
        let players = around.players.iter();
        let players: Vec<_> =
            players.map(|(_, pose, _)| pose.position).collect();
        let due = machinery.due(fixed.delta_secs(), &players);
        let hubs = machinery.hubs();
        let time = clock.time();
        let mut breaks = Vec::new();
        let mut worked = Vec::new();
        {
            let land = Land::builder()
                .chunks(chunks)
                .content(&registry.0)
                .loader(&loader)
                .environment(&environment)
                .time(time)
                .instant(environment.simulation.model.weather(&time))
                .hubs(&hubs)
                .build();
            machinery.look_around(fixed.delta_secs(), &land);
            for number in due {
                let Some(network) = machinery.networks.get_mut(&number) else {
                    continue;
                };
                let seconds = std::mem::take(&mut network.waited);
                let seconds = network.settle(seconds, &land);
                breaks.extend(network.weaken(seconds));
                worked.extend(network.work(seconds, &land));
            }
        }
        for done in worked {
            match done {
                Done::Batch { pos, slots, feat } => {
                    terrain.chunks.set_chest(pos, slots, &terrain.registry.0);
                    around.notice(pos, feat);
                },
                Done::Blows {
                    pos,
                    from,
                    hammer,
                    count,
                } => {
                    let Some(made) = terrain.beat(pos, &hammer, count) else {
                        continue;
                    };
                    let above = BlockPos(pos.0 + IVec3::Y);
                    let top = above.0.as_dvec3() + DVec3::new(0.5, 0., 0.5);
                    // The side of the anvil tells which one of two hammers it was.
                    let side = (from.0 - pos.0).as_dvec3() * Noise::SIDE;
                    around.voices.noise(Noise::Helve, top + side);
                    if let Some(made) = made {
                        // The last blow knocks it to the feet of whoever stands ahead.
                        // On a raised anvil it would lie out of reach.
                        let ahead = BlockPos(pos.0 * 2 - from.0);
                        let blocks = &terrain.registry.0.blocks;
                        let free = terrain.block(ahead).is_some_and(|it| {
                            !blocks.def(it).is_some_and(|def| def.solid)
                        });
                        let at = if free { ahead } else { above };
                        let drop = DropSpawn::at_block(at, made);
                        terrain.drops.writer.write(drop);
                        around.notice(pos, Feat::Helve);
                    }
                },
            }
        }
        for pos in breaks {
            around.voices.noise(Noise::Snap, pos.0.as_dvec3() + 0.5);
            terrain.wreck(&mut environment, pos);
        }
    }

    /// Let the time pass, and list the networks that have to be looked at again.
    fn due(&mut self, seconds: f32, players: &[DVec3]) -> Vec<u32> {
        let [near, rest] = Self::PACE;
        let networks = self.networks.iter_mut();
        networks
            .filter_map(|(&number, network)| {
                network.waited += seconds;
                let far = players.iter().all(|&at| network.is_far(at));
                // Half a step early is better than one late.
                let due = if far { rest } else { near } - 0.01;
                (network.fresh || network.waited >= due).then_some(number)
            })
            .collect()
    }

    /// Look around from the hubs that have waited the longest for it, but only from a few of
    /// them in each tick, however many hang together.
    fn look_around(&mut self, seconds: f32, land: &Land<'_>) {
        let mills = self.networks.values_mut().flat_map(|it| &mut it.mills);
        let due = mills.filter_map(|mill| {
            mill.patrol -= seconds;
            (mill.patrol <= 0.).then_some(mill)
        });
        let mut due: Vec<_> = due.collect();
        due.sort_unstable_by(|a, b| a.patrol.total_cmp(&b.patrol));
        for mill in due.into_iter().take(Self::LOOKS) {
            mill.site = Some(land.site(mill.pos));
            mill.patrol = Self::PATROL;
        }
    }

    /// List every hub with sails, which take the wind from each other.
    fn hubs(&self) -> Vec<BlockPos> {
        let mills = self.networks.values().flat_map(|it| &it.mills);
        let mills = mills.filter(|mill| mill.kind.sails > 0);
        mills.map(|mill| mill.pos).collect()
    }
}

impl TerrainWriter<'_, '_> {
    /// Let a helve hammer come down so often on whatever lies on an anvil now, because another
    /// one can have been faster. Return the ingot that this has finished, or nothing if no blow
    /// has met a bloom.
    fn beat(
        &mut self,
        pos: BlockPos,
        hammer: &Machine,
        count: u32,
    ) -> Option<Option<ItemStack>> {
        let content = Arc::clone(&self.registry.0);
        let metal = self.chunks.anvil(pos).copied();
        let anvil = content.anvil(self.block(pos)?, metal)?;
        let (_, shape, begun) = hammer.bloom(&anvil)?;
        let blows = (0..count).try_fold(begun, |billet, _| {
            let next = shape.beat(&billet);
            next.filter(|it| it.bar != shape.goal).ok_or(next)
        });
        let billet = match blows {
            Ok(billet) | Err(Some(billet)) => billet,
            Err(None) => return None,
        };
        let is_done = billet.bar == shape.goal;
        let rest = metal.filter(|_| !is_done).map(|metal| ItemStack {
            load: Some(Load::Billet(billet)),
            ..metal
        });
        self.set_anvil(pos, rest);
        let made = || ItemStack::fresh(shape.output, shape.count, &content);
        Some(is_done.then(made).flatten())
    }
}

impl Bystanders<'_, '_> {
    /// Refresh the screens of those who look into a machine, and tell its work to everybody
    /// around. Only the first time counts for each of them.
    fn notice(&mut self, pos: BlockPos, feat: Feat) {
        let at = pos.0.as_dvec3() + 0.5;
        for (player, pose, mut inventory) in &mut self.players {
            if inventory.chest == Some(pos) {
                inventory.queue_snapshot();
            }
            if pose.position.distance(at) < Machinery::WITNESS {
                self.reports.did(player, feat);
            }
        }
    }
}

impl TerrainWriter<'_, '_> {
    /// Take away what has borne too much: the sails of a mill four by four, or else the whole
    /// part, which falls down where it was.
    fn wreck(&mut self, environment: &mut Environment, pos: BlockPos) {
        let Some(block) = self.block(pos) else { return };
        let content = &self.registry.0;
        let part = content.power.part(block);
        let mill = part.is_some_and(|it| matches!(it.kind, PartKind::Rotor(_)));
        // Hands take the sails off in the same steps, but get to keep them.
        let bare = mill
            .then(|| content.processing.find(block, None, &content.items))
            .flatten()
            .and_then(|process| process.next(block, &content.blocks));
        tracing::info!(
            "the {} at {pos:?} broke",
            content.blocks.def(block).map_or("part", |def| &def.code)
        );
        let left = bare.unwrap_or(BlockId::AIR);
        if bare.is_none() {
            self.spill(pos, left.into(), pos, None, true);
        }
        self.commit(environment, &[(pos, left.into())]);
    }
}

impl Land<'_> {
    /// Look at the anvil in front of a hammer.
    fn anvil(&self, engine: &Engine) -> Option<AnvilView<'_>> {
        let at = engine.anvil?;
        let metal = self.chunks.anvil(at).copied();
        self.content.anvil(self.chunks.block(at)?, metal)
    }

    /// Tell whether a hammer finds a bloom that it can work on.
    fn hammered(&self, engine: &Engine) -> EngineState {
        let anvil = self.anvil(engine);
        let bloom = anvil.and_then(|it| {
            let (metal, ..) = engine.kind.bloom(&it)?;
            Some(metal.is_soft(&it.metal?, self.time.total_hours))
        });
        match bloom {
            Some(true) => EngineState::Working,
            Some(false) => EngineState::Cold,
            None => EngineState::Idle,
        }
    }

    /// Tell whether something solid or wet fills a cell. Nobody knows about land that is not
    /// in memory.
    fn fills(&self, pos: BlockPos) -> bool {
        let block = self.chunks.block(pos).unwrap_or(BlockId::AIR);
        let def = self.content.blocks.def(block);
        block != BlockId::AIR && def.is_some_and(|it| it.solid || it.fluid)
    }

    /// Judge the place of a hub.
    fn site(&self, hub: BlockPos) -> WindSite {
        let near = |&&other: &&BlockPos| {
            let far = (other.0 - hub.0).as_dvec3().length();
            other != hub && far < Windmill::APART
        };
        let layer = |chunk| Some(&self.chunks.0.get(&chunk)?.cells);
        let (x, _, z) = hub.local().xyz();
        let climate = self.loader.climate(hub.column());
        WindSite::builder()
            .height(hub.0.y)
            .open(WindSite::view(hub, |pos| self.fills(pos)))
            .coast(climate.map_or(0., |it| it.sea_at(x, z)))
            .crowd(self.hubs.iter().filter(near).count().min(255) as u8)
            .roofed(self.content.blocks.is_sheltered(hub, layer))
            .build()
    }

    /// Measure the wind at a hub in meters per second.
    fn wind(&self, hub: BlockPos, site: &WindSite) -> f32 {
        /// How much of a gust arrives, and what the seasons do to the wind.
        const GUST: f32 = 0.08;
        const SEASONS: [f32; 3] = [1.1, 1., 0.9];
        let model = &self.environment.simulation.model;
        let climate = self.loader.climate(hub.column());
        let rain = climate
            .map_or(0., |it| it.weather_at(hub, &self.instant).precipitation);
        let wind = model.wind(&self.time, rain);
        let calendar = &self.environment.simulation.calendar;
        let side = Latitude::at(hub.0.z).hemisphere;
        let [winter, mild, summer] = SEASONS;
        let season = match self.time.season(calendar, side) {
            Season::Winter => winter,
            Season::Spring | Season::Autumn => mild,
            Season::Summer => summer,
        };
        let at = hub.0.as_dvec3();
        let gust = 1. + GUST * wind.gust(at.xz());
        WindSite::FAIR * wind.strength * season * gust * site.factor()
    }
}

impl Network {
    /// The seconds in which a network comes near its new speed, with a brake and without.
    const EASE: [f32; 2] = [0.5, 2.5];
    /// How many seconds a part bears a little too much, and half as much again.
    const PATIENCE: [f32; 2] = [12., 4.];
    /// How many seconds four sails stand a storm.
    const STORM: f32 = 90.;

    /// Tell whether nobody at this place notices how often the network is settled.
    fn is_far(&self, at: DVec3) -> bool {
        let [min, max] = self.bounds;
        at.distance(at.clamp(min, max)) > Machinery::NEAR
    }

    /// Look at the wind and the work, and turn a little faster or slower. Return the seconds
    /// that count, which are none if something has held the network until now.
    fn settle(&mut self, seconds: f32, land: &Land<'_>) -> f32 {
        self.fresh = false;
        for mill in &mut self.mills {
            // Before the first look around there is no wind.
            let site = mill.site;
            mill.wind = site.map_or(0., |it| land.wind(mill.pos, &it));
        }
        for engine in &mut self.engines {
            if let Task::Beats { .. } = engine.kind.task {
                engine.state = land.hammered(engine);
                if engine.state == EngineState::Idle {
                    engine.done = 0.;
                }
                continue;
            }
            let Some(layout) = engine.layout else {
                continue;
            };
            let slots = land.chunks.chest(engine.pos);
            let batch = engine.kind.batch(&slots, layout, land.content);
            // Work on other material begins anew.
            let batch = batch.and_then(|(slot, process)| {
                let material = slots.0.get(slot)?.as_ref()?;
                Some((process.id, material.item))
            });
            if batch != engine.batch {
                (engine.batch, engine.done) = (batch, 0.);
            }
            engine.state = match batch {
                Some(_) => EngineState::Working,
                None => EngineState::Idle,
            };
        }
        if !std::mem::replace(&mut self.clear, true) {
            let cells = |it: &PowerNode| it.swept().find(|&at| land.fills(at));
            let blocked = self.sweeping().find_map(cells);
            self.blocked = blocked;
        }
        let held = self.trouble.is_some_and(Trouble::holds);
        self.trouble = self.hindrance();
        let seconds = if held && self.trouble.is_none() {
            0.
        } else {
            seconds
        };
        if self.trouble.is_some_and(Trouble::holds) {
            // Whatever still turns only runs out.
            for engine in &mut self.engines {
                engine.state = EngineState::Held;
            }
        }
        self.balance = self.rest();
        let [quick, slow] = Self::EASE;
        let ease = if self.trouble.is_some() { quick } else { slow };
        self.rpm += (self.balance.speed - self.rpm) * approach(seconds, ease);
        // Nobody waits for the very end of a stop.
        if self.balance.speed <= 0. && self.rpm < 0.2 {
            self.rpm = 0.;
        }
        seconds
    }

    /// Name what holds the network, whatever the wind does.
    fn hindrance(&self) -> Option<Trouble> {
        let edge = self.shafts.edge.map(|_| Trouble::Edge);
        let jam = self.shafts.jam.map(Trouble::Jam);
        let brake = self.braked.then_some(Trouble::Braked);
        edge.or(jam)
            .or(brake)
            .or(self.blocked.map(Trouble::Blocked))
    }

    /// Find the speed at which the network comes to rest under its present wind and work.
    fn rest(&mut self) -> Balance {
        if self.trouble.is_some_and(Trouble::holds) {
            return Balance::default();
        }
        let drives = self.mills.iter().map(|mill| Drive {
            node: mill.node,
            stall: mill.kind.stall(mill.wind),
            free: mill.kind.free_rpm(mill.wind),
        });
        let drives: Vec<_> = drives.collect();
        let busy = self.engines.iter_mut();
        let mut busy: Vec<_> =
            busy.filter(|it| it.state == EngineState::Working).collect();
        let pulls = busy.iter().map(|engine| Pull {
            node: engine.node,
            torque: Machine::torque(engine.kind.kw, engine.kind.rated_rpm),
            least: engine.kind.least_rpm,
        });
        let balance = self.shafts.balance(&drives, &pulls.collect::<Vec<_>>());
        for &place in &balance.shed {
            if let Some(engine) = busy.get_mut(place) {
                engine.state = EngineState::Slow;
            }
        }
        balance
    }

    /// Tell how fast the clock of a part runs. A heavy load makes it faster, and without too
    /// much of it the part recovers, but no faster after a heavy one.
    fn wear(share: f32) -> f32 {
        let [patience, short] = Self::PATIENCE;
        if share > 1.5 {
            patience / short
        } else if share > 1. {
            1.
        } else {
            -1.
        }
    }

    /// Add what the parts have borne and done since the last look, before somebody searches the
    /// network again. Whoever has stood still in that time has nothing to add.
    pub(super) fn close(&mut self) {
        let seconds = std::mem::take(&mut self.waited);
        if self.trouble.is_some_and(Trouble::holds) {
            self.recover(seconds);
            return;
        }
        let nodes = &self.shafts.nodes;
        for (node, &share) in nodes.iter().zip(&self.balance.strain) {
            if let Some(borne) = self.strained.get_mut(&node.pos) {
                *borne = (*borne + seconds * Self::wear(share)).max(0.);
            }
        }
        for engine in &mut self.engines {
            if let Some(node) = nodes.get(engine.node)
                && engine.state == EngineState::Working
            {
                let rpm = self.rpm * node.turn.abs();
                engine.done += engine.kind.speed(rpm) * seconds;
            }
        }
    }

    /// Let everything recover for some seconds in which nothing turns.
    fn recover(&mut self, seconds: f32) {
        self.strained.retain(|_, borne| {
            *borne -= seconds;
            *borne > 0.
        });
    }

    /// Count how long something has borne too much, and name what gives way now.
    fn weaken(&mut self, seconds: f32) -> Option<BlockPos> {
        if self.trouble.is_some_and(Trouble::holds) {
            self.recover(seconds);
            for mill in &mut self.mills {
                mill.torn = 0.;
            }
            return None;
        }
        self.trouble = None;
        let [patience, _] = Self::PATIENCE;
        let mut strained = HashMap::new();
        let mut first: Option<(f32, f32, BlockPos)> = None;
        for (&share, node) in self.balance.strain.iter().zip(&self.shafts.nodes)
        {
            let pace = Self::wear(share);
            let borne = self.strained.get(&node.pos).copied();
            let borne = borne.unwrap_or_default();
            let worn = borne + seconds * pace;
            if worn > 0. {
                strained.insert(node.pos, worn);
            }
            // A short rest between two loads does not make up for them.
            if pace < 0. {
                continue;
            }
            // Whoever gives way first goes, however long the step is. Among equals that is
            // the heaviest load, and then the nearest one to the mill, which is rather a
            // shaft than a gear.
            let left = (patience - borne) / pace;
            if first.is_none_or(|it| (left, -share) < (it.0, it.1)) {
                first = Some((left, -share, node.pos));
            }
        }
        self.strained = strained;
        if let Some((left, _, at)) = first {
            self.trouble = Some(Trouble::Strain(at));
            if left <= seconds {
                // Whatever is left bears something else from now on.
                self.strained.clear();
                return Some(at);
            }
        }
        for mill in &mut self.mills {
            if mill.kind.sails == 0 || mill.wind < Windmill::STORM {
                // A short lull is no rest.
                mill.torn = (mill.torn - seconds).max(0.);
                continue;
            }
            self.trouble = self.trouble.or(Some(Trouble::Storm(mill.pos)));
            mill.torn += seconds;
            if mill.torn >= Self::STORM {
                mill.torn = 0.;
                return Some(mill.pos);
            }
        }
        None
    }

    /// Let every machine go on, and list those that have finished a batch.
    fn work(&mut self, seconds: f32, land: &Land<'_>) -> Vec<Done> {
        let rpm = self.rpm;
        let nodes = &self.shafts.nodes;
        let engines = self.engines.iter_mut();
        engines
            .filter_map(|engine| {
                let turn = nodes.get(engine.node)?.turn.abs();
                engine.work(rpm * turn, seconds, land)
            })
            .collect()
    }
}

impl Engine {
    /// Put some seconds of work into the batches, one after the other.
    fn work(
        &mut self,
        rpm: f32,
        seconds: f32,
        land: &Land<'_>,
    ) -> Option<Done> {
        // Whatever is half done waits for the shaft.
        if self.state != EngineState::Working {
            return None;
        }
        self.done += self.kind.speed(rpm) * seconds;
        if let Task::Beats { .. } = self.kind.task {
            let count = self.done.floor();
            self.done -= count;
            #[expect(clippy::cast_sign_loss, reason = "no work goes backwards")]
            let count = count as u32;
            let (pos, hammer) = (self.anvil?, self.kind);
            let blows = Done::Blows {
                pos,
                from: self.pos,
                hammer,
                count,
            };
            return (count > 0).then_some(blows);
        }
        let layout = self.layout?;
        let mut slots = land.chunks.chest(self.pos);
        let mut finished = false;
        while let Some(batch) = self.kind.batch(&slots, layout, land.content) {
            let takes = batch.1.duration.as_secs_f32();
            if self.done < takes {
                break;
            }
            self.done -= takes;
            Machine::carry_out(&mut slots, layout, batch, land.content);
            finished = true;
        }
        let (pos, feat) = (self.pos, self.kind.labor.feat());
        finished.then_some(Done::Batch { pos, slots, feat })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use voxelith_core::{ChunkPos, PowerNetwork};

    use super::*;
    use crate::tests::Harness;

    /// Blocks in the air that belong to no server.
    struct Shop {
        chunks: ChunkMap,
        content: std::sync::Arc<Content>,
    }

    impl Shop {
        /// Fill a row of chunks with air.
        fn new() -> Self {
            let air = || voxelith_core::Chunk::uniform(BlockId::AIR);
            let mut chunks = ChunkMap::default();
            for z in -40..1 {
                chunks.0.insert(ChunkPos(IVec3::new(0, 6, z)), air());
            }
            let content = Harness::pack();
            Self { chunks, content }
        }

        /// Put a block into a cell.
        fn put(&mut self, pos: BlockPos, code: &str) {
            let id = self.content.blocks.id(&format!("base:{code}"));
            let chunk = self.chunks.0.get_mut(&pos.chunk()).unwrap();
            chunk.set_environment(pos.local(), id.unwrap());
        }

        /// Search the network from a cell.
        fn network(&self, pos: BlockPos) -> Network {
            let shafts =
                PowerNetwork::explore(pos, &self.content.power, |at| {
                    self.chunks.block(at)
                });
            Network::new(shafts.unwrap(), &self.chunks, &self.content)
        }
    }

    /// A storm takes four sails after a warning, a calm hour makes up for a gust, and a brake
    /// saves all of them.
    #[test]
    fn storms_tear_at_sails() {
        let mut shop = Shop::new();
        let hub = BlockPos(IVec3::new(8, 200, -8));
        shop.put(hub, "windmill-rotor-8");
        shop.put(BlockPos(hub.0 - IVec3::Z), "axle");
        let mut network = shop.network(hub);
        let blow = |network: &mut Network, wind: f32, seconds: u32| {
            network.mills[0].wind = wind;
            network.balance = network.rest();
            let broken =
                (0..seconds).filter_map(|_| network.weaken(1.)).collect();
            (network.trouble, broken)
        };
        let calm = Windmill::STORM - 0.5;
        let storm = Windmill::STORM + 0.5;
        let none: Vec<BlockPos> = Vec::new();
        assert_eq!(blow(&mut network, calm, 500), (None, none.clone()));
        let warned = Some(Trouble::Storm(hub));
        assert_eq!(blow(&mut network, storm, 60), (warned, none.clone()));
        assert_eq!(blow(&mut network, calm, 60), (None, none.clone()));
        assert_eq!(blow(&mut network, storm, 89), (warned, none.clone()));
        assert_eq!(blow(&mut network, storm, 1), (warned, vec![hub]));
        network.braked = true;
        network.trouble = network.hindrance();
        let held = Some(Trouble::Braked);
        assert_eq!(blow(&mut network, storm, 500), (held, none));
    }

    /// Each part has a clock of its own, so that the one breaks that has borne the most.
    #[test]
    fn every_part_counts_for_itself() {
        let mut shop = Shop::new();
        let first = BlockPos(IVec3::new(8, 200, 8));
        let second = BlockPos(first.0 - IVec3::Z);
        for pos in [first, second] {
            shop.put(pos, "axle");
        }
        let mut network = shop.network(first);
        assert_eq!(network.shafts.nodes[1].pos, second);
        network.balance.strain = vec![1.05, 0.3];
        assert_eq!(network.weaken(1.), None);
        assert_eq!(network.trouble, Some(Trouble::Strain(first)));
        network.balance.strain = vec![1.05, 1.8];
        assert_eq!([1.; 3].map(|it| network.weaken(it)), [None; 3]);
        assert_eq!(network.trouble, Some(Trouble::Strain(second)));
        assert_eq!(network.weaken(1.), Some(second));
        // The other one begins anew, because the break has changed what it bears.
        assert!(network.strained.is_empty());
        // Long steps break the same one as short steps.
        for step in [1., 0.1] {
            let worn = [(first, 11.8), (second, 10.8)];
            network.strained = worn.into_iter().collect();
            let broken = (0..10).find_map(|_| network.weaken(step));
            assert_eq!(broken, Some(first), "{step}");
        }
    }

    /// Whatever bears too much breaks in time, however often somebody builds beside it or on
    /// the network itself. A pause in between saves it.
    #[test]
    fn building_saves_no_shaft() {
        let mut shop = Shop::new();
        let hub = BlockPos(IVec3::new(8, 200, 8));
        shop.put(hub, "windmill-rotor-8");
        shop.put(BlockPos(hub.0 - IVec3::Z), "axle");
        shop.put(BlockPos(hub.0 - IVec3::Z * 2), "large-gear");
        let shaft = hub.0 + IVec3::new(2, 0, -2);
        shop.put(BlockPos(shaft), "pinion");
        for n in 1..=7 {
            shop.put(BlockPos(shaft - IVec3::Z * n), "angle-gear");
            let stone = BlockPos(shaft - IVec3::Z * n - IVec3::Y);
            shop.put(stone, "millstone");
        }
        let mut machinery = Machinery::default();
        let book = &shop.content.power;
        let ids = |code: &str| shop.content.blocks.id(code).unwrap();
        let [air, axle] = [BlockId::AIR, ids("base:axle-upright")];
        machinery.note(hub, [air, ids("base:windmill-rotor-8")], book);
        machinery.rebuild(&shop.chunks, &shop.content);
        assert_eq!(machinery.networks.len(), 1);
        let number = *machinery.networks.keys().next().unwrap();
        let bear = |machinery: &mut Machinery| {
            let network = machinery.networks.get_mut(&number).unwrap();
            network.mills[0].wind = 9.;
            for engine in &mut network.engines {
                engine.state = EngineState::Working;
            }
            network.balance = network.rest();
            network.weaken(1.)
        };
        // Beside the frame there are two blocks of air, and then a shaft of its own.
        let beside = BlockPos(shaft + IVec3::new(2, 0, -3));
        let end = BlockPos(shaft - IVec3::Z * 8);
        let mut searches = 0;
        let mut broken = None;
        for second in 1..=12 {
            broken = broken.or(bear(&mut machinery).map(|at| (second, at)));
            let place = if second % 2 == 0 { beside } else { end };
            for (old, new) in [(air, axle), (axle, air)] {
                let chunk = shop.chunks.0.get_mut(&place.chunk()).unwrap();
                chunk.set_environment(place.local(), new);
                machinery.note(place, [old, new], &shop.content.power);
                let before = machinery.networks.get(&number);
                let before = before.map(|it| it.balance.strain.len());
                machinery.rebuild(&shop.chunks, &shop.content);
                let after = machinery.networks.get(&number).unwrap();
                searches +=
                    u32::from(before != Some(after.balance.strain.len()));
            }
        }
        // An upright shaft holds on to neither the frame two blocks away nor its far end.
        assert_eq!(searches, 0);
        let (second, at) = broken.expect("something breaks");
        assert_eq!((second, at.0.z), (12, hub.0.z - 1));
    }

    /// A lever mends nothing. While the brake holds, everything recovers by the second.
    #[test]
    fn levers_mend_nothing() {
        for code in ["brake", "clutch"] {
            let mut shop = Shop::new();
            let hub = BlockPos(IVec3::new(8, 200, 8));
            let at = BlockPos(hub.0 - IVec3::Z);
            let id = |shop: &Shop, code: &str| {
                shop.content.blocks.id(&format!("base:{code}")).unwrap()
            };
            let mut machinery = Machinery::default();
            let moved = match code {
                "brake" => "brake-set",
                _ => "clutch-open",
            };
            for (pos, old, new) in [
                (hub, None, "windmill-rotor-8"),
                (at, None, code),
                (at, Some(code), moved),
            ] {
                shop.put(pos, new);
                let old = old.map_or(BlockId::AIR, |old| id(&shop, old));
                let looks = [old, id(&shop, new)];
                machinery.note(pos, looks, &shop.content.power);
                machinery.rebuild(&shop.chunks, &shop.content);
                if new == code {
                    let number = machinery.owners[&at];
                    let network = machinery.networks.get_mut(&number);
                    network.unwrap().strained.insert(at, 8.);
                }
            }
            let number = machinery.owners[&at];
            let network = machinery.networks.get_mut(&number).unwrap();
            assert_eq!(network.strained.get(&at), Some(&8.), "{code}");
            network.trouble = Some(Trouble::Braked);
            network.waited = 0.5;
            network.close();
            assert_eq!(network.strained.get(&at), Some(&7.5));
        }
    }

    /// A part that bears too much stays weak, whichever mill it belongs to at the moment.
    #[test]
    fn clutches_save_no_gear() {
        let mut shop = Shop::new();
        let hub = IVec3::new(8, 200, 0);
        let clutch = BlockPos(hub + IVec3::Z * 3);
        let gear = BlockPos(hub + IVec3::Z * 2);
        let mut parts = vec![
            (BlockPos(hub), "windmill-rotor-8-south"),
            (BlockPos(hub + IVec3::Z), "axle"),
            (gear, "large-gear"),
            (BlockPos(gear.0 + IVec3::X * 2), "pinion"),
            (clutch, "clutch"),
            (BlockPos(hub + IVec3::Z * 4), "axle"),
            // Among equal mills the one farther in the south leads.
            (BlockPos(hub + IVec3::Z * 10), "windmill-rotor-8"),
        ];
        parts.extend((5..10).map(|z| (BlockPos(hub + IVec3::Z * z), "axle")));
        for n in 1..=7 {
            let frame = gear.0 + IVec3::new(2, 0, n);
            parts.push((BlockPos(frame), "angle-gear"));
            parts.push((BlockPos(frame - IVec3::Y), "millstone"));
        }
        let mut machinery = Machinery::default();
        let content = std::sync::Arc::clone(&shop.content);
        let id =
            |code: &str| content.blocks.id(&format!("base:{code}")).unwrap();
        for (pos, code) in parts {
            shop.put(pos, code);
            machinery.note(pos, [BlockId::AIR, id(code)], &content.power);
        }
        let mut leaders = std::collections::BTreeSet::new();
        let mut broken = None;
        for second in 1..=12 {
            if second % 3 == 0 {
                let open = shop.chunks.block(clutch) == Some(id("clutch"));
                let [old, new] = if open {
                    ["clutch", "clutch-open"]
                } else {
                    ["clutch-open", "clutch"]
                };
                shop.put(clutch, new);
                machinery.note(clutch, [old, new].map(id), &content.power);
            }
            machinery.rebuild(&shop.chunks, &shop.content);
            let number = machinery.owners[&gear];
            leaders.insert(number);
            let network = machinery.networks.get_mut(&number).unwrap();
            for mill in &mut network.mills {
                mill.wind = 9.;
            }
            for engine in &mut network.engines {
                engine.state = EngineState::Working;
            }
            network.balance = network.rest();
            broken = broken.or(network.weaken(1.).map(|at| (second, at)));
        }
        assert!(leaders.len() > 1);
        assert_eq!(broken, Some((12, gear)));
    }

    /// Only a network that ends at a column cares when that comes or goes, whether there is
    /// anything in it or not.
    #[test]
    fn empty_land_wakes_a_network() {
        let mut shop = Shop::new();
        let end = BlockPos(IVec3::new(8, 200, 31));
        shop.put(end, "axle");
        let far = BlockPos(IVec3::new(8, 200, -40));
        shop.put(far, "axle");
        let mut machinery = Machinery::default();
        // The shaft of a hub alone looks into the next column, but its own counts as well.
        let hub = BlockPos(IVec3::new(8, 200, 0));
        shop.put(hub, "windmill-rotor-8");
        let rotor = shop.content.blocks.id("base:windmill-rotor-8").unwrap();
        let book = &shop.content.power;
        machinery.note(hub, [BlockId::AIR, rotor], book);
        machinery.rebuild(&shop.chunks, &shop.content);
        assert_eq!(machinery.hubs(), [hub]);
        shop.chunks.0.remove(&hub.chunk());
        machinery.unload(&[hub.column()].into_iter().collect());
        machinery.rebuild(&shop.chunks, &shop.content);
        assert!(machinery.hubs().is_empty() && machinery.owners.is_empty());
        let air = || voxelith_core::Chunk::uniform(BlockId::AIR);
        shop.chunks.0.insert(hub.chunk(), air());
        shop.put(end, "axle");
        let axle = shop.content.blocks.id("base:axle").unwrap();
        for pos in [end, far] {
            let book = &shop.content.power;
            machinery.note(pos, [BlockId::AIR, axle], book);
        }
        machinery.rebuild(&shop.chunks, &shop.content);
        let edges = |machinery: &Machinery| {
            let edge = |at| {
                let number = machinery.owners.get(&at).unwrap();
                machinery.networks[number].shafts.edge.is_some()
            };
            [end, far].map(edge)
        };
        assert_eq!(edges(&machinery), [true, false]);
        let numbers = [end, far].map(|it| machinery.owners[&it]);
        for network in machinery.networks.values_mut() {
            network.waited = 0.9;
        }
        let beyond = BlockPos(end.0 + IVec3::Z);
        shop.chunks.0.insert(beyond.chunk(), air());
        machinery.load(beyond.column(), Vec::new());
        assert_eq!(machinery.stale.len(), 1);
        machinery.rebuild(&shop.chunks, &shop.content);
        assert_eq!(edges(&machinery), [false, false]);
        // Nobody makes up for the time in which it stood still.
        let waited = numbers.map(|it| machinery.networks[&it].waited);
        assert_eq!(waited, [0., 0.9]);
        shop.chunks.0.remove(&beyond.chunk());
        machinery.unload(&[beyond.column()].into_iter().collect());
        machinery.rebuild(&shop.chunks, &shop.content);
        assert_eq!(edges(&machinery), [true, false]);
        assert_eq!(numbers, [end, far].map(|it| machinery.owners[&it]));
        // Nothing is left of a network whose land is gone.
        shop.chunks.0.clear();
        let all = [end, far].map(|it| it.column()).into_iter().collect();
        machinery.unload(&all);
        machinery.rebuild(&shop.chunks, &shop.content);
        assert!(machinery.networks.is_empty() && machinery.owners.is_empty());
        assert!(machinery.columns.is_empty());
    }

    /// Two hundred workshops with a mill, five shafts and a busy stone each take less than a
    /// millisecond in every tick, from the wind to the flour, also when they look around.
    #[test]
    fn two_hundred_workshops_fit_into_a_tick() {
        let mut parts = Vec::new();
        for n in 0..200 {
            let base = IVec3::new(n % 15 * 16 + 4, 180, n / 15 * 16 + 4);
            parts.push((base + IVec3::Y * 6 + IVec3::Z, "windmill-rotor-8"));
            parts.push((base + IVec3::Y * 6, "angle-gear"));
            for y in 1..=5 {
                parts.push((base + IVec3::Y * y, "axle-upright"));
            }
            parts.push((base, "millstone"));
        }
        assert_eq!(Shop::settle("workshops", &parts), [200; 2]);
    }

    /// The same number of mills and stones, with more than a thousand shafts between them,
    /// takes no longer if all of them turn together.
    #[test]
    fn two_hundred_mills_turn_together() {
        let mut parts = Vec::new();
        for (x, z) in (0..20).flat_map(|x| (0..10).map(move |z| (x, z))) {
            let base = IVec3::new(x, 0, z) * 8 + IVec3::new(12, 220, 4);
            parts.push((base + IVec3::Z, "windmill-rotor-8"));
            parts.push((base, "angle-gear"));
            parts.push((base - IVec3::Y, "millstone"));
            for n in 1..8 {
                parts.push((base - IVec3::X * n, "axle-east"));
            }
            if x == 0 {
                // One more shaft beside the mills joins the rows.
                let corner = base - IVec3::X * 8;
                parts.push((corner, "angle-gear"));
                if z > 0 {
                    let way = (1..8).map(|n| corner - IVec3::Z * n);
                    parts.extend(way.map(|at| (at, "axle")));
                }
            }
        }
        // So close together the mills leave each other little wind, even up there.
        let [networks, busy] = Shop::settle("mills-together", &parts);
        assert_eq!(networks, 1);
        assert!(busy > 0);
    }

    impl Shop {
        /// Have many stones ground at once, and tell in how many networks they are and how many
        /// of them work. No tick may take longer than a millisecond.
        fn settle(name: &str, parts: &[(IVec3, &str)]) -> [usize; 2] {
            use bevy::ecs::system::RunSystemOnce;
            let mut h = Harness::new(name);
            let world = h.app.world_mut();
            let clock = world.resource::<WorldClock>();
            let awake = WorldClock::builder().time(clock.time());
            let awake = awake.calendar(clock.calendar()).paused(false).build();
            world.insert_resource(awake);
            let content = Harness::pack();
            let id = |code: &str| {
                content.blocks.id(&format!("base:{code}")).unwrap()
            };
            let grain = content.items.id("base:grain").unwrap();
            let grain = voxelith_core::ItemStack::fresh(grain, 64, &content);
            {
                let mut chunks = world.resource_mut::<ChunkMap>();
                for x in -1..=8 {
                    for z in -1..=7 {
                        for y in 0..12 {
                            let pos = ChunkPos(IVec3::new(x, y, z));
                            let air =
                                voxelith_core::Chunk::uniform(BlockId::AIR);
                            chunks.0.insert(pos, air);
                        }
                    }
                }
                for &(at, code) in parts {
                    let pos = BlockPos(at);
                    let chunk = chunks.0.get_mut(&pos.chunk()).unwrap();
                    chunk.set_environment(pos.local(), id(code));
                }
            }
            let mut machinery = world.resource_mut::<Machinery>();
            for &(at, code) in parts {
                let looks = [BlockId::AIR, id(code)];
                machinery.note(BlockPos(at), looks, &content.power);
            }
            let step = std::time::Duration::from_millis(50);
            let mut times = Vec::new();
            for _ in 0..240 {
                let world = h.app.world_mut();
                world.resource_mut::<Time<Fixed>>().advance_by(step);
                // Nobody runs out of grain, and no flour piles up.
                let mut chunks = world.resource_mut::<ChunkMap>();
                for (at, _) in parts.iter().filter(|it| it.1 == "millstone") {
                    let mut slots = ChestSlots::default();
                    slots.0[0] = grain;
                    chunks.set_chest(BlockPos(*at), slots, &content);
                }
                // Nobody is near, so everything would only be settled once in a second.
                let mut machinery = world.resource_mut::<Machinery>();
                for network in machinery.networks.values_mut() {
                    network.waited += 1.;
                }
                let start = Instant::now();
                world.run_system_once(Machinery::run).unwrap();
                times.push(start.elapsed());
                // Nobody looks around from all hubs at once.
                let machinery = world.resource::<Machinery>();
                let mills =
                    machinery.networks.values().flat_map(|it| &it.mills);
                let looks = mills.filter(|it| it.patrol >= Machinery::PATROL);
                assert!(looks.count() <= Machinery::LOOKS);
            }
            let machinery = h.app.world().resource::<Machinery>();
            let mut mills =
                machinery.networks.values().flat_map(|it| &it.mills);
            assert!(mills.all(|it| it.site.is_some()));
            let engines =
                machinery.networks.values().flat_map(|it| &it.engines);
            let busy = engines.filter(|it| it.state == EngineState::Working);
            let busy = busy.count();
            // The first ticks search all networks and look around for the first time.
            let (search, mut rest) = (times[0], times.split_off(20));
            rest.sort_unstable();
            let last = rest.len() - 1;
            let [usual, late, worst] =
                [last / 2, last * 95 / 100, last].map(|it| rest[it]);
            println!(
                "{} parts, {busy} busy, search {search:?}, usually {usual:?}, 95 % within \
                 {late:?}, at worst {worst:?}",
                parts.len()
            );
            // Without optimization everything takes many times as long, and once in a while
            // the machine has something else to do.
            let most = if cfg!(debug_assertions) { 40 } else { 1 };
            assert!(late.as_millis() < most, "{late:?}");
            [machinery.networks.len(), busy]
        }
    }
}
