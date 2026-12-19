use bevy::{ecs::system::SystemParam, prelude::*};
use bevy_replicon::prelude::*;
use voxelith_core::{BlockId, WorldBorder};
use voxelith_protocol::{BlockChanged, EditAction, EditBlock, PlayerPose};

use crate::{
    ChunkMap, WorldSave, session::Session, streaming::Interest, world::Registry,
};

#[derive(SystemParam)]
pub(crate) struct Edits<'w, 's> {
    // Removal offsets use the last published potential, never an unfinished job.
    environment: ResMut<'w, crate::environment::Environment>,
    // A removal belongs to the edit year even when overlay work is queued.
    clock: Res<'w, crate::WorldClock>,
    save: Res<'w, WorldSave>,
    chunks: ResMut<'w, ChunkMap>,
    registry: Res<'w, Registry>,
    players: Query<'w, 's, &'static PlayerPose>,
}

impl Edits<'_, '_> {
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
        if !pose.can_reach(pos) {
            return Err("out of reach");
        }
        let current = chunk.get(pos.local());
        // Static water may be displaced by placement but cannot be mined into air.
        let definition = self.registry.0.def(current);
        let fluid = definition.is_some_and(|def| def.fluid);
        let block = match action {
            EditAction::Break if current == BlockId::AIR => {
                return Err("breaking air");
            },
            EditAction::Break if fluid => return Err("breaking fluid"),
            EditAction::Break => {
                let year = self.clock.time().date(&self.clock.calendar()).year;
                self.environment.break_block(pos, chunk, current, year)
            },
            EditAction::Place(block) => {
                // Snow layers can be displaced even when their shape fills a cell.
                if current != BlockId::AIR
                    && !fluid
                    && !definition.is_some_and(|def| def.replaceable)
                {
                    return Err("occupied cell");
                }
                if block == BlockId::AIR || self.registry.0.def(block).is_none()
                {
                    return Err("invalid block");
                }
                // Test only the proposed geometry so feet may touch a slab top.
                if self.players.iter().any(|pose| {
                    PlayerPose::bounds_at(pose.position).intersects(
                        |cell, out| {
                            if cell == pos {
                                self.registry
                                    .0
                                    .collision_boxes(block, pos, out);
                            }
                        },
                    )
                }) {
                    return Err("player overlap");
                }
                block
            },
        };
        chunk.set_edited(pos.local(), block);
        // An edit can affect another cell by sheltering a surface or a lake.
        self.environment.edited(pos.chunk().0.xz());
        Ok(BlockChanged { pos, block })
    }

    /// Send deltas only to peers that already have the corresponding snapshot.
    pub fn receive(
        mut edits: Edits<'_, '_>,
        sessions: Query<'_, '_, &Session, With<Interest>>,
        clients: Query<'_, '_, (Entity, &Interest)>,
        mut requests: MessageReader<'_, '_, FromClient<EditBlock>>,
        mut changes: MessageWriter<'_, ToClients<BlockChanged>>,
    ) {
        for request in requests.read() {
            let ClientId::Client(client) = request.client_id else {
                continue;
            };
            let Ok(session) = sessions.get(client) else {
                tracing::debug!(
                    "rejected edit from client {client} without a session"
                );
                continue;
            };
            match edits.apply(session.player, request.message) {
                Ok(message) => {
                    Interest::broadcast(
                        &clients,
                        &mut changes,
                        message.pos.chunk(),
                        message,
                    );
                },
                Err(reason) => tracing::debug!(
                    "rejected edit at {:?} from client {client}: {reason}",
                    request.pos
                ),
            }
        }
    }
}
