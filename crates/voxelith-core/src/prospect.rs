//! What a prospecting pick finds out, by rules that need no world.
use serde::{Deserialize, Serialize};

use crate::{BlockPos, Reading, content::Quotable};

/// The two ways to use a prospecting pick.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize,
)]
pub enum ProspectMode {
    /// Learn from several samples what the land around may hold.
    #[default]
    Density,
    /// Count the ore that is really there, close to a single sample.
    Node,
}

impl ProspectMode {
    /// Go on to the other way.
    pub fn next(self) -> Self {
        match self {
            Self::Density => Self::Node,
            Self::Node => Self::Density,
        }
    }

    /// Tell how often one sample wears the pick.
    pub fn wear(self) -> u16 {
        match self {
            Self::Density => 1,
            Self::Node => 2,
        }
    }
}

/// What a new sample does to those before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SampleFit {
    /// It adds something.
    Good,
    /// Another one is so close that it tells nothing new.
    Near,
    /// It lies so far from the first one that a new series begins with it.
    Far,
}

/// What a series of samples tells about a place. Fewer of them tell less, and nothing in here
/// gives the rest away.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Findings {
    /// Only the richer ores by their codes, in the order of these. Any other order would tell
    /// more.
    Names(Vec<String>),
    /// How rich the land is in every ore, as one of the [steps](crate::OreSign::level), but no numbers.
    /// The richest ore comes first.
    Levels(Vec<(String, u8)>),
    /// Everything that there is to know.
    Whole(Reading),
}

/// The samples of rock that make up one reading, with the first one in front.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Samples(Vec<BlockPos>);

impl Quotable for Samples {
    /// Tell how many it takes, how they have to lie and what the picks lose.
    fn rule(field: &str) -> Option<f64> {
        Some(match field {
            "samples" => f64::from(Self::WHOLE),
            "apart" => f64::from(Self::APART),
            "within" => f64::from(Self::WITHIN),
            "wear" => ProspectMode::Density.wear().into(),
            "node_wear" => ProspectMode::Node.wear().into(),
            "node" => f64::from(Amount::RADIUS),
            _ => return None,
        })
    }
}

impl Samples {
    /// So many good samples make a whole reading.
    pub const WHOLE: u8 = 3;
    /// Two samples have to be this far apart, in blocks and in any direction.
    const APART: i32 = 4;
    /// All of them have to lie this close to the first one.
    const WITHIN: i32 = 24;
    /// The poorest [step](crate::OreSign::level) of an ore that a single sample names.
    const NAMED: u8 = 2;
    /// The poorest one that two samples tell about.
    const RATED: u8 = 1;

    /// Take another sample, and tell what it is worth.
    pub fn add(&mut self, pos: BlockPos) -> SampleFit {
        let away = |other: &BlockPos| {
            // Places anywhere in the world are too far apart for the square of an i32.
            pos.0.as_dvec3().distance_squared(other.0.as_dvec3())
        };
        let within = f64::from(Self::WITHIN * Self::WITHIN);
        if self.0.first().is_some_and(|first| away(first) > within) {
            self.0 = vec![pos];
            return SampleFit::Far;
        }
        let apart = f64::from(Self::APART * Self::APART);
        if self.0.iter().any(|other| away(other) < apart) {
            return SampleFit::Near;
        }
        self.0.push(pos);
        SampleFit::Good
    }

    /// Name the first sample, whose place the reading is about.
    pub fn first(&self) -> Option<BlockPos> {
        self.0.first().copied()
    }

    /// Count the good samples.
    pub fn count(&self) -> u8 {
        self.0.len() as u8
    }

    /// Tell whether the reading is as good as it gets.
    pub fn is_whole(&self) -> bool {
        self.count() >= Self::WHOLE
    }

    /// Keep what so many good samples can tell of a reading. This is the only place that knows
    /// what each of them is worth.
    pub fn reveal(count: u8, reading: Reading) -> Findings {
        if count >= Self::WHOLE {
            return Findings::Whole(reading);
        }
        let least = if count < 2 { Self::NAMED } else { Self::RATED };
        let levels = reading.signs.into_iter().map(|sign| {
            let level = sign.level();
            (sign.ore, level)
        });
        let mut found: Vec<_> =
            levels.filter(|&(_, level)| level >= least).collect();
        if count >= 2 {
            return Findings::Levels(found);
        }
        found.sort();
        Findings::Names(found.into_iter().map(|(ore, _)| ore).collect())
    }
}

/// Roughly how many blocks of an ore are around a sample.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize,
)]
pub enum Amount {
    Trace,
    Little,
    Medium,
    Much,
    Plenty,
}

impl Amount {
    /// How far the pick feels along each axis from the sample.
    pub const RADIUS: i32 = 6;
    /// The most blocks of all amounts but the last one.
    pub const LIMITS: [(Self, u16); 4] = [
        (Self::Trace, 3),
        (Self::Little, 10),
        (Self::Medium, 25),
        (Self::Much, 50),
    ];

    /// Name the amount for a number of blocks, or nothing for none.
    pub fn of(count: u16) -> Option<Self> {
        let mut limits = Self::LIMITS.into_iter();
        let known = limits.find(|&(_, most)| count <= most);
        (count > 0).then(|| known.map_or(Self::Plenty, |(amount, _)| amount))
    }
}

#[cfg(test)]
mod tests {
    use glam::{IVec2, IVec3};

    use super::*;
    use crate::OreSign;

    /// Samples count when they are apart from each other and near the first one, also when
    /// they lie below each other.
    #[test]
    fn samples_keep_their_distance() {
        let at = |x, y, z| BlockPos(IVec3::new(x, y, z));
        let mut samples = Samples::default();
        for (pos, fit, count) in [
            (at(0, 60, 0), SampleFit::Good, 1),
            (at(0, 60, 0), SampleFit::Near, 1),
            (at(3, 60, 0), SampleFit::Near, 1),
            (at(0, 56, 0), SampleFit::Good, 2),
            (at(2, 58, 1), SampleFit::Near, 2),
            (at(24, 60, 0), SampleFit::Good, 3),
        ] {
            assert_eq!(samples.add(pos), fit, "{pos:?}");
            assert_eq!(samples.count(), count, "{pos:?}");
        }
        assert!(samples.is_whole());
        assert_eq!(samples.first(), Some(at(0, 60, 0)));
        // One step farther is another place, and so is the other end of the world.
        for pos in [at(24, 61, 0), at(i32::MIN, 0, i32::MAX)] {
            assert_eq!(samples.add(pos), SampleFit::Far);
            assert_eq!((samples.count(), samples.first()), (1, Some(pos)));
        }
    }

    /// Fewer samples tell less, and nothing in the message gives the rest away.
    #[test]
    fn few_samples_blur_a_reading() {
        let signs = [("tin", 93), ("coal", 55), ("iron", 39), ("zinc", 7)];
        let signs = signs.map(|(ore, density)| OreSign {
            ore: ore.to_owned(),
            density,
            odds: u16::from(density) * 3,
        });
        let whole = Reading {
            pos: IVec2::new(3, -4),
            signs: signs.into(),
        };
        let told = |samples| Samples::reveal(samples, whole.clone());
        let is = |ore: &str, level| (ore.to_owned(), level);
        let names = ["coal", "tin"].map(str::to_owned);
        assert_eq!(told(1), Findings::Names(names.into()));
        let levels = [is("tin", 4), is("coal", 2), is("iron", 1)];
        assert_eq!(told(2), Findings::Levels(levels.into()));
        assert_eq!(told(Samples::WHOLE), Findings::Whole(whole.clone()));
    }

    /// Every number of blocks has one amount, and more blocks never sound like less.
    #[test]
    fn amounts_rise_with_the_count() {
        assert_eq!(Amount::of(0), None);
        for (count, amount) in [
            (1, Amount::Trace),
            (3, Amount::Trace),
            (4, Amount::Little),
            (25, Amount::Medium),
            (26, Amount::Much),
            (51, Amount::Plenty),
            (u16::MAX, Amount::Plenty),
        ] {
            assert_eq!(Amount::of(count), Some(amount), "{count}");
        }
        assert!((1..80).all(|n| Amount::of(n) <= Amount::of(n + 1)));
    }
}
