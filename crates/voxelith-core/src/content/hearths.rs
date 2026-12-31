//! Read what burns, what cooks over it and how long all of that takes.
use serde::Deserialize;
use typed_builder::TypedBuilder;

use super::{
    ContentError, Metal,
    blocks::Hours,
    def::Remap,
    pack::{Known, PackBook, PackFile},
    recipes::{OutputFile, RecipeLoader},
};
use crate::{
    BlockDef, BlockId, BloomeryDef, Charge, DomeDef, Ingredient, ItemId,
    RetortDef, Wall,
    charcoal::Charring,
    fire::{
        Ash, Brine, CookingPot, FireContent, ForgeDef, Hearth, HearthDef, Lamp,
        Pot,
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
    torch: LampFile,
    lamp: Option<LampFile>,
    pot: Option<PotFile>,
    forge: Option<ForgeFile>,
    charcoal: Option<CharcoalFile>,
    bloomery: Option<BloomeryFile>,
    retort: Option<RetortFile>,
    dome: Option<DomeFile>,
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
    degrees: u16,
}

/// A place for coal and metal, with a limit of its own for the coal.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ForgeFile {
    cold: String,
    lit: String,
    /// How many ingots lie in there at once.
    batch: u16,
    fuel_hours: Hours,
}

/// A furnace with its chimney.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BloomeryFile {
    cold: String,
    lit: String,
    chimney: String,
    batch: u16,
    hours: Hours,
    needs: u16,
    degrees: u16,
}

/// A furnace of refractory bricks with a casket in it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RetortFile {
    cold: String,
    lit: String,
    casket: String,
    door: String,
    walls: Vec<WallFile>,
    seal: String,
    /// The tag of everything that turns iron into steel.
    carbon: String,
    charges: Vec<ChargeFile>,
    batch: u16,
    fuel_hours: Hours,
    draft: f32,
    needs: u16,
    degrees: u16,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WallFile {
    block: String,
    breaks: f32,
    cracked: String,
}

/// A kiln of bricks that players walk into.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DomeFile {
    cold: String,
    lit: String,
    door: String,
    walls: Vec<WallFile>,
    hours: Hours,
    fuel_hours: Hours,
    draft: f32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChargeFile {
    input: OutputFile,
    #[serde(default)]
    carbon: u16,
    output: OutputFile,
    hours: Hours,
    wear: f32,
    #[serde(default)]
    glows: bool,
}

/// The piles of firewood with one bundle up to four, and what they turn into.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CharcoalFile {
    piles: [String; 4],
    lit: String,
    firewood: String,
    item: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AshFile {
    item: Option<String>,
    hours: Hours,
    most: u8,
}

/// The blocks and the items of a light share their codes.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LampFile {
    lit: String,
    spent: String,
    // Only a torch comes out of a fire.
    stick: Option<String>,
    hours: Hours,
    #[serde(default)]
    rainproof: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PotFile {
    filled: String,
    empty: String,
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
#[derive(TypedBuilder)]
struct FireLoader<'a> {
    file: &'a PackFile<'a>,
    known: Known<'a>,
    #[builder(default)]
    taken: Vec<BlockId>,
    /// Doors and bricks, which all furnaces share.
    #[builder(default)]
    masonry: Vec<BlockId>,
    /// All bricks so far. The same ones are as good in every furnace.
    #[builder(default)]
    bricks: Vec<Wall>,
}

impl FireLoader<'_> {
    /// The same limits as for the metals that melt in a fire.
    const DEGREES: &str = "expected 100 to 3000 degrees";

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
            (
                raw.torch.stick.is_some(),
                "torch.stick",
                "expected what becomes a torch in a fire",
            ),
            (
                raw.lamp.as_ref().is_none_or(|it| it.stick.is_none()),
                "lamp.stick",
                "only a torch comes out of a fire",
            ),
        ])?;
        let pit = self.hearth("pit", &raw.pit)?;
        let oven = raw.oven.as_ref();
        let oven = oven.map(|it| self.hearth("oven", it)).transpose()?;
        self.check_products()?;
        let torch = self.lamp("torch", &raw.torch)?;
        let lamp = raw.lamp.as_ref();
        let lamp = lamp.map(|it| self.lamp("lamp", it)).transpose()?;
        let ash = raw.ash.item.as_ref();
        let ash = ash.map(|it| self.item("ash.item", it)).transpose()?;
        let pot = raw.pot.as_ref().map(|it| self.pot(it)).transpose()?;
        let forge = raw.forge.as_ref();
        let forge = forge.map(|it| self.forge(it)).transpose()?;
        let charring = raw.charcoal.as_ref();
        let charring = charring.map(|it| self.charring(it)).transpose()?;
        let bloomery = raw.bloomery.as_ref();
        let bloomery = bloomery.map(|it| self.bloomery(it)).transpose()?;
        let retort = raw.retort.as_ref();
        let retort = retort.map(|it| self.retort(it)).transpose()?;
        let dome = raw.dome.as_ref();
        let dome = dome.map(|it| self.dome(it)).transpose()?;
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
            .lamp(lamp)
            .pot(pot)
            .forge(forge)
            .charring(charring)
            .bloomery(bloomery)
            .retort(retort)
            .dome(dome)
            .kiln(None)
            .build())
    }

    /// Resolve a light that burns out.
    fn lamp(
        &mut self,
        key: &str,
        raw: &LampFile,
    ) -> Result<Lamp, ContentError> {
        let [lit, spent, stick] =
            ["lit", "spent", "stick"].map(|field| format!("{key}.{field}"));
        let kindling = raw.stick.as_ref();
        Ok(Lamp::builder()
            .lit(self.block(&lit, &raw.lit)?)
            .spent(self.block(&spent, &raw.spent)?)
            .item(self.item(&lit, &raw.lit)?)
            .spent_item(self.item(&spent, &raw.spent)?)
            .stick(kindling.map(|it| self.item(&stick, it)).transpose()?)
            .hours(raw.hours.0)
            .rainproof(raw.rainproof)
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
            (
                Metal::DEGREES.contains(&raw.degrees),
                format!("{key}.degrees"),
                Self::DEGREES,
            ),
        ])?;
        let lit = self.flame(&format!("{key}.lit"), &raw.lit)?;
        Ok(HearthDef::builder()
            .cold(self.block(&format!("{key}.cold"), &raw.cold)?)
            .lit(lit)
            .batch(raw.batch)
            .cook_hours(raw.cook_hours.0)
            .preheat_hours(raw.preheat_hours.map_or(0., |hours| hours.0))
            .fuel_rate(raw.fuel_rate.unwrap_or(1.))
            .degrees(raw.degrees)
            .build())
    }

    /// Reserve a block that only a fire can make.
    fn flame(
        &mut self,
        key: &str,
        name: &str,
    ) -> Result<BlockId, ContentError> {
        let lit = self.block(key, name)?;
        // It would burn without any fuel, and never go out. What has another look, another half
        // or another form comes about without its own item as well.
        let mut items = self.known.items.iter();
        let state = self.known.blocks.def(lit).and_then(|it| it.state.as_ref());
        self.file.check([(
            !items.any(|(_, item)| item.placed() == Some(lit))
                && state.is_none(),
            key,
            "players can make this block without a fire",
        )])?;
        Ok(lit)
    }

    /// Resolve a forge, whose pieces need no time of their own.
    fn forge(&mut self, raw: &ForgeFile) -> Result<ForgeDef, ContentError> {
        self.file.check([(
            raw.batch > 0,
            "forge.batch",
            "expected room for some ingots",
        )])?;
        Ok(ForgeDef::builder()
            .cold(self.block("forge.cold", &raw.cold)?)
            .lit(self.flame("forge.lit", &raw.lit)?)
            .batch(raw.batch)
            .fuel_hours(raw.fuel_hours.0)
            .build())
    }

    /// Resolve a furnace. How much ore goes into it is up to the metal.
    fn bloomery(
        &mut self,
        raw: &BloomeryFile,
    ) -> Result<BloomeryDef, ContentError> {
        self.file.check([
            (
                // Even the smallest pieces of ore for all of them have to fit into a count.
                (1..=100).contains(&raw.batch),
                "bloomery.batch",
                "expected 1 to 100 blooms",
            ),
            (
                Metal::DEGREES.contains(&raw.needs),
                "bloomery.needs",
                Self::DEGREES,
            ),
            (
                Metal::DEGREES.contains(&raw.degrees),
                "bloomery.degrees",
                Self::DEGREES,
            ),
        ])?;
        let cold = self.block("bloomery.cold", &raw.cold)?;
        let lit = self.flame("bloomery.lit", &raw.lit)?;
        let chimney = self.beside("bloomery.chimney", &raw.chimney)?;
        let blocks = self.known.blocks;
        let stands =
            |below: BlockId| blocks.is_attached(chimney, below.into(), None);
        self.file.check([(
            stands(cold) && stands(lit),
            "bloomery.chimney",
            "expected a block that stands on both forms of the furnace",
        )])?;
        Ok(BloomeryDef::builder()
            .cold(cold)
            .lit(lit)
            .chimney(chimney)
            .batch(raw.batch)
            .hours(raw.hours.0)
            .needs(raw.needs)
            .degrees(raw.degrees)
            .build())
    }

    /// Reserve a block that helps a fire without burning itself, and require that nobody can
    /// turn it.
    fn beside(
        &mut self,
        key: &str,
        name: &str,
    ) -> Result<BlockId, ContentError> {
        let id = self.block(key, name)?;
        let def = self.known.blocks.def(id);
        let facing = def.and_then(BlockDef::facing);
        let reason = "expected a block without a facing";
        self.file.check([(facing.is_none(), key, reason)])?;
        Ok(id)
    }

    /// Resolve a furnace of refractory bricks. Everything that goes into its casket has to be
    /// something that a number is enough to remember.
    fn retort(&mut self, raw: &RetortFile) -> Result<RetortDef, ContentError> {
        let Known { blocks, items, .. } = self.known;
        let file = self.file;
        let positive = |it: f32| it.is_finite() && it > 0.;
        file.check([
            (
                (1..=RetortDef::CHARGES).contains(&raw.charges.len()),
                "retort.charges",
                "expected 1 to 4 things to bake",
            ),
            (
                (1..=1000).contains(&raw.batch),
                "retort.batch",
                "expected 1 to 1000 pieces",
            ),
            (
                positive(raw.draft),
                "retort.draft",
                "expected a positive finite number",
            ),
            (
                Metal::DEGREES.contains(&raw.needs),
                "retort.needs",
                Self::DEGREES,
            ),
            (
                Metal::DEGREES.contains(&raw.degrees),
                "retort.degrees",
                Self::DEGREES,
            ),
        ])?;
        let cold = self.block("retort.cold", &raw.cold)?;
        let lit = self.flame("retort.lit", &raw.lit)?;
        let casket = self.beside("retort.casket", &raw.casket)?;
        let stands =
            |below: BlockId| blocks.is_attached(casket, below.into(), None);
        file.check([(
            stands(cold) && stands(lit),
            "retort.casket",
            "expected a block that stands on both forms of the grate",
        )])?;
        let [door, ajar] = self.door("retort.door", &raw.door)?;
        let walls = self.walls("retort.walls", &raw.walls)?;
        let seal = self.item("retort.seal", &raw.seal)?;
        let carbon = file.tag("retort.carbon", &raw.carbon, items)?;
        let carbon = Ingredient::Tag(carbon);
        let uniform =
            |item: ItemId| items.def(item).is_some_and(|it| it.is_uniform());
        let mut charges: [Option<Charge>; RetortDef::CHARGES] =
            [None; RetortDef::CHARGES];
        for (index, raw_charge) in raw.charges.iter().enumerate() {
            let key = format!("retort.charges[{index}]");
            let loader = RecipeLoader { file, items };
            let input =
                loader.stack(&raw_charge.input, &format!("{key}.input"))?;
            let output =
                loader.output(&raw_charge.output, &format!("{key}.output"))?;
            let known = charges.iter().flatten();
            let known: Vec<_> = known.copied().collect();
            let is_carbon = items
                .def(input.0)
                .is_some_and(|it| carbon.matches(input.0, it));
            file.check([
                (
                    input.1 <= raw.batch && uniform(input.0),
                    format!("{key}.input"),
                    "expected plain pieces of which a batch fits",
                ),
                (
                    input.0 != seal && !is_carbon,
                    format!("{key}.input"),
                    "a click would mean something else with it",
                ),
                (
                    uniform(output.0),
                    format!("{key}.output"),
                    "expected plain pieces",
                ),
                (
                    positive(raw_charge.wear),
                    format!("{key}.wear"),
                    "expected a positive finite number",
                ),
                (
                    raw_charge.carbon <= input.1,
                    format!("{key}.carbon"),
                    "expected no more carbon than there are pieces",
                ),
            ])?;
            // The whole batch has to lie in the casket as one stack.
            let made = u32::from(raw.batch / input.1) * u32::from(output.1);
            let most = items.def(output.0).map_or(0, |it| it.max_stack);
            // Only what has come of it is still there to tell whether it glows.
            let mut same = known.iter().filter(|it| it.output.0 == output.0);
            file.check([
                (
                    made <= u32::from(most),
                    format!("{key}.output"),
                    "expected no more than one stack from a full casket",
                ),
                (
                    same.all(|it| it.glows == raw_charge.glows),
                    format!("{key}.glows"),
                    "another charge makes the same without this",
                ),
            ])?;
            // Nobody could tell whether the casket holds the beginning or the end.
            let clear = known.iter().all(|it| {
                it.input.0 != input.0
                    && it.output.0 != input.0
                    && it.input.0 != output.0
            });
            file.check([(
                clear && input.0 != output.0,
                key,
                "another charge has this item",
            )])?;
            if let Some(place) = charges.get_mut(index) {
                *place = Some(
                    Charge::builder()
                        .input(input)
                        .carbon(raw_charge.carbon)
                        .output(output)
                        .hours(raw_charge.hours.0)
                        .wear(raw_charge.wear)
                        .glows(raw_charge.glows)
                        .build(),
                );
            }
        }
        Ok(RetortDef::builder()
            .cold(cold)
            .lit(lit)
            .casket(casket)
            .door(door)
            .ajar(ajar)
            .walls(walls)
            .seal(seal)
            .carbon(carbon)
            .charges(charges)
            .batch(raw.batch)
            .fuel_hours(raw.fuel_hours.0)
            .draft(raw.draft)
            .needs(raw.needs)
            .degrees(raw.degrees)
            .build())
    }

    /// Resolve a kiln of bricks. What it fires is up to the blocks that stand in there.
    fn dome(&mut self, raw: &DomeFile) -> Result<DomeDef, ContentError> {
        self.file.check([(
            raw.draft.is_finite() && raw.draft > 0.,
            "dome.draft",
            "expected a positive finite number",
        )])?;
        let cold = self.block("dome.cold", &raw.cold)?;
        let lit = self.flame("dome.lit", &raw.lit)?;
        let [door, ajar] = self.door("dome.door", &raw.door)?;
        Ok(DomeDef::builder()
            .cold(cold)
            .lit(lit)
            .door(door)
            .ajar(ajar)
            .walls(self.walls("dome.walls", &raw.walls)?)
            .hours(raw.hours.0)
            .fuel_hours(raw.fuel_hours.0)
            .draft(raw.draft)
            .build())
    }

    /// Resolve the door of a furnace, shut and open.
    fn door(
        &mut self,
        key: &str,
        name: &str,
    ) -> Result<[BlockId; 2], ContentError> {
        let blocks = self.known.blocks;
        let door = self.brick(key, name)?;
        let def = blocks.def(door);
        let ajar = def.and_then(BlockDef::toggles).map(|it| blocks.kind(it));
        let above = |it: &BlockDef| {
            it.partner().is_some_and(|it| it.side == crate::Face::Up)
        };
        // Only the lower half of a shut door is an item.
        let paired = def.is_some_and(|it| above(it) && !it.no_item);
        let ajar = ajar.filter(|_| paired).ok_or_else(|| {
            let reason = "expected the lower half of a shut door that opens";
            self.file.invalid(key, reason)
        })?;
        Ok([blocks.kind(door), ajar])
    }

    /// Resolve every kind of bricks that the walls of a furnace can have.
    fn walls(
        &mut self,
        key: &str,
        raw: &[WallFile],
    ) -> Result<[Option<Wall>; Wall::GRADES], ContentError> {
        let reason = "expected 1 to 4 grades of bricks";
        let few = (1..=Wall::GRADES).contains(&raw.len());
        self.file.check([(few, key, reason)])?;
        let mut walls = [None; Wall::GRADES];
        for (index, raw) in raw.iter().enumerate() {
            let key = format!("{key}[{index}]");
            let block = self.brick(&format!("{key}.block"), &raw.block)?;
            let known = self.known.blocks.def(block);
            self.file.check([
                (
                    (0. ..=1.).contains(&raw.breaks),
                    format!("{key}.breaks"),
                    "expected a chance from 0 to 1",
                ),
                (
                    known.is_some_and(|it| it.solid && it.shape.is_full())
                        && Wall::of(&walls, block).is_none(),
                    format!("{key}.block"),
                    "expected another block that fills its cell",
                ),
            ])?;
            let cracked =
                self.brick(&format!("{key}.cracked"), &raw.cracked)?;
            let wall = Wall {
                block,
                breaks: raw.breaks,
                cracked,
            };
            let known = self.bricks.iter();
            let differs =
                known.clone().any(|it| it.block == block && *it != wall);
            let whole = known
                .chain([&wall])
                .any(|it| it.block == cracked || it.cracked == block);
            self.file.check([
                (
                    !differs,
                    key.clone(),
                    "another furnace says something else about these bricks",
                ),
                (
                    !whole,
                    format!("{key}.cracked"),
                    "cracked bricks cannot stand in a wall as whole ones",
                ),
            ])?;
            self.bricks.push(wall);
            if let Some(slot) = walls.get_mut(index) {
                *slot = Some(wall);
            }
        }
        Ok(walls)
    }

    /// Reserve a part of the walls, which other furnaces may have in theirs.
    fn brick(
        &mut self,
        key: &str,
        name: &str,
    ) -> Result<BlockId, ContentError> {
        let id = self.file.block(key, name, self.known.blocks)?;
        if !self.masonry.contains(&id) {
            self.block(key, name)?;
            self.masonry.push(id);
        }
        Ok(id)
    }

    /// Resolve the piles of firewood and what they turn into.
    fn charring(
        &mut self,
        raw: &CharcoalFile,
    ) -> Result<Charring, ContentError> {
        let mut piles = [BlockId::AIR; 4];
        for (index, (pile, name)) in
            piles.iter_mut().zip(&raw.piles).enumerate()
        {
            *pile = self.block(&format!("charcoal.piles[{index}]"), name)?;
        }
        let firewood = self.item("charcoal.firewood", &raw.firewood)?;
        let placed = self.known.items.def(firewood);
        let placed = placed.and_then(crate::ItemDef::placed);
        self.file.check([(
            piles.first().copied() == placed,
            "charcoal.firewood",
            "expected the item that places the first pile",
        )])?;
        Ok(Charring::builder()
            .piles(piles)
            .lit(self.flame("charcoal.lit", &raw.lit)?)
            .firewood(firewood)
            .charcoal(self.item("charcoal.item", &raw.item)?)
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
                if later.nth(items.len()).is_some() {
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
        Ok(CookingPot::builder()
            .filled(self.item("pot.filled", &raw.filled)?)
            .empty(self.item("pot.empty", &raw.empty)?)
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
        let loader = FireLoader::builder().file(file).known(known).build();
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
            torch,
            lamp,
            pot,
            forge,
            charring,
            bloomery,
            retort,
            dome,
            kiln: _,
        } = &mut fires;
        *pit = pit.remapped(ids)?;
        *oven = oven.and_then(|oven| oven.remapped(ids));
        *ash = ash.and_then(ids.item);
        *torch = torch.remapped(ids)?;
        *lamp = lamp.and_then(|lamp| lamp.remapped(ids));
        *pot = pot.and_then(|pot| pot.remapped(ids));
        *forge = forge.and_then(|forge| forge.remapped(ids));
        *charring = charring.and_then(|charring| charring.remapped(ids));
        *bloomery = bloomery.and_then(|it| it.remapped(ids));
        *retort = retort.and_then(|it| it.remapped(ids));
        *dome = dome.and_then(|it| it.remapped(ids));
        Some(fires)
    }
}

impl Lamp {
    /// Translate both forms and what becomes the light, of which none can be missing.
    fn remapped(mut self, ids: &Remap<'_>) -> Option<Self> {
        let Self {
            lit,
            spent,
            item,
            spent_item,
            stick,
            hours: _,
            rainproof: _,
        } = &mut self;
        for block in [lit, spent] {
            *block = (ids.block)(*block)?;
        }
        for item in [item, spent_item].into_iter().chain(stick) {
            *item = (ids.item)(*item)?;
        }
        Some(self)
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
            degrees: _,
        } = &mut self;
        for block in [cold, lit] {
            *block = (ids.block)(*block)?;
        }
        Some(self)
    }
}

impl ForgeDef {
    /// Translate both forms, of which none makes sense without the other.
    fn remapped(mut self, ids: &Remap<'_>) -> Option<Self> {
        let Self {
            cold,
            lit,
            batch: _,
            fuel_hours: _,
        } = &mut self;
        for block in [cold, lit] {
            *block = (ids.block)(*block)?;
        }
        Some(self)
    }
}

impl BloomeryDef {
    /// Translate all blocks, of which none can be missing.
    fn remapped(mut self, ids: &Remap<'_>) -> Option<Self> {
        let Self {
            cold,
            lit,
            chimney,
            batch: _,
            hours: _,
            needs: _,
            degrees: _,
        } = &mut self;
        for block in [cold, lit, chimney] {
            *block = (ids.block)(*block)?;
        }
        Some(self)
    }
}

impl RetortDef {
    /// Translate everything but the grades of bricks and the charges, which can be missing.
    fn remapped(mut self, ids: &Remap<'_>) -> Option<Self> {
        let Self {
            cold,
            lit,
            casket,
            door,
            ajar,
            walls,
            seal,
            // Groups are the same everywhere.
            carbon: _,
            charges,
            batch: _,
            fuel_hours: _,
            draft: _,
            needs: _,
            degrees: _,
        } = &mut self;
        for block in [cold, lit, casket, door, ajar] {
            *block = (ids.block)(*block)?;
        }
        *seal = (ids.item)(*seal)?;
        for wall in walls {
            *wall = wall.and_then(|wall| wall.remapped(ids));
        }
        for charge in charges {
            *charge = charge.and_then(|it| {
                let input = ((ids.item)(it.input.0)?, it.input.1);
                let output = ((ids.item)(it.output.0)?, it.output.1);
                Some(Charge {
                    input,
                    output,
                    ..it
                })
            });
        }
        Some(self)
    }
}

impl Wall {
    /// Translate the bricks and what is left of them.
    fn remapped(self, ids: &Remap<'_>) -> Option<Self> {
        let Self {
            block,
            breaks,
            cracked,
        } = self;
        Some(Self {
            block: (ids.block)(block)?,
            breaks,
            cracked: (ids.block)(cracked)?,
        })
    }
}

impl DomeDef {
    /// Translate everything but the kinds of bricks, which can be missing.
    fn remapped(mut self, ids: &Remap<'_>) -> Option<Self> {
        let Self {
            cold,
            lit,
            door,
            ajar,
            walls,
            hours: _,
            fuel_hours: _,
            draft: _,
        } = &mut self;
        for block in [cold, lit, door, ajar] {
            *block = (ids.block)(*block)?;
        }
        for wall in walls {
            *wall = wall.and_then(|wall| wall.remapped(ids));
        }
        Some(self)
    }
}

impl Charring {
    /// Translate every pile and both materials, of which none can be missing.
    fn remapped(mut self, ids: &Remap<'_>) -> Option<Self> {
        let Self {
            piles,
            lit,
            firewood,
            charcoal,
        } = &mut self;
        for block in piles.iter_mut().chain([lit]) {
            *block = (ids.block)(*block)?;
        }
        for item in [firewood, charcoal] {
            *item = (ids.item)(*item)?;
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
            hours: _,
            portion_hours: _,
            brine,
        } = &mut self;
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
