//! What comes out of a block.
use std::ops::RangeInclusive;

use serde::Deserialize;
use typed_builder::TypedBuilder;

use super::{ItemId, ToolKind};

/// One line of a drop table, rolled independently of the others.
#[derive(Debug, Clone, PartialEq, TypedBuilder)]
pub struct DropEntry {
    pub item: ItemId,
    pub count: RangeInclusive<u16>,
    pub chance: f32,
    /// Only mining with this kind of tool yields the item.
    #[builder(default)]
    pub tool: Option<ToolKind>,
    /// Mining with this kind of tool yields other things instead.
    #[builder(default)]
    pub unless: Option<ToolKind>,
    /// The seed that a harvest gives back, however rich the soil is.
    #[builder(default)]
    pub seed: bool,
}

impl DropEntry {
    /// Check whether a block that was mined with this tool yields the item at all.
    pub fn applies(&self, tool: Option<ToolKind>) -> bool {
        let used = |wanted| tool.is_some_and(|tool| tool.serves_as(wanted));
        self.tool.is_none_or(used) && !self.unless.is_some_and(used)
    }

    /// Drop exactly one item every time.
    pub fn one(item: ItemId) -> Self {
        Self::builder().item(item).count(1..=1).chance(1.).build()
    }
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::content) struct DropFile {
    pub(in crate::content) item: String,
    pub(in crate::content) count: [u16; 2],
    pub(in crate::content) chance: f32,
    pub(in crate::content) tool: Option<ToolKind>,
    pub(in crate::content) unless: Option<ToolKind>,
    #[serde(default)]
    pub(in crate::content) seed: bool,
}
