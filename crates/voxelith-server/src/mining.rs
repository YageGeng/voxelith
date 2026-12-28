//! Server-timed mining. Clients supply a target but never the time or reward.
use std::time::Duration;

use bevy::{ecs::entity::EntityHashMap, prelude::*};
use bevy_replicon::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockId, BlockPos, Content, Feat, Gear, ItemDef, MiningTool,
};
use voxelith_protocol::{FellingTime, MiningTarget};

use crate::{
    Edits, PlayerInventory, WorldSave, felling::Felling, session::Session,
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
}

impl Mining {
    /// Name the block that a player may break, now and as a whole.
    fn target(
        edits: &Edits<'_, '_>,
        player: Entity,
        pos: BlockPos,
    ) -> Result<BlockId, &'static str> {
        let block = edits.reach().target(player, pos)?;
        edits.reach().unhidden(pos)?;
        Ok(block)
    }

    /// Collapse a tick's targets before validating even an instant break.
    pub(crate) fn receive(
        mut commands: Commands<'_, '_>,
        mut edits: Edits<'_, '_>,
        (sessions, players): (
            Query<'_, '_, &Session>,
            Query<'_, '_, &PlayerInventory>,
        ),
        save: Res<'_, WorldSave>,
        (mut targets, mut times): (
            MessageReader<'_, '_, FromClient<MiningTarget>>,
            MessageWriter<'_, ToClients<FellingTime>>,
        ),
        mut latest: Local<'_, EntityHashMap<(ClientId, Option<BlockPos>)>>,
    ) {
        for target in targets.read() {
            if let ClientId::Client(client) = target.client_id
                && let Ok(session) = sessions.get(client)
            {
                let request = (target.client_id, target.message.0);
                latest.insert(session.player, request);
            }
        }
        for (id, (client, pos)) in latest.drain() {
            let Ok(player) = players.get(id) else {
                continue;
            };
            // Invalid retargets also cancel progress on the previous block.
            let mut entity = commands.entity(id);
            entity.remove::<Self>();
            let Some(pos) = pos else {
                continue;
            };
            let block = match Self::target(&edits, id, pos) {
                Ok(block) => block,
                Err(reason) => {
                    edits.reports.refuse(id, "mining", Some(pos), reason);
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
            let held = tool.def(&edits.content().items);
            let Some(single) = def.mining_seconds(held, player.mode) else {
                let reason = "the held tool is too weak";
                edits.reports.refuse(id, "mining", Some(pos), reason);
                continue;
            };
            let mut required = single;
            let felling = Felling::at(&save.generator, (pos, block), held);
            // Creative players wait for nothing, so the end of the work looks at the tree.
            if let Some(felling) = felling.as_ref().filter(|_| single > 0.) {
                let trunk = match felling.standing(&edits.terrain.chunks) {
                    Ok(trunk) => trunk,
                    Err(reason) => {
                        edits.reports.refuse(id, "felling", Some(pos), reason);
                        continue;
                    },
                };
                required *= felling.effort(&trunk);
                let seconds = required;
                times.write(ToClients {
                    targets: SendTargets::Single(client),
                    message: FellingTime { pos, seconds },
                });
            }
            entity.insert(
                Self::builder()
                    .pos(pos)
                    .block(block)
                    .single(single)
                    .required(required)
                    .tool(tool)
                    .felling(felling)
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
        sessions: Query<'_, '_, (Entity, &Session)>,
        mut times: MessageWriter<'_, ToClients<FellingTime>>,
    ) {
        for (id, mut mining, mut player) in &mut players {
            if Self::target(&edits, id, mining.pos) != Ok(mining.block)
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
            let trunk = mining
                .felling
                .as_ref()
                .map(|it| (it, it.standing(&edits.terrain.chunks)));
            if let Some((felling, Ok(trunk))) = &trunk {
                // Somebody can have closed a gap below the rest of the tree meanwhile.
                let needed = mining.single * felling.effort(trunk);
                if mining.elapsed.as_secs_f32() < needed {
                    mining.required = needed;
                    let (pos, seconds) = (mining.pos, needed);
                    let own = sessions.iter().find(|it| it.1.player == id);
                    if let Some((client, _)) = own {
                        times.write(ToClients {
                            targets: SendTargets::Single(ClientId::Client(
                                client,
                            )),
                            message: FellingTime { pos, seconds },
                        });
                    }
                    continue;
                }
            }
            commands.entity(id).remove::<Self>();
            let blocks = &edits.content().blocks;
            if let Some(def) = blocks.def(mining.block)
                && def.container.is_some()
            {
                tracing::debug!("{id} broke {} at {:?}", def.code, mining.pos);
            }
            let held = mining.tool.def(&edits.content().items);
            let tool = held.and_then(ItemDef::gear).map(Gear::kind);
            if let Some((felling, trunk)) = trunk {
                match trunk {
                    // Every log costs as much as if it had been cut alone.
                    Ok(trunk) => {
                        let logs =
                            edits.fell(id, felling, trunk, &mut player, tool);
                        for _ in 0..logs {
                            mining.complete(edits.content(), &mut player);
                        }
                    },
                    Err(reason) => {
                        let pos = Some(mining.pos);
                        edits.reports.refuse(id, "felling", pos, reason);
                    },
                }
                continue;
            }
            // The harvest depends on what the crop is by now, not when the mining began.
            edits.catch_up(mining.pos);
            let Ok(block) = edits.reach().target(id, mining.pos) else {
                continue;
            };
            let blocks = &edits.content().blocks;
            let [begun, crop] = [mining.block, block].map(|it| blocks.crop(it));
            // The same crop may have grown, but whatever snow uncovers was never aimed at.
            let grown =
                begun.zip(crop).is_some_and(|(a, b)| std::ptr::eq(a, b));
            if block != mining.block && !grown {
                let reason = "something else stands there by now";
                edits.reports.refuse(id, "mining", Some(mining.pos), reason);
                continue;
            }
            let harvest = crop.is_some_and(|crop| crop.is_ripe(block));
            // Whatever holds a colony up can fall down with it.
            let around = [IVec3::ZERO, IVec3::Y, IVec3::NEG_Y]
                .map(|step| BlockPos(mining.pos.0 + step));
            let around = around.map(|at| (at, edits.terrain.block(at)));
            edits.mine(mining.pos, &mut player, tool);
            for (at, old) in around {
                let old = old.filter(|_| edits.terrain.block(at) != old);
                if let Some(old) = old {
                    edits.stir(id, at, old);
                }
            }
            if harvest {
                tracing::debug!("{id} harvested {:?}", mining.pos);
                edits.reports.did(id, Feat::Harvest);
            }
            mining.complete(edits.content(), &mut player);
        }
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
