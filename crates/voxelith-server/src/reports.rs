//! What players hear about their own actions, and what the handbook learns from them.
use bevy::{ecs::system::SystemParam, prelude::*};
use voxelith_core::{BlockPos, Feat};

use crate::{
    DropSpawn,
    deeds::Did,
    playlog::{News, Note},
};

/// The one way to tell about an action, whether or not it has changed any terrain.
#[derive(SystemParam)]
pub(crate) struct Reports<'w> {
    notes: MessageWriter<'w, Note>,
    deeds: MessageWriter<'w, Did>,
}

impl Reports<'_> {
    /// Tell the playlog about something that only the caller sees.
    pub(crate) fn note(&mut self, player: Entity, news: News) {
        self.notes.write(Note { player, news });
    }

    /// Report something that the handbook may ask for.
    pub(crate) fn did(&mut self, player: Entity, feat: Feat) {
        self.deeds.write(Did { player, feat });
    }

    /// Report an action that the rules forbid. Only the log tells the place.
    pub(crate) fn refuse(
        &mut self,
        player: Entity,
        action: &'static str,
        pos: Option<BlockPos>,
        reason: &'static str,
    ) {
        let place = pos.map(|pos| format!(" at {pos:?}")).unwrap_or_default();
        tracing::debug!(
            "rejected {action}{place} of player {player}: {reason}"
        );
        self.note(player, News::Refused(action, reason));
    }

    /// Drop what a player had no room for, see [`DropSpawn::overflow`].
    pub(crate) fn overflow(
        &mut self,
        drops: &mut MessageWriter<'_, DropSpawn>,
        player: Entity,
        drop: DropSpawn,
    ) {
        drop.overflow(player, drops, &mut self.notes);
    }
}

impl DropSpawn {
    /// Drop what a player had no room for. It counts once, however long it lies there.
    pub(crate) fn overflow(
        mut self,
        player: Entity,
        drops: &mut MessageWriter<'_, Self>,
        notes: &mut MessageWriter<'_, Note>,
    ) {
        tracing::debug!("{player} had no room for {:?}", self.stack);
        self.overflow = true;
        drops.write(self);
        notes.write(Note {
            player,
            news: News::Full,
        });
    }
}
