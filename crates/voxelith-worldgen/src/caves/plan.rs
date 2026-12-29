//! Decide where one system of caves runs, long before anybody digs it.
use std::{
    collections::{HashMap, VecDeque},
    f64::consts::{PI, TAU},
    sync::Arc,
};

use glam::{DVec2, DVec3, IVec2, IVec3, Vec3Swizzles};
use typed_builder::TypedBuilder;
use voxelith_core::{BlockPos, CHUNK_SIZE, COLUMN_CELLS, SplitMix64};

use super::{Cave, Hollow};
use crate::{
    Generator, WorldSeed, column::ColumnTerrain, config::Caves, seed::Field3,
    trees::IRect,
};

/// The hollows that one passage, hall or shaft would add, at most one per line.
type Dig = HashMap<IVec2, Hollow>;

/// A round room with a fairly level floor.
#[derive(Clone, Copy)]
struct Hall {
    /// The feet in the middle of the floor.
    center: DVec3,
    radius: f64,
}

impl Hall {
    /// Find the floor right before the wall in some direction, where a passage begins.
    fn edge(&self, way: DVec2) -> DVec3 {
        let out = way * self.radius * 0.7;
        self.center + DVec3::new(out.x, 0., out.y)
    }
}

/// The course of one passage.
#[derive(Clone, Copy, TypedBuilder)]
struct Passage {
    from: DVec3,
    to: DVec3,
    /// How far the middle of the course is pulled to the side.
    #[builder(default)]
    bend: f64,
    width: f64,
    height: f64,
    /// It begins on the natural ground, and nothing covers its first blocks.
    #[builder(default)]
    opens: bool,
    /// It gets lower and narrower up to its end.
    #[builder(default)]
    tapers: bool,
}

/// One point on the course of a passage.
#[derive(Clone, Copy, TypedBuilder)]
struct Step {
    at: DVec3,
    /// The way from the beginning.
    along: f64,
    width: f64,
    height: f64,
    /// The sky shows here.
    open: bool,
}

/// How high the hollows of one column may reach, line by line.
pub(super) struct Limits {
    /// Where the rock below the ground is thick enough, also a little to the side.
    roof: Box<[i32]>,
    /// The same below everything that holds water.
    wet: Box<[i32]>,
}

/// Leads one system through the land of its square and checks every piece of it.
#[derive(TypedBuilder)]
#[builder(builder_method(vis = ""), builder_type(vis = ""))]
pub(super) struct Planner<'a> {
    world: &'a Generator,
    rules: &'a Caves,
    noise: &'a Field3,
    /// No cell outside of it is ever taken.
    pub(super) area: IRect,
    rng: SplitMix64,
    // Every line asks for the same few columns, so the shared cache is not asked again.
    #[builder(default)]
    lands: HashMap<IVec2, Arc<ColumnTerrain>>,
    #[builder(default)]
    limits: HashMap<IVec2, Limits>,
    #[builder(default)]
    lines: HashMap<IVec2, Vec<Hollow>>,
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
    /// The rock between a cave and the ground. Neither roots nor old cellars get through.
    const ROOF: i32 = 6;
    /// The least rock above the inner end of a mouth.
    const LIP: i32 = 3;
    /// The rock between a cave and anything wet, in every direction.
    const SEAL: i32 = 8;
    /// The rock below the deepest hall.
    const BOTTOM: i32 = 8;
    /// Mouths stay so far away from the edge of the square that the columns there never see the
    /// sky from below, and also from the origin, where a world begins that has no land to choose
    /// from.
    const MARGIN: i32 = CHUNK_SIZE + 46;
    /// So far along its course a mouth may still be open to the sky.
    const OPENING: f64 = 34.;
    /// Slopes for walking fall by less than a block on each block.
    const SLOPE: f64 = 0.55;
    /// The way to a lode is not longer than this.
    const REACH: f64 = 72.;
    /// A pack may have more lodes near a cave than anybody needs to see.
    const GOALS: usize = 2;
    /// Feet and head, and one more cell to step up.
    const HEADROOM: i32 = 3;
    const SIDES: [IVec2; 4] = [IVec2::X, IVec2::NEG_X, IVec2::Y, IVec2::NEG_Y];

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
            self.lines.clear();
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
        let start = self.floor_at(first.center)?;
        // Whatever needs a way for walking comes first, and the rest keeps out of it.
        if !falls {
            self.walk(mouth, start)?;
            self.routes.push((mouth, start));
            let middle = first.center.xz().floor().as_ivec2();
            let near = IRect {
                min: middle - Self::REACH as i32,
                max: middle + Self::REACH as i32,
            };
            for goal in goals(near) {
                if self.routes.len() <= Self::GOALS {
                    self.lay_bare(first, goal);
                }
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
        let feet = halls.iter().map(|it| self.floor_at(it.center));
        let feet: Box<[_]> = feet.collect::<Option<_>>()?;
        let water = self.water(&feet, &ways, start);
        let den = !falls && self.unit() < f64::from(self.rules.dens);
        let mut hollows: HashMap<IVec2, Vec<_>> = HashMap::new();
        for (p, line) in &self.lines {
            let pos = BlockPos(p.extend(0).xzy());
            let column = hollows.entry(pos.column()).or_default();
            let index = pos.local().column() as u16;
            column.extend(line.iter().map(|&hollow| (index, hollow)));
        }
        let hollows = hollows.into_iter().map(|(column, mut lines)| {
            lines.sort_unstable_by_key(|(index, it)| (*index, it.start));
            (column, lines.into())
        });
        #[expect(clippy::cast_sign_loss, reason = "a sum of distances")]
        let length = self.length as u32;
        Some(
            Cave::builder()
                .mouth(mouth)
                .is_walkable(!falls)
                .halls(feet)
                .ways(ways)
                .water(water)
                .length(length)
                .den(den.then_some(BlockPos(start.0 - IVec3::Y)))
                .hollows(hollows.collect())
                .build(),
        )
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
    fn range(&mut self, min: f64, max: f64) -> f64 {
        min + (max - min) * self.unit()
    }

    /// Draw one of so many whole numbers, from zero on.
    fn below(&mut self, count: i32) -> i32 {
        (self.unit() * f64::from(count)) as i32
    }

    /// Draw a direction on the level.
    fn way(&mut self) -> DVec2 {
        DVec2::from_angle(self.range(0., TAU))
    }

    /// Draw one of the halls so far.
    fn pick(&mut self, halls: &[Hall]) -> Hall {
        let index = self.below(halls.len() as i32).cast_unsigned() as usize;
        *halls.get(index).expect("a hall for every index")
    }

    /// Bend walls, floors and ceilings slowly along all three axes.
    fn wave(&self, p: IVec2, y: f64) -> f64 {
        const LENGTH: f64 = 9.;
        let q = p.as_dvec2() / LENGTH;
        // Raw noise hardly ever gets near its limits.
        (1.7 * self.noise.sample(q.x, y / LENGTH, q.y)).clamp(-1., 1.)
    }

    /// Borrow the bare land of a column.
    fn land(&mut self, column: IVec2) -> &Arc<ColumnTerrain> {
        let land = self.lands.entry(column);
        land.or_insert_with(|| self.world.relief(column))
    }

    /// Find the highest block of the natural ground.
    fn natural(&mut self, p: IVec2) -> i32 {
        let pos = BlockPos(p.extend(0).xzy());
        self.land(pos.column()).surface(pos.local().column()).y
    }

    /// Work out once per column how high a cave may reach below its ground.
    fn limits(&mut self, column: IVec2) -> &Limits {
        if !self.limits.contains_key(&column) {
            let limits = self.measure(column);
            self.limits.insert(column, limits);
        }
        self.limits.get(&column).expect("measured column")
    }

    /// Spread the limit of each line over all others that are too near.
    fn measure(&mut self, column: IVec2) -> Limits {
        /// So far to the side there is as much rock as above.
        const ASIDE: i32 = 2;
        let mut roof = vec![i32::MAX; COLUMN_CELLS].into_boxed_slice();
        let mut wet = roof.clone();
        let world = self.world;
        let origin = column * CHUNK_SIZE;
        let lower = |limits: &mut [i32], p: IVec2, reach: i32, to: i32| {
            let near = IRect {
                min: p - reach,
                max: p + reach,
            };
            for (_, index) in near.cells_in(origin) {
                let limit = limits.get_mut(index).expect("local line");
                *limit = to.min(*limit);
            }
        };
        let edge = IRect {
            min: origin - Self::SEAL,
            max: origin + CHUNK_SIZE - 1 + Self::SEAL,
        };
        for (dx, dz) in (-1..=1).flat_map(|z| (-1..=1).map(move |x| (x, z))) {
            let other = column + IVec2::new(dx, dz);
            let land = Arc::clone(self.land(other));
            for (p, index) in edge.cells_in(other * CHUNK_SIZE) {
                let ground = land.surface(index).y + 1;
                lower(&mut roof, p, ASIDE, ground - Self::ROOF);
                if let Some(bed) = land.wet_bed(world, index) {
                    lower(&mut wet, p, Self::SEAL, bed + 1 - Self::SEAL);
                }
            }
        }
        Limits { roof, wet }
    }

    /// Tell whether a piece leaves enough rock on all sides and touches nothing but its joints
    /// with the system so far. Around a mouth, less rock is enough above.
    fn fits(
        &mut self,
        dig: &Dig,
        joints: &[Hall],
        mouth: Option<DVec2>,
    ) -> bool {
        // The outermost columns of the square, whose first and last blocks are not in the area.
        let inner = IRect {
            min: self.area.min - 1 + CHUNK_SIZE,
            max: self.area.max + 1 - CHUNK_SIZE,
        };
        dig.iter().all(|(&p, it)| {
            let pos = BlockPos(p.extend(0).xzy());
            let (column, index) = (pos.column(), pos.local().column());
            if !self.area.contains(p) {
                return false;
            }
            let ground = self.natural(p) + 1;
            let deepest = Self::BOTTOM.max(ground - self.rules.depth);
            if it.open && !inner.contains(p) {
                return false;
            }
            let limits = self.limits(column);
            let limit =
                |limits: &[i32]| *limits.get(index).expect("local line");
            let near = mouth.is_some_and(|mouth| {
                p.as_dvec2().distance(mouth) <= Self::OPENING
            });
            let covered = it.open
                || near && it.end <= ground - Self::LIP
                || it.end <= limit(&limits.roof);
            if it.start < deepest || it.end > limit(&limits.wet) || !covered {
                return false;
            }
            // An undercut would open a window in the wall, or take the floor away.
            let around = it.start - Self::LIP..it.end + Self::LIP;
            if self.land(column).has_gap(index, around) {
                return false;
            }
            joints.iter().any(|joint| {
                let reach = joint.radius * 1.3 + 3.;
                p.as_dvec2().distance(joint.center.xz()) <= reach
            }) || Self::SIDES.into_iter().chain([IVec2::ZERO]).all(|side| {
                let near = self.lines.get(&(p + side));
                near.into_iter()
                    .flatten()
                    .all(|old| old.end < it.start - 1 || it.end + 1 < old.start)
            })
        })
    }

    /// Make a checked piece part of the system.
    fn commit(&mut self, dig: Dig) {
        for (p, mut new) in dig {
            let line = self.lines.entry(p).or_default();
            line.retain(|old| {
                let apart = old.end < new.start || new.end < old.start;
                if !apart {
                    new.start = new.start.min(old.start);
                    new.end = new.end.max(old.end);
                    new.open |= old.open;
                }
                apart
            });
            line.push(new);
            line.sort_unstable_by_key(|it| it.start);
        }
    }

    /// Find all ways that have to be there.
    fn ways(&mut self) -> Option<Box<[Box<[BlockPos]>]>> {
        let routes = self.routes.clone().into_iter();
        routes.map(|(from, to)| self.walk(from, to)).collect()
    }

    /// Dig something, and fill it up again if nobody could walk along the routes any more.
    fn guarded<T>(
        &mut self,
        dig: impl FnOnce(&mut Self) -> Option<T>,
    ) -> Option<T> {
        let before = (self.lines.clone(), self.length, self.routes.len());
        let done = dig(self);
        if done.is_none() || self.ways().is_none() {
            (self.lines, self.length) = (before.0, before.1);
            self.routes.truncate(before.2);
            return None;
        }
        done
    }

    /// Follow the course of a passage, and return its steps with its whole length.
    fn course(&mut self, passage: &Passage) -> (Vec<Step>, f64) {
        /// Points on the course per block.
        const DENSE: f64 = 2.;
        let Passage { from, to, .. } = *passage;
        let across = to.xz() - from.xz();
        let straight = across.length().max(1.);
        let aside = across.perp() / straight;
        let pull = (from.xz() + to.xz()) * 0.5 + aside * passage.bend;
        // Long passages also swing from side to side.
        let swing = (straight / 14.).min(3.) * self.range(0.4, 1.);
        let turns = straight / self.range(18., 30.) * TAU;
        let phase = self.range(0., TAU);
        let count = ((straight + passage.bend.abs()) * DENSE).ceil().max(2.);
        let mut points = Vec::new();
        let mut length = 0.;
        let mut last = from.xz();
        for i in 0..=count as i32 {
            let t = f64::from(i) / count;
            let curve = from.xz().lerp(pull, t).lerp(pull.lerp(to.xz(), t), t);
            let sway = swing * (turns * t + phase).sin() * (PI * t).sin();
            let at = curve + aside * sway;
            length += at.distance(last);
            last = at;
            points.push((at, length));
        }
        let steps = points.into_iter().map(|(at, along)| {
            let t = along / length.max(f64::EPSILON);
            let y = from.y + (to.y - from.y) * t;
            let cell = at.floor().as_ivec2();
            let wider = 1. + 0.32 * self.wave(cell, y + 100.);
            let left = if passage.tapers { 1. - 0.45 * t } else { 1. };
            let height = (passage.height * wider * left).max(2.6);
            let top = y + height;
            let open = passage.opens
                && f64::from(self.natural(cell) + 1) - top
                    < f64::from(Self::LIP);
            Step::builder()
                .at(DVec3::new(at.x, y, at.y))
                .along(along)
                .width(passage.width * wider * left)
                .height(height)
                .open(open)
                .build()
        });
        (steps.collect(), length)
    }

    /// Work out the hollows of a passage, unless it is meant for walking and too steep. Each
    /// line belongs to the nearest step, so that the floor follows the course without any
    /// ledges.
    fn passage(
        &mut self,
        passage: &Passage,
        walks: bool,
    ) -> Option<(Dig, f64)> {
        /// The banks of an open mouth reach so far to both sides, and rise so steeply.
        const BANK: f64 = 4.;
        const RISE: f64 = 1.2;
        let (steps, length) = self.course(passage);
        let fall = (passage.to.y - passage.from.y).abs();
        if walks && fall > length * Self::SLOPE {
            return None;
        }
        let mut nearest: HashMap<IVec2, (f64, Step)> = HashMap::new();
        for step in steps {
            // The covered steps next to them claim as much, or banks would grow around them.
            let bank = if passage.opens { BANK } else { 0. };
            let reach = (step.width * 1.25 + bank).ceil() as i32;
            let middle = step.at.xz();
            let cell = middle.floor().as_ivec2();
            let area = IRect {
                min: cell - reach,
                max: cell + reach,
            };
            for p in area.cells() {
                let away = (p.as_dvec2() + 0.5).distance(middle);
                let entry = nearest.entry(p).or_insert((away, step));
                if away < entry.0 {
                    *entry = (away, step);
                }
            }
        }
        let mut dig = Dig::new();
        for (p, (away, step)) in nearest {
            let wave = self.wave(p, step.at.y);
            let part = away / (step.width * (1. + 0.22 * wave));
            let floor = step.at.y.round();
            // Only a mouth has anything to do with the ground.
            let ground = if passage.opens {
                self.natural(p) + 1
            } else {
                i32::MAX
            };
            let hollow = if part < 1. {
                // Rubble lies along the walls.
                let rough = part > 0.7 && self.wave(p, step.at.y + 50.) > 0.15;
                let arch = step.height * (1. - 0.8 * part * part).sqrt();
                Hollow {
                    start: floor as i32 + i32::from(rough && !step.open),
                    end: (floor + arch + 0.8 * wave).round() as i32,
                    open: step.open,
                }
            } else if step.open {
                let out = away - step.width * (1. + 0.22 * wave);
                Hollow {
                    start: (floor + out * RISE).ceil() as i32,
                    end: ground,
                    open: true,
                }
            } else {
                continue;
            };
            let Hollow { start, end, open } = hollow;
            let open = open
                || passage.opens
                    && step.along < Self::OPENING
                    && ground - end < Self::LIP;
            let end = if open { ground } else { end };
            // The first steps of a mouth still lie on the ground, and nobody squeezes through
            // gaps of a single cell.
            if end - start >= if open { 1 } else { 2 } {
                dig.insert(p, Hollow { start, end, open });
            }
        }
        Some((dig, length))
    }

    /// Work out the hollows of a hall with a dome above it.
    fn hall(&mut self, hall: &Hall) -> Dig {
        let Hall { center, radius } = *hall;
        let height = 3.2 + radius * self.range(0.3, 0.55);
        // Halls are longer than wide, and turned to anywhere.
        let (turned, flat) = (self.way(), self.range(0.7, 1.));
        let middle = center.xz();
        let reach = (radius * 1.3).ceil() as i32;
        let cell = middle.floor().as_ivec2();
        let area = IRect {
            min: cell - reach,
            max: cell + reach,
        };
        let mut dig = Dig::new();
        for p in area.cells() {
            let out = (p.as_dvec2() + 0.5 - middle).rotate(turned);
            let wave = self.wave(p, center.y);
            let round = DVec2::new(out.x, out.y / flat).length();
            let part = round / (radius * (1. + 0.28 * wave));
            if part >= 1. {
                continue;
            }
            // The middle stays level, because passages and dens rely on it.
            let hump = 2.2 * part * self.wave(p, center.y + 50.);
            let start = (center.y + hump).round() as i32;
            // Blocks have come off the ceiling in some places, and hang low in others.
            let ragged = 0.35 * height * self.wave(p, center.y + 25.);
            let dome = (height + ragged) * (1. - part.powi(3)).sqrt();
            let end = (center.y + dome).round() as i32;
            if end - start >= 2 {
                dig.insert(
                    p,
                    Hollow {
                        start,
                        end,
                        open: false,
                    },
                );
            }
        }
        dig
    }

    /// Work out the hollows of a shaft down to a floor. The mouth of one widens at the ground.
    fn shaft(&mut self, from: DVec3, floor: f64, opens: bool) -> Dig {
        /// The open end widens by so much on so many blocks.
        const FUNNEL: f64 = 3.;
        const RIM: f64 = 5.;
        let radius = self.range(1.6, 2.4);
        let phase = self.range(0., TAU);
        let top = if opens { from.y } else { from.y + 1. };
        let mut dig = Dig::new();
        for y in floor as i32..top as i32 {
            let height = f64::from(y);
            // It winds a little on its way down, but begins right below its start.
            let turn = DVec2::from_angle(phase + height / 6.);
            let depth = ((from.y - height) / 8.).min(1.);
            let middle = from.xz() + turn * 0.9 * depth;
            let rim = ((height - from.y + RIM) / RIM).max(0.) * FUNNEL;
            let wide = radius + if opens { rim } else { 0. };
            let reach = (wide * 1.25).ceil() as i32;
            let cell = middle.floor().as_ivec2();
            let area = IRect {
                min: cell - reach,
                max: cell + reach,
            };
            for p in area.cells() {
                let away = (p.as_dvec2() + 0.5).distance(middle);
                let ground = self.natural(p) + 1;
                let edge = wide * (1. + 0.22 * self.wave(p, height));
                if away >= edge || opens && y >= ground {
                    continue;
                }
                let line = dig.entry(p).or_insert(Hollow {
                    start: y,
                    end: y + 1,
                    open: false,
                });
                line.end = y + 1;
            }
        }
        if opens {
            for (&p, line) in &mut dig {
                // The ground is not level, and whatever remains above would float.
                let ground = self.natural(p) + 1;
                line.open = ground - line.end < Self::ROOF;
                if line.open {
                    line.end = ground;
                }
            }
        }
        dig
    }

    /// Draw a place for a mouth on dry land.
    fn site(&mut self) -> Option<IVec2> {
        let room = self.area.max - self.area.min + 1 - 2 * Self::MARGIN;
        let shift = IVec2::new(self.below(room.x), self.below(room.y));
        let p = self.area.min + Self::MARGIN + shift;
        // The climate costs less than the land.
        let region = self.world.region((p.x, p.y).into());
        let ground = |it: &mut Self| {
            let index = BlockPos(p.extend(0).xzy());
            let land = Arc::clone(it.land(index.column()));
            land.wet_bed(it.world, index.local().column()).is_none()
        };
        (p.abs().max_element() >= Self::MARGIN
            && region.climate(p.x, p.y).offshore < 0.
            && ground(self))
        .then_some(p)
    }

    /// Lead a slope from the ground into the first hall, best of all straight into a hill.
    fn slope_mouth(&mut self) -> Option<(BlockPos, Hall)> {
        const SITES: u32 = 6;
        const HEADINGS: i32 = 8;
        let mut best: Option<(i32, IVec2, DVec2)> = None;
        for _ in 0..SITES {
            let Some(p) = self.site() else { continue };
            let ground = self.natural(p);
            let turn = self.way();
            for heading in 0..HEADINGS {
                let angle = TAU * f64::from(heading) / f64::from(HEADINGS);
                let way = turn.rotate(DVec2::from_angle(angle));
                let mut rise = |far: f64| {
                    let there = p.as_dvec2() + way * far;
                    self.natural(there.floor().as_ivec2()) - ground
                };
                let [near, far] = [rise(7.), rise(18.)];
                // The ground must not fall away below the first steps, and a cliff is as good
                // as any steep hill.
                if near < 0 || far < -2 {
                    continue;
                }
                let score = near.min(8) * 2 + far.min(16);
                if best.is_none_or(|(old, ..)| score > old) {
                    best = Some((score, p, way));
                }
            }
        }
        let (_, p, way) = best?;
        let mouth = BlockPos(IVec3::new(p.x, self.natural(p) + 1, p.y));
        let from = p.as_dvec2() + 0.5;
        let from = DVec3::new(from.x, f64::from(mouth.0.y), from.y);
        (0..Self::TRIES).find_map(|_| {
            let length = self.range(26., 46.);
            let radius = self.range(5., 9.);
            let way = way.rotate(DVec2::from_angle(self.range(-0.3, 0.3)));
            let fall = length * self.range(0.42, Self::SLOPE - 0.03);
            let out = way * (length + radius * 0.7);
            let hall = Hall {
                center: from + DVec3::new(out.x, -fall.round(), out.y),
                radius,
            };
            let passage = Passage::builder()
                .from(from)
                .to(hall.edge(-way))
                .bend(self.range(-0.2, 0.2) * length)
                .width(self.range(1.9, 2.8))
                .height(self.range(4., 5.2))
                .opens(true)
                .build();
            self.join(&passage, hall, &[], true)
                .then_some((mouth, hall))
        })
    }

    /// Let the ground fall in above the first hall.
    fn shaft_mouth(&mut self) -> Option<(BlockPos, Hall)> {
        (0..Self::TRIES).find_map(|_| {
            let p = self.site()?;
            let mouth = BlockPos(IVec3::new(p.x, self.natural(p) + 1, p.y));
            let from = p.as_dvec2() + 0.5;
            let from = DVec3::new(from.x, f64::from(mouth.0.y), from.y);
            let radius = self.range(6., 10.);
            let out = self.way() * radius * self.range(0., 0.4);
            let deep = self.range(15., 30.).round();
            let hall = Hall {
                center: from + DVec3::new(out.x, -deep, out.y),
                radius,
            };
            // It has to be safely inside of the dome, and only the rock below catches a fall.
            let shaft = self.shaft(from, hall.center.y + 2., true);
            let room = self.hall(&hall);
            if !self.fits(&shaft, &[], None) || !self.fits(&room, &[], None) {
                return None;
            }
            self.length += deep;
            self.commit(shaft);
            self.commit(room);
            Some((mouth, hall))
        })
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
        self.commit(dig);
        self.commit(room);
        true
    }

    /// Lead a way for walking from a hall to one side of a lode, if there is any.
    fn lay_bare(&mut self, hall: Hall, goal: IVec3) {
        /// The rock between the middle of the lode and the end of the passage.
        const GAP: f64 = 2.7;
        let lode = goal.as_dvec3() + 0.5;
        let across = lode.xz() - hall.center.xz();
        if across.length() > Self::REACH
            || across.length() < hall.radius * 1.3 + 4.
            || self.lines.contains_key(&goal.xz())
        {
            return;
        }
        for n in 0..Self::TRIES {
            // The first tries go straight there, and the others take a longer way round.
            let side = if self.unit() < 0.5 { 1. } else { -1. };
            let detour = f64::from(n) / f64::from(Self::TRIES);
            let bend = side * across.length() * (0.15 + 1.6 * detour);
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
                .width(self.range(1.8, 2.3))
                .height(self.range(3.8, 4.6))
                .build();
            let Some((mut dig, length)) = self.passage(&passage, true) else {
                continue;
            };
            // Its middle stays, and right beside it is the best place to look at it.
            dig.remove(&goal.xz());
            let beside = if arrive.x.abs() > arrive.y.abs() {
                IVec2::new(-arrive.x.signum() as i32, 0)
            } else {
                IVec2::new(0, -arrive.y.signum() as i32)
            };
            let view = goal - IVec3::Y + beside.extend(0).xzy();
            for near in [view.xz(), view.xz() + beside] {
                let line = dig.entry(near).or_insert(Hollow {
                    start: view.y,
                    end: view.y + Self::HEADROOM,
                    open: false,
                });
                line.start = view.y;
                line.end = line.end.max(view.y + Self::HEADROOM);
            }
            let done = self.fits(&dig, &[hall], None)
                && self
                    .guarded(|it| {
                        it.commit(dig);
                        it.length += length;
                        let start = it.floor_at(hall.center)?;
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
        let way = self.way();
        let length = self.range(14., 40.);
        // Some of them are too steep to get back up without help.
        let steep = self.unit() < 0.3;
        let slope = if steep {
            self.range(0.7, 1.2)
        } else {
            self.range(0.1, Self::SLOPE - 0.05)
        };
        let radius = self.range(5., 12.);
        let start = from.edge(way);
        let out = way * (length + radius * 0.7);
        let hall = Hall {
            center: start + DVec3::new(out.x, -(length * slope).round(), out.y),
            radius,
        };
        let passage = Passage::builder()
            .from(start)
            .to(hall.edge(-way))
            .bend(self.range(-0.35, 0.35) * length)
            .width(self.range(1.6, 3.))
            .height(self.range(3.7, 5.5))
            .build();
        self.join(&passage, hall, &[from], false).then_some(hall)
    }

    /// Let the floor of a hall open into a new one far below.
    fn drop_down(&mut self, from: Hall) -> Option<Hall> {
        let way = self.way();
        let top = from.center + (way * from.radius * 0.6).extend(0.).xzy();
        let radius = self.range(5., 11.);
        let deep = self.range(14., 28.).round();
        let out = way * radius * self.range(0., 0.4);
        let hall = Hall {
            center: top + DVec3::new(out.x, -deep, out.y),
            radius,
        };
        let shaft = self.shaft(top, hall.center.y + 2., false);
        let room = self.hall(&hall);
        if !self.fits(&shaft, &[from], None) || !self.fits(&room, &[], None) {
            return None;
        }
        self.length += deep;
        self.commit(shaft);
        self.commit(room);
        Some(hall)
    }

    /// Dig a passage that leads nowhere.
    fn dead_end(&mut self, from: Hall) -> Option<()> {
        (0..Self::TRIES).find_map(|_| {
            let way = self.way();
            let length = self.range(12., 28.);
            let start = from.edge(way);
            let end = way * length;
            let fall = length * self.range(-0.3, 0.4);
            let passage = Passage::builder()
                .from(start)
                .to(start + DVec3::new(end.x, -fall, end.y))
                .bend(self.range(-0.4, 0.4) * length)
                .width(self.range(1.5, 2.4))
                .height(self.range(3.4, 4.4))
                .tapers(true)
                .build();
            let (dig, length) = self.passage(&passage, false)?;
            self.fits(&dig, &[from], None).then(|| {
                self.length += length;
                self.commit(dig);
            })
        })
    }

    /// Find the cell for feet on the floor of a hall.
    fn floor_at(&self, center: DVec3) -> Option<BlockPos> {
        let p = center.xz().floor().as_ivec2();
        let y = center.y.round() as i32;
        let line = self.lines.get(&p)?;
        let hollow = line.iter().find(|it| (it.start..it.end).contains(&y))?;
        Some(BlockPos(IVec3::new(p.x, hollow.start, p.y)))
    }

    /// Find the shortest way for walking that leads there and back.
    ///
    /// It takes one step up or down at a time, has room for a head on top of each step, and is
    /// never narrower than two cells below the ground.
    fn walk(
        &mut self,
        from: BlockPos,
        to: BlockPos,
    ) -> Option<Box<[BlockPos]>> {
        let mut before = HashMap::from([(from.0, from.0)]);
        let mut open = VecDeque::from([from.0]);
        let mut floors = Vec::new();
        while let Some(at) = open.pop_front() {
            if at == to.0 {
                let back = |&at: &IVec3| {
                    before.get(&at).copied().filter(|&it| it != at)
                };
                let way = std::iter::successors(Some(at), back).map(BlockPos);
                let mut way: Vec<_> = way.collect();
                way.reverse();
                return Some(way.into());
            }
            for side in Self::SIDES {
                let p = at.xz() + side;
                self.floors(p, from, &mut floors);
                for &y in &floors {
                    let next = IVec3::new(p.x, y, p.y);
                    if (y - at.y).abs() <= 1
                        && !before.contains_key(&next)
                        && self.is_roomy(next)
                    {
                        before.insert(next, at);
                        open.push_back(next);
                    }
                }
            }
        }
        None
    }

    /// List the floors of one line with enough room above. The natural ground counts right
    /// around the start.
    fn floors(&mut self, p: IVec2, start: BlockPos, floors: &mut Vec<i32>) {
        const OUTSIDE: i32 = 4;
        floors.clear();
        let mut opens = false;
        for it in self.lines.get(&p).into_iter().flatten() {
            opens |= it.open;
            if it.open || it.end - it.start >= Self::HEADROOM {
                floors.push(it.start);
            }
        }
        if !opens && (p - start.0.xz()).abs().max_element() <= OUTSIDE {
            let ground = self.natural(p) + 1;
            floors.extend(
                (ground - start.0.y).abs().le(&OUTSIDE).then_some(ground),
            );
        }
    }

    /// Tell whether feet and head find a square of two by two cells around this one.
    fn is_roomy(&self, feet: IVec3) -> bool {
        let free = |p: IVec2| {
            self.lines.get(&p).is_some_and(|line| {
                line.iter().any(|it| {
                    it.start <= feet.y + 1
                        && (it.open || it.end >= feet.y + Self::HEADROOM)
                })
            })
        };
        let p = feet.xz();
        // Below the sky there is room to all sides.
        let line = self.lines.get(&p);
        line.is_none_or(|line| line.iter().any(|it| it.open))
            || (0..4).any(|quarter| {
                let corner =
                    IVec2::new(1 - (quarter & 2), 1 - (quarter & 1) * 2);
                [corner, corner.with_x(0), corner.with_y(0)]
                    .into_iter()
                    .all(|side| free(p + side))
            })
    }
}
