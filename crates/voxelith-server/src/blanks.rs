//! Turn blanks on the ground into pieces of stone or clay, stroke by stroke. Metal on an
//! anvil goes its own way in [`crate::smithing`], but its steps arrive with all others.
use bevy::prelude::*;
use voxelith_core::{BlockPos, ItemId};
use voxelith_protocol::{Craft, CraftAction, Noise};

use crate::reports::Why;
use crate::{
    DropSpawn, Edits, PlayerInventory,
    budget::{Request, Requests},
    smithing::HammerArm,
    wildlife::Voices,
};

impl Edits<'_, '_> {
    /// Take every step in the order of its arrival, so that players can share a piece.
    pub(crate) fn craft(
        mut edits: Edits<'_, '_>,
        mut players: Query<'_, '_, (&mut PlayerInventory, &mut HammerArm)>,
        mut requests: Requests<'_, '_, Craft>,
        mut voices: Voices<'_, '_>,
    ) {
        for Request {
            player, message, ..
        } in requests.read()
        {
            let Ok((mut inventory, mut arm)) = players.get_mut(player) else {
                continue;
            };
            let Craft { pos, action } = *message;
            let done = match action {
                CraftAction::Strike(blow) => edits
                    .hammer(player, pos, blow, &mut inventory, &mut arm)
                    .map(|hit| voices.noise(Noise::Hammer, hit)),
                CraftAction::Choose(output)
                    if edits.terrain.chunks.anvil(pos).is_some() =>
                {
                    edits.begin_forging(player, pos, output)
                },
                CraftAction::Choose(_) | CraftAction::Shape(..) => {
                    edits.shape(player, *message, &mut inventory)
                },
            };
            if let Err(reason) = done {
                // Nobody predicts a step, so a refusal needs no correction.
                let action = match action {
                    CraftAction::Choose(_) => "choice of a shape",
                    CraftAction::Shape(..) => "stroke",
                    CraftAction::Strike(_) => "blow of a hammer",
                };
                edits.reports.refuse(player, action, Some(pos), reason);
            }
        }
    }

    /// Check one step against the live blank before anything changes.
    fn shape(
        &mut self,
        player: Entity,
        Craft { pos, action }: Craft,
        inventory: &mut PlayerInventory,
    ) -> Result<(), Why> {
        let block = self.reach().station(player, pos)?;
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
                    return Err(Why::Rule("already in work"));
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
                    return Err(Why::Rule(
                        "nothing to work with in the main hand",
                    ));
                }
                let next = pattern
                    .shape(blank, (x, z))
                    .ok_or("nothing to do at this voxel")?;
                // One stroke takes one piece at most, and the working hand holds that.
                if pattern.material(&next) > pattern.material(&blank) {
                    inventory.spend(inventory.inventory.main_hand(), 1);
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
            CraftAction::Strike(_) => return Err(Why::Rule("not on an anvil")),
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
