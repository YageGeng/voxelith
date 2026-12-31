//! Lead things from one container into another by their own weight, by the same rules on both ends.
use glam::IVec3;
use serde::Deserialize;

use crate::{
    BlockDef, BlockId, BlockPos, ChestSlots, Container, Content, Face,
    ItemStack, content::Quotable,
};

/// A part of a way that things take from container to container. It only ever goes down or
/// sideways.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Conveyor {
    /// Takes things out of the container above, and lets them go below.
    Hopper,
    /// Leads whatever slides into it one cell ahead, or else falls open below.
    Chute,
}

/// Where the things in a hopper go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outlet {
    /// Into the container in this cell.
    Into(BlockPos),
    /// The way ends without any container, or never does.
    Nowhere,
    /// It leads through land that is not in memory.
    Unknown,
}

impl Quotable for Conveyor {
    /// Tell how far things slide, and how many of them get through in a second.
    fn rule(field: &str) -> Option<f64> {
        Some(match field {
            "length" => Self::LENGTH as f64,
            "pace" => 1. / f64::from(Self::PACE),
            _ => return None,
        })
    }
}

impl Conveyor {
    /// The most chutes between a hopper and the container at the end.
    pub const LENGTH: usize = 16;
    /// The seconds in which a hopper takes one piece in and lets another one go.
    pub const PACE: f32 = 1.;

    /// Follow the way of whatever falls out of a hopper. Nothing is known about a cell for
    /// which there is no definition.
    pub fn outlet<'a>(
        hopper: BlockPos,
        look: impl Fn(BlockPos) -> Option<&'a BlockDef>,
    ) -> Outlet {
        let below = |pos: BlockPos| BlockPos(pos.0 - IVec3::Y);
        let look = |pos| Some((pos, look(pos)?));
        let mut next = look(below(hopper));
        // A circle also ends here, because no way is longer.
        for passed in 0..=Self::LENGTH {
            let Some((pos, def)) = next else {
                return Outlet::Unknown;
            };
            if def.container.is_some() {
                return Outlet::Into(pos);
            }
            let chute = def.conveys() == Some(Self::Chute);
            let facing = def.facing().filter(|_| chute);
            let Some(facing) = facing.filter(|_| passed < Self::LENGTH) else {
                return Outlet::Nowhere;
            };
            let ahead = look(BlockPos(pos.0 + Face::from(facing).normal()));
            let falls = ahead.is_some_and(|(_, def)| {
                def.container.is_none() && def.conveys() != Some(Self::Chute)
            });
            next = if falls { look(below(pos)) } else { ahead };
        }
        Outlet::Nowhere
    }
}

impl Content {
    /// Tell whether a block moves things from container to container by itself.
    pub fn is_hopper(&self, block: BlockId) -> bool {
        let def = self.blocks.def(block);
        def.is_some_and(|def| def.conveys() == Some(Conveyor::Hopper))
    }

    /// Look at a container the way that a hopper does.
    pub fn stash(&self, block: BlockId) -> Option<Stash> {
        let layout = self.blocks.def(block)?.container?;
        let machine = self.power.machine(block);
        let works = machine.is_some_and(|it| it.station().is_some());
        Some(Stash { layout, works })
    }
}

/// A container as a hopper sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stash {
    pub layout: Container,
    /// A machine works on what is in there. The upper half is only for material, and the lower
    /// one for what it makes of that.
    pub works: bool,
}

impl Stash {
    /// Tell whether a slot is one that a hopper empties. A machine only gives its products
    /// away.
    fn gives(&self, slot: usize) -> bool {
        !self.works || !self.is_upper(slot)
    }

    /// Tell whether a slot is in the first half.
    fn is_upper(&self, slot: usize) -> bool {
        slot * 2 < usize::from(self.layout.slots)
    }

    /// Put a stack in without any hands, first onto others of its kind, and return what finds
    /// no room. A machine only gets it as material, and nothing holds a basket.
    pub fn feed(
        &self,
        slots: &mut ChestSlots,
        stack: ItemStack,
        content: &Content,
    ) -> Option<ItemStack> {
        let basket = content.carrier(stack.item).is_some();
        let def = content.items.def(stack.item).filter(|_| !basket);
        let room = |_, slot: usize| {
            let open = !self.works || self.is_upper(slot);
            let fits = def.filter(|def| open && self.layout.takes(slot, def));
            fits.map_or(0, |def| def.max_stack)
        };
        let mut offered = [slots.offered(Some(self.layout))];
        stack.store(&mut offered, room, |_, _, _| {})
    }

    /// Move the first piece that finds room there into another container, and tell whether
    /// there was any. Otherwise nothing changes.
    pub fn pass(
        &self,
        slots: &mut ChestSlots,
        (into, goal): (&Self, &mut ChestSlots),
        content: &Content,
    ) -> bool {
        let slots = slots.offered(Some(self.layout)).iter_mut().enumerate();
        let mut given = slots.filter(|(slot, _)| self.gives(*slot));
        // A chest can be full of the same thing, which only has to be refused once.
        let mut refused: Option<ItemStack> = None;
        given.any(|(_, slot)| {
            let Some(stack) = *slot else {
                return false;
            };
            if refused.is_some_and(|it| it.compatible(&stack)) {
                return false;
            }
            let mut one = stack;
            one.count = 1;
            // An empty stack would never go away.
            let gone =
                stack.count > 0 && into.feed(goal, one, content).is_none();
            if gone {
                ItemStack::take(slot, 1);
            } else {
                refused = Some(stack);
            }
            gone
        })
    }
}
