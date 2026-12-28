//! How large an item appears in a hand and in the world.
use std::ops::RangeInclusive;

use glam::Vec3;
use serde::Deserialize;

use super::{ContentError, pack::PackFile};

/// What a pack asks for, in blocks.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum DisplaySize {
    /// The length of the longest edge. The others keep their proportions.
    Longest(f32),
    /// The length of every edge, which may distort the model.
    Edges([f32; 3]),
}

impl DisplaySize {
    /// Items outside of this range would be lost on the ground or in the way.
    const RANGE: RangeInclusive<f32> = 0.05..=2.;

    /// Check every edge. The range also excludes numbers that are not finite.
    fn is_valid(self) -> bool {
        match self {
            Self::Longest(edge) => Self::RANGE.contains(&edge),
            Self::Edges(edges) => {
                edges.iter().all(|edge| Self::RANGE.contains(edge))
            },
        }
    }
}

/// Small corrections for each place in which an item appears.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DisplayScale {
    pub held: f32,
    pub dropped: f32,
    /// On the rack of a fire, in an oven or in a pot.
    pub resting: f32,
}

impl Default for DisplayScale {
    /// Show an item in the same size everywhere.
    fn default() -> Self {
        Self {
            held: 1.,
            dropped: 1.,
            resting: 1.,
        }
    }
}

impl DisplayScale {
    /// A correction never replaces the size itself.
    const RANGE: RangeInclusive<f32> = 0.25..=4.;

    /// Check the factors of all places.
    fn is_valid(self) -> bool {
        [self.held, self.dropped, self.resting]
            .iter()
            .all(|factor| Self::RANGE.contains(factor))
    }
}

/// The size of an item with its corrections.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ItemDisplay {
    size: Option<DisplaySize>,
    pub scale: DisplayScale,
}

impl ItemDisplay {
    /// The longest edge of everything that lies on a palm.
    pub const LONGEST: f32 = 0.45;
    /// The same for blocks, which are solid and look larger than anything else.
    pub const BLOCK: f32 = 0.3;
    /// The share of the size of its model that a tool keeps, so that a knife stays shorter
    /// than a pickaxe.
    pub const TOOL: f32 = 0.9;

    /// Accept only sizes that make sense, from the file of an item or of its block.
    pub(super) fn resolve(
        size: Option<DisplaySize>,
        scale: DisplayScale,
        file: &PackFile<'_>,
    ) -> Result<Self, ContentError> {
        if size.is_some_and(|size| !size.is_valid()) {
            let reason = "expected edges from 0.05 to 2";
            return Err(file.invalid("display_size", reason));
        }
        if !scale.is_valid() {
            let reason = "expected factors from 0.25 to 4";
            return Err(file.invalid("display_scale", reason));
        }
        Ok(Self { size, scale })
    }

    /// Tell how much each axis of a model shrinks or grows, before any correction.
    ///
    /// `native` holds the edges of the model in blocks. Without a size of its own the longest
    /// edge measures as much as `usual`, while tools have none and follow their model.
    pub(super) fn factors(self, native: Vec3, usual: Option<f32>) -> Vec3 {
        // A flat model has no depth that could grow.
        let native = native.max(Vec3::splat(f32::EPSILON));
        let longest = |edge: f32| Vec3::splat(edge / native.max_element());
        match self.size {
            Some(DisplaySize::Longest(edge)) => longest(edge),
            Some(DisplaySize::Edges(edges)) => Vec3::from(edges) / native,
            None => usual.map_or(Vec3::splat(Self::TOOL), longest),
        }
    }
}
