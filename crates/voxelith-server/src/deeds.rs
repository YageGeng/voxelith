//! Watch what survival players achieve, and keep the only record of every first time.
use bevy::{math::Vec3Swizzles, prelude::*};
use bevy_replicon::prelude::*;
use voxelith_core::{
    BlockPos, BlockRegistry, ChunkPos, Content, Deeds, Feat, GameMode, ItemId,
    Night,
};
use voxelith_protocol::{PlayerPose, Progress};

use crate::{
    ChunkMap, PlayerInventory, PlayerVitals, WorldClock, session::Session,
    world::Registry,
};

/// A player did something that the handbook may ask for, first time or not.
///
/// The system that did it only reports it here. The record sorts out what is new.
#[derive(Message)]
pub(crate) struct Did {
    pub player: Entity,
    pub feat: Feat,
}

/// Something that a player did or got for the first time ever.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum First {
    Item(ItemId),
    Feat(Feat),
}

/// The deeds of one player, which are saved together with the inventory.
#[derive(Component, Debug)]
pub(crate) struct Record {
    pub(crate) deeds: Deeds,
    /// What this tick has added, until the player and the playlog have heard of it.
    pub(crate) fresh: Vec<First>,
}

impl From<Deeds> for Record {
    /// Continue with the deeds of earlier sessions.
    fn from(deeds: Deeds) -> Self {
        Self {
            deeds,
            fresh: Vec::new(),
        }
    }
}

impl ChunkMap {
    /// Look for a roof above a player by the rule that keeps the rain off fires.
    fn has_roof(&self, pose: &PlayerPose, blocks: &BlockRegistry) -> bool {
        let feet = BlockPos(pose.position.floor().as_ivec3());
        let layer = |chunk| Some(&self.0.get(&chunk)?.cells);
        // Right after arrival nobody knows yet what is above.
        ChunkPos::column_layers(feet.chunk().0.xz())
            .all(|chunk| layer(chunk).is_some())
            && blocks.is_sheltered(feet, layer)
    }
}

/// Everything that tells what a player is doing.
type Watched<'a> = (
    Entity,
    &'a PlayerPose,
    &'a PlayerInventory,
    &'a PlayerVitals,
    &'a mut Record,
);

impl Record {
    /// Take down a feat unless the player has done it before.
    fn accomplish(&mut self, feat: Feat) {
        if self.deeds.feats.insert(feat) {
            self.fresh.push(First::Feat(feat));
        }
    }

    /// Take down every kind of item that a survival player has not had before.
    pub(crate) fn discover(
        &mut self,
        player: &PlayerInventory,
        content: &Content,
    ) {
        if player.mode != GameMode::Survival {
            return;
        }
        for stack in player.inventory.stacks() {
            if let Some(def) = content.items.def(stack.item)
                && !self.deeds.items.contains(&def.code)
            {
                self.deeds.items.insert(def.code.clone());
                self.fresh.push(First::Item(stack.item));
            }
        }
    }

    /// Follow all survival players at the end of a tick.
    pub(crate) fn follow(
        mut reports: MessageReader<'_, '_, Did>,
        (clock, chunks, registry): (
            Res<'_, WorldClock>,
            Res<'_, ChunkMap>,
            Res<'_, Registry>,
        ),
        mut minute: Local<'_, i64>,
        mut players: Query<'_, '_, Watched<'_>>,
    ) {
        for report in reports.read() {
            if let Ok((_, _, player, _, mut record)) =
                players.get_mut(report.player)
                && player.mode == GameMode::Survival
            {
                record.accomplish(report.feat);
            }
        }
        // Nobody notices whether a roof counts a minute sooner or later.
        let time = clock.time();
        let now = (time.total_hours * 60.).floor() as i64;
        let dark = *minute != now && Night::contains(time.hour());
        *minute = now;
        for (_, pose, player, state, mut record) in &mut players {
            if player.mode != GameMode::Survival {
                continue;
            }
            // Every change of the inventory goes out in the same tick, and only then.
            if player.has_news() {
                record.discover(player, &registry.0);
            }
            if dark
                && state.vitals.dead.is_none()
                && !record.deeds.feats.contains(&Feat::Roof)
                && chunks.has_roof(pose, &registry.0.blocks)
            {
                record.accomplish(Feat::Roof);
            }
        }
    }

    /// Tell each player about a new deed, and about all of them on arrival.
    ///
    /// The list for the playlog starts over after that.
    pub(crate) fn publish(
        sessions: Query<'_, '_, (Entity, &Session)>,
        mut players: Query<'_, '_, &mut Self>,
        mut news: MessageWriter<'_, ToClients<Progress>>,
    ) {
        for (client, session) in &sessions {
            let Ok(mut record) = players.get_mut(session.player) else {
                continue;
            };
            if record.is_added() || !record.fresh.is_empty() {
                tracing::debug!(
                    "player {} did something new: {:?}",
                    session.player,
                    record.fresh
                );
                news.write(ToClients {
                    targets: SendTargets::Single(client.into()),
                    message: Progress(record.deeds.clone()),
                });
                record.fresh.clear();
            }
        }
    }
}
