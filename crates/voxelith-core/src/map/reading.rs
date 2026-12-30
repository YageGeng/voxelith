//! What a prospecting pick has told a player about the land, one place after the other.
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use glam::{IVec2, IVec3};
use serde::{Deserialize, Serialize, Serializer};

use crate::{BlockPos, CHUNK_BITS, WorldBorder, content::Quotable};

/// What one place tells about one ore.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OreSign {
    /// The code of the ore, as the generator knows it.
    pub ore: String,
    /// How rich the land is in it, in percent of the richest there is.
    pub density: u8,
    /// How many out of ten thousand shafts, one block wide, would meet the ore here if the
    /// rock was right for it.
    pub odds: u16,
}

impl OreSign {
    /// Whatever is rarer does not show, as a share of the richest there is.
    pub const FAINT: f32 = 0.05;
    /// The longest code that an ore can have, in bytes.
    pub const LONGEST: usize = 64;
    /// How many steps there are from the poorest to the richest land.
    pub const LEVELS: u8 = 5;

    /// Name one of the steps, beginning with zero.
    pub fn level(&self) -> u8 {
        let step = 100 / Self::LEVELS;
        (self.density / step).min(Self::LEVELS - 1)
    }

    /// Check what comes from a file.
    fn is_valid(&self) -> bool {
        self.density <= 100
            && self.odds <= 10_000
            && !self.ore.is_empty()
            && self.ore.len() <= Self::LONGEST
    }
}

/// Everything that one place tells, the richest ore first.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reading {
    /// The cell of the first sample from west to east and from north to south.
    pub pos: IVec2,
    pub signs: Vec<OreSign>,
}

impl Reading {
    /// The most ores that one place can tell about, and so the most that a world can have.
    pub const MOST: usize = 64;

    /// Check what comes from a file: no ore twice, and the richest one first.
    fn is_valid(&self) -> bool {
        let ores: BTreeSet<_> = self.signs.iter().map(|it| &it.ore).collect();
        self.signs.len() <= Self::MOST
            && ores.len() == self.signs.len()
            && self.signs.is_sorted_by_key(|it| Reverse(it.density))
            && self.signs.iter().all(OreSign::is_valid)
    }
}

/// The readings of one player, one for each column of the world.
///
/// Copies share all of them until one of the copies gets another reading, so a save takes them
/// along for nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(try_from = "Vec<Reading>")]
pub struct Readings(Arc<BTreeMap<[i32; 2], Reading>>);

impl Quotable for Readings {
    /// Tell how much there is room for.
    fn rule(field: &str) -> Option<f64> {
        (field == "most").then_some(Self::MAX as f64)
    }
}

impl Readings {
    /// How many a player may have.
    pub const MAX: usize = 2048;

    /// Name the column that a reading stands for.
    fn key(pos: IVec2) -> [i32; 2] {
        (pos >> CHUNK_BITS).to_array()
    }

    /// Write a reading down in place of an older one from the same column. Tell whether there
    /// was room for it.
    pub fn insert(&mut self, reading: Reading) -> bool {
        let key = Self::key(reading.pos);
        let room = self.0.len() < Self::MAX || self.0.contains_key(&key);
        if room {
            Arc::make_mut(&mut self.0).insert(key, reading);
        }
        room
    }

    /// Look up the reading of the column that a cell is in.
    pub fn get(&self, pos: IVec2) -> Option<&Reading> {
        self.0.get(&Self::key(pos))
    }

    /// List all readings.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &Reading> {
        self.0.values()
    }

    /// Tell whether nobody has read anything yet.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Check what comes from a file.
    pub fn is_valid(&self, border: WorldBorder) -> bool {
        let sound = |it: &Reading| {
            border.contains_block(BlockPos(IVec3::new(it.pos.x, 0, it.pos.y)))
                && it.is_valid()
        };
        self.0.len() <= Self::MAX && self.iter().all(sound)
    }
}

impl TryFrom<Vec<Reading>> for Readings {
    type Error = &'static str;

    /// Read the list of a file or a message, which has every column only once.
    fn try_from(all: Vec<Reading>) -> Result<Self, Self::Error> {
        let count = all.len();
        let all = all.into_iter().map(|it| (Self::key(it.pos), it));
        let all: BTreeMap<_, _> = all.collect();
        if all.len() == count {
            Ok(Self(all.into()))
        } else {
            Err("two readings of the same column")
        }
    }
}

impl Serialize for Readings {
    /// Write a plain list, because the places name themselves.
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.collect_seq(self.iter())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl OreSign {
        /// Describe an ore.
        fn new(ore: &str, density: u8) -> Self {
            Self {
                ore: ore.into(),
                density,
                odds: u16::from(density) * 3,
            }
        }
    }

    /// The steps from poor to rich are equally wide.
    #[test]
    fn land_is_rich_by_steps() {
        for (density, level) in [(0, 0), (19, 0), (20, 1), (99, 4), (100, 4)] {
            assert_eq!(OreSign::new("tin", density).level(), level);
        }
    }

    /// A save shares the readings with the player until there is a new one, which the save does
    /// not get. The text stays the plain list that it has always been.
    #[test]
    fn copies_share_their_readings() {
        let at = |x| Reading {
            pos: IVec2::new(x, 0),
            signs: vec![OreSign::new("tin", 50)],
        };
        let mut own = Readings::default();
        assert!(own.insert(at(64)) && own.insert(at(0)));
        let saved = own.clone();
        assert!(Arc::ptr_eq(&own.0, &saved.0));
        assert!(own.insert(at(128)));
        assert_eq!((own.iter().count(), saved.iter().count()), (3, 2));
        assert_eq!(own.get(IVec2::new(70, 31)), Some(&at(64)));
        assert_eq!(own.get(IVec2::new(70, 32)), None);
        let list = vec![at(0), at(64)];
        let text = serde_json::to_string(&list).unwrap();
        assert_eq!(serde_json::to_string(&saved).unwrap(), text);
        // The messages need to know the length in advance.
        let bytes = postcard::to_stdvec(&saved).unwrap();
        assert_eq!(bytes, postcard::to_stdvec(&list).unwrap());
        assert_eq!(postcard::from_bytes::<Readings>(&bytes).unwrap(), saved);
    }

    /// A column has one reading, the newest, and a full map only takes new ones for old.
    #[test]
    fn readings_replace_each_other() {
        let at = |x, z, density| Reading {
            pos: IVec2::new(x, z),
            signs: vec![OreSign::new("tin", density)],
        };
        let mut all = Readings::default();
        assert!(all.insert(at(0, 0, 10)) && all.insert(at(-1, 0, 20)));
        assert!(all.insert(at(31, 31, 30)));
        let found: Vec<_> = all
            .iter()
            .map(|it| (it.pos.x, it.signs[0].density))
            .collect();
        assert_eq!(found, [(-1, 20), (31, 30)]);
        let text = serde_json::to_string(&all).unwrap();
        assert_eq!(serde_json::from_str::<Readings>(&text).unwrap(), all);
        // Nothing vanishes behind another reading before anybody has checked it.
        let twice = vec![at(0, 0, 200), at(1, 1, 10)];
        let text = serde_json::to_string(&twice).unwrap();
        serde_json::from_str::<Readings>(&text).unwrap_err();
        for signs in [
            vec![OreSign::new("tin", 10), OreSign::new("tin", 10)],
            vec![OreSign::new("tin", 10), OreSign::new("coal", 20)],
        ] {
            let pos = IVec2::ZERO;
            assert!(!Reading { pos, signs }.is_valid());
        }
        let border = WorldBorder(1_000_000);
        for i in 0..Readings::MAX as i32 {
            all.insert(at(i * 32, 64, 1));
        }
        assert!(all.is_valid(border) && !all.is_valid(WorldBorder(20)));
        assert!(!all.insert(at(0, 6400, 1)) && all.insert(at(3, 3, 1)));
        Arc::make_mut(&mut all.0).insert([9, 9], at(0, 0, 101));
        assert!(!all.is_valid(border));
    }
}
