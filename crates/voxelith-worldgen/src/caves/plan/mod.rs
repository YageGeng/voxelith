//! Decide where one system of caves runs, long before anybody digs it.
//!
//! The planner only knows what a system is made of. The shapes of its pieces, the land around
//! them and the way through all of it are up to the modules below.
mod dug;
mod grid;
mod mouth;
mod rock;
mod shapes;

use std::{collections::HashMap, f64::consts::TAU};

use glam::{DVec2, DVec3, IVec2, IVec3, Vec3Swizzles};
use typed_builder::TypedBuilder;
use voxelith_core::{BlockPos, CHUNK_SIZE, SplitMix64};

use super::{Cave, Share};
use crate::{Generator, WorldSeed, area::IRect, config::Caves, seed::Field3};
use dug::Dug;
use rock::Rock;
use shapes::{Hall, Passage};

/// The limits between which one kind of passage draws its size.
struct Gauge {
    length: (f64, f64),
    width: (f64, f64),
    height: (f64, f64),
}

/// Leads one system through the land of its square and checks every piece of it.
#[derive(TypedBuilder)]
#[builder(builder_method(vis = ""), builder_type(vis = ""))]
pub(super) struct Planner<'a> {
    world: &'a Generator,
    rules: &'a Caves,
    noise: &'a Field3,
    /// No cell outside of it is ever taken.
    area: IRect,
    rng: SplitMix64,
    rock: Rock<'a>,
    dug: Dug,
    /// From where to where one has to be able to walk, whatever else is dug.
    #[builder(default)]
    routes: Vec<(BlockPos, BlockPos)>,
    #[builder(default)]
    length: f64,
}

impl<'a> Planner<'a> {
    /// A square is given up after so many different systems.
    const ATTEMPTS: u32 = 5;
    /// The same for one passage or hall.
    const TRIES: u32 = 8;
    /// Slopes for walking fall by less than a block on each block.
    const SLOPE: f64 = 0.55;
    /// The way to a lode is not longer than this.
    const REACH: f64 = 72.;
    /// A pack may have more lodes near a cave than anybody needs to see.
    const GOALS: usize = 2;
    /// A fall does not end in the middle of its hall, but up to so much of the radius beside it.
    const ASLANT: f64 = 0.4;
    /// The passages from one hall down to the next.
    const WAY_ON: Gauge = Gauge {
        length: (14., 40.),
        width: (1.6, 3.),
        height: (3.7, 5.5),
    };
    const DEAD_END: Gauge = Gauge {
        length: (12., 28.),
        width: (1.5, 2.4),
        height: (3.4, 4.4),
    };

    /// Start with an untouched square, unless the draw leaves it so.
    pub(super) fn new(world: &'a Generator, square: IVec2) -> Option<Self> {
        let (rules, noise) = world.rules().caves.as_ref()?;
        let size = rules.spacing * CHUNK_SIZE;
        // One block of rock separates the systems of two squares.
        let area = IRect {
            min: square * size + 1,
            max: square * size + size - 2,
        };
        let inside = |p: IVec2| {
            let pos = BlockPos(p.extend(0).xzy());
            world.rules().border.contains_block(pos)
        };
        let draw = world.rules().seed.at(square, 0);
        if draw.unit(WorldSeed::CAVE) >= f64::from(rules.chance)
            || !inside(area.min - 1)
            || !inside(area.max + 1)
        {
            return None;
        }
        Some(
            Self::builder()
                .world(world)
                .rules(rules)
                .noise(noise)
                .area(area)
                .rng(SplitMix64(draw.hash(WorldSeed::CAVE_PLAN)))
                .rock(Rock::new(world, square, rules.spacing))
                .dug(Dug::new(square, rules.spacing))
                .build(),
        )
    }

    /// Try some systems until one of them suits the land and leads to one of the lodes that
    /// somebody else finds around its first hall. Without any lode the first system has to do.
    ///
    /// Everything comes from the seed and the land without any caves, so all columns agree.
    pub(super) fn settle(
        &mut self,
        goals: impl Fn(IRect) -> Vec<IVec3>,
    ) -> Option<Cave> {
        // The kind stays the same, or steep land would have hardly any shafts.
        let falls = self.unit() < f64::from(self.rules.shafts);
        let mut plain = None;
        for _ in 0..Self::ATTEMPTS {
            self.dug.clear();
            self.routes.clear();
            self.length = 0.;
            let Some(cave) = self.system(falls, &goals) else {
                continue;
            };
            // Another place in the square may have ore to show, which is worth a look.
            if falls || cave.ways.len() > 1 {
                return Some(cave);
            }
            plain.get_or_insert(cave);
        }
        plain
    }

    /// Lay out one whole system.
    fn system(
        &mut self,
        falls: bool,
        goals: impl Fn(IRect) -> Vec<IVec3>,
    ) -> Option<Cave> {
        let (mouth, first) = if falls {
            self.shaft_mouth()?
        } else {
            self.slope_mouth()?
        };
        let start = self.dug.floor_at(first.center)?;
        // Whatever needs a way for walking comes first, and the rest keeps out of it.
        if !falls {
            self.routes.push((mouth, start));
            if !self.is_passable() {
                return None;
            }
            for goal in
                goals(IRect::centered(first.center.xz(), Self::REACH as i32))
            {
                if self.routes.len() > Self::GOALS {
                    break;
                }
                self.lay_bare(first, goal);
            }
        }
        let halls = self.spread(first);
        if halls.len() < usize::from(*self.rules.halls.start()) {
            return None;
        }
        for _ in 0..1 + self.below(3) {
            let from = self.pick(&halls);
            self.guarded(|it| it.dead_end(from));
        }
        let ways = self.ways()?;
        let feet = halls.iter().map(|it| self.dug.floor_at(it.center));
        let feet: Box<[_]> = feet.collect::<Option<_>>()?;
        let water = self.water(&feet, &ways, start);
        let den = !falls && self.unit() < f64::from(self.rules.dens);
        #[expect(clippy::cast_sign_loss, reason = "a sum of distances")]
        let length = self.length as u32;
        Some(
            Cave::builder()
                .mouth(mouth)
                .is_walkable(!falls)
                .halls(feet)
                .water(water)
                .length(length)
                .den(den.then_some(BlockPos(start.0 - IVec3::Y)))
                .shares(self.shares(&ways))
                .ways(ways)
                .build(),
        )
    }

    /// Hand the finished hollows out to their columns, along with the ways through them.
    fn shares(&self, ways: &[Box<[BlockPos]>]) -> HashMap<IVec2, Share> {
        let mut shares: HashMap<_, Share> = HashMap::new();
        for (p, line) in self.dug.iter() {
            let pos = BlockPos(p.extend(0).xzy());
            let index = pos.local().column() as u16;
            let share = shares.entry(pos.column()).or_default();
            share.hollows.extend(line.iter().map(|&it| (index, it)));
        }
        for &BlockPos(feet) in ways.iter().flatten() {
            for i in 0..9 {
                let at = BlockPos(feet + IVec3::new(i % 3 - 1, 0, i / 3 - 1));
                // Nothing grows on ground without a hollow below it.
                if let Some(share) = shares.get_mut(&at.column()) {
                    let index = at.local().column() as u16;
                    share.paths.push((index, at.0.y));
                }
            }
        }
        for share in shares.values_mut() {
            share
                .hollows
                .sort_unstable_by_key(|(line, it)| (*line, it.start));
            share.paths.sort_unstable();
            share.paths.dedup();
        }
        shares
    }

    /// Let ground water rise into the deepest hall, but neither into the first one nor onto a
    /// way for walking.
    fn water(
        &mut self,
        halls: &[BlockPos],
        ways: &[Box<[BlockPos]>],
        first: BlockPos,
    ) -> Option<i32> {
        let wet = self.unit() < f64::from(self.rules.water);
        let rise = 2 + self.below(4);
        let deepest = halls.iter().map(|it| it.0.y).min()?;
        let dry = ways.iter().flatten().map(|it| it.0.y);
        // The floor of a hall is not quite level.
        let dry = dry.fold(first.0.y - 2, i32::min);
        let level = (deepest + rise).min(dry);
        (wet && level > deepest).then_some(level)
    }

    /// Draw a number from zero up to one.
    fn unit(&mut self) -> f64 {
        (self.rng.draw() >> 11) as f64 / (1_u64 << 53) as f64
    }

    /// Draw from an interval.
    fn range(&mut self, (min, max): (f64, f64)) -> f64 {
        min + (max - min) * self.unit()
    }

    /// Draw one of so many whole numbers, from zero on.
    fn below(&mut self, count: i32) -> i32 {
        (self.unit() * f64::from(count)) as i32
    }

    /// Draw a direction on the level.
    fn way(&mut self) -> DVec2 {
        DVec2::from_angle(self.range((0., TAU)))
    }

    /// Draw one of the halls so far.
    fn pick(&mut self, halls: &[Hall]) -> Hall {
        let index = self.below(halls.len() as i32).cast_unsigned() as usize;
        *halls.get(index).expect("a hall for every index")
    }

    /// Find all ways that have to be there.
    fn ways(&mut self) -> Option<Box<[Box<[BlockPos]>]>> {
        let routes = self.routes.iter();
        routes
            .map(|&(from, to)| self.dug.walk(&mut self.rock, from, to))
            .collect()
    }

    /// Tell whether all of these ways are still there, without following any of them.
    fn is_passable(&mut self) -> bool {
        let mut routes = self.routes.iter();
        routes
            .all(|&(from, to)| self.dug.is_connected(&mut self.rock, from, to))
    }

    /// Dig something, and fill it up again if nobody could walk along the routes any more.
    fn guarded<T>(
        &mut self,
        dig: impl FnOnce(&mut Self) -> Option<T>,
    ) -> Option<T> {
        let before = (self.length, self.routes.len());
        self.dug.mark();
        let done = dig(self);
        if done.is_none() || !self.is_passable() {
            self.dug.restore();
            self.length = before.0;
            self.routes.truncate(before.1);
            return None;
        }
        done
    }

    /// Dig a passage and the hall at its end, if there is room for both.
    fn join(
        &mut self,
        passage: &Passage,
        hall: Hall,
        joints: &[Hall],
        walks: bool,
    ) -> bool {
        let Some((dig, length)) = self.passage(passage, walks) else {
            return false;
        };
        let room = self.hall(&hall);
        let mouth = passage.opens.then(|| passage.from.xz());
        if !self.fits(&dig, joints, mouth) || !self.fits(&room, joints, None) {
            return false;
        }
        self.length += length;
        self.dug.commit(&dig);
        self.dug.commit(&room);
        true
    }

    /// Dig a shaft and the hall below it, if there is room for both.
    fn sink(
        &mut self,
        from: DVec3,
        hall: Hall,
        joints: &[Hall],
        opens: bool,
    ) -> bool {
        /// The shaft ends safely inside of the dome, and only the rock below catches a fall.
        const DOME: f64 = 2.;
        let shaft = self.shaft(from, hall.center.y + DOME, opens);
        let room = self.hall(&hall);
        if !self.fits(&shaft, joints, None) || !self.fits(&room, &[], None) {
            return false;
        }
        self.length += from.y - hall.center.y;
        self.dug.commit(&shaft);
        self.dug.commit(&room);
        true
    }

    /// Lead a way for walking from a hall to one side of a lode, if there is any.
    fn lay_bare(&mut self, hall: Hall, goal: IVec3) {
        /// The rock between the middle of the lode and the end of the passage.
        const GAP: f64 = 2.7;
        const WIDTH: (f64, f64) = (1.8, 2.3);
        const HEIGHT: (f64, f64) = (3.8, 4.6);
        /// The course bends by at least so much of its length, and by so much more at last.
        const BEND: f64 = 0.15;
        const DETOUR: f64 = 1.6;
        let lode = goal.as_dvec3() + 0.5;
        let across = lode.xz() - hall.center.xz();
        if across.length() > Self::REACH
            || across.length() < hall.radius * Hall::REACH + 4.
            || !self.dug.at(goal.xz()).is_empty()
        {
            return;
        }
        for n in 0..Self::TRIES {
            // The first tries go straight there, and the others take a longer way round.
            let side = if self.unit() < 0.5 { 1. } else { -1. };
            let detour = f64::from(n) / f64::from(Self::TRIES);
            let bend = side * across.length() * (BEND + DETOUR * detour);
            let toward = across.normalize();
            // The course arrives from the side to which it bends.
            let arrive = (across * 0.5 - across.perp().normalize() * bend)
                .normalize_or(toward);
            let end = lode.xz() - arrive * GAP;
            let y = f64::from(goal.y - 1);
            let leave = (across * 0.5 + across.perp().normalize() * bend)
                .normalize_or(toward);
            let passage = Passage::builder()
                .from(hall.edge(leave))
                .to(DVec3::new(end.x, y, end.y))
                .bend(bend)
                .width(self.range(WIDTH))
                .height(self.range(HEIGHT))
                .build();
            let Some((mut dig, length)) = self.passage(&passage, true) else {
                continue;
            };
            // Its middle stays, and right beside it is the best place to look at it.
            dig.fill(goal.xz());
            let beside = if arrive.x.abs() > arrive.y.abs() {
                IVec2::new(-arrive.x.signum() as i32, 0)
            } else {
                IVec2::new(0, -arrive.y.signum() as i32)
            };
            let view = goal - IVec3::Y + beside.extend(0).xzy();
            for near in [view.xz(), view.xz() + beside] {
                let line = dig.line(near).expect("a line beside the end");
                line.start = view.y;
                line.end = line.end.max(view.y + Dug::HEADROOM);
            }
            let done = self.fits(&dig, &[hall], None)
                && self
                    .guarded(|it| {
                        it.dug.commit(&dig);
                        it.length += length;
                        let start = it.dug.floor_at(hall.center)?;
                        it.routes.push((start, BlockPos(view)));
                        Some(())
                    })
                    .is_some();
            if done {
                return;
            }
        }
    }

    /// Dig the other halls below and beside the first one.
    fn spread(&mut self, first: Hall) -> Vec<Hall> {
        let (least, most) = self.rules.halls.clone().into_inner();
        let wanted = i32::from(least)
            + self.below(i32::from(most) - i32::from(least) + 1);
        let mut halls = vec![first];
        let mut shafts = self.below(3);
        let mut deepest = first;
        for _ in 0..Self::TRIES as i32 * wanted {
            if halls.len() as i32 >= wanted {
                break;
            }
            // Most systems lead down, but not all of them in a single line.
            let from = if self.unit() < 0.7 {
                deepest
            } else {
                self.pick(&halls)
            };
            let new = if shafts > 0 && self.unit() < 0.5 {
                let new = self.guarded(|it| it.drop_down(from));
                new.inspect(|_| shafts -= 1)
            } else {
                self.guarded(|it| it.lead_on(from))
            };
            if let Some(new) = new {
                halls.push(new);
                if new.center.y < deepest.center.y {
                    deepest = new;
                }
            }
        }
        halls
    }

    /// Lead a passage from one hall down to a new one.
    fn lead_on(&mut self, from: Hall) -> Option<Hall> {
        /// The course bends by up to so much of its length.
        const BEND: f64 = 0.35;
        const RADIUS: (f64, f64) = (5., 12.);
        /// Some of them are too steep to get back up without help.
        const STEEP: (f64, f64) = (0.7, 1.2);
        const GENTLE: (f64, f64) = (0.1, Planner::SLOPE - 0.05);
        let way = self.way();
        let length = self.range(Self::WAY_ON.length);
        let steep = self.unit() < 0.3;
        let slope = self.range(if steep { STEEP } else { GENTLE });
        let radius = self.range(RADIUS);
        let start = from.edge(way);
        let out = way * (length + radius * Hall::EDGE);
        let hall = Hall {
            center: start + DVec3::new(out.x, -(length * slope).round(), out.y),
            radius,
        };
        let passage = Passage::builder()
            .from(start)
            .to(hall.edge(-way))
            .bend(self.range((-BEND, BEND)) * length)
            .width(self.range(Self::WAY_ON.width))
            .height(self.range(Self::WAY_ON.height))
            .build();
        self.join(&passage, hall, &[from], false).then_some(hall)
    }

    /// Let the floor of a hall open into a new one far below.
    fn drop_down(&mut self, from: Hall) -> Option<Hall> {
        /// The hole is so far from the middle, on the way to the wall.
        const ASIDE: f64 = 0.6;
        let way = self.way();
        let top = from.center + (way * from.radius * ASIDE).extend(0.).xzy();
        let radius = self.range((5., 11.));
        let deep = self.range((14., 28.)).round();
        let out = way * radius * self.range((0., Self::ASLANT));
        let hall = Hall {
            center: top + DVec3::new(out.x, -deep, out.y),
            radius,
        };
        self.sink(top, hall, &[from], false).then_some(hall)
    }

    /// Dig a passage that leads nowhere.
    fn dead_end(&mut self, from: Hall) -> Option<()> {
        const BEND: f64 = 0.4;
        /// It leads up or down by so much on each block.
        const SLOPE: (f64, f64) = (-0.3, 0.4);
        (0..Self::TRIES).find_map(|_| {
            let way = self.way();
            let length = self.range(Self::DEAD_END.length);
            let start = from.edge(way);
            let end = way * length;
            let fall = length * self.range(SLOPE);
            let passage = Passage::builder()
                .from(start)
                .to(start + DVec3::new(end.x, -fall, end.y))
                .bend(self.range((-BEND, BEND)) * length)
                .width(self.range(Self::DEAD_END.width))
                .height(self.range(Self::DEAD_END.height))
                .tapers(true)
                .build();
            let (dig, length) = self.passage(&passage, false)?;
            self.fits(&dig, &[from], None).then(|| {
                self.length += length;
                self.dug.commit(&dig);
            })
        })
    }
}
