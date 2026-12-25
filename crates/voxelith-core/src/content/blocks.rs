use std::sync::Arc;

use serde::{Deserialize, Deserializer, de::IntoDeserializer};
use typed_builder::TypedBuilder;

use super::{
    BlockDef, BlockModel, BlockOverlay, BlockRegistry, BlockSupport, BlockTint,
    Container, ContentError, DropEntry, ItemGrip, ItemModel, ItemRegistry,
    Particles, Regrowth, RenderLayer, ToolKind, WaterUse,
    colormap::Colormaps,
    items::DropFile,
    model::{ModelFile, Textures},
    pack::{PackFile, PackLoader},
    patterns::PatternLinks,
};
use crate::{
    BlockId, BlockShape, Face, Pattern, VoxelLayer, Work,
    shape::{ModelKind, ShapeFile},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Block {
    #[serde(default = "Block::default_hardness")]
    hardness: f32,
    tool: Option<ToolKind>,
    #[serde(default)]
    tier: u8,
    // Keep omission distinct from an explicit empty drop table.
    drops: Option<Vec<DropFile>>,
    pub(super) code: String,
    // Only a missing list denotes a plain block. Explicit null is malformed.
    #[serde(default, deserialize_with = "Block::deserialize_present")]
    pub(super) variants: Option<Vec<String>>,
    solid: bool,
    // Only omission denotes a cube, or the fixed plate of a stone blank.
    #[serde(default, deserialize_with = "Block::deserialize_present")]
    shape: Option<ShapeFile>,
    // Alternate visual states may have no inventory representation.
    #[serde(default)]
    no_item: bool,
    // These groups apply to the inventory form only.
    #[serde(default)]
    tags: Vec<String>,
    // A flat inventory sprite can differ from every placed face.
    item_texture: Option<String>,
    // Forward the inventory grip separately from the block's icon choice.
    #[serde(default)]
    grip: ItemGrip,
    // Only an explicit attachment constrains a block's neighbors.
    support: Option<SupportFile>,
    // Only the lower half declares the pack-local code of its partner.
    upper: Option<String>,
    // The stub that a cut leaves, which names this block in turn.
    cut_into: Option<String>,
    regrows: Option<RegrowthFile>,
    container: Option<Container>,
    // A container that goes on the back of a player with everything in it.
    #[serde(default)]
    carried: bool,
    // Only a pot has soil. Without it, no plant can stand inside the block.
    soil: Option<u8>,
    // Only snow and ice close over what stands in their cell.
    #[serde(default)]
    buries: bool,
    work: Option<Work>,
    // The block that comes out of the kiln.
    fires_into: Option<String>,
    #[serde(default)]
    light_emission: LightLevel,
    fuel_hours: Option<Hours>,
    #[serde(default)]
    replaceable: bool,
    #[serde(default)]
    render: RenderLayer,
    #[serde(default)]
    fluid: bool,
    // Omission keeps the block out of water, or the water out of its cell.
    #[serde(default)]
    water: WaterUse,
    // Only omission follows the use of water.
    sways: Option<bool>,
    // Only omitted opacity follows the shape and render layer defaults.
    light_opacity: Option<LightLevel>,
    #[serde(default)]
    random_rotation: bool,
    overlay: Option<OverlayFile>,
    // Plants show only their models and therefore have no faces to cover.
    textures: Option<Textures>,
    // Pack-relative names of interchangeable models.
    #[serde(default)]
    models: Vec<String>,
    // The matching tops of plants that grow on themselves.
    #[serde(default)]
    tips: Vec<String>,
    tint: Option<Tint>,
    // The colormap of the haze below the surface of a fluid.
    fog: Option<String>,
    #[serde(default)]
    particles: Vec<Particles>,
}

/// The pack may specify a direction or a set of fully qualified block codes.
#[derive(Deserialize)]
#[serde(
    untagged,
    deny_unknown_fields,
    expecting = "below, above, or an object with a below list of block codes"
)]
enum SupportFile {
    Side(SupportSide),
    BelowAny { below: Vec<String> },
}

/// The plant that comes back, and the shortest and longest time in days.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RegrowthFile {
    into: String,
    days: [f32; 2],
}

/// The neighbour that holds a block, whatever it is made of.
#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum SupportSide {
    Below,
    Above,
}

/// A cutout layer with a pack-relative texture name and Face::ALL mask.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct OverlayFile {
    #[serde(deserialize_with = "OverlayFile::deserialize_faces")]
    faces: [bool; 6],
    texture: String,
    tint: bool,
}

impl OverlayFile {
    /// Require an explicit face list for the additional cutout geometry.
    fn deserialize_faces<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<[bool; 6], D::Error> {
        Vec::<FaceSelector>::deserialize(deserializer).map(FaceSelector::mask)
    }
}

/// Keep pack-only groups out of the six runtime face directions.
enum FaceSelector {
    Single(Face),
    Sides,
}

impl<'de> Deserialize<'de> for FaceSelector {
    /// Delegate individual names to Face so errors retain their list index.
    fn deserialize<D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        if name == "sides" {
            Ok(Self::Sides)
        } else {
            Face::deserialize(name.into_deserializer()).map(Self::Single)
        }
    }
}

impl FaceSelector {
    /// Expand groups and individual names into the same mask for both layers.
    fn mask(selected: Vec<Self>) -> [bool; 6] {
        Face::ALL.map(|face| {
            selected.iter().any(|item| match item {
                Self::Single(single) => face == *single,
                Self::Sides => !matches!(face, Face::Up | Face::Down),
            })
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Tint {
    colormap: String,
    faces: Option<Vec<FaceSelector>>,
}

/// Validate the time that something burns at the JSON boundary, for fuel and for kilns.
#[derive(Clone, Copy, Deserialize)]
#[serde(try_from = "f32")]
pub(super) struct Hours(pub(super) f32);

impl TryFrom<f32> for Hours {
    type Error = &'static str;

    /// Reject invalid durations before they can enter the burn clock.
    fn try_from(hours: f32) -> Result<Self, Self::Error> {
        if hours.is_finite() && hours > 0. {
            Ok(Self(hours))
        } else {
            Err("expected a positive finite number of hours")
        }
    }
}

/// Both emission and attenuation must fit in one nibble.
#[derive(Clone, Copy, Default, Deserialize)]
#[serde(try_from = "u8")]
struct LightLevel(u8);

impl TryFrom<u8> for LightLevel {
    type Error = &'static str;

    /// Keep invalid levels out of the packed lighting tables.
    fn try_from(level: u8) -> Result<Self, Self::Error> {
        if level <= 15 {
            Ok(Self(level))
        } else {
            Err("expected 0..=15")
        }
    }
}

impl Block {
    /// Break ordinary blocks in one second by hand.
    fn default_hardness() -> f32 {
        1.
    }

    /// Check whether the block stands on others of its kind.
    fn stacks(&self, code: &str) -> bool {
        matches!(
            &self.support,
            Some(SupportFile::BelowAny { below })
                if below.iter().any(|ground| ground == code)
        )
    }

    /// Check whether the item belongs to the plants for pots.
    fn potted(&self) -> bool {
        self.tags.iter().any(|tag| tag == BlockDef::POTTED)
    }

    /// Name the first field that contradicts another one, with the reason.
    fn conflict(&self, code: &str) -> Option<(&'static str, &'static str)> {
        let shape = self.shape.as_ref().map(|file| &file.shape);
        let plant = shape.is_some_and(BlockShape::is_plant);
        let stone = self.work == Some(Work::Knapping);
        let full = shape.is_none_or(BlockShape::is_full);
        let hangs =
            matches!(self.support, Some(SupportFile::Side(SupportSide::Above)));
        [
            // Undeclared variants and escaped markers survive the text substitution.
            (
                self.code.contains(Self::VARIANT),
                "code",
                "unexpanded {variant}: declare variants and write the placeholder literally",
            ),
            (
                stone && shape.is_some(),
                "shape",
                "a stone blank is always a flat plate",
            ),
            // They show the lump until a player chooses what to make of it.
            (
                self.work == Some(Work::Clay)
                    && !shape.is_some_and(|shape| {
                        matches!(shape, BlockShape::Boxes(_))
                            && !shape.is_full()
                            && shape.collision_boxes().next().is_some()
                    }),
                "shape",
                "a clay blank needs boxes to aim at that do not fill its cell",
            ),
            // The client draws the voxels of a blank itself, in the world and opaque.
            (
                self.work.is_some() && !self.no_item,
                "no_item",
                "a blank cannot be an item",
            ),
            (
                self.work.is_some()
                    && (self.render != RenderLayer::Opaque || self.fluid),
                "render",
                "a blank is always opaque",
            ),
            // The box of a plant is only for picking.
            (self.solid && plant, "solid", "a plant cannot be solid"),
            (
                self.sways == Some(true) && !plant,
                "sways",
                "only a plant can move",
            ),
            (
                !self.tips.is_empty() && !self.stacks(code),
                "tips",
                "only a plant that supports itself has a top",
            ),
            (
                !self.tips.is_empty() && self.tips.len() != self.models.len(),
                "tips",
                "expected one top for each model",
            ),
            (
                self.regrows.as_ref().is_some_and(|growth| {
                    let [min, max] = growth.days;
                    !(0. < min && min <= max && max.is_finite())
                }),
                "regrows.days",
                "expected two positive finite numbers, the smaller one first",
            ),
            // Ignition tools must never become valid mining tools.
            (
                self.tool == Some(ToolKind::Firestarter),
                "tool",
                "firestarter cannot mine blocks",
            ),
            // A required tier must identify the tool that unlocks this block.
            (
                self.tier > 0 && self.tool.is_none(),
                "tier",
                "a positive tier requires a tool",
            ),
            (
                !self.hardness.is_finite(),
                "hardness",
                "expected finite seconds",
            ),
            (
                self.fog.is_some() && !self.fluid,
                "fog",
                "only a fluid can surround the eyes",
            ),
            (
                self.container
                    .is_some_and(|container| !container.has_full_rows()),
                "container.slots",
                "expected a multiple of 3 up to 27 or of 2 up to 18",
            ),
            (
                self.container.is_some_and(|Container { spoilage, .. }| {
                    !spoilage.is_finite() || spoilage < 0.
                }),
                "container.spoilage",
                "expected a finite nonnegative value",
            ),
            (
                self.carried
                    && self.container.is_none_or(|container| {
                        usize::from(container.slots) > Container::CARRIED_SLOTS
                    }),
                "carried",
                "expected a container of at most 12 slots",
            ),
            (
                self.carried && self.no_item,
                "no_item",
                "a player can only carry an item",
            ),
            // Thaw and snowfall replace these blocks without looking for contents.
            (
                self.buries && self.container.is_some(),
                "container",
                "snow and ice come and go, so they cannot store items",
            ),
            // The plant takes the second place in the cell, which water needs as well.
            (
                self.soil.is_some_and(|height| {
                    !(1..16).contains(&height)
                        || plant
                        || self.fluid
                        || self.water != WaterUse::Displaces
                        || self.container.is_some()
                        || self.work.is_some()
                        || self.fires_into.is_some()
                        || self.buries
                }),
                "soil",
                "expected a height in 1..=15 inside an ordinary block",
            ),
            // Nothing else fits on the soil, stays there or can be put there.
            (
                self.potted()
                    && (!plant
                        || self.models.is_empty()
                        || self.upper.is_some()
                        || self.no_item
                        || hangs
                        || self.water == WaterUse::Needs
                        || self.light_emission.0 > 0),
                "tags",
                "only the item of a low, dark land plant can be potted",
            ),
            // A full block leaves no room for water, plants hang only in the air, and
            // neither light nor the drawing of blanks sees what stands in the water.
            (
                self.water != WaterUse::Displaces
                    && (full
                        || self.fluid
                        || hangs
                        || self.light_emission.0 > 0
                        || self.work.is_some()),
                "water",
                "the block cannot share its cell with water",
            ),
        ]
        .into_iter()
        .find_map(|(broken, key, reason)| broken.then_some((key, reason)))
    }
}

/// Resolve one definition against its pack, the maps of all packs and their patterns.
struct BlockFile<'a, 'b> {
    file: PackFile<'a>,
    colormaps: &'b Colormaps,
    patterns: &'b [PatternLinks<'a>],
}

impl<'a> BlockFile<'a, '_> {
    /// Compile everything that does not need the IDs of other blocks or items.
    fn resolve(
        self,
        mut block: Block,
    ) -> Result<(BlockDef, BlockLinks<'a>), ContentError> {
        let code = self.file.code(&block.code);
        if let Some((key, reason)) = block.conflict(&code) {
            return Err(self.file.invalid(key, reason));
        }
        let mut shape = if block.work == Some(Work::Knapping) {
            Pattern::PLATE.into()
        } else {
            block.shape.take().unwrap_or_default()
        };
        if let Some(name) = &shape.pattern {
            let form = PatternLinks::form(self.patterns, &self.file, name)?;
            shape.shape.mold(VoxelLayer::faces(&form));
        }
        let plant = shape.shape.is_plant();
        let full = shape.shape.is_full();
        // Keep fluid rendering independent of collision and light opacity.
        let render = if block.fluid {
            RenderLayer::Fluid
        } else if plant || (full && !block.models.is_empty()) {
            // A full block with models consists of leaves instead of faces.
            RenderLayer::Foliage
        } else {
            block.render
        };
        // Only omitted attenuation follows the shape and layer defaults.
        let light_opacity = match block.light_opacity {
            Some(level) => level.0,
            None if full && render == RenderLayer::Opaque => 15,
            None => 0,
        };
        let potted = block.potted();
        // Codes in a list wait for the IDs of all blocks.
        let (support, below) = match block.support {
            Some(SupportFile::Side(SupportSide::Below)) => {
                (Some(BlockSupport::Below), None)
            },
            Some(SupportFile::Side(SupportSide::Above)) => {
                (Some(BlockSupport::Above), None)
            },
            Some(SupportFile::BelowAny { below }) => (None, Some(below)),
            None => (None, None),
        };
        // Resolve semantic references before looking for face PNGs.
        let tint = block.tint.map(|tint| self.tint(tint)).transpose()?;
        // Share face fallback, strip validation and box overrides with item models.
        let ItemModel {
            shape,
            textures,
            part_textures,
            ..
        } = self.faces(shape, block.textures)?;
        let def = BlockDef::builder()
            .hardness(block.hardness)
            .tool(block.tool)
            .tier(block.tier)
            .code(code)
            .solid(block.solid)
            .shape(shape)
            .part_textures(part_textures)
            .no_item(block.no_item)
            .item_texture(
                block
                    .item_texture
                    .map(|name| self.file.texture("item_texture", &name))
                    .transpose()?,
            )
            .grip(block.grip)
            .light_emission(block.light_emission.0)
            .support(support)
            .container(block.container)
            .carried(block.carried)
            .soil(block.soil)
            .buries(block.buries)
            .potted(potted)
            .work(block.work)
            .replaceable(block.replaceable)
            .render(render)
            .fluid(block.fluid)
            .water(block.water)
            .sways(
                block
                    .sways
                    .unwrap_or(plant && block.water == WaterUse::Needs),
            )
            .light_opacity(light_opacity)
            .random_rotation(block.random_rotation)
            .overlay(block.overlay.map(|o| self.overlay(o)).transpose()?)
            .textures(textures)
            .models(self.models("models", &block.models)?)
            .tips(self.models("tips", &block.tips)?)
            .tint(tint)
            .fog(
                block
                    .fog
                    .map(|name| self.colormaps.id(&self.file, "fog", &name))
                    .transpose()?,
            )
            .particles(Particles::resolve(block.particles, &self.file)?)
            .build();
        let links = BlockLinks::builder()
            .below(below)
            .upper(block.upper)
            .cut_into(block.cut_into)
            .regrows(block.regrows)
            .fires_into(block.fires_into)
            .drops(block.drops)
            .tags(block.tags)
            .fuel_hours(block.fuel_hours)
            .file(self.file)
            .build();
        Ok((def, links))
    }

    /// Resolve the faces of a box model. A plant has none, because it only shows its models.
    fn faces(
        &self,
        shape: ShapeFile,
        textures: Option<Textures>,
    ) -> Result<ItemModel, ContentError> {
        match (shape.shape.is_plant(), textures) {
            (false, Some(textures)) => ModelFile {
                file: &self.file,
                kind: ModelKind::Block,
            }
            .resolve(shape, &textures),
            (true, None) => Ok(ItemModel::builder()
                .shape(shape.shape)
                .textures(Default::default())
                .part_textures(Box::new([None]))
                .build()),
            (true, Some(_)) => Err(self
                .file
                .invalid("textures", "a plant shows only its models")),
            (false, None) => {
                Err(self.file.invalid("textures", "missing textures"))
            },
        }
    }

    /// Resolve a tint once before meshing.
    fn tint(&self, tint: Tint) -> Result<BlockTint, ContentError> {
        Ok(BlockTint {
            colormap: self.colormaps.id(
                &self.file,
                "tint.colormap",
                &tint.colormap,
            )?,
            faces: tint.faces.map_or([true; 6], FaceSelector::mask),
        })
    }

    /// Overlay artwork belongs to the mask as a whole, not an individual face.
    fn overlay(
        &self,
        layer: OverlayFile,
    ) -> Result<BlockOverlay, ContentError> {
        Ok(BlockOverlay {
            faces: layer.faces,
            texture: self.file.texture("overlay.texture", &layer.texture)?,
            tint: layer.tint,
        })
    }

    /// Compile the interchangeable models of one field in their listed order.
    fn models(
        &self,
        field: &str,
        names: &[String],
    ) -> Result<Arc<[BlockModel]>, ContentError> {
        names
            .iter()
            .enumerate()
            .map(|(index, name)| {
                BlockModel::load(
                    &self.file.model(format!("{field}[{index}]"), name)?,
                )
            })
            .collect()
    }
}

/// What a block file says about other blocks and items, until all of them have IDs.
#[derive(TypedBuilder)]
pub(super) struct BlockLinks<'a> {
    pub(super) file: PackFile<'a>,
    #[builder(default)]
    below: Option<Vec<String>>,
    #[builder(default)]
    upper: Option<String>,
    #[builder(default)]
    cut_into: Option<String>,
    #[builder(default)]
    regrows: Option<RegrowthFile>,
    #[builder(default)]
    fires_into: Option<String>,
    #[builder(default)]
    drops: Option<Vec<DropFile>>,
    // Only the inventory form of the block has these.
    pub(super) tags: Vec<String>,
    #[builder(default)]
    pub(super) fuel_hours: Option<Hours>,
}

impl BlockLinks<'_> {
    /// Resolve full codes, preserving the offending list index.
    fn link_support(
        &self,
        id: BlockId,
        blocks: &mut BlockRegistry,
    ) -> Result<(), ContentError> {
        let Some(below) = &self.below else {
            return Ok(());
        };
        if below.is_empty() {
            return Err(self
                .file
                .invalid("support.below", "expected at least one block code"));
        }
        let ids: Box<[BlockId]> = below
            .iter()
            .enumerate()
            .map(|(index, code)| {
                // Use the exact code so a missing namespace cannot silently bind locally.
                blocks.id(code).ok_or_else(|| {
                    self.file.invalid(
                        format!("support.below[{index}]"),
                        format!("unknown block {code}"),
                    )
                })
            })
            .collect::<Result<_, _>>()?;
        // Mark the resolved shape so mesh workers and picking use the same waterline.
        let floats = ids.iter().any(|&id| blocks.is_fluid(id));
        let def = blocks.def_mut(id);
        if let BlockShape::Plant { floating, .. } = &mut def.shape {
            *floating = floats;
        }
        def.support = Some(BlockSupport::BelowAny(ids));
        Ok(())
    }

    /// Join both halves of a tall plant after checking the target and its only owner.
    fn link_upper(
        &self,
        lower_id: BlockId,
        blocks: &mut BlockRegistry,
    ) -> Result<(), ContentError> {
        let Some(name) = &self.upper else {
            return Ok(());
        };
        let code = self.file.code(name);
        let own = blocks.def(lower_id).expect("registered block").code.clone();
        // The name of a file can differ from the code of its block.
        let invalid = |reason: &str| {
            let reason = format!("{own} references {code}: {reason}");
            self.file.invalid("upper", reason)
        };
        let upper_id = blocks
            .id(&code)
            .ok_or_else(|| invalid("unknown upper block"))?;
        // Registered IDs are in range, so only a self-reference can alias here.
        let [lower, upper] = blocks
            .defs
            .get_disjoint_mut([lower_id, upper_id].map(|id| usize::from(id.0)))
            .map_err(|_overlap| {
                invalid("a block cannot be its own upper half")
            })?;
        if !upper.shape.is_plant() {
            return Err(invalid("upper block must have a plant shape"));
        }
        if !upper.models.is_empty() {
            return Err(invalid("the lower half already shows both blocks"));
        }
        if upper.support.is_none() {
            return Err(invalid("upper block must declare support"));
        }
        if upper.lower.is_some() {
            return Err(invalid("upper block already has a lower half"));
        }
        // Whichever declaration comes second would give one block both roles.
        if lower.lower.is_some() || upper.upper.is_some() {
            return Err(invalid(
                "a block cannot be both an upper and a lower half",
            ));
        }
        lower.upper = Some(upper_id);
        upper.lower = Some(lower_id);
        // Even a negotiated registry without the lower half keeps this rule.
        upper.support = Some(BlockSupport::BelowAny(Box::new([lower_id])));
        Ok(())
    }

    /// Resolve a plant and its stub, which can come in either order.
    fn link_stub(
        &self,
        id: BlockId,
        blocks: &mut BlockRegistry,
    ) -> Result<(), ContentError> {
        if let Some(name) = &self.cut_into {
            let stub = self.file.block("cut_into", name, blocks)?;
            blocks.def_mut(id).cut_into = Some(stub);
        }
        if let Some(RegrowthFile { into, days }) = &self.regrows {
            let into = self.file.block("regrows.into", into, blocks)?;
            blocks.def_mut(id).regrows = Some(Regrowth { into, days: *days });
        }
        Ok(())
    }

    /// Require that a plant and its stub name each other and suit the same places.
    fn check_stub(
        &self,
        id: BlockId,
        def: &BlockDef,
        blocks: &BlockRegistry,
    ) -> Result<(), ContentError> {
        let linked = |other| blocks.def(other).expect("linked block");
        if let Some(stub) = def.cut_into.map(linked)
            && (stub.regrows.map(|growth| growth.into) != Some(id)
                || !stub.shape.is_plant()
                || stub.water != def.water
                || stub.support != def.support)
        {
            return Err(self.file.invalid(
                "cut_into",
                "expected a plant for the same places that regrows into this block",
            ));
        }
        if let Some(plant) = def.regrows.map(|growth| linked(growth.into))
            && plant.cut_into != Some(id)
        {
            return Err(self.file.invalid(
                "regrows.into",
                "expected a plant that is cut into this block",
            ));
        }
        Ok(())
    }

    /// Resolve explicit drops or let the block drop itself.
    pub(super) fn drops(
        &self,
        def: &BlockDef,
        items: &ItemRegistry,
    ) -> Result<Vec<DropEntry>, ContentError> {
        let Some(drops) = &self.drops else {
            // A state without an inventory form has nothing to drop.
            let own = items.id(&def.code).map(DropEntry::one);
            return Ok(own.into_iter().collect());
        };
        drops
            .iter()
            .enumerate()
            .map(|(index, drop)| {
                let key = |field| format!("drops[{index}].{field}");
                let [min, max] = drop.count;
                if min == 0 || min > max {
                    return Err(self
                        .file
                        .invalid(key("count"), "expected 1 <= min <= max"));
                }
                if !(0.0..=1.0).contains(&drop.chance) {
                    return Err(self.file.invalid(
                        key("chance"),
                        "expected probability in 0..=1",
                    ));
                }
                Ok(DropEntry::builder()
                    .item(self.file.item(key("item"), &drop.item, items)?)
                    .count(min..=max)
                    .chance(drop.chance)
                    .tool(drop.tool)
                    .build())
            })
            .collect()
    }
}

impl BlockRegistry {
    /// Load the blocks of all packs with IDs in the order of their codes.
    ///
    /// The links follow the same order and start behind the air.
    pub(super) fn load<'a>(
        packs: &'a [PackLoader],
        colormaps: Colormaps,
        patterns: &[PatternLinks<'a>],
    ) -> Result<(Self, Vec<BlockLinks<'a>>), ContentError> {
        let mut blocks = Vec::new();
        for pack in packs {
            for file in pack.json_files("blocks")? {
                for (block, file) in Block::read(file)? {
                    let context = BlockFile {
                        file,
                        colormaps: &colormaps,
                        patterns,
                    };
                    blocks.push(context.resolve(block)?);
                }
            }
        }
        blocks.sort_by(|(a, _), (b, _)| a.code.cmp(&b.code));
        if let Some([_, (def, links)]) = blocks
            .array_windows()
            .find(|[(a, _), (b, _)]| a.code == b.code)
        {
            return Err(links
                .file
                .invalid("code", format!("duplicate block {}", def.code)));
        }
        let (defs, links): (_, Vec<_>) = blocks.into_iter().unzip();
        let mut registry = Self::from_ordered(defs, colormaps.maps)?;
        let ids = || (1..=u16::MAX).map(BlockId).zip(&links);
        for (id, links) in ids() {
            links.link_support(id, &mut registry)?;
        }
        for (id, links) in ids() {
            links.link_upper(id, &mut registry)?;
            links.link_stub(id, &mut registry)?;
            if let Some(name) = &links.fires_into {
                let fired = links.file.block("fires_into", name, &registry)?;
                registry.def_mut(id).fires_into = Some(fired);
            }
        }
        for ((id, def), links) in registry.iter().skip(1).zip(&links) {
            links.check_stub(id, def, &registry)?;
            if def.shape.is_plant()
                && def.models.is_empty()
                && def.lower.is_none()
            {
                return Err(links.file.invalid(
                    "models",
                    "a plant needs a model unless it is an upper half",
                ));
            }
        }
        Ok((registry, links))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Decode overlapping group and face names before path resolution.
    #[test]
    fn overlay_face_groups() {
        // Explicit face names may overlap with a group without adding extra faces.
        let mixed: OverlayFile = serde_json::from_str(
        r#"{"faces":["sides","east","down"],"texture":"block/test","tint":false}"#,
    ).unwrap();
        assert_eq!(mixed.faces, Face::ALL.map(|face| face != Face::Up));
        assert!(!mixed.tint);
    }
}
