//! What metal is like at work: how hot it is, how much of it there is, and what became of it.
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use crate::{Content, ItemId, ItemStack, VoxelLayer, content::Quotable};

/// How well somebody has made a tool. Everything that is no tool stays plain.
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
)]
#[serde(rename_all = "lowercase")]
pub enum Quality {
    /// Knapped out of stone or cast in a mould.
    #[default]
    Plain,
    /// Hammered into shape on an anvil.
    Forged,
}

impl Quotable for Quality {
    /// Tell in percent what forging adds to a tool.
    fn rule(field: &str) -> Option<f64> {
        const PLAIN: u16 = 100;
        Some(match field {
            "uses" => f64::from(Self::Forged.uses(PLAIN) - PLAIN),
            "speed" => Self::percent(Self::Forged.speed() - 1.),
            _ => return None,
        })
    }
}

impl Quality {
    /// Tell how long a tool of this quality lasts, by the uses of a plain one.
    pub fn uses(self, plain: u16) -> u16 {
        match self {
            Self::Plain => plain,
            Self::Forged => plain.saturating_add(plain / 2),
        }
    }

    /// Multiplies the speed of a tool.
    pub fn speed(self) -> f32 {
        match self {
            Self::Plain => 1.,
            Self::Forged => 1.1,
        }
    }
}

/// How hot something was at one moment, from which its temperature follows ever after.
///
/// Nothing has to count it down, neither in a bag nor in a layer that nobody has loaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Hot {
    /// Degrees Celsius.
    pub degrees: u16,
    /// The moment in whole seconds of world time, which are enough for centuries.
    pub at: u32,
}

impl Hot {
    /// Where all cooling ends.
    pub const COLD: u16 = 20;
    /// From this many degrees on nobody touches anything with bare hands.
    pub const TOUCH: f64 = 60.;
    /// The degrees that anything loses in one minute of world time, away from a fire.
    pub const COOLING: f64 = 10.;

    /// Remember a temperature at this world hour.
    #[expect(clippy::cast_sign_loss, reason = "world time never is negative")]
    pub fn new(degrees: u16, hours: f64) -> Self {
        let at = (hours * 3600.) as u32;
        Self { degrees, at }
    }

    /// Tell how hot it still is at this world hour.
    pub fn degrees(self, hours: f64) -> f64 {
        let minutes = (hours * 60. - f64::from(self.at) / 60.).max(0.);
        let left = f64::from(self.degrees) - minutes * Self::COOLING;
        left.max(Self::COLD.into())
    }

    /// Tell the temperature of something that may have none of its own.
    pub fn of(hot: Option<Self>, hours: f64) -> f64 {
        hot.map_or(Self::COLD.into(), |hot| hot.degrees(hours))
    }

    /// Tell whether nobody could feel any warmth at this world hour.
    pub fn is_cold(self, hours: f64) -> bool {
        self.degrees(hours) <= Self::COLD.into()
    }
}

/// Some metal in a crucible or in a mould, whether it is liquid or not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Melt<I> {
    /// The ingot of the metal, which names it.
    pub metal: I,
    /// Never zero, see [`crate::Metal::INGOT`].
    pub units: u16,
}

/// Everything in one crucible: each metal in the order in which it went in, without gaps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Blend<I>([Option<Melt<I>>; 4]);

impl<I> From<Melt<I>> for Blend<I> {
    /// Begin with one metal.
    fn from(melt: Melt<I>) -> Self {
        Self([Some(melt), None, None, None])
    }
}

impl<I: Copy + PartialEq> Blend<I> {
    /// How many metals share a crucible at most.
    pub const MOST: usize = 4;

    /// List every metal with its units.
    pub fn parts(&self) -> impl Iterator<Item = Melt<I>> + Clone {
        self.0.iter().flatten().copied()
    }

    /// Add up all metal.
    pub fn units(&self) -> u16 {
        let units = self.parts().map(|part| part.units);
        units.fold(0, u16::saturating_add)
    }

    /// Put more metal in, unless that makes too many kinds. All of this kind now counts as the
    /// last that came.
    pub fn with(self, more: Melt<I>) -> Option<Self> {
        let mut units = more.units;
        let mut blend = Self([None; 4]);
        let mut places = blend.0.iter_mut();
        for part in self.parts() {
            if part.metal == more.metal {
                units = units.saturating_add(part.units);
            } else {
                *places.next()? = Some(part);
            }
        }
        *places.next()? = Some(Melt { units, ..more });
        Some(blend)
    }

    /// Take out all of the metal that came last. Nothing is left of a blend without any.
    pub fn split_last(mut self) -> Option<(Option<Self>, Melt<I>)> {
        let last = self.0.iter_mut().rev().find_map(Option::take)?;
        Some((self.0.first()?.is_some().then_some(self), last))
    }
}

impl<I> Blend<I> {
    /// Translate every metal. Without one of them nothing is left.
    fn map<T>(self, convert: impl Fn(I) -> Option<T>) -> Option<Blend<T>> {
        let mut parts = [None, None, None, None];
        for (from, to) in self.0.into_iter().zip(&mut parts) {
            if let Some(Melt { metal, units }) = from {
                let metal = convert(metal)?;
                *to = Some(Melt { metal, units });
            }
        }
        Some(Blend(parts))
    }

    /// Check for some metal, no gaps and every kind only once.
    fn is_valid(&self) -> bool
    where
        I: PartialEq,
    {
        let parts = self.0.iter().flatten();
        self.0.first().is_some_and(Option::is_some)
            && self.0.is_sorted_by_key(Option::is_none)
            && parts.clone().enumerate().all(|(index, part)| {
                let mut before = parts.clone().take(index);
                part.units > 0 && before.all(|it| it.metal != part.metal)
            })
    }
}

impl ItemStack {
    /// Tell how hot it is at this world hour.
    pub fn degrees(&self, hours: f64) -> f64 {
        Hot::of(self.hot, hours)
    }

    /// Forget a heat that is long gone.
    pub fn cool(&mut self, hours: f64) -> bool {
        self.hot.take_if(|hot| hot.is_cold(hours)).is_some()
    }

    /// Look at the metal in a crucible.
    pub fn blend(&self) -> Option<Blend<ItemId>> {
        match self.load {
            Some(Load::Melt(blend)) => Some(blend),
            _ => None,
        }
    }
}

/// The voxels of hot metal on the face of an anvil, from the ground up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Bar(pub [[u16; Self::ROWS]; Self::HEIGHT]);

impl Bar {
    /// How many rows of a layer lie on an anvil.
    pub const ROWS: usize = 8;
    /// The first of these rows within a cell.
    pub const FIRST: usize = 4;
    /// How many layers can lie on top of each other.
    pub const HEIGHT: usize = 3;
    /// The voxels in one ingot.
    pub const INGOT: u32 = 42;

    /// Show the rows as layers of a whole cell.
    pub fn layers(&self) -> [VoxelLayer; Self::HEIGHT] {
        self.0.map(|rows| {
            let mut layer = VoxelLayer::default();
            let shown = layer.0.iter_mut().skip(Self::FIRST);
            shown.zip(rows).for_each(|(to, from)| *to = from);
            layer
        })
    }

    /// Count the voxels that are left of the ingot.
    pub fn count(&self) -> u32 {
        self.0.iter().flatten().map(|row| row.count_ones()).sum()
    }
}

/// An ingot on its way to something else, whose item names the metal.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    Serialize,
    Deserialize,
    TypedBuilder,
)]
pub struct Billet<I> {
    /// The finished piece, which also names the pattern.
    pub output: I,
    pub bar: Bar,
    /// How many voxels somebody has split off. They come back as bits in the end.
    pub split: u8,
    /// Somebody has hit it, which settles the shape. The voxels alone do not tell, because
    /// two pushes can bring all of them back.
    pub struck: bool,
}

/// What only some stacks have with them, and what makes each of them unlike all others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Load<I> {
    /// In a crucible.
    Melt(Blend<I>),
    /// The stack itself, as far as somebody has come with it.
    Billet(Billet<I>),
}

impl<I> Load<I> {
    /// Translate every item. Without one of them nothing is left.
    pub(crate) fn map<T>(
        self,
        convert: impl Fn(I) -> Option<T>,
    ) -> Option<Load<T>> {
        Some(match self {
            Self::Melt(blend) => Load::Melt(blend.map(convert)?),
            Self::Billet(Billet {
                output,
                bar,
                split,
                struck,
            }) => Load::Billet(
                Billet::builder()
                    .output(convert(output)?)
                    .bar(bar)
                    .split(split)
                    .struck(struck)
                    .build(),
            ),
        })
    }

    /// Refuse what nobody can have made, before a save is trusted.
    pub(crate) fn is_valid(&self) -> bool
    where
        I: PartialEq,
    {
        match self {
            Self::Melt(blend) => blend.is_valid(),
            Self::Billet(Billet {
                bar, split, struck, ..
            }) => {
                (*struck || *bar == Bar::WHOLE)
                    && bar.is_stacked()
                    && bar.count() > 0
                    && bar.count() + u32::from(*split) == Bar::INGOT
            },
        }
    }
}

impl Load<ItemId> {
    /// Check whether a stack can have this with it: a single crucible with room for a real
    /// metal, or a piece of the metal that this shape belongs to.
    pub(crate) fn fits(
        &self,
        item: ItemId,
        count: u16,
        content: &Content,
    ) -> bool {
        let Content {
            items,
            metals,
            smithing,
            ..
        } = content;
        let known = match self {
            Self::Melt(blend) => {
                let room = items.def(item).and_then(|def| def.crucible);
                let mut parts = blend.parts();
                let units = blend.parts().map(|it| u32::from(it.units));
                let units: u32 = units.sum();
                // A crucible only ever holds what whole bits have left in there.
                parts.all(|part| {
                    let metal = metals.get(part.metal);
                    metal.is_some_and(|it| part.units % it.bit() == 0)
                }) && room.is_some_and(|room| units <= room.into())
            },
            Self::Billet(billet) => {
                metals.of_piece(item).is_some_and(|metal| {
                    metal.billet == Some(item)
                        && smithing.get(metal.ingot, billet.output).is_some()
                })
            },
        };
        count == 1 && known
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The temperature depends on the time alone, and ends in the cold.
    #[test]
    fn heat_leaves_at_one_pace() {
        let hot = Hot::new(1000, 5.5);
        assert_eq!(hot.degrees(5.5), 1000.);
        // Nothing gets hotter by a clock that somebody has set back.
        assert_eq!(hot.degrees(1.), 1000.);
        assert!((hot.degrees(6.) - 700.).abs() < 1e-6);
        assert!(!hot.is_cold(7.) && hot.is_cold(7.2));
        assert_eq!(hot.degrees(1e6), 20.);
    }

    /// The rows lie in the middle of the cell, and no voxel gets lost or added in a save.
    #[test]
    fn billets_keep_their_voxels() {
        let mut bar = Bar([[0; Bar::ROWS]; Bar::HEIGHT]);
        bar.0[0][3] = 0b1111_1110_0000;
        let [ground, above, _] = bar.layers();
        assert_eq!((bar.count(), ground.count()), (7, 7));
        assert!(ground.has(5, 7) && above.is_empty());
        let billet = |split, struck| {
            let billet = Billet::builder().output(1).bar(bar).split(split);
            Load::Billet(billet.struck(struck).build())
        };
        assert!(!billet(0, true).is_valid() && billet(35, true).is_valid());
        // Nothing but a hammer changes an ingot.
        assert!(!billet(35, false).is_valid());
    }

    /// Metal of one kind stays together, and only so many kinds share a crucible.
    #[test]
    fn blends_keep_their_order() {
        let melt = |metal, units| Melt { metal, units };
        assert!(!Blend::from(melt(1, 0)).is_valid());
        assert!(!Blend::<u16>([None; 4]).is_valid());
        assert!(!Blend([None, Some(melt(1, 5)), None, None]).is_valid());
        let twice = Some(melt(1, 5));
        assert!(!Blend([twice, twice, None, None]).is_valid());
        let mut blend = Blend::from(melt(3, 10));
        for (metal, units) in [(1, 90), (3, 5), (2, 5), (4, 5)] {
            blend = blend.with(melt(metal, units)).unwrap();
            assert!(blend.is_valid());
        }
        assert_eq!(blend.units(), 115);
        assert_eq!(blend.with(melt(5, 5)), None);
        let (rest, last) = blend.split_last().unwrap();
        assert_eq!(last, melt(4, 5));
        let parts: Vec<_> = rest.unwrap().parts().collect();
        assert_eq!(parts, [melt(1, 90), melt(3, 15), melt(2, 5)]);
        assert_eq!(blend.map(|it| (it != 2).then_some(it)), None);
        let single = Blend::from(melt(1, 5));
        assert_eq!(single.split_last(), Some((None, melt(1, 5))));
    }
}
