//! Pour metal into a mould, and take the piece out once it is hard.
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use crate::{
    BlockId, Content, Hot, ItemId, ItemStack, Load, Melt, Metal, VoxelLayer,
    content::Quotable,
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
            Self::Tongs => "pour.tongs",
            Self::Hand => "pour.hand",
        }
    }
}

impl Metal {
    /// Tell how firm it is at this temperature.
    pub fn firmness(&self, degrees: f64) -> Firmness {
        if degrees >= self.melts.into() {
            Firmness::Liquid
        } else if degrees >= self.forges().into() {
            Firmness::Soft
        } else {
            Firmness::Hard
        }
    }

    /// Break some metal up into stacks of bits. Less than a whole one is lost.
    pub fn crumbs(&self, units: u16, content: &Content) -> Vec<ItemStack> {
        let def = content.items.def(self.bits);
        let most = def.map_or(1, |def| def.max_stack).max(1);
        let count = self.bits_in(units);
        (0..count.div_ceil(most))
            .map(|stack| {
                ItemStack::builder()
                    .item(self.bits)
                    .count(most.min(count - stack * most))
                    .build()
            })
            .collect()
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

    /// Tell how much would flow out of a crucible, or why none does.
    pub fn takes(
        &self,
        cast: &Cast,
        crucible: &ItemStack,
        hours: f64,
        content: &Content,
    ) -> Result<u16, PourStop> {
        let def = content.items.def(crucible.item);
        let holds = def.is_some_and(|def| def.crucible.is_some());
        let melt = crucible.melt().filter(|_| holds);
        let melt = melt.ok_or(PourStop::Empty)?;
        let metal = content.metals.get(melt.metal).ok_or(PourStop::Mixed)?;
        if metal.firmness(crucible.degrees(hours)) != Firmness::Liquid {
            return Err(PourStop::Cold);
        }
        if self.output(melt.metal).is_none()
            || cast.melt.is_some_and(|it| it.metal != melt.metal)
        {
            return Err(PourStop::Mixed);
        }
        match self.room(cast).min(melt.units) {
            0 => Err(PourStop::Full),
            units => Ok(units),
        }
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
        let units = self.takes(cast, crucible, hours, content)?;
        let melt = crucible.melt().ok_or(PourStop::Empty)?;
        let before = cast.melt.map_or(0, |melt| melt.units);
        let [old, new] = [before, units].map(f64::from);
        let heat = cast.degrees(hours) * old + crucible.degrees(hours) * new;
        cast.hot = Some(Hot::new((heat / (old + new)).round() as u16, hours));
        cast.melt = Some(Melt {
            units: before + units,
            ..melt
        });
        let left = melt.units - units;
        crucible.load = (left > 0).then_some(Load::Melt(Melt {
            units: left,
            ..melt
        }));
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
