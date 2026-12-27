//! Bees: the hives that people put up, the flowers around them, and how the honey grows.
//!
//! A hive is only a block with a little progress. The bees themselves are nowhere.
use glam::IVec3;
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use crate::{BlockId, BlockPos, ChunkCells, ChunkPos, chunk::Vicinity};

/// The blocks that matter to bees.
#[derive(Clone, Debug, PartialEq, Eq, TypedBuilder)]
pub struct Apiary {
    /// A hive without bees, with bees, and with honey to spare.
    pub empty: BlockId,
    pub settled: BlockId,
    pub full: BlockId,
    /// The nest from which the first swarm comes. It grows on trees, and nobody makes one.
    pub wild: BlockId,
    pub flowers: Box<[BlockId]>,
    /// Angry bees go for this one instead of a player.
    #[builder(default)]
    pub decoy: Option<BlockId>,
}

/// What bees find around a hive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Meadow {
    pub flowers: usize,
    /// The other colonies, all of which want flowers too.
    pub colonies: usize,
}

/// How far a hive is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HiveStage {
    Empty,
    Settled,
    Full,
}

/// One hive that somebody has put up.
#[derive(
    Clone, Copy, Debug, PartialEq, Serialize, Deserialize, TypedBuilder,
)]
pub struct Hive {
    pub pos: BlockPos,
    pub stage: HiveStage,
    /// The share of the way to the next stage.
    #[builder(default)]
    pub progress: f64,
    /// It has caught up with this hour.
    pub hour: f64,
}

impl Meadow {
    /// A colony alone needs so many flowers, and more for each other one.
    pub const ALONE: usize = 5;
    pub const EACH: usize = 3;
    /// More flowers than so many times the need are no use.
    const PLENTY: f64 = 2.;

    /// Tell how many flowers there have to be.
    pub fn need(&self) -> usize {
        Self::ALONE + Self::EACH * self.colonies
    }

    /// Tell how fast the bees work here, from one to twice as fast, or not at all.
    fn pace(&self) -> f64 {
        let share = self.flowers as f64 / self.need() as f64;
        if share < 1. {
            0.
        } else {
            share.min(Self::PLENTY)
        }
    }
}

impl Apiary {
    /// How far bees fly, on the level and up.
    pub const REACH: IVec3 = IVec3::new(8, 4, 8);
    /// How far a straw man lures them.
    pub const DECOY: IVec3 = IVec3::splat(6);
    /// How much a swarm hurts whoever takes its honey or its home.
    pub const STING: f32 = 2.;

    /// Tell how far a hive is by its block. A wild nest is no hive.
    pub fn stage(&self, block: BlockId) -> Option<HiveStage> {
        [
            (self.empty, HiveStage::Empty),
            (self.settled, HiveStage::Settled),
            (self.full, HiveStage::Full),
        ]
        .into_iter()
        .find_map(|(id, stage)| (id == block).then_some(stage))
    }

    /// Find the block of a stage.
    pub fn block(&self, stage: HiveStage) -> BlockId {
        match stage {
            HiveStage::Empty => self.empty,
            HiveStage::Settled => self.settled,
            HiveStage::Full => self.full,
        }
    }

    /// Tell whether bees live in this block.
    pub fn is_colony(&self, block: BlockId) -> bool {
        [self.settled, self.full, self.wild].contains(&block)
    }

    /// Name the land that the bees of a hive fly over.
    fn flight(hive: BlockPos) -> Vicinity {
        Vicinity {
            center: hive,
            reach: Self::REACH,
        }
    }

    /// Tell whether the bees of two places visit each other.
    pub fn is_near(a: BlockPos, b: BlockPos) -> bool {
        (a.0 - b.0).abs().cmple(Self::REACH).all()
    }

    /// Tell whether all the land around a hive is in memory.
    pub fn is_known<'a>(
        hive: BlockPos,
        layer: impl Fn(ChunkPos) -> Option<&'a ChunkCells>,
    ) -> bool {
        Self::flight(hive).layers().all(|pos| layer(pos).is_some())
    }

    /// Look around a hive with the eyes of a bee. Nobody can tell while some of the land is
    /// not in memory.
    pub fn survey<'a>(
        &self,
        hive: BlockPos,
        layer: impl Fn(ChunkPos) -> Option<&'a ChunkCells>,
    ) -> Option<Meadow> {
        if !Self::is_known(hive, &layer) {
            return None;
        }
        let box_around = Self::flight(hive);
        let wanted = |id| self.flowers.contains(&id) || self.is_colony(id);
        let mut meadow = Meadow::default();
        for (at, id) in box_around.find(layer, wanted) {
            if self.flowers.contains(&id) {
                meadow.flowers += 1;
            } else if at != hive {
                meadow.colonies += 1;
            }
        }
        Some(meadow)
    }
}

impl Hive {
    /// The days until a swarm moves in and until the honey is ready, where there are just
    /// enough flowers. Twice as many flowers take half of the time.
    pub const SWARM_DAYS: f64 = 6.;
    pub const HONEY_DAYS: f64 = 12.;
    /// Bees sleep below the first temperature in Celsius, and lose what they had begun below
    /// the other one.
    pub const COLD: f32 = 0.;
    pub const BITTER: f32 = -10.;

    /// Let some hours pass at one temperature.
    pub fn pass(&mut self, meadow: &Meadow, temperature: f32, hours: f64) {
        self.hour += hours;
        if temperature < Self::BITTER {
            self.progress = 0.;
            return;
        }
        let days = match self.stage {
            // The first bees have to come from somewhere.
            HiveStage::Empty if meadow.colonies > 0 => Self::SWARM_DAYS,
            HiveStage::Settled => Self::HONEY_DAYS,
            _ => return,
        };
        if temperature >= Self::COLD {
            self.progress += meadow.pace() * hours / 24. / days;
        }
        // A step may end a little early by rounding, and nobody should wait for another one.
        if self.progress > 1. - 1e-9 {
            self.progress = 0.;
            self.stage = match self.stage {
                HiveStage::Empty => HiveStage::Settled,
                _ => HiveStage::Full,
            };
        }
    }

    /// Refuse a damaged file.
    pub(crate) fn is_valid(&self) -> bool {
        self.pos.in_world()
            && self.hour.is_finite()
            && (0. ..=1.).contains(&self.progress)
    }
}
