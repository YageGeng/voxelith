//! Bees: the hives that people put up, the flowers around them, and how the honey grows.
//!
//! A hive is only a block with a little progress. The bees themselves are nowhere.
use glam::IVec3;
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use crate::{
    BlockId, BlockPos, ChunkCells, ChunkPos, chunk::Vicinity, content::Quotable,
};

/// The blocks that matter to bees.
#[derive(Clone, Debug, PartialEq, TypedBuilder)]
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
    /// How far bees fly from their hive, on the level and up.
    pub reach: IVec3,
    /// How far the decoy lures them.
    pub decoy_reach: IVec3,
    /// The days until a swarm moves in and until the honey is ready, where there are just
    /// enough flowers. Twice as many flowers take half of the time.
    pub swarm_days: f64,
    pub honey_days: f64,
    /// How much a swarm hurts whoever takes its honey or its home.
    pub sting: f32,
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
    fn flight(&self, hive: BlockPos) -> Vicinity {
        Vicinity {
            center: hive,
            reach: self.reach,
        }
    }

    /// Tell whether the bees of two places visit each other.
    pub fn is_near(&self, a: BlockPos, b: BlockPos) -> bool {
        (a.0 - b.0).abs().cmple(self.reach).all()
    }

    /// Tell whether all the land around a hive is in memory.
    pub fn is_known<'a>(
        &self,
        hive: BlockPos,
        layer: impl Fn(ChunkPos) -> Option<&'a ChunkCells>,
    ) -> bool {
        self.flight(hive).layers().all(|pos| layer(pos).is_some())
    }

    /// Look around a hive with the eyes of a bee. Nobody can tell while some of the land is
    /// not in memory.
    ///
    /// A flower below the snow counts like any other. Whether bees fly at all depends on the
    /// temperature of each hour, not on the snow of the hour in which somebody looks.
    pub fn survey<'a>(
        &self,
        hive: BlockPos,
        layer: impl Fn(ChunkPos) -> Option<&'a ChunkCells>,
    ) -> Option<Meadow> {
        if !self.is_known(hive, &layer) {
            return None;
        }
        let flight = self.flight(hive);
        let wanted = |id| self.flowers.contains(&id) || self.is_colony(id);
        let mut meadow = Meadow::default();
        for (at, id) in flight.find(&layer, wanted) {
            if self.flowers.contains(&id) {
                meadow.flowers += 1;
            } else if at != hive {
                meadow.colonies += 1;
            }
        }
        for pos in flight.layers() {
            let buried = layer(pos).into_iter().flat_map(|it| &*it.inner);
            let flowers = buried.filter(|(index, id)| {
                self.flowers.contains(id)
                    && self.is_near(hive, pos.block(**index))
            });
            meadow.flowers += flowers.count();
        }
        Some(meadow)
    }
}

impl Quotable for Apiary {
    /// Tell how far the bees go, how fast they are, and what they do to people.
    fn quote(&self, field: &str) -> Option<String> {
        Some(match field {
            "reach" => self.reach.x.to_string(),
            "decoy" => self.decoy_reach.x.to_string(),
            "sting" => self.sting.to_string(),
            "swarm" => self.swarm_days.to_string(),
            "honey" => self.honey_days.to_string(),
            _ => return None,
        })
    }
}

impl Quotable for Hive {
    /// Tell what any bees need.
    fn rule(field: &str) -> Option<f64> {
        Some(match field {
            "flowers" => Meadow::ALONE as f64,
            "more" => Meadow::EACH as f64,
            "plenty" => Meadow::PLENTY,
            "cold" => Self::COLD.into(),
            "bitter" => Self::BITTER.into(),
            _ => return None,
        })
    }
}

impl Hive {
    /// Bees sleep below the first temperature in Celsius, and lose what they had begun below
    /// the other one.
    pub const COLD: f32 = 0.;
    pub const BITTER: f32 = -10.;

    /// Let some hours pass at one temperature.
    pub fn pass(
        &mut self,
        bees: &Apiary,
        meadow: &Meadow,
        temperature: f32,
        hours: f64,
    ) {
        self.hour += hours;
        if temperature < Self::BITTER {
            self.progress = 0.;
            return;
        }
        let days = match self.stage {
            // The first bees have to come from somewhere.
            HiveStage::Empty if meadow.colonies > 0 => bees.swarm_days,
            HiveStage::Settled => bees.honey_days,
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
