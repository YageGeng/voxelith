//! Fire raw pottery in a pit, under materials that go on top of it step by step.
use glam::IVec3;

use crate::{
    BlockId, BlockPos, BlockRegistry, CellState, Content, FireContent,
    FireState, Ingredient, ItemRegistry, ItemStack, KilnFire, Lighter,
};

/// One material to lay over the raw piece, and the block that shows the result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KilnStage {
    pub block: BlockId,
    pub item: Ingredient,
    pub count: u16,
}

/// The way from a raw piece to pottery. The piece itself stays inside every stage.
#[derive(Clone, Debug, PartialEq)]
pub struct Kiln {
    /// In the order of the work. The last stage is ready to burn.
    pub stages: Vec<KilnStage>,
    pub lit: BlockId,
    pub hours: f32,
}

impl From<&Kiln> for KilnFire {
    /// Only the last stage can burn.
    fn from(kiln: &Kiln) -> Self {
        Self {
            ready: kiln.stages.last().expect("checked stages").block,
            lit: kiln.lit,
            hours: kiln.hours,
        }
    }
}

/// What a raw piece or its kiln needs next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KilnStep {
    /// Firm blocks below and on all four sides. Nobody checks them once it is covered.
    Pit,
    Cover(KilnStage),
    Fire,
    /// Nothing but time, because it burns.
    Wait,
    /// A walled kiln that gets at least so hot, in degrees Celsius. No pit does.
    Dome(u16),
}

/// What a right click does to a raw piece or a kiln.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KilnAction {
    Cover(KilnStage),
    /// The right material, but not enough of it. The click ends without any effect.
    TooFew,
    Light(Lighter),
}

impl Kiln {
    /// Find the stage that a block shows.
    fn stage(&self, block: BlockId) -> Option<usize> {
        self.stages.iter().position(|stage| stage.block == block)
    }

    /// Tell what a cell needs next, or nothing when it has no part in firing.
    ///
    /// Cells that are not loaded give no hold to a pit.
    pub fn step(
        &self,
        pos: BlockPos,
        blocks: &BlockRegistry,
        cell: impl Fn(BlockPos) -> Option<CellState>,
    ) -> Option<KilnStep> {
        let block = cell(pos)?.block;
        if block == self.lit {
            return Some(KilnStep::Wait);
        }
        if let Some(index) = self.stage(block) {
            let next = self.stages.get(index + 1);
            return Some(next.map_or(KilnStep::Fire, |&s| KilnStep::Cover(s)));
        }
        let raw = blocks.def(block)?;
        let (_, needs) = raw.fires()?;
        if raw.fires_in_pit().is_none() {
            return Some(KilnStep::Dome(needs));
        }
        let firm = |side| {
            cell(BlockPos(pos.0 + side))
                .and_then(|cell| blocks.def(cell.block))
                .is_some_and(|def| def.solid && def.shape.is_full())
        };
        let mut pit =
            [IVec3::NEG_Y, IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z]
                .into_iter();
        let first = *self.stages.first()?;
        Some(if pit.all(firm) {
            KilnStep::Cover(first)
        } else {
            KilnStep::Pit
        })
    }

    /// List what comes out of a kiln that somebody takes apart.
    ///
    /// The first fire burns all of it, even when rain puts it out early.
    pub fn materials(
        &self,
        cell: CellState,
        fire: Option<&FireState>,
        content: &Content,
    ) -> Vec<ItemStack> {
        let Some(index) = self.stage(cell.block) else {
            return Vec::new();
        };
        // The last material can be any of a group, so the kiln remembers the stack.
        let last = match fire {
            Some(FireState::Kiln { logs, .. }) => *logs,
            _ => None,
        };
        let known = match (index + 1 == self.stages.len(), last) {
            (false, _) => index + 1,
            (true, Some(_)) => index,
            (true, None) => 0,
        };
        let fixed = self.stages.iter().take(known).filter_map(|stage| {
            let Ingredient::Item(item) = stage.item else {
                return None;
            };
            ItemStack::fresh(item, stage.count, content)
        });
        fixed.chain(last).collect()
    }
}

impl KilnStep {
    /// Decide what the stack in a hand does here, or leave the click to its other uses.
    pub fn choose(
        self,
        held: Option<&ItemStack>,
        fires: &FireContent,
        items: &ItemRegistry,
    ) -> Option<KilnAction> {
        let stack = held.filter(|stack| stack.count > 0)?;
        match self {
            // Without this answer too few logs would end up as a block on the pit.
            Self::Cover(stage) if stage.item.accepts(*stack, items) => {
                Some(if stack.count < stage.count {
                    KilnAction::TooFew
                } else {
                    KilnAction::Cover(stage)
                })
            },
            Self::Fire => fires.lighter(stack, items).map(KilnAction::Light),
            _ => None,
        }
    }
}
