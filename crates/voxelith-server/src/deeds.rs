//! Watch what survival players achieve, and keep the only record of every first time.
use bevy::{
    ecs::{schedule::ScheduleConfigs, system::ScheduleSystem},
    prelude::*,
};
use bevy_replicon::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_climate::{Latitude, Season};
use voxelith_core::{
    BlockPos, BlockRegistry, ChunkPos, Content, Deeds, Feat, GameMode, ItemId,
    Night, Nutrition,
};
use voxelith_protocol::{PlayerPose, Progress};

use crate::{
    ChunkMap, PlayerInventory, PlayerVitals, Playlog, WorldClock,
    session::Session, world::Registry,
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
#[derive(Component, Debug, TypedBuilder)]
pub(crate) struct Record {
    #[builder(default)]
    pub(crate) deeds: Deeds,
    /// The hour in which the present life began.
    pub(crate) born: f64,
    /// The hour in which the winter began that the player is in or was in last.
    #[builder(default)]
    pub(crate) winter: Option<f64>,
    /// What this tick has added, until the player and the playlog have heard of it.
    #[builder(default)]
    pub(crate) fresh: Vec<First>,
}

impl ChunkMap {
    /// Look for a roof above a player by the rule that keeps the rain off fires.
    fn has_roof(&self, pose: &PlayerPose, blocks: &BlockRegistry) -> bool {
        let feet = BlockPos::from(pose.position);
        let layer = |chunk| Some(&self.0.get(&chunk)?.cells);
        // Right after arrival nobody knows yet what is above.
        ChunkPos::column_layers(feet.column())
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
    /// Install what the handbook and the notes on play make of a tick, in their order.
    pub(crate) fn tell() -> ScheduleConfigs<ScheduleSystem> {
        (
            Self::follow,
            Playlog::join,
            Playlog::turn_day,
            Playlog::listen,
            Playlog::watch,
            Self::publish,
        )
            .chain()
    }

    /// Take down a feat unless the player has done it before.
    pub(crate) fn accomplish(&mut self, feat: Feat) {
        if self.deeds.feats.insert(feat) {
            self.fresh.push(First::Feat(feat));
        }
    }

    /// Follow the winter around somebody alive. Only a life that is older than the whole
    /// winter has lasted through it.
    fn endure(&mut self, season: Season, began: f64) {
        if season == Season::Winter {
            self.winter = Some(began);
        } else if let Some(began) = self.winter.take()
            && season == Season::Spring
            && self.born <= began
        {
            self.accomplish(Feat::Winter);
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
        let time = clock.time();
        let calendar = clock.calendar();
        let north =
            |pose: &PlayerPose| Latitude::at(pose.position.z as i32).northern;
        let season = |pose: &PlayerPose| time.season(&calendar, north(pose));
        // Nobody notices whether a roof counts a minute sooner or later.
        let now = (time.total_hours * 60.).floor() as i64;
        let turned = *minute != now;
        let dark = turned && Night::contains(time.hour());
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
            if turned {
                // Whoever is dead now has a new life before anybody asks again.
                if state.vitals.dead.is_none() {
                    let passed = time.season_rel(&calendar, north(pose));
                    let passed = passed * calendar.hours_per_year();
                    record.endure(season(pose), time.total_hours - passed);
                }
                if state.vitals.nutrition.reached() >= Nutrition::BALANCED {
                    record.accomplish(Feat::Balance);
                }
            }
        }
        // The first seeds of a spring count only after the winter does.
        for report in reports.read() {
            if let Ok((_, pose, player, _, mut record)) =
                players.get_mut(report.player)
                && player.mode == GameMode::Survival
            {
                record.accomplish(report.feat);
                // Whoever has seeds left after a winter lives off the own fields.
                if report.feat == Feat::Sow
                    && season(pose) == Season::Spring
                    && record.deeds.feats.contains(&Feat::Winter)
                {
                    record.accomplish(Feat::Resow);
                }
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
