//! Fish in the water of a column. They are only a number, which grows like a herd.
use glam::IVec3;
use serde::{Deserialize, Serialize};

use crate::{
    Angling, BlockId, BlockPos, BlockRegistry, COLUMN_CELLS, Face,
    HOURS_PER_DAY, Herd, Ray, ShapeBox,
};

/// How many fish are left in a column, counted in parts so that they grow between two births.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct School {
    pub stock: f64,
    /// It has caught up with this hour.
    pub hour: f64,
    /// How many the water had room for at that hour.
    pub room: f64,
}

/// How many fish there are for whoever holds a rod.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize,
)]
pub enum Plenty {
    None,
    Few,
    Some,
    Many,
}

impl School {
    /// One fish lives below so many cells of the surface.
    pub const CELLS_EACH: usize = 128;
    /// Shares of a full school from which on there are some and many.
    const SOME: f64 = 0.35;
    const MANY: f64 = 0.7;

    /// Empty water is as good as full again after so many days.
    pub const REFILL_DAYS: f64 = 14.;
    /// How fast the fish come back, per day. No land animal is that fast.
    const GROWTH: f64 = 0.4;

    /// Growth only ever gets close to a full school, so this much of a fish is a whole one.
    const WHOLE: f64 = 0.9;

    /// Tell how many fish the water has room for, by the cells of its surface. Not even one
    /// lives where there are too few of them.
    pub fn room(surface: usize) -> f64 {
        if surface < Self::CELLS_EACH {
            return 0.;
        }
        surface as f64 / Self::CELLS_EACH as f64
    }

    /// Tell whether there is a whole fish to catch.
    fn has_any(&self) -> bool {
        self.stock >= Self::WHOLE
    }

    /// Count the whole fish.
    pub fn count(&self) -> usize {
        #[expect(clippy::cast_sign_loss, reason = "no stock is negative")]
        let whole = (self.stock + 1. - Self::WHOLE) as usize;
        whole
    }

    /// Find water that nobody has fished in yet.
    pub fn untouched(room: f64, now: f64) -> Self {
        Self {
            stock: room,
            hour: now,
            room,
        }
    }

    /// Catch up with this hour in the water as it was at the last look. Nobody knows when it
    /// changed since then, so any new room only counts from now on.
    pub fn pass(&mut self, room: f64, now: f64) {
        if self.room > 0. {
            let hours = (now - self.hour).max(0.);
            let growth = Self::GROWTH * hours / HOURS_PER_DAY;
            self.stock = Herd::regrown(self.stock, self.room, growth);
        }
        self.stock = self.stock.min(room);
        self.room = room;
        self.hour = now;
    }

    /// Take a fish out of the water, if a whole one is left.
    pub fn take(&mut self) -> bool {
        let there = self.has_any();
        if there {
            self.stock = (self.stock - 1.).max(0.);
        }
        there
    }

    /// Rate the water for players.
    pub fn plenty(&self, room: f64) -> Plenty {
        if !self.has_any() {
            Plenty::None
        } else if self.stock < room * Self::SOME {
            Plenty::Few
        } else if self.stock < room * Self::MANY {
            Plenty::Some
        } else {
            Plenty::Many
        }
    }

    /// Tell how many times longer than in full water a bite takes, unless nobody is left.
    pub fn patience(&self, room: f64) -> Option<f64> {
        self.has_any().then(|| (room / self.stock).max(1.))
    }

    /// Refuse a damaged file.
    pub(crate) fn is_valid(&self) -> bool {
        (0. ..=Self::room(COLUMN_CELLS)).contains(&self.room)
            && (0. ..=self.room).contains(&self.stock)
            && Herd::is_hour(self.hour)
    }
}

impl Angling {
    /// Find the open water that a line along this sight falls into from above. Both ends of
    /// a session ask this, so that nobody casts in vain.
    pub fn aim(
        sight: Ray,
        blocks: &BlockRegistry,
        block: impl Fn(BlockPos) -> Option<BlockId>,
    ) -> Option<BlockPos> {
        let sight = Ray {
            max_dist: Self::REACH,
            ..sight
        };
        let hit = sight.cast(|pos, out| {
            match block(pos) {
                Some(id) if !blocks.is_fluid(id) => {
                    blocks.collision_boxes(id, pos, out);
                },
                // Nobody can tell what is where the land is not in memory.
                _ => out.push(ShapeBox::FULL.to_aabb(pos)),
            }
            pos
        })?;
        let water = block(hit.pos).is_some_and(|id| blocks.is_fluid(id));
        // A float needs air to lie in. Neither ice nor a roof right on the water has any.
        let above = BlockPos(hit.pos.0 + IVec3::Y);
        let open = block(above).is_some_and(|id| {
            !blocks.is_fluid(id) && !blocks.def(id).is_some_and(|it| it.solid)
        });
        (water && open && hit.face == Face::Up).then_some(hit.pos)
    }
}
