//! Pour metal into moulds, and take the finished pieces out.
use bevy::prelude::*;
use voxelith_core::{
    BlockPos, Cast, Casting, Feat, HeldSlot, ItemStack, PourStop,
};
use voxelith_protocol::{CastChanged, PlayerPose, TerrainEvent};

use crate::{
    ChunkMap, DropSpawn, Edits, Interest, PlayerInventory,
    terrain::TerrainWriter,
};

impl ChunkMap {
    /// Read what is in a mould. Without an entry it is new and empty.
    pub(crate) fn cast(&self, pos: BlockPos, casting: &Casting) -> Cast {
        let chunk = self.0.get(&pos.chunk());
        let known = chunk.and_then(|it| it.casts.get(&pos.local()).copied());
        known.unwrap_or_else(|| casting.fresh())
    }
}

impl TerrainWriter<'_, '_> {
    /// Publish what is in a mould now, whose block stays the same.
    pub(crate) fn set_cast(&mut self, pos: BlockPos, cast: Cast) {
        let block = self.block(pos);
        let castings = &self.registry.0.castings;
        let Some(casting) = block.and_then(|block| castings.get(block)) else {
            return;
        };
        let fresh = cast == casting.fresh();
        let Some(chunk) = self.chunks.0.get_mut(&pos.chunk()) else {
            return;
        };
        if fresh {
            chunk.casts.remove(&pos.local());
        } else {
            chunk.casts.insert(pos.local(), cast);
        }
        chunk.dirty = true;
        Interest::broadcast(
            &self.clients,
            &mut self.events,
            pos.chunk(),
            TerrainEvent::Cast(CastChanged { pos, cast }),
        );
    }

    /// Look at the mould in a cell, together with what is in it.
    fn mould(&self, pos: BlockPos) -> Option<(&Casting, Cast)> {
        let block = self.block(pos)?;
        let casting = self.registry.0.castings.get(block)?;
        Some((casting, self.chunks.cast(pos, casting)))
    }
}

impl Edits<'_, '_> {
    /// Check whether the crucible in this hand would fill some of the mould at this moment.
    pub(crate) fn can_cast(
        &self,
        player: Entity,
        pos: BlockPos,
        slot: HeldSlot,
        inventory: &PlayerInventory,
    ) -> Result<(), &'static str> {
        self.reach().target(player, pos)?;
        self.reach().exposed(player, pos)?;
        let bags = &inventory.inventory;
        let content = self.content();
        let (casting, cast) = self.terrain.mould(pos).ok_or("no mould here")?;
        if slot != bags.main_hand() {
            return Err(PourStop::Hand.key());
        }
        if !bags.has_tongs(&content.items) {
            return Err(PourStop::Tongs.key());
        }
        let crucible = bags.held(slot).ok_or("nothing to pour")?;
        let hours = self.clock.time().total_hours;
        casting
            .takes(&cast, crucible, hours, content)
            .map(|_| ())
            .map_err(PourStop::key)
    }

    /// Move the metal from the crucible in this hand into the mould, all in one step after the
    /// caller has checked it.
    pub(crate) fn cast_metal(
        &mut self,
        player: Entity,
        pos: BlockPos,
        slot: HeldSlot,
        inventory: &mut PlayerInventory,
    ) {
        let hours = self.clock.time().total_hours;
        let held = inventory.inventory.held(slot).copied();
        let Some(((casting, mut cast), mut crucible)) =
            self.terrain.mould(pos).zip(held)
        else {
            return;
        };
        let poured =
            casting.pour(&mut cast, &mut crucible, hours, self.content());
        let Ok(units) = poured else { return };
        let mixed = held.and_then(|it| it.blend());
        let mixed = mixed.is_some_and(|blend| blend.parts().count() > 1);
        let metal = cast
            .melt
            .and_then(|melt| self.content().metals.get(melt.metal));
        if mixed && metal.is_some_and(|it| !it.alloy.is_empty()) {
            self.reports.did(player, Feat::Alloy);
        }
        tracing::debug!("{player} poured {units} units into {pos:?}: {cast:?}");
        inventory.inventory.swap_held(slot, crucible);
        inventory.queue_snapshot();
        self.terrain.set_cast(pos, cast);
    }

    /// Take a finished piece out of a mould, which the caller has targeted.
    pub(crate) fn take_cast(
        &mut self,
        player: Entity,
        pose: &PlayerPose,
        pos: BlockPos,
        inventory: &mut PlayerInventory,
    ) {
        let hours = self.clock.time().total_hours;
        let Some((casting, cast)) = self.terrain.mould(pos) else {
            return;
        };
        let content = self.content();
        let piece = match casting.finished(&cast, hours, content) {
            Ok(piece) => piece,
            Err(stop) => {
                tracing::debug!("{player} waits for {pos:?}: {stop:?}");
                return;
            },
        };
        let left = casting.emptied(&cast);
        let rest = inventory.give(piece, content);
        inventory.queue_snapshot();
        tracing::debug!("{player} took {piece:?} out of {pos:?}: {left:?}");
        self.reports.did(player, Feat::Cast);
        if let Some(rest) = rest {
            self.overflow(player, DropSpawn::at_feet(pose, rest));
        }
        if let Some(left) = left {
            self.terrain.set_cast(pos, left);
        } else {
            let left = self.uncover(pos);
            self.apply(pos, left);
        }
    }

    /// Let a mould that somebody has put down remember how often it was used.
    pub(crate) fn lay_mould(&mut self, pos: BlockPos, stack: &ItemStack) {
        let mould = self.terrain.mould(pos);
        if let Some(((_, cast), uses)) = mould.zip(stack.durability)
            && uses != cast.uses
        {
            self.terrain.set_cast(pos, Cast { uses, ..cast });
        }
    }
}
