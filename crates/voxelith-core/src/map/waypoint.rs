//! The marks of a player on the map, with the only place that decides which are allowed.
use std::collections::BTreeMap;

use glam::{IVec2, IVec3};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use typed_builder::TypedBuilder;

use crate::{BlockPos, WorldBorder, content::Quotable};

/// The picture of a waypoint, which also names it as long as the player does not.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum WaypointIcon {
    Home,
    #[default]
    Camp,
    Cave,
    Ore,
    Prospect,
    Ruin,
    Trader,
    Danger,
}

impl WaypointIcon {
    /// Every icon in the order of the editor.
    pub const ALL: [Self; 8] = [
        Self::Home,
        Self::Camp,
        Self::Cave,
        Self::Ore,
        Self::Prospect,
        Self::Ruin,
        Self::Trader,
        Self::Danger,
    ];
}

/// What a player calls a waypoint. It may be empty.
///
/// Messages and saves are deserialized through the same check as typed text.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct WaypointName(String);

impl WaypointName {
    /// Unicode scalar values.
    pub const MAX_CHARS: usize = 32;

    /// Borrow the text to show it.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for WaypointName {
    type Error = WaypointError;

    /// Accept one short line.
    fn try_from(text: String) -> Result<Self, Self::Error> {
        if text.chars().count() > Self::MAX_CHARS {
            return Err(WaypointError::TooLong);
        }
        if text.chars().any(char::is_control) {
            return Err(WaypointError::Control);
        }
        Ok(Self(text))
    }
}

/// One mark on the map.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TypedBuilder)]
pub struct Waypoint {
    #[builder(default)]
    pub icon: WaypointIcon,
    #[builder(default)]
    pub name: WaypointName,
    /// The cell from west to east and from north to south.
    pub pos: IVec2,
    /// Whether the map shows the way there from anywhere.
    #[builder(default)]
    pub pinned: bool,
}

impl Waypoint {
    /// Check that players could get there.
    fn is_inside(&self, border: WorldBorder) -> bool {
        let IVec2 { x, y: z } = self.pos;
        border.contains_block(BlockPos(IVec3::new(x, 0, z)))
    }
}

/// Why a change of the waypoints is refused. The message never repeats a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum WaypointError {
    #[error(
        "the name of a waypoint has at most {} characters",
        WaypointName::MAX_CHARS
    )]
    TooLong,
    #[error("the name of a waypoint has no control characters")]
    Control,
    #[error("there is room for {} waypoints", Waypoints::MAX)]
    Full,
    #[error("the waypoint is outside of the world")]
    Outside,
    #[error("no such waypoint")]
    Unknown,
}

/// All marks of one player by a number that stays the same, in the order of their making.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waypoints(BTreeMap<u32, Waypoint>);

impl Quotable for Waypoints {
    /// Tell how much there is room for.
    fn rule(field: &str) -> Option<f64> {
        Some(match field {
            "most" => Self::MAX as f64,
            "chars" => WaypointName::MAX_CHARS as f64,
            _ => return None,
        })
    }
}

impl Waypoints {
    /// How many a player may have.
    pub const MAX: usize = 256;

    /// List all marks with their numbers.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = (u32, &Waypoint)> {
        self.0.iter().map(|(&id, point)| (id, point))
    }

    /// Tell whether there is no mark at all.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Add a mark behind all others.
    pub fn add(
        &mut self,
        point: Waypoint,
        border: WorldBorder,
    ) -> Result<(), WaypointError> {
        if self.0.len() >= Self::MAX {
            return Err(WaypointError::Full);
        }
        if !point.is_inside(border) {
            return Err(WaypointError::Outside);
        }
        // Only a damaged file can hold the last number of all.
        let next = self
            .0
            .last_key_value()
            .map_or(Some(0), |(&id, _)| id.checked_add(1));
        self.0.insert(next.ok_or(WaypointError::Full)?, point);
        Ok(())
    }

    /// Exchange one mark for another version of it.
    pub fn change(
        &mut self,
        id: u32,
        point: Waypoint,
        border: WorldBorder,
    ) -> Result<(), WaypointError> {
        if !point.is_inside(border) {
            return Err(WaypointError::Outside);
        }
        *self.0.get_mut(&id).ok_or(WaypointError::Unknown)? = point;
        Ok(())
    }

    /// Take one mark off the map.
    pub fn remove(&mut self, id: u32) -> Result<(), WaypointError> {
        self.0.remove(&id).map(drop).ok_or(WaypointError::Unknown)
    }

    /// Check what comes from a file. Reading it has checked the names already.
    pub fn is_valid(&self, border: WorldBorder) -> bool {
        self.0.len() <= Self::MAX
            && self.0.values().all(|point| point.is_inside(border))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Letters count, not bytes, and nothing but plain text gets through, from a file as well.
    #[test]
    fn names_are_short_and_plain() {
        let name = |text: &str| WaypointName::try_from(text.to_owned());
        name("").unwrap();
        name(&"矿".repeat(32)).unwrap();
        assert_eq!(name(&"矿".repeat(33)), Err(WaypointError::TooLong));
        for text in ["a\nb", "\t", "\u{7f}", "\u{0}"] {
            assert_eq!(name(text), Err(WaypointError::Control), "{text:?}");
        }
        serde_json::from_str::<WaypointName>(r#""a\nb""#).unwrap_err();
    }

    /// The numbers stay with their marks, and every limit holds.
    #[test]
    fn marks_keep_their_numbers_and_limits() {
        let border = WorldBorder(100);
        let at = |x| Waypoint::builder().pos(IVec2::new(x, -100)).build();
        let mut points = Waypoints::default();
        for x in 0..3 {
            points.add(at(x), border).unwrap();
        }
        points.remove(1).unwrap();
        assert_eq!(points.remove(1), Err(WaypointError::Unknown));
        assert_eq!(
            points.change(1, at(0), border),
            Err(WaypointError::Unknown)
        );
        points.change(2, at(9), border).unwrap();
        points.add(at(4), border).unwrap();
        let ids: Vec<_> =
            points.iter().map(|(id, point)| (id, point.pos.x)).collect();
        assert_eq!(ids, [(0, 0), (2, 9), (3, 4)]);
        for x in [100, -101, i32::MIN, i32::MAX] {
            assert_eq!(points.add(at(x), border), Err(WaypointError::Outside));
            let changed = points.change(0, at(x), border);
            assert_eq!(changed, Err(WaypointError::Outside));
        }
        while points.0.len() < Waypoints::MAX {
            points.add(at(0), border).unwrap();
        }
        assert_eq!(points.add(at(0), border), Err(WaypointError::Full));
        assert!(points.is_valid(border));
        assert!(!points.is_valid(WorldBorder(50)));
        points.0.insert(u32::MAX, at(0));
        assert!(!points.is_valid(border));
        points.0.clear();
        points.0.insert(u32::MAX, at(0));
        assert_eq!(points.add(at(0), border), Err(WaypointError::Full));
    }
}
