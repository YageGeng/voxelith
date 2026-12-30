//! What each client gets to hear of. Terrain has rules of its own, see [`Interest`](crate::Interest).
use bevy::{math::DVec3, prelude::*};
use bevy_replicon::shared::replication::visibility::VisibilityFilter;
use voxelith_core::{BlockPos, ColumnPos};
use voxelith_protocol::{AnimalPose, ItemPosition, PlayerPose};

use crate::{Interest, session::Session};

/// The column of something that moves around or burns. Each client hears only of what is
/// near its own player.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
#[component(immutable)]
pub(crate) struct Locale(ColumnPos);

/// The column that a client watches from.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
#[component(immutable)]
pub(crate) struct Vantage(ColumnPos);

impl VisibilityFilter for Locale {
    type ClientComponent = Vantage;
    type Scope = Entity;

    /// Whatever is farther away than any herd stays awake is nobody's business.
    fn is_visible(&self, _client: Entity, from: Option<&Vantage>) -> bool {
        from.is_some_and(|from| {
            from.0.chebyshev_distance(self.0) <= Self::REACH
        })
    }
}

/// The column of something that belongs to the land, such as a shaft. Each client hears of it
/// for as long as its view reaches there.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
#[component(immutable)]
pub(crate) struct Landmark(pub(crate) ColumnPos);

/// The land that a client sees: its middle, and how many columns that is on each side.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
#[component(immutable)]
pub(crate) struct Horizon(ColumnPos, u32);

impl VisibilityFilter for Landmark {
    type ClientComponent = Horizon;
    type Scope = Entity;

    /// Terrain keeps one more ring for a while, where nobody misses what turns.
    fn is_visible(&self, _client: Entity, view: Option<&Horizon>) -> bool {
        view.is_some_and(|&Horizon(middle, radius)| {
            middle.chebyshev_distance(self.0) <= radius
        })
    }
}

/// What has moved, and where it was before.
type Moved<'a, T> = (Entity, &'a T, Option<&'a Locale>);

/// A client with the view that it has asked for, and what it has heard of so far.
type Watcher<'a> = (
    Entity,
    &'a Session,
    &'a Interest,
    Option<&'a Vantage>,
    Option<&'a Horizon>,
);

impl Locale {
    /// So many columns away from a player things are still sent.
    pub(crate) const REACH: u32 = AnimalPose::COLUMNS;

    /// Find the column of a place.
    pub(crate) fn of(at: DVec3) -> Self {
        Self(BlockPos::from(at).column())
    }

    /// Follow the players and the dropped items once per tick, right before anything is
    /// sent. Animals, fish and fires look after themselves.
    ///
    /// A player and the view of the own client change here together, so nobody ever loses
    /// sight of the own body.
    pub(crate) fn follow(
        mut commands: Commands<'_, '_>,
        clients: Query<'_, '_, Watcher<'_>>,
        players: Query<'_, '_, Moved<'_, PlayerPose>>,
        items: Query<'_, '_, Moved<'_, ItemPosition>, Changed<ItemPosition>>,
    ) {
        for (client, session, interest, before, seen) in &clients {
            let Ok((player, pose, old)) = players.get(session.player) else {
                continue;
            };
            let new = Self::of(pose.position);
            if old != Some(&new) {
                commands.entity(player).insert(new);
            }
            let vantage = Vantage(new.0);
            if before != Some(&vantage) {
                commands.entity(client).insert(vantage);
            }
            let horizon = Horizon(new.0, interest.radius());
            if seen != Some(&horizon) {
                commands.entity(client).insert(horizon);
            }
        }
        for (item, position, old) in &items {
            let new = Self::of(position.0);
            if old != Some(&new) {
                commands.entity(item).insert(new);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A mill is as visible as the land that it stands on, however far a client looks.
    #[test]
    fn landmarks_go_as_far_as_the_view() {
        let far = Landmark(ColumnPos::new(12, -3));
        let view = |radius| Horizon(ColumnPos::new(0, 0), radius);
        let seen = |view: Option<Horizon>| {
            far.is_visible(Entity::PLACEHOLDER, view.as_ref())
        };
        assert!(seen(Some(view(12))));
        assert!(!seen(Some(view(11))) && !seen(None));
    }
}
