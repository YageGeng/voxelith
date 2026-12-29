//! Repair tools and armor of metal on an anvil. Each time a little less of them is left.
use crate::{Content, HeldSlot, Inventory, ItemDef, ItemStack, Metal};

/// Why nobody can repair something here and now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MendStop {
    /// It is as good as it gets.
    Whole,
    /// Somebody has metal on the anvil.
    Taken,
    /// This metal takes a harder anvil.
    Soft,
    /// The other hand has no hammer that is hard enough.
    Hammer,
    /// So many bits are missing in the bags.
    Bits(u16),
}

/// One repair that nothing keeps from being done.
#[derive(Clone, Copy, Debug)]
pub struct Mending<'a> {
    /// What comes of it.
    pub mended: ItemStack,
    pub metal: &'a Metal,
    /// How many bits of the metal it takes.
    pub bits: u16,
}

impl MendStop {
    /// Name the text that explains it.
    pub fn key(self) -> &'static str {
        match self {
            Self::Whole => "mend.whole",
            Self::Taken => "mend.taken",
            Self::Soft => "anvil.soft",
            Self::Hammer => "mend.hammer",
            Self::Bits(_) => "mend.bits",
        }
    }
}

impl ItemStack {
    /// Every repair takes this many percent of the life of a new one away for good.
    pub const LOST: u8 = 5;

    /// Tell how long something lasts after so many repairs, by the life of a new one.
    pub(crate) fn worn_down(new: u16, mends: u8) -> u16 {
        let left =
            100_u32.saturating_sub(u32::from(mends) * u32::from(Self::LOST));
        (u32::from(new) * left / 100) as u16
    }

    /// Tell how long this lasts in its best state, whatever is left of it now.
    pub fn lasts(&self, def: &ItemDef) -> Option<u16> {
        let new = def.lasts(self.quality)?;
        Some(Self::worn_down(new, self.mends))
    }

    /// See what a repair would make of it, if anything of metal is worn at all and gets any
    /// better by that.
    pub fn mended(&self, content: &Content) -> Option<Self> {
        let def = content.items.def(self.item)?;
        def.patch()?;
        let mends = self.mends.checked_add(1)?;
        let next = Self { mends, ..*self };
        let life = next.lasts(def)?;
        (life > self.durability?).then_some(Self {
            durability: Some(life),
            ..next
        })
    }
}

impl Metal {
    /// Tell whether a stack consists of loose pieces of this metal, each as large as a bit.
    fn is_loose(&self, stack: &ItemStack) -> bool {
        let mut smelts = self.smelts.iter();
        smelts.any(|&(item, units)| item == stack.item && units == self.bit())
    }
}

impl Inventory {
    /// Decide whether the main hand can repair what it holds on an anvil of this tier, by the
    /// same rule on both ends. Without an answer it is there for something else.
    pub fn mending<'a>(
        &self,
        (tier, taken): (u8, bool),
        content: &'a Content,
    ) -> Option<Result<Mending<'a>, MendStop>> {
        let worn = self.held(self.main_hand())?;
        let (bits, count) = content.items.def(worn.item)?.patch()?;
        let (metal, _) = content.metals.smelting(bits)?;
        let Some(mended) = worn.mended(content) else {
            return Some(Err(MendStop::Whole));
        };
        let loose = self.stacks().filter(|it| metal.is_loose(it));
        let there: u32 = loose.map(|it| u32::from(it.count)).sum();
        let there = u16::try_from(there).unwrap_or(u16::MAX);
        let stop = if taken {
            MendStop::Taken
        } else if tier < metal.anvil {
            MendStop::Soft
        } else if !self.can_forge(HeldSlot::Offhand, content, metal) {
            MendStop::Hammer
        } else if there < count {
            MendStop::Bits(count - there)
        } else {
            return Some(Ok(Mending {
                mended,
                metal,
                bits: count,
            }));
        };
        Some(Err(stop))
    }

    /// Put the repaired thing into the main hand and take the metal for it out of the bags,
    /// unless the player does not pay for anything.
    pub fn mend(&mut self, mending: &Mending<'_>, pays: bool) {
        let Mending {
            mended,
            metal,
            bits,
        } = mending;
        self.swap_held(self.main_hand(), *mended);
        let mut left = if pays { *bits } else { 0 };
        for cell in self.slots_mut() {
            if let Some(stack) = cell.filter(|it| metal.is_loose(it)) {
                let taken = stack.count.min(left);
                left -= taken;
                let count = stack.count - taken;
                *cell = (count > 0).then_some(ItemStack { count, ..stack });
            }
        }
    }
}
