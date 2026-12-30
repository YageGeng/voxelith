//! Let players trade, and keep their hands off the land of others.
use std::sync::Arc;

use bevy::{
    ecs::{entity::EntityHashSet, system::SystemParam},
    platform::collections::HashMap,
    prelude::*,
    tasks::{AsyncComputeTaskPool, Task, futures::check_ready},
};
use bevy_replicon::prelude::*;
use voxelith_core::{
    BlockPos, Content, Dealings, Feat, ItemStack, SavedDealings, Stall,
    TradeStop, WorldBorder,
};
use voxelith_protocol::{
    LandTaken, PlayerPose, StallView, TradeRequest, VillageHint,
};
use voxelith_worldgen::Generator;

use crate::{
    DropSpawn, Edits, Interest, PlayerInventory, WorldSave,
    budget::{Request, Requests},
    deeds::Record,
    edits::Reach,
    playlog::{News, Note},
    session::Peers,
};

/// What has changed hands with every trader in the present week, by the place of the trader.
#[derive(Resource, Clone, Default)]
pub(crate) struct Stalls(HashMap<BlockPos, Dealings>);

impl Stalls {
    /// Take over what the last session knew at this hour. Whatever cannot come from any trade
    /// is left out, because the world goes on without it: the trader begins the week anew.
    pub(crate) fn restore(
        saved: &[(BlockPos, SavedDealings)],
        (content, border, hours): (&Content, WorldBorder, f64),
    ) -> Self {
        let mut all = HashMap::new();
        for (foot, dealings) in saved {
            let reason = if !foot.in_world() || !border.contains_block(*foot) {
                "the place is outside of the world"
            } else if dealings.week != Stall::week(*foot, hours) {
                "that week is over"
            } else if !dealings.is_valid() {
                "impossible numbers"
            } else if all.contains_key(foot) {
                "the place is already known"
            } else {
                all.insert(*foot, dealings.clone().resolve(content));
                continue;
            };
            tracing::warn!("dropping the trades at {foot:?}: {reason}");
        }
        Self(all)
    }

    /// Forget what is over at some hour, and list the rest, which is worth saving.
    pub(crate) fn current(
        &mut self,
        hours: f64,
        content: &Content,
    ) -> Vec<(BlockPos, SavedDealings)> {
        self.0
            .retain(|foot, it| it.week == Stall::week(*foot, hours));
        let all = self.0.iter();
        let mut all: Vec<_> = all
            .map(|(foot, it)| (*foot, SavedDealings::from((it, content))))
            .collect();
        // The file does not change without a reason.
        all.sort_unstable_by_key(|(foot, _)| foot.0.to_array());
        all
    }

    /// Look up the present week of a trader, which begins untouched.
    fn dealings(&self, stall: &Stall) -> Dealings {
        stall.book(self.0.get(&stall.foot)).into_owned()
    }
}

/// What the traders know about the way to the nearest village.
///
/// Nobody else can wait for that, because it may take looks at land far away. The answer
/// follows from the place and the seed alone, so every trader only thinks about it once.
#[derive(Resource, Default)]
pub(crate) struct Hints {
    /// One small entry for each trader that somebody has ever clicked on in this session.
    known: HashMap<BlockPos, Option<IVec2>>,
    /// Those who still think, with everybody who waits for the answer.
    sought: HashMap<BlockPos, (Task<Option<IVec2>>, EntityHashSet)>,
}

impl Hints {
    /// Return what a trader knows already, or let the player wait for it.
    fn ask(
        &mut self,
        player: Entity,
        foot: BlockPos,
        land: &Arc<Generator>,
    ) -> Option<VillageHint> {
        if let Some(&village) = self.known.get(&foot) {
            return Some(VillageHint { foot, village });
        }
        let (_, waiting) = self.sought.entry(foot).or_insert_with(|| {
            let land = Arc::clone(land);
            let from = foot.0.xz();
            let job = async move { land.nearest_village(from) };
            let task = AsyncComputeTaskPool::get().spawn(job);
            (task, EntityHashSet::default())
        });
        waiting.insert(player);
        None
    }

    /// Tell every way that has been found since the last tick.
    pub(crate) fn tell(
        mut hints: ResMut<'_, Self>,
        peers: Peers<'_, '_>,
        mut answers: MessageWriter<'_, ToClients<VillageHint>>,
    ) {
        if hints.sought.is_empty() {
            return;
        }
        let Self { known, sought } = &mut *hints;
        sought.retain(|&foot, (task, waiting)| {
            let Some(village) = check_ready(task) else {
                return true;
            };
            known.insert(foot, village);
            // Whoever has left in the meantime does not wait any longer.
            for client in waiting.iter().filter_map(|&it| peers.client(it)) {
                answers.write(ToClients {
                    targets: SendTargets::Single(client),
                    message: VillageHint { foot, village },
                });
            }
            false
        });
    }
}

/// Everything that a trader needs besides the terrain.
#[derive(SystemParam)]
pub(crate) struct Market<'w> {
    stalls: ResMut<'w, Stalls>,
    hints: ResMut<'w, Hints>,
    save: Res<'w, WorldSave>,
    views: MessageWriter<'w, ToClients<StallView>>,
    answers: MessageWriter<'w, ToClients<VillageHint>>,
}

impl Market<'_> {
    /// Show a player who has clicked on a trader what there is.
    pub(crate) fn greet(
        &mut self,
        (client, player): (ClientId, Entity),
        pos: BlockPos,
        edits: &Edits<'_, '_>,
    ) -> Result<(), &'static str> {
        let stall = Self::stall(edits, pos)?;
        let foot = stall.foot;
        Self::meet(&edits.reach(), player, foot)?;
        let dealings = self.stalls.dealings(&stall);
        self.views.write(ToClients {
            targets: SendTargets::Single(client),
            message: StallView {
                foot,
                dealings,
                opens: true,
            },
        });
        if let Some(message) =
            self.hints.ask(player, foot, &self.save.generator)
        {
            self.answers.write(ToClients {
                targets: SendTargets::Single(client),
                message,
            });
        }
        Ok(())
    }

    /// Find the trader who stands in a block right now.
    fn stall(
        edits: &Edits<'_, '_>,
        pos: BlockPos,
    ) -> Result<Stall, &'static str> {
        let content = edits.content();
        let block = edits.terrain.cell(pos).ok_or("chunk not loaded")?;
        let block = content.blocks.target(block);
        let foot = Stall::foot(pos, block, content).ok_or("no trader")?;
        let below = edits.terrain.block(foot).ok_or("chunk not loaded")?;
        let hours = edits.clock.time().total_hours;
        Stall::at(foot, below, hours, content)
            .ok_or("nobody has any goods here")
    }

    /// Serve the bargains in the order of their arrival, so that nobody gets the last piece
    /// twice.
    pub(crate) fn trade(
        mut market: Market<'_>,
        mut edits: Edits<'_, '_>,
        mut players: Query<
            '_,
            '_,
            (&PlayerPose, &mut PlayerInventory, &mut Record),
        >,
        mut requests: Requests<'_, '_, TradeRequest>,
    ) {
        for Request {
            client,
            player,
            message,
        } in requests.read()
        {
            let Ok((pose, mut inventory, mut record)) = players.get_mut(player)
            else {
                continue;
            };
            let by = (client, player);
            let result = market.strike(by, message, &mut inventory, &edits);
            // The goods on the screen can be out of date either way.
            inventory.queue_snapshot();
            match result {
                Ok(rest) => {
                    record.discover(&inventory, edits.content());
                    edits.reports.did(player, Feat::Trade);
                    for stack in rest {
                        let drop = DropSpawn::at_feet(pose, stack);
                        edits.overflow(player, drop);
                    }
                },
                Err(reason) => {
                    let pos = Some(message.visit.foot);
                    edits.reports.refuse(player, "trade", pos, reason);
                },
            }
        }
    }

    /// Require one half of a trader within reach of a hand, with nothing in between. They can
    /// hide each other.
    fn meet(
        reach: &Reach<'_>,
        player: Entity,
        foot: BlockPos,
    ) -> Result<(), &'static str> {
        // Nothing is above a place that no world has.
        if !foot.in_world() {
            return Err("outside world");
        }
        let [low, high] = [IVec3::ZERO, IVec3::Y].map(|up| {
            let half = BlockPos(foot.0 + up);
            reach.touch(player, half)?;
            reach.exposed(player, half)
        });
        low.or(high)
    }

    /// Check one bargain against the live goods. Everybody around learns what is left after a
    /// deal, and whoever asked in vain what there really is.
    fn strike(
        &mut self,
        (client, player): (ClientId, Entity),
        TradeRequest { visit, bargain }: &TradeRequest,
        inventory: &mut PlayerInventory,
        edits: &Edits<'_, '_>,
    ) -> Result<Vec<ItemStack>, &'static str> {
        let foot = visit.foot;
        Self::meet(&edits.reach(), player, foot)?;
        let stall = Self::stall(edits, foot)?;
        if stall.foot != foot {
            return Err("this is not the place of the trader");
        }
        let mut dealings = self.stalls.dealings(&stall);
        let result = if stall.is_at(visit) {
            stall
                .strike(
                    *bargain,
                    &mut dealings,
                    &mut inventory.inventory,
                    edits.content(),
                )
                .map_err(TradeStop::key)
        } else {
            Err("the goods have changed")
        };
        let view = StallView {
            foot,
            dealings: dealings.clone(),
            opens: false,
        };
        if result.is_ok() {
            tracing::debug!("{player} trades at {foot:?}: {bargain:?}");
            self.stalls.0.insert(foot, dealings);
            let around = &edits.terrain.clients;
            Interest::broadcast(around, &mut self.views, foot.chunk(), view);
        } else {
            self.views.write(ToClients {
                targets: SendTargets::Single(client),
                message: view,
            });
        }
        result
    }

    /// Tell players why nothing happens on the land of others, which only the server knows.
    pub(crate) fn warn(
        mut notes: MessageReader<'_, '_, Note>,
        peers: Peers<'_, '_>,
        mut warnings: MessageWriter<'_, ToClients<LandTaken>>,
    ) {
        for note in notes.read() {
            let News::Refused(_, Reach::CLAIMED) = note.news else {
                continue;
            };
            if let Some(client) = peers.client(note.player) {
                warnings.write(ToClients {
                    targets: SendTargets::Single(client),
                    message: LandTaken,
                });
            }
        }
    }
}
