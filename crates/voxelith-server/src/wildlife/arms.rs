//! Carry a small animal, which takes both arms and gets away after a while.
use std::time::Duration;

use bevy::{
    ecs::system::SystemParam, platform::collections::HashSet, prelude::*,
};
use bevy_replicon::prelude::*;
use serde::{Deserialize, Serialize};
use voxelith_core::{
    AnimalId, BlockPos, Call, Content, Individual, Plight, Ray, ShapeBox,
    WORLD_HEIGHT, WeaponDef,
};
use voxelith_protocol::{AnimalLook, Carrying, PlayerPose, SetDown};

use super::{Animal, Chore, Land, Threat, Voices, Wildlife};
use crate::{
    ChunkMap, PlayerVitals, WorldClock, movement::Movement, session::Session,
    world::Registry,
};

/// The animal that a player holds. It is in no herd, and it is saved with the player.
#[derive(Component, Clone, Copy)]
pub(crate) struct Arms {
    species: AnimalId,
    own: Individual,
    /// When it breaks free.
    until: Duration,
}

/// An animal in the arms of a saved player. The code replaces the ID of the session.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Carried {
    pub species: String,
    pub own: Individual,
}

/// An animal that has left the arms of a player and belongs to the land again.
#[derive(Clone, Copy, Debug)]
pub(super) struct Stray {
    pub(super) species: AnimalId,
    pub(super) own: Individual,
    /// Whom it runs away from, if it can.
    pub(super) from: Option<Threat>,
}

/// Everything that it takes to put an animal down.
#[derive(SystemParam)]
pub(crate) struct Letting<'w, 's> {
    commands: Commands<'w, 's>,
    wildlife: ResMut<'w, Wildlife>,
    clock: Res<'w, WorldClock>,
    registry: Res<'w, Registry>,
    chunks: Res<'w, ChunkMap>,
    voices: Voices<'w, 's>,
}

impl Letting<'_, '_> {
    /// Hand the animal over to the land in this very tick, and tell whether that worked.
    /// Where the land is not in memory, the player goes on holding it.
    fn go(&mut self, holder: Entity, arms: &Arms, pose: &PlayerPose) -> bool {
        let mut own = arms.own;
        if matches!(own.plight, Plight::Free) {
            own.pos = pose.position;
            // Players fly higher than anything that a column can store.
            own.pos.y = own.pos.y.clamp(0., f64::from(WORLD_HEIGHT - 1));
            own.yaw = pose.yaw;
        }
        let stray = Stray {
            species: arms.species,
            own,
            from: Some(Threat {
                who: holder,
                at: own.pos,
            }),
        };
        let land = Land {
            content: &self.registry.0,
            chunks: &self.chunks,
            clock: &self.clock,
        };
        if !self.wildlife.adopt(stray, land) {
            return false;
        }
        tracing::debug!("{holder} put an animal down: {:?}", own.plight);
        if matches!(own.plight, Plight::Free)
            && let Some(def) = self.registry.0.animals.def(arms.species)
        {
            self.voices.call(def, Call::Alarm, own.pos);
        }
        self.commands.entity(holder).remove::<(Arms, Carrying)>();
        true
    }
}

impl Arms {
    /// Put animals down for those who ask.
    pub(crate) fn receive(
        mut letting: Letting<'_, '_>,
        world: Movement<'_>,
        sessions: Query<'_, '_, &Session>,
        holders: Query<'_, '_, (&PlayerPose, &Self, &PlayerVitals)>,
        mut requests: MessageReader<'_, '_, FromClient<SetDown>>,
    ) {
        let player = |id: ClientId| {
            let ClientId::Client(client) = id else {
                return None;
            };
            Some(sessions.get(client).ok()?.player)
        };
        // A second request in this tick would put the same animal down again.
        let mut done = HashSet::new();
        for request in requests.read() {
            let Some(id) = player(request.client_id) else {
                continue;
            };
            let Ok((pose, arms, state)) = holders.get(id) else {
                tracing::debug!("rejected set down of {id}: empty arms");
                continue;
            };
            // It gets away in this very tick, and nobody chooses a trap for it any more.
            if state.vitals.dead.is_some()
                || arms.until <= letting.clock.elapsed
            {
                tracing::debug!("rejected set down of {id}: too late");
                continue;
            }
            // Only the place comes from the server. Moves travel on another channel, so a
            // turn right before the click can still be on its way.
            let SetDown { yaw, pitch } = request.message;
            let mut pose = *pose;
            (pose.yaw, pose.pitch) = (yaw, pitch);
            if !pose.is_finite() {
                tracing::warn!("rejected set down of {id}: no direction");
                continue;
            }
            if !done.insert(id) {
                continue;
            }
            let sight = Ray {
                max_dist: WeaponDef::REACH,
                ..pose.ray(pose.look())
            };
            // The ray skips a wall around its own origin, so the first cell needs a look.
            let eye = BlockPos(sight.origin.floor().as_ivec3());
            let mut hit = sight.cast(|pos, out| {
                if world.cell(pos).is_none() {
                    // Nobody can tell what is there.
                    out.push(ShapeBox::FULL.to_aabb(pos));
                    return pos;
                }
                world.selection_boxes(pos, out)
            });
            if world.cell(eye).is_none() {
                tracing::debug!("{id} sees no trap: chunk not loaded");
                hit = None;
            }
            let traps = &world.content().traps;
            let trap = hit.and_then(|hit| {
                let block = world.cell(hit.pos)?.block;
                let trap = traps.of(block)?;
                (trap.empty == block).then_some((hit.pos, trap.hours))
            });
            let mut arms = *arms;
            let free = |at| !letting.wildlife.chores.contains(&Chore::Shut(at));
            let trap = trap.filter(|&(at, _)| free(at));
            if let Some((at, hours)) = trap {
                arms.own.pos = Animal::caught_at(at);
                arms.own.plight = Plight::Trapped {
                    trap: at,
                    until: letting.clock.time().total_hours + hours,
                };
            }
            if !letting.go(id, &arms, &pose) {
                tracing::debug!("{id} holds on: no land there");
            } else if let Some((at, _)) = trap {
                letting.wildlife.chores.push(Chore::Shut(at));
            }
        }
    }

    /// Count down until the animal gets away. The dead let go of it at once.
    ///
    /// This runs after the last damage of a tick and before anybody comes back to life, so
    /// the animal stays where its holder has died.
    pub(crate) fn struggle(
        mut letting: Letting<'_, '_>,
        mut holders: Query<
            '_,
            '_,
            (Entity, &PlayerPose, &Self, &mut Carrying, &PlayerVitals),
        >,
    ) {
        for (id, pose, arms, mut carrying, state) in &mut holders {
            let left = arms.until.saturating_sub(letting.clock.elapsed);
            if (left.is_zero() || state.vitals.dead.is_some())
                && letting.go(id, arms, pose)
            {
                continue;
            }
            let seconds = left.as_secs() as u16 + 1;
            if carrying.seconds != seconds {
                carrying.seconds = seconds;
            }
        }
    }

    /// Put an animal into the arms of a player until some moment.
    pub(super) fn hold(
        species: AnimalId,
        own: Individual,
        content: &Content,
        (hour, until): (f64, Duration),
    ) -> Option<(Self, Carrying)> {
        let def = content.animals.def(species)?;
        let mut own = own;
        own.plight = Plight::Free;
        // The pack can have changed since the last save.
        own.health = own.health.min(def.health);
        let carrying = Carrying {
            look: AnimalLook {
                species: def.code.clone(),
                sex: own.sex,
                grown: own.is_grown(def, hour),
            },
            seconds: 1,
        };
        let arms = Self {
            species,
            own,
            until,
        };
        Some((arms, carrying))
    }

    /// Give a player back what was in the arms at the last save. Time is up, so the animal
    /// gets out as soon as the land around the player is there.
    pub(crate) fn resume(
        carried: Carried,
        content: &Content,
        hour: f64,
    ) -> Option<(Self, Carrying)> {
        let Carried { species, own } = carried;
        let Some(id) = content.animals.id(&species) else {
            tracing::warn!("a carried animal of unknown {species} is gone");
            return None;
        };
        let def = content.animals.def(id)?;
        if def.carried_seconds.is_none() && def.husbandry.is_none() {
            tracing::warn!("nobody can carry a {species}, so it is gone");
            return None;
        }
        Self::hold(id, own, content, (hour, Duration::ZERO))
    }

    /// Freeze the animal for the file of its holder.
    pub(crate) fn to_saved(self, content: &Content) -> Option<Carried> {
        let def = content.animals.def(self.species)?;
        Some(Carried {
            species: def.code.clone(),
            own: self.own,
        })
    }
}
