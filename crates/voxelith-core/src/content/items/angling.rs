//! What a rod brings up, and what makes fish bite.
use std::{collections::BTreeMap, time::Duration};

use fastrand::Rng;
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use super::{ItemId, gear::LookFile};
use crate::{
    ItemModel, School,
    content::{ContentError, Quotable},
};

/// How large a fish is. Each kind of bait has its own share of each of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FishSize {
    Small,
    Medium,
    Large,
}

impl FishSize {
    /// From small to large, as [`Angling::fish`] has them.
    pub const ALL: [Self; 3] = [Self::Small, Self::Medium, Self::Large];
}

/// How well something on the hook works. A bare hook has the same numbers of its own.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bait {
    /// Fish come so many times faster.
    pub speed: f32,
    /// How often each size bites, compared to the others.
    pub small: u16,
    pub medium: u16,
    pub large: u16,
}

impl Bait {
    /// Tell how much fish of a size want this. Without any appeal they never bite.
    pub fn appeal(&self, size: FishSize) -> u16 {
        match size {
            FishSize::Small => self.small,
            FishSize::Medium => self.medium,
            FishSize::Large => self.large,
        }
    }

    /// Pick one of these fish, by how much each of them wants the bait.
    pub fn lure<T: Copy>(
        &self,
        fish: impl IntoIterator<Item = (T, FishSize)>,
        rng: &mut Rng,
    ) -> Option<T> {
        let mut chosen = None;
        let mut sum = 0;
        for (fish, size) in fish {
            let appeal = u32::from(self.appeal(size));
            sum += appeal;
            // Each one replaces those before it as often as its share of the sum.
            if appeal > 0 && rng.u32(..sum) < appeal {
                chosen = Some(fish);
            }
        }
        chosen
    }

    /// Check that something bites sooner or later.
    pub(super) fn is_valid(&self) -> bool {
        (0.01..=100.).contains(&self.speed)
            && FishSize::ALL.iter().any(|&size| self.appeal(size) > 0)
    }
}

impl Quotable for Bait {
    /// Tell how fast and how often something bites.
    fn quote(&self, field: &str) -> Option<String> {
        Some(match field {
            "lures" => self.speed.to_string(),
            "small" => self.small.to_string(),
            "medium" => self.medium.to_string(),
            "large" => self.large.to_string(),
            _ => return None,
        })
    }
}

/// What lies on the ground of the water.
#[derive(Debug, Clone)]
pub struct Junk {
    /// How often it hangs on the hook instead of a fish that nobody has seen.
    pub chance: f32,
    /// Each thing with its share.
    pub items: Box<[(ItemId, u16)]>,
}

impl Junk {
    /// Find out whether it is junk this time, and which.
    pub fn draw(&self, rng: &mut Rng) -> Option<ItemId> {
        if rng.f32() >= self.chance {
            return None;
        }
        let shares = self.items.iter().map(|&(_, share)| u32::from(share));
        let sum: u32 = shares.sum();
        let mut left = rng.u32(..sum);
        let hit = self.items.iter().find(|&&(_, share)| {
            let share = u32::from(share);
            let hit = left < share;
            left = left.saturating_sub(share);
            hit
        });
        hit.map(|&(item, _)| item)
    }
}

/// What a fishing rod does with its line.
#[derive(Debug, Clone, TypedBuilder)]
pub struct Angling {
    /// How long a bite takes on average where the water is full of fish.
    pub seconds: f32,
    /// How well it works without any bait.
    pub bare: Bait,
    /// What is on the hook in the end, by [`FishSize::ALL`].
    pub fish: [ItemId; 3],
    pub junk: Junk,
    /// The float at the end of the line.
    pub float: ItemModel,
}

impl Quotable for Angling {
    /// Tell how players fish with any rod.
    fn rule(field: &str) -> Option<f64> {
        Some(match field {
            "reach" => Self::REACH,
            "length" => Self::LENGTH,
            "bite" => Self::BITE.as_secs_f64(),
            "days" => School::REFILL_DAYS,
            _ => return None,
        })
    }

    /// Tell what only the files know.
    fn quote(&self, field: &str) -> Option<String> {
        match field {
            "seconds" => Some(self.seconds.to_string()),
            "junk" => Some(Self::percent(self.junk.chance).to_string()),
            _ => self.bare.quote(field),
        }
    }
}

impl Angling {
    /// How far the float flies.
    pub const REACH: f64 = 8.;
    /// Whoever walks farther away than this tears the line.
    pub const LENGTH: f64 = 12.;
    /// The fish lets go again after this time, and has the bait.
    pub const BITE: Duration = Duration::from_secs(1);
    /// Nothing takes notice of the hook before it has sunk.
    pub const SINKING: Duration = Duration::from_secs(1);
    /// How far away fish see the bait.
    pub const SIGHT: f64 = 16.;
    /// A fish that takes longer than this loses its bait to one that nobody has seen.
    pub const APPROACH: Duration = Duration::from_secs(15);

    /// Name the fish of a size.
    pub fn catch(&self, size: FishSize) -> ItemId {
        let [small, medium, large] = self.fish;
        match size {
            FishSize::Small => small,
            FishSize::Medium => medium,
            FishSize::Large => large,
        }
    }

    /// Draw the size of a fish that nobody has seen before.
    pub fn draw(bait: &Bait, rng: &mut Rng) -> FishSize {
        let sizes = FishSize::ALL.map(|size| (size, size));
        bait.lure(sizes, rng).expect("checked bait")
    }

    /// Translate everything that it brings up. Whatever a server does not know can still not
    /// be junk there, while it needs all the fish.
    pub(super) fn remap(
        &mut self,
        product: impl Fn(ItemId) -> Result<ItemId, ContentError>,
    ) -> Result<(), ContentError> {
        let Self {
            fish,
            junk: Junk { items, chance },
            seconds: _,
            bare: _,
            float: _,
        } = self;
        for item in fish {
            *item = product(*item)?;
        }
        let known = items.iter();
        *items = known
            .filter_map(|&(item, share)| Some((product(item).ok()?, share)))
            .collect();
        if items.is_empty() {
            *chance = 0.;
        }
        Ok(())
    }
}

/// The part of an item file that only a rod has.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AnglingFile {
    pub(super) seconds: f32,
    pub(super) bare: Bait,
    pub(super) fish: CatchFile,
    pub(super) junk: JunkFile,
    pub(super) float: LookFile,
}

/// The fish of each size.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CatchFile {
    pub(super) small: String,
    pub(super) medium: String,
    pub(super) large: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct JunkFile {
    pub(super) chance: f32,
    pub(super) items: BTreeMap<String, u16>,
}
