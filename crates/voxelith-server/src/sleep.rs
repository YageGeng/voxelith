//! Beds: where a player returns after death, and who sleeps through the night.
use std::time::Duration;

use bevy::{
    ecs::system::SystemParam,
    math::DVec3,
    platform::collections::{HashMap, HashSet, hash_map::Entry},
    prelude::*,
};
use bevy_replicon::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockId, BlockPos, BlockRegistry, CellState, Feat, Furniture, GameMode,
    Night,
};
use voxelith_protocol::{
    BedNotice, Craft, HoldUse, InventoryRequest, LineRequest, MiningTarget,
    PlaceBlock, PlayerPose, Rise, Stab, WriteSign,
};

use crate::{
    ChunkMap, HeldUse, PlayerInventory, PlayerVitals, WorldClock,
    deeds::Did,
    mining::Mining,
    save::SaveQueue,
    session::Session,
    world::{Half, Registry},
};

/// The bed that a player used last, which may be gone by now.
#[derive(Component, Clone, Copy, Debug, Default)]
#[require(Sleep)]
pub(crate) struct RespawnBed(pub(crate) Option<BlockPos>);

/// Whether a player lies in bed. Every player has one, so a second click in the same tick
/// already finds what the first one did.
#[derive(Component, Default)]
pub(crate) struct Sleep(pub(crate) Option<Asleep>);

/// A player who lies in bed until something ends the night.
#[derive(TypedBuilder)]
pub(crate) struct Asleep {
    /// The half that the player clicked on.
    bed: BlockPos,
    since: Duration,
    place: DVec3,
    /// Set by whatever wakes the player before the morning.
    #[builder(default)]
    pub(crate) disturbed: bool,
}

impl ChunkMap {
    /// Check that a bed is still there with both halves, as far as anybody can see.
    fn has_bed(&self, pos: BlockPos, blocks: &BlockRegistry) -> bool {
        let block = self.cell(pos).map(CellState::occupant);
        block.is_none_or(|block| {
            blocks
                .def(block)
                .is_some_and(|def| def.furniture() == Some(Furniture::Bed))
                && !matches!(self.half(pos, block, blocks), Some(Half::Missing))
        })
    }
}

/// Everything that a player can ask for on purpose, except for moving. The clicks wake
/// sleepers one by one, in [`Beds::stir`].
#[derive(SystemParam)]
pub(crate) struct Requests<'w, 's> {
    rises: MessageReader<'w, 's, FromClient<Rise>>,
    placed: MessageReader<'w, 's, FromClient<PlaceBlock>>,
    crafts: MessageReader<'w, 's, FromClient<Craft>>,
    signs: MessageReader<'w, 's, FromClient<WriteSign>>,
    stabs: MessageReader<'w, 's, FromClient<Stab>>,
    inventory: MessageReader<'w, 's, FromClient<InventoryRequest>>,
    targets: MessageReader<'w, 's, FromClient<MiningTarget>>,
    holds: MessageReader<'w, 's, FromClient<HoldUse>>,
    lines: MessageReader<'w, 's, FromClient<LineRequest>>,
}

impl Requests<'_, '_> {
    /// Name who sent what the server answers before the clicks of a tick.
    fn before_clicks(&mut self) -> HashSet<ClientId> {
        (self.placed.read().map(|sent| sent.client_id))
            .chain(self.inventory.read().map(|sent| sent.client_id))
            .collect()
    }

    /// Name who sent what goes on after a click, such as a button that is still held.
    fn after_clicks(&mut self) -> HashSet<ClientId> {
        let mined = self.targets.read().filter(|sent| sent.message.0.is_some());
        let held = self.holds.read();
        let held = held.filter(|it| matches!(it.message, HoldUse::Start(_)));
        (self.rises.read().map(|sent| sent.client_id))
            .chain(self.crafts.read().map(|sent| sent.client_id))
            .chain(self.signs.read().map(|sent| sent.client_id))
            .chain(self.stabs.read().map(|sent| sent.client_id))
            .chain(self.lines.read().map(|sent| sent.client_id))
            .chain(mined.map(|sent| sent.client_id))
            .chain(held.map(|sent| sent.client_id))
            .collect()
    }
}

impl Asleep {
    /// The clock jumps only after the screen has turned black.
    const FALL_ASLEEP: Duration = BedNotice::FALL_ASLEEP;
    /// Blocks that a body may still slide after the click, without getting up.
    const SLACK: f64 = 0.05;

    /// Get everybody up who asks for anything in bed, and calm the hands of the others.
    ///
    /// Clients let go of all buttons by themselves in bed, so a release wakes nobody.
    pub(crate) fn disturb(
        mut commands: Commands<'_, '_>,
        clock: Res<'_, WorldClock>,
        sessions: Query<'_, '_, (Entity, &Session)>,
        mut sleepers: Query<'_, '_, &mut Sleep>,
        mut requests: Requests<'_, '_>,
    ) {
        let before = requests.before_clicks();
        let after = requests.after_clicks();
        for (client, session) in &sessions {
            let Ok(mut sleep) = sleepers.get_mut(session.player) else {
                continue;
            };
            let Some(asleep) = &mut sleep.0 else {
                continue;
            };
            let client = ClientId::Client(client);
            // Whoever lay down in this very tick had done all the rest before.
            let is_new = asleep.since == clock.elapsed;
            asleep.disturbed |=
                after.contains(&client) || !is_new && before.contains(&client);
            if is_new && !asleep.disturbed {
                commands
                    .entity(session.player)
                    .remove::<(HeldUse, Mining)>();
            }
        }
    }

    /// Wake whoever has a reason, and tell whether the others sleep on for another step.
    pub(crate) fn settle(
        (clock, chunks, registry): (
            Res<'_, WorldClock>,
            Res<'_, ChunkMap>,
            Res<'_, Registry>,
        ),
        sessions: Query<'_, '_, (Entity, &Session)>,
        mut players: Query<
            '_,
            '_,
            (&PlayerPose, &PlayerInventory, &PlayerVitals, &mut Sleep),
        >,
        (mut notices, mut deeds): (
            MessageWriter<'_, ToClients<BedNotice>>,
            MessageWriter<'_, Did>,
        ),
    ) -> bool {
        let is_day =
            (Night::MORNING..Night::EVENING).contains(&clock.time().hour());
        let (mut anybody, mut everybody) = (false, true);
        for (client, session) in &sessions {
            let Ok((pose, inventory, state, mut sleep)) =
                players.get_mut(session.player)
            else {
                continue;
            };
            let dead = state.vitals.dead.is_some();
            let Some(asleep) = &sleep.0 else {
                // Nobody waits for a spectator, nor for somebody who cannot lie down.
                everybody &= dead || inventory.mode != GameMode::Survival;
                continue;
            };
            let notice = if dead
                || asleep.disturbed
                || pose.position.distance(asleep.place) > Self::SLACK
                || !chunks.has_bed(asleep.bed, &registry.0.blocks)
            {
                BedNotice::Risen
            } else if is_day {
                deeds.write(Did {
                    player: session.player,
                    feat: Feat::Sleep,
                });
                BedNotice::Morning
            } else {
                anybody = true;
                everybody &= clock.elapsed.saturating_sub(asleep.since)
                    >= Self::FALL_ASLEEP;
                continue;
            };
            tracing::debug!(
                "player {} left the bed: {notice:?}",
                session.player
            );
            sleep.0 = None;
            notices.write(ToClients {
                targets: SendTargets::Single(client.into()),
                message: notice,
            });
        }
        anybody && everybody
    }
}

/// Let a click on a bed move the respawn point, and send the player to sleep at night.
#[derive(SystemParam)]
pub(crate) struct Beds<'w, 's> {
    clock: Res<'w, WorldClock>,
    players: Query<'w, 's, (&'static mut RespawnBed, &'static mut Sleep)>,
    notices: MessageWriter<'w, ToClients<BedNotice>>,
}

impl Beds<'_, '_> {
    /// Get a player up who clicks on anything in bed, whatever else follows in this tick.
    pub(crate) fn stir(&mut self, player: Entity) {
        if let Ok((_, mut sleep)) = self.players.get_mut(player)
            && let Some(asleep) = &mut sleep.0
        {
            asleep.disturbed = true;
        }
    }

    /// Use a bed that the caller has checked. The second click only gets up again.
    pub(crate) fn lie_down(
        &mut self,
        client: ClientId,
        player: Entity,
        pose: &PlayerPose,
        bed: BlockPos,
    ) {
        let Ok((mut respawn, mut sleep)) = self.players.get_mut(player) else {
            return;
        };
        if sleep.0.is_some() {
            return;
        }
        tracing::debug!("player {player} will return to the bed at {bed:?}");
        respawn.0 = Some(bed);
        let hour = self.clock.time().hour();
        let notice = if !Night::contains(hour) {
            BedNotice::TooEarly
        } else {
            let asleep = Asleep::builder()
                .bed(bed)
                .since(self.clock.elapsed)
                .place(pose.position);
            sleep.0 = Some(asleep.build());
            BedNotice::Lying
        };
        self.notices.write(ToClients {
            targets: SendTargets::Single(client),
            message: notice,
        });
    }
}

/// Look at a bed anywhere in the world, whether or not its chunk is in memory.
#[derive(SystemParam)]
pub(crate) struct BedSearch<'w> {
    chunks: Res<'w, ChunkMap>,
    queue: Res<'w, SaveQueue>,
    registry: Res<'w, Registry>,
    notices: MessageWriter<'w, ToClients<BedNotice>>,
}

impl BedSearch<'_> {
    /// Find where a player returns to life, or tell that player why the bed is no use.
    pub(crate) fn place(
        &mut self,
        client: ClientId,
        bed: &mut RespawnBed,
    ) -> Option<DVec3> {
        let pos = bed.0?;
        self.stand(pos)
            .inspect_err(|&reason| {
                tracing::info!(
                    "client {client:?} lost the bed at {pos:?}: {reason:?}"
                );
                // A blocked bed can still be cleared, and a disk can recover.
                if reason == BedNotice::Missing {
                    bed.0 = None;
                }
                self.notices.write(ToClients {
                    targets: SendTargets::Single(client),
                    message: reason,
                });
            })
            .ok()
    }

    /// Find room to stand on either half of a bed, or the reason why there is none.
    fn stand(&self, bed: BlockPos) -> Result<DVec3, BedNotice> {
        let blocks = &self.registry.0.blocks;
        let mut unloaded = HashMap::new();
        let mut cell = |pos: BlockPos| {
            let layer = pos.chunk();
            // There is nothing but air above the world.
            if !layer.in_world() {
                return Ok(CellState::from(BlockId::AIR));
            }
            if let Some(cell) = self.chunks.cell(pos) {
                return Ok(cell);
            }
            let chunk = match unloaded.entry(layer) {
                Entry::Occupied(chunk) => chunk.into_mut(),
                Entry::Vacant(slot) => {
                    tracing::debug!("reading {layer:?} for the bed at {bed:?}");
                    let chunk = self.queue.unloaded_chunk(layer);
                    // A disk that fails says nothing about the bed.
                    slot.insert(chunk.map_err(|err| {
                        tracing::error!("cannot look for a bed: {err}");
                        BedNotice::Unreadable
                    })?)
                },
            };
            Ok(chunk.cell(pos.local()))
        };
        let def = blocks
            .def(cell(bed)?.occupant())
            .filter(|def| def.furniture() == Some(Furniture::Bed))
            .ok_or(BedNotice::Missing)?;
        let mut halves = vec![bed];
        if let Some(partner) = def.partner() {
            let other = BlockPos(bed.0 + partner.side.normal());
            // Half a bed is none, however it came to that.
            if cell(other)?.occupant() != partner.block {
                return Err(BedNotice::Missing);
            }
            halves.push(other);
        }
        for half in halves {
            // The body reaches into the two cells above the bed.
            let mut column = Vec::with_capacity(3);
            for height in 0..3 {
                let pos = BlockPos(half.0 + IVec3::Y * height);
                column.push((pos, cell(pos)?));
            }
            let mut boxes = Vec::new();
            blocks.collision_boxes(cell(half)?, half, &mut boxes);
            let Some(top) =
                boxes.iter().map(|part| part.max.y).reduce(f64::max)
            else {
                continue;
            };
            let center = half.0.as_dvec3() + DVec3::new(0.5, 0., 0.5);
            let feet = center.with_y(top);
            let blocked = PlayerPose::bounds_at(feet).intersects(|at, out| {
                for &(pos, cell) in &column {
                    if pos == at {
                        blocks.collision_boxes(cell, pos, out);
                    }
                }
            });
            if !blocked {
                return Ok(feet);
            }
        }
        Err(BedNotice::Blocked)
    }
}
