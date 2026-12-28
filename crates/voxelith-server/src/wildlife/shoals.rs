//! The few fish of a water that players can see.
//!
//! They are no animals with a mind and a body. Each one swims along a straight line, rests,
//! and picks the next one, so between two turns nobody has to calculate or send anything.
use std::time::Duration;

use bevy::{ecs::system::SystemParam, math::DVec3, prelude::*};
use bevy_replicon::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::{
    Aabb, Angling, Bait, BlockPos, CHUNK_SIZE, ChunkPos, FishSize, Gear,
    ItemId, Ray, School, ShapeBox,
};
use voxelith_protocol::{FishCourse, FishLook};

use super::{Locale, Wildlife};
use crate::{WorldClock, movement::Movement};

/// The schools of all columns with the water that they live in.
#[derive(SystemParam)]
pub(super) struct Waters<'w> {
    pub(super) wildlife: ResMut<'w, Wildlife>,
    pub(super) world: Movement<'w>,
    pub(super) clock: Res<'w, WorldClock>,
}

impl Waters<'_> {
    /// Count how many cells of the ground plan of a column have any water, at whatever
    /// height and also below ice.
    ///
    /// All water of a column has one school, so this must not depend on where a float is.
    /// The answer stays the same for as long as the layers of the column do.
    fn surface(&mut self, column: IVec2) -> usize {
        let map = self.world.chunks();
        let known = self.wildlife.columns.get(&column);
        let known = known.and_then(|packs| packs.surface.as_ref());
        if let Some((seen, surface)) = known
            && seen.is_current(map)
        {
            return *surface;
        }
        let blocks = &self.world.content().blocks;
        let layers = ChunkPos::column_layers(column)
            .filter_map(|pos| Some(&map.0.get(&pos)?.cells));
        // One bit for each place of the ground plan.
        let mut wet = [0_u32; CHUNK_SIZE as usize];
        for cells in layers {
            for (index, _) in cells.find(|id| blocks.is_fluid(id)) {
                let place = usize::from(index.0) % CHUNK_SIZE.pow(2) as usize;
                let side = CHUNK_SIZE as usize;
                if let Some(row) = wet.get_mut(place / side) {
                    *row |= 1 << (place % side);
                }
            }
        }
        let surface = wet.iter().map(|row| row.count_ones() as usize).sum();
        let seen = map.stamp(ChunkPos::column_layers(column));
        if let Some(packs) = self.wildlife.columns.get_mut(&column) {
            packs.surface = Some((seen, surface));
        }
        surface
    }

    /// Work out how many fish are in a column at this moment, and how many it has room for,
    /// without writing it down. Nobody can tell unless all of its layers are in memory.
    fn peek(&mut self, column: IVec2) -> Option<(School, f64)> {
        let now = self.clock.time().total_hours;
        // Water in a damaged layer would look like water that is gone.
        self.world.chunks().column(column)?;
        let room = School::room(self.surface(column));
        let known = self.wildlife.columns.get(&column)?.school();
        let mut school = known.unwrap_or_else(|| School::untouched(room, now));
        school.pass(room, now);
        Some((school, room))
    }

    /// Do the same for somebody who fishes there.
    ///
    /// Somebody can have changed the water since the last look, and can change it again until
    /// the next one. Every such look is written down, so that no room counts for hours in
    /// which it was not there.
    pub(super) fn school(&mut self, column: IVec2) -> Option<(School, f64)> {
        let (school, room) = self.peek(column)?;
        let packs = self.wildlife.columns.get_mut(&column)?;
        packs.set_school(school);
        Some((school, room))
    }

    /// Take one fish out of a column for good, unless somebody else has caught the last one.
    pub(super) fn take(&mut self, column: IVec2) -> bool {
        let Some((mut school, _)) = self.school(column) else {
            return false;
        };
        let there = school.take();
        if let Some(packs) = self.wildlife.columns.get_mut(&column) {
            packs.set_school(school);
        }
        there
    }

    /// Tell whether a fish can swim straight from one place to the other.
    pub(super) fn is_open(&self, from: DVec3, to: DVec3) -> bool {
        self.way(from, to) >= 1.
    }

    /// Tell which share of the straight way between two places is free water.
    fn way(&self, from: DVec3, to: DVec3) -> f64 {
        /// Nobody swims right up to a wall.
        const MARGIN: f64 = 0.3;
        let world = &self.world;
        let blocks = &world.content().blocks;
        let solid = |pos: BlockPos, out: &mut Vec<Aabb>| {
            match world.chunks().cell(pos) {
                // A chest or a slab in the water still fills a part of its cell.
                Some(cell) if world.is_fluid(pos) => {
                    for block in cell.blocks() {
                        blocks.collision_boxes(block, pos, out);
                    }
                },
                _ => out.push(ShapeBox::FULL.to_aabb(pos)),
            }
            pos
        };
        // The ray itself skips whatever encloses its origin.
        let mut start = Vec::new();
        solid(from.into(), &mut start);
        if start
            .iter()
            .any(|it| from.cmpge(it.min).all() && from.cmplt(it.max).all())
        {
            return 0.;
        }
        let length = from.distance(to);
        if length == 0. {
            return 1.;
        }
        let ray = Ray {
            origin: from,
            dir: (to - from) / length,
            max_dist: length,
        };
        let wall = ray.cast(solid);
        wall.map_or(1., |hit| {
            let wall = ray.distance(&ShapeBox::FULL.to_aabb(hit.pos));
            ((wall.unwrap_or_default() - MARGIN) / length).max(0.)
        })
    }
}

/// A fish that shows itself. It is one of the school of its column, and nothing of it is
/// saved.
#[derive(Component, TypedBuilder)]
pub(super) struct Fish {
    pub(super) size: FishSize,
    /// The column that has one less once somebody catches it.
    pub(super) home: IVec2,
    /// When it set out on its course.
    since: Duration,
    /// It rests at the end of the course until this moment.
    until: Duration,
    /// It follows a bait until this moment, unless the line lets it go before.
    #[builder(default)]
    lured: Duration,
    /// It minds no bait before this moment.
    #[builder(default)]
    wary: Duration,
}

/// The way of a fish to a hook.
#[derive(Clone, Copy)]
pub(super) struct Approach {
    pub(super) fish: Entity,
    /// When it gets there, if there is water all the way.
    pub(super) arrives: Option<Duration>,
}

impl Fish {
    /// So many of a column show themselves at most.
    pub(super) const SHOWN: usize = 3;
    /// They only do so around players, and go at the second distance.
    const NEAR: f64 = 24.;
    const GONE: f64 = 32.;
    /// What swims around, each size as often as it shows itself.
    const SEEN: [FishSize; 10] = {
        use FishSize::{Large, Medium, Small};
        [
            Small, Small, Small, Small, Small, Medium, Medium, Medium, Medium,
            Large,
        ]
    };
    /// Each column is looked at once in so many ticks.
    const LOOK_TICKS: u32 = 20;
    /// How far they swim at once, how deep below the surface, and for how long they rest.
    const STROLL: i32 = 8;
    const DEPTH: i32 = 4;
    const REST: std::ops::Range<f64> = 0.5..4.;
    /// Blocks per second while they swim around, come to a bait and get away.
    const SLOW: std::ops::Range<f64> = 0.4..0.9;
    const EAGER: f32 = 1.8;
    const FAST: f64 = 3.5;
    /// One that got away minds no bait for so long.
    const WARY: Duration = Duration::from_secs(30);

    /// Tell where it is by now.
    fn at(&self, course: &FishCourse, now: Duration) -> DVec3 {
        course.at(now.saturating_sub(self.since).as_secs_f64())
    }

    /// Let it turn at once, wherever it is.
    pub(super) fn let_go(&mut self, now: Duration) {
        self.until = now;
        self.lured = now;
    }

    /// Let it get away with the bait.
    pub(super) fn flee(&mut self, now: Duration) {
        self.let_go(now);
        self.wary = now + Self::WARY;
    }

    /// Set out on a new course.
    fn turn(
        &mut self,
        course: &mut FishCourse,
        next: FishCourse,
        now: Duration,
        rest: Duration,
    ) {
        *course = next;
        self.since = now;
        self.until = now + Duration::from_secs_f64(next.seconds()) + rest;
    }
}

/// Everything that a line needs to know about the fish that players see.
#[derive(SystemParam)]
pub(super) struct Shoal<'w, 's> {
    pub(super) fish:
        Query<'w, 's, (Entity, &'static mut Fish, &'static mut FishCourse)>,
}

impl Shoal<'_, '_> {
    /// Send one of the fish that want this bait to the hook, first of all those with water
    /// all the way. The others come as near as they can.
    pub(super) fn lure(
        &mut self,
        waters: &Waters<'_>,
        hook: DVec3,
        bait: &Bait,
        rng: &mut fastrand::Rng,
    ) -> Option<Approach> {
        let now = waters.clock.elapsed;
        let seeing: Vec<_> = self
            .fish
            .iter()
            .filter(|(_, fish, _)| now >= fish.wary && now >= fish.lured)
            .filter(|(_, fish, _)| bait.appeal(fish.size) > 0)
            .map(|(id, fish, course)| (id, fish.size, fish.at(course, now)))
            .filter(|(.., at)| at.distance(hook) <= Angling::SIGHT)
            .map(|(id, size, at)| ((id, at, waters.way(at, hook)), size))
            .collect();
        let free = seeing.iter().filter(|((.., way), _)| *way >= 1.);
        let (id, at, way) = bait
            .lure(free.copied(), rng)
            .or_else(|| bait.lure(seeing.iter().copied(), rng))?;
        let (_, mut fish, mut course) = self.fish.get_mut(id).ok()?;
        let next = FishCourse {
            from: at,
            to: at.lerp(hook, way),
            speed: Fish::EAGER,
        };
        fish.turn(&mut course, next, now, Duration::ZERO);
        // It hangs on the hook for a while after it has got there.
        fish.lured = now + Angling::APPROACH + Angling::BITE * 2;
        Some(Approach {
            fish: id,
            arrives: (way >= 1.).then_some(fish.until),
        })
    }
}

/// Who shows itself, and where it swims.
#[derive(SystemParam)]
pub(crate) struct Shoals<'w, 's> {
    commands: Commands<'w, 's>,
    waters: Waters<'w>,
    fish: Query<
        'w,
        's,
        (
            Entity,
            &'static mut Fish,
            &'static mut FishCourse,
            &'static Locale,
        ),
    >,
}

impl Shoals<'_, '_> {
    /// Let fish show themselves near the players, swim around, and go once nobody is there.
    pub(crate) fn swim(
        mut shoals: Shoals<'_, '_>,
        mut tick: Local<'_, u32>,
        mut players: Local<'_, Vec<DVec3>>,
    ) {
        *tick = tick.wrapping_add(1);
        let hunters = &shoals.waters.wildlife.hunters;
        players.clear();
        players.extend(hunters.iter().map(|it| it.at));
        shoals.wander(&players, *tick);
        for column in Self::due(&players, *tick) {
            shoals.look(column, &players);
        }
    }

    /// List the columns around the players that have their turn in this tick.
    fn due(players: &[DVec3], tick: u32) -> Vec<IVec2> {
        let mut due = Vec::new();
        let column = |at: DVec3| BlockPos::from(at).column();
        for &at in players {
            let reach = DVec3::new(Fish::NEAR, 0., Fish::NEAR);
            let (low, high) = (column(at - reach), column(at + reach));
            for x in low.x..=high.x {
                for z in low.y..=high.y {
                    // Neighbours have their turns in different ticks.
                    let turn = tick
                        .wrapping_add(x.cast_unsigned().wrapping_mul(7))
                        .wrapping_add(z.cast_unsigned().wrapping_mul(3));
                    let place = IVec2::new(x, z);
                    if turn.is_multiple_of(Fish::LOOK_TICKS)
                        && !due.contains(&place)
                    {
                        due.push(place);
                    }
                }
            }
        }
        due
    }

    /// Give every fish that has rested its next course, and let go of those that nobody sees
    /// or that have no water any more.
    fn wander(&mut self, players: &[DVec3], tick: u32) {
        let now = self.waters.clock.elapsed;
        for (id, mut fish, mut course, locale) in &mut self.fish {
            let turn = tick.wrapping_add(id.index_u32());
            let rested = now >= fish.until;
            if now < fish.lured
                || !rested && !turn.is_multiple_of(Fish::LOOK_TICKS)
            {
                continue;
            }
            let at = fish.at(&course, now);
            let near = players.iter().any(|it| it.distance(at) <= Fish::GONE);
            let home = self.waters.wildlife.columns.contains_key(&fish.home);
            // Nobody stays where somebody has put a chest or a wall.
            if !near || !home || !self.waters.is_open(at, at) {
                self.commands.entity(id).despawn();
                continue;
            }
            if !rested {
                continue;
            }
            // The luck of the animals only changes where there is a fish.
            let mut rng = self.waters.wildlife.rng.fork();
            let hurry = fish.wary.saturating_sub(now) > Fish::WARY / 2;
            let speed = if hurry {
                Fish::FAST
            } else {
                let std::ops::Range { start, end } = Fish::SLOW;
                start + (end - start) * rng.f64()
            };
            let std::ops::Range { start, end } = Fish::REST;
            let rest = start + (end - start) * rng.f64();
            let rest = Duration::from_secs_f64(rest);
            let cell = BlockPos::from(at);
            let heights = [cell.0.y + Fish::DEPTH, cell.0.y - Fish::DEPTH];
            let goal = (0..4).find_map(|_| {
                let reach = -Fish::STROLL..=Fish::STROLL;
                let step = IVec2::new(rng.i32(reach.clone()), rng.i32(reach));
                let place = cell.0.xz() + step;
                // Nobody leaves home for longer than a bait lasts.
                if place.div_euclid(IVec2::splat(CHUNK_SIZE)) != fish.home {
                    return None;
                }
                let world = &self.waters.world;
                Self::berth(world, place, heights, &mut rng)
                    .filter(|&goal| self.waters.is_open(at, goal))
            });
            // Another one shows itself at home instead of one that finds no way back.
            if goal.is_none() && cell.column() != fish.home {
                self.commands.entity(id).despawn();
                continue;
            }
            let next = FishCourse {
                from: at,
                to: goal.unwrap_or(at),
                speed: speed as f32,
            };
            fish.turn(&mut course, next, now, rest);
            let column = Locale(cell.column());
            if *locale != column {
                self.commands.entity(id).insert(column);
            }
        }
    }

    /// Find water between these heights that is at least two blocks deep, and a place for a
    /// fish not far below its surface.
    fn berth(
        world: &Movement<'_>,
        place: IVec2,
        [high, low]: [i32; 2],
        rng: &mut fastrand::Rng,
    ) -> Option<DVec3> {
        let wet = |y| world.is_fluid(BlockPos(IVec3::new(place.x, y, place.y)));
        let top = (low..=high).rev().find(|&y| wet(y))?;
        // Nobody on the bank sees anything far below the surface, so most stay close to it.
        let depth = if rng.u32(..4) > 0 { 0.65 } else { -0.6 };
        wet(top - 1).then(|| {
            place.as_dvec2().extend(f64::from(top)).xzy()
                + DVec3::new(0.5, depth, 0.5)
        })
    }

    /// Compare the fish that show themselves with those that a column has.
    fn look(&mut self, column: IVec2, players: &[DVec3]) {
        let now = self.waters.clock.elapsed;
        let Some((school, _)) = self.waters.peek(column) else {
            return;
        };
        let most = school.count().min(Fish::SHOWN);
        let own = self.fish.iter().filter(|(_, it, ..)| it.home == column);
        let shown = own.clone().count();
        if shown > most {
            // Somebody has caught one of the others, and this one is not on a hook.
            let spare = own.filter(|(_, it, ..)| now >= it.lured);
            for (id, ..) in spare.take(shown - most) {
                self.commands.entity(id).despawn();
            }
        } else if shown < most {
            self.appear(column, players);
        }
    }

    /// Let one more fish show itself, if this column has water that is deep enough.
    fn appear(&mut self, column: IVec2, players: &[DVec3]) {
        let content = self.waters.world.content();
        let rods = content.items.iter().filter_map(|(_, def)| def.gear());
        let rod = rods.into_iter().find_map(|gear| match gear {
            Gear::Rod(rod) => Some(rod),
            _ => None,
        });
        let Some(rod) = rod else { return };
        let corner = column * CHUNK_SIZE;
        let mut rng = self.waters.wildlife.rng.fork();
        let place = (0..8).find_map(|_| {
            let at = IVec2::new(rng.i32(0..CHUNK_SIZE), rng.i32(0..CHUNK_SIZE));
            players.iter().find_map(|player| {
                let feet = player.y.floor() as i32;
                let reach = Fish::NEAR as i32;
                let world = &self.waters.world;
                Self::berth(
                    world,
                    corner + at,
                    [feet + 4, feet - reach],
                    &mut rng,
                )
                .filter(|at| at.distance(*player) <= Fish::NEAR)
            })
        });
        let Some(place) = place else { return };
        let size = *rng.choice(&Fish::SEEN).expect("some fish");
        let look: ItemId = rod.catch(size);
        let now = self.waters.clock.elapsed;
        self.commands.spawn((
            Replicated,
            FishLook(look),
            FishCourse {
                from: place,
                to: place,
                speed: 1.,
            },
            Locale(column),
            Fish::builder()
                .size(size)
                .home(column)
                .since(now)
                .until(now)
                .build(),
        ));
    }
}
