use bevy::{ecs::system::SystemParam, math::DVec3, prelude::*};
use bevy_replicon::prelude::*;
use voxelith_core::{BlockId, WorldBorder};
use voxelith_protocol::{BlockChanged, EditAction, EditBlock, PlayerPose};

use crate::{
    ChunkMap, WorldSave, session::Session, streaming::Interest, world::Registry,
};

#[derive(SystemParam)]
pub(crate) struct Edits<'w, 's> {
    save: Res<'w, WorldSave>,
    chunks: ResMut<'w, ChunkMap>,
    registry: Res<'w, Registry>,
    players: Query<'w, 's, &'static PlayerPose>,
}

impl Edits<'_, '_> {
    const REACH: f64 = 8.;

    /// Validate in protocol order and mutate only after all checks succeed.
    fn apply(
        &mut self,
        player: Entity,
        edit: EditBlock,
    ) -> Result<BlockChanged, &'static str> {
        let EditBlock { pos, action } = edit;
        let chunk = self
            .chunks
            .0
            .get_mut(&pos.chunk())
            .ok_or("chunk not loaded")?;
        // A clipped edge chunk contains air that must remain outside play.
        if !pos.in_world()
            || !WorldBorder(self.save.border()).contains_block(pos)
        {
            return Err("outside world");
        }
        let Ok(pose) = self.players.get(player) else {
            return Err("player missing");
        };
        // Convert directly to f64 to retain the half-block centre at long range.
        let eye = pose.eye();
        let center = pos.0.as_dvec3() + DVec3::splat(0.5);
        if eye.distance_squared(center) > Self::REACH.powi(2) {
            return Err("out of reach");
        }
        let current = chunk.get(pos.local());
        // Static water may be displaced by placement but cannot be mined into air.
        let fluid = self.registry.0.def(current).is_some_and(|def| def.fluid);
        let block = match action {
            EditAction::Break if current == BlockId::AIR => {
                return Err("breaking air");
            },
            EditAction::Break if fluid => return Err("breaking fluid"),
            EditAction::Break => BlockId::AIR,
            EditAction::Place(block) => {
                if current != BlockId::AIR && !fluid {
                    return Err("occupied cell");
                }
                if block == BlockId::AIR || self.registry.0.def(block).is_none()
                {
                    return Err("invalid block");
                }
                // Reuse the same half-open voxel overlap test as movement.
                if self.players.iter().any(|pose| {
                    PlayerPose::bounds_at(pose.position)
                        .intersects(|cell| cell == pos)
                }) {
                    return Err("player overlap");
                }
                block
            },
        };
        chunk.set_edited(pos.local(), block);
        Ok(BlockChanged { pos, block })
    }

    /// Send deltas only to peers that already have the corresponding snapshot.
    pub fn receive(
        mut edits: Edits<'_, '_>,
        clients: Query<'_, '_, (Entity, &Session, &Interest)>,
        mut requests: MessageReader<'_, '_, FromClient<EditBlock>>,
        mut changes: MessageWriter<'_, ToClients<BlockChanged>>,
    ) {
        for request in requests.read() {
            let ClientId::Client(client) = request.client_id else {
                continue;
            };
            let Ok((_, session, _)) = clients.get(client) else {
                tracing::debug!(
                    "rejected edit from client {client} without a session"
                );
                continue;
            };
            match edits.apply(session.player, request.message) {
                Ok(message) => {
                    for (peer, _, interest) in &clients {
                        if interest.sent.contains(&message.pos.chunk()) {
                            changes.write(ToClients {
                                targets: SendTargets::Single(peer.into()),
                                message,
                            });
                        }
                    }
                },
                Err(reason) => tracing::debug!(
                    "rejected edit at {:?} from client {client}: {reason}",
                    request.pos
                ),
            }
        }
    }
}
