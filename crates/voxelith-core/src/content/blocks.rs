use std::{collections::BTreeMap, sync::Arc};

use serde::{Deserialize, Deserializer, de::IntoDeserializer};
use typed_builder::TypedBuilder;

use super::{
    BlockDef, BlockModel, BlockOverlay, BlockRegistry, BlockSupport, BlockTint,
    Container, ContentError, DropEntry, ItemGrip, ItemModel, ItemRegistry,
    Particles, Partner, Regrowth, RenderLayer, ToolKind, WaterUse,
    berries::BerryFile,
    colormap::Colormaps,
    items::DropFile,
    looks::Looks,
    model::{ModelFile, Textures},
    pack::{PackFile, PackLoader},
    patterns::PatternLinks,
};
use crate::{
    BlockId, BlockShape, Face, Facing, Pattern, VoxelLayer, Work,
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
    // One of two halves declares the other one, by its code in this pack.
    partner: Option<PartnerFile>,
    // Players can put the block down in four directions. The file shows it facing north.
    #[serde(default)]
    facing: bool,
    // Reach out to blocks of this group and to solid sides, with the arms if there are any.
    connects: Option<String>,
    // The boxes that lead to a neighbour in the north, in the syntax of a shape.
    arms: Option<ShapeFile>,
    // The other look, open or closed, by its code in this pack.
    toggles: Option<String>,
    #[serde(default)]
    porous: bool,
    // Players move up and down inside the block instead of falling.
    #[serde(default)]
    climbable: bool,
    // Declared by the foot, which passes it on to the other half.
    #[serde(default)]
    bed: bool,
    #[serde(default)]
    sign: bool,
    // Rooms report the mean over their walls.
    #[serde(default)]
    insulation: f32,
    // The stub that a cut leaves, which names this block in turn.
    cut_into: Option<String>,
    regrows: Option<RegrowthFile>,
    // A green bush tells everything about its fruit, and the ripe one names the green one.
    berry: Option<BerryFile>,
    picked_into: Option<String>,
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
    // What a click with each kind of tool makes of the block.
    #[serde(default)]
    worked: BTreeMap<ToolKind, String>,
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
    expecting = "below, above, stack, or an object with a below list of block codes or a below_tag"
)]
enum SupportFile {
    Side(SupportSide),
    BelowAny { below: Vec<String> },
    BelowTag { below_tag: String },
}

/// The ground of a plant, until all blocks have IDs.
#[derive(Clone)]
pub(super) enum Ground {
    Codes(Vec<String>),
    /// Everything with this item tag.
    Tag(String),
}

/// The other half of a block, and the side of this one on which it stands.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PartnerFile {
    block: String,
    at: PartnerSide,
}

/// Where the other half goes, relative to the direction of the block.
#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum PartnerSide {
    Up,
    Front,
}

/// The plant that comes back or grows up, and the shortest and longest time in days.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RegrowthFile {
    into: String,
    days: [f32; 2],
    // Only a cutting depends on the climate, which the file of its bush describes.
    withers_into: Option<String>,
}

/// The neighbour that holds a block, whatever it is made of.
#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum SupportSide {
    Below,
    Above,
    // Like below, but the block also carries its own kind.
    Stack,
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
                self.climbable && self.solid,
                "climbable",
                "nobody can get into a solid block",
            ),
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
            // Nothing else about a block follows its direction.
            (
                self.facing
                    && (shape.is_some_and(|shape| {
                        !matches!(shape, BlockShape::Cube | BlockShape::Boxes(_))
                    }) || self.arms.is_some()
                        || self.random_rotation
                        || self.overlay.is_some()
                        || !self.particles.is_empty()
                        || self.fluid
                        || self.soil.is_some()
                        || self.work.is_some()),
                "facing",
                "only plain boxes and models can turn",
            ),
            (
                !self.facing
                    && self
                        .partner
                        .as_ref()
                        .is_some_and(|half| half.at == PartnerSide::Front),
                "partner.at",
                "only a block with a facing has a front",
            ),
            (
                self.bed
                    && self
                        .partner
                        .as_ref()
                        .is_none_or(|half| half.at != PartnerSide::Front),
                "bed",
                "a bed needs its head in front of it",
            ),
            (
                self.sign && !self.facing,
                "sign",
                "only a block with a facing has a front to write on",
            ),
            (
                self.arms.as_ref().is_some_and(|arms| {
                    let boxes = |shape: &BlockShape| match shape {
                        BlockShape::Boxes(_) => Some(shape.boxes().len()),
                        _ => None,
                    };
                    self.connects.is_none()
                        || shape
                            .and_then(boxes)
                            .zip(boxes(&arms.shape))
                            .is_none_or(|(post, arm)| {
                                post + Facing::ALL.len() * arm
                                    > BlockShape::MAX_BOXES
                            })
                }),
                "arms",
                "expected boxes for a block with connects, at most 16 with all four arms",
            ),
            (
                !(0.0..=1.0).contains(&self.insulation),
                "insulation",
                "expected 0 to 1",
            ),
            // Ignition tools and weapons must never become valid mining tools.
            (
                self.tool.is_some_and(|tool| !tool.mines()),
                "tool",
                "this kind of tool cannot mine blocks",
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
                        || self.partner.is_some()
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
    fn resolve(self, mut block: Block) -> Result<Looks<'a>, ContentError> {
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
            None if full && render == RenderLayer::Opaque => BlockDef::OPAQUE,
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
            Some(SupportFile::Side(SupportSide::Stack)) => {
                (Some(BlockSupport::Stack), None)
            },
            Some(SupportFile::BelowAny { below }) => {
                (None, Some(Ground::Codes(below)))
            },
            Some(SupportFile::BelowTag { below_tag }) => {
                (None, Some(Ground::Tag(below_tag)))
            },
            None => (None, None),
        };
        let arms = block
            .arms
            .map(|arms| self.faces(arms, block.textures.as_ref()))
            .transpose()?;
        // Resolve semantic references before looking for face PNGs.
        let tint = block.tint.map(|tint| self.tint(tint)).transpose()?;
        // Share face fallback, strip validation and box overrides with item models.
        let ItemModel {
            shape,
            textures,
            part_textures,
            ..
        } = self.faces(shape, block.textures.as_ref())?;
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
            .facing(block.facing.then_some(Facing::North))
            .connects(block.connects.map(Into::into))
            .porous(block.porous)
            .climbable(block.climbable)
            .bed(block.bed)
            .sign(block.sign)
            .insulation(block.insulation)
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
            .partner(block.partner)
            .toggles(block.toggles)
            .cut_into(block.cut_into)
            .regrows(block.regrows)
            .berry(block.berry)
            .picked_into(block.picked_into)
            .fires_into(block.fires_into)
            .worked(block.worked)
            .drops(block.drops)
            .tags(block.tags)
            .fuel_hours(block.fuel_hours)
            .file(self.file)
            .build();
        Ok(Looks { def, links, arms })
    }

    /// Resolve the faces of a box model. A plant has none, because it only shows its models.
    fn faces(
        &self,
        shape: ShapeFile,
        textures: Option<&Textures>,
    ) -> Result<ItemModel, ContentError> {
        match (shape.shape.is_plant(), textures) {
            (false, Some(textures)) => ModelFile {
                file: &self.file,
                kind: ModelKind::Block,
            }
            .resolve(shape, textures),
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
#[derive(Clone, TypedBuilder)]
pub(super) struct BlockLinks<'a> {
    pub(super) file: PackFile<'a>,
    #[builder(default)]
    below: Option<Ground>,
    #[builder(default)]
    partner: Option<PartnerFile>,
    #[builder(default)]
    toggles: Option<String>,
    /// The codes of all looks from this file, in the order of [`BlockDef::looks`].
    #[builder(default, setter(skip))]
    pub(super) looks: Arc<[String]>,
    /// What this look adds to the code of its file.
    #[builder(default, setter(skip))]
    pub(super) suffix: String,
    #[builder(default)]
    cut_into: Option<String>,
    #[builder(default)]
    regrows: Option<RegrowthFile>,
    #[builder(default)]
    berry: Option<BerryFile>,
    #[builder(default)]
    picked_into: Option<String>,
    #[builder(default)]
    fires_into: Option<String>,
    #[builder(default)]
    worked: BTreeMap<ToolKind, String>,
    #[builder(default)]
    drops: Option<Vec<DropFile>>,
    // Only the inventory form of the block has these.
    pub(super) tags: Vec<String>,
    #[builder(default)]
    pub(super) fuel_hours: Option<Hours>,
}

impl BlockLinks<'_> {
    /// Resolve full codes, preserving the offending list index, or a tag of all blocks.
    fn link_support(
        &self,
        id: BlockId,
        blocks: &mut BlockRegistry,
        tagged: impl Fn(&str) -> Box<[BlockId]>,
    ) -> Result<(), ContentError> {
        let (key, ids) = match &self.below {
            None => return Ok(()),
            Some(Ground::Tag(tag)) => ("support.below_tag", tagged(tag)),
            Some(Ground::Codes(codes)) => {
                let ids = codes.iter().enumerate().map(|(index, code)| {
                    // Use the exact code so a missing namespace cannot silently bind
                    // locally.
                    blocks.id(code).ok_or_else(|| {
                        self.file.invalid(
                            format!("support.below[{index}]"),
                            format!("unknown block {code}"),
                        )
                    })
                });
                ("support.below", ids.collect::<Result<_, _>>()?)
            },
        };
        if ids.is_empty() {
            return Err(self.file.invalid(key, "expected at least one block"));
        }
        // Mark the resolved shape so mesh workers and picking use the same waterline.
        let floats = ids.iter().any(|&id| blocks.is_fluid(id));
        let def = blocks.def_mut(id);
        if let BlockShape::Plant { floating, .. } = &mut def.shape {
            *floating = floats;
        }
        def.support = Some(BlockSupport::BelowAny(ids));
        Ok(())
    }

    /// Join both halves of a block after checking the target and its only owner.
    fn link_partner(
        &self,
        id: BlockId,
        blocks: &mut BlockRegistry,
    ) -> Result<(), ContentError> {
        let Some(PartnerFile { block: name, at }) = &self.partner else {
            return Ok(());
        };
        let code = self.look(name);
        let own = blocks.def(id).expect("registered block").code.clone();
        // The name of a file can differ from the code of its block.
        let invalid = |reason: &str| {
            let reason = format!("{own} references {code}: {reason}");
            self.file.invalid("partner", reason)
        };
        let other_id =
            blocks.id(&code).ok_or_else(|| invalid("unknown block"))?;
        // Registered IDs are in range, so only a self-reference can alias here.
        let [main, other] = blocks
            .defs
            .get_disjoint_mut([id, other_id].map(|id| usize::from(id.0)))
            .map_err(|_overlap| {
                invalid("a block cannot be its own other half")
            })?;
        if main.shape.is_plant()
            && !(other.shape.is_plant() && other.models.is_empty())
        {
            return Err(invalid(
                "the lower half of a plant already shows both blocks",
            ));
        }
        if !other.no_item {
            return Err(invalid("the other half cannot be an item"));
        }
        // Whichever declaration comes second would give one block two partners.
        if main.partner.is_some() || other.partner.is_some() {
            return Err(invalid("a block cannot belong to both of two pairs"));
        }
        let side = match at {
            PartnerSide::Up => {
                // Even a negotiated registry without the lower half keeps this rule.
                other.support = Some(BlockSupport::BelowAny(Box::new([id])));
                Face::Up
            },
            PartnerSide::Front => main.facing.unwrap_or_default().into(),
        };
        main.partner = Some(Partner {
            block: other_id,
            side,
        });
        other.partner = Some(Partner {
            block: id,
            side: side.opposite(),
        });
        other.bed = main.bed;
        Ok(())
    }

    /// Let two blocks turn into each other, together with their other halves.
    fn link_toggle(
        &self,
        id: BlockId,
        blocks: &mut BlockRegistry,
    ) -> Result<(), ContentError> {
        let Some(name) = &self.toggles else {
            return Ok(());
        };
        let code = self.look(name);
        let invalid = |reason: &str| {
            self.file.invalid("toggles", format!("{code}: {reason}"))
        };
        let other = blocks.id(&code).ok_or_else(|| invalid("unknown block"))?;
        let halves =
            [id, other].map(|id| blocks.def(id).and_then(|def| def.partner));
        let pairs = match halves {
            [None, None] => vec![(id, other)],
            [Some(a), Some(b)] if a.side == b.side => {
                vec![(id, other), (a.block, b.block)]
            },
            _ => return Err(invalid("expected a block of the same size")),
        };
        for (a, b) in pairs {
            for (from, into) in [(a, b), (b, a)] {
                let def = blocks.def_mut(from);
                if from == into || def.toggles.is_some() {
                    return Err(invalid("expected one other look for each"));
                }
                def.toggles = Some(into);
            }
        }
        Ok(())
    }

    /// Name the block of this pack that has the same direction as this one.
    fn look(&self, name: &str) -> String {
        self.file.code(&format!("{name}{}", self.suffix))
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
        if let Some(RegrowthFile {
            into,
            days,
            withers_into,
        }) = &self.regrows
        {
            let into = self.file.block("regrows.into", into, blocks)?;
            let dead = withers_into.as_ref().map(|dead| {
                self.file.block("regrows.withers_into", dead, blocks)
            });
            blocks.def_mut(id).regrows = Some(Regrowth {
                into,
                days: *days,
                withers_into: dead.transpose()?,
            });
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
        if let Some(growth) = def.regrows
            && growth.withers_into.is_none()
            && linked(growth.into).cut_into != Some(id)
        {
            return Err(self.file.invalid(
                "regrows.into",
                "expected a plant that is cut into this block",
            ));
        }
        Ok(())
    }

    /// Resolve what tools make of a block, which has to be as plain as the result.
    fn link_work(
        &self,
        id: BlockId,
        blocks: &mut BlockRegistry,
    ) -> Result<(), ContentError> {
        let plain = |id| blocks.def(id).is_some_and(BlockDef::is_plain);
        let worked = self.worked.iter().map(|(&tool, name)| {
            let into = self.file.block("worked", name, blocks)?;
            if into == id || !plain(id) || !plain(into) {
                let reason = format!(
                    "{name}: expected two different full blocks without contents"
                );
                return Err(self.file.invalid("worked", reason));
            }
            Ok((tool, into))
        });
        let worked = worked.collect::<Result<_, _>>()?;
        blocks.def_mut(id).worked = worked;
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
            let own = items.id(def.family()).map(DropEntry::one);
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
                    .unless(drop.unless)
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
                    blocks.extend(context.resolve(block)?.expand());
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
            links.link_support(id, &mut registry, |tag| {
                let soils = ids().filter(|(_, links)| {
                    links.tags.iter().any(|own| own == tag)
                });
                soils.map(|(id, _)| id).collect()
            })?;
            let looks = links
                .looks
                .iter()
                .map(|code| registry.id(code).expect("expanded together"));
            registry.def_mut(id).looks = looks.collect();
        }
        for (id, links) in ids() {
            links.link_partner(id, &mut registry)?;
            links.link_stub(id, &mut registry)?;
            if let Some(name) = &links.fires_into {
                let fired = links.file.block("fires_into", name, &registry)?;
                registry.def_mut(id).fires_into = Some(fired);
            }
        }
        // Both halves of a block toggle together, so all pairs come first.
        for (id, links) in ids() {
            links.link_toggle(id, &mut registry)?;
        }
        for (id, links) in ids() {
            links.link_work(id, &mut registry)?;
        }
        for ((id, def), links) in registry.iter().skip(1).zip(&links) {
            links.check_stub(id, def, &registry)?;
            if def.shape.is_plant()
                && def.models.is_empty()
                && def.partner.is_none()
            {
                return Err(links.file.invalid(
                    "models",
                    "a plant needs a model unless it is an upper half",
                ));
            }
        }
        Ok((registry, links))
    }

    /// Join both forms of every berry bush, once the fruits have IDs.
    pub(super) fn link_berries(
        &mut self,
        links: &[BlockLinks<'_>],
        items: &ItemRegistry,
    ) -> Result<(), ContentError> {
        let ids = || (1..=u16::MAX).map(BlockId).zip(links);
        for (id, links) in ids() {
            let Some(berry) = &links.berry else { continue };
            let berry = berry.resolve(id, &links.file, self, items)?;
            // Whichever bush comes second would take over the ripe form of the first.
            for form in [berry.green, berry.ripe] {
                if self.berry(form).is_some() {
                    return Err(links.file.invalid(
                        "berry.ripe",
                        "expected a block that is no bush of another berry",
                    ));
                }
                self.def_mut(form).berry = Some(berry.clone());
            }
        }
        for (id, links) in ids() {
            let green = links
                .picked_into
                .as_ref()
                .map(|name| links.file.block("picked_into", name, self));
            let green = green.transpose()?;
            let ripe = self.berry(id).filter(|berry| berry.ripe == id);
            if ripe.map(|berry| berry.green) != green {
                let reason = ripe.map_or_else(
                    || "the bush does not ripen into this block".to_owned(),
                    |berry| {
                        let bush = self.def(berry.green).expect("green bush");
                        format!(
                            "expected {}, which ripens into this",
                            bush.code
                        )
                    },
                );
                return Err(links.file.invalid("picked_into", reason));
            }
            let growth = self.def(id).and_then(|def| def.regrows);
            if let Some(growth) = growth.filter(|g| g.withers_into.is_some())
                && self.berry(growth.into).map(|berry| berry.green)
                    != Some(growth.into)
            {
                return Err(links.file.invalid(
                    "regrows.into",
                    "a cutting grows into a green berry bush",
                ));
            }
        }
        Ok(())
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
