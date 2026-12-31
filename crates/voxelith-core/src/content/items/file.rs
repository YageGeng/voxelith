//! Read one item file, whose references may name any other item.
use std::time::Duration;

use serde::{
    Deserialize,
    de::{IntoDeserializer, value},
};

use super::{
    Angling, Bait, BowDef, Crucible, FoodDef, FoodKind, Garment, Gear, Heat,
    ItemDef, ItemGrip, ItemId, ItemRegistry, Junk, MealVessel, Pan, Panful,
    ToolDef, ToolKind, WeaponDef,
    angling::AnglingFile,
    food::{FoodFile, VesselFile},
    garment::GarmentFile,
    gear::{BowFile, LookFile, Shield, SwordDef, ToolFile},
    panning::{PanFile, PanfulFile},
};
use crate::{
    BlockRegistry, Coal, Dye, Embers, Fertilizer, Pot, ShapeBox,
    content::{
        BlockModel, ContentError, DisplayScale, DisplaySize, ItemDisplay,
        ItemModel, Metal,
        blocks::Hours,
        card::ModelLimits,
        model::{ModelFile, Textures},
        pack::PackFile,
        recipes::OutputFile,
        variants::{Template, Variants},
    },
    shape::{ModelKind, ShapeFile},
};

/// What a fuel for metal does in a forge or in a furnace.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CoalFile {
    hours: Hours,
    burns: u16,
    rests: u16,
    blown: u16,
}

impl CoalFile {
    /// Refuse temperatures that make no sense together.
    fn resolve(self, file: &PackFile<'_>) -> Result<Coal, ContentError> {
        let Self {
            hours,
            burns,
            rests,
            blown,
        } = self;
        file.check([
            (
                Metal::DEGREES.contains(&burns),
                "coal.burns",
                "expected 100 to 3000 degrees",
            ),
            (
                (*Metal::DEGREES.start()..=burns).contains(&rests),
                "coal.rests",
                "expected 100 degrees up to the heat of a crucible",
            ),
            (
                (rests..=burns).contains(&blown),
                "coal.blown",
                "expected a heat between that at rest and that of a crucible",
            ),
        ])?;
        Ok(Coal {
            hours: hours.0,
            embers: Embers {
                burns,
                rests,
                blown,
            },
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ItemFile {
    pub(super) code: String,
    // Only a missing list denotes a single item. Explicit null is malformed.
    #[serde(default, deserialize_with = "PackFile::present")]
    variants: Option<Variants>,
    texture: String,
    // Model textures are independent of the required flat inventory icon.
    #[serde(default, deserialize_with = "ShapeFile::deserialize_model")]
    model: Option<ShapeFile>,
    // Boxes stay straight. Turned cards add what sticks out, such as loose stalks.
    cards: Option<String>,
    textures: Option<Textures>,
    #[serde(default)]
    grip: ItemGrip,
    // Without a size, tools keep that of their model and all others are equally long.
    display_size: Option<DisplaySize>,
    #[serde(default)]
    display_scale: DisplayScale,
    // Existing item files need no declaration when they belong to no group.
    #[serde(default)]
    tags: Vec<String>,
    max_stack: Option<u16>,
    tool: Option<ToolFile>,
    // Each of these five belongs to one kind of tool, which cannot do without it.
    weapon: Option<WeaponDef>,
    sword: Option<SwordDef>,
    shield: Option<Shield>,
    bow: Option<BowFile>,
    angling: Option<AnglingFile>,
    food: Option<FoodFile>,
    garment: Option<GarmentFile>,
    fuel_hours: Option<Hours>,
    coal: Option<CoalFile>,
    crucible: Option<u16>,
    // The corners of a box in the cell of the model, like those of the model itself.
    metal: Option<[u8; 6]>,
    cooks_into: Option<String>,
    bakes_into: Option<String>,
    boils_into: Option<String>,
    seasoning: Option<f32>,
    fertilizer: Option<Fertilizer>,
    bait: Option<Bait>,
    holds: Option<VesselFile>,
    pan: Option<PanFile>,
    panful: Option<PanfulFile>,
    places: Option<String>,
    crushes: Option<OutputFile>,
    contains: Option<OutputFile>,
    // The color that this gives, and whether anything gives its color to this.
    dye: Option<String>,
    #[serde(default)]
    dyeable: bool,
}

impl Template for ItemFile {
    /// Borrow the code of the item.
    fn code(&self) -> &str {
        &self.code
    }

    /// Lend the variants of the item.
    fn variants(&self) -> Option<&Variants> {
        self.variants.as_ref()
    }
}

impl ItemFile {
    /// What anything on a hook needs, and the bare hook as well.
    const BAIT: &str = "expected a speed of 0.01 to 100 and a fish that bites";

    /// Check every value that needs no other file, and the fields against each other.
    fn check(
        &self,
        file: &PackFile<'_>,
        max_stack: u16,
    ) -> Result<(), ContentError> {
        let (tool, garment) = (self.tool.as_ref(), self.garment.as_ref());
        file.check([
            (
                tool.is_none_or(|it| it.kind == ToolKind::Rope)
                    || max_stack == 1,
                "max_stack",
                "only ropes stack, and no other tools",
            ),
            (
                garment.is_none() || max_stack == 1 && tool.is_none(),
                "garment",
                "clothes are no tools and do not stack",
            ),
            (
                garment.is_some() || !self.dyeable,
                "dyeable",
                "only clothes and armor take a color",
            ),
            (
                self.dye.is_none() || !self.dyeable,
                "dye",
                "nothing gives a color and takes one",
            ),
            (max_stack > 0, "max_stack", "expected positive stack limit"),
            // The drawing hand reaches for the string of a bow in its usual size.
            (
                self.bow.is_none() || self.display_size.is_none(),
                "display_size",
                "a bow always has the size of its model",
            ),
            (
                self.bow.is_none()
                    || self.display_scale == DisplayScale::default(),
                "display_scale",
                "a bow always has the size of its model",
            ),
            (
                self.cards.is_none() || self.model.is_some(),
                "cards",
                "expected a model for cards",
            ),
            (
                tool.is_none_or(|it| it.speed.is_finite() && it.speed > 0.),
                "tool.speed",
                "expected positive finite speed",
            ),
            (
                tool.is_none_or(|it| it.durability > 0),
                "tool.durability",
                "expected positive durability",
            ),
            (
                tool.is_none_or(ToolFile::sweeps),
                "tool.sweep",
                "expected an odd number up to 5 on a hoe or a sickle",
            ),
            (
                self.seasoning.is_none_or(|it| it.is_finite() && it >= 0.),
                "seasoning",
                "expected a finite nonnegative value",
            ),
            (
                self.seasoning.is_none() || self.food.is_none(),
                "seasoning",
                "food goes into a pot as itself",
            ),
            (
                self.fertilizer.is_none_or(|it| it.is_useful()),
                "fertilizer",
                "expected finite nonnegative values that fit on farmland",
            ),
            (self.bait.is_none_or(|it| it.is_valid()), "bait", Self::BAIT),
            (
                self.crucible
                    .is_none_or(|units| units > 0 && max_stack == 1),
                "crucible",
                "expected some units, and no stack of crucibles",
            ),
            (
                self.metal.is_none()
                    || self.crucible.is_some() && self.model.is_some(),
                "metal",
                "expected a crucible with a model",
            ),
            (
                self.metal.is_none_or(|[x, y, z, u, v, w]| {
                    x < u && y < v && z < w && u.max(v).max(w) <= 16
                }),
                "metal",
                "expected a box within the cell",
            ),
        ])?;
        self.check_pan(file, max_stack)
    }

    /// Check whatever a pan is, empty or full.
    fn check_pan(
        &self,
        file: &PackFile<'_>,
        max_stack: u16,
    ) -> Result<(), ContentError> {
        let (pan, panful) = (self.pan.as_ref(), self.panful.as_ref());
        // Both the wear and the hand belong to the washing alone.
        let single =
            max_stack == 1 && self.tool.is_none() && self.garment.is_none();
        file.check([
            (
                pan.is_none() && panful.is_none() || self.model.is_some(),
                "model",
                "expected a body for a pan in both hands",
            ),
            (
                pan.is_none() || single && panful.is_none(),
                "pan",
                "expected nothing but an empty pan, which does not stack",
            ),
            (
                pan.is_none_or(|it| (0.1..=600.).contains(&it.seconds)),
                "pan.seconds",
                "expected 0.1 to 600 seconds",
            ),
            (
                pan.is_none_or(|it| (0. ..=1000.).contains(&it.satiety)),
                "pan.satiety",
                "expected 0 to 1000",
            ),
            (
                pan.is_none_or(|it| !it.loads.is_empty()),
                "pan.loads",
                "expected something to wash",
            ),
            (
                panful.is_none() || single,
                "panful",
                "expected no tool and no garment, and no stack of them",
            ),
            (
                panful.is_none_or(|it| it.stretches > 0),
                "panful.stretches",
                "expected at least one",
            ),
            (
                panful.is_none_or(|it| {
                    it.finds.values().all(|&it| 0. < it && it <= 1.)
                }),
                "panful.finds",
                "expected chances above 0 and up to 1",
            ),
        ])
    }
}

/// Resolve one file, once all blocks and items have IDs.
pub(super) struct ItemLoader<'a> {
    pub(super) file: &'a PackFile<'a>,
    pub(super) blocks: &'a BlockRegistry,
    pub(super) items: &'a mut ItemRegistry,
}

impl ItemLoader<'_> {
    /// Resolve every part of the file. What its products are in turn is still open.
    pub(super) fn load(
        mut self,
        mut raw: ItemFile,
    ) -> Result<ItemDef, ContentError> {
        // Only an omitted limit may inherit the tool default.
        let single = raw.tool.is_some()
            || raw.garment.is_some()
            || raw.pan.is_some()
            || raw.panful.is_some()
            || raw.crucible.is_some();
        let max_stack = raw.max_stack.unwrap_or(if single { 1 } else { 64 });
        raw.check(self.file, max_stack)?;
        let tool = self.tool(&mut raw)?;
        let model = self.model(&mut raw)?;
        let tags = self.items.intern_tags(self.file, &raw.tags)?;
        let (file, items) = (self.file, &*self.items);
        let link = |key: &str, name: &Option<String>| {
            let name = name.as_deref();
            name.map(|name| file.item(key, name, items)).transpose()
        };
        let heat = Heat {
            cooks_into: link("cooks_into", &raw.cooks_into)?,
            bakes_into: link("bakes_into", &raw.bakes_into)?,
            boils_into: link("boils_into", &raw.boils_into)?,
        };
        let food =
            raw.food.map(|food| food.resolve(file, items)).transpose()?;
        let holds = raw.holds.map(|VesselFile { meal, portions }| {
            let meal = file.item("holds.meal", &meal, items)?;
            Ok::<_, ContentError>(MealVessel { meal, portions })
        });
        let pan = raw.pan.map(|pan| self.pan(pan)).transpose()?;
        let panful = raw.panful.map(|load| self.panful(load)).transpose()?;
        let crushes = raw.crushes.as_ref();
        let crushes = crushes.map(|it| it.resolve("crushes", file, items));
        let contains = raw.contains.as_ref();
        let contains = contains.map(|it| it.resolve("contains", file, items));
        // The variants of a file fill in their colors, so only now it has to be one.
        let dye = raw.dye.as_deref().map(|name| {
            Dye::deserialize(name.into_deserializer())
                .map_err(|e: value::Error| file.invalid("dye", e.to_string()))
        });
        let places = raw.places.as_ref();
        let places = places.map(|it| file.block("places", it, self.blocks));
        Ok(ItemDef::builder()
            .code(file.code(&raw.code))
            .texture(file.texture("texture", &raw.texture)?)
            .model(model)
            .grip(raw.grip)
            .display(ItemDisplay::resolve(
                raw.display_size,
                raw.display_scale,
                file,
            )?)
            .tags(tags)
            .max_stack(max_stack)
            .tool(tool)
            .food(food)
            .garment(raw.garment.map(|it| it.resolve(file)).transpose()?)
            .fuel_hours(raw.fuel_hours.map(|hours| hours.0))
            .coal(raw.coal.map(|it| it.resolve(file)).transpose()?)
            .crucible(raw.crucible.map(|units| Crucible {
                units,
                metal: raw.metal.map(|[x, y, z, u, v, w]| ShapeBox {
                    min: [x, y, z],
                    max: [u, v, w],
                }),
            }))
            .heat(heat)
            .seasoning(raw.seasoning)
            .fertilizer(raw.fertilizer)
            .bait(raw.bait)
            .holds(holds.transpose()?)
            .pan(pan)
            .panful(panful)
            .places(places.transpose()?)
            .crushes(crushes.transpose()?)
            .contains(contains.transpose()?)
            .dye(dye.transpose()?)
            .dyeable(raw.dyeable)
            .build())
    }

    /// Resolve what an empty pan can be filled with.
    fn pan(&self, raw: PanFile) -> Result<Pan, ContentError> {
        let loads = raw.loads.iter().map(|(name, full)| {
            let key = format!("pan.loads.{name}");
            let item = self.file.item(key.clone(), name, self.items)?;
            Ok((item, self.file.item(key, full, self.items)?))
        });
        let loads = loads.collect::<Result<Box<[_]>, ContentError>>()?;
        self.file
            .check_unique("pan.loads", loads.iter().map(|it| it.0))?;
        Ok(Pan {
            stretch: Duration::from_secs_f32(raw.seconds),
            satiety: raw.satiety,
            loads,
        })
    }

    /// Resolve what a full pan has in it.
    fn panful(&self, raw: PanfulFile) -> Result<Panful, ContentError> {
        let finds = raw.finds.iter().map(|(name, &chance)| {
            let key = format!("panful.finds.{name}");
            Ok((self.file.item(key, name, self.items)?, chance))
        });
        let finds = finds.collect::<Result<Box<[_]>, ContentError>>()?;
        self.file
            .check_unique("panful.finds", finds.iter().map(|it| it.0))?;
        Ok(Panful {
            stretches: raw.stretches,
            leaves: self.file.item("panful.leaves", &raw.leaves, self.items)?,
            finds,
        })
    }

    /// Join a tool with what only its kind has. Nothing may be left over in the end.
    fn tool(
        &mut self,
        raw: &mut ItemFile,
    ) -> Result<Option<ToolDef>, ContentError> {
        let file = self.file;
        let gear = match raw.tool.map(|tool| tool.kind) {
            None => None,
            // Every kind is spelled out, so that a new one has to tell here what else it has.
            Some(
                kind @ (ToolKind::Pickaxe
                | ToolKind::Axe
                | ToolKind::Shovel
                | ToolKind::Knife
                | ToolKind::Firestarter
                | ToolKind::Hoe
                | ToolKind::Hammer
                | ToolKind::Rope
                | ToolKind::Saw
                | ToolKind::Chisel
                | ToolKind::Sickle
                | ToolKind::Shears
                | ToolKind::Prospector),
            ) => Some(Gear::Plain(kind)),
            Some(ToolKind::Sword) => {
                let sword = raw.sword.take().filter(|it| it.is_valid());
                let sword = sword.ok_or_else(|| {
                    let reason = "expected damage, a reach of up to 3.5 blocks and 0.1 to 10 seconds";
                    file.invalid("sword", reason)
                });
                Some(Gear::Sword(sword?))
            },
            Some(ToolKind::Spear) => {
                let weapon = raw.weapon.take().filter(|it| it.hurts());
                let weapon = weapon.ok_or_else(|| {
                    file.invalid("weapon", "expected positive finite damage")
                });
                Some(Gear::Spear(weapon?))
            },
            Some(ToolKind::Shield) => {
                let shield = raw.shield.take().filter(|it| it.is_valid());
                let shield = shield.ok_or_else(|| {
                    let reason =
                        "expected to stop more when the shield is raised";
                    file.invalid("shield", reason)
                });
                Some(Gear::Shield(shield?))
            },
            Some(ToolKind::Bow) => {
                let bow = raw.bow.take().filter(BowFile::is_valid);
                let bow = bow.ok_or_else(|| {
                    let reason =
                        "expected a bow that shoots better the longer it is drawn";
                    file.invalid("bow", reason)
                });
                Some(self.bow(bow?)?)
            },
            Some(ToolKind::Rod) => {
                let line = raw.angling.take();
                let line = line.ok_or_else(|| {
                    file.invalid("angling", "expected what a rod brings up")
                });
                Some(Gear::Rod(Box::new(self.angling(line?)?)))
            },
        };
        file.check([
            (raw.weapon.is_none(), "weapon", "expected a spear"),
            (raw.sword.is_none(), "sword", "expected a sword"),
            (raw.shield.is_none(), "shield", "expected a shield"),
            (raw.bow.is_none(), "bow", "expected a bow"),
            (raw.angling.is_none(), "angling", "expected a rod"),
        ])?;
        Ok(raw.tool.zip(gear).map(|(tool, gear)| {
            ToolDef::builder()
                .gear(gear)
                .tier(tool.tier)
                .speed(tool.speed)
                .durability(tool.durability)
                .sweep(tool.sweep.unwrap_or(1))
                .build()
        }))
    }

    /// Resolve what hangs on a line in the end.
    fn angling(&self, raw: AnglingFile) -> Result<Angling, ContentError> {
        let file = self.file;
        let AnglingFile {
            seconds,
            bare,
            fish,
            junk,
            float,
        } = raw;
        file.check([
            (
                (0.1..=600.).contains(&seconds),
                "angling.seconds",
                "expected 0.1 to 600 seconds",
            ),
            (bare.is_valid(), "angling.bare", ItemFile::BAIT),
            (
                (0. ..=1.).contains(&junk.chance)
                    && junk.items.values().all(|&share| share > 0)
                    && (junk.chance == 0. || !junk.items.is_empty()),
                "angling.junk",
                "expected a chance of 0 to 1 and items with positive shares",
            ),
        ])?;
        let link = |key: &str, name: &str| {
            file.item(format!("angling.{key}"), name, self.items)
        };
        let items = junk.items.iter().map(|(name, &share)| {
            Ok((link(&format!("junk.items.{name}"), name)?, share))
        });
        let items = items.collect::<Result<Box<[_]>, ContentError>>()?;
        file.check_unique("angling.junk.items", items.iter().map(|it| it.0))?;
        let junk = Junk {
            chance: junk.chance,
            items,
        };
        Ok(Angling::builder()
            .seconds(seconds)
            .bare(bare)
            .fish([
                link("fish.small", &fish.small)?,
                link("fish.medium", &fish.medium)?,
                link("fish.large", &fish.large)?,
            ])
            .junk(junk)
            .float(self.look("angling.float", float)?)
            .build())
    }

    /// Resolve how one part of some gear looks, which nothing can do without a body.
    fn look(
        &self,
        key: &str,
        raw: LookFile,
    ) -> Result<ItemModel, ContentError> {
        let shape = raw.model.filter(|it| !it.shape.boxes().is_empty());
        let shape = shape.ok_or_else(|| {
            let reason = "expected a model with at least one box";
            self.file.invalid(format!("{key}.model"), reason)
        })?;
        self.shaped(shape, &raw.textures, raw.cards)
    }

    /// Resolve how a bow shoots, and how it looks at each stage of its draw.
    fn bow(&mut self, raw: BowFile) -> Result<Gear, ContentError> {
        let stages = raw.drawn.into_iter().enumerate();
        let drawn = stages
            .map(|(stage, it)| self.look(&format!("bow.drawn[{stage}]"), it));
        let drawn = drawn.collect::<Result<_, _>>()?;
        let tag = std::slice::from_ref(&raw.arrows);
        let tags = self.items.intern_tags(self.file, tag)?;
        let bow = BowDef::builder()
            .arrows(*tags.first().expect("one tag"))
            .damage(raw.damage)
            .level(raw.level)
            .speed(raw.speed)
            .spread(raw.spread)
            .draw(Duration::from_secs_f32(raw.seconds))
            .build();
        Ok(Gear::Bow { bow, drawn })
    }

    /// Keep malformed model pairs from silently degrading to a sprite.
    fn model(
        &self,
        raw: &mut ItemFile,
    ) -> Result<Option<Box<ItemModel>>, ContentError> {
        let invalid = |key, reason| Err(self.file.invalid(key, reason));
        match (raw.model.take(), &raw.textures) {
            // Empty block shapes are valid, but a declared item model must render geometry.
            (Some(shape), _) if shape.shape.boxes().is_empty() => {
                invalid("model.boxes", "expected at least one box")
            },
            (Some(shape), Some(textures)) => {
                let model = self.shaped(shape, textures, raw.cards.take())?;
                Ok(Some(Box::new(model)))
            },
            (Some(_), None) => {
                invalid("textures", "expected face textures for model")
            },
            (None, Some(_)) => {
                invalid("model", "expected a model for textures")
            },
            (None, None) => Ok(None),
        }
    }

    /// Resolve the boxes and the cards of one model.
    fn shaped(
        &self,
        shape: ShapeFile,
        textures: &Textures,
        cards: Option<String>,
    ) -> Result<ItemModel, ContentError> {
        let file = self.file;
        let kind = ModelKind::Item;
        let mut model = ModelFile { file, kind }.resolve(shape, textures)?;
        model.cards = cards
            .map(|name| {
                let file = file.model("cards", &name)?;
                BlockModel::load(&file, ModelLimits::PLANT)
            })
            .transpose()?;
        Ok(model)
    }
}

impl GarmentFile {
    /// Resolve the picture on the body.
    fn resolve(self, file: &PackFile<'_>) -> Result<Garment, ContentError> {
        let life = self.life().ok_or_else(|| {
            let reason =
                "expected warm clothes with hours, or armor with blows that needs no more layers than fit beneath it";
            file.invalid("garment", reason)
        })?;
        Ok(Garment::builder()
            .slot(self.slot)
            .warmth(self.warmth)
            .life(life)
            .texture(file.texture("garment.texture", &self.texture)?)
            .armor(self.armor)
            .soaks(self.soaks)
            .build())
    }
}

impl ItemDef {
    /// Check everything that depends on what the products are themselves.
    pub(super) fn check_products(
        &self,
        id: ItemId,
        file: &PackFile<'_>,
        blocks: &BlockRegistry,
        items: &ItemRegistry,
    ) -> Result<(), ContentError> {
        if let Some(food) = &self.food {
            self.check_rot(id, food, file, blocks, items)?;
        }
        file.check([
            (
                self.coal.is_none() || self.is_uniform(),
                "coal",
                "expected no food and nothing that wears out or holds metal",
            ),
            (
                !items.is_liquid(id)
                    || self.block.is_none()
                        && self.pan.is_none()
                        && self.panful.is_none(),
                "tags",
                "a liquid is neither a block nor a pan",
            ),
        ])?;
        if let Some(MealVessel { meal, portions }) = self.holds {
            // The empty vessel has to come back in the end.
            let meal = items.def(meal).and_then(|it| it.food);
            let meal = meal.filter(FoodDef::is_meal);
            file.check([
                (
                    meal.is_some_and(|food| food.rots_into == id),
                    "holds.meal",
                    "expected a meal that rots into this vessel",
                ),
                (
                    (1..=Pot::PORTIONS).contains(&portions.into()),
                    "holds.portions",
                    "expected portions that one pot can fill",
                ),
            ])?;
        }
        if let Some(Gear::Rod(rod)) = self.gear() {
            for fish in rod.fish {
                file.check_product("angling.fish", fish, items)?;
            }
            // Fish swim around before anybody chooses a rod for them.
            let mut rods =
                items.iter().filter_map(|(_, def)| match def.gear() {
                    Some(Gear::Rod(rod)) => Some(rod),
                    _ => None,
                });
            if rods.any(|other| other.fish != rod.fish) {
                let reason = "expected the same fish on every rod";
                return Err(file.invalid("angling.fish", reason));
            }
            for &(item, _) in &rod.junk.items {
                file.check_product("angling.junk.items", item, items)?;
            }
        }
        if let Some(pan) = &self.pan {
            // The same pan has to come back in the end, and it cannot fill itself.
            let returns = pan.loads.iter().all(|&(raw, full)| {
                let load = items.def(full).and_then(|it| it.panful.as_ref());
                raw != id && load.is_some_and(|load| load.leaves == id)
            });
            file.check([(
                returns,
                "pan.loads",
                "expected other items and full pans that leave this one",
            )])?;
        }
        if let Some(load) = &self.panful {
            let empty = items.def(load.leaves);
            file.check([(
                empty.is_some_and(|it| it.pan.is_some()),
                "panful.leaves",
                "expected an empty pan",
            )])?;
            for &(item, _) in &load.finds {
                file.check_product("panful.finds", item, items)?;
            }
        }
        if let Some((item, count)) = self.crushes {
            file.check_product("crushes.item", item, items)?;
            let made = items.def(item).expect("linked product");
            file.check([
                (
                    (1..=made.max_stack).contains(&count),
                    "crushes.count",
                    "output must fit one nonempty stack",
                ),
                (
                    made.crushes.is_none(),
                    "crushes.item",
                    "expected something that a hammer leaves alone",
                ),
            ])?;
        }
        if let Some((bits, count)) = self.contains {
            file.check_product("contains.item", bits, items)?;
            let made = items.def(bits).expect("linked product");
            file.check([
                (
                    (1..=u16::MAX / 100).contains(&count)
                        && self
                            .salvage()
                            .is_none_or(|(_, it)| it <= made.max_stack),
                    "contains.count",
                    "expected some bits that fit a stack when a chisel gets them",
                ),
                (
                    made.contains.is_none(),
                    "contains.item",
                    "expected bits that no chisel makes smaller",
                ),
            ])?;
        }
        let Heat {
            cooks_into,
            bakes_into,
            boils_into,
        } = self.heat;
        for (key, product) in
            [("cooks_into", cooks_into), ("bakes_into", bakes_into)]
        {
            let Some(product) = product else { continue };
            // Nothing but food comes off a rack.
            let made = items.def(product).expect("linked product");
            file.check([(
                made.food.is_some(),
                key,
                "expected a food product",
            )])?;
            file.check_product(key, product, items)?;
        }
        // A pot can boil down to anything, but it leaves the pot all at once.
        if let Some(product) = boils_into {
            file.check_product("boils_into", product, items)?;
            let made = items.def(product).expect("linked product");
            file.check([(
                usize::from(made.max_stack)
                    >= Pot::SLOTS * usize::from(Pot::PORTIONS),
                "boils_into",
                "expected a product of which a full pot is one stack",
            )])?;
        }
        Ok(())
    }

    /// Check what is left of food. Conversion replaces a whole stack without wear.
    fn check_rot(
        &self,
        id: ItemId,
        food: &FoodDef,
        file: &PackFile<'_>,
        blocks: &BlockRegistry,
        items: &ItemRegistry,
    ) -> Result<(), ContentError> {
        let product = items.def(food.rots_into).expect("linked product");
        let block = product.block.and_then(|block| blocks.def(block));
        let key = "food.rots_into";
        file.check([
            (
                product.durability().is_none(),
                key,
                "rot product cannot be a tool or a garment",
            ),
            (product.food.is_none(), key, "rot product cannot be food"),
            (
                items.is_liquid(id) == items.is_liquid(food.rots_into),
                key,
                "a liquid stays one, and nothing else becomes one",
            ),
            (
                // Food rots wherever it is, also in a basket.
                !block
                    .and_then(|def| def.container)
                    .is_some_and(|container| container.carried),
                key,
                "rot product cannot go on the back",
            ),
            (
                product.max_stack >= self.max_stack,
                key,
                "rot product must hold a full stack of the source food",
            ),
        ])?;
        match food.kind {
            FoodKind::Plain(plain) => plain.leaves.map_or(Ok(()), |vessel| {
                file.check_product("food.leaves", vessel, items)
            }),
            // The first bite breaks a seal, or the other portions would go on keeping
            // longer. It never turns one vessel into another.
            FoodKind::Meal { opens_into } => {
                let open = match opens_into {
                    Some(open) => items.def(open).and_then(|it| it.food),
                    None => Some(*food),
                };
                file.check([(
                    open.is_some_and(|open| {
                        open.is_meal()
                            && open.keeps >= 1.
                            && open.rots_into == food.rots_into
                    }),
                    "food.opens_into",
                    "expected an open meal in the same vessel",
                )])
            },
        }
    }
}
