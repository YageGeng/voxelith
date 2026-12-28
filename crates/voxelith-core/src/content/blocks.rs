use std::{collections::BTreeMap, sync::Arc};

use serde::{Deserialize, Deserializer, de::IntoDeserializer};
use typed_builder::TypedBuilder;

use super::{
    BlockArt, BlockCraft, BlockDef, BlockMining, BlockModel, BlockOverlay,
    BlockPlant, BlockRegistry, BlockState, BlockSupport, BlockTint, Container,
    ContentError, DisplayScale, DisplaySize, DropEntry, Furniture, ItemGrip,
    ItemModel, ItemRegistry, Particles, Partner, Regrowth, RenderLayer, TagId,
    ToolKind, WaterUse, WindMode,
    berries::BerryFile,
    colormap::Colormaps,
    def::{ContainerFile, Ground},
    items::DropFile,
    looks::Looks,
    model::{ModelFile, Textures},
    pack::{PackFile, PackLoader},
    patterns::PatternLinks,
    variants::Variants,
};
use crate::{
    BlockId, BlockShape, Face, Facing, Fertility, Pattern, VoxelLayer, Work,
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
    pub(super) variants: Option<Variants>,
    solid: bool,
    // Only omission denotes a cube, or the fixed plate of a stone blank.
    #[serde(default, deserialize_with = "Block::deserialize_present")]
    shape: Option<ShapeFile>,
    // Alternate visual states may have no inventory representation.
    #[serde(default)]
    no_item: bool,
    // These groups apply to the inventory form only.
    #[serde(default)]
    pub(super) tags: Vec<String>,
    // A flat inventory sprite can differ from every placed face.
    item_texture: Option<String>,
    // Forward the inventory grip separately from the block's icon choice.
    #[serde(default)]
    grip: ItemGrip,
    // The size of the inventory form outside of the inventory, as for any other item.
    pub(super) display_size: Option<DisplaySize>,
    #[serde(default)]
    pub(super) display_scale: DisplayScale,
    // Only an explicit attachment constrains a block's neighbors.
    support: Option<SupportFile>,
    #[serde(default)]
    porous: bool,
    // Players move up and down inside the block instead of falling.
    #[serde(default)]
    climbable: bool,
    // Rooms report the mean over their walls.
    #[serde(default)]
    insulation: f32,
    // Earth, pottery and stone say so themselves, so that no cellar has a wall by accident.
    #[serde(default)]
    cellar_wall: bool,
    // Natural land says so itself, so that no work of players feeds or attracts animals.
    ground: Option<Ground>,
    // Only snow and ice close over what stands in their cell.
    #[serde(default)]
    buries: bool,
    #[serde(default)]
    light_emission: LightLevel,
    pub(super) fuel_hours: Option<Hours>,
    #[serde(default)]
    replaceable: bool,
    #[serde(default)]
    render: RenderLayer,
    #[serde(default)]
    fluid: bool,
    // Omission keeps the block out of water, or the water out of its cell.
    #[serde(default)]
    water: WaterUse,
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
    // Only omission follows the shape and the use of water.
    wind: Option<WindMode>,
    tint: Option<Tint>,
    // The colormap of the haze below the surface of a fluid.
    fog: Option<String>,
    #[serde(default)]
    particles: Vec<Particles>,
    // What a solid block turns into with time, while nobody touches it.
    becomes: Option<RegrowthFile>,
    // Few blocks need these groups. Each of them checks what it can by itself.
    plant: Option<PlantFile>,
    container: Option<ContainerFile>,
    state: Option<StateFile>,
    craft: Option<CraftFile>,
}

/// How a plant grows and feeds.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct PlantFile {
    // The stub that a cut leaves, which names this block in turn.
    cut_into: Option<String>,
    regrows: Option<RegrowthFile>,
    // A green bush tells everything about its fruit, and the ripe one names the green one.
    berry: Option<BerryFile>,
    picked_into: Option<String>,
    // The matching tops of plants that grow on themselves.
    #[serde(default)]
    tips: Vec<String>,
}

/// The looks of a block, and the blocks that change along with it.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct StateFile {
    // Players can put the block down in four directions. The file shows it facing north.
    #[serde(default)]
    facing: bool,
    // One of two halves declares the other one, by its code in this pack.
    partner: Option<PartnerFile>,
    // The other look, open or closed, by its code in this pack.
    toggles: Option<String>,
    // Reach out to blocks of this group and to solid sides, with the arms if there are any.
    connects: Option<String>,
    // The boxes that lead to a neighbour in the north, in the syntax of a shape.
    arms: Option<ShapeFile>,
    // The foot of a bed passes it on to the other half.
    furniture: Option<Furniture>,
}

/// What players make out of a block, or inside it.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct CraftFile {
    work: Option<Work>,
    // The block that comes out of the kiln.
    fires_into: Option<String>,
    // What a click with each kind of tool makes of the block.
    #[serde(default)]
    worked: BTreeMap<ToolKind, String>,
    // Only farmland has a fertility, and crops grow nowhere else.
    fertility: Option<Fertility>,
    // Only a pot has soil. Without it, no plant can stand inside the block.
    soil: Option<u8>,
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

/// The other half of a block, and the side of this one on which it stands.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PartnerFile {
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

/// The block that comes by itself, such as a plant that grows back, and the shortest and longest time in days.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RegrowthFile {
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

    /// Reject the first field that contradicts another one.
    fn check(
        &self,
        code: &str,
        file: &PackFile<'_>,
    ) -> Result<(), ContentError> {
        if let Some(plant) = &self.plant {
            plant.check(file)?;
        }
        if let Some(container) = &self.container {
            Container::from(container).check(file)?;
        }
        if let Some(state) = &self.state {
            state.check(file)?;
        }
        if let Some(craft) = &self.craft {
            craft.check(file)?;
        }
        self.check_flat(file)?;
        self.check_groups(code, file)
    }

    /// Check the fields that every block has.
    fn check_flat(&self, file: &PackFile<'_>) -> Result<(), ContentError> {
        let shape = self.shape.as_ref().map(|file| &file.shape);
        let becomes = self.becomes.as_ref();
        file.check([
            // Undeclared variants and escaped markers survive the text substitution.
            (
                !self.code.contains(Self::VARIANT),
                "code",
                "unexpanded {variant}: declare variants and write the placeholder literally",
            ),
            // The box of a plant is only for picking.
            (
                !(self.solid && shape.is_some_and(BlockShape::is_plant)),
                "solid",
                "a plant cannot be solid",
            ),
            (
                !(self.climbable && self.solid),
                "climbable",
                "nobody can get into a solid block",
            ),
            (
                (0.0..=1.0).contains(&self.insulation),
                "insulation",
                "expected 0 to 1",
            ),
            // Ignition tools and weapons must never become valid mining tools.
            (
                self.tool.is_none_or(ToolKind::mines),
                "tool",
                "this kind of tool cannot mine blocks",
            ),
            // A required tier must identify the tool that unlocks this block.
            (
                self.tier == 0 || self.tool.is_some(),
                "tier",
                "a positive tier requires a tool",
            ),
            (
                self.hardness.is_finite(),
                "hardness",
                "expected finite seconds",
            ),
            (
                self.fog.is_none() || self.fluid,
                "fog",
                "only a fluid can surround the eyes",
            ),
            (
                becomes.is_none_or(RegrowthFile::lasts),
                "becomes.days",
                RegrowthFile::DAYS,
            ),
            (
                becomes.is_none_or(|it| it.withers_into.is_none()),
                "becomes.withers_into",
                "only a cutting depends on the climate",
            ),
            // A cell remembers only one time.
            (
                becomes.is_none()
                    || self.plant.is_none()
                        && !shape.is_some_and(BlockShape::is_plant),
                "becomes",
                "a plant regrows instead",
            ),
        ])
    }

    /// Check the groups against each other and against the fields that every block has.
    fn check_groups(
        &self,
        code: &str,
        file: &PackFile<'_>,
    ) -> Result<(), ContentError> {
        let absent = <(PlantFile, StateFile, CraftFile)>::default();
        let growth = self.plant.as_ref().unwrap_or(&absent.0);
        let state = self.state.as_ref().unwrap_or(&absent.1);
        let craft = self.craft.as_ref().unwrap_or(&absent.2);
        let shape = self.shape.as_ref().map(|file| &file.shape);
        let plant = shape.is_some_and(BlockShape::is_plant);
        let full = shape.is_none_or(BlockShape::is_full);
        let blank = craft.work.is_some();
        let hangs =
            matches!(self.support, Some(SupportFile::Side(SupportSide::Above)));
        file.check([
            (
                craft.work != Some(Work::Knapping) || shape.is_none(),
                "shape",
                "a stone blank is always a flat plate",
            ),
            // They show the lump until a player chooses what to make of it.
            (
                craft.work != Some(Work::Clay)
                    || shape.is_some_and(|shape| {
                        matches!(shape, BlockShape::Boxes(_))
                            && !shape.is_full()
                            && shape.collision_boxes().next().is_some()
                    }),
                "shape",
                "a clay blank needs boxes to aim at that do not fill its cell",
            ),
            // The client draws the voxels of a blank itself, in the world and opaque.
            (
                !blank || self.no_item,
                "no_item",
                "a blank cannot be an item",
            ),
            (
                !blank || self.render == RenderLayer::Opaque && !self.fluid,
                "render",
                "a blank is always opaque",
            ),
            // Crops stand on this block and take from it.
            (
                craft.fertility.is_none()
                    || self.solid
                        && !self.fluid
                        && !hangs
                        && !blank
                        && craft.soil.is_none()
                        && self.container.is_none()
                        && state.furniture.is_none(),
                "craft.fertility",
                "only solid ground can be farmland",
            ),
            (
                growth.tips.is_empty() || self.stacks(code),
                "plant.tips",
                "only a plant that supports itself has a top",
            ),
            (
                growth.tips.is_empty()
                    || growth.tips.len() == self.models.len(),
                "plant.tips",
                "expected one top for each model",
            ),
            // Nothing else about a block follows its direction.
            (
                !state.facing
                    || shape.is_none_or(|shape| {
                        matches!(shape, BlockShape::Cube | BlockShape::Boxes(_))
                    }) && state.arms.is_none()
                        && !self.random_rotation
                        && self.overlay.is_none()
                        && self.particles.is_empty()
                        && !self.fluid
                        && craft.soil.is_none()
                        && !blank,
                "state.facing",
                "only plain boxes and models can turn",
            ),
            (
                state.arms.as_ref().is_none_or(|arms| {
                    let boxes = |shape: &BlockShape| match shape {
                        BlockShape::Boxes(_) => Some(shape.boxes().len()),
                        _ => None,
                    };
                    state.connects.is_some()
                        && shape
                            .and_then(boxes)
                            .zip(boxes(&arms.shape))
                            .is_some_and(|(post, arm)| {
                                post + Facing::ALL.len() * arm
                                    <= BlockShape::MAX_BOXES
                            })
                }),
                "state.arms",
                "expected boxes for a block with connects, at most 16 with all four arms",
            ),
            (
                !self.no_item
                    || !self
                        .container
                        .as_ref()
                        .is_some_and(|it| Container::from(it).carried),
                "no_item",
                "a player can only carry an item",
            ),
            // Thaw and snowfall replace these blocks without looking for contents.
            (
                !self.buries || self.container.is_none(),
                "container",
                "snow and ice come and go, so they cannot store items",
            ),
            // The plant takes the second place in the cell, which water needs as well.
            (
                craft.soil.is_none()
                    || !plant
                        && !self.fluid
                        && self.water == WaterUse::Displaces
                        && self.container.is_none()
                        && !self.buries,
                "craft.soil",
                CraftFile::SOIL,
            ),
            // Nothing else fits on the soil, stays there or can be put there.
            (
                !self.potted()
                    || plant
                        && !self.models.is_empty()
                        && state.partner.is_none()
                        && !self.no_item
                        && !hangs
                        && self.water != WaterUse::Needs
                        && self.light_emission.0 == 0,
                "tags",
                "only the item of a low, dark land plant can be potted",
            ),
            // A full block leaves no room for water, plants hang only in the air, and
            // neither light nor the drawing of blanks sees what stands in the water.
            (
                self.water == WaterUse::Displaces
                    || !full
                        && !self.fluid
                        && !hangs
                        && self.light_emission.0 == 0
                        && !blank,
                "water",
                "the block cannot share its cell with water",
            ),
        ])
    }
}

impl RegrowthFile {
    /// Why the days of a change are wrong, whatever changes.
    const DAYS: &str =
        "expected two positive finite numbers, the smaller one first";

    /// Check that the change takes some time and comes to an end.
    fn lasts(&self) -> bool {
        let [min, max] = self.days;
        0. < min && min <= max && max.is_finite()
    }
}

impl PlantFile {
    /// Reject impossible values.
    ///
    /// The fruit is checked along with its references in [`BerryFile::resolve`].
    fn check(&self, file: &PackFile<'_>) -> Result<(), ContentError> {
        let growth = self.regrows.as_ref();
        file.check([(
            growth.is_none_or(RegrowthFile::lasts),
            "plant.regrows.days",
            RegrowthFile::DAYS,
        )])
    }
}

impl StateFile {
    /// Reject the first field that contradicts another one.
    fn check(&self, file: &PackFile<'_>) -> Result<(), ContentError> {
        let ahead = self
            .partner
            .as_ref()
            .is_some_and(|half| half.at == PartnerSide::Front);
        file.check([
            (
                !ahead || self.facing,
                "state.partner.at",
                "only a block with a facing has a front",
            ),
            (
                self.furniture != Some(Furniture::Bed) || ahead,
                "state.furniture",
                "a bed needs its head in front of it",
            ),
            (
                self.furniture != Some(Furniture::Sign) || self.facing,
                "state.furniture",
                "only a block with a facing has a front to write on",
            ),
        ])
    }
}

impl From<&StateFile> for BlockState {
    /// Take over what needs no IDs. The file shows a block that turns facing north.
    fn from(file: &StateFile) -> Self {
        Self::builder()
            .facing(file.facing.then_some(Facing::North))
            .connects(file.connects.as_deref().map(Into::into))
            .furniture(file.furniture)
            .build()
    }
}

impl CraftFile {
    /// Why a block cannot have soil, whatever else it has instead.
    const SOIL: &str = "expected a height in 1..=15 inside an ordinary block";

    /// Reject the first field that contradicts another one.
    fn check(&self, file: &PackFile<'_>) -> Result<(), ContentError> {
        file.check([(
            self.soil.is_none_or(|height| {
                (1..16).contains(&height)
                    && self.work.is_none()
                    && self.fires_into.is_none()
            }),
            "craft.soil",
            Self::SOIL,
        )])
    }
}

impl From<&CraftFile> for BlockCraft {
    /// Take over what needs no IDs.
    fn from(file: &CraftFile) -> Self {
        Self::builder()
            .work(file.work)
            .soil(file.soil)
            .fertility(file.fertility)
            .build()
    }
}

impl From<SupportSide> for BlockSupport {
    /// Take over a support that depends on no other block.
    fn from(side: SupportSide) -> Self {
        match side {
            SupportSide::Below => Self::Below,
            SupportSide::Above => Self::Above,
            SupportSide::Stack => Self::Stack,
        }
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
        block.check(&code, &self.file)?;
        let work = block.craft.as_ref().and_then(|craft| craft.work);
        let mut shape = if work == Some(Work::Knapping) {
            Pattern::PLATE.into()
        } else {
            block.shape.take().unwrap_or_default()
        };
        if let Some(name) = &shape.pattern {
            let form = PatternLinks::form(self.patterns, &self.file, name)?;
            shape.shape.mold(VoxelLayer::faces(&form));
        }
        let full = shape.shape.is_full();
        // Keep fluid rendering independent of collision and light opacity.
        let render = if block.fluid {
            RenderLayer::Fluid
        } else if shape.shape.is_plant() || (full && !block.models.is_empty()) {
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
        let arms = block.state.as_mut().and_then(|state| state.arms.take());
        let arms = arms
            .map(|arms| self.faces(arms, ModelKind::Arms, &block))
            .transpose()?;
        let plant = self.plant(&block)?;
        let (shape, art) = self.art(&mut block, shape, render)?;
        let mining = BlockMining::builder()
            .hardness(block.hardness)
            .tool(block.tool)
            .tier(block.tier);
        let support = match &block.support {
            Some(SupportFile::Side(side)) => Some((*side).into()),
            // Codes in a list wait for the IDs of all blocks.
            _ => None,
        };
        let def = BlockDef::builder()
            .code(code)
            .solid(block.solid)
            .shape(shape)
            .replaceable(block.replaceable)
            .support(support)
            .light_opacity(light_opacity)
            .light_emission(block.light_emission.0)
            .fluid(block.fluid)
            .water(block.water)
            .buries(block.buries)
            .porous(block.porous)
            .climbable(block.climbable)
            .insulation(block.insulation)
            .cellar_wall(block.cellar_wall)
            .ground(block.ground)
            .no_item(block.no_item)
            .grip(block.grip)
            .mining(mining.build())
            .art(art)
            .plant(plant)
            .container(block.container.as_ref().map(Into::into))
            .state(block.state.as_ref().map(Into::into))
            .craft(block.craft.as_ref().map(Into::into))
            .build();
        let links = BlockLinks::builder()
            .file(self.file)
            .block(Arc::new(block))
            .build();
        Ok(Looks { def, links, arms })
    }

    /// Resolve all pictures and models, together with the shape that they cover.
    fn art(
        &self,
        block: &mut Block,
        shape: ShapeFile,
        render: RenderLayer,
    ) -> Result<(BlockShape, BlockArt), ContentError> {
        // Resolve semantic references before looking for face PNGs.
        let tint = block.tint.take().map(|tint| self.tint(tint)).transpose()?;
        // Share face fallback, strip validation and box overrides with item models.
        let ItemModel {
            shape,
            textures,
            part_textures,
            ..
        } = self.faces(shape, ModelKind::Block, block)?;
        let hangs = matches!(
            block.support,
            Some(SupportFile::Side(SupportSide::Above))
        );
        let usual = WindMode::usual(&shape, render, block.water, hangs);
        let wind = block.wind.unwrap_or(usual);
        if !usual.allows(wind) {
            let reason =
                "expected none or a mode that suits this kind of block";
            return Err(self.file.invalid("wind", reason));
        }
        let icon = block.item_texture.as_ref();
        let fog = block.fog.as_ref();
        let art = BlockArt::builder()
            .render(render)
            .textures(textures)
            .part_textures(part_textures)
            .models(self.models("models", &block.models)?)
            .wind(wind)
            .tint(tint)
            .particles(Particles::resolve(
                std::mem::take(&mut block.particles),
                &self.file,
            )?)
            .random_rotation(block.random_rotation)
            .overlay(block.overlay.take().map(|o| self.overlay(o)).transpose()?)
            .fog(
                fog.map(|name| self.colormaps.id(&self.file, "fog", name))
                    .transpose()?,
            )
            .item_texture(
                icon.map(|name| self.file.texture("item_texture", name))
                    .transpose()?,
            )
            .build();
        Ok((shape, art))
    }

    /// Gather what is special about a plant, as far as it needs no IDs.
    fn plant(&self, block: &Block) -> Result<Option<BlockPlant>, ContentError> {
        let file = block.plant.as_ref();
        let potted = block.potted();
        if file.is_none() && !potted {
            return Ok(None);
        }
        let tips = file.map_or(&[][..], |file| &file.tips);
        Ok(Some(
            BlockPlant::builder()
                .potted(potted)
                .tips(self.models("plant.tips", tips)?)
                .build(),
        ))
    }

    /// Resolve the faces of a box model. A plant has none, because it only shows its models.
    fn faces(
        &self,
        shape: ShapeFile,
        kind: ModelKind,
        block: &Block,
    ) -> Result<ItemModel, ContentError> {
        match (shape.shape.is_plant(), &block.textures) {
            (false, Some(textures)) => ModelFile {
                file: &self.file,
                kind,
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

/// A block file whose references to other blocks and items wait until all of them have IDs.
#[derive(Clone, TypedBuilder)]
pub(super) struct BlockLinks<'a> {
    pub(super) file: PackFile<'a>,
    // All looks of a file share it.
    pub(super) block: Arc<Block>,
    /// The codes of all looks from this file, in the order of [`BlockState::looks`].
    #[builder(default, setter(skip))]
    pub(super) looks: Arc<[String]>,
    /// What this look adds to the code of its file.
    #[builder(default, setter(skip))]
    pub(super) suffix: String,
}

impl BlockLinks<'_> {
    /// Find all blocks with a tag, whether they have an item or not. The links of all
    /// blocks start behind the air.
    pub(super) fn tagged(all: &[Self], tag: &str) -> Box<[BlockId]> {
        (1..=u16::MAX)
            .map(BlockId)
            .zip(all)
            .filter(|(_, it)| it.block.tags.iter().any(|own| own == tag))
            .map(|(id, _)| id)
            .collect()
    }

    /// Resolve full codes, preserving the offending list index, or a tag of all blocks.
    fn link_support(
        &self,
        id: BlockId,
        blocks: &mut BlockRegistry,
        all: &[Self],
    ) -> Result<(), ContentError> {
        let (key, ids) = match &self.block.support {
            None | Some(SupportFile::Side(_)) => return Ok(()),
            Some(SupportFile::BelowTag { below_tag }) => {
                ("support.below_tag", Self::tagged(all, below_tag))
            },
            Some(SupportFile::BelowAny { below }) => {
                let ids = below.iter().enumerate().map(|(index, code)| {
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
        let state = self.block.state.as_ref();
        let Some(PartnerFile { block: name, at }) =
            state.and_then(|state| state.partner.as_ref())
        else {
            return Ok(());
        };
        let code = self.look(name);
        let own = blocks.def(id).expect("registered block").code.clone();
        // The name of a file can differ from the code of its block.
        let invalid = |reason: &str| {
            let reason = format!("{own} references {code}: {reason}");
            self.file.invalid("state.partner", reason)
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
            && !(other.shape.is_plant() && other.art.models.is_empty())
        {
            return Err(invalid(
                "the lower half of a plant already shows both blocks",
            ));
        }
        if !other.no_item {
            return Err(invalid("the other half cannot be an item"));
        }
        // Whichever declaration comes second would give one block two partners.
        if main.partner().is_some() || other.partner().is_some() {
            return Err(invalid("a block cannot belong to both of two pairs"));
        }
        let bed = main.furniture().filter(|it| *it == Furniture::Bed);
        if bed.is_some() && other.furniture().is_some() {
            return Err(invalid(
                "the other half of a bed cannot have state.furniture of its own",
            ));
        }
        let side = match at {
            PartnerSide::Up => {
                // Even a negotiated registry without the lower half keeps this rule.
                other.support = Some(BlockSupport::BelowAny(Box::new([id])));
                Face::Up
            },
            PartnerSide::Front => main.facing().unwrap_or_default().into(),
        };
        main.state_mut().partner = Some(Partner {
            block: other_id,
            side,
        });
        let other = other.state_mut();
        other.partner = Some(Partner {
            block: id,
            side: side.opposite(),
        });
        other.furniture = other.furniture.or(bed);
        Ok(())
    }

    /// Let two blocks turn into each other, together with their other halves.
    fn link_toggle(
        &self,
        id: BlockId,
        blocks: &mut BlockRegistry,
    ) -> Result<(), ContentError> {
        let state = self.block.state.as_ref();
        let Some(name) = state.and_then(|state| state.toggles.as_ref()) else {
            return Ok(());
        };
        let code = self.look(name);
        let invalid = |reason: &str| {
            let reason = format!("{code}: {reason}");
            self.file.invalid("state.toggles", reason)
        };
        let other = blocks.id(&code).ok_or_else(|| invalid("unknown block"))?;
        let halves =
            [id, other].map(|id| blocks.def(id).and_then(BlockDef::partner));
        let pairs = match halves {
            [None, None] => vec![(id, other)],
            [Some(a), Some(b)] if a.side == b.side => {
                vec![(id, other), (a.block, b.block)]
            },
            _ => return Err(invalid("expected a block of the same size")),
        };
        for (a, b) in pairs {
            for (from, into) in [(a, b), (b, a)] {
                let state = blocks.def_mut(from).state_mut();
                if from == into || state.toggles.is_some() {
                    return Err(invalid("expected one other look for each"));
                }
                state.toggles = Some(into);
            }
        }
        Ok(())
    }

    /// Name the block of this pack that has the same direction as this one.
    fn look(&self, name: &str) -> String {
        self.file.code(&format!("{name}{}", self.suffix))
    }

    /// Resolve what a block or a plant turns into with time.
    fn regrowth(
        &self,
        key: &str,
        file: &RegrowthFile,
        blocks: &BlockRegistry,
    ) -> Result<Regrowth, ContentError> {
        let find = |field, name| {
            self.file.block(format!("{key}.{field}"), name, blocks)
        };
        let dead = file.withers_into.as_ref();
        Ok(Regrowth {
            into: find("into", &file.into)?,
            days: file.days,
            withers_into: dead
                .map(|dead| find("withers_into", dead))
                .transpose()?,
        })
    }

    /// Resolve a plant and its stub, which can come in either order.
    fn link_stub(
        &self,
        id: BlockId,
        blocks: &mut BlockRegistry,
    ) -> Result<(), ContentError> {
        if let Some(file) = &self.block.becomes {
            let growth = self.regrowth("becomes", file, blocks)?;
            blocks.def_mut(id).becomes = Some(growth);
        }
        let Some(file) = &self.block.plant else {
            return Ok(());
        };
        if let Some(name) = &file.cut_into {
            let stub = self.file.block("plant.cut_into", name, blocks)?;
            let plant = blocks.def_mut(id).plant_mut();
            plant.cut_into = Some(stub);
        }
        if let Some(growth) = &file.regrows {
            let growth = self.regrowth("plant.regrows", growth, blocks)?;
            let plant = blocks.def_mut(id).plant_mut();
            plant.regrows = Some(growth);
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
        let cut_into = |def: &BlockDef| def.plant.as_ref()?.cut_into;
        if let Some(stub) = cut_into(def).map(linked)
            && (stub.regrows().map(|growth| growth.into) != Some(id)
                || !stub.shape.is_plant()
                || stub.water != def.water
                || stub.support != def.support)
        {
            return Err(self.file.invalid(
                "plant.cut_into",
                "expected a plant for the same places that regrows into this block",
            ));
        }
        if let Some(growth) = def.regrows()
            && growth.withers_into.is_none()
            && cut_into(linked(growth.into)) != Some(id)
        {
            return Err(self.file.invalid(
                "plant.regrows.into",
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
        let Some(craft) = &self.block.craft else {
            return Ok(());
        };
        let plain = |id| blocks.def(id).is_some_and(BlockDef::is_plain);
        let worked = craft.worked.iter().map(|(&tool, name)| {
            let into = self.file.block("craft.worked", name, blocks)?;
            if into == id || !plain(id) || !plain(into) {
                let reason = format!(
                    "{name}: expected two different full blocks without contents"
                );
                return Err(self.file.invalid("craft.worked", reason));
            }
            Ok((tool, into))
        });
        let worked = worked.collect::<Result<_, _>>()?;
        blocks.def_mut(id).craft_mut().worked = worked;
        Ok(())
    }

    /// Find the groups that the two halves of a container are for.
    pub(super) fn sections(
        &self,
        items: &ItemRegistry,
    ) -> Result<Option<[TagId; 2]>, ContentError> {
        let file = self.block.container.as_ref();
        let Some([first, second]) =
            file.and_then(|file| file.sections.as_ref())
        else {
            return Ok(None);
        };
        // The slots on the back take anything.
        if file.is_some_and(|file| Container::from(file).carried) {
            return Err(self.file.invalid(
                "container.sections",
                "expected a container that stays where it is",
            ));
        }
        if file.is_some_and(|file| Container::from(file).rows() != 2) {
            return Err(self.file.invalid(
                "container.sections",
                "expected one row of slots for each group",
            ));
        }
        let tag = |index, name: &str| {
            let key = format!("container.sections[{index}]");
            self.file.tag(key, name, items)
        };
        Ok(Some([tag(0, first)?, tag(1, second)?]))
    }

    /// Resolve explicit drops or let the block drop itself.
    pub(super) fn drops(
        &self,
        def: &BlockDef,
        items: &ItemRegistry,
    ) -> Result<Vec<DropEntry>, ContentError> {
        let Some(drops) = &self.block.drops else {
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
                    .item(self.file.product(&key("item"), &drop.item, items)?)
                    .count(min..=max)
                    .chance(drop.chance)
                    .tool(drop.tool)
                    .unless(drop.unless)
                    .seed(drop.seed)
                    .build())
            })
            .collect()
    }
}

impl BlockRegistry {
    pub(super) const DIRECTORY: &str = "blocks";

    /// Load the blocks of all packs with IDs in the order of their codes.
    ///
    /// The links follow the same order and start behind the air.
    pub(super) fn load<'a>(
        packs: &'a [PackLoader],
        colormaps: Colormaps,
        patterns: &[PatternLinks<'a>],
    ) -> Result<(Self, Vec<BlockLinks<'a>>), ContentError> {
        let mut blocks = Vec::new();
        for file in PackLoader::files(packs, Self::DIRECTORY)? {
            for (block, file) in Block::read(file)? {
                let context = BlockFile {
                    file,
                    colormaps: &colormaps,
                    patterns,
                };
                blocks.extend(context.resolve(block)?.expand());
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
        let (defs, all): (_, Vec<_>) = blocks.into_iter().unzip();
        let mut registry = Self::from_ordered(defs, colormaps.maps)?;
        let ids = || (1..=u16::MAX).map(BlockId).zip(&all);
        for (id, links) in ids() {
            links.link_support(id, &mut registry, &all)?;
            if links.looks.is_empty() {
                continue;
            }
            let looks = links
                .looks
                .iter()
                .map(|code| registry.id(code).expect("expanded together"))
                .collect();
            registry.def_mut(id).state_mut().looks = looks;
        }
        for (id, links) in ids() {
            links.link_partner(id, &mut registry)?;
            links.link_stub(id, &mut registry)?;
            let craft = links.block.craft.as_ref();
            if let Some(name) = craft.and_then(|it| it.fires_into.as_ref()) {
                let file = &links.file;
                let fired = file.block("craft.fires_into", name, &registry)?;
                let craft = registry.def_mut(id).craft_mut();
                craft.fires_into = Some(fired);
            }
        }
        // Both halves of a block toggle together, so all pairs come first.
        for (id, links) in ids() {
            links.link_toggle(id, &mut registry)?;
        }
        for (id, links) in ids() {
            links.link_work(id, &mut registry)?;
        }
        for ((id, def), links) in registry.iter().skip(1).zip(&all) {
            links.check_stub(id, def, &registry)?;
            if def.shape.is_plant()
                && def.art.models.is_empty()
                && def.partner().is_none()
            {
                return Err(links.file.invalid(
                    "models",
                    "a plant needs a model unless it is an upper half",
                ));
            }
        }
        Ok((registry, all))
    }

    /// Join both forms of every berry bush, once the fruits have IDs.
    pub(super) fn link_berries(
        &mut self,
        links: &[BlockLinks<'_>],
        items: &ItemRegistry,
    ) -> Result<(), ContentError> {
        let ids = || (1..=u16::MAX).map(BlockId).zip(links);
        for (id, links) in ids() {
            let plant = links.block.plant.as_ref();
            let Some(berry) = plant.and_then(|plant| plant.berry.as_ref())
            else {
                continue;
            };
            let berry = berry.resolve(id, &links.file, self, items)?;
            // Whichever bush comes second would take over the ripe form of the first.
            for form in [berry.green, berry.ripe] {
                if self.berry(form).is_some() {
                    return Err(links.file.invalid(
                        "plant.berry.ripe",
                        "expected a block that is no bush of another berry",
                    ));
                }
                let plant = self.def_mut(form).plant_mut();
                plant.berry = Some(berry.clone());
            }
        }
        for (id, links) in ids() {
            let plant = links.block.plant.as_ref();
            let green = plant
                .and_then(|plant| plant.picked_into.as_ref())
                .map(|name| links.file.block("plant.picked_into", name, self));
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
                return Err(links.file.invalid("plant.picked_into", reason));
            }
            let growth = self.def(id).and_then(BlockDef::regrows);
            if let Some(growth) = growth.filter(|g| g.withers_into.is_some())
                && self.berry(growth.into).map(|berry| berry.green)
                    != Some(growth.into)
            {
                return Err(links.file.invalid(
                    "plant.regrows.into",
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
