//! Tell the players what they hear, each of them only as far as it carries.
use std::sync::Arc;

use bevy::{ecs::system::SystemParam, math::DVec3, prelude::*};
use bevy_replicon::prelude::*;
use voxelith_core::{AnimalDef, Call};
use voxelith_protocol::{AnimalCall, Noise, PlayerPose, WorldNoise};

use crate::session::Session;

/// Everybody with ears, and the messages for them.
#[derive(SystemParam)]
pub(crate) struct Voices<'w, 's> {
    sessions: Query<'w, 's, (Entity, &'static Session)>,
    poses: Query<'w, 's, &'static PlayerPose>,
    calls: MessageWriter<'w, ToClients<AnimalCall>>,
    noises: MessageWriter<'w, ToClients<WorldNoise>>,
}

impl Voices<'_, '_> {
    /// List the clients whose players are near enough.
    fn listeners(&self, at: DVec3, reach: f64) -> Vec<SendTargets> {
        self.sessions
            .iter()
            .filter(|(_, session)| {
                self.poses.get(session.player).is_ok_and(|pose| {
                    pose.position.distance_squared(at) <= reach * reach
                })
            })
            .map(|(client, _)| SendTargets::Single(client.into()))
            .collect()
    }

    /// Let an animal make a sound, if its species has one for this.
    pub(super) fn call(&mut self, def: &AnimalDef, call: Call, at: DVec3) {
        if !def.sounds.contains_key(&call) {
            return;
        }
        for targets in self.listeners(at, call.reach()) {
            self.calls.write(ToClients {
                targets,
                message: AnimalCall {
                    species: Arc::clone(&def.code),
                    call,
                    position: at,
                },
            });
        }
    }

    /// Let something else make a sound.
    pub(crate) fn noise(&mut self, noise: Noise, position: DVec3) {
        for targets in self.listeners(position, Noise::REACH) {
            self.noises.write(ToClients {
                targets,
                message: WorldNoise { noise, position },
            });
        }
    }
}
