//! What players hear about their own actions, and what the handbook learns from them.
use bevy::{ecs::system::SystemParam, prelude::*};
use voxelith_core::{BlockPos, Feat, ItemStack};
use voxelith_protocol::PlayerPose;

use crate::{
    DropSpawn,
    deeds::Did,
    playlog::{News, Note},
};

/// Why the rules refuse an action. The reasons that other code acts on, or that many places
/// give, have names; the rest are plain texts for the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Why {
    /// The land belongs to somebody else, which the player hears about.
    Claimed,
    /// Somebody stands where something would come about, which the client hears about.
    Crowded,
    /// A new block would squash a player.
    Overlap,
    /// The chunk is not loaded.
    NotLoaded,
    /// The hand holds nothing that this block does anything with.
    Idle,
    /// Both arms carry an animal.
    Laden,
    /// The sight is no number.
    Blind,
    Rule(&'static str),
}

impl Why {
    /// The text that the log and the playlog show.
    pub(crate) fn text(self) -> &'static str {
        match self {
            Self::Claimed => "this land belongs to somebody",
            Self::Crowded => "somebody is in the way",
            Self::Overlap => "player overlap",
            Self::NotLoaded => "chunk not loaded",
            Self::Idle => "nothing to do with this in the hand",
            Self::Laden => "both arms carry an animal",
            Self::Blind => "no direction",
            Self::Rule(text) => text,
        }
    }
}

impl std::fmt::Display for Why {
    /// Write the text of the reason.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.text())
    }
}

impl From<&'static str> for Why {
    /// Any other rule, such as the key of a reason from the core rules.
    fn from(text: &'static str) -> Self {
        Self::Rule(text)
    }
}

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
        reason: impl Into<Why>,
    ) {
        let reason = reason.into();
        let place = pos.map(|pos| format!(" at {pos:?}")).unwrap_or_default();
        tracing::debug!(
            "rejected {action}{place} of player {player}: {reason}"
        );
        self.note(player, News::Refused(action, reason));
    }

    /// Drop what a player had no room for. It counts once, however long it lies there.
    pub(crate) fn overflow(
        &mut self,
        drops: &mut MessageWriter<'_, DropSpawn>,
        player: Entity,
        mut drop: DropSpawn,
    ) {
        tracing::debug!("{player} had no room for {:?}", drop.stack);
        drop.overflow = true;
        drops.write(drop);
        self.note(player, News::Full);
    }

    /// Drop at the feet of a player every stack that found no room in the bags.
    pub(crate) fn no_room(
        &mut self,
        drops: &mut MessageWriter<'_, DropSpawn>,
        player: Entity,
        pose: &PlayerPose,
        rest: impl IntoIterator<Item = ItemStack>,
    ) {
        for stack in rest {
            self.overflow(drops, player, DropSpawn::at_feet(pose, stack));
        }
    }
}
