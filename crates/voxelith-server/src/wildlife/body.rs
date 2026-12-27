//! Bodies of animals in the terrain: where they can walk, and how they fall and climb.
use bevy::{
    math::{DVec2, DVec3, Vec3Swizzles},
    prelude::*,
};
use typed_builder::TypedBuilder;
use voxelith_core::{Aabb, BlockId, BlockPos, CellState, Content, FireContent};

use crate::{ChunkMap, movement::Movement};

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
    pub(super) fn table(content: &Content, fires: &FireContent) -> Box<[Self]> {
        let mut table = vec![Self::Open; content.blocks.len() + 1];
        let mut boxes = Vec::new();
        for (id, def) in content.blocks.iter() {
            boxes.clear();
            let origin = BlockPos(IVec3::ZERO);
            content.blocks.collision_boxes(id, origin, &mut boxes);
            let top = boxes.iter().map(|part| part.max.y).fold(0., f64::max);
            let tread = if def.fluid {
                Self::Water
            } else if fires.is_lit(id) == Some(true) {
                Self::Fire
            } else if def.is_fence() && def.solid {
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
    const DEEPEST: i32 = 2;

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
    fn next(&self, feet: BlockPos, tall: i32, swims: bool) -> Option<BlockPos> {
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
        let mut feet = BlockPos((from + DVec3::Y * 0.1).floor().as_ivec3());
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
        world: &Movement<'_>,
        ground: Ground<'_>,
        feet: DVec3,
        size: [f64; 2],
        dt: f64,
    ) -> DVec3 {
        let boxes =
            |cell, out: &mut Vec<Aabb>| world.collision_boxes(cell, out);
        let bounds = Aabb::standing(feet, size);
        let middle = feet + DVec3::Y * (size[1] * 0.5);
        let swims = world.is_fluid(BlockPos(middle.floor().as_ivec3()));
        self.fall = if swims {
            Self::FLOAT
        } else {
            (self.fall - Self::GRAVITY * dt).max(-Self::FASTEST_FALL)
        };
        let wanted = DVec3::new(self.wish.x, self.fall, self.wish.y) * dt;
        let motion = world.confine(&bounds, wanted);
        let (mut applied, blocked) = bounds.sweep(motion, boxes);
        let walled = blocked.x || blocked.z;
        if walled && (self.grounded || swims) {
            if let Some(over) = Self::step(&bounds, ground, motion, boxes) {
                applied = over;
            } else {
                self.stuck = true;
            }
        }
        // Unknown terrain ahead stops an animal like a wall.
        if !world.resident(feet + applied) {
            self.stuck = true;
            self.fall = 0.;
            return feet;
        }
        self.grounded = blocked.y && self.fall <= 0.;
        if blocked.y {
            self.fall = 0.;
        }
        self.settled = self.grounded && self.wish == DVec2::ZERO;
        feet + applied
    }

    /// Climb one block in the way, unless that is a fence or leads nowhere.
    fn step(
        bounds: &Aabb,
        ground: Ground<'_>,
        motion: DVec3,
        boxes: impl Fn(BlockPos, &mut Vec<Aabb>) + Copy,
    ) -> Option<DVec3> {
        let level = motion.with_y(0.);
        let (up, _) = bounds.sweep(DVec3::Y * Self::STEP, boxes);
        let raised = bounds.translated(up);
        let (over, _) = raised.sweep(level, boxes);
        let (flat, _) = bounds.sweep(level, boxes);
        if over.length_squared() <= flat.length_squared() + 1e-9 {
            return None;
        }
        let ahead = raised.translated(over);
        let (down, landed) = ahead.sweep(DVec3::NEG_Y * Self::STEP, boxes);
        let low = ahead.min.y + down.y - 0.01;
        let is_fence = |x: f64, z: f64| {
            let cell = DVec3::new(x, low, z).floor().as_ivec3();
            ground.tread(BlockPos(cell)) == Some(Tread::Fence)
        };
        let fenced = [ahead.min.x, ahead.max.x]
            .into_iter()
            .any(|x| is_fence(x, ahead.min.z) || is_fence(x, ahead.max.z));
        (landed.y && !fenced).then_some(up + over + down)
    }
}
