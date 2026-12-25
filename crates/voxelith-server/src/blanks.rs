//! Turn blanks on the ground into pieces of stone or clay, stroke by stroke.
use bevy::prelude::*;
use bevy_replicon::prelude::*;
use voxelith_core::{BlockPos, GameMode, ItemId};
use voxelith_protocol::{Craft, CraftAction};

use crate::{DropSpawn, Edits, PlayerInventory, session::Session};

impl Edits<'_, '_> {
    /// Take every step in the order of its arrival, so that players can share a blank.
    pub(crate) fn craft(
        mut edits: Edits<'_, '_>,
        sessions: Query<'_, '_, &Session>,
        mut players: Query<'_, '_, &mut PlayerInventory>,
        mut requests: MessageReader<'_, '_, FromClient<Craft>>,
    ) {
        for request in requests.read() {
            if let ClientId::Client(client) = request.client_id
                && let Ok(session) = sessions.get(client)
                && let Ok(mut inventory) = players.get_mut(session.player)
                && let Err(reason) =
                    edits.shape(session.player, request.message, &mut inventory)
            {
                // Nobody predicts a step, so a refusal needs no correction.
                let Craft { pos, action } = request.message;
                let action = match action {
                    CraftAction::Choose(_) => "choice of a shape",
                    CraftAction::Shape(..) => "stroke",
                };
                edits.refuse(session.player, action, Some(pos), reason);
            }
        }
    }

    /// Check one step against the live blank before anything changes.
    fn shape(
        &mut self,
        player: Entity,
        Craft { pos, action }: Craft,
        inventory: &mut PlayerInventory,
    ) -> Result<(), &'static str> {
        let block = self.target(player, pos)?;
        self.unhidden(pos)?;
        let started = self.terrain.chunks.blank(pos);
        let content = self.content();
        let pattern = |output| {
            let patterns = &content.patterns;
            patterns
                .get(block, output)
                .ok_or("not a shape of this block")
        };
        let blank = match action {
            CraftAction::Choose(output) => {
                let start = pattern(output)?.start();
                if let Some(blank) = started
                    && !pattern(blank.output)?.is_untouched(&blank)
                {
                    return Err("already in work");
                }
                let code = &content.items.def(output).expect("known item").code;
                tracing::debug!(
                    "{player} chose {code} for the blank at {pos:?}"
                );
                start
            },
            CraftAction::Shape(x, z) => {
                let blank = started.ok_or("no shape chosen")?;
                let pattern = pattern(blank.output)?;
                if !inventory.inventory.can_work(content, pattern.work) {
                    return Err("nothing to work with in the main hand");
                }
                let next = pattern
                    .shape(blank, (x, z))
                    .ok_or("nothing to do at this voxel")?;
                // One stroke takes one piece at most, and the working hand holds that.
                if pattern.material(&next) > pattern.material(&blank)
                    && inventory.mode == GameMode::Survival
                {
                    let hand = inventory.inventory.main_hand();
                    inventory.inventory.take_held(hand);
                    inventory.queue_snapshot();
                }
                if pattern.is_done(&next) {
                    let code = &content
                        .items
                        .def(next.output)
                        .expect("known item")
                        .code;
                    tracing::debug!("{player} finished {code} at {pos:?}");
                    self.finish(player, pos, next.output, inventory);
                    return Ok(());
                }
                next
            },
        };
        self.terrain.set_blank(pos, blank);
        Ok(())
    }

    /// Clear the cell and hand the piece to whoever did the last stroke.
    fn finish(
        &mut self,
        player: Entity,
        pos: BlockPos,
        output: ItemId,
        inventory: &mut PlayerInventory,
    ) {
        if let Some(stack) = inventory.give(output, self.content()) {
            self.overflow(player, DropSpawn::at_block(pos, stack));
        }
        let left = self.uncover(pos);
        self.apply(pos, left);
    }
}
