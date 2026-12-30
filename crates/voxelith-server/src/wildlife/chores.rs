//! Everything that animals do to the terrain, made in one place.
use std::sync::Arc;

use bevy::{math::DVec3, prelude::*};
use voxelith_core::{BlockId, BlockPos, CellState, ItemStack};
use voxelith_protocol::Noise;

use super::{Hunter, Traps};
use crate::{DropSpawn, terrain::CellFilled};

/// A change of the terrain that an animal causes. All of them are made in one place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Chore {
    /// A baited trap falls shut.
    Shut(BlockPos),
    /// The animal has got out of this trap.
    Open(BlockPos),
    /// A crop is eaten up.
    Eat(BlockPos),
    /// The cover of a pit gives way.
    Collapse(BlockPos),
    /// Something was taken out of a trough or a nest, or put into it.
    Shift {
        at: BlockPos,
        from: BlockId,
        to: BlockId,
    },
    /// An animal has left something behind.
    Soil(BlockPos),
}

/// The changes of this tick that nobody has made yet.
#[derive(Default)]
pub(super) struct Chores(Vec<Chore>);

impl Chores {
    /// Ask for a change.
    pub(super) fn push(&mut self, chore: Chore) {
        self.0.push(chore);
    }

    /// Tell whether somebody has asked for this change already.
    pub(super) fn contains(&self, chore: &Chore) -> bool {
        self.0.contains(chore)
    }

    /// List all of them, the oldest first.
    pub(super) fn iter(&self) -> impl DoubleEndedIterator<Item = &Chore> {
        self.0.iter()
    }

    /// Hand them over to whoever makes them.
    fn take(&mut self) -> Vec<Chore> {
        std::mem::take(&mut self.0)
    }
}

impl Traps<'_, '_> {
    /// Check every change against the terrain as it is now, since a player may have been
    /// faster. Afterwards an animal is in a trap exactly if that is shut.
    pub(crate) fn settle(mut traps: Traps<'_, '_>) {
        let mut chores = traps.wildlife.chores.take();
        let content = Arc::clone(&traps.terrain.registry.0);
        // Players are heavy enough for the cover of a pit, too.
        let under = |it: &Hunter| {
            let foot = it.at - DVec3::Y * 0.01;
            BlockPos::from(foot)
        };
        let hunters = traps.wildlife.hunters.iter();
        chores.extend(
            hunters
                .filter(|it| it.minded)
                .map(under)
                .filter(|&at| {
                    let block = traps.terrain.block(at);
                    block.is_some_and(|id| content.traps.is_cover(id))
                })
                .map(Chore::Collapse),
        );
        for chore in chores {
            let (Chore::Shut(at)
            | Chore::Open(at)
            | Chore::Eat(at)
            | Chore::Collapse(at)
            | Chore::Soil(at)
            | Chore::Shift { at, .. }) = chore;
            let Some(cell) = traps.terrain.cell(at) else {
                continue;
            };
            // Nobody could clean up on the land of others.
            if matches!(chore, Chore::Eat(_) | Chore::Soil(_))
                && traps.loader.is_claimed(at)
            {
                continue;
            }
            let block = cell.block;
            let trap = content.traps.of(block);
            let next = match chore {
                Chore::Shut(_) => {
                    trap.filter(|trap| trap.shut != block).map(|trap| trap.shut)
                },
                Chore::Open(_) => {
                    trap.filter(|trap| trap.shut == block).map(|trap| {
                        if trap.breaks {
                            BlockId::AIR
                        } else {
                            trap.empty
                        }
                    })
                },
                Chore::Eat(_) => {
                    let crop = content.blocks.crop(cell.occupant());
                    crop.filter(|crop| crop.stage(block).is_some()).map(
                        |crop| {
                            let seed = ItemStack::fresh(crop.seed, 1, &content);
                            if let Some(seed) = seed {
                                let drop = DropSpawn::at_block(at, seed);
                                traps.terrain.drops.writer.write(drop);
                            }
                            BlockId::AIR
                        },
                    )
                },
                Chore::Collapse(_) => {
                    content.traps.is_cover(block).then_some(BlockId::AIR)
                },
                // Somebody can have filled or emptied it in this very tick.
                Chore::Shift { from, to, .. } => (block == from).then_some(to),
                Chore::Soil(_) => {
                    let free = traps.terrain.chunks.can_soil(at, &content);
                    content.stables.dung().filter(|_| free)
                },
            };
            let Some(next) = next else {
                // Somebody has taken the trap away while an animal was on its way in.
                if matches!(chore, Chore::Shut(_)) && trap.is_none() {
                    traps.terrain.opened.0.push(at);
                }
                continue;
            };
            tracing::debug!("an animal or a player caused {chore:?}");
            let cells = [(at, CellState::from(next))];
            traps.terrain.commit(&mut traps.environment, &cells);
            if matches!(chore, Chore::Shut(_)) {
                traps.terrain.filled.write(CellFilled(at));
                traps.voices.noise(Noise::TrapShut, at.footing());
            }
        }
        Self::release(traps);
    }
}
