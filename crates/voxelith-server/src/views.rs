//! What each client gets to hear of. Terrain has rules of its own, see [`Interest`](crate::Interest).
use bevy::{math::DVec3, prelude::*};
use bevy_replicon::shared::replication::visibility::VisibilityFilter;
use voxelith_core::{BlockPos, ColumnPos};
use voxelith_protocol::{AnimalPose, ItemPosition, PlayerPose};

use crate::session::Session;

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

/// What has moved, and where it was before.
type Moved<'a, T> = (Entity, &'a T, Option<&'a Locale>);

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
        clients: Query<'_, '_, (Entity, &Session, Option<&Vantage>)>,
        players: Query<'_, '_, Moved<'_, PlayerPose>>,
        items: Query<'_, '_, Moved<'_, ItemPosition>, Changed<ItemPosition>>,
    ) {
        for (client, session, before) in &clients {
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
        }
        for (item, position, old) in &items {
            let new = Self::of(position.0);
            if old != Some(&new) {
                commands.entity(item).insert(new);
            }
        }
    }
}
