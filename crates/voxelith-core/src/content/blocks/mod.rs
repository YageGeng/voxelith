//! Read the files of blocks: their format, and the order in which everything in them finds
//! its place.
mod check;
mod links;
mod resolve;

use std::{collections::BTreeMap, num::NonZeroU8};

use serde::{Deserialize, Deserializer, de::IntoDeserializer};

pub(super) use links::BlockLinks;
use resolve::BlockFile;

use super::{
    BlockCraft, BlockDef, BlockRegistry, BlockState, BlockSupport,
    ContentError, DisplayScale, DisplaySize, Furniture, ItemGrip, Particles,
    RenderLayer, ToolKind, WaterUse, WindMode,
    berries::BerryFile,
    colormap::Colormaps,
    def::{Bellows, ContainerFile, Duct, Ground},
    items::{DropFile, LootFile},
    model::Textures,
    pack::{PackFile, PackLoader},
    patterns::PatternLinks,
    variants::{Template, Variants},
};
use crate::{
    BlockId, Conveyor, Face, Facing, Fertility, Work, shape::ShapeFile,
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
    // What comes out of a container that nobody can open.
    loot: Option<LootFile>,
    pub(super) code: String,
    // Only a missing list denotes a plain block. Explicit null is malformed.
    #[serde(default, deserialize_with = "PackFile::present")]
    variants: Option<Variants>,
    // The rocks in each of which all variants occur.
    #[serde(default, deserialize_with = "PackFile::present")]
    rocks: Option<Vec<String>>,
    solid: bool,
    // Only omission denotes a cube, or the fixed plate of a stone blank.
    #[serde(default, deserialize_with = "PackFile::present")]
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
    // Stones with ore in them say so themselves, for the hint about the map.
    #[serde(default)]
    ore_trace: bool,
    // How fast everybody walks on it, next to bare ground.
    pace: Option<f32>,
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
    pub(super) plant: Option<PlantFile>,
    container: Option<ContainerFile>,
    state: Option<StateFile>,
    craft: Option<CraftFile>,
}

/// How a plant grows and feeds.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PlantFile {
    // The stub that a cut leaves, which names this block in turn.
    cut_into: Option<String>,
    regrows: Option<RegrowthFile>,
    // A green bush tells everything about its fruit, and the ripe one names the green one.
    pub(super) berry: Option<BerryFile>,
    pub(super) picked_into: Option<String>,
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
    // The same block on end, by its code in this pack. Players put either of them down
    // along the side that they click on.
    upright: Option<String>,
    // Reach out to blocks of this group and to solid sides, with the arms if there are any.
    connects: Option<String>,
    // The boxes that lead to a neighbour in the north, in the syntax of a shape.
    arms: Option<ShapeFile>,
    // The boxes that close the north side as long as nothing joins there.
    ends: Option<ShapeFile>,
    // The same block with fresh water in it. A gate also names its other look, which then
    // keeps the water back.
    fills: Option<String>,
    // The foot of a bed passes it on to the other half.
    furniture: Option<Furniture>,
    // How many degrees warmer somebody is who lies in this bed.
    #[serde(default)]
    bedding: f32,
}

/// What players make out of a block, or inside it.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct CraftFile {
    work: Option<Work>,
    // The block that comes out of the kiln.
    fires_into: Option<String>,
    // The degrees that this takes, if a pit is not hot enough.
    #[serde(default)]
    fires_at: u16,
    // What a click with each kind of tool makes of the block.
    #[serde(default)]
    worked: BTreeMap<ToolKind, String>,
    // Only farmland has a fertility, and crops grow nowhere else.
    fertility: Option<Fertility>,
    // Only a pot has soil. Without it, no plant can stand inside the block.
    soil: Option<u8>,
    // How hard the metal can be that is forged on the block.
    anvil: Option<NonZeroU8>,
    // How many liters the block holds, which makes it a barrel.
    barrel: Option<u16>,
    duct: Option<Duct>,
    conveys: Option<Conveyor>,
    bellows: Option<Bellows>,
}

/// The pack may specify a direction or a set of fully qualified block codes.
#[derive(Deserialize)]
#[serde(
    untagged,
    deny_unknown_fields,
    expecting = "below, above, stack, wall, hang, or an object with a below or above list of block codes or a below_tag"
)]
enum SupportFile {
    Side(SupportSide),
    BelowAny { below: Vec<String> },
    BelowTag { below_tag: String },
    // Unlike the ground, any solid ceiling also carries the block.
    AboveAny { above: Vec<String> },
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
    // The side that the block faces.
    Wall,
    // Above or that side.
    Hang,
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

impl Template for Block {
    /// Borrow the code of the block.
    fn code(&self) -> &str {
        &self.code
    }

    /// Lend the variants of the block.
    fn variants(&self) -> Option<&Variants> {
        self.variants.as_ref()
    }

    /// Lend the rocks of an ore.
    fn rocks(&self) -> Option<&[String]> {
        self.rocks.as_deref()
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

    /// Check whether the block needs something above it.
    fn hangs(&self) -> bool {
        matches!(
            self.support,
            Some(
                SupportFile::Side(SupportSide::Above)
                    | SupportFile::AboveAny { .. }
            )
        )
    }

    /// Check whether the item belongs to the plants for pots.
    fn potted(&self) -> bool {
        self.tags.iter().any(|tag| tag == BlockDef::POTTED)
    }
}

impl From<&StateFile> for BlockState {
    /// Take over what needs no IDs. The file shows a block that turns facing north.
    fn from(file: &StateFile) -> Self {
        Self::builder()
            .facing(file.facing.then_some(Facing::North))
            .connects(file.connects.as_deref().map(Into::into))
            .furniture(file.furniture)
            .bedding(file.bedding)
            .build()
    }
}

impl From<&CraftFile> for BlockCraft {
    /// Take over what needs no IDs.
    fn from(file: &CraftFile) -> Self {
        Self::builder()
            .work(file.work)
            .soil(file.soil)
            .fertility(file.fertility)
            .anvil(file.anvil)
            .barrel(file.barrel)
            .duct(file.duct)
            .conveys(file.conveys)
            .bellows(file.bellows)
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
            SupportSide::Wall => Self::Wall,
            SupportSide::Hang => Self::Hang,
        }
    }
}

impl BlockRegistry {
    pub(super) const DIRECTORY: &str = "blocks";

    /// Refuse something about a block that shows only once everything else is there, and find
    /// its file again to name it.
    pub(super) fn blame(
        packs: &[PackLoader],
        code: &str,
        (key, reason): (&str, &str),
    ) -> Result<(), ContentError> {
        for file in PackLoader::files(packs, Self::DIRECTORY)? {
            for (block, file) in Block::read(file)? {
                if file.code(&block.code) == code {
                    return Err(file.invalid(key, reason));
                }
            }
        }
        Err(ContentError::InvalidRegistry(format!("{code}: {reason}")))
    }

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
            if let Some(raw) = craft
                && let Some(name) = &raw.fires_into
            {
                let file = &links.file;
                let fired = file.block("craft.fires_into", name, &registry)?;
                let craft = registry.def_mut(id).craft_mut();
                craft.fires_into = Some(fired);
                craft.fires_at = raw.fires_at;
            }
        }
        // Both halves of a block toggle together, so all pairs come first.
        for (id, links) in ids() {
            links.link_toggle(id, &mut registry)?;
            links.link_upright(id, &mut registry)?;
        }
        for (id, links) in ids() {
            links.link_work(id, &mut registry)?;
            links.link_flow(id, &mut registry)?;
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
