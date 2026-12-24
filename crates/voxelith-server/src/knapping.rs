//! Turn blanks on the ground into the heads of tools, strike by strike.
use bevy::prelude::*;
use bevy_replicon::prelude::*;
use voxelith_core::{Blank, BlockPos, ItemId, Pattern};
use voxelith_protocol::{Knap, KnapAction};

use crate::{DropSpawn, Edits, Interest, PlayerInventory, session::Session};

impl Edits<'_, '_> {
    /// Take every step in the order of its arrival, so that players can share a blank.
    pub(crate) fn knap(
        mut edits: Edits<'_, '_>,
        sessions: Query<'_, '_, &Session, With<Interest>>,
        mut players: Query<'_, '_, &mut PlayerInventory>,
        mut requests: MessageReader<'_, '_, FromClient<Knap>>,
    ) {
        for request in requests.read() {
            if let ClientId::Client(client) = request.client_id
                && let Ok(session) = sessions.get(client)
                && let Ok(mut inventory) = players.get_mut(session.player)
                && let Err(reason) =
                    edits.shape(session.player, request.message, &mut inventory)
            {
                // Nobody predicts a step, so a refusal needs no correction.
                tracing::debug!(
                    "ignored {:?} from client {client}: {reason}",
                    request.message
                );
            }
        }
    }

    /// Check one step against the live blank before anything changes.
    fn shape(
        &mut self,
        player: Entity,
        Knap { pos, action }: Knap,
        inventory: &mut PlayerInventory,
    ) -> Result<(), &'static str> {
        let block = self.target(player, pos)?;
        let started = self.terrain.chunks.blank(pos);
        let content = self.content();
        let pattern = |output| {
            let patterns = &content.patterns;
            patterns
                .get(block, output)
                .ok_or("not a shape of this block")
        };
        let blank = match action {
            KnapAction::Choose(output) => {
                if started.is_some_and(|blank| !blank.is_whole()) {
                    return Err("already struck");
                }
                pattern(output)?;
                Blank {
                    output,
                    voxels: Pattern::WHOLE,
                }
            },
            KnapAction::Strike(x, z) => {
                if !inventory.inventory.holds_hammer(content) {
                    return Err("no hammerstone in the main hand");
                }
                let Blank { output, voxels } =
                    started.ok_or("no shape chosen")?;
                let pattern = pattern(output)?;
                let voxels = pattern
                    .strike(voxels, (x, z))
                    .ok_or("nothing to strike off")?;
                if pattern.is_done(&voxels) {
                    self.finish(pos, output, inventory);
                    return Ok(());
                }
                Blank { output, voxels }
            },
        };
        self.terrain.set_blank(pos, blank);
        Ok(())
    }

    /// Clear the cell and hand the piece to whoever struck last.
    fn finish(
        &mut self,
        pos: BlockPos,
        output: ItemId,
        inventory: &mut PlayerInventory,
    ) {
        if let Some(stack) = inventory.give(output, self.content()) {
            let drop = DropSpawn::at_block(pos, stack);
            self.terrain.drops.writer.write(drop);
        }
        self.apply(pos, None);
    }
}
