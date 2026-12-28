//! Bodies of animals in the terrain: where they can walk, and how they fall and climb.
use bevy::{
    math::{DVec2, DVec3, Vec3Swizzles},
    prelude::*,
};
use typed_builder::TypedBuilder;
use voxelith_core::{
    Aabb, AnimalDef, BlockId, BlockPos, CellState, Content, Hull,
};
use voxelith_protocol::AnimalAct;

use super::Animal;
use crate::{ChunkMap, world::Terrain};

/// What a block means to feet, worked out once for every block of the session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tread {
    /// Nothing is in the way, such as air and grass.
    Open,
    /// Low enough to walk over without a step, such as thin snow.
    Low,
    Floor,
    /// No animal ever climbs over one.
    Fence,
    Water,
    Fire,
}

impl Tread {
    /// Everything up to this height is walked over.
    const LOW: f64 = 0.5;

    /// Look at the geometry of every block. The ID of a block is its place in the table.
    pub(super) fn table(content: &Content) -> Box<[Self]> {
        let is_lit = |id| content.fire.and_then(|fires| fires.is_lit(id));
        let mut table = vec![Self::Open; content.blocks.len() + 1];
        let mut boxes = Vec::new();
        for (id, def) in content.blocks.iter() {
            boxes.clear();
            let origin = BlockPos(IVec3::ZERO);
            content.blocks.collision_boxes(id, origin, &mut boxes);
            let top = boxes.iter().map(|part| part.max.y).fold(0., f64::max);
            let tread = if def.fluid {
                Self::Water
            } else if is_lit(id) == Some(true) {
                Self::Fire
            } else if def.is_fence() && def.solid
                || content.stables.is_trough(id)
            {
                Self::Fence
            } else if boxes.is_empty() {
                Self::Open
            } else if top <= Self::LOW {
                Self::Low
            } else {
                Self::Floor
            };
            if let Some(entry) = table.get_mut(usize::from(id.0)) {
                *entry = tread;
            }
        }
        table.into()
    }

    /// Tell whether a body fits into such a cell.
    fn is_passable(self) -> bool {
        matches!(self, Self::Open | Self::Low | Self::Water)
    }
}

/// The resident terrain as animals see it.
#[derive(Clone, Copy)]
pub(super) struct Ground<'a> {
    pub(super) chunks: &'a ChunkMap,
    pub(super) treads: &'a [Tread],
}

impl Ground<'_> {
    /// Nobody jumps down this far of free will.
    pub(super) const DEEPEST: i32 = 2;

    /// Tell how many cells on top of each other an animal needs.
    pub(super) fn headroom(def: &AnimalDef, grown: bool) -> i32 {
        let [_, height] = def.body(grown);
        height.ceil().max(1.) as i32
    }

    /// Read a cell. Nobody walks into terrain that is not there yet.
    pub(super) fn tread(&self, pos: BlockPos) -> Option<Tread> {
        let CellState { block, inner } = self.chunks.cell(pos)?;
        let of = |id: BlockId| {
            let tread = self.treads.get(usize::from(id.0));
            tread.copied().unwrap_or(Tread::Floor)
        };
        let outer = of(block);
        // Whatever stands in water or in thin snow can still be in the way.
        Some(match inner.map(of) {
            Some(Tread::Open | Tread::Water) | None => outer,
            Some(inner) => inner,
        })
    }

    /// Find the cell that the feet reach next to one, going up one step or down a few.
    pub(super) fn next(
        &self,
        feet: BlockPos,
        tall: i32,
        swims: bool,
    ) -> Option<BlockPos> {
        let above = |feet: BlockPos| {
            (0..tall).all(|y| {
                let tread = self.tread(BlockPos(feet.0 + IVec3::Y * y));
                tread.is_some_and(Tread::is_passable)
            })
        };
        let here = self.tread(feet)?;
        if here == Tread::Floor {
            // Up one step, unless a fence or a second block is there.
            let up = BlockPos(feet.0 + IVec3::Y);
            return above(up).then_some(up);
        }
        if !above(feet) || here == Tread::Water && !swims {
            return None;
        }
        if here == Tread::Water {
            return Some(feet);
        }
        for down in 0..=Self::DEEPEST {
            let at = BlockPos(feet.0 - IVec3::Y * down);
            match self.tread(BlockPos(at.0 - IVec3::Y))? {
                Tread::Floor | Tread::Fence | Tread::Low => return Some(at),
                Tread::Water => return swims.then_some(at),
                Tread::Fire => return None,
                Tread::Open => {},
            }
        }
        None
    }

    /// Tell whether a straight way of some blocks is free, step by step.
    pub(super) fn is_free(
        &self,
        from: DVec3,
        way: DVec2,
        blocks: f64,
        tall: i32,
        allowed: impl Fn(DVec3) -> bool,
    ) -> bool {
        let mut feet = BlockPos::from(from + DVec3::Y * 0.1);
        let swims = self.tread(feet) == Some(Tread::Water);
        #[expect(clippy::cast_sign_loss, reason = "at least one step")]
        let steps = blocks.ceil().max(1.) as u32;
        for step in 1..=steps {
            let ahead = from.xz() + way * f64::from(step);
            let cell = ahead.floor().as_ivec2();
            let at = BlockPos(IVec3::new(cell.x, feet.0.y, cell.y));
            if at == feet {
                continue;
            }
            let Some(next) = self.next(at, tall, swims) else {
                return false;
            };
            feet = next;
            if !allowed(DVec3::new(ahead.x, f64::from(feet.0.y), ahead.y)) {
                return false;
            }
        }
        true
    }

    /// Find dry ground with room for a body near a height, from above.
    pub(super) fn landing(&self, x: i32, z: i32, y: i32) -> Option<BlockPos> {
        (-8..=8).rev().find_map(|dy| {
            let feet = BlockPos(IVec3::new(x, y + dy, z));
            let below = self.tread(BlockPos(feet.0 - IVec3::Y))?;
            let free = [0, 1].into_iter().all(|up| {
                let cell = BlockPos(feet.0 + IVec3::Y * up);
                matches!(self.tread(cell), Some(Tread::Open | Tread::Low))
            });
            (free && below == Tread::Floor).then_some(feet)
        })
    }
}

/// How an animal moves at this moment. Its place belongs to the individual.
#[derive(Clone, Copy, Debug, Default, TypedBuilder)]
pub(crate) struct Body {
    /// Blocks per second on the level.
    #[builder(default)]
    pub(super) wish: DVec2,
    /// The yaw that it turns to.
    #[builder(default)]
    pub(super) face: f32,
    #[builder(default)]
    fall: f64,
    #[builder(default)]
    grounded: bool,
    /// It stands still on firm ground, so nothing needs to be worked out.
    #[builder(default)]
    pub(super) settled: bool,
    /// A wall or a fence stopped it since the last thought.
    #[builder(default)]
    pub(super) stuck: bool,
}

impl Body {
    const GRAVITY: f64 = 24.;
    const FASTEST_FALL: f64 = 30.;
    /// Animals climb whole blocks like the steps of a stair.
    const STEP: f64 = 1.;
    /// Water lifts a body this fast.
    const FLOAT: f64 = 1.6;

    /// Move for some time and return the new place between the feet.
    pub(super) fn advance(
        &mut self,
        world: &Terrain<'_>,
        ground: Ground<'_>,
        feet: DVec3,
        size: [f64; 2],
        dt: f64,
    ) -> DVec3 {
        let boxes =
            |cell, out: &mut Vec<Aabb>| world.collision_boxes(cell, out);
        let hull = Hull::standing(feet, size);
        let middle = feet + DVec3::Y * (size[1] * 0.5);
        let swims = world.is_fluid(BlockPos::from(middle));
        self.fall = if swims {
            Self::FLOAT
        } else {
            (self.fall - Self::GRAVITY * dt).max(-Self::FASTEST_FALL)
        };
        let wanted = DVec3::new(self.wish.x, self.fall, self.wish.y) * dt;
        let motion = world.confine(&hull.bounds(), wanted);
        let (mut moved, blocked) = hull.sweep(motion, boxes);
        let walled = blocked.x || blocked.z;
        if walled && (self.grounded || swims) {
            if let Some(over) = Self::step(hull, ground, motion, boxes) {
                moved = over;
            } else {
                self.stuck = true;
            }
        }
        // Unknown terrain ahead stops an animal like a wall.
        if !world.resident(moved.place) {
            self.stuck = true;
            self.fall = 0.;
            return feet;
        }
        self.grounded = blocked.y && self.fall <= 0.;
        if blocked.y {
            self.fall = 0.;
        }
        self.settled = self.grounded && self.wish == DVec2::ZERO;
        moved.place
    }

    /// Climb one block in the way, unless that is a fence or leads nowhere.
    fn step(
        hull: Hull,
        ground: Ground<'_>,
        motion: DVec3,
        boxes: impl Fn(BlockPos, &mut Vec<Aabb>) + Copy,
    ) -> Option<Hull> {
        let level = motion.with_y(0.);
        let (raised, _) = hull.sweep(DVec3::Y * Self::STEP, boxes);
        let over = raised.sweep(level, boxes);
        let flat = hull.sweep(level, boxes);
        if raised.progress(level, &over) <= hull.progress(level, &flat) {
            return None;
        }
        let (down, landed) = over.0.sweep(DVec3::NEG_Y * Self::STEP, boxes);
        let ahead = down.bounds();
        let low = ahead.min.with_y(ahead.min.y - 0.01).floor().as_ivec3();
        // Touching the side of a cell alone does not stand on it.
        let end = ahead.max.ceil().as_ivec3();
        let fenced = (low.x..end.x).any(|x| {
            (low.z..end.z).any(|z| {
                let cell = BlockPos(IVec3::new(x, low.y, z));
                ground.tread(cell) == Some(Tread::Fence)
            })
        });
        (landed.y && !fenced).then_some(down)
    }
}

impl Animal {
    /// How fast an animal turns around, in radians per second.
    const TURNING: f32 = 9.;

    /// Turn and move for some time, and return the cover of a pit that gave way under it.
    pub(super) fn go(
        &mut self,
        world: &Terrain<'_>,
        ground: Ground<'_>,
        def: &AnimalDef,
        dt: f64,
    ) -> Option<BlockPos> {
        #[expect(clippy::float_cmp, reason = "a turn ends exactly there")]
        let turned = self.own.yaw == self.body.face;
        if self.body.settled && turned {
            return None;
        }
        if self.own.is_alive() {
            let turn = Self::TURNING * dt as f32;
            let off = self.body.face - self.own.yaw;
            let off = (off + std::f32::consts::PI)
                .rem_euclid(std::f32::consts::TAU)
                - std::f32::consts::PI;
            self.own.yaw = if off.abs() <= turn {
                self.body.face
            } else {
                self.own.yaw + turn.copysign(off)
            };
        } else {
            self.body.face = self.own.yaw;
        }
        // Nothing moves an animal in a trap. One that sleeps or sits on a nest has no wish to
        // go anywhere, but it falls like all others.
        if self.own.trap().is_some() {
            return None;
        }
        let size = def.body(self.grown);
        let from = self.own.pos;
        self.own.pos = self.body.advance(world, ground, from, size, dt);
        if def.light {
            return None;
        }
        // The long steps of a far animal must not jump over a pit.
        let traps = &world.content().traps;
        let cover = [from.midpoint(self.own.pos), self.own.pos]
            .into_iter()
            .map(|feet| BlockPos::from(feet - DVec3::Y * 0.05))
            .find(|&at| {
                let block = world.chunks().block(at);
                block.is_some_and(|id| traps.is_cover(id))
            })?;
        // It slips into the middle, or its sides would rest on the edges of a narrow pit.
        self.body.wish = DVec2::ZERO;
        self.own.pos = cover.footing().with_y(self.own.pos.y);
        Some(cover)
    }

    /// Stand still.
    pub(super) fn stay(&mut self, act: AnimalAct) {
        self.body.wish = DVec2::ZERO;
        self.act = act;
    }

    /// Look at a place.
    pub(super) fn face(&mut self, at: DVec3) {
        let way = at.xz() - self.own.pos.xz();
        if way.length_squared() > 1e-6 {
            self.body.face = (-way.x).atan2(-way.y) as f32;
        }
    }

    /// Tell where it looks, on the level.
    pub(super) fn sight(&self) -> DVec2 {
        let yaw = f64::from(self.own.yaw);
        DVec2::new(-yaw.sin(), -yaw.cos())
    }

    /// Tell the speed of an animal that runs as fast as it can.
    pub(super) fn run(&self, def: &AnimalDef) -> f64 {
        let limp = if self.is_weak(def) { Self::LIMP } else { 1. };
        f64::from(def.speed.run * limp)
    }
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;
    use voxelith_core::Chunk;

    use super::*;
    use crate::{ServerPlugin, tests::Harness, world::Registry};

    /// Some terrain that a wolf is steered over, without a mind of its own.
    struct Course(Harness);

    impl Course {
        const ROCK: &str = "base:granite";
        const FENCE: &str = "base:fence-planks";
        const WOLF: [f32; 2] = [0.7, 0.85];

        /// Lay a floor whose top is at 33, and put blocks onto it.
        fn new(
            name: &str,
            block: impl Fn(IVec3) -> Option<&'static str>,
        ) -> Self {
            let mut harness = Harness::new(name);
            let world = harness.app.world_mut();
            let blocks = &world.resource::<Registry>().0.blocks;
            let mut chunks = ChunkMap::default();
            for (x, z) in (-4..8).flat_map(|x| (-4..8).map(move |z| (x, z))) {
                for y in 32..=36 {
                    let pos = BlockPos(IVec3::new(x, y, z));
                    let code = match y {
                        32 => Some(Self::ROCK),
                        _ => block(pos.0),
                    };
                    let id = code.map_or(BlockId::AIR, |code| {
                        blocks.id(code).expect("a block")
                    });
                    let chunk = chunks.0.entry(pos.chunk());
                    chunk
                        .or_insert_with(|| Chunk::uniform(BlockId::AIR))
                        .set_environment(pos.local(), id);
                }
            }
            world.insert_resource(chunks);
            Self(harness)
        }

        /// Walk for some ticks. Tell where the wolf ends up and whether it got stuck.
        fn walk(
            &mut self,
            size: [f32; 2],
            from: DVec3,
            wish: DVec2,
            ticks: u32,
        ) -> (DVec3, bool) {
            let walk = move |world: Terrain<'_>| {
                let content = world.content();
                let ground = Ground {
                    chunks: world.chunks(),
                    treads: &Tread::table(content),
                };
                let mut body =
                    Body::builder().wish(wish).grounded(true).build();
                let dt = ServerPlugin::TICK.as_secs_f64();
                let feet = (0..ticks).fold(from, |feet, _| {
                    let size = size.map(f64::from);
                    body.advance(&world, ground, feet, size, dt)
                });
                (feet, body.stuck)
            };
            let world = self.0.app.world_mut();
            world.run_system_once(walk).expect("a walk")
        }
    }

    /// A fence stops whoever would stand on it, but not whoever only touches its cell.
    #[test]
    fn a_fence_only_stops_a_body_above_it() {
        let mut course = Course::new("fence-beside-step", |at| {
            let fence = at == IVec3::new(1, 33, 0);
            let block = if fence { Course::FENCE } else { Course::ROCK };
            (at.x >= 1 && at.y == 33).then_some(block)
        });
        let ahead = DVec2::new(15_f64.sqrt(), 1.) / 4. * 7.;
        // The first step ends with the side of the wolf exactly at the cell of the fence.
        let half = f64::from(Course::WOLF[0]) / 2.;
        let from = DVec3::new(0.5, 33., -half - ahead.y * 0.05);
        for z in [from.z.next_down(), from.z] {
            let (feet, stuck) =
                course.walk(Course::WOLF, from.with_z(z), ahead, 1);
            assert_eq!((feet.y, stuck), (34., false), "{feet}");
        }
        // Also one that is wide enough for cells between its corners.
        for (size, x) in [(Course::WOLF, 0.5), ([2.5, 1.4], -0.5)] {
            let front = DVec3::new(x, 33., 0.5);
            let (feet, stuck) = course.walk(size, front, DVec2::X * 7., 3);
            assert_eq!((feet.y, stuck), (33., true), "{feet}");
            // The posts stand in the middle of their cell.
            assert!(feet.x + f64::from(size[0]) / 2. < 1.5, "{feet}");
        }
    }

    /// A step counts as progress however little of the way was blocked.
    #[test]
    fn a_step_is_climbed_at_the_first_touch() {
        let mut course = Course::new("step-at-first-touch", |at| {
            (at.x >= 2 && at.y == 33).then_some(Course::ROCK)
        });
        let start = 1.560_000_013_900_206_2_f64;
        for x in [start.next_down(), start, start.next_up()] {
            let from = DVec3::new(x, 33., 6.5);
            let wish = DVec2::X * f64::from(1.8_f32);
            let (feet, stuck) = course.walk(Course::WOLF, from, wish, 1);
            assert_eq!((feet.y, stuck), (34., false), "{feet}");
        }
    }

    /// Where a step and a wall meet, the way over the step is no longer than the one along
    /// the wall. Rounding must not send a wolf up there.
    #[test]
    fn a_corner_lifts_nobody_who_gains_nothing() {
        let mut course = Course::new("step-beside-wall", |at| {
            (at.x >= 5 && (at.y == 33 || at.z >= 2)).then_some(Course::ROCK)
        });
        let half = f64::from(Course::WOLF[0]) / 2.;
        let from = DVec3::new(5. - half, 33., 2. - half);
        let wish = DVec2::splat(f64::from(1.8_f32) * 0.5_f64.sqrt());
        let (feet, _) = course.walk(Course::WOLF, from, wish, 20);
        assert_eq!((feet.x, feet.y), (from.x, 33.), "{feet}");
        assert!(feet.z > from.z + 1.2, "{feet}");
    }
}
