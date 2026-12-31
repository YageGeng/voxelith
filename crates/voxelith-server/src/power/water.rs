//! Let water turn wheels, and shafts lift water, blow into forges and squeeze juice.
use bevy::{
    math::Vec3Swizzles,
    platform::collections::{HashMap, HashSet},
    prelude::*,
};
use typed_builder::TypedBuilder;
use voxelith_climate::{Latitude, Season};
use voxelith_core::{
    Bed, Bellows, Bench, BlockId, BlockPos, Drive, Duct, Face, FireState, Flow,
    Hearth, Machine, PartKind, PowerNode, Race, Task, Tub, WaterFlaw,
    WaterSite, WaterWheel,
};
use voxelith_protocol::{EngineState, Hitch};

use super::{
    Engine, Machinery, Network, Yard,
    run::{Done, Land},
};
use crate::{ColumnLoader, environment::Environment, terrain::TerrainWriter};

/// A water wheel in a network.
#[derive(Clone, Copy, TypedBuilder)]
pub(super) struct Paddle {
    pub(super) node: usize,
    pub(super) pos: BlockPos,
    pub(super) kind: WaterWheel,
    /// The way in which its buckets go at the top or at the bottom.
    along: IVec3,
    /// Nothing before the first look around.
    #[builder(default)]
    pub(super) site: Option<WaterSite>,
    /// Where its channel begins. All wheels behind the same inlet share the water.
    #[builder(default)]
    pub(super) inlet: Option<BlockPos>,
    /// The last race that was good for sure, see [`Race::find`].
    #[builder(default)]
    race: Option<Race>,
    /// The seconds until the next look at the channels around. The first one is overdue.
    #[builder(default = f32::NEG_INFINITY)]
    pub(super) patrol: f32,
}

/// Several parts of a pump, one above the other.
#[derive(Clone, Copy, Debug, PartialEq, TypedBuilder)]
pub(super) struct Pump {
    /// The lowest one, which stands in the water or beside it.
    foot: BlockPos,
    height: u32,
    /// What it does with the water, or what it is missing.
    #[builder(default = Err(Hitch::Thirsty))]
    goal: Result<Use, Hitch>,
    /// The seconds until the next look at both ends. The first one is overdue.
    #[builder(default = f32::NEG_INFINITY)]
    look: f32,
    /// Why nobody can empty the water around the foot. Until somebody has searched all of it, the
    /// pump just begins.
    #[builder(default)]
    pool: Option<Hitch>,
    /// The seconds until the next search of that water. A new pump gets in line behind all that
    /// wait for it already.
    #[builder(default)]
    search: f32,
    /// The seconds since somebody has seen it bring water into a channel.
    #[builder(default)]
    lull: f32,
}

/// Where the water of a pump goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Use {
    /// Into a channel or a gutter.
    Feeds,
    /// Nowhere, so that a pool gets empty.
    Drains,
}

impl Paddle {
    /// Take over a part of a network.
    pub(super) fn new(
        (place, node): (usize, &PowerNode),
        kind: WaterWheel,
    ) -> Self {
        let along = node.part.front.normal().cross(IVec3::Y);
        let wheel = Self::builder().node(place).pos(node.pos).kind(kind);
        wheel.along(along).build()
    }

    /// Go on with what is known about the water of the same wheel. It also keeps its place in the
    /// line for the next look, or one shaft that changes all the time would never let another one
    /// have a turn.
    pub(super) fn follow(&mut self, old: &Self) {
        if self.along.abs() == old.along.abs() {
            (self.site, self.inlet) = (old.site, old.inlet);
            self.race = old.race;
            self.patrol = old.patrol;
        }
    }

    /// Tell how much the water gives at the rated speed.
    pub(super) fn kw(&self) -> f32 {
        self.site.map_or(0., |site| {
            let WaterWheel {
                over_kw, under_kw, ..
            } = self.kind;
            site.factor() * if site.over { over_kw } else { under_kw }
        })
    }

    /// Push the network with that.
    pub(super) fn drive(&self) -> Drive {
        Drive {
            node: self.node,
            stall: self.kind.stall(self.kw()),
            free: self.kind.free_rpm(),
        }
    }
}

impl Machinery {
    /// One tick begins no more looks at channels after it has read so many cells for them, and
    /// just as many for pumps. The others wait for their turn.
    const READS: usize = 20_000;

    /// Look for the water of some wheels in each tick, and share it among all behind the same
    /// inlet. Lists the turning ones among them.
    pub(super) fn look_for_water(
        &mut self,
        seconds: f32,
        land: &Land<'_>,
    ) -> Vec<BlockPos> {
        let networks = self.networks.values_mut();
        let wheels = networks.flat_map(|network| {
            let turns = network.rpm > 0.;
            network.wheels.iter_mut().map(move |it| (turns, it))
        });
        let mut wheels: Vec<_> = wheels.collect();
        for (_, wheel) in &mut wheels {
            wheel.patrol -= seconds;
        }
        wheels.sort_unstable_by(|a, b| a.1.patrol.total_cmp(&b.1.patrol));
        land.reads.set(0);
        let mut turning = Vec::new();
        for (turns, wheel) in &mut wheels {
            if wheel.patrol > 0. || land.reads.get() >= Self::READS {
                break;
            }
            let (site, race) = land.water(wheel);
            (wheel.site, wheel.inlet) = (Some(site), race.map(|it| it.inlet));
            wheel.patrol = Self::PATROL;
            turning.extend((*turns && wheel.kw() > 0.).then_some(wheel.pos));
        }
        let mut sharers: HashMap<BlockPos, u8> = HashMap::new();
        for at in wheels.iter().filter_map(|it| it.1.inlet) {
            let count = sharers.entry(at).or_default();
            *count = count.saturating_add(1);
        }
        for (_, wheel) in wheels {
            let count = wheel.inlet.and_then(|at| sharers.get(&at));
            if let Some((site, &count)) = wheel.site.as_mut().zip(count) {
                site.sharers = count;
            }
        }
        turning
    }

    /// Look at both ends of every pump now and then. Those that would empty a pool also search all
    /// of that. This takes some time, so that a tick only gets to those that have waited the longest,
    /// and rather to one that turns.
    pub(super) fn look_down(&mut self, seconds: f32, land: &Land<'_>) {
        let [turning, resting] = Pump::SEARCH;
        let mut due = Vec::new();
        for network in self.networks.values_mut() {
            let still = network.rpm <= 0.;
            let nodes = &network.shafts.nodes;
            for engine in &mut network.engines {
                let turn = nodes.get(engine.node).map_or(0., |it| it.turn);
                let runs = engine.kind.runs_at(network.rpm * turn.abs())
                    && engine.state == EngineState::Working;
                let Some(pump) = &mut engine.pump else {
                    continue;
                };
                pump.look -= seconds;
                if pump.look <= 0. {
                    pump.goal = land.pumped(pump, engine.pos);
                    pump.look = Pump::LOOK;
                    // Only now it is sure that it really brings water.
                    if runs && pump.goal == Ok(Use::Feeds) {
                        pump.lull = 0.;
                    }
                }
                if !still {
                    pump.search = pump.search.min(turning);
                }
                // Nobody waits for a search without any pool.
                if pump.goal != Ok(Use::Drains) {
                    (pump.search, pump.pool) = (0., None);
                    continue;
                }
                pump.search -= seconds;
                if pump.search <= 0. {
                    // Those that rest are behind by as long as they have time, but not for good.
                    let place = pump.search - if still { 0. } else { resting };
                    due.push((place, still, pump));
                }
            }
        }
        due.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        land.reads.set(0);
        for (_, still, pump) in due {
            if land.reads.get() >= Self::READS {
                break;
            }
            pump.pool = land.search(pump.foot).err();
            pump.search = if still { resting } else { turning };
        }
    }

    /// Name the next pumps that begin or stop pouring, if they still have to by now. Water can have
    /// gone since the last look, and none may come out of a pump that has never had any.
    pub(super) fn pour(&mut self, land: &Land<'_>) -> Vec<BlockPos> {
        /// So many of them at most in one step, because all channels around each of them have to be
        /// searched at once.
        const MOST: usize = 4;
        let (mut next, mut later) = (Vec::new(), Vec::new());
        while next.len() < MOST
            && let Some(pos) = self.spouts.pop_front()
        {
            let Some(&(number, place)) = self.owners.get(&pos) else {
                continue;
            };
            let Some(network) = self.networks.get_mut(&number) else {
                continue;
            };
            let engines = &mut network.engines;
            let engine = engines.binary_search_by_key(&place, |it| it.node);
            let mut engine = engine.ok().and_then(|at| engines.get_mut(at));
            if let Some(engine) = &mut engine
                && let Some(pump) = &mut engine.pump
                && engine.kind.pours()
            {
                // Its water can have come back since the last look. Whether the shaft is strong
                // enough for it as well only shows once the network has been settled.
                let node = network.shafts.nodes.get(place);
                let turn = node.map_or(0., |it| it.turn.abs());
                if engine.kind.runs_at(network.rpm * turn)
                    && land.pumped(pump, pos) == Ok(Use::Feeds)
                {
                    pump.goal = Ok(Use::Feeds);
                    match engine.state {
                        EngineState::Working => pump.lull = 0.,
                        EngineState::Lacks(_) => {
                            later.push(pos);
                            continue;
                        },
                        _ => {},
                    }
                }
            } else if let Some(engine) = engine
                && let Some(pump) = &mut engine.pump
            {
                // Another part has just gone on top of it. The channel beside the old one is no
                // source for the same pump.
                if land.pours_below(pump, pos) {
                    later.push(pos);
                    continue;
                }
                pump.goal = land.pumped(pump, pos);
                pump.lull = 0.;
            }
            let node = network.shafts.nodes.get(place);
            let flips = node.is_some_and(|it| match it.part.kind {
                PartKind::Machine(kind) => network.pours_on(place, &kind),
                _ => false,
            });
            if flips && !self.settled.contains_key(&pos) {
                self.settled.insert(pos, Self::PAUSE);
                next.push(pos);
            }
        }
        self.spouts.extend(later);
        next
    }

    /// Let those pumps that have lifted enough for that take a cell out of their pools, each named
    /// by its highest and its lowest part. Every one of them searches its pool once more, so only
    /// those that have waited the longest get to that in a tick.
    pub(super) fn drain(&mut self) -> Vec<[BlockPos; 2]> {
        /// So many cells of water go away in one tick at most.
        const MOST: usize = 8;
        let engines = self.networks.values_mut().flat_map(|it| &mut it.engines);
        let mut full: Vec<_> = engines
            .filter(|it| {
                it.state == EngineState::Working
                    && it.done >= Machine::CELL
                    && it.pump.is_some_and(|it| it.verdict() == Ok(Use::Drains))
            })
            .collect();
        full.sort_unstable_by(|a, b| b.done.total_cmp(&a.done));
        let turns = full.into_iter().take(MOST).filter_map(|engine| {
            // A long step still only takes one cell, and the rest waits for the next one.
            engine.done -= Machine::CELL;
            Some([engine.pos, engine.pump?.foot])
        });
        turns.collect()
    }
}

impl Pump {
    /// The seconds between two looks at both ends.
    const LOOK: f32 = 1.;
    /// The seconds between two searches of a pool, for a pump that turns and for one that rests.
    const SEARCH: [f32; 2] = [1., 10.];

    /// Tell what the pump can do, or what keeps it from that.
    fn verdict(&self) -> Result<Use, Hitch> {
        match (self.goal, self.pool) {
            (Ok(Use::Drains), Some(hitch)) => Err(hitch),
            (goal, _) => goal,
        }
    }
}

impl Land<'_> {
    /// Tell what a cell means to the water on its way to a wheel.
    fn bed(&self, pos: BlockPos) -> Bed {
        self.reads.set(self.reads.get() + 1);
        if !pos.in_world() {
            return Bed::Solid;
        }
        let Some(block) = self.chunks.block(pos) else {
            return Bed::Unseen;
        };
        let fresh = &self.environment.simulation.model.blocks;
        if [fresh.water, fresh.ice].contains(&block) {
            return Bed::Lake;
        }
        let Some(def) = self.content.blocks.def(block) else {
            return Bed::Solid;
        };
        match def.flow() {
            Some(Flow::Wet(_)) => Bed::Run,
            _ if def.fluid => Bed::Sea,
            _ if block == BlockId::AIR || !def.solid => Bed::Gap,
            _ => Bed::Solid,
        }
    }

    /// Judge the place of a wheel, and find the way of its water.
    fn water(&self, wheel: &mut Paddle) -> (WaterSite, Option<Race>) {
        let (over, race) =
            Race::find(wheel.pos, wheel.along, &mut wheel.race, |pos| {
                self.bed(pos)
            });
        let site = WaterSite::builder().over(over);
        let site = site.top(race.map(|it| it.top));
        let Ok(race) = race else {
            return (site.build(), None);
        };
        let climate = self.loader.climate(race.lake.column());
        let rainfall = climate.map_or(1., |it| it.annual_at(race.lake).1);
        let calendar = &self.environment.simulation.calendar;
        let side = Latitude::at(race.lake.0.z).hemisphere;
        let [spring, summer, autumn, winter] = WaterSite::SEASONS;
        let season = match self.time.season(calendar, side) {
            Season::Spring => spring,
            Season::Summer => summer,
            Season::Autumn => autumn,
            Season::Winter => winter,
        };
        let Some(frozen) = self.is_frozen(race.lake) else {
            let unseen = Err(WaterFlaw::Unseen);
            let site = WaterSite::builder().over(over).top(unseen);
            return (site.build(), None);
        };
        let site = site.frozen(frozen);
        let site = site.level(WaterSite::level_at(season, rainfall));
        (site.build(), Some(race))
    }

    /// Tell whether a lake is frozen around one cell of it. Each cell freezes at its own time, so
    /// that a single one means nothing. Nobody knows that if the cells out of sight decide.
    fn is_frozen(&self, lake: BlockPos) -> Option<bool> {
        const AROUND: std::ops::RangeInclusive<i32> = -2..=2;
        let (mut ice, mut water, mut unseen) = (0, 0, 0);
        for (x, z) in AROUND.flat_map(|x| AROUND.map(move |z| (x, z))) {
            let at = BlockPos(lake.0 + IVec3::new(x, 0, z));
            match self.bed(at) {
                Bed::Lake if self.environment.freezes(at) => ice += 1,
                Bed::Lake => water += 1,
                Bed::Unseen => unseen += 1,
                _ => {},
            }
        }
        let frozen = ice >= water + unseen;
        (frozen || ice + unseen < water).then_some(frozen)
    }

    /// Lay out everything that a machine works with.
    pub(super) fn bench(&self, engine: &Engine) -> Option<Bench> {
        let below = BlockPos(engine.pos.0 - IVec3::Y);
        let block = self.chunks.block(below);
        let def = block.and_then(|block| self.content.blocks.def(block));
        let tub = def.and_then(|def| def.barrel()).map(|holds| Tub {
            barrel: self.chunks.barrel(below),
            holds,
        });
        Some(Bench {
            layout: engine.layout?,
            slots: self.chunks.chest(engine.pos),
            tub,
        })
    }

    /// Tell whether a machine without any work only misses a barrel for its juice.
    pub(super) fn lacks_tub(
        &self,
        engine: &Engine,
        bench: &Bench,
    ) -> EngineState {
        if engine.kind.lacks_tub(bench, self.content) {
            EngineState::Lacks(Hitch::Tub)
        } else {
            EngineState::Idle
        }
    }

    /// Look at the coals in front of some bellows.
    fn coals(&self, engine: &Engine) -> Option<(BlockPos, f64)> {
        let at = engine.ahead?;
        let fires = self.content.fire.as_ref()?;
        let hearth = fires.hearth(self.chunks.block(at)?);
        let Some(FireState::Forge(coals)) = self.chunks.fire(at) else {
            return None;
        };
        (hearth == Some((Hearth::Forge, true))).then_some((at, coals.blown))
    }

    /// Tell whether some bellows find a burning forge.
    pub(super) fn fanned(&self, engine: &Engine) -> EngineState {
        self.coals(engine)
            .map_or(EngineState::Idle, |_| EngineState::Working)
    }

    /// Find out what a pump can do with the water at its foot.
    fn pumped(&self, pump: &Pump, top: BlockPos) -> Result<Use, Hitch> {
        if pump.height > Machine::LIFT {
            return Err(Hitch::High);
        }
        let sides = |pos: BlockPos| {
            Race::SIDES.map(|side| BlockPos(pos.0 + side)).into_iter()
        };
        let foot = pump.foot;
        let below = BlockPos(foot.0 - IVec3::Y);
        let beds: Vec<_> = sides(foot).map(|at| self.bed(at)).collect();
        let under = self.bed(below);
        // The channel beside a single part is its own, which is no source for it.
        let fresh = matches!(under, Bed::Lake | Bed::Run)
            || beds.contains(&Bed::Lake)
            || pump.height > 1 && beds.contains(&Bed::Run);
        let salty = under == Bed::Sea || beds.contains(&Bed::Sea);
        if !fresh && !salty {
            // The water can be right behind the edge of the loaded land.
            let is_lost = under == Bed::Unseen || beds.contains(&Bed::Unseen);
            return Err(if is_lost {
                Hitch::Unseen
            } else {
                Hitch::Thirsty
            });
        }
        let yard = Yard {
            chunks: self.chunks,
            content: self.content,
        };
        match yard.outlet(top) {
            Ok(Use::Feeds) if !fresh => Err(Hitch::Salty),
            outlet => outlet,
        }
    }

    /// Tell whether water still comes out of any part below the highest one.
    fn pours_below(&self, pump: &Pump, top: BlockPos) -> bool {
        (pump.foot.0.y..top.0.y).any(|y| {
            let block = self.chunks.block(BlockPos(top.0.with_y(y)));
            let machine = block.and_then(|it| self.content.power.machine(it));
            machine.is_some_and(Machine::pours)
        })
    }

    /// Search the water around the foot of a pump, and tell what keeps anybody from emptying it.
    fn search(&self, foot: BlockPos) -> Result<(), Hitch> {
        let yard = Yard {
            chunks: self.chunks,
            content: self.content,
        };
        let pool = yard.pool(foot, self.environment);
        let cells = pool.as_ref().map_or(Machine::POOL, Vec::len);
        self.reads.set(self.reads.get() + cells * Face::ALL.len());
        match pool? {
            // Nobody can empty a channel, so its water has to go into another one.
            pool if pool.is_empty() => Err(Hitch::Walled),
            pool if pool.iter().any(|&it| self.loader.is_claimed(it)) => {
                Err(Hitch::Claimed)
            },
            _ => Ok(()),
        }
    }
}

impl Yard<'_> {
    /// Tell where water from the top of a pump goes: into a channel or a gutter, or else down
    /// beside it. Whoever shuts a gate there wants to keep the water, even if nobody sees that.
    fn outlet(&self, top: BlockPos) -> Result<Use, Hitch> {
        let (mut unseen, mut shut, mut open) = (false, false, false);
        for side in Race::SIDES {
            let Some(block) = self.chunks.block(BlockPos(top.0 + side)) else {
                unseen = true;
                continue;
            };
            let def = self.content.blocks.def(block);
            let gutter = def.and_then(|def| def.duct()) == Some(Duct::Gutter);
            match def.and_then(|def| def.flow()) {
                Some(Flow::Shut) => shut = true,
                Some(_) => return Ok(Use::Feeds),
                None if gutter => return Ok(Use::Feeds),
                None => {
                    let fills = def.is_some_and(|it| it.solid || it.fluid);
                    open |= block == BlockId::AIR || !fills;
                },
            }
        }
        if unseen {
            Err(Hitch::Unseen)
        } else if shut {
            Err(Hitch::Shut)
        } else if open {
            Ok(Use::Drains)
        } else {
            Err(Hitch::Walled)
        }
    }

    /// List all water that hangs together with that around the foot of a pump, unless it is too
    /// much or goes on into land that is not in memory.
    fn pool(
        &self,
        foot: BlockPos,
        environment: &Environment,
    ) -> Result<Vec<BlockPos>, Hitch> {
        let ice = environment.simulation.model.blocks.ice;
        let wet = |pos: BlockPos| {
            let block = self.chunks.block(pos).ok_or(Hitch::Unseen)?;
            Ok(block == ice || self.content.blocks.is_fluid(block))
        };
        let near = |pos: BlockPos| {
            Face::ALL.map(|side| BlockPos(pos.0 + side.normal()))
        };
        let mut known = HashSet::new();
        let mut pool = Vec::new();
        for at in near(foot) {
            if at.in_world()
                && at.0.y <= foot.0.y
                && wet(at)?
                && known.insert(at)
            {
                pool.push(at);
            }
        }
        let mut next = 0;
        while let Some(&pos) = pool.get(next) {
            for at in near(pos) {
                if at.in_world() && wet(at)? && known.insert(at) {
                    pool.push(at);
                }
            }
            if pool.len() > Machine::POOL {
                return Err(Hitch::Endless);
            }
            next += 1;
        }
        Ok(pool)
    }
}

impl TerrainWriter<'_, '_> {
    /// Take one cell out of the pool around the foot of a pump: the highest one, and among those
    /// the farthest. Tells whether there was any. Since the last look at the pump somebody can
    /// have built a channel or a gate at its top.
    pub(super) fn siphon(
        &mut self,
        environment: &mut Environment,
        loader: &ColumnLoader,
        [top, foot]: [BlockPos; 2],
    ) -> bool {
        let yard = Yard {
            chunks: &self.chunks,
            content: &self.registry.0,
        };
        if yard.outlet(top) != Ok(Use::Drains) {
            return false;
        }
        let pool = yard.pool(foot, environment);
        let far = |pos: &BlockPos| {
            let way = pos.0.xz().distance_squared(foot.0.xz());
            (pos.0.y, way, pos.0.to_array())
        };
        // The pool can hang together with another one since the last look at it.
        let pool = pool.unwrap_or_default();
        let is_claimed = pool.iter().any(|&at| loader.is_claimed(at));
        let highest = pool.into_iter().max_by_key(far);
        let Some(pos) = highest.filter(|_| !is_claimed) else {
            return false;
        };
        let Some(old) = self.cell(pos) else {
            return false;
        };
        // A stone on the ground of the pool stays, and plants of the water come loose.
        let blocks = &self.registry.0.blocks;
        let stays = old
            .inner
            .filter(|&id| blocks.def(id).is_some_and(|def| def.solid));
        let left = stays.unwrap_or(BlockId::AIR);
        if stays.is_none() && old.inner.is_some() {
            self.spill(pos, left.into(), pos, None, true);
        }
        self.commit(environment, &[(pos, left.into())]);
        true
    }
}

impl Engine {
    /// What bellows on a shaft do in one go, in minutes of the world. They blow again before
    /// half of that is over.
    pub(super) const DRAFT: Bellows = Bellows {
        puff: 10.,
        lungs: 10.,
    };
    /// Water runs out of a pump that has just been loaded for so many seconds more, in which its
    /// shaft has to get going again.
    const LEFT: f32 = 5.;
    /// Begin with a column of parts of a pump, if this is the highest one. It does the work of
    /// all of them.
    pub(super) fn pump(
        node: usize,
        top: BlockPos,
        mut kind: Machine,
        yard: &Yard<'_>,
    ) -> Option<Self> {
        let lifts = |pos: BlockPos| {
            let block = yard.chunks.block(pos);
            let machine = block.and_then(|it| yard.content.power.machine(it));
            machine.is_some_and(Machine::lifts)
        };
        if lifts(BlockPos(top.0 + IVec3::Y)) {
            return None;
        }
        let down =
            |deep: &u32| lifts(BlockPos(top.0 - IVec3::Y * *deep as i32));
        let height = 1 + (1..).take_while(down).count() as u32;
        kind.kw *= height as f32;
        let foot = BlockPos(top.0 - IVec3::Y * (height as i32 - 1));
        // Nobody has written down for how long nothing has come out of it.
        let block = yard.chunks.block(top)?;
        let pours = yard.content.power.machine(block)?.pours();
        let lull = if pours {
            Machine::LULL - Self::LEFT
        } else {
            0.
        };
        let pump = Pump::builder().foot(foot).height(height).lull(lull);
        let pump = pump.build();
        let engine = Self::builder().node(node).pos(top).kind(kind);
        Some(engine.pump(Some(pump)).build())
    }

    /// Tell whether this is the same pump as before, whether or not water comes out of it.
    pub(super) fn is_same_pump(&self, old: &Self) -> bool {
        let size = |it: &Self| it.pump.map(|it| (it.foot, it.height));
        self.pump.is_some() && size(self) == size(old)
    }

    /// Go on with whatever the last look at both ends of this pump has found.
    pub(super) fn follow_water(&mut self, pump: Pump) {
        self.state = match pump.verdict() {
            Ok(_) => EngineState::Working,
            Err(hitch) => {
                self.done = 0.;
                EngineState::Lacks(hitch)
            },
        };
    }

    /// Hand over what bellows and pumps have got done.
    pub(super) fn serve(&mut self, land: &Land<'_>) -> Option<Done> {
        let from = self.pos;
        let Some(pump) = self.pump else {
            self.done = 0.;
            let (forge, blown) = land.coals(self)?;
            let left = (blown - land.time.total_hours) * 60.;
            return (left < f64::from(Self::DRAFT.puff) / 2.)
                .then_some(Done::Draft { from, forge });
        };
        // Whoever empties a pool waits for a turn, see [`Machinery::drain`].
        if pump.verdict() != Ok(Use::Feeds) || self.done < Machine::CELL {
            return None;
        }
        self.done = 0.;
        Some(Done::Lift { from })
    }
}

impl Network {
    /// Tell whether a part of a pump has to begin or to stop pouring water into the channel
    /// beside it.
    pub(super) fn pours_on(&self, place: usize, kind: &Machine) -> bool {
        let Task::Lift { pours } = kind.task else {
            return false;
        };
        // They are in the order of the parts, of which only the highest one of a pump is here.
        let engine = self.engines.binary_search_by_key(&place, |it| it.node);
        let engine = engine.ok().and_then(|it| self.engines.get(it));
        if pours {
            // Somebody can have put another part on top.
            let lull = engine.and_then(|it| it.pump).map(|it| it.lull);
            lull.is_none_or(|lull| lull > Machine::LULL)
        } else {
            engine.is_some_and(|it| self.feeds(it))
        }
    }

    /// Tell whether a pump brings water into a channel right now.
    fn feeds(&self, engine: &Engine) -> bool {
        let turn = self.shafts.nodes.get(engine.node);
        let turn = turn.map_or(0., |it| it.turn.abs());
        engine.state == EngineState::Working
            && engine.pump.is_some_and(|it| it.verdict() == Ok(Use::Feeds))
            && engine.kind.runs_at(self.rpm * turn)
    }

    /// Count the time since somebody has last seen every pump bring water, also while the shaft
    /// waits for land that is missing. Only a look at both ends begins anew. Otherwise a pump
    /// without any water could fill barrels for good.
    pub(super) fn count_lulls(&mut self, seconds: f32) {
        for engine in &mut self.engines {
            if let Some(pump) = &mut engine.pump {
                pump.lull += seconds;
            }
        }
    }
}
