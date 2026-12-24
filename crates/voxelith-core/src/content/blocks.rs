use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use serde::{Deserialize, Deserializer, de::IntoDeserializer};
use typed_builder::TypedBuilder;

use super::{
    BlockDef, BlockModel, BlockOverlay, BlockRegistry, BlockSupport, BlockTint,
    ColormapId, ContentError, ContentLoader, DropEntry, ItemGrip, ItemModel,
    ItemRegistry, PackLoader, RenderLayer, ToolKind, WaterUse,
    items::DropFile,
    model::{ModelFile, Textures},
};
use crate::{
    BlockShape, Face, Pattern,
    shape::{ModelKind, ShapeFile},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Block {
    // Keep omission distinct from an explicit empty drop table.
    hardness: Option<f32>,
    tool: Option<ToolKind>,
    #[serde(default)]
    tier: u8,
    drops: Option<Vec<DropFile>>,
    pub(super) code: String,
    // Only a missing list denotes a plain block. Explicit null is malformed.
    #[serde(default, deserialize_with = "Block::deserialize_present")]
    pub(super) variants: Option<Vec<String>>,
    solid: bool,
    // Only omission denotes a cube, or the fixed plate of a blank.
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
    #[serde(default)]
    container: bool,
    #[serde(default)]
    knapping: bool,
    #[serde(default)]
    light_emission: LightLevel,
    fuel_hours: Option<FuelHours>,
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
}

/// The pack may specify a direction or a set of fully qualified block codes.
#[derive(Deserialize)]
#[serde(
    untagged,
    deny_unknown_fields,
    expecting = "below, above, or an object with a below list of block codes"
)]
enum SupportFile {
    Direction(String),
    BelowAny { below: Vec<String> },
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

/// Validate fuel at the JSON boundary for both blocks and standalone items.
#[derive(Clone, Copy, Deserialize)]
#[serde(try_from = "f32")]
pub(super) struct FuelHours(pub(super) f32);

impl TryFrom<f32> for FuelHours {
    type Error = &'static str;

    /// Reject invalid durations before they can enter the burn clock.
    fn try_from(hours: f32) -> Result<Self, Self::Error> {
        if hours.is_finite() && hours > 0. {
            Ok(Self(hours))
        } else {
            Err("expected positive finite fuel hours")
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

/// Keep the source until standalone items in later packs have IDs.
#[derive(TypedBuilder)]
pub(super) struct PendingBlock {
    pub(super) def: BlockDef,
    pub(super) file: PathBuf,
    // The pack-qualified partner cannot be linked until all block IDs exist.
    #[builder(default)]
    pub(super) upper: Option<String>,
    #[builder(default)]
    drops: Option<Vec<DropFile>>,
    // Retain tags and fuel only until the corresponding item is registered.
    pub(super) tags: Vec<String>,
    #[builder(default)]
    pub(super) fuel_hours: Option<FuelHours>,
}

impl PendingBlock {
    /// Resolve explicit drops or synthesize one guaranteed self drop.
    pub(super) fn resolve(
        mut self,
        items: &ItemRegistry,
    ) -> Result<BlockDef, ContentError> {
        let Some(drops) = self.drops else {
            // A state without an inventory form cannot default to a self drop.
            if self.def.no_item {
                return Ok(self.def);
            }
            self.def.drops.push(
                DropEntry::builder()
                    .item(
                        items
                            .id(&self.def.code)
                            .expect("registered block item"),
                    )
                    .count(1..=1)
                    .chance(1.)
                    .build(),
            );
            return Ok(self.def);
        };
        let namespace =
            self.def.code.split_once(':').expect("qualified block").0;
        for (index, drop) in drops.into_iter().enumerate() {
            let key = |field| format!("drops[{index}].{field}");
            let [min, max] = drop.count;
            if min == 0 || min > max {
                return Err(ContentError::invalid(
                    &self.file,
                    key("count"),
                    "expected 1 <= min <= max",
                ));
            }
            if !(0.0..=1.0).contains(&drop.chance) {
                return Err(ContentError::invalid(
                    &self.file,
                    key("chance"),
                    "expected probability in 0..=1",
                ));
            }
            let item = items.resolve(
                &self.file,
                key("item"),
                namespace,
                &drop.item,
            )?;
            let def = items.def(item).expect("resolved drop item");
            self.def.drops.push(
                DropEntry::builder()
                    .item(item)
                    .count(min..=max)
                    .chance(drop.chance)
                    .durability(def.tool.map(|tool| tool.durability))
                    .perishable(def.food.is_some())
                    .build(),
            );
        }
        Ok(self.def)
    }
}

/// A ground attachment whose allowed neighbors still need runtime IDs.
pub(super) struct PendingSupport {
    file: PathBuf,
    code: String,
    below: Vec<String>,
}

impl PendingSupport {
    /// Resolve full codes after registration, preserving the offending list index.
    pub(super) fn resolve(
        self,
        blocks: &mut BlockRegistry,
    ) -> Result<(), ContentError> {
        if self.below.is_empty() {
            return Err(ContentError::invalid(
                &self.file,
                "support.below",
                "expected at least one block code",
            ));
        }
        let ids: Box<[crate::BlockId]> = self
            .below
            .iter()
            .enumerate()
            .map(|(index, code)| {
                // Use the exact code so a missing namespace cannot silently bind locally.
                blocks.id(code).ok_or_else(|| {
                    ContentError::invalid(
                        &self.file,
                        format!("support.below[{index}]"),
                        format!("unknown block {code}"),
                    )
                })
            })
            .collect::<Result<_, _>>()?;
        // Mark the resolved shape so mesh workers and picking use the same waterline.
        let floats = ids.iter().any(|&id| blocks.is_fluid(id));
        let id = blocks.id(&self.code).expect("registered attachment");
        let def = blocks
            .defs
            .get_mut(usize::from(id.0))
            .expect("registered block");
        if let BlockShape::Plant { floating, .. } = &mut def.shape {
            *floating = floats;
        }
        def.support = Some(BlockSupport::BelowAny(ids));
        Ok(())
    }
}

/// A pack-local declaration waiting for both halves to acquire their runtime IDs.
pub(super) struct PendingPair {
    pub(super) file: PathBuf,
    pub(super) lower: String,
    pub(super) upper: String,
}

impl PendingPair {
    /// Link both directions only after validating the target and its exclusive owner.
    pub(super) fn resolve(
        &self,
        blocks: &mut BlockRegistry,
    ) -> Result<(), ContentError> {
        // Include both codes even when the lower half's file name differs from its code.
        let invalid = |reason: &str| {
            ContentError::invalid(
                &self.file,
                "upper",
                format!("{} references {}: {reason}", self.lower, self.upper),
            )
        };
        let lower_id = blocks.id(&self.lower).expect("registered lower half");
        let upper_id = blocks
            .id(&self.upper)
            .ok_or_else(|| invalid("unknown upper block"))?;
        // Registered IDs are in range, so only a self-reference can alias here.
        let [lower, upper] = blocks
            .defs
            .get_disjoint_mut([
                usize::from(lower_id.0),
                usize::from(upper_id.0),
            ])
            .map_err(|_overlap| {
                invalid("a block cannot be its own upper half")
            })?;
        if !upper.shape.is_plant() {
            return Err(invalid("upper block must have a plant shape"));
        }
        if !upper.models.is_empty() {
            return Err(invalid("the lower half already shows both blocks"));
        }
        // An upper must opt into attachment checks before the pair takes priority.
        if upper.support.is_none() {
            return Err(invalid("upper block must declare support"));
        }
        if upper.lower.is_some() {
            return Err(invalid("upper block already has a lower half"));
        }
        // Whichever declaration arrives second would give one block both roles.
        if lower.lower.is_some() || upper.upper.is_some() {
            return Err(invalid(
                "a block cannot be both an upper and a lower half",
            ));
        }
        lower.upper = Some(upper_id);
        upper.lower = Some(lower_id);
        // Negotiated registries may later omit the lower ID but retain this half.
        upper.is_upper = true;
        Ok(())
    }
}

/// Borrow the source and pack namespace while resolving a single definition.
pub(super) struct BlockFile<'a> {
    // A file reads shared colormaps and queues any cross-pack support list.
    pub(super) loader: &'a mut ContentLoader,
    pub(super) pack: &'a PackLoader,
    pub(super) file: &'a Path,
}

impl BlockFile<'_> {
    /// Resolve directions immediately and queue named supports until all IDs exist.
    fn support(
        &mut self,
        code: &str,
        support: Option<SupportFile>,
    ) -> Result<Option<BlockSupport>, ContentError> {
        match support {
            None => Ok(None),
            Some(SupportFile::Direction(name)) => match name.as_str() {
                "below" => Ok(Some(BlockSupport::Below)),
                "above" => Ok(Some(BlockSupport::Above)),
                _ => Err(ContentError::invalid(
                    self.file,
                    "support",
                    format!("unknown attachment direction {name}"),
                )),
            },
            Some(SupportFile::BelowAny { below }) => {
                self.loader.supports.push(PendingSupport {
                    file: self.file.to_owned(),
                    code: code.to_owned(),
                    below,
                });
                Ok(None)
            },
        }
    }

    /// Resolve a local or cross-pack colormap name of one field.
    fn colormap(
        &self,
        field: &str,
        name: String,
    ) -> Result<ColormapId, ContentError> {
        let code = PackLoader::qualified(&self.pack.id, &name);
        self.loader.colormap_ids.get(&code).copied().ok_or_else(|| {
            ContentError::invalid(
                self.file,
                field,
                format!("unknown colormap {code}"),
            )
        })
    }

    /// Resolve a tint once before meshing.
    fn tint(&self, tint: Tint) -> Result<BlockTint, ContentError> {
        Ok(BlockTint {
            colormap: self.colormap("tint.colormap", tint.colormap)?,
            faces: tint.faces.map_or([true; 6], FaceSelector::mask),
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
                let file = self.pack.asset("models", name, "json").ok_or_else(
                    || {
                        ContentError::invalid(
                            self.file,
                            format!("{field}[{index}]"),
                            format!("missing model {name}"),
                        )
                    },
                )?;
                BlockModel::load(self.pack, &file)
            })
            .collect()
    }

    /// Give every form of a stem its own top.
    fn tips(
        &self,
        code: &str,
        block: &Block,
    ) -> Result<Arc<[BlockModel]>, ContentError> {
        let invalid =
            |reason| Err(ContentError::invalid(self.file, "tips", reason));
        if !block.tips.is_empty() {
            let grows = matches!(
                &block.support,
                Some(SupportFile::BelowAny { below })
                    if below.iter().any(|ground| ground == code)
            );
            if !grows {
                return invalid("only a plant that supports itself has a top");
            }
            if block.tips.len() != block.models.len() {
                return invalid("expected one top for each model");
            }
        }
        self.models("tips", &block.tips)
    }

    /// Overlay artwork belongs to the mask as a whole, not an individual face.
    fn overlay(
        &self,
        layer: OverlayFile,
    ) -> Result<BlockOverlay, ContentError> {
        let texture = self.pack.texture(&layer.texture).ok_or_else(|| {
            ContentError::Invalid {
                file: self.file.to_owned(),
                path: "overlay.texture".into(),
                reason: format!("missing texture {}", layer.texture),
            }
        })?;
        Ok(BlockOverlay {
            faces: layer.faces,
            texture,
            tint: layer.tint,
        })
    }

    /// Queue each parsed block with its source for deferred reference errors.
    pub(super) fn resolve(
        mut self,
        mut block: Block,
    ) -> Result<(), ContentError> {
        // Reject both undeclared variants and escaped markers left by text substitution.
        if block.code.contains(Self::VARIANT) {
            return Err(ContentError::invalid(
                self.file,
                "code",
                "unexpanded {variant}: declare variants and write the placeholder literally",
            ));
        }
        let code = format!("{}:{}", self.pack.id, block.code);
        let shape = if block.knapping {
            let invalid = |key, reason| {
                Err(ContentError::invalid(self.file, key, reason))
            };
            if block.shape.is_some() {
                return invalid("shape", "a blank is always a flat plate");
            }
            // The client draws the voxels of a blank itself, in the world and as stone.
            if !block.no_item {
                return invalid("no_item", "a blank cannot be an item");
            }
            if block.render != RenderLayer::Opaque || block.fluid {
                return invalid("render", "a blank is always opaque");
            }
            Pattern::PLATE.into()
        } else {
            block.shape.take().unwrap_or_default()
        };
        // A plant's offset box is only for picking, never for solid collision.
        let plant = shape.shape.is_plant();
        if block.solid && plant {
            return Err(ContentError::invalid(
                self.file,
                "solid",
                format!("{code} must set solid to false for a plant shape"),
            ));
        }
        if block.sways == Some(true) && !plant {
            return Err(ContentError::invalid(
                self.file,
                "sways",
                "only a plant can move",
            ));
        }
        let full = shape.shape.is_full();
        let tips = self.tips(&code, &block)?;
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
        // Ignition tools must never become valid mining tools.
        if block.tool == Some(ToolKind::Firestarter) {
            return Err(ContentError::invalid(
                self.file,
                "tool",
                "firestarter cannot mine blocks",
            ));
        }
        // Resolve semantic references before looking for face PNGs.
        let tint = block.tint.take().map(|t| self.tint(t)).transpose()?;
        let overlay =
            block.overlay.take().map(|o| self.overlay(o)).transpose()?;
        if block.fog.is_some() && !block.fluid {
            return Err(ContentError::invalid(
                self.file,
                "fog",
                "only a fluid can surround the eyes",
            ));
        }
        let fog = block
            .fog
            .take()
            .map(|name| self.colormap("fog", name))
            .transpose()?;
        // Share face fallback, strip validation and box overrides with item models.
        let ItemModel {
            shape,
            textures,
            part_textures,
        } = match block.textures {
            Some(textures) if !plant => ModelFile {
                pack: self.pack,
                file: self.file,
                kind: ModelKind::Block,
            }
            .resolve(shape, &textures)?,
            None if plant => ItemModel {
                shape: shape.shape,
                textures: Default::default(),
                part_textures: Box::new([None]),
            },
            textures => {
                return Err(ContentError::invalid(
                    self.file,
                    "textures",
                    if textures.is_some() {
                        "a plant shows only its models"
                    } else {
                        "missing textures"
                    },
                ));
            },
        };
        let models = self.models("models", &block.models)?;
        // Resolve the sprite in its source pack before block items are linked.
        let item_texture = block
            .item_texture
            .map(|name| {
                self.pack.texture(&name).ok_or_else(|| {
                    ContentError::invalid(
                        self.file,
                        "item_texture",
                        format!("missing texture {name}"),
                    )
                })
            })
            .transpose()?;
        // A required tier must identify the tool that unlocks this block.
        if block.tier > 0 && block.tool.is_none() {
            return Err(ContentError::invalid(
                self.file,
                "tier",
                "a positive tier requires a tool",
            ));
        }
        let hardness = block.hardness.unwrap_or(1.);
        if !hardness.is_finite() {
            return Err(ContentError::invalid(
                self.file,
                "hardness",
                "expected finite seconds",
            ));
        }
        // Capture the source code for deferred lists before moving it into the definition.
        let support = self.support(&code, block.support)?;
        let def = BlockDef::builder()
            .hardness(hardness)
            .tool(block.tool)
            .tier(block.tier)
            .code(code)
            .solid(block.solid)
            .shape(shape)
            .part_textures(part_textures)
            .no_item(block.no_item)
            .item_texture(item_texture)
            .grip(block.grip)
            .light_emission(block.light_emission.0)
            .support(support)
            .container(block.container)
            .knapping(block.knapping)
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
            .overlay(overlay)
            .textures(textures)
            .models(models)
            .tips(tips)
            .tint(tint)
            .fog(fog)
            .build();
        // A full block leaves no room for water, plants hang only in the air, and
        // neither light nor the drawing of blanks sees what stands in the water.
        if def.water != WaterUse::Displaces
            && (full
                || def.fluid
                || def.hangs()
                || def.light_emission > 0
                || def.knapping)
        {
            return Err(ContentError::invalid(
                self.file,
                "water",
                format!("{} cannot share its cell with water", def.code),
            ));
        }
        // Keep fuel and tags on the pending item until inventory registration.
        let pending = PendingBlock::builder()
            .def(def)
            .file(self.file.to_owned())
            // Resolve the partner strictly within the declaring pack.
            .upper(block.upper.map(|upper| format!("{}:{upper}", self.pack.id)))
            .drops(block.drops)
            .tags(block.tags)
            .fuel_hours(block.fuel_hours)
            .build();
        self.loader.blocks.push(pending);
        Ok(())
    }
}

impl ContentLoader {
    /// Resolve each file against all previously discovered colormaps.
    pub(super) fn load_blocks(
        &mut self,
        pack: &PackLoader,
    ) -> Result<(), ContentError> {
        // Require blocks unless another recognized content directory is present.
        let optional = [
            "colormaps",
            "items",
            "knapping",
            "lang",
            "models",
            "recipes",
            "worldgen",
        ]
        .iter()
        .any(|name| pack.root.join(name).is_dir());
        for file in pack.json_files("blocks", optional)? {
            // A single source can now contribute several ordinary blocks.
            BlockFile {
                loader: self,
                pack,
                file: &file,
            }
            .load()?;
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
