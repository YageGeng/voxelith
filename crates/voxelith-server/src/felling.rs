//! Bring down whole trees, but only what the world itself has grown.
//!
//! The generator knows every cell of every tree, so whatever players build is safe from an
//! axe that works on the tree beside it.
use std::sync::Arc;

use bevy::{platform::collections::HashMap, prelude::*};
use voxelith_core::{
    BlockId, BlockPos, CellState, GameMode, Gear, ItemDef, ItemStack, ToolKind,
};
use voxelith_protocol::{TerrainEvent, TreeFelled};
use voxelith_worldgen::{Generator, GrownTree};

use crate::{ColumnLoader, Edits, Interest, PlayerInventory, edits::Reach};

/// The natural tree under an axe, looked up once when the work begins.
pub(crate) struct Felling {
    tree: GrownTree,
    /// Where the axe strikes.
    notch: BlockPos,
}

/// Every cell of a tree that still hangs together with the notch, which comes first.
pub(crate) type Trunk = Vec<(BlockPos, BlockId)>;

impl Felling {
    /// One tree with this many logs takes as long as a single block.
    const EASY_LOGS: f32 = 1.45;
    /// How many piles each kind of drop makes at first. Those that land side by side merge.
    const PILES: u32 = 8;

    /// Find the tree of a block that somebody strikes with an axe. Neither leaves nor the
    /// logs of a player fell anything.
    pub(crate) fn at(
        generator: &Generator,
        land: &ColumnLoader,
        (notch, block): (BlockPos, BlockId),
        held: Option<&ItemDef>,
    ) -> Option<Self> {
        let kind = held.and_then(ItemDef::gear).map(Gear::kind);
        if kind != Some(ToolKind::Axe) || !generator.is_wood(block) {
            return None;
        }
        // A tree that reaches into a column out of memory cannot come down anyway.
        let known = |column| land.native(column).map(Arc::clone);
        let tree = generator.tree_at(notch, known)?;
        let own = tree.cells.contains(&(notch, block));
        own.then_some(Self { tree, notch })
    }

    /// Collect what would come down now.
    ///
    /// A tree that reaches into a chunk out of memory stays, or a part of it would float.
    /// One that reaches over the land of others stays as well.
    pub(crate) fn standing(
        &self,
        reach: &Reach<'_>,
    ) -> Result<Trunk, &'static str> {
        let mut left = HashMap::with_capacity(self.tree.cells.len());
        for &(pos, block) in &self.tree.cells {
            // The land of a column that is not there would be unknown as well.
            let cell = reach.cell(pos)?;
            reach.unclaimed(pos)?;
            if cell == block.into() {
                left.insert(pos, block);
            }
        }
        let mut trunk = Trunk::new();
        let mut open = vec![self.notch];
        while let Some(pos) = open.pop() {
            let Some(block) = left.remove(&pos) else {
                continue;
            };
            trunk.push((pos, block));
            let around = (0..27).map(|i| IVec3::new(i % 3, i / 3 % 3, i / 9));
            open.extend(around.map(|step| BlockPos(pos.0 + step - 1)));
        }
        Ok(trunk)
    }

    /// Count the logs, which decide on the time and on the wear.
    fn logs(&self, trunk: &Trunk) -> usize {
        trunk.iter().filter(|it| it.1 != self.tree.leaves).count()
    }

    /// Tell how many times longer than a single block all of this takes.
    pub(crate) fn effort(&self, trunk: &Trunk) -> f32 {
        (self.logs(trunk) as f32 / Self::EASY_LOGS).sqrt().max(1.)
    }

    /// Share so many pieces out to some of these places, from the first one to the last. A few
    /// pieces take one place each.
    fn piles(count: u32, places: usize) -> impl Iterator<Item = (u32, usize)> {
        let piles = count.min(Self::PILES);
        let last = places.saturating_sub(1);
        (0..piles).map(move |pile| {
            let share = (count + piles - 1 - pile) / piles;
            (share, last * pile as usize / (piles as usize - 1).max(1))
        })
    }

    /// Choose the cells from which one kind of drop falls, from the top of the tree to its
    /// foot. The logs fall from the wood, and what the leaves give from the leaves.
    fn perches(&self, trunk: &Trunk, wood: bool) -> Vec<BlockPos> {
        let part = trunk.iter().filter(|it| (it.1 != self.tree.leaves) == wood);
        let mut part: Vec<_> = part.map(|it| it.0).collect();
        part.sort_unstable_by_key(|pos| (-pos.0.y, pos.0.x, pos.0.z));
        part
    }
}

impl Edits<'_, '_> {
    /// Bring down what is left of a tree by now, and return the number of its logs.
    pub(crate) fn fell(
        &mut self,
        player: Entity,
        felling: &Felling,
        trunk: Trunk,
        inventory: &mut PlayerInventory,
        tool: Option<ToolKind>,
    ) -> usize {
        // Nests hang from the leaves and fall with them.
        let nests = trunk.iter().flat_map(|(pos, _)| {
            [IVec3::Y, IVec3::NEG_Y].map(|step| BlockPos(pos.0 + step))
        });
        let nests: Vec<_> = nests
            .filter_map(|at| Some((at, self.terrain.block(at)?)))
            .filter(|&(_, block)| {
                let bees = self.content().bees.as_ref();
                bees.is_some_and(|bees| bees.is_colony(block))
            })
            .collect();
        let cells = self.clearing(&trunk);
        if inventory.mode == GameMode::Survival {
            let mut heaps: Vec<(ItemStack, u32, usize)> = Vec::new();
            let perches = [true, false].map(|it| felling.perches(&trunk, it));
            for (part, perches) in perches.iter().enumerate() {
                // The tree still stands at this point.
                let blocks = perches
                    .iter()
                    .filter_map(|&at| self.terrain.block(at))
                    .collect::<Vec<_>>();
                for (stack, count) in self.terrain.reap(blocks, tool) {
                    // What wood and leaves both give falls together.
                    let same =
                        heaps.iter_mut().find(|it| it.0.item == stack.item);
                    match same {
                        Some((_, sum, _)) => *sum += count,
                        None => heaps.push((stack, count, part)),
                    }
                }
            }
            for (stack, count, part) in heaps {
                let perches = perches.get(part).expect("wood or leaves");
                self.shed(perches, stack, count);
            }
        }
        let logs = felling.logs(&trunk);
        tracing::debug!(
            "{player} felled {logs} logs and {} leaves at {:?}",
            trunk.len() - logs,
            felling.notch,
        );
        Interest::broadcast(
            &self.terrain.clients,
            &mut self.terrain.events,
            felling.notch.chunk(),
            TerrainEvent::Felled(TreeFelled {
                leaves: felling.tree.leaves,
                cells: trunk,
            }),
        );
        self.apply_all(&cells);
        for (at, old) in nests {
            if self.terrain.block(at) != Some(old) {
                self.stir(player, at, old);
            }
        }
        logs
    }

    /// Work out what takes the place of a tree: air, the water around it, and no snow that
    /// lay on its leaves.
    fn clearing(&self, trunk: &Trunk) -> Vec<(BlockPos, CellState)> {
        let mut left: HashMap<_, _> =
            trunk.iter().map(|it| (it.0, BlockId::AIR)).collect();
        // Water comes in from the outside, one cell further each time.
        loop {
            let flooded: Vec<_> = left
                .iter()
                .filter(|(_, block)| **block == BlockId::AIR)
                .map(|(&pos, _)| {
                    let around = |at: BlockPos| {
                        let new = left.get(&at).copied();
                        new.or_else(|| self.terrain.block(at))
                    };
                    (pos, self.refill_from(pos, around))
                })
                .filter(|&(_, block)| block != BlockId::AIR)
                .collect();
            if flooded.is_empty() {
                break;
            }
            left.extend(flooded);
        }
        let seasons = &self.environment.simulation.model.blocks;
        let snow = trunk.iter().filter_map(|(pos, _)| {
            let above = BlockPos(pos.0 + IVec3::Y);
            let cell = self.terrain.cell(above)?;
            let snow = seasons.is_snow_layer(cell.block);
            Some((above, seasons.snow_cell(cell, 0).filter(|_| snow)?))
        });
        let cells = trunk.iter().filter_map(|(pos, _)| {
            let block = *left.get(pos)?;
            Some((*pos, block.into()))
        });
        cells.chain(snow).collect()
    }

    /// Let one kind of drop fall from cells spread evenly from the top to the foot.
    fn shed(&mut self, perches: &[BlockPos], stack: ItemStack, count: u32) {
        let def = self.content().items.def(stack.item);
        let most = def.map_or(1, |def| u32::from(def.max_stack)).max(1);
        for (mut rest, perch) in Felling::piles(count, perches.len()) {
            let Some(&at) = perches.get(perch) else {
                continue;
            };
            while rest > 0 {
                let count = rest.min(most);
                rest -= count;
                let count = count as u16;
                let stack = ItemStack { count, ..stack };
                self.terrain.drops.toss(at, stack, true);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The time grows with the root of the number of logs, but never below one block.
    #[test]
    fn big_trees_take_longer() {
        let leaves = BlockId(9);
        let root = BlockPos(IVec3::ZERO);
        let tree = GrownTree {
            root,
            leaves,
            cells: Vec::new(),
        };
        let felling = Felling { tree, notch: root };
        for (logs, effort) in [(1, 1.), (2, 1.174), (30, 4.549), (100, 8.305)] {
            // Leaves cost no time.
            let blocks = [(BlockId(1), logs), (leaves, 500)];
            let trunk = blocks.into_iter().flat_map(|(block, count)| {
                std::iter::repeat_n((root, block), count)
            });
            let actual = felling.effort(&trunk.collect());
            assert!((actual - effort).abs() < 1e-3, "{logs}: {actual}");
        }
    }

    /// Even a few pieces fall from the top as well as from the foot, and none gets lost.
    #[test]
    fn piles_spread_over_the_whole_tree() {
        let piles = |count, places| Felling::piles(count, places).collect();
        let few: Vec<_> = piles(4, 4);
        assert_eq!(few, [(1, 0), (1, 1), (1, 2), (1, 3)]);
        let few: Vec<_> = piles(3, 10);
        assert_eq!(few, [(1, 0), (1, 4), (1, 9)]);
        let one: Vec<_> = piles(1, 5);
        assert_eq!(one, [(1, 0)]);
        let many: Vec<_> = piles(183, 30);
        assert_eq!(many.len(), 8);
        assert_eq!(many.iter().map(|it| it.0).sum::<u32>(), 183);
        assert_eq!((many[0].1, many[7].1), (0, 29));
    }
}
