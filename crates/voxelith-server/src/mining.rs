//! Server-timed mining. Clients supply a target but never the time or reward.
use std::time::Duration;

use bevy::{
    ecs::{entity::EntityHashMap, system::SystemParam},
    prelude::*,
};
use bevy_replicon::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockId, BlockPos, Content, Feat, FireState, Gear, ItemDef, MiningTool,
    ProspectMode, ToolKind, WorldBorder,
};
use voxelith_protocol::{FellingTime, MiningTarget};

use crate::reports::Why;
use crate::streaming::Tell;
use crate::{
    ColumnLoader, Edits, PlayerInventory, WorldRules, WorldSave,
    felling::{Felling, Trunk},
    fields::Swath,
    prospecting::{Prospector, Sampled},
    session::Peers,
};

/// Bind progress to the original block, slot and tool, independently of stack count.
#[derive(Component, TypedBuilder)]
pub(crate) struct Mining {
    pos: BlockPos,
    block: BlockId,
    #[builder(default)]
    elapsed: Duration,
    /// How long a single block like this takes, and all of the work.
    single: f32,
    required: f32,
    // Charge wear to the same hand that determined the break time.
    tool: MiningTool,
    /// The tree that comes down with this block.
    #[builder(default)]
    felling: Option<Felling>,
    /// The way to use a prospecting pick on natural rock, which then leaves nothing.
    #[builder(default)]
    sample: Option<ProspectMode>,
}

/// Tell players how long a whole tree takes, which only the server knows.
#[derive(SystemParam)]
pub(crate) struct Foreman<'w, 's> {
    peers: Peers<'w, 's>,
    times: MessageWriter<'w, ToClients<FellingTime>>,
}

impl Foreman<'_, '_> {
    /// Tell one player about the work on the block that they mine.
    fn announce(&mut self, player: Entity, pos: BlockPos, seconds: f32) {
        if let Some(client) = self.peers.client(player) {
            self.times.tell(client, FellingTime { pos, seconds });
        }
    }

    /// Turn a player away. Without any time to go there are no cracks on the screen either.
    fn refuse(
        &mut self,
        edits: &mut Edits<'_, '_>,
        player: Entity,
        pos: BlockPos,
        (work, reason): (&'static str, Why),
    ) {
        if reason == Why::Claimed {
            self.announce(player, pos, 0.);
        }
        edits.reports.refuse(player, work, Some(pos), reason);
    }
}

impl Mining {
    /// Collapse a tick's targets before validating even an instant break.
    pub(crate) fn receive(
        mut commands: Commands<'_, '_>,
        mut edits: Edits<'_, '_>,
        (players, save, rules, land): (
            Query<'_, '_, &PlayerInventory>,
            Res<'_, WorldSave>,
            Res<'_, WorldRules>,
            Res<'_, ColumnLoader>,
        ),
        mut targets: MessageReader<'_, '_, FromClient<MiningTarget>>,
        mut foreman: Foreman<'_, '_>,
        mut latest: Local<'_, EntityHashMap<MiningTarget>>,
    ) {
        for target in targets.read() {
            if let Some(player) = foreman.peers.player(target.client_id) {
                latest.insert(player, target.message);
            }
        }
        for (id, MiningTarget { pos, mode }) in latest.drain() {
            let Ok(player) = players.get(id) else {
                continue;
            };
            // Invalid retargets also cancel progress on the previous block.
            let mut entity = commands.entity(id);
            entity.remove::<Self>();
            let Some(pos) = pos else {
                continue;
            };
            // Nobody works at a station here. Breaking a block has never taken a free sight,
            // whatever it is there for.
            let block = match edits.reach().whole(id, pos) {
                Ok(block) => block,
                Err(reason) => {
                    foreman.refuse(&mut edits, id, pos, ("mining", reason));
                    continue;
                },
            };
            let Some(def) = edits.content().blocks.def(block) else {
                continue;
            };
            if block == BlockId::AIR || def.fluid {
                continue;
            }
            let tool = player.inventory.mining_tool();
            let items = &edits.content().items;
            let held = tool.def(items);
            let Some(single) = tool.seconds(def, player.mode, items) else {
                let reason = "the held tool is too weak";
                edits.reports.refuse(id, "mining", Some(pos), reason);
                continue;
            };
            let mut required = single;
            let felling =
                Felling::at(&save.generator, &land, (pos, block), held);
            // Creative players wait for nothing, so the end of the work looks at the tree.
            if let Some(felling) = felling.as_ref().filter(|_| single > 0.) {
                let trunk = match felling.standing(&edits.reach()) {
                    Ok(trunk) => trunk,
                    Err(reason) => {
                        foreman.refuse(
                            &mut edits,
                            id,
                            pos,
                            ("felling", reason),
                        );
                        continue;
                    },
                };
                required *= felling.effort(&trunk);
                foreman.announce(id, pos, required);
            }
            let prospects = held.and_then(ItemDef::gear).map(Gear::kind)
                == Some(ToolKind::Prospector)
                && save.generator.is_rock(block);
            // A world without nodes still has the other use.
            let mode = if rules.nodes { mode } else { default() };
            entity.insert(
                Self::builder()
                    .pos(pos)
                    .block(block)
                    .single(single)
                    .required(required)
                    .tool(tool)
                    .felling(felling)
                    .sample(prospects.then_some(mode))
                    .build(),
            );
        }
    }

    /// Revalidate against live terrain and held items before advancing or paying out.
    pub(crate) fn tick(
        mut commands: Commands<'_, '_>,
        time: Res<'_, Time<Fixed>>,
        mut edits: Edits<'_, '_>,
        mut players: Query<'_, '_, (Entity, &mut Self, &mut PlayerInventory)>,
        mut foreman: Foreman<'_, '_>,
        (rules, mut samples): (Res<'_, WorldRules>, MessageWriter<'_, Sampled>),
    ) {
        for (id, mut mining, mut player) in &mut players {
            if edits.reach().whole(id, mining.pos) != Ok(mining.block)
                || mining.tool != player.inventory.mining_tool()
            {
                commands.entity(id).remove::<Self>();
                continue;
            }
            // Accumulate exact fixed durations and round only once for the content comparison.
            mining.elapsed += time.delta();
            if mining.elapsed.as_secs_f32() < mining.required {
                continue;
            }
            // The last blow waits for the rest of a furnace, so nobody has to begin again.
            if edits.settled(mining.pos, mining.block).is_err() {
                continue;
            }
            let trunk = mining
                .felling
                .as_ref()
                .map(|it| it.standing(&edits.reach()));
            if let Some((felling, Ok(trunk))) =
                mining.felling.as_ref().zip(trunk.as_ref())
            {
                // Somebody can have closed a gap below the rest of the tree meanwhile.
                let needed = mining.single * felling.effort(trunk);
                if mining.elapsed.as_secs_f32() < needed {
                    mining.required = needed;
                    foreman.announce(id, mining.pos, needed);
                    continue;
                }
            }
            commands.entity(id).remove::<Self>();
            match trunk {
                Some(Ok(trunk)) => {
                    mining.finish_tree(id, trunk, &mut edits, &mut player);
                },
                Some(Err(reason)) => {
                    let pos = Some(mining.pos);
                    edits.reports.refuse(id, "felling", pos, reason);
                },
                None => {
                    if let Some(mode) = mining.sample {
                        let pos = mining.pos;
                        let border = WorldBorder(rules.border);
                        let chunks = &edits.terrain.chunks;
                        let blind = mode == ProspectMode::Node
                            && !Prospector::sees(pos, chunks, border);
                        if !blind {
                            mining.take_sample(mode, &mut edits, &mut player);
                        }
                        let sample = Sampled::builder().player(id).pos(pos);
                        samples.write(sample.mode(mode).blind(blind).build());
                    } else {
                        mining.finish_block(id, &mut edits, &mut player);
                    }
                },
            }
        }
    }

    /// Name the kind of the tool that the work was done with.
    fn tool_kind(&self, content: &Content) -> Option<ToolKind> {
        let held = self.tool.def(&content.items);
        held.and_then(ItemDef::gear).map(Gear::kind)
    }

    /// Bring a whole tree down. Every log costs as much as if it had been cut alone.
    fn finish_tree(
        &self,
        id: Entity,
        trunk: Trunk,
        edits: &mut Edits<'_, '_>,
        player: &mut PlayerInventory,
    ) {
        let Some(felling) = &self.felling else {
            return;
        };
        let tool = self.tool_kind(edits.content());
        let logs = edits.fell(id, felling, trunk, player, tool);
        for _ in 0..logs {
            self.complete(edits.content(), player);
        }
    }

    /// Crumble rock or ore between the fingers, which leaves nothing of it.
    fn take_sample(
        &self,
        mode: ProspectMode,
        edits: &mut Edits<'_, '_>,
        player: &mut PlayerInventory,
    ) {
        let left = edits.uncover(self.pos);
        edits.apply(self.pos, left);
        for _ in 0..mode.wear() {
            self.complete(edits.content(), player);
        }
    }

    /// Take a single block out, with whatever it is by now.
    fn finish_block(
        &self,
        id: Entity,
        edits: &mut Edits<'_, '_>,
        player: &mut PlayerInventory,
    ) {
        let pos = self.pos;
        // The harvest depends on what the crop is by now, not when the mining began.
        edits.catch_up(pos);
        let Ok(block) = edits.reach().target(id, pos) else {
            return;
        };
        let blocks = &edits.content().blocks;
        let [begun, crop] = [self.block, block].map(|it| blocks.crop(it));
        // The same crop may have grown, but whatever snow uncovers was never aimed at.
        let grown = begun.zip(crop).is_some_and(|(a, b)| std::ptr::eq(a, b));
        if block != self.block && !grown {
            let reason = "something else stands there by now";
            edits.reports.refuse(id, "mining", Some(pos), reason);
            return;
        }
        if let Some(def) = blocks.def(block)
            && def.container.is_some()
        {
            tracing::debug!("{id} broke {} at {pos:?}", def.code);
        }
        let harvest = crop.is_some_and(|crop| crop.is_ripe(block));
        let tool = self.tool_kind(edits.content());
        if edits.sickle(self.tool.slot, player).is_some()
            && let Some(stroke) = edits.swath(pos)
        {
            let ripe = stroke.1 == Swath::Ripe;
            let slot = self.tool.slot;
            edits.mow(slot, stroke, player, |edits, at, block, player| {
                let crop = edits.content().blocks.crop(block);
                let sown = crop.is_some_and(|crop| crop.is_ripe(block));
                edits.mine(at, player, tool);
                if ripe && sown {
                    edits.harvested(id, at);
                }
            });
            return;
        }
        // Whatever holds a colony up can fall down with it.
        let around = [IVec3::ZERO, IVec3::Y, IVec3::NEG_Y]
            .map(|step| BlockPos(pos.0 + step))
            .map(|at| (at, edits.terrain.block(at)));
        let ripe = matches!(edits.terrain.chunks.fire(pos),
            Some(FireState::Pile(pile)) if pile.yields()[0] > 0);
        if ripe {
            edits.reports.did(id, Feat::Char);
        }
        // Loose stones with coal lie on the ground, but this came out of the rock.
        let coal = edits.content().blocks.def(block).is_some_and(|def| {
            let mut drops = def.mining.drops.iter();
            let items = &edits.content().items;
            def.solid
                && drops.any(|it| {
                    items.def(it.item).is_some_and(|it| it.coal.is_some())
                })
        });
        if coal {
            edits.reports.did(id, Feat::Coal);
        }
        edits.mine(pos, player, tool);
        for (at, old) in around {
            let old = old.filter(|_| edits.terrain.block(at) != old);
            if let Some(old) = old {
                edits.stir(id, at, old);
            }
        }
        if harvest {
            tracing::debug!("{id} harvested {pos:?}");
            edits.harvested(id, pos);
        }
        self.complete(edits.content(), player);
    }

    /// Charge the player for the use of a matching tool.
    fn complete(&self, content: &Content, player: &mut PlayerInventory) {
        let def = content
            .blocks
            .def(self.block)
            .expect("validated mining target");
        // A world drop alone does not change private inventory state.
        if def.wears(self.tool.def(&content.items)) {
            // Charge only the hotbar tool that started this mining attempt.
            player.wear(self.tool.slot, content);
        }
    }
}
