//! Strict content pack schemas, local textures and cross-pack colormaps.
mod colormap;
mod items;
mod lang;
mod recipes;
mod registry;
mod variants;

use std::collections::HashMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

pub use colormap::{BlockTint, Colormap, ColormapId, SeasonTint, TintSample};
// Expose item tags alongside the definitions and recipes that refer to them.
pub use items::{
    DropEntry, FoodCategory, FoodDef, ItemDef, ItemGrip, ItemId, ItemModel,
    ItemRegistry, TagId, ToolDef, ToolKind,
};
use items::{DropFile, PendingBlock};
pub use lang::Translations;
pub(crate) use recipes::RecipeGrid;
pub use recipes::{Ingredient, Recipe, RecipeBook, RecipeShape};
// Public attachment rules contain resolved IDs, never pack-local strings.
pub use registry::{BlockAttachments, BlockDef, BlockRegistry, BlockSupport};
use serde::{
    Deserialize, Deserializer,
    de::{DeserializeOwned, IntoDeserializer},
};
use thiserror::Error;
use typed_builder::TypedBuilder;

use crate::{
    Face,
    shape::{ModelKind, ShapeFile},
};

#[derive(Debug, Error)]
pub enum ContentError {
    #[error("{}: {source}", file.display())]
    Io {
        file: PathBuf,
        source: std::io::Error,
    },
    #[error("{} at {path}: {source}", file.display())]
    Json {
        file: PathBuf,
        path: String,
        source: serde_json::Error,
    },
    // Semantic errors need the same field context as serde failures.
    #[error("{} at {path}: {reason}", file.display())]
    Invalid {
        file: PathBuf,
        path: String,
        reason: String,
    },
    #[error("duplicate block code: {0}")]
    DuplicateCode(String),
    #[error(
        "{}: missing texture for {face:?}: {}",
        file.display(),
        texture.as_deref().unwrap_or("no assignment")
    )]
    MissingTexture {
        file: PathBuf,
        face: Face,
        texture: Option<String>,
    },
    #[error("missing blocks: {0:?}")]
    MissingBlocks(Vec<String>),
    #[error("missing items: {0:?}")]
    MissingItems(Vec<String>),
    #[error("invalid block registry: {0}")]
    InvalidRegistry(String),
}

impl ContentError {
    /// Preserve the JSON key when a reference or value fails semantic validation.
    fn invalid(
        file: &Path,
        path: impl Into<String>,
        reason: impl Into<String>,
    ) -> Self {
        Self::Invalid {
            file: file.to_owned(),
            path: path.into(),
            reason: reason.into(),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pack {
    id: String,
}

/// Separate face visibility from collision and fluid behavior.
#[derive(Deserialize, Copy, Clone, Debug, PartialEq, Eq, Hash, Default)]
#[serde(rename_all = "lowercase")]
pub enum RenderLayer {
    #[default]
    Opaque,
    Cutout,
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
    pub const ALL: [Self; 4] =
        [Self::Opaque, Self::Cutout, Self::Translucent, Self::Fluid];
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

#[derive(Deserialize, TypedBuilder)]
#[serde(deny_unknown_fields)]
struct Block {
    // Keep omission distinct from an explicit empty drop table.
    #[builder(default)]
    hardness: Option<f32>,
    #[builder(default)]
    tool: Option<ToolKind>,
    #[serde(default)]
    tier: u8,
    #[builder(default)]
    drops: Option<Vec<DropFile>>,
    code: String,
    // Only a missing list denotes a plain block. Explicit null is malformed.
    #[serde(default, deserialize_with = "Block::deserialize_variants")]
    #[builder(default)]
    variants: Option<Vec<String>>,
    solid: bool,
    #[serde(default)]
    shape: ShapeFile,
    // Alternate visual states may have no inventory representation.
    #[serde(default)]
    no_item: bool,
    // These groups apply to the inventory form only.
    #[serde(default)]
    tags: Vec<String>,
    // A flat inventory sprite can differ from every placed face.
    #[builder(default)]
    item_texture: Option<String>,
    // Forward the inventory grip separately from the block's icon choice.
    #[serde(default)]
    grip: ItemGrip,
    // Only an explicit attachment constrains a block's neighbors.
    #[builder(default)]
    support: Option<SupportFile>,
    // Only the lower half declares the pack-local code of its partner.
    #[builder(default)]
    upper: Option<String>,
    #[serde(default)]
    container: bool,
    #[serde(default)]
    light_emission: LightLevel,
    #[builder(default)]
    fuel_hours: Option<FuelHours>,
    #[serde(default)]
    replaceable: bool,
    #[serde(default)]
    render: RenderLayer,
    #[serde(default)]
    fluid: bool,
    // Only omitted opacity follows the shape and render layer defaults.
    #[builder(default)]
    light_opacity: Option<LightLevel>,
    #[serde(default)]
    random_rotation: bool,
    #[builder(default)]
    overlay: Option<OverlayFile>,
    textures: Textures,
    #[builder(default)]
    tint: Option<Tint>,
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

/// Resolve artwork before publishing the face mask to mesh workers.
#[derive(Clone, Debug)]
pub struct BlockOverlay {
    pub faces: [bool; 6],
    pub texture: PathBuf,
    pub tint: bool,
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
struct FuelHours(f32);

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

/// Only the pack schema accepts unresolved names.
#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub(crate) enum TextureName {
    Static(String),
    Strip { strip: String },
}

/// A resolved PNG and its validated animation layout.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum TextureRef {
    Static(PathBuf),
    Strip { path: PathBuf, frames: u8 },
}

impl Default for TextureRef {
    /// Built-in air reserves six empty face references.
    fn default() -> Self {
        Self::Static(PathBuf::new())
    }
}

impl AsRef<Path> for TextureRef {
    /// Pass either kind of reference to image readers.
    fn as_ref(&self) -> &Path {
        self.path()
    }
}

impl TextureRef {
    pub const FRAME_SECONDS: f32 = 0.1;

    /// Return the underlying path independently of frame layout.
    pub fn path(&self) -> &Path {
        match self {
            Self::Static(path) | Self::Strip { path, .. } => path,
        }
    }

    /// Static tiles use zero to skip animation in the vertex stream.
    pub fn frames(&self) -> u8 {
        match self {
            Self::Static(_) => 0,
            Self::Strip { frames, .. } => *frames,
        }
    }
}

#[derive(Deserialize, TypedBuilder)]
#[serde(deny_unknown_fields)]
struct Textures {
    #[builder(default)]
    all: Option<TextureName>,
    #[builder(default)]
    sides: Option<TextureName>,
    #[builder(default)]
    up: Option<TextureName>,
    #[builder(default)]
    down: Option<TextureName>,
    #[builder(default)]
    north: Option<TextureName>,
    #[builder(default)]
    south: Option<TextureName>,
    #[builder(default)]
    east: Option<TextureName>,
    #[builder(default)]
    west: Option<TextureName>,
}

/// Retain pack identity across colormap discovery and block resolution.
struct PackLoader {
    root: PathBuf,
    id: String,
}

/// Accumulate pack-wide state across the discovery and resolution passes.
#[derive(TypedBuilder)]
struct ContentLoader {
    #[builder(default)]
    colormap_ids: HashMap<String, ColormapId>,
    #[builder(default)]
    colormaps: Vec<Colormap>,
    #[builder(default)]
    blocks: Vec<PendingBlock>,
    // Lists can name blocks in packs discovered later.
    #[builder(default)]
    supports: Vec<PendingSupport>,
}

/// A ground attachment whose allowed neighbors still need runtime IDs.
struct PendingSupport {
    file: PathBuf,
    code: String,
    below: Vec<String>,
}

impl PendingSupport {
    /// Resolve full codes after registration, preserving the offending list index.
    fn resolve(self, blocks: &mut BlockRegistry) -> Result<(), ContentError> {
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
        let floats = ids
            .iter()
            .any(|&id| blocks.def(id).is_some_and(|b| b.fluid));
        let id = blocks.id(&self.code).expect("registered attachment");
        let def = blocks
            .defs
            .get_mut(usize::from(id.0))
            .expect("registered block");
        if let crate::BlockShape::Boxes(parts) = &mut def.shape {
            parts.floating = floats && !def.solid;
        }
        def.support = Some(BlockSupport::BelowAny(ids));
        Ok(())
    }
}

/// A pack-local declaration waiting for both halves to acquire their runtime IDs.
struct PendingPair {
    file: PathBuf,
    lower: String,
    upper: String,
}

impl PendingPair {
    /// Link both directions only after validating the target and its exclusive owner.
    fn resolve(&self, blocks: &mut BlockRegistry) -> Result<(), ContentError> {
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
        if !upper.shape.is_cross() {
            return Err(invalid("upper block must have a cross shape"));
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
struct BlockFile<'a> {
    // A file reads shared colormaps and queues any cross-pack support list.
    loader: &'a mut ContentLoader,
    pack: &'a PackLoader,
    file: &'a Path,
}

impl ContentLoader {
    /// Assign dense IDs before any block can refer to another pack.
    fn load_colormaps(
        &mut self,
        pack: &PackLoader,
    ) -> Result<(), ContentError> {
        for file in pack.json_files("colormaps", true)? {
            // Map identity comes from the file itself, outside its JSON fields.
            let invalid = |reason| ContentError::Invalid {
                file: file.clone(),
                path: ".".into(),
                reason,
            };
            let stem = file
                .file_stem()
                .and_then(|s| s.to_str())
                .ok_or_else(|| invalid("invalid colormap filename".into()))?;
            let code = format!("{}:{stem}", pack.id);
            let id = u16::try_from(self.colormaps.len()).map_err(|source| {
                invalid(format!(
                    "colormap ID for {code} exceeds u16 capacity: {source}"
                ))
            })?;
            if self
                .colormap_ids
                .insert(code.clone(), ColormapId(id))
                .is_some()
            {
                return Err(invalid(format!("duplicate colormap {code}")));
            }
            self.colormaps.push(Colormap::load(&file)?);
        }
        Ok(())
    }

    /// Resolve each file against all previously discovered colormaps.
    fn load_blocks(&mut self, pack: &PackLoader) -> Result<(), ContentError> {
        // Item, recipe and translation packs may extend an existing block namespace.
        let optional = ["colormaps", "items", "lang", "recipes"]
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

impl PackLoader {
    /// Identify every pack in directory order, shared by definitions and translations.
    fn discover(content_root: &Path) -> Result<Vec<Self>, ContentError> {
        let root =
            content_root
                .canonicalize()
                .map_err(|source| ContentError::Io {
                    file: content_root.to_owned(),
                    source,
                })?;
        Self::entries(&root)?
            .into_iter()
            .filter(|path| path.is_dir())
            .map(|root| {
                let pack: Pack = Self::read_json(&root.join("pack.json"))?;
                Ok(Self { root, id: pack.id })
            })
            .collect()
    }

    /// Apply the same relative path restrictions to item, overlay and base artwork.
    fn texture(&self, name: &str) -> Option<PathBuf> {
        let path = self.root.join("textures").join(format!("{name}.png"));
        (Path::new(name)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
            && path.is_file())
        .then_some(path)
    }

    /// Allow block-only and colormap-only packs while preserving read errors.
    fn json_files(
        &self,
        directory: &str,
        optional: bool,
    ) -> Result<Vec<PathBuf>, ContentError> {
        let mut files = match Self::entries(&self.root.join(directory)) {
            Err(ContentError::Io { source, .. })
                if source.kind() == std::io::ErrorKind::NotFound
                    && optional =>
            {
                return Ok(Vec::new());
            },
            other => other?,
        };
        files.retain(|file| file.extension().is_some_and(|ext| ext == "json"));
        Ok(files)
    }

    /// Attach the source file and nested key path to schema errors.
    fn read_json<T: DeserializeOwned>(file: &Path) -> Result<T, ContentError> {
        let bytes = fs::read(file).map_err(|source| ContentError::Io {
            file: file.to_owned(),
            source,
        })?;
        Self::parse_json(file, &bytes)
    }

    /// Parse original and expanded sources with identical field and position checks.
    fn parse_json<T: DeserializeOwned>(
        file: &Path,
        bytes: &[u8],
    ) -> Result<T, ContentError> {
        let mut json = serde_json::Deserializer::from_slice(bytes);
        let data =
            serde_path_to_error::deserialize(&mut json).map_err(|error| {
                ContentError::Json {
                    file: file.to_owned(),
                    path: error.path().to_string(),
                    source: error.into_inner(),
                }
            })?;
        // A streaming deserializer alone would silently accept trailing data.
        json.end().map_err(|source| ContentError::Json {
            file: file.to_owned(),
            path: ".".into(),
            source,
        })?;
        Ok(data)
    }

    /// Propagate directory iteration failures so incomplete packs cannot load.
    fn entries(dir: &Path) -> Result<Vec<PathBuf>, ContentError> {
        let io_error = |source| ContentError::Io {
            file: dir.to_owned(),
            source,
        };
        // Filesystem iteration order must not affect colormap IDs.
        let mut entries = fs::read_dir(dir)
            .map_err(io_error)?
            .map(|entry| entry.map(|e| e.path()).map_err(io_error))
            .collect::<Result<Vec<_>, _>>()?;
        entries.sort_unstable();
        Ok(entries)
    }
}

/// A single ID space for all references resolved during pack loading.
#[derive(Debug, Clone)]
pub struct Content {
    pub blocks: BlockRegistry,
    pub items: ItemRegistry,
    pub recipes: RecipeBook,
}

impl Content {
    /// Load every pack, assigning IDs only after all definitions are resolved.
    pub fn load(content_root: &Path) -> Result<Self, ContentError> {
        let packs = PackLoader::discover(content_root)?;
        let mut content = ContentLoader::builder().build();
        // A block may refer to a map in a later pack, so load all maps first.
        for pack in &packs {
            content.load_colormaps(pack)?;
        }
        for pack in &packs {
            content.load_blocks(pack)?;
        }
        // Preserve file order for duplicate-owner errors before sorting by code.
        let mut pairs = Vec::new();
        for block in &mut content.blocks {
            if let Some(upper) = block.upper.take() {
                pairs.push(PendingPair {
                    file: block.file.clone(),
                    lower: block.def.code.clone(),
                    upper,
                });
            }
        }
        // Register every item before resolving cross-pack drops or recipe keys.
        content.blocks.sort_by(|a, b| a.def.code.cmp(&b.def.code));
        let items = content.load_items(&packs)?;
        let defs = content
            .blocks
            .into_iter()
            .map(|block| block.resolve(&items))
            .collect::<Result<_, _>>()?;
        // A list also counts as a declaration when validating an upper half.
        let mut blocks = BlockRegistry::from_ordered(defs, content.colormaps)?;
        for support in content.supports {
            support.resolve(&mut blocks)?;
        }
        // Preserve declaration order for competing lower halves.
        for pair in pairs {
            pair.resolve(&mut blocks)?;
        }
        let recipes = RecipeBook::load(&packs, &items)?;
        Ok(Self {
            blocks,
            items,
            recipes,
        })
    }

    /// Resolve both Welcome tables together so prediction never mixes local and wire IDs.
    pub fn reordered(
        &self,
        block_codes: &[String],
        item_codes: &[String],
    ) -> Result<Self, ContentError> {
        let mut blocks = self.blocks.reordered(block_codes)?;
        let items = self.items.reordered(&blocks, item_codes)?;
        let resolve = |id| items.id(&self.items.def(id)?.code);
        let recipes = self.recipes.remapped(resolve);
        // Local packs may include rewards that the server does not advertise.
        for block in &mut blocks.defs {
            block.drops.retain_mut(|entry| {
                let Some(id) = resolve(entry.item) else {
                    return false;
                };
                entry.item = id;
                true
            });
        }
        Ok(Self {
            blocks,
            items,
            recipes,
        })
    }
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

    /// Resolve local or cross-pack tint names once before meshing.
    fn tint(&self, tint: Tint) -> Result<BlockTint, ContentError> {
        let code = if tint.colormap.contains(':') {
            tint.colormap
        } else {
            format!("{}:{}", self.pack.id, tint.colormap)
        };
        let colormap =
            *self.loader.colormap_ids.get(&code).ok_or_else(|| {
                ContentError::Invalid {
                    file: self.file.to_owned(),
                    path: "tint.colormap".into(),
                    reason: format!("unknown colormap {code}"),
                }
            })?;
        Ok(BlockTint {
            colormap,
            faces: tint.faces.map_or([true; 6], FaceSelector::mask),
        })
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
}

/// Resolve both block shapes and item models against their declaring pack.
struct ModelFile<'a> {
    pack: &'a PackLoader,
    file: &'a Path,
    kind: ModelKind,
}

impl ModelFile<'_> {
    /// Keep per-box artwork in the canonical order chosen by the shared shape decoder.
    fn resolve(
        &self,
        geometry: ShapeFile,
        names: &Textures,
    ) -> Result<ItemModel, ContentError> {
        let textures = self.textures(names)?;
        let part_textures = geometry
            .textures
            .iter()
            .enumerate()
            .map(|(index, part)| {
                part.as_ref()
                    .map(|texture| {
                        self.texture(
                            texture,
                            &format!(
                                "{}.boxes[{index}].texture",
                                self.kind.field()
                            ),
                            None,
                        )
                    })
                    .transpose()
            })
            .collect::<Result<_, _>>()?;
        Ok(ItemModel {
            shape: geometry.shape,
            textures,
            part_textures,
        })
    }

    /// Resolve each strip independently, including overrides on individual boxes.
    fn texture(
        &self,
        texture: &TextureName,
        key: &str,
        face: Option<Face>,
    ) -> Result<TextureRef, ContentError> {
        let name = match texture {
            TextureName::Static(name) | TextureName::Strip { strip: name } => {
                name
            },
        };
        let path =
            self.pack
                .texture(name)
                .ok_or_else(|| match (self.kind, face) {
                    // Only missing block faces use the legacy error. Overrides need an indexed path.
                    (ModelKind::Block, Some(face)) => {
                        ContentError::MissingTexture {
                            file: self.file.to_owned(),
                            face,
                            texture: Some(name.to_string()),
                        }
                    },
                    _ => ContentError::invalid(
                        self.file,
                        key,
                        format!("missing texture {name}"),
                    ),
                })?;
        if matches!(texture, TextureName::Static(_)) {
            return Ok(TextureRef::Static(path));
        }
        // Read the PNG header without decoding the frames on headless servers.
        let (width, height) =
            image::image_dimensions(&path).map_err(|error| {
                ContentError::invalid(
                    self.file,
                    key,
                    format!("{name}: {error}"),
                )
            })?;
        if !width.is_power_of_two()
            || height == 0
            || !height.is_multiple_of(width)
        {
            return Err(ContentError::invalid(
                self.file,
                key,
                format!(
                    "expected square power-of-two frames in {name}, got {width}x{height}"
                ),
            ));
        }
        let frames = u8::try_from(height / width).map_err(|_overflow| {
            ContentError::invalid(
                self.file,
                key,
                format!("more than 255 frames in {name}"),
            )
        })?;
        Ok(TextureRef::Strip { path, frames })
    }

    /// Resolve explicit faces first, reading each selected fallback strip only once.
    fn textures(
        &self,
        names: &Textures,
    ) -> Result<[TextureRef; 6], ContentError> {
        let mut textures: [TextureRef; 6] = Default::default();
        let mut all = None;
        let mut sides = None;
        for (face, slot) in Face::ALL.into_iter().zip(&mut textures) {
            let (key, explicit) = match face {
                Face::Up => ("textures.up", &names.up),
                Face::Down => ("textures.down", &names.down),
                Face::North => ("textures.north", &names.north),
                Face::South => ("textures.south", &names.south),
                Face::East => ("textures.east", &names.east),
                Face::West => ("textures.west", &names.west),
            };
            if let Some(name) = explicit {
                *slot = self.texture(name, key, Some(face))?;
                continue;
            }
            // Keep unused defaults lazy so a fully overridden name needs no PNG.
            let (key, name, cached) = match (&names.sides, face) {
                (
                    Some(name),
                    Face::North | Face::South | Face::East | Face::West,
                ) => ("textures.sides", name, &mut sides),
                _ => {
                    let name =
                        names.all.as_ref().ok_or_else(|| match self.kind {
                            ModelKind::Item => ContentError::invalid(
                                self.file,
                                key,
                                format!("missing texture for {face:?}"),
                            ),
                            ModelKind::Block => ContentError::MissingTexture {
                                file: self.file.to_owned(),
                                face,
                                texture: None,
                            },
                        })?;
                    ("textures.all", name, &mut all)
                },
            };
            *slot = match cached {
                Some(existing) => TextureRef::clone(existing),
                None => {
                    cached.insert(self.texture(name, key, Some(face))?).clone()
                },
            };
        }
        Ok(textures)
    }
}

impl BlockFile<'_> {
    /// Queue each parsed block with its source for deferred reference errors.
    fn resolve(mut self, mut block: Block) -> Result<(), ContentError> {
        // Reject both undeclared variants and escaped markers left by text substitution.
        if block.code.contains(Self::VARIANT) {
            return Err(ContentError::invalid(
                self.file,
                "code",
                "unexpanded {variant}: declare variants and write the placeholder literally",
            ));
        }
        let code = format!("{}:{}", self.pack.id, block.code);
        // A cross's offset box is only for picking, never for solid collision.
        if block.solid && block.shape.shape.is_cross() {
            return Err(ContentError::invalid(
                self.file,
                "solid",
                format!("{code} must set solid to false for a cross shape"),
            ));
        }
        // Only omitted attenuation follows the shape and layer defaults.
        let light_opacity = block.light_opacity.map_or_else(
            || {
                if block.render == RenderLayer::Opaque
                    && block.shape.shape.is_full()
                {
                    15
                } else {
                    0
                }
            },
            |level| level.0,
        );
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
        // Share face fallback, strip validation and box overrides with item models.
        let ItemModel {
            shape,
            textures,
            part_textures,
        } = ModelFile {
            pack: self.pack,
            file: self.file,
            kind: ModelKind::Block,
        }
        .resolve(block.shape, &block.textures)?;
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
            .replaceable(block.replaceable)
            // Keep fluid rendering independent of collision and light opacity.
            .render(if block.fluid {
                RenderLayer::Fluid
            } else {
                block.render
            })
            .fluid(block.fluid)
            .light_opacity(light_opacity)
            .random_rotation(block.random_rotation)
            .overlay(overlay)
            .textures(textures)
            .tint(tint)
            .build();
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

    /// A repeated map code must identify the second file at the JSON root.
    #[test]
    fn duplicate_colormap_reports_its_source() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/content/fixtures/layers");
        let mut content = ContentLoader::builder().build();
        // Give two existing packs the same namespace to force a name collision.
        let pack = |name: &str| PackLoader {
            root: root.join(name),
            id: "test".into(),
        };
        content.load_colormaps(&pack("test")).expect("first map");
        let error = content
            .load_colormaps(&pack("zextra"))
            .expect_err("duplicate map");
        assert!(matches!(error, ContentError::Invalid { file, path, reason }
            if file == root.join("zextra/colormaps/grass.json")
                && path == "." && reason.contains("test:grass")));
    }
}
