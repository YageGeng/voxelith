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
    Pat, PlaceBlock, PlayerPose, Posture, Rise, SetDown, Stab, TradeRequest,
    WriteSign,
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
///
/// A test holds the list of all client messages, and fails for one that nobody has sorted.
#[derive(SystemParam)]
pub(crate) struct Stirrings<'w, 's> {
    rises: MessageReader<'w, 's, FromClient<Rise>>,
    placed: MessageReader<'w, 's, FromClient<PlaceBlock>>,
    crafts: MessageReader<'w, 's, FromClient<Craft>>,
    signs: MessageReader<'w, 's, FromClient<WriteSign>>,
    stabs: MessageReader<'w, 's, FromClient<Stab>>,
    inventory: MessageReader<'w, 's, FromClient<InventoryRequest>>,
    trades: MessageReader<'w, 's, FromClient<TradeRequest>>,
    targets: MessageReader<'w, 's, FromClient<MiningTarget>>,
    holds: MessageReader<'w, 's, FromClient<HoldUse>>,
    lines: MessageReader<'w, 's, FromClient<LineRequest>>,
    pats: MessageReader<'w, 's, FromClient<Pat>>,
    set_down: MessageReader<'w, 's, FromClient<SetDown>>,
}

impl Stirrings<'_, '_> {
    /// Name who sent what the server answers before the clicks of a tick.
    fn before_clicks(&mut self) -> HashSet<ClientId> {
        (self.placed.read().map(|sent| sent.client_id))
            .chain(self.inventory.read().map(|sent| sent.client_id))
            .chain(self.trades.read().map(|sent| sent.client_id))
            .collect()
    }

    /// Name who sent what goes on after a click, such as a button that is still held.
    fn after_clicks(&mut self) -> HashSet<ClientId> {
        let mined = self
            .targets
            .read()
            .filter(|sent| sent.message.pos.is_some());
        let held = self.holds.read();
        let held = held.filter(|it| matches!(it.message, HoldUse::Start(_)));
        (self.rises.read().map(|sent| sent.client_id))
            .chain(self.crafts.read().map(|sent| sent.client_id))
            .chain(self.signs.read().map(|sent| sent.client_id))
            .chain(self.stabs.read().map(|sent| sent.client_id))
            .chain(self.lines.read().map(|sent| sent.client_id))
            .chain(self.pats.read().map(|sent| sent.client_id))
            .chain(self.set_down.read().map(|sent| sent.client_id))
            .chain(mined.map(|sent| sent.client_id))
            .chain(held.map(|sent| sent.client_id))
            .collect()
    }
}

impl Sleep {
    /// Name the bed that the player lies in.
    pub(crate) fn bed(&self) -> Option<BlockPos> {
        self.0.as_ref().map(|asleep| asleep.bed)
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
        mut requests: Stirrings<'_, '_>,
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
            let blocked =
                Posture::Standing.bounds(feet).intersects(|at, out| {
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

#[cfg(test)]
mod tests {
    use std::any::type_name;

    use bevy::{ecs::system::RunSystemOnce, state::app::StatesPlugin};
    use bevy_replicon::shared::message::registry::RemoteMessageRegistry;
    use voxelith_core::{
        Bargain, HeldSlot, InventoryAction, ItemStack, SignText, TradeSide,
    };
    use voxelith_protocol::{
        CraftAction, Hello, Hold, Interact, Pause, PlayerMove, ProtocolPlugin,
        Respawn, SheetRequest, Survey, ViewDistance, WaypointRequest,
    };

    use super::*;
    use crate::tests::Harness;

    /// What one kind of client message does to somebody in bed.
    struct Kind {
        name: &'static str,
        /// Why nobody wakes up from it, if so.
        quiet: Option<&'static str>,
        /// Whether a sleeper is disturbed by this message.
        wakes: bool,
    }

    impl Kind {
        /// Let somebody in bed send this, and look what comes of it.
        fn new<T: Message>(
            h: &mut Harness,
            message: T,
            quiet: Option<&'static str>,
        ) -> Self {
            let world = h.app.world_mut();
            let asleep = Asleep::builder()
                .bed(BlockPos(IVec3::Y))
                // It lies there for longer than this tick.
                .since(Duration::from_secs(9999))
                .place(DVec3::Y);
            let player = world.spawn(Sleep(Some(asleep.build()))).id();
            let session = Session {
                player,
                allowance: default(),
            };
            let client_id = world.spawn(session).id().into();
            world.write_message(FromClient { client_id, message });
            world.run_system_once(Asleep::disturb).expect("server");
            let name = type_name::<T>();
            let registry = world.resource::<RemoteMessageRegistry>();
            let channel = registry.client_message_channel::<T>();
            assert!(channel.is_some(), "{name} is no client message");
            let sleep = world.get::<Sleep>(player).expect("spawned");
            Self {
                name,
                quiet,
                wakes: sleep.0.as_ref().is_some_and(|it| it.disturbed),
            }
        }

        /// Try out every message that a client can send.
        fn all(h: &mut Harness) -> Vec<Self> {
            let content = &h.app.world().resource::<Registry>().0;
            let rod = content.items.iter().next().expect("some item").0;
            let rod = ItemStack::fresh(rod, 1, content).expect("known");
            let slot = HeldSlot::Hotbar(0);
            let pos = BlockPos(IVec3::Y);
            let hold = Hold { slot, target: None };
            let hello = Hello {
                protocol_version: 0,
                player_name: String::new(),
                view_radius: 1,
            };
            let request = InventoryRequest {
                seq: 1,
                action: InventoryAction::Close,
                chest: None,
            };
            let place = PlaceBlock::builder()
                .pos(pos)
                .face(voxelith_core::Face::Up)
                .slot(slot)
                .expected_item(None)
                .build();
            let trade = TradeRequest {
                foot: pos,
                week: 0,
                bargain: Bargain {
                    side: TradeSide::Sells,
                    index: 0,
                    all: false,
                },
            };
            let click = Interact::builder()
                .pos(pos)
                .slot(slot)
                .expected_item(None)
                .build();
            let craft = Craft {
                pos,
                action: CraftAction::Shape(0, 0),
            };
            let text = SignText::default();
            let pose = PlayerPose::builder()
                .position(DVec3::Y)
                .yaw(0.)
                .pitch(0.)
                .build();
            let [yaw, pitch] = [0.; 2];
            let cast = LineRequest::Cast {
                yaw,
                pitch,
                slot,
                rod,
                bait: None,
            };
            let tile = Box::new([0; voxelith_core::COLUMN_CELLS]).into();
            let column = IVec2::ZERO;
            const MAP: &str = "nobody gets up to look at a map";
            vec![
                Self::new(h, Survey { column, tile }, Some(MAP)),
                Self::new(h, SheetRequest(column), Some(MAP)),
                Self::new(h, WaypointRequest::Remove(0), Some(MAP)),
                Self::new(h, hello, Some("nobody has a body before it")),
                Self::new(h, ViewDistance(8), Some("only the screen changes")),
                Self::new(h, Pause(true), Some("the night stops as well")),
                Self::new(
                    h,
                    PlayerMove(pose),
                    Some("only a body that leaves its place gets up"),
                ),
                Self::new(h, Respawn, Some("only the dead can ask for it")),
                Self::new(h, click, Some("`Beds::stir` answers each click")),
                Self::new(h, request, None),
                Self::new(h, trade, None),
                Self::new(h, MiningTarget::from(Some(pos)), None),
                Self::new(h, HoldUse::Start(hold), None),
                Self::new(h, place, None),
                Self::new(h, craft, None),
                Self::new(h, WriteSign { pos, text }, None),
                Self::new(h, Stab, None),
                Self::new(h, SetDown { yaw, pitch }, None),
                Self::new(
                    h,
                    Pat {
                        yaw,
                        pitch,
                        bell: false,
                    },
                    None,
                ),
                Self::new(h, cast, None),
                Self::new(h, Rise, None),
            ]
        }
    }

    /// Whoever adds a client message has to decide whether it gets a sleeper up.
    #[test]
    fn every_client_message_wakes_or_has_a_reason() {
        let mut h = Harness::new("stirrings");
        let kinds = Kind::all(&mut h);
        // A kind that is listed twice would make up for one that is missing.
        let names: HashSet<_> = kinds.iter().map(|it| it.name).collect();
        assert_eq!(names.len(), kinds.len());
        for Kind { name, quiet, wakes } in &kinds {
            assert_eq!(*wakes, quiet.is_none(), "{name}: {quiet:?}");
        }
        // Nobody can list the messages by name, but each one has its own channel.
        let channels = |protocol: bool| {
            let mut app = App::new();
            app.add_plugins((MinimalPlugins, StatesPlugin, RepliconPlugins));
            if protocol {
                app.add_plugins(ProtocolPlugin);
            }
            let channels = app.world().resource::<RepliconChannels>();
            channels.client_channels().len()
        };
        assert_eq!(
            channels(true) - channels(false),
            kinds.len(),
            "there is a client message that this list does not know. Read it in \
             `Stirrings` if it has to wake a sleeper, or name the reason here."
        );
    }
}
