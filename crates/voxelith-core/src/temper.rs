//! Harden iron and steel in water, and take the stress out of it again in still air.
use std::collections::{HashSet, VecDeque};

use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use crate::{
    Content, Hot, Ingredient, ItemDef, ItemId, ItemStack, Metal, Quality,
    content::Quotable,
};

/// What water and fire have made of a forged piece.
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    TypedBuilder,
)]
pub struct Temper {
    /// How often it went into the water bare, which makes it hard.
    #[builder(default)]
    pub hard: u8,
    /// How often it went in under a coat of clay, which makes it tough.
    #[builder(default)]
    pub tough: u8,
    /// How many layers of stress are left in it.
    #[builder(default)]
    pub stress: u8,
    /// Whether a coat of clay is on it right now.
    #[builder(default)]
    pub coated: bool,
}

/// What comes of a dip into water, unless the piece cracks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quench {
    pub quality: Quality,
    /// How likely it cracks instead, in percent.
    pub risk: u8,
}

/// Why water does nothing for a hot piece.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuenchStop {
    /// It has to be hotter.
    Cool,
    /// It has to be less hot.
    Hot,
    /// It has been in the water as often as it can bear.
    Enough,
}

impl QuenchStop {
    /// Name the text that explains it.
    pub fn key(self) -> &'static str {
        match self {
            Self::Cool => "quench.cool",
            Self::Hot => "quench.hot",
            Self::Enough => "quench.enough",
        }
    }
}

impl Quotable for Temper {
    /// Tell at which heat water and air do their work, and what comes of that.
    fn rule(field: &str) -> Option<f64> {
        let step = |steps: [u8; Self::MOST as usize], count: usize| {
            steps.get(count).copied().map(f64::from)
        };
        Some(match field {
            "from" => Self::QUENCH[0].into(),
            "to" => Self::QUENCH[1].into(),
            "low" => Self::EASE[0].into(),
            "high" => Self::EASE[1].into(),
            "most" => Self::MOST.into(),
            "risk" => Self::RISK.into(),
            "risk2" => (Self::RISK * 2).into(),
            "risk3" => (Self::RISK * 3).into(),
            "eases" => Self::EASED.into(),
            "hard1" => step(Self::HARD, 0)?,
            "hard2" => step(Self::HARD, 1)?,
            "hard3" => step(Self::HARD, 2)?,
            "tough1" => step(Self::TOUGH, 0)?,
            "tough2" => step(Self::TOUGH, 1)?,
            "tough3" => step(Self::TOUGH, 2)?,
            _ => return None,
        })
    }
}

impl Temper {
    /// How often one piece goes into the water at most.
    pub const MOST: u8 = 3;
    /// The degrees Celsius between which water hardens iron and steel.
    pub const QUENCH: [u16; 2] = [815, 1050];
    /// The degrees from which a piece loses stress while it cools down in the air.
    pub const EASE: [u16; 2] = [550, 700];
    /// The percent by which each layer of stress raises the risk, and which the first dip has
    /// as well.
    const RISK: u8 = 5;
    /// The percent of speed and damage that so many bare dips add.
    const HARD: [u8; Self::MOST as usize] = [10, 18, 26];
    /// The percent of its life that so many dips under clay add.
    const TOUGH: [u8; Self::MOST as usize] = [20, 37, 51];
    /// The percent of speed and damage that each layer of lost stress takes along.
    const EASED: u8 = 2;

    /// Count the dips so far.
    pub fn dips(&self) -> u8 {
        self.hard.saturating_add(self.tough)
    }

    /// Look up what so many dips add.
    fn step(steps: [u8; Self::MOST as usize], dips: u8) -> u8 {
        let last = dips.checked_sub(1).map(usize::from);
        last.and_then(|last| steps.get(last))
            .copied()
            .unwrap_or_default()
    }

    /// Count the layers of stress that a gentle heat has taken away.
    fn eased(&self) -> u8 {
        self.dips().saturating_sub(self.stress)
    }

    /// Tell by how many percent it works faster and hits harder.
    pub fn power(&self) -> u8 {
        let lost = self.eased().saturating_mul(Self::EASED);
        Self::step(Self::HARD, self.hard).saturating_sub(lost)
    }

    /// Tell by how many percent it lasts longer.
    pub fn endurance(&self) -> u8 {
        Self::step(Self::TOUGH, self.tough)
    }

    /// Tell how likely the next dip cracks it, in percent.
    pub fn risk(&self) -> u8 {
        self.stress.saturating_add(1).saturating_mul(Self::RISK)
    }

    /// Dip it once more. The coat of clay stays in the water.
    fn dipped(mut self) -> Self {
        if self.coated {
            self.tough += 1;
        } else {
            self.hard += 1;
        }
        self.stress += 1;
        self.coated = false;
        self
    }

    /// Refuse what no water and no fire can have made, before a save is trusted.
    pub(crate) fn is_valid(&self) -> bool {
        self.dips() <= Self::MOST
            && self.stress <= self.dips()
            && (self.dips() > 0 || self.coated)
            && !(self.coated && self.dips() == Self::MOST)
    }
}

impl Quality {
    /// Look at a forged piece as somebody who is about to harden it. Nothing else gets any
    /// better in water.
    pub fn temper(self) -> Option<Temper> {
        match self {
            Self::Plain => None,
            Self::Forged => Some(Temper::default()),
            Self::Fine(temper) => Some(temper),
        }
    }

    /// Put a coat of clay on, unless there is one or no dip is left for it.
    pub(crate) fn coated(self) -> Option<Self> {
        let temper = self.temper()?;
        let helps = !temper.coated && temper.dips() < Temper::MOST;
        helps.then_some(Self::Fine(Temper {
            coated: true,
            ..temper
        }))
    }

    /// Tell what is left of it on a finished tool, which carries no clay.
    pub(crate) fn handled(self) -> Self {
        match self {
            Self::Fine(temper) if temper.dips() == 0 => Self::Forged,
            Self::Fine(temper) => Self::Fine(Temper {
                coated: false,
                ..temper
            }),
            other => other,
        }
    }

    /// Multiplies the damage of a weapon.
    pub fn force(self) -> f32 {
        let power = self.temper().map_or(0, |it| it.power());
        1. + f32::from(power) / 100.
    }

    /// Lose a layer of stress on the way from this heat down to the cold, if there is any.
    fn eased(self, from: u16) -> Self {
        let [low, high] = Temper::EASE;
        match self {
            Self::Fine(temper)
                if temper.stress > 0 && (low..=high).contains(&from) =>
            {
                Self::Fine(Temper {
                    stress: temper.stress - 1,
                    ..temper
                })
            },
            other => other,
        }
    }
}

impl ItemStack {
    /// Forget a heat that is long gone. Whoever has let a piece cool down in the air from the
    /// right heat has taken some stress out of it.
    pub fn cool(&mut self, hours: f64) -> bool {
        let Some(hot) = self.hot.take_if(|hot| hot.is_cold(hours)) else {
            return false;
        };
        self.quality = self.quality.eased(hot.degrees);
        true
    }
}

impl Content {
    /// The tag of everything that water hardens.
    pub(crate) const HARDENS: &str = "hardens";

    /// Tell whether water hardens an item, as long as nobody has put a handle on it.
    pub fn hardens(&self, item: &ItemDef) -> bool {
        self.items.is_tagged(item, Self::HARDENS)
    }

    /// Tell what is left of a saved quality on an item. Only heads that water hardens, and what
    /// somebody makes with one of those, can be any better than forged.
    pub(crate) fn bearable(&self, item: ItemId, quality: Quality) -> Quality {
        let fine = matches!(quality, Quality::Fine(_));
        let Some(def) = self.items.def(item).filter(|_| fine) else {
            return quality;
        };
        if !self.inherits(item) {
            Quality::Forged
        } else if def.tool.is_some() {
            quality.handled()
        } else {
            quality
        }
    }

    /// Tell whether crafting passes the quality of a hardened head on to an item, over as many
    /// recipes as that takes. No item counts twice on the way there.
    fn inherits(&self, item: ItemId) -> bool {
        // The nearest makers come first, however long the other ways are.
        let mut open = VecDeque::from([item]);
        let mut seen = HashSet::new();
        while let Some(item) = open.pop_front() {
            let Some(def) = self.items.def(item) else {
                continue;
            };
            if self.hardens(def) {
                return true;
            }
            if !seen.insert(item) {
                continue;
            }
            for recipe in self.recipes.all() {
                let made = recipe.output.0 == item;
                let beside = recipe.byproduct.is_some_and(|it| it.0 == item);
                // Whatever lives on in something else takes its quality along, and only tools
                // have it from what is spent on them.
                open.extend(recipe.carries.filter(|_| made));
                let spends = beside || made && recipe.carries.is_none();
                if def.tool.is_none() || !spends {
                    continue;
                }
                for input in recipe.shape.inputs() {
                    // A tool that only helps passes nothing on.
                    if !matches!(input.item, Ingredient::Tool(..)) {
                        let members = input.item.members(&self.items);
                        open.extend(members.map(|(id, _)| id));
                    }
                }
            }
        }
        false
    }

    /// Name the metal that something consists of, if coals heat it as it is: metal on its way to
    /// something else, or a head that somebody hardens.
    pub fn heats(&self, item: ItemId) -> Option<&Metal> {
        self.metals.of_piece(item).or_else(|| {
            let def = self.items.def(item).filter(|it| self.hardens(it))?;
            Some(self.metals.smelting(def.contains?.0)?.0)
        })
    }

    /// Decide what water does to a stack at this hour, by the same rule on both ends. Without
    /// an answer water is there for something else.
    pub fn quench(
        &self,
        stack: &ItemStack,
        hours: f64,
    ) -> Option<Result<Quench, QuenchStop>> {
        let def = self.items.def(stack.item)?;
        let temper = stack.quality.temper().filter(|_| self.hardens(def))?;
        let degrees = stack.degrees(hours);
        let [low, high] = Temper::QUENCH.map(f64::from);
        if degrees <= Hot::TOUCH {
            return None;
        }
        Some(if temper.dips() >= Temper::MOST {
            Err(QuenchStop::Enough)
        } else if degrees < low {
            Err(QuenchStop::Cool)
        } else if degrees > high {
            Err(QuenchStop::Hot)
        } else {
            Ok(Quench {
                quality: Quality::Fine(temper.dipped()),
                risk: temper.risk(),
            })
        })
    }

    /// Name the scrap that is left of so many pieces that have cracked, which is half of their
    /// metal.
    pub fn shards(&self, cracked: &ItemStack) -> Option<ItemStack> {
        let (bits, count) = self.items.def(cracked.item)?.contains?;
        let count = u32::from(count) * u32::from(cracked.count) / 2;
        ItemStack::fresh(bits, u16::try_from(count).ok()?, self)
            .filter(|it| it.count > 0)
    }
}
