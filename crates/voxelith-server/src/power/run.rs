//! Follow the wind and the work of every network, step by step.
use std::{cell::Cell, sync::Arc};

use bevy::{
    ecs::system::SystemParam,
    math::{DVec3, Vec3Swizzles},
    platform::collections::HashMap,
    prelude::*,
};
use bevy_replicon::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_climate::{GameTime, Latitude, Season, WeatherInstant};
use voxelith_core::{
    AnvilView, Balance, Barrel, BlockId, BlockPos, ChestSlots, Content, Drive,
    Feat, FireState, ItemStack, Load, Machine, PartKind, PowerLand,
    PowerNetwork, PowerNode, Task, Trouble, WindSite, Windmill, approach,
};
use voxelith_protocol::{EngineState, Noise, PlayerPose, ShaftBreak};

use super::{Engine, Machinery, Network, Piece, Yard, water::Paddle};
use crate::{
    ChunkMap, ColumnLoader, DropSpawn, PlayerInventory, WorldClock, WorldRules,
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
    breaks: MessageWriter<'w, ToClients<ShaftBreak>>,
}

/// The land and the sky around the mills at one moment.
#[derive(TypedBuilder)]
pub(super) struct Land<'a> {
    pub(super) chunks: &'a ChunkMap,
    pub(super) content: &'a Content,
    pub(super) loader: &'a ColumnLoader,
    pub(super) environment: &'a Environment,
    pub(super) time: GameTime,
    pub(super) instant: WeatherInstant<'a>,
    /// Every hub with sails.
    hubs: &'a [BlockPos],
    /// How many cells somebody has read on the way of the water, which ends a tick early.
    #[builder(default)]
    pub(super) reads: Cell<usize>,
}

/// What a machine has got done.
#[expect(
    clippy::large_enum_variant,
    reason = "it only lives until the end of the step"
)]
pub(super) enum Done {
    Batch {
        pos: BlockPos,
        /// All that is in the machine now.
        slots: ChestSlots,
        /// The barrel below it, if anything has run in there.
        tub: Option<Barrel>,
        /// What players learn from it.
        feat: Feat,
        /// Another kind of machine works on the same network.
        mixed: bool,
    },
    /// A hammer has come down on an anvil so many times.
    Blows {
        pos: BlockPos,
        /// Where the hammer itself is.
        from: BlockPos,
        hammer: Machine,
        count: u32,
    },
    /// Bellows have blown into the coals of this forge.
    Draft { from: BlockPos, forge: BlockPos },
    /// A pump has lifted water into a channel for some seconds.
    Lift { from: BlockPos },
}

impl Machinery {
    /// So near a player everything is settled ten times in a second, and anywhere else once.
    const NEAR: f64 = 64.;
    const PACE: [f32; 2] = [0.1, 1.];
    /// The seconds between two looks at the land around a hub.
    pub(super) const PATROL: f32 = 3.;
    /// One tick looks around from so many hubs at most. The others wait for their turn.
    pub(super) const LOOKS: usize = 16;
    /// Whoever is so near counts as somebody who has built it.
    const WITNESS: f64 = 64.;

    /// Pass one step of time over all networks.
    pub(crate) fn run(
        mut terrain: TerrainWriter<'_, '_>,
        mut environment: ResMut<'_, Environment>,
        (clock, fixed, rules): (
            Res<'_, WorldClock>,
            Res<'_, Time<Fixed>>,
            Res<'_, WorldRules>,
        ),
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
        let frayed = std::mem::take(&mut machinery.frayed);
        if !frayed.is_empty() {
            for pos in frayed {
                if let Some(strap) = terrain.untie(pos) {
                    let drop = DropSpawn::at_block(pos, strap);
                    terrain.drops.writer.write(drop);
                }
            }
            // The next step searches these networks again.
            return;
        }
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
        let mut cares = Vec::new();
        let wheels;
        let flips = {
            let land = Land::builder()
                .chunks(chunks)
                .content(&registry.0)
                .loader(&loader)
                .environment(&environment)
                .time(time)
                .instant(environment.simulation.model.weather(&time))
                .hubs(&hubs)
                .build();
            wheels = machinery.look_around(fixed.delta_secs(), &land);
            for number in &due {
                let Some(network) = machinery.networks.get_mut(number) else {
                    continue;
                };
                let seconds = std::mem::take(&mut network.waited);
                let seconds = network.settle(seconds, &land);
                breaks.extend(network.weaken(seconds));
                worked.extend(network.work(seconds, &land));
                if rules.wear {
                    cares.extend(network.care(seconds, &land));
                }
            }
            let yard = Yard {
                chunks,
                content: &registry.0,
            };
            let flips = machinery.flips(fixed.delta_secs(), &due, &yard);
            [flips, machinery.pour(&land)].concat()
        };
        for done in worked {
            match done {
                Done::Batch {
                    pos,
                    slots,
                    tub,
                    feat,
                    mixed,
                } => {
                    if let Some(barrel) = tub {
                        let below = BlockPos(pos.0 - IVec3::Y);
                        terrain.set_barrel(below, barrel);
                    }
                    terrain.chunks.set_chest(pos, slots, &terrain.registry.0);
                    around.notice(pos, feat);
                    if mixed {
                        around.notice(pos, Feat::Workshop);
                    }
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
                        // A plate is no ingot, and no reason to praise the smelter.
                        let metal = terrain.registry.0.metals.get(made.item);
                        if let Some(metal) = metal {
                            let baked = metal.is_baked();
                            let feat =
                                if baked { Feat::Steel } else { Feat::Helve };
                            around.notice(pos, feat);
                        }
                    }
                },
                Done::Draft { from, forge } => {
                    if let Some((FireState::Forge(coals), dirty)) =
                        terrain.chunks.fire_mut(forge)
                    {
                        coals.blow(Engine::DRAFT, time.total_hours);
                        *dirty = true;
                        around.notice(from, Feat::Draft);
                    }
                },
                Done::Lift { from } => around.notice(from, Feat::Pump),
            }
        }
        for [top, foot] in terrain.machinery.drain() {
            if terrain.siphon(&mut environment, &loader, [top, foot]) {
                around.notice(top, Feat::Pump);
            }
        }
        for wheel in wheels {
            around.notice(wheel, Feat::Wheel);
        }
        terrain.look_after(&mut environment, cares, time);
        for it in breaks {
            if let Some(news) = terrain.wreck(&mut environment, it) {
                let at = it.pos.0.as_dvec3() + 0.5;
                around.voices.noise(news.noise, at);
                around.tell(news);
            }
        }
        for pos in flips {
            let next = terrain.block(pos).and_then(|block| {
                let power = &terrain.registry.0.power;
                let next = power.next(block)?;
                let lifts = power.machine(next).is_some_and(Machine::lifts);
                Some(((pos, next.into()), lifts))
            });
            // It can have broken in the same step.
            if let Some((next, lifts)) = next {
                tracing::debug!("the part at {pos:?} changes by itself");
                let since = terrain.tended(pos);
                terrain.commit(&mut environment, &[next]);
                // Water makes a pump no younger, if it wears at all.
                if let Some(hour) = since.filter(|_| lifts) {
                    terrain.tend(pos, hour);
                }
                // Water only comes and goes, and nothing shifts.
                if !lifts {
                    let at = pos.0.as_dvec3() + 0.5;
                    around.voices.noise(Noise::Shift, at);
                }
            }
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
    /// them in each tick, however many hang together. The same goes for the channels around water
    /// wheels. Lists those of these that turn.
    fn look_around(&mut self, seconds: f32, land: &Land<'_>) -> Vec<BlockPos> {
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
        self.look_down(seconds, land);
        self.look_for_water(seconds, land)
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
    /// one can have been faster. Return the ingot or the plate that this has finished, or nothing
    /// if no blow has met any work.
    fn beat(
        &mut self,
        pos: BlockPos,
        hammer: &Machine,
        count: u32,
    ) -> Option<Option<ItemStack>> {
        let content = Arc::clone(&self.registry.0);
        let metal = self.chunks.anvil(pos).copied();
        let anvil = content.anvil(self.block(pos)?, metal)?;
        let piece = hammer.beats(&anvil)?;
        let (shape, begun) = piece.shape?;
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
            item: piece.billet,
            load: Some(Load::Billet(billet)),
            ..metal
        });
        self.set_anvil(pos, rest);
        let made = || shape.made(&content);
        Some(is_done.then(made).flatten())
    }
}

impl Bystanders<'_, '_> {
    /// Tell everybody what has broken. Whoever has the network in sight can use that, however far
    /// away it is.
    fn tell(&mut self, message: ShaftBreak) {
        let targets = SendTargets::CLIENTS_ONLY;
        self.breaks.write(ToClients { targets, message });
    }

    /// Refresh the screens of those who look into a machine, and tell its work to everybody
    /// around. Only the first time counts for each of them.
    pub(crate) fn notice(&mut self, pos: BlockPos, feat: Feat) {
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
    /// Take away what has borne too much: the sails of a mill four by four, a chain, or else
    /// the whole part, which falls down where it was. Of a gear only some wood is left. Say
    /// what is gone now, unless it was gone already.
    fn wreck(
        &mut self,
        environment: &mut Environment,
        Piece { pos, chain }: Piece,
    ) -> Option<ShaftBreak> {
        let block = self.block(pos)?;
        let yard = Yard {
            chunks: &self.chunks,
            content: &self.registry.0,
        };
        let news = ShaftBreak::builder().pos(pos).block(block);
        if chain {
            tracing::info!("the chain at {pos:?} broke");
            let end = yard.strap(pos).map(|it| BlockPos(pos.0 + it.way));
            if let Some(strap) = self.untie(pos) {
                self.drops.writer.write(DropSpawn::at_block(pos, strap));
            }
            let news = news.columns(self.machinery.columns_of(pos));
            let near = std::iter::once(pos).chain(end).collect();
            return Some(news.noise(Noise::Chain).near(near).build());
        }
        let near = PowerNetwork::joined(pos, &yard.content.power, &yard);
        let mut near: Vec<_> = near.collect();
        let news = news.columns(self.machinery.columns_of(pos));
        let content = &self.registry.0;
        let part = content.power.part(block);
        let mill = part.is_some_and(|it| matches!(it.kind, PartKind::Rotor(_)));
        // Hands take the sails off in the same steps, but get to keep them. For worn ones and
        // those below snow they do something else first.
        let whole = content.power.mended(block).unwrap_or(block);
        let bare = mill
            .then(|| content.processing.find(whole, None, &content.items))
            .flatten()
            .and_then(|process| process.next(whole, &content.blocks));
        // The other sails stay as old as they are.
        let power = &content.power;
        let worn = |whole| power.wears(whole).map(|it| it.into);
        let bare = bare.map(|bare| {
            let is_worn = worn(whole) == Some(block);
            worn(bare).filter(|_| is_worn).unwrap_or(bare)
        });
        let since = bare.and_then(|_| self.tended(pos));
        tracing::info!(
            "the {} at {pos:?} broke",
            content.blocks.def(block).map_or("part", |def| &def.code)
        );
        // A hub stays where it is, and may stand alone.
        near.extend(bare.map(|_| pos));
        let news = news.near(near);
        let left = bare.unwrap_or(BlockId::AIR);
        let scrap = content.power.scrap(block);
        let stripped = !scrap.is_empty();
        for &(item, count) in scrap {
            if let Some(stack) = ItemStack::fresh(item, count, content) {
                self.drops.writer.write(DropSpawn::at_block(pos, stack));
            }
        }
        if bare.is_none() && !stripped {
            self.spill(pos, left.into(), pos, None, true);
        }
        self.commit(environment, &[(pos, left.into())]);
        if let Some(hour) = since {
            self.tend(pos, hour);
        }
        let noise = if stripped { Noise::Strip } else { Noise::Snap };
        Some(news.noise(noise).build())
    }
}

impl Land<'_> {
    /// Look at the anvil in front of a hammer.
    fn anvil(&self, engine: &Engine) -> Option<AnvilView<'_>> {
        let at = engine.ahead?;
        let metal = self.chunks.anvil(at).copied();
        self.content.anvil(self.chunks.block(at)?, metal)
    }

    /// Tell whether a hammer finds metal that it can work on.
    fn hammered(&self, engine: &Engine) -> EngineState {
        let anvil = self.anvil(engine);
        let bloom = anvil.and_then(|it| {
            let piece = engine.kind.beats(&it)?;
            Some(piece.metal.is_soft(&it.metal?, self.time.total_hours))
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
                    (engine.done, engine.spent) = (0., false);
                }
                continue;
            }
            if let Some(pump) = engine.pump {
                engine.follow_water(pump);
                continue;
            }
            if engine.kind.task == Task::Blow {
                engine.state = land.fanned(engine);
                continue;
            }
            let Some(bench) = land.bench(engine) else {
                continue;
            };
            let slots = bench.slots;
            let batch = engine.kind.batch(&bench, land.content);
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
                None => {
                    engine.spent = false;
                    land.lacks_tub(engine, &bench)
                },
            };
        }
        if !std::mem::replace(&mut self.clear, true) {
            let cells = |it: &PowerNode| it.swept().find(|&at| land.fills(at));
            let blocked = self.sweeping().find_map(cells);
            self.blocked = blocked;
        }
        let held = self.trouble.is_some_and(Trouble::holds);
        self.trouble = self.hindrance();
        let passed = seconds;
        let seconds = if held && self.trouble.is_none() {
            0.
        } else {
            seconds
        };
        if self.trouble.is_some_and(Trouble::holds) {
            // Whatever still turns only runs out.
            for engine in &mut self.engines {
                if engine.state == EngineState::Working {
                    engine.state = EngineState::Held;
                }
            }
        }
        let seconds = self.turn(seconds);
        // Only now it is clear which pumps get enough power.
        self.count_lulls(passed);
        seconds
    }

    /// Find out where the network comes to rest, and come nearer to that. Return the seconds
    /// that count. Whatever a freewheel is about to let go of does nothing any more, because the
    /// front of that must not turn it back.
    fn turn(&mut self, seconds: f32) -> f32 {
        self.balance = self.rest();
        if !self.balance.loose.is_empty() {
            return 0.;
        }
        self.ease(seconds);
        seconds
    }

    /// Come nearer to the speed at which everything is at rest. Flywheels make that slower.
    fn ease(&mut self, seconds: f32) {
        let [quick, slow] = Self::EASE;
        let ease = if self.trouble.is_some() { quick } else { slow };
        let ease = ease * (1. + self.balance.heft);
        let before = self.rpm;
        self.rpm += (self.balance.speed - self.rpm) * approach(seconds, ease);
        // Nobody waits for the very end of a stop.
        if self.balance.speed <= 0. && self.rpm < 0.2 {
            self.rpm = 0.;
        }
        self.advance(before, seconds);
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
            let still = Balance::builder().loaded(0.);
            return still.heft(self.shafts.heft).build();
        }
        let drives = self.mills.iter().map(|mill| Drive {
            node: mill.node,
            stall: mill.kind.stall(mill.wind),
            free: mill.kind.free_rpm(mill.wind),
        });
        let drives = drives.chain(self.wheels.iter().map(Paddle::drive));
        let drives: Vec<_> = drives.collect();
        let busy = self.engines.iter_mut();
        let mut busy: Vec<_> =
            busy.filter(|it| it.state == EngineState::Working).collect();
        let (nodes, rpm) = (&self.shafts.nodes, self.rpm);
        let wheels = self.shafts.heft > 0.;
        let pulls = busy.iter().map(|it| it.kind.pull(it.node));
        let pulls: Vec<_> = pulls.collect();
        let mut balance = self.shafts.balance(&drives, &pulls);
        let mut states = vec![EngineState::Working; busy.len()];
        let slipped = balance.slipped.iter().map(|it| it.0).collect();
        for (places, state) in [
            (&balance.shed, EngineState::Slow),
            (&slipped, EngineState::Slipping),
        ] {
            for &place in places {
                if let Some(here) = states.get_mut(place) {
                    *here = state;
                }
            }
        }
        // What the wind can do decides about the work, whatever the speed is, so that nothing ever
        // comes and goes in the same wind. A flywheel only keeps the others at work until the
        // shaft really is too slow, and only once. Afterwards they wait until it goes without.
        let mut extras = Vec::new();
        for (place, (engine, state)) in busy.iter_mut().zip(&states).enumerate()
        {
            let turn = nodes.get(engine.node).map_or(0., |it| it.turn.abs());
            engine.spent &= *state != EngineState::Working;
            if *state == EngineState::Working {
                continue;
            }
            let runs = engine.kind.runs_at(rpm * turn);
            if wheels && !engine.spent && runs {
                extras.push(place);
            } else {
                engine.spent = true;
            }
        }
        let helped = (!extras.is_empty()).then(|| self.shafts.runs_out());
        extras.retain(|&place| {
            let node = pulls.get(place).map(|it| it.node);
            let helps = helped.as_ref().zip(node);
            let helps = helps.and_then(|(helped, at)| helped.get(at).copied());
            let helps = helps.unwrap_or_default();
            if let Some(engine) = busy.get_mut(place) {
                engine.spent |= !helps;
            }
            helps
        });
        while !extras.is_empty() {
            let stays = states.iter().enumerate().filter(|&(place, state)| {
                *state == EngineState::Working || extras.contains(&place)
            });
            let stays: Vec<_> = stays.map(|it| it.0).collect();
            let some = stays.iter().filter_map(|place| {
                let mut pull = *pulls.get(*place)?;
                // The shaft is fast enough for them now.
                pull.least = 0.;
                pull.rank = u8::from(extras.contains(place));
                Some(pull)
            });
            let some: Vec<_> = some.collect();
            let mut coast = self.shafts.coast(rpm, &drives, &some);
            // Nobody goes on whose strap is too weak, or whom only something in front of a
            // freewheel could help.
            let behind = self.shafts.behind(&coast.loose);
            let gone = |place: usize| {
                let mut slipped = coast.slipped.iter();
                let node = pulls.get(place).map(|it| it.node);
                slipped.any(|it| stays.get(it.0) == Some(&place))
                    || node.and_then(|it| behind.get(it)).is_some_and(|it| *it)
            };
            let before = extras.len();
            extras.retain(|&place| {
                let is_gone = gone(place);
                if let Some(engine) = busy.get_mut(place) {
                    engine.spent |= is_gone;
                }
                !is_gone
            });
            if extras.len() < before {
                continue;
            }
            for place in &extras {
                if let Some(state) = states.get_mut(*place) {
                    *state = EngineState::Working;
                }
            }
            // Nobody gets faster by more work, and all straps that slip still do.
            coast.speed = coast.speed.min(balance.speed);
            coast.loaded = balance.loaded;
            coast.loose.clone_from(&balance.loose);
            coast.slipped.clone_from(&balance.slipped);
            coast.slipped.retain(|it| !extras.contains(&it.0));
            balance = coast;
            break;
        }
        for (engine, state) in busy.iter_mut().zip(states) {
            engine.state = state;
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
        self.count_lulls(seconds);
        if self.trouble.is_some_and(Trouble::holds) {
            self.recover(seconds);
            return;
        }
        let pieces: Vec<_> = self.pieces().collect();
        for (piece, share, _) in pieces {
            if let Some(borne) = self.strained.get_mut(&piece) {
                *borne = (*borne + seconds * Self::wear(share)).max(0.);
            }
        }
        let nodes = &self.shafts.nodes;
        for engine in &mut self.engines {
            if let Some(node) = nodes.get(engine.node)
                && engine.state == EngineState::Working
                && !matches!(engine.kind.task, Task::Beats { .. })
            {
                let rpm = self.rpm * node.turn.abs();
                engine.done += engine.kind.speed(rpm) * seconds;
            }
        }
        self.advance(self.rpm, seconds);
    }

    /// Turn for some seconds on the way from an old speed to the present one, and let every
    /// hammer at work count the cams that go by. Below its least speed the arm does not come up,
    /// so only the time above that counts.
    fn advance(&mut self, before: f32, seconds: f32) {
        let start = self.turned;
        // The first part has turned so often after some share of the time.
        let after = |part: f32| {
            let mean = before + (self.rpm - before) * part / 2.;
            start + f64::from(mean * part * seconds / 60.)
        };
        for engine in &mut self.engines {
            let turn = self.shafts.nodes.get(engine.node);
            let turn = turn.map_or(0., |it| it.turn.abs());
            let [old, new] = [before, self.rpm].map(|it| it * turn);
            let least = (engine.kind.least_rpm - old) / (new - old);
            let part = match [old, new].map(|it| engine.kind.runs_at(it)) {
                [true, true] => [0., 1.],
                [true, false] => [0., least],
                [false, true] => [least, 1.],
                [false, false] => continue,
            };
            if engine.state != EngineState::Working {
                continue;
            }
            let [old, new] = part.map(|it| {
                engine.kind.strokes(after(it) * f64::from(turn)).floor()
            });
            engine.done += (new - old) as f32;
        }
        self.turned = after(1.);
    }

    /// Let everything recover for some seconds in which nothing turns.
    fn recover(&mut self, seconds: f32) {
        self.strained.retain(|_, borne| {
            *borne -= seconds;
            *borne > 0.
        });
    }

    /// List everything that can break with what it bears, as a share of what it stands, and how
    /// to call it when that is too much.
    fn pieces(&self) -> impl Iterator<Item = (Piece, f32, Trouble)> {
        let nodes = &self.shafts.nodes;
        let parts = nodes.iter().zip(&self.balance.strain);
        let parts = parts.map(|(node, &share)| {
            let (pos, chain) = (node.pos, false);
            (Piece { pos, chain }, share, Trouble::Strain(pos))
        });
        let chains = self.balance.links.iter().filter_map(|&(at, share)| {
            let node = nodes.get(at)?;
            let strap = node.strap.filter(|it| !it.slips)?;
            let (pos, chain) = (strap.owner(node.pos), true);
            Some((Piece { pos, chain }, share, Trouble::Taut(pos)))
        });
        parts.chain(chains)
    }

    /// Count how long something has borne too much, and name what gives way now.
    fn weaken(&mut self, seconds: f32) -> Option<Piece> {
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
        let mut first: Option<(f32, f32, Piece, Trouble)> = None;
        for (piece, share, trouble) in self.pieces() {
            let pace = Self::wear(share);
            let borne = self.strained.get(&piece).copied();
            let borne = borne.unwrap_or_default();
            let worn = borne + seconds * pace;
            if worn > 0. {
                strained.insert(piece, worn);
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
                first = Some((left, -share, piece, trouble));
            }
        }
        self.strained = strained;
        if let Some((left, _, piece, trouble)) = first {
            self.trouble = Some(trouble);
            if left <= seconds {
                // Whatever is left bears something else from now on.
                self.strained.clear();
                return Some(piece);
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
                return Some(Piece {
                    pos: mill.pos,
                    chain: false,
                });
            }
        }
        if let Some(belt) = self.balance.slipping().first()
            && let Some(node) = self.shafts.nodes.get(*belt)
        {
            self.trouble = self.trouble.or(Some(Trouble::Slip(node.pos)));
        }
        None
    }

    /// Let every machine go on, and list those that have finished a batch.
    fn work(&mut self, seconds: f32, land: &Land<'_>) -> Vec<Done> {
        let rpm = self.rpm;
        let nodes = &self.shafts.nodes;
        let busy = self.engines.iter().filter(|it| {
            let turn = nodes.get(it.node).map_or(0., |it| it.turn.abs());
            it.state == EngineState::Working && it.kind.runs_at(rpm * turn)
        });
        let mut labors = busy.map(|it| it.kind.labor);
        let first = labors.next();
        let mixed = labors.any(|it| Some(it) != first);
        let engines = self.engines.iter_mut();
        engines
            .filter_map(|engine| {
                let turn = nodes.get(engine.node)?.turn.abs();
                engine.work(rpm * turn, (seconds, mixed), land)
            })
            .collect()
    }
}

impl Engine {
    /// Put some seconds of work into the batches, one after the other.
    fn work(
        &mut self,
        rpm: f32,
        (seconds, mixed): (f32, bool),
        land: &Land<'_>,
    ) -> Option<Done> {
        // Whatever is half done waits for the shaft.
        if self.state != EngineState::Working {
            return None;
        }
        if let Task::Beats { .. } = self.kind.task {
            let count = self.done.floor();
            self.done -= count;
            #[expect(clippy::cast_sign_loss, reason = "no work goes backwards")]
            let count = count as u32;
            let (pos, hammer) = (self.ahead?, self.kind);
            let blows = Done::Blows {
                pos,
                from: self.pos,
                hammer,
                count,
            };
            return (count > 0).then_some(blows);
        }
        self.done += self.kind.speed(rpm) * seconds;
        if let Task::Blow | Task::Lift { .. } = self.kind.task {
            // A shaft that still gathers speed moves neither air nor water.
            return self.kind.runs_at(rpm).then(|| self.serve(land)).flatten();
        }
        let mut bench = land.bench(self)?;
        let before = bench.tub;
        let mut finished = false;
        while let Some(batch) = self.kind.batch(&bench, land.content) {
            let takes = batch.1.duration.as_secs_f32();
            if self.done < takes {
                break;
            }
            self.done -= takes;
            bench.carry_out(batch, land.content);
            finished = true;
        }
        let (pos, feat) = (self.pos, self.kind.labor.feat());
        finished.then_some(Done::Batch {
            pos,
            slots: bench.slots,
            tub: bench
                .tub
                .filter(|_| bench.tub != before)
                .map(|it| it.barrel),
            feat,
            mixed,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use voxelith_core::{CellNote, ChunkPos, PowerNetwork, Strap, Strung};

    use super::*;
    use crate::power::Yard;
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

        /// Look at the blocks like a shaft.
        fn yard(&self) -> Yard<'_> {
            Yard {
                chunks: &self.chunks,
                content: &self.content,
            }
        }

        /// Hang a strap up between two pulleys.
        fn tie(&mut self, at: IVec3, way: IVec3, code: &str) {
            let item = self.content.items.id(&format!("base:{code}")).unwrap();
            let count = Strap::pieces(way);
            let stack = ItemStack::fresh(item, count, &self.content).unwrap();
            for (at, way) in [(at, way), (at + way, -way)] {
                let pos = BlockPos(at);
                let chunk = self.chunks.0.get_mut(&pos.chunk()).unwrap();
                let note = CellNote::Strap(Strung { way, stack });
                chunk.set_note(pos.local(), Some(note));
            }
        }

        /// Search the network from a cell.
        fn network(&self, pos: BlockPos) -> Network {
            let yard = self.yard();
            let shafts = PowerNetwork::explore(pos, &self.content.power, &yard);
            let shafts = shafts.unwrap();
            assert_eq!(shafts.edge, None);
            Network::new(shafts, &self.chunks, &self.content)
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
            let broken = (0..seconds).filter_map(|_| network.weaken(1.));
            let broken: Vec<_> = broken.map(|it| it.pos).collect();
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
        let whole = |pos| Piece { pos, chain: false };
        assert_eq!(network.weaken(1.), Some(whole(second)));
        // The other one begins anew, because the break has changed what it bears.
        assert!(network.strained.is_empty());
        // Long steps break the same one as short steps.
        for step in [1., 0.1] {
            let worn = [(whole(first), 11.8), (whole(second), 10.8)];
            network.strained = worn.into_iter().collect();
            let broken = (0..10).find_map(|_| network.weaken(step));
            assert_eq!(broken, Some(whole(first)), "{step}");
        }
    }

    /// Hammers follow the angle of their shaft, so that two of them with half a stroke between
    /// their cams take turns, however long the steps are.
    #[test]
    #[expect(clippy::cast_sign_loss, reason = "no hammer takes a blow back")]
    fn hammers_take_turns() {
        for step in [0.1, 0.05, 0.5] {
            let mut shop = Shop::new();
            let first = BlockPos(IVec3::new(8, 200, 8));
            let second = BlockPos(first.0 - IVec3::X);
            shop.put(first, "helve-hammer");
            shop.put(second, "helve-hammer-late");
            let mut network = shop.network(first);
            network.rpm = 10.;
            // No cam stands right at the arm, where the last digit of a sum would decide.
            network.turned = 0.01;
            for engine in &mut network.engines {
                engine.state = EngineState::Working;
            }
            let mut blows = Vec::new();
            let mut time = 0_f64;
            while time < 20. {
                network.advance(network.rpm, step as f32);
                time += step;
                for engine in &mut network.engines {
                    let count = engine.done.floor();
                    engine.done -= count;
                    let blow = (time, engine.pos);
                    blows.extend(std::iter::repeat_n(blow, count as usize));
                }
            }
            // Three cams at ten turns in a minute give ten blows of each.
            for pos in [first, second] {
                let own = blows.iter().filter(|it| it.1 == pos).count();
                assert!((9..=11).contains(&own), "{own} in steps of {step}");
            }
            // One comes a second after the other, and never both at once.
            for pair in blows.windows(2) {
                let [(before, one), (after, other)] = pair else {
                    continue;
                };
                assert_ne!(one, other, "{step}");
                assert!((after - before - 1.).abs() < step + 1e-6, "{pair:?}");
            }
        }
    }

    /// A flywheel makes a network slow to start and to stop, and keeps a machine at work for a
    /// while that the wind can no longer turn. Afterwards that waits for enough wind.
    #[test]
    fn flywheels_carry_on() {
        let run = |wheel: &str| {
            let mut shop = Shop::new();
            let hub = BlockPos(IVec3::new(8, 200, 8));
            for (z, code) in
                ["windmill-rotor-8", "gearbox-high", wheel, "angle-gear"]
                    .into_iter()
                    .enumerate()
            {
                shop.put(BlockPos(hub.0 - IVec3::Z * z as i32), code);
            }
            let saw = BlockPos(hub.0 + IVec3::new(1, 0, -3));
            shop.put(saw, "frame-saw");
            let mut network = shop.network(hub);
            let mut step = |wind: f32, seconds: f32| {
                network.mills[0].wind = wind;
                network.engines[0].state = EngineState::Working;
                network.balance = network.rest();
                network.ease(seconds);
                (network.engines[0].state, network.rpm)
            };
            let start = step(8., 2.).1;
            for _ in 0..200 {
                step(8., 1.);
            }
            assert_eq!(step(8., 1.).0, EngineState::Working);
            // In this wind the saw is too much from the start.
            let mut lasts = 0;
            while step(2.6, 1.).0 == EngineState::Working {
                lasts += 1;
                assert!(lasts < 300);
            }
            for _ in 0..100 {
                assert_eq!(step(2.6, 1.).0, EngineState::Slow);
            }
            assert_eq!(step(8., 1.).0, EngineState::Working);
            (start, lasts)
        };
        let [bare, heavy] = ["axle", "flywheel"].map(run);
        assert!(heavy.0 < bare.0 / 3., "{bare:?} {heavy:?}");
        assert!(bare.1 == 0 && heavy.1 > 8, "{bare:?} {heavy:?}");
    }

    /// The brake with the flyballs holds on its own from the storm to the calm after it, and
    /// changes only once at a time.
    #[test]
    fn storms_set_their_brake() {
        let mut shop = Shop::new();
        let hub = BlockPos(IVec3::new(8, 200, 8));
        let brake = BlockPos(hub.0 - IVec3::Z);
        let mut machinery = Machinery::default();
        let content = Arc::clone(&shop.content);
        let id =
            |code: &str| content.blocks.id(&format!("base:{code}")).unwrap();
        for (pos, code) in [(hub, "windmill-rotor-8"), (brake, "storm-brake")] {
            shop.put(pos, code);
            machinery.note(pos, [BlockId::AIR, id(code)], &content.power);
        }
        machinery.rebuild(&shop.chunks, &content);
        let mut looks = Vec::new();
        for wind in [14., 15.5, 15.5, 14., 14., 12., 12., 14.] {
            let number = machinery.owners[&hub].0;
            let network = machinery.networks.get_mut(&number).unwrap();
            network.mills[0].wind = wind;
            for pos in machinery.flips(1.1, &[number], &shop.yard()) {
                let old = shop.chunks.block(pos).unwrap();
                let new = content.power.next(old).unwrap();
                let chunk = shop.chunks.0.get_mut(&pos.chunk()).unwrap();
                chunk.set_environment(pos.local(), new);
                machinery.note(pos, [old, new], &content.power);
                machinery.rebuild(&shop.chunks, &content);
            }
            let number = machinery.owners[&hub].0;
            looks.push(machinery.networks[&number].braked);
        }
        let held = [false, true, true, true, true, false, false, false];
        assert_eq!(looks, held);
    }

    impl Machinery {
        /// Let some seconds pass in a wind that never changes, and count the parts that have
        /// changed by themselves in the meantime. Every machine has something to do.
        fn blow(
            &mut self,
            shop: &mut Shop,
            winds: &[(BlockPos, f32)],
            seconds: u32,
        ) -> usize {
            const STEP: f32 = 0.1;
            let content = Arc::clone(&shop.content);
            let mut flips = 0;
            for _ in 0..seconds * 10 {
                self.rebuild(&shop.chunks, &content);
                let due: Vec<_> = self.networks.keys().copied().collect();
                for network in self.networks.values_mut() {
                    for mill in &mut network.mills {
                        let known = winds.iter().find(|it| it.0 == mill.pos);
                        mill.wind = known.map_or(0., |it| it.1);
                    }
                    for engine in &mut network.engines {
                        engine.state = EngineState::Working;
                    }
                    network.trouble = network.hindrance();
                    // Otherwise the test would watch something that never turns.
                    assert_ne!(network.trouble, Some(Trouble::Edge));
                    network.turn(STEP);
                }
                for pos in self.flips(STEP, &due, &shop.yard()) {
                    let old = shop.chunks.block(pos).unwrap();
                    let new = content.power.next(old).unwrap();
                    let chunk = shop.chunks.0.get_mut(&pos.chunk()).unwrap();
                    chunk.set_environment(pos.local(), new);
                    self.note(pos, [old, new], &content.power);
                    flips += 1;
                }
            }
            flips
        }
    }

    impl Shop {
        /// Put several blocks up, and tell the machinery.
        fn rig(&mut self, parts: &[(IVec3, &str)]) -> Machinery {
            let mut machinery = Machinery::default();
            for &(at, code) in parts {
                self.put(BlockPos(at), code);
                let block = self.chunks.block(BlockPos(at)).unwrap();
                let looks = [BlockId::AIR, block];
                machinery.note(BlockPos(at), looks, &self.content.power);
            }
            machinery
        }
    }

    /// A mill that cannot lift its own hammer runs free and fast, but would take help for that
    /// as soon as it held on to the front again. So its freewheel stays loose.
    #[test]
    fn freewheels_make_up_their_mind() {
        let hub = IVec3::new(8, 200, 8);
        let back = hub - IVec3::Z * 8;
        let mut shop = Shop::new();
        let parts = [
            (hub, "windmill-rotor-8"),
            (hub - IVec3::Z, "axle"),
            // Its front looks towards the larger mill.
            (hub - IVec3::Z * 2, "freewheel-south"),
            (hub - IVec3::Z * 3, "angle-gear"),
            (hub - IVec3::Z * 3 + IVec3::X, "helve-hammer"),
            (hub - IVec3::Z * 4, "axle"),
            (hub - IVec3::Z * 5, "axle"),
            (hub - IVec3::Z * 6, "axle"),
            (hub - IVec3::Z * 7, "axle"),
            (back, "windmill-rotor-4-south"),
        ];
        let mut machinery = shop.rig(&parts);
        let winds = [(BlockPos(hub), 5.), (BlockPos(back), 6.)];
        let flips = machinery.blow(&mut shop, &winds, 30);
        assert!((1..=2).contains(&flips), "{flips} flips in half a minute");
        let gap = BlockPos(hub - IVec3::Z * 2);
        let wheel = shop.chunks.block(gap).unwrap();
        let loose = shop.content.power.part(wheel).unwrap().kind;
        assert_eq!(loose, PartKind::Freewheel { loose: true });
        assert_eq!(machinery.networks.len(), 2);
        let hammer = BlockPos(hub - IVec3::Z * 3 + IVec3::X);
        let owner = machinery.owners[&hammer].0;
        // Nobody helps the smaller mill with it.
        let engine = &machinery.networks[&owner].engines[0];
        assert_eq!(engine.state, EngineState::Slow);
        // Without the hammer it helps the larger one, and stays with it.
        let old = shop.chunks.block(hammer).unwrap();
        let chunk = shop.chunks.0.get_mut(&hammer.chunk()).unwrap();
        chunk.set_environment(hammer.local(), BlockId::AIR);
        machinery.note(hammer, [old, BlockId::AIR], &shop.content.power);
        let flips = machinery.blow(&mut shop, &winds, 30);
        assert!(flips <= 1, "{flips} flips");
        assert_eq!(machinery.networks.len(), 1);
    }

    /// A circle that jams behind a freewheel holds only what is behind it.
    #[test]
    fn freewheels_let_go_of_a_jam() {
        let hub = IVec3::new(8, 200, 8);
        let mut shop = Shop::new();
        let mut parts = vec![
            (hub, "windmill-rotor-8"),
            (hub - IVec3::Z, "freewheel-south"),
            (hub - IVec3::Z * 2, "angle-gear"),
        ];
        // Two boxes side by side in different gears.
        let near = hub - IVec3::Z * 2;
        for (x, code) in [(0, "gearbox"), (2, "gearbox-high")] {
            parts.push((near + IVec3::new(x, 0, -1), code));
        }
        for z in [0, -2] {
            parts.push((near + IVec3::new(1, 0, z), "axle-east"));
            parts.push((near + IVec3::new(2, 0, z), "angle-gear"));
        }
        parts.push((near - IVec3::Z * 2, "angle-gear"));
        let mut machinery = shop.rig(&parts);
        let winds = [(BlockPos(hub), 8.)];
        assert_eq!(machinery.blow(&mut shop, &winds, 10), 1);
        let front = &machinery.networks[&machinery.owners[&BlockPos(hub)].0];
        assert!(front.trouble.is_none() && front.rpm > 5., "{}", front.rpm);
    }

    /// A freewheel in a circle of shafts lets go for good if both ways want another speed,
    /// wherever the mill is and whichever way the wheel looks.
    #[test]
    fn freewheels_open_a_jammed_circle() {
        let near = IVec3::new(8, 200, 6);
        for wheel in ["freewheel", "freewheel-south"] {
            for side in [0, 2] {
                let mut shop = Shop::new();
                let hub = near + IVec3::new(side, 0, 1);
                let mut parts = vec![
                    (hub, "windmill-rotor-8"),
                    (near - IVec3::Z, wheel),
                    (near + IVec3::new(2, 0, -1), "gearbox-high"),
                ];
                for z in [0, -2] {
                    parts.push((near + IVec3::new(0, 0, z), "angle-gear"));
                    parts.push((near + IVec3::new(1, 0, z), "axle-east"));
                    parts.push((near + IVec3::new(2, 0, z), "angle-gear"));
                }
                let mut machinery = shop.rig(&parts);
                let winds = [(BlockPos(hub), 8.)];
                let flips = machinery.blow(&mut shop, &winds, 30);
                assert_eq!(flips, 1, "{wheel} with the mill at {side}");
                let owner = machinery.owners[&BlockPos(hub)].0;
                let network = &machinery.networks[&owner];
                assert!(network.trouble.is_none() && network.rpm > 5.);
            }
        }
    }

    /// Two freewheels that catch hold in the same step close no circle that would jam.
    #[test]
    fn freewheels_close_no_circle_at_once() {
        let near = IVec3::new(8, 200, 6);
        let hub = near + IVec3::Z;
        let mut shop = Shop::new();
        let mut parts = vec![
            (hub, "windmill-rotor-8"),
            (near - IVec3::Z, "axle"),
            (near - IVec3::Z * 2, "freewheel-loose"),
            (near + IVec3::new(2, 0, -1), "gearbox-high"),
            (near + IVec3::new(2, 0, -2), "freewheel-loose"),
        ];
        for z in [0, -3] {
            parts.push((near + IVec3::new(0, 0, z), "angle-gear"));
            parts.push((near + IVec3::new(1, 0, z), "axle-east"));
            parts.push((near + IVec3::new(2, 0, z), "angle-gear"));
        }
        let mut machinery = shop.rig(&parts);
        let winds = [(BlockPos(hub), 8.)];
        assert_eq!(machinery.blow(&mut shop, &winds, 30), 1);
        assert_eq!(machinery.networks.len(), 1);
        let owner = machinery.owners[&BlockPos(hub)].0;
        assert!(machinery.networks[&owner].trouble.is_none());
    }

    /// Two halves that are fine on their own can be too much for one network. The freewheel
    /// between them finds that out once and for all.
    #[test]
    fn freewheels_refuse_wild_gears() {
        for code in ["bronze-gearbox-high", "bronze-gearbox-low"] {
            let mut shop = Shop::new();
            let hub = IVec3::new(8, 200, 8);
            let mut parts = vec![(hub, "windmill-rotor-8")];
            for z in 1..=10 {
                let code = if z == 5 { "freewheel" } else { code };
                parts.push((hub - IVec3::Z * z, code));
            }
            parts.push((hub - IVec3::Z * 11, "axle"));
            let mut machinery = shop.rig(&parts);
            let winds = [(BlockPos(hub), 8.)];
            let flips = machinery.blow(&mut shop, &winds, 60);
            assert_eq!(flips, 1, "{code}");
            let owner = machinery.owners[&BlockPos(hub)].0;
            assert!(machinery.networks[&owner].rpm > 5.);
        }
    }

    /// A storm brake behind a freewheel minds the mill that it can hold. A storm at the front is
    /// none of its business, and one at the back does not stop the front.
    #[test]
    fn storm_brakes_mind_their_own_mill() {
        // The search begins at the larger one, so both ways matter.
        for [near, far] in [
            ["windmill-rotor-8", "windmill-rotor-4-south"],
            ["windmill-rotor-4", "windmill-rotor-8-south"],
        ] {
            let mut shop = Shop::new();
            let front = IVec3::new(8, 200, 8);
            let back = front - IVec3::Z * 9;
            let brake = BlockPos(front - IVec3::Z * 3);
            let parts = [
                (front, near),
                (front - IVec3::Z, "axle"),
                (front - IVec3::Z * 2, "freewheel-south"),
                (brake.0, "storm-brake"),
                (front - IVec3::Z * 4, "axle"),
                (front - IVec3::Z * 5, "axle"),
                (front - IVec3::Z * 6, "axle"),
                // Three times as fast to the front of it.
                (front - IVec3::Z * 7, "gearbox-high-south"),
                (front - IVec3::Z * 8, "axle"),
                (back, far),
            ];
            let mut machinery = shop.rig(&parts);
            let holds = |shop: &Shop| {
                let block = shop.chunks.block(brake).unwrap();
                shop.content.power.part(block).unwrap().kind.holds()
            };
            let storm = [(BlockPos(front), 15.5), (BlockPos(back), 10.)];
            let flips = machinery.blow(&mut shop, &storm, 60);
            assert!(flips <= 2, "{flips} flips in a minute");
            assert!(!holds(&shop) && machinery.networks.len() == 1);
            // The other way round the brake holds, and the front goes on alone.
            let storm = [(BlockPos(front), 8.), (BlockPos(back), 15.5)];
            assert_eq!(machinery.blow(&mut shop, &storm, 60), 2);
            assert!(holds(&shop));
            let owner = machinery.owners[&BlockPos(front)].0;
            assert!(machinery.networks[&owner].rpm > 5.);
        }
    }

    /// Once a steady wind has blown for a while nothing comes and goes any more, however mills,
    /// flywheels, freewheels, belts and machines are put together, and whatever wind there was
    /// before. No belt bears more than it can, and nobody rests who could work as well.
    #[test]
    fn steady_winds_bring_rest() {
        const PARTS: [&str; 11] = [
            "axle",
            "flywheel",
            "flywheel",
            "freewheel",
            "freewheel-south",
            "helve-hammer-east",
            "helve-hammer-late-east",
            "gearbox-high",
            "bronze-gearbox-low",
            "storm-brake",
            "angle-gear",
        ];
        for case in 0..120 {
            // The digits of a simple generator, the same ones every time.
            let mut seed = case * 7919 + 17;
            let mut pick = |many: usize| {
                seed = (seed * 1_103_515_245 + 12_345) % 2_147_483_648_u64;
                (seed >> 12) as usize % many
            };
            let mut shop = Shop::new();
            let mut parts = Vec::new();
            let mut hubs = Vec::new();
            let mut plan = String::new();
            // Two or three shafts side by side, with belts between them anywhere.
            let lines = 2 + pick(2);
            let slots = [1 + pick(5), 1 + pick(5)];
            let place = |line: usize, slot: usize| {
                IVec3::new(4 + 6 * line as i32, 200, 14 - slot as i32)
            };
            for line in 0..lines {
                let hub = place(line, 0);
                hubs.push(BlockPos(hub));
                let sails = ["windmill-rotor-8", "windmill-rotor-4"][pick(2)];
                parts.push((hub, sails));
                plan += &format!("| {sails}");
                let ties = [line < 2, line > 0 && lines > 2];
                let ties = ties.into_iter().zip(slots);
                let ties: Vec<_> =
                    ties.filter(|it| it.0).map(|it| it.1).collect();
                for slot in 1..=6 {
                    let at = place(line, slot);
                    let code = if ties.contains(&slot) {
                        "pulley"
                    } else {
                        PARTS[pick(PARTS.len())]
                    };
                    parts.push((at, code));
                    if code == "angle-gear" {
                        parts.push((at - IVec3::Y, "millstone"));
                    }
                    plan += &format!(" {code}");
                }
            }
            let mut machinery = shop.rig(&parts);
            // Each pulley only has room for one of them.
            let ties = if slots[0] == slots[1] { 1 } else { lines - 1 };
            for (line, &slot) in slots.iter().enumerate().take(ties) {
                let strap = ["leather-belt", "iron-chain"][pick(2)];
                shop.tie(place(line, slot), IVec3::X * 6, strap);
                plan += &format!(" {strap}");
            }
            let mut wind = || {
                let winds =
                    hubs.iter().map(|&it| (it, 3. + pick(28) as f32 / 2.));
                winds.collect::<Vec<_>>()
            };
            let [before, after] = [wind(), wind()];
            machinery.blow(&mut shop, &before, 40);
            machinery.blow(&mut shop, &after, 240);
            let states = |machinery: &Machinery| {
                let all =
                    machinery.networks.values().flat_map(|it| &it.engines);
                let mut all: Vec<_> =
                    all.map(|it| (it.pos.0.to_array(), it.state)).collect();
                all.sort_unstable_by_key(|it| it.0);
                format!("{all:?}")
            };
            // Nobody rests who could work together with all that do.
            for network in machinery.networks.values() {
                let drives = network.mills.iter().map(|mill| Drive {
                    node: mill.node,
                    stall: mill.kind.stall(mill.wind),
                    free: mill.kind.free_rpm(mill.wind),
                });
                let drives: Vec<_> = drives.collect();
                let (busy, idle): (Vec<&Engine>, Vec<&Engine>) = network
                    .engines
                    .iter()
                    .partition(|it| it.state == EngineState::Working);
                for own in idle {
                    let all = busy.iter().copied().chain([own]);
                    let pulls: Vec<_> =
                        all.map(|it| it.kind.pull(it.node)).collect();
                    let balance = network.shafts.balance(&drives, &pulls);
                    assert!(
                        !balance.shed.is_empty() || !balance.slipped.is_empty(),
                        "case {case}: {plan} in {after:?}: {:?} could work",
                        own.pos
                    );
                }
            }
            let old = states(&machinery);
            for _ in 0..10 {
                let flips = machinery.blow(&mut shop, &after, 1);
                for network in machinery.networks.values() {
                    let nodes = &network.shafts.nodes;
                    let slips = network.balance.links.iter().filter(|it| {
                        nodes[it.0].strap.is_some_and(|it| it.slips)
                    });
                    let most = slips.map(|it| it.1).fold(0., f32::max);
                    assert!(most <= 1.0001, "case {case}: {plan} {most}");
                }
                let new = states(&machinery);
                assert!(
                    flips == 0 && old == new,
                    "case {case}: {plan} in {before:?} and then {after:?}: {flips} flips, {old} {new}"
                );
            }
            // Once the wind dies only those go on that some flywheel can reach.
            let calm: Vec<_> = hubs.iter().map(|&it| (it, 0.)).collect();
            for _ in 0..3 {
                machinery.blow(&mut shop, &calm, 1);
                for network in machinery.networks.values() {
                    let helped = network.shafts.runs_out();
                    let cheats = network.engines.iter().find(|it| {
                        it.state == EngineState::Working && !helped[it.node]
                    });
                    let cheats = cheats.map(|it| it.pos);
                    assert_eq!(cheats, None, "case {case}: {plan}");
                }
            }
        }
    }

    /// Two flywheels share the work behind a freewheel only if both are there. Otherwise the belt
    /// would carry less than it has to, and the hammer would go on after the wind.
    #[test]
    fn flywheels_do_not_cheat_together() {
        for (code, works) in [("freewheel", false), ("clutch", true)] {
            let mut shop = Shop::new();
            let hub = IVec3::new(8, 200, 8);
            let side = hub + IVec3::X * 5;
            let parts = [
                (hub, "windmill-rotor-8"),
                (hub - IVec3::Z, "pulley"),
                (side - IVec3::Z, "pulley"),
                (side - IVec3::Z * 2, "flywheel"),
                (hub - IVec3::Z * 2, "helve-hammer-east"),
                (hub - IVec3::Z * 3, code),
                (hub - IVec3::Z * 4, "flywheel"),
            ];
            drop(shop.rig(&parts));
            shop.tie(hub - IVec3::Z, IVec3::X * 5, "leather-belt");
            let mut network = shop.network(BlockPos(hub));
            for step in 0..620 {
                network.mills[0].wind = if step < 600 { 10. } else { 0. };
                network.engines[0].state = EngineState::Working;
                network.turn(0.1);
            }
            let goes_on = network.engines[0].state == EngineState::Working;
            assert_eq!(goes_on, works, "{code}");
        }
    }

    /// What gears make of the torque at a freewheel does not hide that something in front of it
    /// does the work behind it.
    #[test]
    fn gears_hide_no_help_from_the_front() {
        for box_code in ["gearbox", "gearbox-high"] {
            let mut shop = Shop::new();
            let hub = IVec3::new(8, 200, 8);
            let stone = BlockPos(hub - IVec3::Z - IVec3::Y);
            let parts = [
                (hub, "windmill-rotor-8"),
                (hub - IVec3::Z, "angle-gear"),
                (stone.0, "millstone"),
                (hub - IVec3::Z * 2, box_code),
                (hub - IVec3::Z * 3, "freewheel"),
                (hub - IVec3::Z * 4, "flywheel"),
                (hub - IVec3::Z * 5, "helve-hammer-east"),
            ];
            drop(shop.rig(&parts));
            let mut network = shop.network(BlockPos(hub));
            for step in 0..620 {
                network.mills[0].wind = if step < 600 { 9. } else { 0. };
                // The work only comes once the wind is gone.
                for engine in &mut network.engines {
                    engine.state = [EngineState::Idle, EngineState::Working]
                        [usize::from(step >= 600)];
                }
                network.turn(0.1);
            }
            let mut engines = network.engines.iter();
            let stone = engines.find(|it| it.pos == stone).unwrap();
            assert_eq!(stone.state, EngineState::Slow, "{box_code}");
        }
    }

    /// Many weak mills that all have to let go do not keep a strong one from joining.
    #[test]
    fn a_strong_mill_joins_many_weak_ones() {
        let mut parts = Vec::new();
        let mut winds = Vec::new();
        for n in 0..8 {
            let at = IVec3::new(5 + n * 3, 200, 8);
            parts.push((at, "angle-gear"));
            parts.push((at - IVec3::Y, "millstone"));
            for x in (1..3).filter(|_| n < 7) {
                parts.push((at + IVec3::X * x, "axle-east"));
            }
            parts.push((at + IVec3::Z, "freewheel"));
            let hub = at + IVec3::Z * 2;
            let strong = n == 0;
            let code =
                ["windmill-rotor-4", "windmill-rotor-8"][usize::from(strong)];
            parts.push((hub, code));
            winds.push((BlockPos(hub), if strong { 0. } else { 4.5 }));
        }
        let mut shop = Shop::new();
        let mut machinery = shop.rig(&parts);
        machinery.blow(&mut shop, &winds, 40);
        winds[0].1 = 14.;
        machinery.blow(&mut shop, &winds, 60);
        let owner = |pos: BlockPos| machinery.owners[&pos].0;
        let shaft = BlockPos(IVec3::new(5, 200, 8));
        assert_eq!(owner(winds[0].0), owner(shaft));
    }

    /// A flywheel in front of a freewheel does not even slow down how fast a hammer behind it
    /// loses its speed once the wind is gone.
    #[test]
    fn flywheels_in_front_change_nothing_behind() {
        let lasts = ["axle", "flywheel"].map(|front| {
            let mut shop = Shop::new();
            let hub = IVec3::new(8, 200, 8);
            let codes = [
                "windmill-rotor-8",
                "flywheel",
                "helve-hammer-east",
                "freewheel",
                front,
            ];
            let parts = codes.iter().enumerate();
            let parts = parts.map(|(z, it)| (hub - IVec3::Z * z as i32, *it));
            drop(shop.rig(&parts.collect::<Vec<_>>()));
            let mut network = shop.network(BlockPos(hub));
            let mut lasts = 0;
            for step in 0..1500 {
                network.mills[0].wind = if step < 900 { 10. } else { 0. };
                network.engines[0].state = EngineState::Working;
                network.turn(0.1);
                let works = network.engines[0].state == EngineState::Working;
                lasts += u32::from(step >= 900 && works);
            }
            lasts
        });
        assert!(
            lasts[0] > 20 && lasts[0].abs_diff(lasts[1]) < 3,
            "{lasts:?}"
        );
    }

    /// A branch that somebody holds lets the others go on, in whichever order that happens.
    #[test]
    fn held_branches_hold_nobody_else() {
        let middle = IVec3::new(16, 200, 2);
        let mut parts = vec![(middle, "angle-gear")];
        parts.push((middle - IVec3::Y, "millstone"));
        let ways = [
            (IVec3::Z, ["windmill-rotor-8", "brake", "axle"]),
            (
                IVec3::X,
                ["windmill-rotor-4-west", "brake-east", "freewheel-west"],
            ),
            (
                IVec3::NEG_X,
                ["windmill-rotor-4-east", "brake-west", "freewheel-east"],
            ),
        ];
        let mut brakes = Vec::new();
        for (way, [mill, brake, first]) in ways {
            parts.push((middle + way, first));
            parts.push((middle + way * 2, brake));
            parts.push((middle + way * 3, mill));
            brakes.push(BlockPos(middle + way * 2));
        }
        let hub = BlockPos(middle + IVec3::Z * 3);
        let winds = parts.iter().map(|it| (BlockPos(it.0), 8.));
        let winds: Vec<_> = winds.collect();
        // The main brake is set before anything else, and comes loose at some time.
        for order in [[0, 1, 2, 0], [0, 1, 0, 2], [0, 0, 1, 2]] {
            let mut shop = Shop::new();
            let mut machinery = shop.rig(&parts);
            let content = Arc::clone(&shop.content);
            for branch in order {
                let pos = brakes[branch];
                let old = shop.chunks.block(pos).unwrap();
                let new = content.blocks.def(old).unwrap().toggles().unwrap();
                let chunk = shop.chunks.0.get_mut(&pos.chunk()).unwrap();
                chunk.set_environment(pos.local(), new);
                machinery.note(pos, [old, new], &content.power);
                machinery.blow(&mut shop, &winds, 20);
            }
            assert_eq!(machinery.networks.len(), 3, "{order:?}");
            let owner = machinery.owners[&hub].0;
            let network = &machinery.networks[&owner];
            assert!(network.rpm > 5., "{order:?} {}", network.rpm);
        }
    }

    /// A flywheel on a branch does not keep the mill from the hammer on its own shaft, and a
    /// belt that slips says so for as long as it does.
    #[test]
    fn flywheels_take_no_work_away() {
        for (wheel, hammer, state) in [
            // The hammer on the main shaft, and the flywheel behind the belt.
            (
                IVec3::new(5, 0, -2),
                IVec3::new(0, 0, -2),
                EngineState::Working,
            ),
            // The other way round it is too much for the belt.
            (
                IVec3::new(0, 0, -2),
                IVec3::new(5, 0, -2),
                EngineState::Slipping,
            ),
        ] {
            let mut shop = Shop::new();
            let hub = IVec3::new(8, 200, 8);
            let ends = [hub - IVec3::Z, hub - IVec3::Z + IVec3::X * 5];
            let parts = [
                (hub, "windmill-rotor-8"),
                (ends[0], "pulley"),
                (ends[1], "pulley"),
                (hub + wheel, "flywheel"),
                (hub + hammer, "helve-hammer-east"),
            ];
            drop(shop.rig(&parts));
            shop.tie(ends[0], IVec3::X * 5, "leather-belt");
            let mut network = shop.network(BlockPos(hub));
            assert_eq!(network.shafts.nodes.len(), 5);
            network.mills[0].wind = 10.;
            for _ in 0..600 {
                network.turn(0.1);
            }
            for step in 0..600 {
                network.mills[0].wind = if step < 300 { 10. } else { 8. };
                network.engines[0].state = EngineState::Working;
                network.turn(0.1);
                let news = network.engines[0].state;
                assert!(step < 100 || news == state, "{step}: {news:?}");
                let slips = !network.balance.slipping().is_empty();
                assert_eq!(slips, news == EngineState::Slipping, "{step}");
            }
        }
    }

    /// A lull leaves enough for one of two hammers. The flywheel keeps both at work all the same
    /// until the shaft is too slow, as it does without any wind.
    #[test]
    fn flywheels_carry_everybody() {
        for lull in [0., 5., 6.5, 7.] {
            let mut shop = Shop::new();
            let hub = BlockPos(IVec3::new(8, 200, 8));
            for (z, code) in [
                "windmill-rotor-8",
                "flywheel",
                "helve-hammer-east",
                "helve-hammer-late-east",
            ]
            .into_iter()
            .enumerate()
            {
                shop.put(BlockPos(hub.0 - IVec3::Z * z as i32), code);
            }
            let mut network = shop.network(hub);
            let mut run = |wind: f32, steps: u32| {
                let mut lasts = 0;
                for _ in 0..steps {
                    network.mills[0].wind = wind;
                    for engine in &mut network.engines {
                        engine.state = EngineState::Working;
                    }
                    network.turn(0.1);
                    let mut engines = network.engines.iter();
                    let all =
                        engines.all(|it| it.state == EngineState::Working);
                    lasts += u32::from(all);
                }
                (lasts, network.rpm)
            };
            let (_, rpm) = run(9., 600);
            assert!(rpm > 9., "{rpm}");
            let (lasts, rpm) = run(lull, 50);
            assert_eq!(lasts, 50, "{lull} m/s, {rpm} rpm");
        }
    }

    /// Behind a belt that is too weak for it a flywheel keeps a hammer at work once, and not
    /// again and again.
    #[test]
    fn flywheels_help_only_once() {
        let mut shop = Shop::new();
        let hub = IVec3::new(8, 200, 8);
        let (first, second) = (hub - IVec3::Z, hub - IVec3::Z + IVec3::X * 4);
        let hammer = BlockPos(second - IVec3::Z * 2);
        let parts = [
            (hub, "windmill-rotor-8"),
            (first, "pulley"),
            (second, "pulley"),
            (second - IVec3::Z, "flywheel"),
            (hammer.0, "helve-hammer-east"),
        ];
        drop(shop.rig(&parts));
        let belt = shop.content.items.id("base:leather-belt").unwrap();
        let stack = ItemStack::fresh(belt, 1, &shop.content).unwrap();
        for (at, way) in [(first, IVec3::X * 4), (second, IVec3::NEG_X * 4)] {
            let pos = BlockPos(at);
            let chunk = shop.chunks.0.get_mut(&pos.chunk()).unwrap();
            let note = CellNote::Strap(Strung { way, stack });
            chunk.set_note(pos.local(), Some(note));
        }
        let mut network = shop.network(BlockPos(hub));
        network.mills[0].wind = 8.;
        // Without any work the shaft gets fast.
        for _ in 0..600 {
            network.turn(0.1);
        }
        let mut states = Vec::new();
        for _ in 0..600 {
            network.engines[0].state = EngineState::Working;
            network.turn(0.1);
            states.push(network.engines[0].state);
        }
        states.dedup();
        let once = [EngineState::Working, EngineState::Slipping];
        assert_eq!(states, once);
    }

    /// Nothing at the front of a freewheel ever does the work behind it, neither a mill in more
    /// wind nor a flywheel that runs out.
    #[test]
    fn freewheels_turn_nothing_back() {
        let hub = IVec3::new(8, 200, 8);
        let back = hub - IVec3::Z * 9;
        let mut shop = Shop::new();
        let parts = [
            (hub, "windmill-rotor-8"),
            (hub - IVec3::Z, "axle"),
            (hub - IVec3::Z * 2, "flywheel"),
            (hub - IVec3::Z * 3, "freewheel-south"),
            (hub - IVec3::Z * 4, "angle-gear"),
            (hub - IVec3::Z * 4 + IVec3::X, "helve-hammer"),
            (hub - IVec3::Z * 5, "axle"),
            (hub - IVec3::Z * 6, "axle"),
            (hub - IVec3::Z * 7, "axle"),
            (hub - IVec3::Z * 8, "axle"),
            (back, "windmill-rotor-8-south"),
        ];
        let mut machinery = shop.rig(&parts);
        let hammer = BlockPos(hub - IVec3::Z * 4 + IVec3::X);
        let blows = |machinery: &Machinery| {
            let owner = machinery.owners[&hammer].0;
            let mut engines = machinery.networks[&owner].engines.iter();
            engines.find(|it| it.pos == hammer).unwrap().done
        };
        let winds =
            |front, behind| [(BlockPos(hub), front), (BlockPos(back), behind)];
        machinery.blow(&mut shop, &winds(4., 12.), 120);
        assert_eq!(machinery.networks.len(), 1);
        assert!(blows(&machinery) > 20., "{}", blows(&machinery));
        // The wind behind dies, and the rest runs out.
        let before = blows(&machinery);
        assert_eq!(machinery.blow(&mut shop, &winds(3., 0.), 10), 1);
        assert!((blows(&machinery) - before).abs() < 1e-6);
        // In half of the wind the hammer goes on by itself, and nothing has to open.
        machinery.blow(&mut shop, &winds(4., 12.), 120);
        assert_eq!(machinery.networks.len(), 1);
        assert_eq!(machinery.blow(&mut shop, &winds(4., 8.), 60), 0);
    }

    /// Only the cams that go by while the shaft is fast enough lift the arm, in whichever part
    /// of a step that is.
    #[test]
    fn hammers_only_come_down_in_time() {
        for (before, after, blows) in
            [(3.9, 4.021, 0.), (4.1, 3.939, 1.), (4.1, 4.2, 1.)]
        {
            let mut shop = Shop::new();
            let pos = BlockPos(IVec3::new(8, 200, 8));
            shop.put(pos, "helve-hammer");
            let mut network = shop.network(pos);
            // The next cam comes by after a third of a turn, right at the start of the step.
            (network.turned, network.rpm) = (0.333, after);
            network.engines[0].state = EngineState::Working;
            network.advance(before, 0.1);
            let done = network.engines[0].done;
            assert!((done - blows).abs() < 1e-6, "{before} {after}: {done}");
        }
    }

    /// The same chain counts as one piece, from whichever end the power comes.
    #[test]
    fn chains_keep_their_clock() {
        let mut pieces = Vec::new();
        for lead in [0, 4] {
            let mut shop = Shop::new();
            let at = IVec3::new(8, 200, 8);
            let (way, end) = (IVec3::X * 4, at + IVec3::X * 4);
            let parts = [
                (at, "pulley"),
                (end, "pulley"),
                (at + IVec3::new(lead, 0, 1), "windmill-rotor-8"),
                (at + IVec3::new(4 - lead, 0, -1), "angle-gear"),
                (at + IVec3::new(4 - lead, -1, -1), "millstone"),
            ];
            drop(shop.rig(&parts));
            let chain = shop.content.items.id("base:iron-chain").unwrap();
            let stack = ItemStack::fresh(chain, 1, &shop.content).unwrap();
            for (at, way) in [(at, way), (end, -way)] {
                let pos = BlockPos(at);
                let chunk = shop.chunks.0.get_mut(&pos.chunk()).unwrap();
                let note = CellNote::Strap(Strung { way, stack });
                chunk.set_note(pos.local(), Some(note));
            }
            let mut network = shop.network(BlockPos(at));
            network.mills[0].wind = 8.;
            network.engines[0].state = EngineState::Working;
            network.balance = network.rest();
            let chains = network.pieces().filter(|it| it.0.chain);
            let chains: Vec<_> = chains.map(|it| (it.0, it.1)).collect();
            assert_eq!(chains.len(), 1);
            pieces.extend(chains);
        }
        let [(first, one), (second, other)] = pieces[..] else {
            panic!("two chains");
        };
        assert_eq!(first, second);
        assert!((one - other).abs() < 1e-4, "{one} {other}");
    }

    /// A chain that has borne too much for a while goes on from there if a larger mill takes
    /// the lead at its other end.
    #[test]
    fn tired_chains_stay_tired() {
        let mut shop = Shop::new();
        let at = IVec3::new(8, 200, 8);
        let (way, end) = (IVec3::X * 4, at + IVec3::X * 4);
        let parts = [
            (at, "pulley"),
            (end, "pulley"),
            (at + IVec3::Z, "windmill-rotor-4"),
            (end - IVec3::Z, "axle"),
        ];
        let mut machinery = shop.rig(&parts);
        let chain = shop.content.items.id("base:iron-chain").unwrap();
        let stack = ItemStack::fresh(chain, 1, &shop.content).unwrap();
        for (at, way) in [(at, way), (end, -way)] {
            let pos = BlockPos(at);
            let chunk = shop.chunks.0.get_mut(&pos.chunk()).unwrap();
            let note = CellNote::Strap(Strung { way, stack });
            chunk.set_note(pos.local(), Some(note));
        }
        let content = Arc::clone(&shop.content);
        machinery.rebuild(&shop.chunks, &content);
        let hub = BlockPos(at + IVec3::Z);
        let piece = {
            let owner = machinery.owners[&hub].0;
            let network = machinery.networks.get_mut(&owner).unwrap();
            assert_eq!(network.shafts.nodes[0].pos, hub);
            let node =
                network.shafts.nodes.iter().find(|it| it.strap.is_some());
            let node = node.unwrap();
            let pos = node.strap.unwrap().owner(node.pos);
            let piece = Piece { pos, chain: true };
            network.strained.insert(piece, 5.);
            piece
        };
        let larger = BlockPos(end + IVec3::Z);
        shop.put(larger, "windmill-rotor-8");
        let block = shop.chunks.block(larger).unwrap();
        machinery.note(larger, [BlockId::AIR, block], &content.power);
        machinery.rebuild(&shop.chunks, &content);
        let owner = machinery.owners[&hub].0;
        let network = &machinery.networks[&owner];
        assert_eq!(network.shafts.nodes[0].pos, larger);
        assert_eq!(network.strained.get(&piece), Some(&5.));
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
            broken = broken.or(bear(&mut machinery).map(|it| (second, it.pos)));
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
        // The teeth of the gear are weaker than the shaft before it.
        assert_eq!((second, at.0.z), (12, hub.0.z - 2));
    }

    /// A lever mends nothing. While the brake holds, everything recovers by the second.
    #[test]
    fn levers_mend_nothing() {
        for code in ["brake", "clutch"] {
            let mut shop = Shop::new();
            let hub = BlockPos(IVec3::new(8, 200, 8));
            let at = BlockPos(hub.0 - IVec3::Z);
            let piece = Piece {
                pos: at,
                chain: false,
            };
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
                    let number = machinery.owners[&at].0;
                    let network = machinery.networks.get_mut(&number);
                    network.unwrap().strained.insert(piece, 8.);
                }
            }
            let number = machinery.owners[&at].0;
            let network = machinery.networks.get_mut(&number).unwrap();
            assert_eq!(network.strained.get(&piece), Some(&8.), "{code}");
            network.trouble = Some(Trouble::Braked);
            network.waited = 0.5;
            network.close();
            assert_eq!(network.strained.get(&piece), Some(&7.5));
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
            let number = machinery.owners[&gear].0;
            leaders.insert(number);
            let network = machinery.networks.get_mut(&number).unwrap();
            for mill in &mut network.mills {
                mill.wind = 9.;
            }
            for engine in &mut network.engines {
                engine.state = EngineState::Working;
            }
            network.balance = network.rest();
            broken = broken.or(network.weaken(1.).map(|it| (second, it.pos)));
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
                let (number, _) = machinery.owners.get(&at).unwrap();
                machinery.networks[number].shafts.edge.is_some()
            };
            [end, far].map(edge)
        };
        assert_eq!(edges(&machinery), [true, false]);
        let numbers = [end, far].map(|it| machinery.owners[&it].0);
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
        assert_eq!(numbers, [end, far].map(|it| machinery.owners[&it].0));
        // Nothing is left of a network whose land is gone.
        shop.chunks.0.clear();
        let all = [end, far].map(|it| it.column()).into_iter().collect();
        machinery.unload(&all);
        machinery.rebuild(&shop.chunks, &shop.content);
        assert!(machinery.networks.is_empty() && machinery.owners.is_empty());
        assert!(machinery.columns.is_empty());
    }

    /// Four hundred workshops with a mill, five shafts and a busy stone each take less than a
    /// millisecond in nearly every tick, from the wind to the flour, also when they look around.
    #[test]
    fn many_workshops_fit_into_a_tick() {
        let mut parts = Vec::new();
        for n in 0..400 {
            // Two layers of them, far enough apart to leave each other the wind, and none
            // right above another one.
            let (layer, n) = (n / 200, n % 200);
            let base = IVec3::new(n % 15 * 16 + 4, 180, n / 15 * 16 + 4);
            let base = base + IVec3::new(8, 50, 8) * layer;
            parts.push((base + IVec3::Y * 6 + IVec3::Z, "windmill-rotor-8"));
            parts.push((base + IVec3::Y * 6, "angle-gear"));
            for y in 1..=5 {
                parts.push((base + IVec3::Y * y, "axle-upright"));
            }
            parts.push((base, "millstone"));
        }
        assert_eq!(Shop::settle("workshops", &parts, &[]), [400; 2]);
    }

    /// Twice as many mills in a single network with more than twice the parts, and a belt to
    /// every stone, still fit into the same millisecond. So close together the mills leave each
    /// other so little wind that only a few stones turn fast enough, but all of them take part.
    #[test]
    fn a_doubled_network_fits_into_a_tick() {
        let (mut parts, mut belts) = (Vec::new(), Vec::new());
        for (x, z) in (0..20).flat_map(|x| (0..20).map(move |z| (x, z))) {
            let base = IVec3::new(x, 0, z) * 8 + IVec3::new(12, 220, 4);
            parts.push((base + IVec3::Z, "windmill-rotor-8"));
            parts.push((base, "angle-gear"));
            let (upper, down) = (base - IVec3::X, IVec3::NEG_Y * 3);
            parts.push((upper, "pulley-east"));
            parts.push((upper + down, "pulley-east"));
            parts.push((upper + down - IVec3::X, "angle-gear"));
            parts.push((upper + down - IVec3::X - IVec3::Y, "millstone"));
            belts.push((upper, down));
            for n in 2..8 {
                parts.push((base - IVec3::X * n, "axle-east"));
            }
            if x == 0 {
                let corner = base - IVec3::X * 8;
                parts.push((corner, "angle-gear"));
                if z > 0 {
                    let way = (1..8).map(|n| corner - IVec3::Z * n);
                    parts.extend(way.map(|at| (at, "axle")));
                }
            }
        }
        assert!(parts.len() > 2 * 2073);
        let [networks, busy] = Shop::settle("doubled", &parts, &belts);
        assert_eq!(networks, 1);
        assert!(busy > 0);
    }

    /// Two hundred mills and stones, with more than a thousand shafts between them, take no
    /// longer if all of them turn together.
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
        let [networks, busy] = Shop::settle("mills-together", &parts, &[]);
        assert_eq!(networks, 1);
        assert!(busy > 0);
    }

    /// Four hundred mills behind a freewheel each, all on one long shaft with a brake that is
    /// set: finding out whether anybody has to let go takes one look at every part.
    #[test]
    fn many_freewheels_fit_into_a_tick() {
        let mut parts = Vec::new();
        for (row, n) in (0..20).flat_map(|row| (0..20).map(move |n| (row, n))) {
            // The rows go there and back, so that all of them are one shaft in the end.
            let base = IVec3::new(row, 0, n) * 8 + IVec3::new(12, 220, 4);
            parts.push((base, "angle-gear"));
            parts.push((base + IVec3::Y, "angle-gear"));
            parts.push((base + IVec3::Y - IVec3::X, "freewheel-east"));
            parts.push((
                base + IVec3::Y - IVec3::X * 2,
                "windmill-rotor-4-east",
            ));
            if n < 19 {
                parts.extend((1..8).map(|z| (base + IVec3::Z * z, "axle")));
            } else if row < 19 {
                let turn = base - IVec3::Z * if row % 2 == 0 { 0 } else { 152 };
                parts
                    .extend((1..8).map(|x| (turn + IVec3::X * x, "axle-east")));
            }
        }
        let brake = IVec3::new(12, 220, 3);
        parts.push((brake, "brake-set"));
        // It holds the workshop in front of the wheels, so that none of them lets go.
        assert_eq!(Shop::settle("freewheels", &parts, &[]), [1, 0]);
    }

    /// Two hundred wheels at the ends of long channels, each with a stone, and a pump beside every
    /// one of them: following the water costs no more than looking for the wind.
    #[test]
    fn two_hundred_wheels_fit_into_a_tick() {
        let mut parts = Vec::new();
        for (strip, n) in
            (0..4).flat_map(|strip| (0..52).map(move |n| (strip, n)))
        {
            let shore = IVec3::new(strip * 75, 222, n * 4);
            for z in 0..4 {
                let bank = shore + IVec3::Z * z;
                parts.push((bank - IVec3::X, "water-fresh"));
                parts.push((bank - IVec3::X * 2, "water-fresh"));
            }
            for x in 0..47 {
                parts.push((shore + IVec3::X * x, "water-channel-wet"));
            }
            let hub = shore + IVec3::new(46, -2, 0);
            parts.push((hub, "water-wheel"));
            parts.push((hub - IVec3::Z, "angle-gear"));
            parts.push((hub - IVec3::Z - IVec3::Y, "millstone"));
            let gear = hub - IVec3::Z - IVec3::X;
            parts.push((gear, "angle-gear"));
            parts.extend((1..5).map(|y| (gear + IVec3::Y * y, "screw-pump")));
        }
        let [networks, busy] = Shop::settle("wheels", &parts, &[]);
        assert_eq!((networks, busy), (208, 208));
    }

    /// A thousand pumps on the same lake, which each of them would have to search, and as many in
    /// eight parts on a single shaft wait for their turn.
    #[test]
    fn a_thousand_pumps_fit_into_a_tick() {
        let mut parts = Vec::new();
        for (x, z) in (0..72).flat_map(|x| (0..72).map(move |z| (x, z))) {
            parts.push((IVec3::new(x, 199, z), "water-fresh"));
        }
        for (x, z) in (0..32).flat_map(|x| (0..32).map(move |z| (x, z))) {
            let at = IVec3::new(4 + 2 * x, 200, 4 + 2 * z);
            parts.push((at, "screw-pump"));
        }
        assert_eq!(Shop::settle("lake", &parts, &[]), [1024, 0]);
        let mut parts = Vec::new();
        for row in 0..32 {
            let start = IVec3::new(1, 208, 2 + row * 2);
            parts.push((start, "angle-gear"));
            if row > 0 {
                parts.push((start - IVec3::Z, "axle"));
            }
            for n in 1..=32 {
                let at = start + IVec3::X * n * 2;
                parts.push((at - IVec3::X, "axle-east"));
                parts.push((at, "angle-gear"));
                let down = (1..=8).map(|n| at - IVec3::Y * n);
                parts.extend(down.map(|at| (at, "screw-pump")));
            }
        }
        assert_eq!(Shop::settle("one-shaft", &parts, &[]), [1, 0]);
    }

    /// Wheels at one wide sheet of channels, in which everything leads everywhere, take longer to
    /// look around, but no tick does more than its share of that.
    #[test]
    fn a_net_of_channels_fits_into_a_tick() {
        let tops: Vec<_> = (0..240)
            .map(|n| IVec3::new(17 + 3 * (n % 15), 202, 2 + 6 * (n / 15)))
            .collect();
        let is_gap = |at: IVec3| {
            let sides = [IVec3::X, IVec3::Z, IVec3::NEG_Z];
            sides.iter().any(|side| tops.contains(&(at - side)))
        };
        let mut parts = Vec::new();
        for z in 0..96 {
            parts.push((IVec3::new(15, 202, z), "water-fresh"));
            let row = (16..63).map(|x| IVec3::new(x, 202, z));
            let row = row.filter(|&at| !is_gap(at));
            parts.extend(row.map(|at| (at, "water-channel-wet")));
        }
        let hubs = tops.iter().map(|top| top - IVec3::Y * 2);
        parts.extend(hubs.map(|hub| (hub, "water-wheel")));
        assert_eq!(Shop::settle("net", &parts, &[]), [240, 0]);
    }

    impl Shop {
        /// Let a headless server take over, in which nobody is near and the clock runs.
        fn open(self, name: &str, machinery: Machinery) -> Harness {
            let mut h = Harness::new(name);
            let world = h.app.world_mut();
            let clock = world.resource::<WorldClock>();
            let awake = WorldClock::builder().time(clock.time());
            let awake = awake.calendar(clock.calendar()).paused(false).build();
            world.insert_resource(awake);
            world.insert_resource(self.chunks);
            world.insert_resource(machinery);
            h
        }
    }

    /// Pumps far away from everybody, all in the same rhythm, take turns with their pools.
    #[test]
    fn every_pump_gets_its_turn() {
        let mut shop = Shop::new();
        for x in 1..6 {
            for z in -3..1 {
                let air = voxelith_core::Chunk::uniform(BlockId::AIR);
                shop.chunks.0.insert(ChunkPos(IVec3::new(x, 6, z)), air);
            }
        }
        let (mut parts, mut ponds) = (Vec::new(), Vec::new());
        for n in 0..48 {
            let base = IVec3::new(32 * (n % 6), 0, 12 * (n / 6) - 91);
            for (x, z) in (1..=8).flat_map(|x| (-3..=4).map(move |z| (x, z))) {
                let at = base + IVec3::new(x, 213, z);
                shop.put(BlockPos(at), "water-fresh");
            }
            for x in 9..=13 {
                let at = base + IVec3::new(x, 213, 1);
                shop.put(BlockPos(at), "water-channel-wet");
            }
            parts.extend(
                [
                    ([13, 211, 1], "water-wheel"),
                    ([13, 211, 0], "angle-gear"),
                    ([13, 210, 0], "large-gear-upright"),
                    ([15, 210, 0], "pinion-upright"),
                    ([15, 209, 0], "screw-pump"),
                ]
                .map(|(at, code)| (base + IVec3::from(at), code)),
            );
            let pond = (15..30).map(|x| BlockPos(base + IVec3::new(x, 208, 0)));
            let pond: Vec<_> = pond.collect();
            for &at in &pond {
                shop.put(at, "water-fresh");
            }
            ponds.push(pond);
        }
        let machinery = shop.rig(&parts);
        let mut h = shop.open("every-pump", machinery);
        let world = h.app.world_mut();
        for _ in 0..500 {
            let step = std::time::Duration::from_millis(50);
            world.resource_mut::<Time<Fixed>>().advance_by(step);
            world.run_system_cached(Machinery::run).unwrap();
        }
        let chunks = world.resource::<ChunkMap>();
        let gone = ponds.iter().map(|pond| {
            let gone =
                |at: &&BlockPos| chunks.block(**at) == Some(BlockId::AIR);
            pond.iter().filter(gone).count()
        });
        let gone: Vec<_> = gone.collect();
        let [least, most] = [gone.iter().min(), gone.iter().max()];
        assert!(
            least > Some(&1)
                && most.zip(least).unwrap().0 - least.unwrap() <= 2,
            "{gone:?}"
        );
    }

    /// Many pumps that have stopped do not wait for their networks again, and each step of a
    /// skipped night dries their channels right away.
    #[test]
    fn far_pumps_stop_in_a_row() {
        let mut shop = Shop::new();
        let mut parts = Vec::new();
        for (x, n) in (0..10).flat_map(|x| (0..10).map(move |n| (x, n))) {
            let at = IVec3::new(1 + 3 * x, 200, -4 * n);
            parts.push((at, "screw-pump-pouring"));
            shop.put(BlockPos(at + IVec3::X), "water-channel-wet");
        }
        let machinery = shop.rig(&parts);
        let content = Arc::clone(&shop.content);
        let mut h = shop.open("far-pumps", machinery);
        let world = h.app.world_mut();
        // Without anybody the clock would stop.
        let player = world.spawn_empty().id();
        let allowance = default();
        world.spawn(crate::session::Session { player, allowance });
        let left = |world: &World, wet: bool| {
            let chunks = world.resource::<ChunkMap>();
            let is_left = |at: &IVec3| {
                let at = if wet { at + IVec3::X } else { *at };
                let block = chunks.block(BlockPos(at)).unwrap();
                let def = content.blocks.def(block).unwrap();
                def.code.contains(if wet { "wet" } else { "pouring" })
            };
            parts.iter().filter(|it| is_left(&it.0)).count()
        };
        let mut counts = Vec::new();
        for _ in 0..200 {
            let step = std::time::Duration::from_millis(50);
            world.resource_mut::<Time<Fixed>>().advance_by(step);
            world.run_schedule(crate::step::Step::World);
            // The shafts stay as they are, so nobody searches them again.
            let machinery = world.resource::<Machinery>();
            assert!(machinery.changed.is_empty());
            assert_eq!(machinery.networks.len(), 100);
            counts.push(left(world, false));
            assert_eq!(left(world, true), counts[counts.len() - 1]);
        }
        let first = counts.iter().position(|it| *it < 100).expect("a stop");
        let last = counts.iter().position(|it| *it == 0).expect("an end");
        assert_eq!(last - first, 24, "{counts:?}");
    }

    /// A pump that begins to turn does not go on with the long pauses of one that rests.
    #[test]
    fn pumps_search_as_often_as_they_turn() {
        let mut shop = Shop::new();
        // One cell too many for a pool.
        let cells = (0..=Machine::POOL as i32)
            .map(|n| IVec3::new(1 + n % 25, 199, -1 - n / 25));
        let cells: Vec<_> = cells.collect();
        for &at in &cells {
            shop.put(BlockPos(at), "water-fresh");
        }
        let pump = cells[60] + IVec3::Y;
        let machinery = shop.rig(&[(pump, "screw-pump")]);
        let mut h = shop.open("search-pump", machinery);
        let world = h.app.world_mut();
        let state = |world: &mut World, rpm: f32, steps: u32| {
            for _ in 0..steps {
                let mut machinery = world.resource_mut::<Machinery>();
                for network in machinery.networks.values_mut() {
                    network.rpm = rpm;
                }
                let step = std::time::Duration::from_millis(50);
                world.resource_mut::<Time<Fixed>>().advance_by(step);
                world.run_system_cached(Machinery::run).unwrap();
            }
            let machinery = world.resource::<Machinery>();
            machinery.networks.values().next().unwrap().engines[0].state
        };
        let endless = EngineState::Lacks(voxelith_protocol::Hitch::Endless);
        assert_eq!(state(world, 0., 30), endless);
        let mut chunks = world.resource_mut::<ChunkMap>();
        let last = BlockPos(cells[Machine::POOL]);
        let chunk = chunks.0.get_mut(&last.chunk()).unwrap();
        chunk.set_environment(last.local(), BlockId::AIR);
        assert_eq!(state(world, 0., 20), endless);
        assert_ne!(state(world, 30., 41), endless);
    }

    /// A pump that rests gets its turn as well, however many others turn beside it.
    #[test]
    fn resting_pumps_get_their_turn() {
        let mut shop = Shop::new();
        for (x, z) in (1..30).flat_map(|x| (0..30).map(move |z| (x, z))) {
            shop.put(BlockPos(IVec3::new(x, 199, -z)), "water-fresh");
        }
        let parts: Vec<_> = (0..14 * 14)
            .map(|n| IVec3::new(1 + 2 * (n % 14), 200, -1 - 2 * (n / 14)))
            .map(|at| (at, "screw-pump"))
            .collect();
        let machinery = shop.rig(&parts);
        let mut h = shop.open("rest-pumps", machinery);
        let world = h.app.world_mut();
        let rest = BlockPos(parts[195].0);
        for _ in 0..400 {
            let mut machinery = world.resource_mut::<Machinery>();
            for network in machinery.networks.values_mut() {
                let turns = network.engines[0].pos != rest;
                network.rpm = if turns { 30. } else { 0. };
            }
            let step = std::time::Duration::from_millis(50);
            world.resource_mut::<Time<Fixed>>().advance_by(step);
            world.run_system_cached(Machinery::run).unwrap();
        }
        let machinery = world.resource::<Machinery>();
        let engines = machinery.networks.values().flat_map(|it| &it.engines);
        let endless = EngineState::Lacks(voxelith_protocol::Hitch::Endless);
        for engine in engines {
            assert_eq!(engine.state, endless, "{:?}", engine.pos);
        }
    }

    /// A wheel in a network that changes all the time keeps its place in the line. Only one that
    /// looks another way gets a new look at once.
    #[test]
    fn wheels_wait_for_their_turn() {
        let mut shop = Shop::new();
        let pos = BlockPos(IVec3::new(8, 200, 8));
        let mut machinery = shop.rig(&[(pos.0, "water-wheel")]);
        let content = Arc::clone(&shop.content);
        let patrol = |machinery: &mut Machinery| {
            let mut networks = machinery.networks.values_mut();
            networks.next().unwrap().wheels[0].patrol
        };
        machinery.rebuild(&shop.chunks, &content);
        assert!(patrol(&mut machinery) < -1e9);
        let network = machinery.networks.values_mut().next().unwrap();
        network.wheels[0].patrol = 1.5;
        for (code, left) in
            [("water-wheel-silted", 1.5), ("water-wheel-east", -1.)]
        {
            shop.put(pos, code);
            machinery.changed.insert(pos);
            machinery.rebuild(&shop.chunks, &content);
            let patrol = patrol(&mut machinery);
            assert!((patrol - left).abs() < 0.1 || patrol < left, "{patrol}");
            assert_eq!(patrol < 0., left < 0., "{code}");
        }
    }

    /// A storm tears four sails off, whether they are new, worn or below snow, and the others
    /// stay as old as they were.
    #[test]
    fn storms_leave_the_other_sails() {
        use bevy::ecs::system::RunSystemOnce;
        let mut h = Harness::new("storm-sails");
        let world = h.app.world_mut();
        let pos = BlockPos(IVec3::new(8, 200, 8));
        for (before, after) in [
            ("8", Some("4")),
            ("8-snowy", Some("4")),
            ("8-worn", Some("4-worn")),
            ("4", None),
            ("4-worn", None),
        ] {
            let mut shop = Shop::new();
            shop.put(pos, &format!("windmill-rotor-{before}"));
            let mut network = shop.network(pos);
            network.mills[0].wind = Windmill::STORM + 0.5;
            network.balance = network.rest();
            let piece = network.weaken(Network::STORM).expect("a storm");
            let chunk = shop.chunks.0.get_mut(&pos.chunk()).unwrap();
            chunk.tended.insert(pos.local(), 17);
            let chunk = shop.chunks.0.remove(&pos.chunk()).unwrap();
            let mut chunks = world.resource_mut::<ChunkMap>();
            chunks.0.insert(pos.chunk(), chunk);
            let wreck =
                move |mut terrain: TerrainWriter<'_, '_>,
                      mut sky: ResMut<'_, Environment>| {
                    terrain.wreck(&mut sky, piece).expect("news");
                };
            world.run_system_once(wreck).unwrap();
            let chunks = world.resource::<ChunkMap>();
            let left = chunks.block(pos).unwrap();
            let left = &shop.content.blocks.def(left).unwrap().code;
            let hub = after.map_or("base:windmill-rotor".into(), |it| {
                format!("base:windmill-rotor-{it}")
            });
            assert_eq!(left.as_str(), hub, "{before}");
            let age = chunks.0[&pos.chunk()].tended.get(&pos.local());
            assert_eq!(age.copied(), Some(17), "{before}");
        }
    }

    impl Shop {
        /// Have many stones ground at once, and tell in how many networks they are and how many
        /// of them work. Of twenty ticks no more than one may take longer than a millisecond,
        /// or some more without optimization.
        fn settle(
            name: &str,
            parts: &[(IVec3, &str)],
            belts: &[(IVec3, IVec3)],
        ) -> [usize; 2] {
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
                let belt = content.items.id("base:leather-belt").unwrap();
                let stack = ItemStack::fresh(belt, 1, &content).unwrap();
                for &(at, way) in belts {
                    for (at, way) in [(at, way), (at + way, -way)] {
                        let pos = BlockPos(at);
                        let note = CellNote::Strap(Strung { way, stack });
                        let chunk = chunks.0.get_mut(&pos.chunk()).unwrap();
                        chunk.set_note(pos.local(), Some(note));
                    }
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
