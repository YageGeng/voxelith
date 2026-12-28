//! Read what burns, what cooks over it and how long all of that takes.
use serde::Deserialize;

use super::{
    ContentError,
    blocks::Hours,
    def::Remap,
    pack::{Known, PackBook, PackFile},
};
use crate::{
    BlockDef, BlockId, ItemId,
    fire::{
        Ash, Brine, CookingPot, FireContent, Hearth, HearthDef, Pot, Torch,
    },
};

/// Every fire of the game. All packs together have one such file, like for the kiln.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FireFile {
    pit: HearthFile,
    oven: Option<HearthFile>,
    fuel_hours: Hours,
    ash: AshFile,
    torch: TorchFile,
    pot: Option<PotFile>,
}

/// One place for fuel and food, cold and burning.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HearthFile {
    cold: String,
    lit: String,
    batch: u16,
    cook_hours: Hours,
    preheat_hours: Option<Hours>,
    fuel_rate: Option<f32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AshFile {
    item: Option<String>,
    hours: Hours,
    most: u8,
}

/// The blocks and the items of a torch share their codes.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TorchFile {
    lit: String,
    spent: String,
    stick: String,
    hours: Hours,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PotFile {
    filled: String,
    empty: String,
    water: String,
    hours: Hours,
    portion_hours: Hours,
    brine: Option<BrineFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BrineFile {
    pot: String,
    salt: String,
    count: u16,
    hours: Hours,
}

/// Resolve one file, and remember which blocks already stand for something.
struct FireLoader<'a> {
    file: &'a PackFile<'a>,
    known: Known<'a>,
    taken: Vec<BlockId>,
}

impl FireLoader<'_> {
    /// Resolve every part. The kiln has a file of its own and joins later.
    fn load(mut self) -> Result<FireContent, ContentError> {
        let raw: FireFile = self.file.read()?;
        self.file.check([
            (
                raw.pit.preheat_hours.is_none(),
                "pit.preheat_hours",
                "only an oven has to get hot first",
            ),
            (
                raw.pit.fuel_rate.is_none(),
                "pit.fuel_rate",
                "fuel counts in hours of a fire pit",
            ),
        ])?;
        let pit = self.hearth("pit", &raw.pit)?;
        let oven = raw.oven.as_ref();
        let oven = oven.map(|it| self.hearth("oven", it)).transpose()?;
        self.check_products()?;
        let TorchFile {
            lit,
            spent,
            stick,
            hours,
        } = &raw.torch;
        let torch = Torch::builder()
            .lit(self.block("torch.lit", lit)?)
            .spent(self.block("torch.spent", spent)?)
            .item(self.item("torch.lit", lit)?)
            .spent_item(self.item("torch.spent", spent)?)
            .stick(self.item("torch.stick", stick)?)
            .hours(hours.0)
            .build();
        let ash = raw.ash.item.as_ref();
        let ash = ash.map(|it| self.item("ash.item", it)).transpose()?;
        let pot = raw.pot.as_ref().map(|it| self.pot(it)).transpose()?;
        Ok(FireContent::builder()
            .pit(pit)
            .oven(oven)
            .fuel_hours(raw.fuel_hours.0)
            .ash(Ash {
                item: ash,
                hours: raw.ash.hours.0,
                most: raw.ash.most,
            })
            .torch(torch)
            .pot(pot)
            .kiln(None)
            .build())
    }

    /// Resolve a fire pit or an oven.
    fn hearth(
        &mut self,
        key: &str,
        raw: &HearthFile,
    ) -> Result<HearthDef, ContentError> {
        self.file.check([
            (
                raw.batch > 0,
                format!("{key}.batch"),
                "expected room for some food",
            ),
            (
                raw.fuel_rate
                    .is_none_or(|rate| rate.is_finite() && rate > 0.),
                format!("{key}.fuel_rate"),
                "expected a positive finite rate",
            ),
        ])?;
        let lit = self.block(&format!("{key}.lit"), &raw.lit)?;
        // It would burn without any fuel, and never go out. What has another look, another half
        // or another form comes about without its own item as well.
        let mut items = self.known.items.iter();
        let state = self.known.blocks.def(lit).and_then(|it| it.state.as_ref());
        self.file.check([(
            !items.any(|(_, item)| item.placed() == Some(lit))
                && state.is_none(),
            format!("{key}.lit"),
            "players can make this block without a fire",
        )])?;
        Ok(HearthDef::builder()
            .cold(self.block(&format!("{key}.cold"), &raw.cold)?)
            .lit(lit)
            .batch(raw.batch)
            .cook_hours(raw.cook_hours.0)
            .preheat_hours(raw.preheat_hours.map_or(0., |hours| hours.0))
            .fuel_rate(raw.fuel_rate.unwrap_or(1.))
            .build())
    }

    /// Refuse food that turns into itself over a fire, sooner or later. Nobody could ever
    /// tell what has become of it.
    fn check_products(&self) -> Result<(), ContentError> {
        let items = self.known.items;
        for kind in [Hearth::Pit, Hearth::Oven] {
            for (id, _) in items.iter() {
                let next = |id: &ItemId| kind.product(items.def(*id)?);
                let mut later = std::iter::successors(next(&id), next);
                // A chain without any end goes on for longer than there are items.
                if later.nth(items.iter().count()).is_some() {
                    let code = &items.def(id).expect("listed item").code;
                    let reason = format!("{code} never gets done");
                    return Err(self.file.invalid(".", reason));
                }
            }
        }
        Ok(())
    }

    /// Resolve the pot with everything that can be in it.
    fn pot(&self, raw: &PotFile) -> Result<CookingPot, ContentError> {
        let blocks = self.known.blocks;
        let brine = raw.brine.as_ref().map(|brine| {
            let salt = self.item("pot.brine.salt", &brine.salt)?;
            let def = self.known.items.def(salt).expect("resolved item");
            self.file.check([(
                (1..=def.max_stack.min(Pot::DRY_MAX)).contains(&brine.count),
                "pot.brine.count",
                "expected a nonempty stack that fits into a pot",
            )])?;
            Ok::<_, ContentError>(
                Brine::builder()
                    .pot(self.item("pot.brine.pot", &brine.pot)?)
                    .salt(salt)
                    .count(brine.count)
                    .hours(brine.hours.0)
                    .build(),
            )
        });
        let water = self.file.block("pot.water", &raw.water, blocks)?;
        self.file.check([(
            blocks.def(water).is_some_and(|block| block.fluid),
            "pot.water",
            "only a fluid fills a pot",
        )])?;
        Ok(CookingPot::builder()
            .filled(self.item("pot.filled", &raw.filled)?)
            .empty(self.item("pot.empty", &raw.empty)?)
            .water(water)
            .hours(raw.hours.0)
            .portion_hours(raw.portion_hours.0)
            .brine(brine.transpose()?)
            .build())
    }

    /// Find something that comes out of a fire or goes into it.
    fn item(&self, key: &str, name: &str) -> Result<ItemId, ContentError> {
        self.file.product(key, name, self.known.items)
    }

    /// Reserve a block for one state of one fire, because it alone tells what burns.
    fn block(
        &mut self,
        key: &str,
        name: &str,
    ) -> Result<BlockId, ContentError> {
        let id = self.file.block(key, name, self.known.blocks)?;
        let kiln = self.known.blocks.def(id).is_some_and(BlockDef::is_kiln);
        self.file.check([
            (
                !self.taken.contains(&id),
                key,
                "another fire already shows this block",
            ),
            (!kiln, key, "a kiln already shows this block"),
        ])?;
        self.taken.push(id);
        Ok(id)
    }
}

impl PackBook for Option<FireContent> {
    const DIRECTORY: &'static str = "hearths";

    /// Read the only description of fire that all packs may have together.
    fn read(
        &mut self,
        file: &PackFile<'_>,
        known: Known<'_>,
    ) -> Result<(), ContentError> {
        if self.is_some() {
            let reason = "there can be only one file about fires";
            return Err(file.invalid(".", reason));
        }
        let loader = FireLoader {
            file,
            known,
            taken: Vec::new(),
        };
        *self = Some(loader.load()?);
        Ok(())
    }

    /// Nothing burns without the pit and the torch. The others can be missing. The content
    /// links the kiln again.
    fn remapped(&self, ids: &Remap<'_>) -> Self {
        let mut fires = (*self)?;
        let FireContent {
            pit,
            oven,
            fuel_hours: _,
            ash:
                Ash {
                    item: ash,
                    hours: _,
                    most: _,
                },
            torch:
                Torch {
                    lit,
                    spent,
                    item,
                    spent_item,
                    stick,
                    hours: _,
                },
            pot,
            kiln: _,
        } = &mut fires;
        *pit = pit.remapped(ids)?;
        *oven = oven.and_then(|oven| oven.remapped(ids));
        *ash = ash.and_then(ids.item);
        for block in [lit, spent] {
            *block = (ids.block)(*block)?;
        }
        for item in [item, spent_item, stick] {
            *item = (ids.item)(*item)?;
        }
        *pot = pot.and_then(|pot| pot.remapped(ids));
        Some(fires)
    }
}

impl HearthDef {
    /// Translate both forms, of which none makes sense without the other.
    fn remapped(mut self, ids: &Remap<'_>) -> Option<Self> {
        let Self {
            cold,
            lit,
            batch: _,
            cook_hours: _,
            preheat_hours: _,
            fuel_rate: _,
        } = &mut self;
        for block in [cold, lit] {
            *block = (ids.block)(*block)?;
        }
        Some(self)
    }
}

impl CookingPot {
    /// Translate the pot, which can do without the salt.
    fn remapped(mut self, ids: &Remap<'_>) -> Option<Self> {
        let Self {
            filled,
            empty,
            water,
            hours: _,
            portion_hours: _,
            brine,
        } = &mut self;
        *water = (ids.block)(*water)?;
        for item in [filled, empty] {
            *item = (ids.item)(*item)?;
        }
        *brine = brine.and_then(|brine| brine.remapped(ids));
        Some(self)
    }
}

impl Brine {
    /// Translate the pot with salt water and what is left in it.
    fn remapped(mut self, ids: &Remap<'_>) -> Option<Self> {
        let Self {
            pot,
            salt,
            count: _,
            hours: _,
        } = &mut self;
        for item in [pot, salt] {
            *item = (ids.item)(*item)?;
        }
        Some(self)
    }
}
