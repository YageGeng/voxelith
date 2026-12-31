//! What a block is, once every name in its file has become an ID or a path.
//!
//! What every block has stays on [`BlockDef`] itself. The rest forms groups, and those that
//! only few blocks need are absent from all others.
use std::{num::NonZeroU8, path::PathBuf, sync::Arc};

use serde::Deserialize;
use typed_builder::TypedBuilder;

use super::{
    Berry, BlockModel, BlockRegistry, BlockTint, Climate, ColormapId,
    ContentError, Crop, DropEntry, ItemDef, ItemGrip, ItemId, Loot, LootEntry,
    Particles, Quotable, TagId, TextureRef, ToolKind, pack::PackFile,
};
use crate::{
    BlockId, BlockPos, BlockShape, Conveyor, Face, Facing, Fertility,
    HOURS_PER_DAY, VoxelLayer, Work,
};

/// Separate face visibility from collision and fluid behavior.
#[derive(Deserialize, Copy, Clone, Debug, PartialEq, Eq, Hash, Default)]
#[serde(rename_all = "lowercase")]
pub enum RenderLayer {
    #[default]
    Opaque,
    Cutout,
    // Cards that show both sides. Plants and full blocks with models get this layer.
    #[serde(skip)]
    Foliage,
    Translucent,
    // Only the fluid flag selects this layer.
    #[serde(skip)]
    Fluid,
}

impl RenderLayer {
    /// Select the translucent atlas independently of each layer's blend mode.
    pub const fn uses_translucent_atlas(self) -> bool {
        matches!(self, Self::Fluid | Self::Translucent)
    }

    /// Visit every possible mesh slot when retiring a chunk.
    pub const ALL: [Self; 5] = [
        Self::Opaque,
        Self::Cutout,
        Self::Foliage,
        Self::Translucent,
        Self::Fluid,
    ];
}

/// How a block gets along with water in its own cell.
#[derive(Deserialize, Copy, Clone, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum WaterUse {
    /// Push the water out. A block that needs support stays on dry land instead.
    #[default]
    #[serde(skip)]
    Displaces,
    /// Stand on dry land as well as inside water.
    Holds,
    /// Live inside water only.
    Needs,
}

/// How the air, or the water around it, moves a plant or leaves.
#[derive(Deserialize, Copy, Clone, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum WindMode {
    /// Stand still, like corals and whatever lies on the ground.
    #[default]
    None,
    /// Woody or low, like bushes.
    Weak,
    /// Grass, flowers and grain.
    Normal,
    /// Long stalks that bend far, like reeds.
    Tall,
    /// Tremble on the spot as part of a crown.
    Leaves,
    /// Follow the current under water, and nothing else.
    Aquatic,
}

impl WindMode {
    /// Choose what most blocks of a kind do. Only plants and leaves move at all.
    ///
    /// The links of a hanging plant tremble like leaves, because they have no common root
    /// to bend from.
    pub(super) fn usual(
        shape: &BlockShape,
        layer: RenderLayer,
        water: WaterUse,
        hangs: bool,
    ) -> Self {
        match (shape.is_plant(), water) {
            (true, WaterUse::Needs) => Self::Aquatic,
            (true, _) if hangs => Self::Leaves,
            (true, _) => Self::Normal,
            // The only full blocks that consist of cards.
            _ if layer == RenderLayer::Foliage => Self::Leaves,
            _ => Self::None,
        }
    }

    /// Check what a file asks for against the usual mode of its block. Anything may stand
    /// still, and only rooted plants on land have a choice beyond that.
    pub(super) fn allows(self, wanted: Self) -> bool {
        wanted == Self::None
            || wanted == self
            || self == Self::Normal && matches!(wanted, Self::Weak | Self::Tall)
    }
}

/// What a block stores, in full rows of slots.
#[derive(Copy, Clone, Debug, PartialEq, TypedBuilder)]
pub struct Container {
    pub slots: u8,
    /// Multiplies the speed at which the food inside spoils.
    #[builder(default = 1.)]
    pub spoilage: f32,
    /// A player can take this container onto the back with everything in it.
    #[builder(default)]
    pub carried: bool,
    /// The groups that the first and the second half of the slots are for. Without them
    /// everything goes everywhere.
    #[builder(default)]
    pub sections: Option<[TagId; 2]>,
}

/// The storage of a block file, whose groups wait for the items.
#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct ContainerFile {
    slots: u8,
    spoilage: Option<f32>,
    #[serde(default)]
    carried: bool,
    pub(super) sections: Option<[String; 2]>,
}

impl From<&ContainerFile> for Container {
    /// Spoil food as fast as in a bag unless the file says something else.
    fn from(file: &ContainerFile) -> Self {
        Self::builder()
            .slots(file.slots)
            .spoilage(file.spoilage.unwrap_or(1.))
            .carried(file.carried)
            .build()
    }
}

impl Quotable for Container {
    /// Tell how much it stores, and how long food keeps there.
    fn quote(&self, field: &str) -> Option<String> {
        Some(match field {
            "slots" => self.slots.to_string(),
            "spoilage" => self.spoilage.to_string(),
            _ => return None,
        })
    }
}

impl Container {
    /// The most slots that a block may have to be carried on the back.
    pub const CARRIED_SLOTS: usize = 18;
    /// The longest row that fits on the screen.
    const COLUMNS: u8 = 9;

    /// Tell whether a slot is for this kind of item.
    pub fn takes(&self, slot: usize, item: &ItemDef) -> bool {
        self.sections.is_none_or(|[first, second]| {
            let tag = if slot * 2 < usize::from(self.slots) {
                first
            } else {
                second
            };
            item.tags.contains(&tag)
        })
    }

    /// Lay the slots out in three rows, or in two if three do not come out even.
    pub fn rows(self) -> u8 {
        if self.slots.is_multiple_of(3) { 3 } else { 2 }
    }

    /// Count the slots in each of these rows.
    pub fn columns(self) -> u8 {
        self.slots / self.rows()
    }

    /// Reject impossible values in the file that this comes from.
    pub(super) fn check(self, file: &PackFile<'_>) -> Result<(), ContentError> {
        file.check([
            (
                self.slots.is_multiple_of(self.rows())
                    && (1..=Self::COLUMNS).contains(&self.columns()),
                "container.slots",
                "expected a multiple of 3 up to 27 or of 2 up to 18",
            ),
            (
                self.spoilage.is_finite() && self.spoilage >= 0.,
                "container.spoilage",
                "expected a finite nonnegative value",
            ),
            (
                !self.carried || usize::from(self.slots) <= Self::CARRIED_SLOTS,
                "container.carried",
                "expected a container of at most 18 slots",
            ),
        ])
    }
}

/// The other half of a block that takes two cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Partner {
    pub block: BlockId,
    /// The side on which the other half stands.
    pub side: Face,
}

/// What a block becomes by itself: a stub the plant again, a cutting a bush, and rot
/// compost.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Regrowth {
    pub into: BlockId,
    /// The shortest and the longest time that it takes.
    pub days: [f32; 2],
    /// What is left of a cutting in the wrong climate. A stub grows anywhere.
    pub withers_into: Option<BlockId>,
}

impl Regrowth {
    /// Settle the time of one plant by where and when it was cut or planted, in world
    /// hours.
    ///
    /// Neighbours of the same hour therefore grow one after another.
    pub fn due(&self, pos: BlockPos, cut: u32) -> f64 {
        let [min, max] = self.days.map(f64::from);
        f64::from(cut) + (min + (max - min) * pos.fraction(cut)) * HOURS_PER_DAY
    }

    /// Judge a place by its annual means, which alone decide what becomes of a cutting.
    pub fn climate(
        &self,
        blocks: &BlockRegistry,
        temperature: f32,
        rain: f32,
    ) -> Climate {
        let bush = self.withers_into.and_then(|_| blocks.def(self.into));
        bush.and_then(BlockDef::berry)
            .map_or(Climate::Suitable, |berry| {
                berry.habitat.judge(temperature, rain)
            })
    }

    /// Tell a cutting, which can wither, from the stub of a plant.
    pub fn is_cutting(&self) -> bool {
        self.withers_into.is_some()
    }

    /// Name what stands here once the time is up.
    pub fn outcome(&self, climate: Climate) -> BlockId {
        match self.withers_into {
            Some(dead) if climate != Climate::Suitable => dead,
            _ => self.into,
        }
    }

    /// Translate all blocks. Without one of them the growth never ends.
    fn remapped(self, ids: &Remap<'_>) -> Option<Self> {
        let Self {
            into,
            days,
            withers_into,
        } = self;
        let withers_into = match withers_into {
            Some(dead) => Some((ids.block)(dead)?),
            None => None,
        };
        Some(Self {
            into: (ids.block)(into)?,
            days,
            withers_into,
        })
    }
}

/// Resolve artwork before publishing the face mask to mesh workers.
#[derive(Clone, Debug)]
pub struct BlockOverlay {
    pub faces: [bool; 6],
    pub texture: PathBuf,
    pub tint: bool,
}

/// A block's required neighbor, expressed in the current registry's ID space.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockSupport {
    /// Rest on a solid block with a complete top face.
    Below,
    /// Rest on one of these blocks regardless of its geometry.
    BelowAny(Box<[BlockId]>),
    /// Hang from a solid bottom face or another block of the same kind.
    Above,
    /// Hang from a solid bottom face or from one of these blocks.
    AboveAny(Box<[BlockId]>),
    /// Rest on a complete top face or on another block of the same kind.
    Stack,
    /// Lean on a complete solid side, in the direction that this block faces.
    Wall,
    /// Hang like [`Self::Above`], or lean like [`Self::Wall`].
    Hang,
}

/// How far the hold of a block reaches that bodies can climb.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Climb {
    /// Carries every body that is anywhere inside of it. It ends a fall like the ground.
    Frame,
    /// A ladder or a rope only carries whoever is right in front of it, so that nobody who
    /// brushes against it gets stuck. It catches a fall without any harm.
    Line,
}

/// How long a block resists a player, and what comes out of it.
#[derive(Clone, Debug, TypedBuilder)]
#[builder(builder_method(vis = "pub(super)"), builder_type(vis = "pub(super)"))]
pub struct BlockMining {
    /// Seconds by hand. Nobody can mine a block with a negative value.
    pub hardness: f32,
    #[builder(default)]
    pub tool: Option<ToolKind>,
    #[builder(default)]
    pub tier: u8,
    // Drops wait for the items, which have IDs only after the blocks.
    #[builder(default)]
    pub drops: Vec<DropEntry>,
    /// What somebody has left inside, which only comes out when the block breaks.
    #[builder(default)]
    pub loot: Option<Loot>,
}

/// Everything about a block that only matters to the eye.
#[derive(Clone, Debug, TypedBuilder)]
#[builder(builder_method(vis = "pub(super)"), builder_type(vis = "pub(super)"))]
pub struct BlockArt {
    /// Built-in air has no mesh layer regardless of this default.
    #[builder(default)]
    pub render: RenderLayer,
    /// Absolute paths in Face::ALL order, empty for built-in air.
    pub textures: [TextureRef; 6],
    /// One override per retained box, including the implicit cube.
    #[builder(default = Box::new([None]))]
    pub part_textures: Box<[Option<TextureRef>]>,
    /// How far the artwork of each box is turned along with it.
    #[builder(default = Box::new([Facing::North]))]
    pub part_facings: Box<[Facing]>,
    /// Interchangeable forms of a plant or leaves, or decoration on another block.
    /// One of them appears at each position.
    #[builder(default)]
    pub models: Arc<[BlockModel]>,
    /// How the wind or the current moves these models.
    #[builder(default)]
    pub wind: WindMode,
    /// Preserve the original texture colors for air and blocks without tint.
    #[builder(default)]
    pub tint: Option<BlockTint>,
    /// What rises from a burning block, painted in this order.
    #[builder(default)]
    pub particles: Vec<Particles>,
    /// Rotate horizontal UVs by a position-dependent quarter turn count.
    #[builder(default)]
    pub random_rotation: bool,
    #[builder(default)]
    pub overlay: Option<BlockOverlay>,
    /// The colors of the haze that surrounds eyes inside this fluid.
    #[builder(default)]
    pub fog: Option<ColormapId>,
    /// The inventory icon may differ from the held, dropped and placed geometry.
    #[builder(default)]
    pub item_texture: Option<PathBuf>,
}

/// How a plant grows and feeds.
///
/// Plants with nothing to tell, such as grass, do without it. [`BlockShape::is_plant`]
/// recognizes the shape of a plant.
#[derive(Clone, Debug, TypedBuilder)]
#[builder(builder_method(vis = "pub(super)"), builder_type(vis = "pub(super)"))]
pub struct BlockPlant {
    /// The stub that stays when a player breaks either half of this plant.
    #[builder(default)]
    pub cut_into: Option<BlockId>,
    /// What this stub or cutting becomes after a few days with room above it.
    #[builder(default)]
    pub(crate) regrows: Option<Regrowth>,
    /// The fruit of this bush, whether it is ripe or not.
    #[builder(default)]
    pub(crate) berry: Option<Berry>,
    /// What grows here, if this is a living crop on farmland or in the wild.
    #[builder(default)]
    pub(crate) crop: Option<Arc<Crop>>,
    /// The satiety of everything raw that this plant yields on average, with its fruit
    /// in season and the root under its stub.
    #[builder(default)]
    pub food: f32,
    /// Whether this plant can stand in a pot.
    #[builder(default)]
    pub(crate) potted: bool,
    /// The topmost link of a stem shows these in place of its models, one for one.
    #[builder(default)]
    pub tips: Arc<[BlockModel]>,
}

/// What a player does on a block besides working on it. No block serves for two things.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Furniture {
    /// Players can sleep on either half of this block and return to it after death.
    Bed,
    /// Players can write on the front of this block, which always has a facing.
    Sign,
    /// Somebody stands in the place of both halves of this block and trades with players.
    Trader,
}

/// Land as nature makes it. Neither fields nor walls of rammed earth are any.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Ground {
    /// Grass and bare earth, on which something grows that animals eat.
    Pasture,
    /// Sand, gravel and snow, where they can live but find little.
    Barren,
}

/// What a channel or a gate does with fresh water from a neighbour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flow {
    /// A shut gate, which nothing gets through.
    Shut,
    /// Empty. This is the same block full of water.
    Dry(BlockId),
    /// Full of water, as good for a field as a lake. This is the same block without any.
    Wet(BlockId),
}

impl Quotable for Flow {
    /// Tell how far the water of a lake goes.
    fn rule(field: &str) -> Option<f64> {
        (field == "length").then_some(Self::LENGTH as f64)
    }
}

impl Flow {
    /// So many cells of a channel get water from the same lake, one behind the other.
    pub const LENGTH: usize = 48;

    /// Translate the other look, without which nothing flows here.
    fn remapped(self, ids: &Remap<'_>) -> Option<Self> {
        Some(match self {
            Self::Shut => Self::Shut,
            Self::Dry(wet) => Self::Dry((ids.block)(wet)?),
            Self::Wet(dry) => Self::Wet((ids.block)(dry)?),
        })
    }
}

/// Which of several looks a block has, and the blocks that change along with it.
#[derive(Clone, Debug, TypedBuilder)]
#[builder(builder_method(vis = "pub(super)"), builder_type(vis = "pub(super)"))]
pub struct BlockState {
    /// Where this block faces, if players can turn it.
    #[builder(default)]
    pub(crate) facing: Option<Facing>,
    /// The code of the block that this one is only another look of.
    #[builder(default)]
    pub(crate) look_of: Option<String>,
    /// Every look from the same file: one per [`Facing`], or one per set of joined sides
    /// as a mask with a bit per facing.
    #[builder(default)]
    pub looks: Arc<[BlockId]>,
    /// Blocks of the same group reach out to each other.
    #[builder(default)]
    pub(crate) connects: Option<Arc<str>>,
    /// What a right click turns this block into, and back again.
    #[builder(default)]
    pub(crate) toggles: Option<BlockId>,
    /// The same block on end. Players put either of them down along the side that they
    /// click on.
    #[builder(default)]
    pub(crate) upright: Option<BlockId>,
    /// The other half, without which this one cannot stay.
    #[builder(default)]
    pub(crate) partner: Option<Partner>,
    #[builder(default)]
    pub(crate) furniture: Option<Furniture>,
    /// How many degrees warmer somebody is who lies in this bed.
    #[builder(default)]
    pub(crate) bedding: f32,
    /// How water runs through it, which makes it a channel instead of a fence.
    #[builder(default)]
    pub(crate) flow: Option<Flow>,
}

/// A part of a way that liquid takes by its own weight. It only ever goes down or sideways.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Duct {
    /// Joins all gutters beside it, and lets everything fall into what is below.
    Gutter,
    /// Leads straight down.
    Pipe,
    /// Shut, on the side of the barrel in front of it.
    Tap,
    /// Lets the barrel in front of it run out below.
    OpenTap,
}

impl Quotable for Duct {
    /// Tell how far liquid gets, and how many liters run out in a second.
    fn rule(field: &str) -> Option<f64> {
        Some(match field {
            "length" => Self::LENGTH as f64,
            "flow" => f64::from(Self::FLOW),
            _ => return None,
        })
    }
}

impl Duct {
    /// The most cells between a source and where it runs out.
    pub const LENGTH: usize = 64;
    /// The liters that run out of one end in a second.
    pub const FLOW: u16 = 2;
}

/// How long the coals of a forge glow after a push at some bellows.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Bellows {
    /// The minutes of world time that one push is good for.
    pub puff: f32,
    /// The most minutes that many of them add up to.
    pub lungs: f32,
}

impl Bellows {
    /// Check that a push does something, and not for ever.
    pub(super) fn is_valid(self) -> bool {
        self.puff > 0. && (self.puff..=600.).contains(&self.lungs)
    }
}

impl Quotable for Bellows {
    /// Tell for how many minutes of world time they blow, in one push and at the most.
    fn quote(&self, field: &str) -> Option<String> {
        Some(match field {
            "puff" => self.puff.to_string(),
            "lungs" => self.lungs.to_string(),
            _ => return None,
        })
    }
}

/// What players make out of a block, or inside it.
#[derive(Clone, Debug, TypedBuilder)]
#[builder(builder_method(vis = "pub(super)"), builder_type(vis = "pub(super)"))]
pub struct BlockCraft {
    /// The craft that gives this blank its shape, voxel by voxel.
    #[builder(default)]
    pub(crate) work: Option<Work>,
    /// What a kiln makes of this raw piece.
    #[builder(default)]
    pub fires_into: Option<BlockId>,
    /// How hot the fire has to be for that, in degrees Celsius. A pit is only hot enough for
    /// clay, which asks for nothing.
    #[builder(default)]
    pub fires_at: u16,
    /// Covers a raw piece, which stays in the same cell until it is fired.
    #[builder(default)]
    pub(crate) kiln: bool,
    /// What a click with each kind of tool makes of this block.
    #[builder(default)]
    pub(crate) worked: Box<[(ToolKind, BlockId)]>,
    /// The tier of the metals that players can forge on it.
    #[builder(default)]
    pub(crate) anvil: Option<NonZeroU8>,
    /// The height in pixels of the soil in which a plant may stand.
    #[builder(default)]
    pub(crate) soil: Option<u8>,
    /// How well crops grow on this farmland.
    #[builder(default)]
    pub(crate) fertility: Option<Fertility>,
    /// How many liters this barrel holds.
    #[builder(default)]
    pub(crate) barrel: Option<u16>,
    /// How liquid runs through it.
    #[builder(default)]
    pub(crate) duct: Option<Duct>,
    /// How it leads things on to a container.
    #[builder(default)]
    pub(crate) conveys: Option<Conveyor>,
    /// How it blows into the forge in front of it.
    #[builder(default)]
    pub(crate) bellows: Option<Bellows>,
}

/// One kind of block. Only the loader builds them, and a registry only lends them.
#[derive(Debug, Clone, TypedBuilder)]
#[builder(builder_method(vis = "pub(super)"), builder_type(vis = "pub(super)"))]
pub struct BlockDef {
    pub code: String,
    pub solid: bool,
    // Air uses the same geometry defaults but never emits collision boxes.
    #[builder(default)]
    pub shape: BlockShape,
    #[builder(default)]
    pub replaceable: bool,
    /// Omission leaves the block independent of both vertical neighbors.
    #[builder(default)]
    pub support: Option<BlockSupport>,
    /// Resolved skylight attenuation, independent of collision.
    pub light_opacity: u8,
    // Only placed-block properties survive item registration.
    #[builder(default)]
    pub light_emission: u8,
    #[builder(default)]
    pub fluid: bool,
    #[builder(default)]
    pub water: WaterUse,
    /// Whether this block closes over the plants in its cell, as snow and ice do.
    #[builder(default)]
    pub buries: bool,
    /// Whether air and rain get through, whatever the shape looks like.
    #[builder(default)]
    pub porous: bool,
    /// Bodies inside this block hold on to it instead of falling.
    #[builder(default)]
    pub(crate) climbable: bool,
    /// Whether this lies on the ground above some ore, which is worth a mark on the map.
    #[builder(default)]
    pub ore_trace: bool,
    /// How fast everybody walks on top of it, next to bare ground.
    #[builder(default = 1.)]
    pub pace: f32,
    /// How well the block keeps the warmth in, from zero to one.
    #[builder(default)]
    pub insulation: f32,
    /// Whether this is earth, pottery or stone, which keeps a cellar cool.
    #[builder(default)]
    pub cellar_wall: bool,
    /// What animals find on this land, unless it is the work of players.
    #[builder(default)]
    pub(crate) ground: Option<Ground>,
    #[builder(default)]
    pub no_item: bool,
    /// The block item inherits its grip when the block prefix is registered.
    #[builder(default)]
    pub grip: ItemGrip,
    /// What a filled bin or pan turns into after a few days. Plants regrow instead.
    #[builder(default)]
    pub becomes: Option<Regrowth>,
    pub mining: BlockMining,
    pub art: BlockArt,
    #[builder(default)]
    pub plant: Option<BlockPlant>,
    /// Store items and show them on a right click.
    #[builder(default)]
    pub container: Option<Container>,
    #[builder(default)]
    pub state: Option<BlockState>,
    #[builder(default)]
    pub craft: Option<BlockCraft>,
}

/// Where the blocks and items of one registry are in another one, if they are there.
///
/// Every definition names all its fields when it translates itself, even those without an
/// ID. A new field therefore does not compile until somebody has decided about it.
pub(super) struct Remap<'a> {
    pub(super) block: &'a dyn Fn(BlockId) -> Option<BlockId>,
    pub(super) item: &'a dyn Fn(ItemId) -> Option<ItemId>,
}

impl BlockDef {
    /// Translate every ID. A partial registry must never point at an unrelated block.
    pub(super) fn remap(&mut self, ids: &Remap<'_>) {
        let Self {
            mining,
            plant,
            state,
            craft,
            support,
            becomes,
            // Colormaps keep their local IDs, and the code names a look for good.
            art:
                BlockArt {
                    render: _,
                    textures: _,
                    part_textures: _,
                    part_facings: _,
                    models: _,
                    wind: _,
                    tint: _,
                    particles: _,
                    random_rotation: _,
                    overlay: _,
                    fog: _,
                    item_texture: _,
                },
            container:
                None
                | Some(Container {
                    slots: _,
                    spoilage: _,
                    carried: _,
                    // Tags keep their local IDs in every registry.
                    sections: _,
                }),
            code: _,
            solid: _,
            shape: _,
            replaceable: _,
            light_opacity: _,
            light_emission: _,
            fluid: _,
            water: _,
            buries: _,
            porous: _,
            climbable: _,
            ore_trace: _,
            pace: _,
            insulation: _,
            cellar_wall: _,
            ground: _,
            no_item: _,
            grip: _,
        } = self;
        mining.remap(ids);
        *becomes = becomes.and_then(|it| it.remapped(ids));
        if let Some(plant) = plant {
            plant.remap(ids);
        }
        if let Some(state) = state {
            state.remap(ids);
        }
        if let Some(craft) = craft {
            craft.remap(ids);
        }
        if let Some(support) = support {
            support.remap(ids);
        }
    }
}

impl BlockSupport {
    /// Translate the carriers. Without any of them the list allows nothing of its own, unlike
    /// absent support.
    fn remap(&mut self, ids: &Remap<'_>) {
        match self {
            Self::BelowAny(carriers) | Self::AboveAny(carriers) => {
                let known = carriers.iter().filter_map(|&id| (ids.block)(id));
                *carriers = known.collect();
            },
            Self::Below
            | Self::Above
            | Self::Stack
            | Self::Wall
            | Self::Hang => {},
        }
    }
}

impl BlockMining {
    /// Translate the drops and the loot. Local packs may have rewards that a server does not
    /// know.
    fn remap(&mut self, ids: &Remap<'_>) {
        let Self {
            drops,
            loot,
            hardness: _,
            tool: _,
            tier: _,
        } = self;
        drops.retain_mut(|entry| {
            let DropEntry {
                item,
                count: _,
                chance: _,
                tool: _,
                unless: _,
                seed: _,
            } = entry;
            (ids.item)(*item).map(|id| *item = id).is_some()
        });
        if let Some(Loot { entries, draws: _ }) = loot {
            let known = entries.iter().filter_map(|entry| {
                let LootEntry {
                    item,
                    count,
                    weight,
                } = entry;
                Some(LootEntry {
                    item: (ids.item)(*item)?,
                    count: count.clone(),
                    weight: *weight,
                })
            });
            *entries = known.collect();
        }
    }
}

impl BlockPlant {
    /// Translate what the plant turns into. [`BlockRegistry::remap`] adds up the food anew.
    fn remap(&mut self, ids: &Remap<'_>) {
        let Self {
            cut_into,
            regrows,
            berry,
            crop,
            food: _,
            potted: _,
            tips: _,
        } = self;
        *cut_into = cut_into.and_then(ids.block);
        *regrows = regrows.and_then(|growth| growth.remapped(ids));
        *berry = berry.take().and_then(|berry| berry.remapped(ids));
        *crop = crop
            .take()
            .and_then(|crop| crop.remapped(ids))
            .map(Arc::new);
    }
}

impl BlockState {
    /// Translate all looks and the blocks that belong to this one.
    fn remap(&mut self, ids: &Remap<'_>) {
        let Self {
            looks,
            toggles,
            upright,
            partner,
            flow,
            facing: _,
            look_of: _,
            connects: _,
            furniture: _,
            bedding: _,
        } = self;
        // An incomplete set would give the remaining looks the wrong meaning.
        let all: Option<_> = looks.iter().map(|&id| (ids.block)(id)).collect();
        *looks = all.unwrap_or_default();
        *toggles = toggles.and_then(ids.block);
        *upright = upright.and_then(ids.block);
        *flow = flow.and_then(|flow| flow.remapped(ids));
        *partner = partner.and_then(|Partner { block, side }| {
            let block = (ids.block)(block)?;
            Some(Partner { block, side })
        });
    }
}

impl BlockCraft {
    /// Translate what becomes of the block, and forget what the other side lacks.
    fn remap(&mut self, ids: &Remap<'_>) {
        let Self {
            fires_into,
            worked,
            fires_at: _,
            work: _,
            kiln: _,
            soil: _,
            fertility: _,
            anvil: _,
            barrel: _,
            duct: _,
            conveys: _,
            bellows: _,
        } = self;
        *fires_into = fires_into.and_then(ids.block);
        let known = worked
            .iter()
            .filter_map(|&(tool, into)| Some((tool, (ids.block)(into)?)));
        *worked = known.collect();
    }
}

impl Quotable for BlockDef {
    /// Tell a property of what the block is for, or else how long it takes to change.
    fn quote(&self, field: &str) -> Option<String> {
        if field == "longest" && self.is_rope() {
            return Some(BlockRegistry::LONGEST_ROPE.to_string());
        }
        if field == "bedding" && self.bedding() > 0. {
            return Some(self.bedding().to_string());
        }
        if field == "degrees" {
            let needs = self.fires().map(|(_, needs)| needs)?;
            return (needs > 0).then(|| needs.to_string());
        }
        if field == "faster" && self.pace > 1. {
            return Some(Self::percent(self.pace - 1.).to_string());
        }
        let days = || {
            let [min, max] = self.timed().filter(|_| field == "days")?.days;
            Some(Self::range(min..=max))
        };
        self.container
            .quote(field)
            .or_else(|| self.berry()?.quote(field))
            .or_else(|| self.crop()?.quote(field))
            .or_else(|| self.fertility().quote(field))
            .or_else(|| self.bellows().quote(field))
            .or_else(|| {
                self.barrel()
                    .filter(|_| field == "liters")
                    .map(|liters| liters.to_string())
            })
            .or_else(days)
    }
}

impl BlockDef {
    /// The item tag of plants for pots.
    pub(super) const POTTED: &str = "potted";
    /// The light opacity of a block that lets nothing through.
    pub const OPAQUE: u8 = 15;

    /// Name the block whose item and text this one shares, which is usually itself.
    pub fn family(&self) -> &str {
        let state = self.state.as_ref();
        let base = state.and_then(|state| state.look_of.as_deref());
        base.unwrap_or(&self.code)
    }

    /// Lend the traits of a plant, and make the block one if it is none yet.
    pub(super) fn plant_mut(&mut self) -> &mut BlockPlant {
        self.plant
            .get_or_insert_with(|| BlockPlant::builder().build())
    }

    /// Lend the looks and links of the block, and start with none.
    pub(super) fn state_mut(&mut self) -> &mut BlockState {
        self.state
            .get_or_insert_with(|| BlockState::builder().build())
    }

    /// Lend what becomes of the block in the hands of a player, and start with nothing.
    pub(super) fn craft_mut(&mut self) -> &mut BlockCraft {
        self.craft
            .get_or_insert_with(|| BlockCraft::builder().build())
    }

    /// Find the other half, without which this one cannot stay.
    pub fn partner(&self) -> Option<Partner> {
        self.state.as_ref()?.partner
    }

    /// Tell where the block faces, if players can turn it.
    pub fn facing(&self) -> Option<Facing> {
        self.state.as_ref()?.facing
    }

    /// Tell what a right click turns this block into.
    pub fn toggles(&self) -> Option<BlockId> {
        self.state.as_ref()?.toggles
    }

    /// Find the same block on end, if players can put it down that way.
    pub fn upright(&self) -> Option<BlockId> {
        self.state.as_ref()?.upright
    }

    /// Tell what else players use the block for.
    pub fn furniture(&self) -> Option<Furniture> {
        self.state.as_ref()?.furniture
    }

    /// Tell how many degrees warmer somebody is who lies in here.
    pub fn bedding(&self) -> f32 {
        self.state.as_ref().map_or(0., |it| it.bedding)
    }

    /// Tell what a channel or a gate does with water.
    pub fn flow(&self) -> Option<Flow> {
        self.state.as_ref()?.flow
    }

    /// Find the fruit of a bush in either of its forms.
    pub fn berry(&self) -> Option<&Berry> {
        self.plant.as_ref()?.berry.as_ref()
    }

    /// Tell what a stub or a cutting becomes.
    pub fn regrows(&self) -> Option<Regrowth> {
        self.plant.as_ref()?.regrows
    }

    /// Tell what the block turns into with time, whether it is a plant or not.
    pub fn timed(&self) -> Option<Regrowth> {
        self.becomes.or_else(|| self.regrows())
    }

    /// Check whether this plant can stand in a pot.
    pub fn is_potted(&self) -> bool {
        self.plant.as_ref().is_some_and(|plant| plant.potted)
    }

    /// Tell how high the soil of a pot is.
    pub fn soil(&self) -> Option<u8> {
        self.craft.as_ref()?.soil
    }

    /// Tell whether animals find food on this ground.
    pub fn is_pasture(&self) -> bool {
        self.ground == Some(Ground::Pasture)
    }

    /// Tell whether wild animals can turn up on this ground, which nobody has made, whether
    /// it feeds them or not.
    pub fn is_wild_ground(&self) -> bool {
        self.ground.is_some()
    }

    /// Tell how well crops grow on this block, which only farmland can answer.
    pub fn fertility(&self) -> Option<Fertility> {
        self.craft.as_ref()?.fertility
    }

    /// Tell how a player works on a blank.
    pub fn work(&self) -> Option<Work> {
        self.craft.as_ref()?.work
    }

    /// An anvil of this tier is hard enough for iron.
    pub const HARD_ANVIL: u8 = 3;

    /// Tell the tier of this block as an anvil, if it is one.
    pub fn anvil(&self) -> Option<u8> {
        self.craft.as_ref()?.anvil.map(NonZeroU8::get)
    }

    /// Tell how many liters this barrel holds.
    pub fn barrel(&self) -> Option<u16> {
        self.craft.as_ref()?.barrel
    }

    /// Tell how liquid runs through it.
    pub fn duct(&self) -> Option<Duct> {
        self.craft.as_ref()?.duct
    }

    /// Tell how things slide through it.
    pub fn conveys(&self) -> Option<Conveyor> {
        self.craft.as_ref()?.conveys
    }

    /// Tell how it blows into a forge.
    pub fn bellows(&self) -> Option<Bellows> {
        self.craft.as_ref()?.bellows
    }

    /// Name what a kiln makes of this raw piece, and the heat that it takes.
    pub fn fires(&self) -> Option<(BlockId, u16)> {
        let craft = self.craft.as_ref()?;
        Some((craft.fires_into?, craft.fires_at))
    }

    /// Name what a pit makes of this raw piece. It gets no hotter than any coal does.
    pub fn fires_in_pit(&self) -> Option<BlockId> {
        self.fires()
            .and_then(|(made, needs)| (needs == 0).then_some(made))
    }

    /// Tell how high the working face of an anvil is, in pixels.
    pub fn working_face(&self) -> u8 {
        let tops = self.shape.boxes().iter().map(|part| part.max[1]);
        tops.max().unwrap_or(VoxelLayer::SIZE)
    }

    /// List what tools make of the block.
    pub fn worked(&self) -> &[(ToolKind, BlockId)] {
        self.craft.as_ref().map_or(&[], |craft| &craft.worked)
    }

    /// Recognize the cover of a raw piece that is not yet fired.
    pub fn is_kiln(&self) -> bool {
        self.craft.as_ref().is_some_and(|craft| craft.kiln)
    }

    /// Name the other half if it stands on this side.
    pub fn half(&self, side: Face) -> Option<BlockId> {
        let partner = self.partner().filter(|half| half.side == side)?;
        Some(partner.block)
    }

    /// Check for a full block that stays where it is and keeps nothing else with it.
    pub(super) fn is_plain(&self) -> bool {
        self.solid
            && self.shape.is_full()
            && self.support.is_none()
            && self.partner().is_none()
            && self.facing().is_none()
            && self.toggles().is_none()
            && self.container.is_none()
            && self.soil().is_none()
            && self.work().is_none()
            && self.anvil().is_none()
    }

    /// Check whether rain stops at this block instead of reaching the cell below.
    pub(super) fn stops_rain(&self) -> bool {
        !self.porous && (self.solid || self.light_opacity != 0)
    }

    /// Check whether this block keeps the air from passing through one of its sides.
    ///
    /// Nobody can shut the groove of a channel or a gate, so it lets no air pass at all. A
    /// greenhouse stays closed when the water comes in below its wall. Gutters are thinner
    /// than that and leave a hole.
    pub fn seals(&self, face: Face) -> bool {
        self.fluid || self.is_ditch() || !self.porous && self.solid_face(face)
    }

    /// Tell whether this is a channel or a gate for one, whose bottom is as thick as a floor.
    pub(crate) fn is_ditch(&self) -> bool {
        self.flow().is_some() && self.solid_face(Face::Down)
    }

    /// Tell whether this is a cover of snow, which comes and goes with the winter. Ice closes over
    /// plants as well, but stays where somebody has put it.
    pub(crate) fn is_snow_cover(&self) -> bool {
        self.buries && self.replaceable
    }

    /// Compare everything that a search for the walls of a room reads.
    pub(super) fn airs_like(&self, other: &Self) -> bool {
        let sides = |it: &Self| {
            Face::ALL.map(|face| (it.seals(face), it.passes_light(face)))
        };
        let wall = |it: &Self| {
            let door = (it.toggles().is_some(), it.half(Face::Down).is_some());
            (it.cellar_wall, it.is_ditch(), it.is_snow_cover(), door)
        };
        sides(self) == sides(other)
            && wall(self) == wall(other)
            && self.insulation.to_bits() == other.insulation.to_bits()
    }

    /// List the sides that let no light through, as a mask in the order of [`Face::ALL`].
    ///
    /// Transmissive cubes, which include air, only weaken the light, and thin panes of glass do
    /// not even that.
    pub fn dark_faces(&self) -> u8 {
        let clear = self.art.render == RenderLayer::Translucent
            && self.light_opacity == 0;
        let weak = self.shape.is_full() && self.light_opacity < Self::OPAQUE;
        if clear || weak {
            0
        } else {
            self.shape.covered_faces()
        }
    }

    /// Check whether light passes one side of this block at full strength.
    pub fn passes_light(&self, face: Face) -> bool {
        self.light_opacity == 0 && self.dark_faces() & (1 << face as u8) == 0
    }

    /// Snow can bury ground-attached ground cover, crops and lower halves.
    pub fn buriable(&self) -> bool {
        // Bushes, mushrooms, lily pads and hanging plants stay exposed. Only an
        // upper half has no models, even if negotiation omits its lower half.
        matches!(
            self.shape,
            BlockShape::Plant {
                floating: false,
                ..
            }
        ) && (self.replaceable || self.crop().is_some())
            && matches!(
                self.support,
                Some(BlockSupport::Below | BlockSupport::BelowAny(_))
            )
            && !self.art.models.is_empty()
    }

    /// Both attachment directions require full coverage on the touching face.
    pub(super) fn solid_face(&self, face: Face) -> bool {
        self.solid && self.shape.covered_faces() & (1 << face as u8) != 0
    }

    /// Recognize a block that needs something above it.
    pub fn hangs(&self) -> bool {
        matches!(
            self.support,
            Some(BlockSupport::Above | BlockSupport::AboveAny(_))
        )
    }

    /// Check whether this block falls once the ground below it is gone.
    pub fn stands(&self) -> bool {
        matches!(
            self.support,
            Some(
                BlockSupport::Below
                    | BlockSupport::BelowAny(_)
                    | BlockSupport::Stack
            )
        )
    }

    /// Recognize a block that trails down from others of its kind.
    pub fn is_rope(&self) -> bool {
        matches!(self.support, Some(BlockSupport::Hang))
    }

    /// Name the side on which this block may lean on a wall.
    pub fn back(&self) -> Option<Face> {
        let leans = matches!(
            self.support,
            Some(BlockSupport::Wall | BlockSupport::Hang)
        );
        self.facing().filter(|_| leans).map(Into::into)
    }

    /// Recognize a block that players pile up into columns.
    pub fn stacks(&self) -> bool {
        matches!(self.support, Some(BlockSupport::Stack))
    }

    /// Recognize a block that joins its neighbors into a barrier. Channels join as well, but
    /// everybody walks over them, and gutters are not high enough.
    pub fn is_fence(&self) -> bool {
        self.joins() && self.flow().is_none() && self.duct().is_none()
    }

    /// Tell whether it reaches out to neighbors of its group, whatever it is for.
    pub fn joins(&self) -> bool {
        let state = self.state.as_ref();
        state.is_some_and(|state| state.connects.is_some())
    }

    /// Ordinary ground attachments also exclude fluids.
    pub fn supports(&self) -> bool {
        !self.fluid && self.solid_face(Face::Up)
    }
}
