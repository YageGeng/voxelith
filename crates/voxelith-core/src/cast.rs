//! Pour metal into a mould, and take the piece out once it is hard.
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use crate::{
    Blend, BlockId, Content, HeldSlot, Hot, Inventory, ItemId, ItemStack, Load,
    Melt, Metal, Molten, VoxelLayer, content::Quotable,
};

/// What is in a mould, and how often it can still be filled.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cast<I = ItemId> {
    /// This filling included. A mould without any left is no more.
    pub uses: u16,
    pub melt: Option<Melt<I>>,
    pub hot: Option<Hot>,
}

/// A mould and what comes out of it.
#[derive(Clone, Debug, PartialEq, Eq, TypedBuilder)]
pub struct Casting {
    pub mould: BlockId,
    /// The finished piece of each metal, which its ingot names.
    pub outputs: Box<[(ItemId, ItemId)]>,
    /// How much metal fills it.
    pub units: u16,
    pub uses: u16,
    /// The hollow that the metal takes, from the ground up.
    pub hollow: Arc<[VoxelLayer]>,
}

/// How firm metal is at some temperature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Firmness {
    Liquid,
    Soft,
    Hard,
}

/// Why nothing flows out of a crucible.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PourStop {
    /// The crucible is empty.
    Empty,
    /// The metal in the crucible is not liquid any more.
    Cold,
    /// The mould has no room, or another metal in it.
    Full,
    Mixed,
    /// Nothing of this metal comes out of such a mould.
    Unfit,
    /// The other hand has no tongs.
    Tongs,
    /// It takes the main hand to pour.
    Hand,
}

/// Why nothing comes out of a mould.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CastStop {
    Empty,
    /// So many units are missing.
    Short(u16),
    Hot,
}

impl PourStop {
    /// Name the text that explains it.
    pub fn key(self) -> &'static str {
        match self {
            Self::Empty => "pour.empty",
            Self::Cold => "pour.cold",
            Self::Full => "pour.full",
            Self::Mixed => "pour.mixed",
            Self::Unfit => "pour.unfit",
            Self::Tongs => "pour.tongs",
            Self::Hand => "pour.hand",
        }
    }
}

impl Firmness {
    /// The text key that names this state of a metal.
    pub const fn key(self) -> &'static str {
        match self {
            Self::Liquid => "metal.liquid",
            Self::Soft => "metal.soft",
            Self::Hard => "metal.hard",
        }
    }

    /// Tell how firm something is that a hammer moves from one temperature on, and that flows
    /// from another one on.
    fn new(degrees: f64, [forges, melts]: [u16; 2]) -> Self {
        if degrees >= melts.into() {
            Self::Liquid
        } else if degrees >= forges.into() {
            Self::Soft
        } else {
            Self::Hard
        }
    }
}

impl Molten<'_> {
    /// Tell how firm everything in the crucible is at this temperature. Without enough heat for
    /// all of it, nothing flows.
    pub fn firmness(&self, degrees: f64) -> Firmness {
        Firmness::new(degrees, [self.metal.forges(), self.melts])
    }
}

impl Metal {
    /// Tell how firm it is at this temperature.
    pub fn firmness(&self, degrees: f64) -> Firmness {
        Firmness::new(degrees, [self.forges(), self.melts])
    }

    /// Break some metal up into stacks of bits. Less than a whole one is lost.
    pub fn crumbs(&self, units: u16, content: &Content) -> Vec<ItemStack> {
        let bit = ItemStack::builder().item(self.bits).count(1).build();
        let count = self.bits_in(units).into();
        bit.in_stacks(count, content).collect()
    }
}

impl<I> Cast<I> {
    /// Translate the metal. A mould without it is only empty.
    pub(crate) fn map<T>(self, convert: impl Fn(I) -> Option<T>) -> Cast<T> {
        let Self { uses, melt, hot } = self;
        let melt = melt.and_then(|Melt { metal, units }| {
            Some(Melt {
                metal: convert(metal)?,
                units,
            })
        });
        let hot = hot.filter(|_| melt.is_some());
        Cast { uses, melt, hot }
    }
}

impl Cast {
    /// Tell how hot the metal is at this world hour.
    pub fn degrees(&self, hours: f64) -> f64 {
        Hot::of(self.hot, hours)
    }
}

impl Quotable for Casting {
    /// Tell how much metal goes into it, and how often.
    fn quote(&self, field: &str) -> Option<String> {
        Some(match field {
            "units" => self.units.to_string(),
            "uses" => self.uses.to_string(),
            _ => return None,
        })
    }
}

impl Casting {
    /// A mould that has just come out of the kiln.
    pub fn fresh(&self) -> Cast {
        Cast {
            uses: self.uses,
            melt: None,
            hot: None,
        }
    }

    /// Name the finished piece of a metal.
    pub fn output(&self, metal: ItemId) -> Option<ItemId> {
        let mut outputs = self.outputs.iter();
        Some(outputs.find(|(it, _)| *it == metal)?.1)
    }

    /// Tell how much metal is still missing.
    pub fn room(&self, cast: &Cast) -> u16 {
        let units = cast.melt.map_or(0, |melt| melt.units);
        self.units.saturating_sub(units)
    }

    /// Tell what would flow out of a crucible, or why nothing does. Several metals become one
    /// alloy at this moment.
    pub fn takes(
        &self,
        cast: &Cast,
        crucible: &ItemStack,
        hours: f64,
        content: &Content,
    ) -> Result<Melt<ItemId>, PourStop> {
        let def = content.items.def(crucible.item);
        let holds = def.is_some_and(|def| def.crucible.is_some());
        let blend = crucible.blend().filter(|_| holds);
        let blend = blend.ok_or(PourStop::Empty)?;
        let molten = content.metals.molten(&blend).ok_or(PourStop::Unfit)?;
        let firmness = molten.firmness(crucible.degrees(hours));
        if firmness != Firmness::Liquid {
            return Err(PourStop::Cold);
        }
        let metal = molten.metal.ingot;
        if self.output(metal).is_none() {
            return Err(PourStop::Unfit);
        }
        if cast.melt.is_some_and(|it| it.metal != metal) {
            return Err(PourStop::Mixed);
        }
        match self.room(cast).min(blend.units()) {
            0 => Err(PourStop::Full),
            units => Ok(Melt { metal, units }),
        }
    }

    /// Decide whether a hand can pour into the mould, by the same rule on both ends. Without a
    /// crucible in it there is no answer.
    pub fn pouring(
        &self,
        cast: &Cast,
        (bags, slot): (&Inventory, HeldSlot),
        hours: f64,
        content: &Content,
    ) -> Option<Result<Melt<ItemId>, PourStop>> {
        let crucible = bags.held(slot)?;
        content.items.def(crucible.item)?.crucible?;
        if slot != bags.main_hand() {
            return Some(Err(PourStop::Hand));
        }
        let flows = self.takes(cast, crucible, hours, content);
        let gripped = bags.has_tongs(&content.items);
        Some(
            flows.and_then(|melt| {
                gripped.then_some(melt).ok_or(PourStop::Tongs)
            }),
        )
    }

    /// Let as much metal flow as there is room for or left. Whatever one side loses the other
    /// one gains.
    #[expect(
        clippy::cast_sign_loss,
        reason = "temperatures are never negative"
    )]
    pub fn pour(
        &self,
        cast: &mut Cast,
        crucible: &mut ItemStack,
        hours: f64,
        content: &Content,
    ) -> Result<u16, PourStop> {
        let Melt { metal, units } =
            self.takes(cast, crucible, hours, content)?;
        let all = crucible.blend().ok_or(PourStop::Empty)?.units();
        let before = cast.melt.map_or(0, |melt| melt.units);
        let [old, new] = [before, units].map(f64::from);
        let heat = cast.degrees(hours) * old + crucible.degrees(hours) * new;
        cast.hot = Some(Hot::new((heat / (old + new)).round() as u16, hours));
        cast.melt = Some(Melt {
            metal,
            units: before + units,
        });
        // What stays behind has become the same alloy.
        let left = all - units;
        let left = (left > 0).then_some(Melt { metal, units: left });
        crucible.load = left.map(|melt| Load::Melt(Blend::from(melt)));
        Ok(units)
    }

    /// Name the piece that is ready to come out, or tell what it waits for.
    pub fn finished(
        &self,
        cast: &Cast,
        hours: f64,
        content: &Content,
    ) -> Result<ItemId, CastStop> {
        let melt = cast.melt.ok_or(CastStop::Empty)?;
        let room = self.room(cast);
        if room > 0 {
            return Err(CastStop::Short(room));
        }
        let metal = content.metals.get(melt.metal).ok_or(CastStop::Empty)?;
        if metal.firmness(cast.degrees(hours)) != Firmness::Hard {
            return Err(CastStop::Hot);
        }
        self.output(melt.metal).ok_or(CastStop::Empty)
    }

    /// Tell what is left of a mould without its metal, or nothing after its last use.
    pub fn emptied(&self, cast: &Cast) -> Option<Cast> {
        let used = u16::from(cast.melt.is_some());
        let uses = cast.uses.checked_sub(used).filter(|&uses| uses > 0)?;
        Some(Cast {
            uses,
            ..self.fresh()
        })
    }

    /// List what comes out when somebody knocks the mould off the ground: the piece or its
    /// metal in bits, and the mould itself with what it has left.
    pub fn remains(
        &self,
        cast: &Cast,
        hours: f64,
        content: &Content,
    ) -> Vec<ItemStack> {
        let piece = self.finished(cast, hours, content);
        let metal = match piece {
            Ok(piece) => {
                ItemStack::fresh(piece, 1, content).into_iter().collect()
            },
            Err(_) => cast.melt.map_or_else(Vec::new, |melt| {
                let metal = content.metals.get(melt.metal);
                metal.map_or_else(Vec::new, |metal| {
                    metal.crumbs(melt.units, content)
                })
            }),
        };
        let def = content.blocks.def(self.mould);
        let mould = def.and_then(|def| content.items.id(&def.code));
        let mould = self.emptied(cast).zip(mould).map(|(left, item)| {
            ItemStack::builder()
                .item(item)
                .count(1)
                .durability(Some(left.uses))
                .build()
        });
        metal.into_iter().chain(mould).collect()
    }
}
