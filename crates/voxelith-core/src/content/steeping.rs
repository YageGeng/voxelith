//! Read what liquids there are, what holds them, and what comes of things that soak in them.
use std::path::PathBuf;

use serde::Deserialize;
use typed_builder::TypedBuilder;

use super::{
    BlockRegistry, Content, ContentError, ItemRegistry, RecipeInput,
    blocks::Hours,
    def::Remap,
    index::{Book, Entry},
    pack::{Known, PackBook, PackFile},
    recipes::{InputFile, OutputFile, RecipeLoader},
};
use crate::{
    Barrel, BarrelStop, BlockId, ItemId, ItemStack, content::Quotable,
};

/// One way to carry a liquid. A vessel is always either full or empty.
#[derive(Clone, Copy, Debug, PartialEq, Eq, TypedBuilder)]
pub struct Vessel {
    /// The item that stands for one liter, which nobody ever holds in a hand.
    pub liquid: ItemId,
    pub empty: ItemId,
    pub full: ItemId,
    pub liters: u16,
    /// Where a hand can fill it out in the world.
    #[builder(default)]
    pub source: Option<BlockId>,
    /// A field takes the liquid.
    pub waters: bool,
}

/// Every vessel of every liquid.
pub type LiquidBook = Book<Vessel>;

/// What comes of a liquid and of something in it.
#[derive(Clone, Copy, Debug, PartialEq, TypedBuilder)]
pub struct Steep {
    /// How many liters one batch takes.
    pub liquid: (ItemId, u16),
    #[builder(default)]
    pub goods: Option<RecipeInput>,
    /// How long the lid has to stay on. Without any time both mix at once.
    pub hours: f32,
    pub output: (ItemId, u16),
    /// The output is a liquid, so that all of the old one has to become it.
    pub wet: bool,
}

/// Every use of a barrel. No two of them suit the same liquid and the same goods.
pub type SteepBook = Book<Steep>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LiquidFile {
    /// The item of one liter.
    liquid: String,
    source: Option<String>,
    /// Whether it does a field any good.
    #[serde(default)]
    waters: bool,
    vessels: Vec<VesselFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VesselFile {
    empty: String,
    full: String,
    liters: u16,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SteepFile {
    liquid: OutputFile,
    goods: Option<InputFile>,
    // Only a missing time means that both mix at once.
    #[serde(default, deserialize_with = "PackFile::present")]
    hours: Option<Hours>,
    output: OutputFile,
}

impl ItemRegistry {
    /// The tag of every item that stands for a liter of something.
    pub(super) const LIQUID: &str = "liquid";

    /// Tell whether an item is a liter of some liquid, which only vessels and barrels hold.
    pub fn is_liquid(&self, item: ItemId) -> bool {
        self.def(item)
            .is_some_and(|def| self.is_tagged(def, Self::LIQUID))
    }
}

impl Content {
    /// Tell whether liquid can run through a block.
    pub fn is_duct(&self, block: BlockId) -> bool {
        self.blocks
            .def(block)
            .is_some_and(|def| def.duct().is_some())
    }

    /// Name what is left of a full vessel. Sea water comes in no other one than the pot.
    pub fn emptied(&self, full: ItemId) -> Option<ItemId> {
        let pot = self.fire.as_ref().and_then(|fire| fire.pot);
        let sea =
            pot.filter(|pot| pot.brine.is_some_and(|brine| brine.pot == full));
        let vessel = self.liquids.full(full).map(|vessel| vessel.empty);
        vessel.or(sea.map(|pot| pot.empty))
    }

    /// Check what the liquids have to do with the pot on a fire and with one another.
    pub(super) fn check_liquids(&self) -> Result<(), ContentError> {
        let Self {
            items,
            liquids,
            steeping,
            ..
        } = self;
        let pot = self.fire.as_ref().and_then(|fire| fire.pot);
        // Players fill the pot in the same way as everything else.
        let filled = pot.is_none_or(|pot| {
            liquids.full(pot.filled).is_some_and(|vessel| {
                vessel.empty == pot.empty && vessel.source.is_some()
            }) && pot.brine.is_none_or(|it| {
                liquids.full(it.pot).is_none()
                    && !liquids.is_vessel(it.pot)
                    && !items.is_liquid(it.pot)
            })
        });
        // A click would empty it into the barrel, or fill it.
        let carries = |goods: RecipeInput| {
            let mut members = goods.item.members(items);
            members.any(|(id, _)| {
                liquids.is_vessel(id) || self.emptied(id).is_some()
            })
        };
        let mut goods = steeping.all().iter().filter_map(|it| it.goods);
        let (place, path, reason) = if !filled {
            let reason = "expected the pot of the fire with a source, and a pot of sea water that is nothing else";
            (LiquidBook::DIRECTORY, "vessels", reason)
        } else if goods.any(carries) {
            let reason = "expected nothing that carries a liquid";
            (SteepBook::DIRECTORY, "goods", reason)
        } else {
            return Ok(());
        };
        tracing::error!("{place}: {reason}");
        Err(ContentError::Invalid {
            file: PathBuf::from(place),
            path: path.into(),
            reason: reason.into(),
        })
    }
}

impl Entry for Vessel {
    /// Finds it by the liquid and by the vessel in both states.
    fn keys(&self) -> impl Iterator<Item = u16> {
        [self.liquid, self.empty, self.full]
            .map(|it| it.0)
            .into_iter()
    }

    /// Translate all three items. Without its source nobody fills it outside.
    fn remapped(&self, ids: &Remap<'_>) -> Option<Self> {
        let &Self {
            liquid,
            empty,
            full,
            liters,
            source,
            waters,
        } = self;
        Some(
            Self::builder()
                .liquid((ids.item)(liquid)?)
                .empty((ids.item)(empty)?)
                .full((ids.item)(full)?)
                .liters(liters)
                .source(source.and_then(ids.block))
                .waters(waters)
                .build(),
        )
    }
}

impl Quotable for Vessel {
    /// Tell how much it holds.
    fn quote(&self, field: &str) -> Option<String> {
        (field == "liters").then(|| self.liters.to_string())
    }
}

impl LiquidBook {
    /// Find out what is in a full vessel.
    pub fn full(&self, item: ItemId) -> Option<Vessel> {
        self.about(item.0).find(|it| it.full == item).copied()
    }

    /// Tell whether an item is an empty vessel for any liquid.
    pub fn is_vessel(&self, item: ItemId) -> bool {
        self.about(item.0).any(|it| it.empty == item)
    }

    /// Find out how an empty vessel holds this liquid.
    pub fn vessel(&self, empty: ItemId, liquid: ItemId) -> Option<Vessel> {
        let mut all = self.about(empty.0);
        all.find(|it| it.empty == empty && it.liquid == liquid)
            .copied()
    }

    /// Find out what a hand gets that dips this empty vessel into a block.
    pub fn dipped(&self, empty: ItemId, block: BlockId) -> Option<Vessel> {
        let mut all = self.about(empty.0);
        all.find(|it| it.empty == empty && it.source == Some(block))
            .copied()
    }

    /// Tell whether players fill this empty vessel out in the world, whatever with.
    pub fn is_dipped(&self, empty: ItemId) -> bool {
        let mut all = self.about(empty.0);
        all.any(|it| it.empty == empty && it.source.is_some())
    }

    /// List everything that holds a liquid.
    pub fn holding(&self, liquid: ItemId) -> impl Iterator<Item = &Vessel> {
        self.about(liquid.0).filter(move |it| it.liquid == liquid)
    }

    /// Name the liquid that comes out of a block without end.
    pub fn of_source(&self, block: BlockId) -> Option<ItemId> {
        let mut all = self.all().iter();
        all.find(|it| it.source == Some(block)).map(|it| it.liquid)
    }

    /// Check one more vessel against its liquid and against all others.
    fn check(
        &self,
        vessel: &Vessel,
        file: &PackFile<'_>,
        items: &ItemRegistry,
    ) -> Result<(), ContentError> {
        let spoils =
            |item| items.def(item).is_some_and(|def| def.food.is_some());
        let plain = |item| {
            let def = items.def(item);
            def.is_some_and(|def| {
                def.durability().is_none()
                    && !items.is_liquid(item)
                    && !def.food.is_some_and(|food| food.is_meal())
            })
        };
        let same = |it: &&Vessel| it.empty == vessel.empty;
        file.check([
            (
                (1..=Barrel::MOST).contains(&vessel.liters),
                "vessels.liters",
                "expected at least one liter, and no more than any barrel holds",
            ),
            (
                self.about(vessel.empty.0)
                    .find(same)
                    .is_none_or(|it| it.liters == vessel.liters),
                "vessels.liters",
                "the same vessel holds another amount elsewhere",
            ),
            (
                self.about(vessel.full.0).next().is_none()
                    && !self.about(vessel.empty.0).any(|it| it.full == vessel.empty)
                    && vessel.full != vessel.empty,
                "vessels.full",
                "expected an item that is no vessel already",
            ),
            (
                self.vessel(vessel.empty, vessel.liquid).is_none(),
                "vessels.empty",
                "this vessel already holds the liquid in another way",
            ),
            (
                vessel.source.is_none_or(|source| {
                    let known = self.of_source(source);
                    known.is_none_or(|it| it == vessel.liquid)
                }),
                "source",
                "another liquid already comes from there",
            ),
            (
                plain(vessel.empty) && plain(vessel.full),
                "vessels",
                "expected neither tools, meals nor liquids",
            ),
            (
                (spoils(vessel.full) || !spoils(vessel.liquid))
                    && !spoils(vessel.empty),
                "vessels.full",
                "expected food for a liquid that goes off",
            ),
        ])
    }
}

impl PackBook for LiquidBook {
    const DIRECTORY: &'static str = "liquids";

    /// Add one liquid with everything that holds it.
    fn read(
        &mut self,
        file: &PackFile<'_>,
        known: Known<'_>,
    ) -> Result<(), ContentError> {
        let Known { blocks, items, .. } = known;
        let raw: LiquidFile = file.read()?;
        let liquid = file.item("liquid", &raw.liquid, items)?;
        let most = items.def(liquid).map_or(0, |def| def.max_stack);
        let source = raw.source.as_ref();
        let source = source.map(|it| file.block("source", it, blocks));
        let source = source.transpose()?;
        let is_fluid = |id| BlockRegistry::is_fluid(blocks, id);
        file.check([
            (
                items.is_liquid(liquid) && most >= Barrel::MOST,
                "liquid",
                "expected an item with the tag liquid of which a barrel holds a stack",
            ),
            (
                source.is_none_or(is_fluid),
                "source",
                "expected water or something else that flows",
            ),
            (!raw.vessels.is_empty(), "vessels", "expected at least one"),
        ])?;
        for vessel in raw.vessels {
            let VesselFile {
                empty,
                full,
                liters,
            } = vessel;
            let vessel = Vessel::builder()
                .liquid(liquid)
                .empty(file.item("vessels.empty", &empty, items)?)
                .full(file.item("vessels.full", &full, items)?)
                .liters(liters)
                .source(source)
                .waters(raw.waters)
                .build();
            self.check(&vessel, file, items)?;
            self.push(vessel);
        }
        Ok(())
    }

    /// Leave out what the server does not know.
    fn remapped(&self, ids: &Remap<'_>) -> Self {
        Book::remapped(self, ids)
    }
}

impl Steep {
    /// Tell how many batches come of some liters and some pieces, or what is missing. Nothing
    /// may stay behind that would share its place with the output.
    pub(crate) fn batches(
        &self,
        liters: u16,
        goods: u16,
    ) -> Result<u16, BarrelStop> {
        let (_, each) = self.liquid;
        let pieces = self.goods.map_or(0, |goods| goods.count);
        if self.wet {
            let batches = liters.div_ceil(each);
            let needs = self.goods_for(liters);
            return if goods < needs {
                Err(BarrelStop::Few(needs - goods))
            } else {
                Ok(batches)
            };
        }
        if pieces == 0 {
            let batches = liters / each;
            return if batches == 0 {
                Err(BarrelStop::Thin(each - liters))
            } else {
                Ok(batches)
            };
        }
        if !goods.is_multiple_of(pieces) {
            return Err(BarrelStop::Uneven(pieces));
        }
        let batches = goods / pieces;
        match batches.saturating_mul(each).checked_sub(liters) {
            Some(missing) if missing > 0 => Err(BarrelStop::Thin(missing)),
            _ => Ok(batches),
        }
    }

    /// Tell how many pieces so many liters are good for.
    pub(crate) fn goods_for(&self, liters: u16) -> u16 {
        let (_, each) = self.liquid;
        let batches = if self.wet {
            liters.div_ceil(each)
        } else {
            liters / each
        };
        let pieces = self.goods.map_or(0, |goods| goods.count);
        batches.saturating_mul(pieces)
    }

    /// Tell whether the same barrel could mean both.
    fn overlaps(&self, other: &Self, items: &ItemRegistry) -> bool {
        self.liquid.0 == other.liquid.0
            && match (self.goods, other.goods) {
                (Some(a), Some(b)) => a.item.overlaps(b.item, items),
                (a, b) => a == b,
            }
    }
}

impl Quotable for Steep {
    /// Tell how long it takes.
    fn quote(&self, field: &str) -> Option<String> {
        Some(match field {
            "hours" => self.hours.to_string(),
            "days" => {
                (f64::from(self.hours) / crate::HOURS_PER_DAY).to_string()
            },
            _ => return None,
        })
    }
}

impl Entry for Steep {
    /// Finds the uses of a liquid.
    fn keys(&self) -> impl Iterator<Item = u16> {
        std::iter::once(self.liquid.0.0)
    }

    /// Translate everything that goes in and comes out.
    fn remapped(&self, ids: &Remap<'_>) -> Option<Self> {
        let Self {
            liquid: (liquid, liters),
            goods,
            hours,
            output: (output, count),
            wet,
        } = *self;
        let goods = match goods {
            Some(goods) => Some(goods.remapped(ids)?),
            None => None,
        };
        Some(
            Self::builder()
                .liquid(((ids.item)(liquid)?, liters))
                .goods(goods)
                .hours(hours)
                .output(((ids.item)(output)?, count))
                .wet(wet)
                .build(),
        )
    }
}

impl SteepBook {
    /// Find what comes of a liquid with these goods in it, or without any.
    pub(crate) fn find(
        &self,
        liquid: ItemId,
        goods: Option<&ItemStack>,
        content: &Content,
    ) -> Option<&Steep> {
        self.about(liquid.0).find(|it| match (it.goods, goods) {
            (Some(input), Some(goods)) => {
                input.item.accepts(*goods, &content.items)
            },
            (input, goods) => input.is_none() && goods.is_none(),
        })
    }

    /// List every use of these goods, whatever the liquid.
    pub(crate) fn with(
        &self,
        goods: &ItemStack,
        content: &Content,
    ) -> impl Iterator<Item = &Steep> {
        self.all().iter().filter(|it| {
            it.goods
                .is_some_and(|input| input.item.accepts(*goods, &content.items))
        })
    }
}

impl PackBook for SteepBook {
    const DIRECTORY: &'static str = "steeping";

    /// Add one use of a barrel.
    fn read(
        &mut self,
        file: &PackFile<'_>,
        known: Known<'_>,
    ) -> Result<(), ContentError> {
        let items = known.items;
        let raw: SteepFile = file.read()?;
        let recipes = RecipeLoader { file, items };
        let goods = raw.goods.map(|goods| recipes.input(goods, "goods"));
        // Only here liquids come about on their own.
        let liters = |part: &OutputFile, key: &str| {
            let (item, count) = recipes.stack(part, key)?;
            if !items.is_liquid(item) {
                file.check_product(&format!("{key}.item"), item, items)?;
            }
            Ok((item, count))
        };
        let output = liters(&raw.output, "output")?;
        let steep = Steep::builder()
            .liquid(liters(&raw.liquid, "liquid")?)
            .goods(goods.transpose()?)
            .hours(raw.hours.map_or(0., |hours| hours.0))
            .output(output)
            .wet(items.is_liquid(output.0))
            .build();
        let uniform = |input: RecipeInput| {
            let mut members = input.item.members(items);
            // A number and an age are all that a barrel remembers of the pieces.
            members.all(|(id, def)| {
                def.durability().is_none() && !items.is_liquid(id)
            })
        };
        // A full barrel has to do with the numbers that a stack can count.
        let each = steep.liquid.1.max(1);
        let most = if steep.wet {
            Barrel::MOST.div_ceil(each)
        } else {
            Barrel::MOST / each
        };
        let counts =
            |each: u16| u32::from(each) * u32::from(most) <= u16::MAX.into();
        file.check([
            (
                items.is_liquid(steep.liquid.0)
                    && steep.liquid.1 <= Barrel::MOST,
                "liquid",
                "expected some liters of a liquid that fit into a barrel",
            ),
            (
                steep.goods.is_none_or(uniform),
                "goods",
                "expected neither tools nor liquids",
            ),
            (
                steep.goods.is_none_or(|it| counts(it.count)),
                "goods.count",
                "expected less for a full barrel",
            ),
            (
                counts(steep.output.1),
                "output.count",
                "expected less out of a full barrel",
            ),
            (
                !steep.wet || steep.output.1 == steep.liquid.1,
                "output.count",
                "expected as many liters as go in",
            ),
            (
                steep.output.0 != steep.liquid.0,
                "output.item",
                "expected something else than what goes in",
            ),
            (
                steep.goods.is_some() || steep.hours > 0.,
                "hours",
                "expected a time without anything in the liquid",
            ),
            (
                !self.all().iter().any(|it| it.overlaps(&steep, items)),
                "goods",
                "another use takes the same in this liquid",
            ),
        ])?;
        self.push(steep);
        Ok(())
    }

    /// Leave out what the server does not know.
    fn remapped(&self, ids: &Remap<'_>) -> Self {
        Book::remapped(self, ids)
    }
}
