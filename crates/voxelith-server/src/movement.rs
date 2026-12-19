use std::time::Duration;

use bevy::{ecs::system::SystemParam, prelude::*};
use bevy_replicon::prelude::*;
use voxelith_protocol::{Correction, PlayerMove, PlayerPose};

use crate::{ChunkMap, session::Session, world::Registry};

#[derive(SystemParam)]
pub(crate) struct Movement<'w> {
    chunks: Res<'w, ChunkMap>,
    registry: Res<'w, Registry>,
}

impl Movement<'_> {
    /// Check the endpoint against the authoritative world and the elapsed budget.
    fn valid(
        &self,
        previous: Vec3,
        movement: &PlayerMove,
        elapsed: Duration,
    ) -> bool {
        let delta = movement.position - previous;
        let limit = 20. * elapsed.as_secs_f32() + 1.;
        // Reject non-finite input before converting any coordinates to cells.
        if !movement.position.is_finite()
            || !movement.yaw.is_finite()
            || !movement.pitch.is_finite()
            || delta.xz().length() > limit
            || delta.y > limit
        {
            return false;
        }
        !PlayerPose::bounds_at(movement.position).intersects_solid(|pos| {
            // Trusted co-op permits movement until the actual chunk arrives.
            // Generated terrain could contradict an excavation saved on disk.
            self.chunks
                .0
                .get(&pos.chunk())
                .and_then(|chunk| self.registry.0.def(chunk.get(pos.local())))
                .is_some_and(|def| def.solid)
        })
    }

    /// Charge every received move, including rejected and same-tick samples.
    pub fn receive(
        world: Movement<'_>,
        time: Res<'_, Time<Fixed>>,
        mut sessions: Query<'_, '_, &mut Session>,
        mut players: Query<'_, '_, &mut PlayerPose>,
        mut moves: MessageReader<'_, '_, FromClient<PlayerMove>>,
        mut corrections: MessageWriter<'_, ToClients<Correction>>,
    ) {
        let now = time.elapsed();
        for movement in moves.read() {
            let ClientId::Client(client) = movement.client_id else {
                continue;
            };
            let Ok(mut session) = sessions.get_mut(client) else {
                continue;
            };
            let Ok(mut pose) = players.get_mut(session.player) else {
                continue;
            };
            let last = session.last_move.replace(now).unwrap_or(now);
            let elapsed = now.saturating_sub(last).max(time.timestep());
            if world.valid(pose.position, movement, elapsed) {
                *pose = PlayerPose {
                    position: movement.position,
                    yaw: movement.yaw,
                    pitch: movement.pitch,
                };
            } else {
                corrections.write(ToClients {
                    targets: SendTargets::Single(movement.client_id),
                    message: Correction {
                        position: pose.position,
                    },
                });
            }
        }
    }
}
