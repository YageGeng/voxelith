//! A pan, what can be washed in it, and what the water leaves behind.
//!
//! Washing goes through several hands:
//!
//! - This file tells what goes into a pan, how long it lasts and what comes to light.
//! - [`crate::UseAction::Pan`] is the hold. It names the pan as it is right now, so that every
//!   stretch and every load moves the hold along.
//! - [`crate::Inventory::feeds`], [`fill_pan`](crate::Inventory::fill_pan) and
//!   [`rinse_pan`](crate::Inventory::rinse_pan) change the pan in the hand, on both ends.
//! - `HeldUse::pan` of the server checks the water, takes the satiety and draws the finds. The
//!   client only shows them.
//!
//! These rules hold everywhere:
//!
//! - An empty pan and its full ones name each other, which the loader checks. So the same pan
//!   always comes back, and a full pan never goes into another one.
//! - The wear of a full pan counts the stretches that are left. The last one leaves the empty
//!   pan, and so does a save with none left.
//! - Each find has a chance of its own in each stretch, whatever else comes to light. Only the
//!   riches of the world change it.
use std::{collections::BTreeMap, time::Duration};

use fastrand::Rng;
use serde::Deserialize;

use super::ItemId;
use crate::content::{ContentError, Quotable};

/// What an empty pan does with the ground of a river.
#[derive(Debug, Clone)]
pub struct Pan {
    /// One stretch of washing takes this long.
    pub stretch: Duration,
    /// How much satiety it costs.
    pub satiety: f32,
    /// Everything that goes in there, with the pan that it makes.
    pub loads: Box<[(ItemId, ItemId)]>,
}

impl Quotable for Pan {
    /// Tell how much work it is.
    fn quote(&self, field: &str) -> Option<String> {
        Some(match field {
            "stretch" => self.stretch.as_secs_f32().to_string(),
            "tires" => self.satiety.to_string(),
            _ => return None,
        })
    }
}

impl Pan {
    /// Name the full pan that this item makes, if it goes in there at all.
    pub fn filled(&self, item: ItemId) -> Option<ItemId> {
        let mut loads = self.loads.iter();
        loads.find(|(raw, _)| *raw == item).map(|(_, full)| *full)
    }

    /// Translate everything. What a server does not know goes into no pan there.
    pub(super) fn remap(
        &mut self,
        product: impl Fn(ItemId) -> Result<ItemId, ContentError>,
    ) -> Result<(), ContentError> {
        let known = self.loads.iter().filter_map(|&(raw, full)| {
            let raw = product(raw).ok()?;
            Some(product(full).map(|full| (raw, full)))
        });
        self.loads = known.collect::<Result<_, _>>()?;
        Ok(())
    }
}

/// What is in a pan. The wear of the item counts the stretches that are left.
#[derive(Debug, Clone)]
pub struct Panful {
    /// So many stretches wash all of it away.
    pub stretches: u16,
    /// The empty pan.
    pub leaves: ItemId,
    /// What each stretch may bring to light, every one with a chance of its own.
    pub finds: Box<[(ItemId, f32)]>,
}

impl Quotable for Panful {
    /// Tell how long it lasts.
    fn quote(&self, field: &str) -> Option<String> {
        (field == "stretches").then(|| self.stretches.to_string())
    }
}

impl Panful {
    /// Tell how often one stretch brings this up.
    pub fn chance(&self, item: ItemId) -> Option<f32> {
        let mut finds = self.finds.iter();
        finds.find(|(it, _)| *it == item).map(|(_, chance)| *chance)
    }

    /// Wash for one stretch in a world that is so many times as rich as usual.
    pub fn wash(
        &self,
        riches: f32,
        rng: &mut Rng,
    ) -> impl Iterator<Item = ItemId> {
        // Random numbers stay below one, so a greater chance is a certain one.
        let finds = self.finds.iter();
        finds
            .filter(move |(_, chance)| rng.f32() < chance * riches)
            .map(|(item, _)| *item)
    }

    /// Translate everything. What a server does not know is never found there.
    pub(super) fn remap(
        &mut self,
        product: impl Fn(ItemId) -> Result<ItemId, ContentError>,
    ) -> Result<(), ContentError> {
        self.leaves = product(self.leaves)?;
        let known = self.finds.iter();
        self.finds = known
            .filter_map(|&(item, chance)| Some((product(item).ok()?, chance)))
            .collect();
        Ok(())
    }
}

/// The part of an item file that only an empty pan has.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PanFile {
    pub(super) seconds: f32,
    pub(super) satiety: f32,
    /// The full pan that each item makes.
    pub(super) loads: BTreeMap<String, String>,
}

/// The part of an item file that only a full pan has.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PanfulFile {
    pub(super) stretches: u16,
    pub(super) leaves: String,
    pub(super) finds: BTreeMap<String, f32>,
}
