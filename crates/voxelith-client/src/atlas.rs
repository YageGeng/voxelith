use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::LazyLock,
};

use bevy::{
    asset::RenderAssetUsages,
    color::{ColorToComponents, ColorToPacked, LinearRgba, Srgba},
    image::{ImageFilterMode, ImageSampler, ImageSamplerDescriptor},
    prelude::{Image, UVec2, Vec3},
};
use image::{
    DynamicImage, Rgba, RgbaImage,
    imageops::{self, FilterType},
};
use typed_builder::TypedBuilder;
use voxelith_core::{BlockRegistry, Content, RenderLayer, TextureRef};
use voxelith_mesh::{ChunkMeshData, MeshBlock, UvRect};

/// Water and glass share one atlas, while opaque and cutout tiles use the other.
#[derive(Default)]
pub struct Atlas {
    terrain: Sources,
    translucent: Sources,
}

/// Each picture with the length of its strip, which core has validated. Zero denotes
/// a static tile.
#[derive(Default)]
struct Sources(BTreeMap<PathBuf, u8>);

#[derive(Debug)]
pub struct AtlasLayout {
    terrain: Sheet,
    translucent: Sheet,
}

#[derive(Debug, TypedBuilder)]
struct Sheet {
    // The slot of each picture, or of the first frame of a strip.
    tiles: BTreeMap<PathBuf, u32>,
    /// The mean color of each picture in the space of the display.
    means: BTreeMap<PathBuf, [u8; 3]>,
    grid: TileGrid,
    /// The texels that pass the alpha mask, row by row at full resolution.
    opaque: Box<[bool]>,
}

#[derive(Debug)]
pub struct PackedAtlas {
    pub terrain: Image,
    pub translucent: Image,
    pub layout: AtlasLayout,
}

/// Every frame uses an independently padded slot at every mip level.
#[derive(Debug)]
struct TileGrid {
    columns: u32,
    rows: u32,
    tile_size: u32,
}

impl From<&Content> for Atlas {
    /// Include cutout sprites without duplicating any of the block face tiles.
    fn from(content: &Content) -> Self {
        let mut atlas = Self::from(&content.blocks);
        atlas.terrain.0.insert(Self::WHITE.into(), 0);
        // What turns inside a block shows up beside its own faces.
        let turning = content.power.models().map(|(_, model)| model);
        for model in turning.chain(content.straps.models()) {
            for card in &model.0 {
                atlas.terrain.0.entry(card.texture.clone()).or_default();
            }
        }
        for (_, item) in content.items.iter() {
            // A standalone item needs both its original UI crop and its model surfaces.
            if item.icon_block(&content.blocks).is_none() {
                atlas.terrain.0.entry(item.texture.clone()).or_default();
            }
            for model in item.models() {
                atlas.terrain.include(&model.textures, &model.part_textures);
                for card in model.cards.iter().flat_map(|cards| &cards.0) {
                    let texture = card.texture.clone();
                    atlas.terrain.0.entry(texture).or_default();
                }
            }
        }
        atlas
    }
}

impl From<&BlockRegistry> for Atlas {
    /// Collect both face and part textures before negotiating runtime IDs.
    fn from(registry: &BlockRegistry) -> Self {
        let mut atlas = Self::default();
        for (_, def) in registry.iter().skip(1) {
            let sources = if def.art.render.uses_translucent_atlas() {
                &mut atlas.translucent
            } else {
                &mut atlas.terrain
            };
            // Collect both kinds of geometry before resolving UVs for a session.
            // Plants have no textures besides those of their models.
            if !def.shape.is_plant() {
                sources.include(&def.art.textures, &def.art.part_textures);
            }
            // Overlays and cards always use the cutout atlas, including frames
            // on glass.
            let tips = def.plant.iter().flat_map(|plant| plant.tips.iter());
            let models = def.art.models.iter().chain(tips);
            let cards = models.flat_map(|model| &model.0);
            let cutouts = cards.map(|card| &card.texture).chain(
                def.art.overlay.as_ref().map(|overlay| &overlay.texture),
            );
            for texture in cutouts {
                atlas.terrain.0.entry(texture.clone()).or_default();
            }
        }
        atlas
    }
}

/// Worker inputs follow the negotiated ID order, independent of packing order.
pub struct BlockTables {
    /// Keep culling and texture data together so each ID needs one lookup.
    pub blocks: Vec<Option<MeshBlock>>,
}

/// A picture whose pixels stay sharp however near one sees them.
pub(crate) struct PixelArt<T>(pub(crate) T);

impl<T: Into<DynamicImage>> From<PixelArt<T>> for Image {
    /// Upload the only size of a picture, whose colors are in the space of the display.
    fn from(PixelArt(picture): PixelArt<T>) -> Self {
        let usage = RenderAssetUsages::RENDER_WORLD;
        let mut image = Self::from_dynamic(picture.into(), true, usage);
        image.sampler = ImageSampler::nearest();
        image
    }
}

impl PixelArt<DynamicImage> {
    /// Open a picture of a pack, naming the file when it cannot be read.
    pub(crate) fn open(path: &std::path::Path) -> Result<DynamicImage, String> {
        image::open(path).map_err(|err| format!("{}: {err}", path.display()))
    }
}

/// Terrain, icons and particles prepare individual RGBA tiles before packing their sheets.
pub(crate) trait TileFilter: Sized {
    /// Share the transfer table between filtering and face shading.
    fn linear_channels() -> &'static [f32; 256];

    /// Halve a square tile, weighting its colors by alpha.
    fn downsample(&self) -> Self;

    /// Cut a strip into its square frames, each enlarged to the given size.
    fn frames(&self, size: u32) -> impl Iterator<Item = Self>;

    /// Find the invisible color that belongs behind the gaps of a picture. Filtering mixes it
    /// into the edges around them, where black would look like dirt.
    fn backing(&self) -> Rgba<u8>;
}

impl TileFilter for RgbaImage {
    /// Decode each possible sRGB byte once for both mip filtering and icon shading.
    fn linear_channels() -> &'static [f32; 256] {
        static LINEAR: LazyLock<[f32; 256]> = LazyLock::new(|| {
            std::array::from_fn(|i| Srgba::gamma_function(i as f32 / 255.))
        });
        &LINEAR
    }

    /// Filter terrain and icon tiles in linear light with straight-alpha output.
    #[expect(
        clippy::indexing_slicing,
        reason = "all byte values index the 256-entry sRGB table"
    )]
    fn downsample(&self) -> Self {
        let size = self.width() / 2;
        let linear = Self::linear_channels();
        RgbaImage::from_fn(size, size, |x, y| {
            let (x, y) = (x * 2, y * 2);
            let samples = [
                self[(x, y)],
                self[(x + 1, y)],
                self[(x, y + 1)],
                self[(x + 1, y + 1)],
            ];
            // Uniform texels dominate the transparent margins and magnified pixel art.
            let [first, b, c, d] = samples;
            if first == b && b == c && c == d {
                return if first[3] == 0 { Rgba([0; 4]) } else { first };
            }
            let mut rgb = Vec3::ZERO;
            let mut alpha = 0.;
            for Rgba([r, g, b, a]) in samples {
                let color = [r, g, b].map(|v| linear[usize::from(v)]);
                let weight = f32::from(a) / 255.;
                rgb += Vec3::from(color) * weight;
                alpha += weight;
            }
            // Transparent PNG texels often contain black or unrelated RGB.
            if alpha == 0. {
                return Rgba([0; 4]);
            }
            let mut color = LinearRgba::from_vec3(rgb / alpha);
            color.alpha = alpha * 0.25;
            Rgba(Srgba::from(color).to_u8_array())
        })
    }

    /// Keep the pixels of smaller artwork sharp with nearest sampling.
    fn frames(&self, size: u32) -> impl Iterator<Item = Self> {
        let side = self.width();
        (0..self.height() / side).map(move |row| {
            let frame = imageops::crop_imm(self, 0, row * side, side, side);
            imageops::resize(&*frame, size, size, FilterType::Nearest)
        })
    }

    /// Average everything that shows, in linear light.
    fn backing(&self) -> Rgba<u8> {
        let linear = Self::linear_channels();
        let mut sum = Vec3::ZERO;
        let mut weight = 0.;
        for &Rgba([r, g, b, a]) in self.pixels() {
            let color = [r, g, b].map(|v| {
                linear.get(usize::from(v)).copied().unwrap_or_default()
            });
            sum += Vec3::from(color) * f32::from(a);
            weight += f32::from(a);
        }
        let mean = LinearRgba::from_vec3(sum / f32::max(weight, 1.));
        let [r, g, b, _] = Srgba::from(mean).to_u8_array();
        Rgba([r, g, b, 0])
    }
}

impl Atlas {
    /// The name of a tile without any picture, for things that shine in a color of their own.
    /// No texture has it, because all of them have full paths.
    const WHITE: &str = "white";

    /// Pack both sheets with the same animation and filtering rules.
    pub fn pack(self) -> Result<PackedAtlas, String> {
        let (terrain, base) = self.terrain.pack()?;
        let (translucent, translucent_sheet) = self.translucent.pack()?;
        Ok(PackedAtlas {
            terrain,
            translucent,
            layout: AtlasLayout {
                terrain: base,
                translucent: translucent_sheet,
            },
        })
    }
}

impl Sources {
    /// Deduplicate face and box assignments while preserving the length of a strip.
    fn include(
        &mut self,
        faces: &[TextureRef; 6],
        parts: &[Option<TextureRef>],
    ) {
        for texture in faces.iter().chain(parts.iter().flatten()) {
            let frames = self.0.entry(texture.path().to_owned()).or_default();
            *frames = (*frames).max(texture.frames());
        }
    }

    /// Place tall strips first, then fill the remaining column space with tiles.
    fn pack(self) -> Result<(Image, Sheet), String> {
        let mut decoded = Vec::with_capacity(self.0.len());
        let mut tile_size = 2;
        let mut total = 0;
        for (path, frames) in self.0 {
            let pixels = if path == Path::new(Atlas::WHITE) {
                RgbaImage::from_pixel(1, 1, Rgba([u8::MAX; 4]))
            } else {
                PixelArt::open(&path)?.into_rgba8()
            };
            let (width, height) = pixels.dimensions();
            // Static images are decoded here for the first time. Reject stale strip
            // dimensions before cropping if artwork changed since pack loading.
            let count = frames.max(1);
            if !width.is_power_of_two()
                || width.checked_mul(u32::from(count)) != Some(height)
            {
                return Err(format!(
                    "{}: expected {count} square power-of-two frames, got {width}x{height}",
                    path.display()
                ));
            }
            total += u32::from(count);
            tile_size = tile_size.max(width);
            decoded.push((path, pixels, count));
        }
        decoded.sort_by_key(|entry| std::cmp::Reverse(entry.2));
        // Limit the width for very tall strips without wrapping any frame.
        let rows = (total.max(1) - 1).isqrt() + 1;
        let rows =
            rows.max(decoded.first().map_or(1, |entry| u32::from(entry.2)));
        // A power-of-two row stride keeps tile corners exact in fixed-point UVs.
        // Frame indices depend on this stride, so pad before placing any strip.
        let columns = total.div_ceil(rows).max(1).next_power_of_two();
        let mut heights = vec![0u32; columns as usize];
        let mut tiles = BTreeMap::new();
        let mut means = BTreeMap::new();
        let mut frames = Vec::with_capacity(total as usize);
        let mut used_rows = 1;
        for (path, pixels, count) in decoded {
            let (column, height) = heights
                .iter_mut()
                .enumerate()
                .min_by_key(|(_, h)| **h)
                .expect("at least one column");
            let index = *height * columns + column as u32;
            *height += u32::from(count);
            used_rows = used_rows.max(*height);
            let Rgba([red, green, blue, _]) = pixels.backing();
            means.insert(path.clone(), [red, green, blue]);
            tiles.insert(path, index);
            // Bring all artwork to one size before building isolated mips.
            for (row, tile) in (0..).zip(pixels.frames(tile_size)) {
                frames.push((index + row * columns, tile));
            }
        }
        let grid = TileGrid {
            columns,
            // Pad the occupied height so the frame step is exact on the V axis.
            rows: used_rows.next_power_of_two(),
            tile_size,
        };
        let (image, opaque) = grid.pack(frames);
        Ok((
            image,
            Sheet::builder()
                .tiles(tiles)
                .means(means)
                .grid(grid)
                .opaque(opaque)
                .build(),
        ))
    }
}

impl TileGrid {
    /// Upload one texture with a complete chain of isolated, padded levels.
    ///
    /// Its opaque texels stay behind, since the pixels move to the GPU.
    fn pack(&self, mut decoded: Vec<(u32, RgbaImage)>) -> (Image, Box<[bool]>) {
        // A 2N stride leaves N/2 texels of clamped padding on each side.
        // At N=1 all texels of a slot are alike, so filtering stays within it even there.
        let levels = self.tile_size.ilog2() + 1;
        let base = self.level(&mut decoded, self.tile_size);
        let opaque = base.pixels().map(|pixel| pixel[3] >= 128).collect();
        let mut image = Image::from_dynamic(
            base.into(),
            true,
            RenderAssetUsages::RENDER_WORLD,
        );
        // Bevy uploads the single array layer in descending resolution order.
        let data = image.data.as_mut().expect("decoded RGBA atlas");
        for mip in 1..levels {
            let level = self.level(&mut decoded, self.tile_size >> mip);
            data.extend_from_slice(level.as_raw());
        }
        image.texture_descriptor.mip_level_count = levels;
        // Keep the pixels of the interface sharp. The terrain samples through
        // `AtlasLayout::filtering`. Anisotropy would only sharpen the ground a little, and
        // long footprints would reach into other tiles.
        image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
            mag_filter: ImageFilterMode::Nearest,
            ..ImageSamplerDescriptor::linear()
        });
        (image, opaque)
    }

    /// Rebuild each gutter from its own mip so filtering never mixes neighbors.
    fn level(&self, decoded: &mut [(u32, RgbaImage)], size: u32) -> RgbaImage {
        let stride = size * 2;
        // Frame indices already include the full row stride.
        let mut pixels =
            RgbaImage::new(self.columns * stride, self.rows * stride);
        for (slot, tile) in decoded {
            // Each successive level halves every native tile exactly once.
            if tile.width() > size {
                *tile = tile.downsample();
            }
            let x = (*slot % self.columns) * stride;
            let y = (*slot / self.columns) * stride;
            let backing = tile.backing();
            // A one-pixel input repeats its sole texel across the padded slot.
            let edge =
                |i: u32| i.saturating_sub(size / 2).min(tile.width() - 1);
            for v in 0..stride {
                for u in 0..stride {
                    let pixel = *tile.get_pixel(edge(u), edge(v));
                    let pixel = if pixel[3] == 0 { backing } else { pixel };
                    pixels.put_pixel(x + u, y + v, pixel);
                }
            }
        }
        pixels
    }
}

impl AtlasLayout {
    /// Texture coordinates are stored in whole steps of this binary grid.
    pub(crate) const UV_STEPS: f32 = 65_536.;

    /// Carry the sampler of the terrain shader, which needs a filter at every distance.
    pub(crate) fn filtering() -> Image {
        Image {
            sampler: ImageSampler::linear(),
            ..Default::default()
        }
    }

    /// Find a sprite or an item texture, which share the sheet of the opaque blocks.
    pub(crate) fn uv(&self, path: &Path) -> UvRect {
        self.tile(RenderLayer::Opaque, path)
    }

    /// Find the tile that shows nothing but its tint.
    pub(crate) fn white(&self) -> UvRect {
        self.uv(Path::new(Atlas::WHITE))
    }

    /// The same for a texture that a pack may have given to glass or to nothing at all.
    pub(crate) fn find(&self, path: &Path) -> Option<UvRect> {
        let sheet = self.sheet(RenderLayer::Opaque);
        sheet.tiles.get(path).map(|&tile| sheet.rect(tile))
    }

    /// Tell what a picture looks like from far away.
    pub(crate) fn mean(
        &self,
        layer: RenderLayer,
        path: &Path,
    ) -> Option<[u8; 3]> {
        self.sheet(layer).means.get(path).copied()
    }

    /// Give the pictures of an item a body around their opaque texels.
    pub(crate) fn thicken(
        &self,
        pictures: &ChunkMeshData,
        depth: f32,
    ) -> ChunkMeshData {
        let Sheet { grid, opaque, .. } = self.sheet(RenderLayer::Cutout);
        let size = UVec2::new(grid.columns, grid.rows) * 2 * grid.tile_size;
        pictures.thickened(depth, size.as_vec2(), |UVec2 { x, y }| {
            opaque.get((y * size.x + x) as usize) == Some(&true)
        })
    }

    /// Find a texture on the sheet that a layer samples.
    fn tile(&self, layer: RenderLayer, path: &Path) -> UvRect {
        let sheet = self.sheet(layer);
        sheet.rect(*sheet.tiles.get(path).expect("registered texture"))
    }

    /// Convert a padded slot into a normalized V offset for this material.
    pub(crate) fn stride(&self, layer: RenderLayer) -> f32 {
        1. / self.sheet(layer).grid.rows as f32
    }

    /// Keep glass filters and water on one sheet despite their distinct materials.
    fn sheet(&self, layer: RenderLayer) -> &Sheet {
        if layer.uses_translucent_atlas() {
            &self.translucent
        } else {
            &self.terrain
        }
    }

    /// Map the server's subset of local definitions to the packed tile slots.
    pub fn tables(&self, registry: &BlockRegistry) -> BlockTables {
        // Air never emits faces, but must still occupy row zero.
        let mut blocks = Vec::with_capacity(registry.len());
        blocks.push(None);
        for (_, def) in registry.iter().skip(1) {
            // Blanks have models of their own, because their voxels change.
            blocks.push(def.work().is_none().then(|| {
                MeshBlock::new(def, |layer, path| self.tile(layer, path))
            }));
        }
        BlockTables { blocks }
    }
}

impl Sheet {
    /// Return normalized bounds for one packed texture.
    fn rect(&self, tile: u32) -> UvRect {
        // Each tile spans the middle half of its slot at every resolution.
        let x = (tile % self.grid.columns) as f32;
        let y = (tile / self.grid.columns) as f32;
        let w = self.grid.columns as f32;
        let h = self.grid.rows as f32;
        UvRect {
            min: [(x + 0.25) / w, (y + 0.25) / h],
            max: [(x + 0.75) / w, (y + 0.75) / h],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::math::{IVec2, Vec2};
    use std::path::Path;
    use voxelith_core::BlockId;
    use voxelith_core::Content;

    /// Build real negotiated water and ice geometry with the packed strip UVs.
    struct Shore {
        registry: BlockRegistry,
        atlas: AtlasLayout,
    }

    impl Shore {
        /// Negotiate a few shipped blocks with a server that has no other items.
        fn negotiated(content: &Content, codes: &[&str]) -> BlockRegistry {
            let codes: Vec<_> =
                codes.iter().map(|code| (*code).to_owned()).collect();
            let items = codes.iter().cloned();
            let items: Vec<_> =
                items.filter(|it| content.items.id(it).is_some()).collect();
            content.reordered(&codes, &items).unwrap().blocks
        }

        /// Keep the fixture independent of the shipped runtime ID order.
        fn new() -> (Self, Image) {
            // Only block faces from the validated pack enter the atlas.
            let content = crate::tests::Harness::pack();
            let codes = ["core:air", "base:water-fresh", "base:lake-ice"];
            let registry = Self::negotiated(&content, &codes);
            let packed = Atlas::from(&registry).pack().unwrap();
            (
                Self {
                    atlas: packed.layout,
                    registry,
                },
                packed.translucent,
            )
        }

        /// Mesh a water cell with an optional ice cover using real block definitions.
        fn mesh(&self, ice: bool) -> voxelith_mesh::ChunkMeshes {
            use voxelith_core::{ChunkStorage, LocalIndex};
            use voxelith_mesh::{ColumnTints, MeshInput};
            let mut center = ChunkStorage::Uniform(BlockId::AIR);
            center.set(LocalIndex::new(1, 3, 1), BlockId(1));
            if ice {
                center.set(LocalIndex::new(1, 4, 1), BlockId(2));
            }
            let mut chunks = [None; 27];
            chunks[13] = Some(&center);
            MeshInput::builder()
                .chunks(chunks)
                .light([None; 27])
                .blocks(&self.atlas.tables(&self.registry).blocks)
                .tints(&ColumnTints::default())
                .build()
                .mesh_at(voxelith_core::ChunkPos(Default::default()))
        }
    }

    /// Both bundled sheets need binary fractions for exact terrain coordinates.
    #[test]
    fn bundled_atlas_sides_are_powers_of_two() {
        let content = crate::tests::Harness::pack();
        let packed = Atlas::from(&*content).pack().unwrap();
        for image in [packed.terrain, packed.translucent] {
            assert!(image.width().is_power_of_two(), "{:?}", image.size());
            assert!(image.height().is_power_of_two(), "{:?}", image.size());
        }
    }

    /// A three-by-three grid of frames needs padding on both axes of each sheet.
    #[test]
    fn three_textures_pad_both_atlas_axes() {
        let dir = tempfile::tempdir().unwrap();
        let mut atlas = Atlas::default();
        for i in 0..3 {
            let path = dir.path().join(format!("{i}.png"));
            RgbaImage::new(4, 12).save(&path).unwrap();
            for sheet in [&mut atlas.terrain, &mut atlas.translucent] {
                *sheet.0.entry(path.clone()).or_default() = 3;
            }
        }
        let packed = atlas.pack().unwrap();
        for image in [packed.terrain, packed.translucent] {
            assert_eq!(image.size().to_array(), [32, 32]);
        }
    }

    /// Every mip must isolate even the gutters of adjacent animation frames.
    #[test]
    fn fluid_frame_mips_are_isolated() {
        let colors = [[255, 0, 0, 180], [0, 255, 0, 90], [0, 0, 255, 210]];
        // Distinct solid frames reveal any cross-frame filtering.
        let pixels =
            RgbaImage::from_fn(8, 24, |_, y| Rgba(colors[(y / 8) as usize]));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("strip.png");
        pixels.save(&path).unwrap();
        let (strip, _) = Sources(BTreeMap::from([(path, 3)])).pack().unwrap();
        // The fourth slot pads the sheet without adding a frame to the strip.
        assert_eq!(strip.size().to_array(), [16, 64]);
        assert_eq!(strip.texture_descriptor.mip_level_count, 4);
        let mut bytes = strip.data.as_deref().unwrap();
        for stride in [16, 8, 4, 2] {
            for color in colors.into_iter().chain([[0; 4]]) {
                let (frame, rest) = bytes.split_at(stride * stride * 4);
                assert!(frame.as_chunks::<4>().0.iter().all(|p| *p == color));
                bytes = rest;
            }
        }
        assert!(bytes.is_empty());
    }

    /// Two fluid strips with distinct periods can occupy the same atlas.
    #[test]
    fn independent_strips_share_one_sheet() {
        let dir = tempfile::tempdir().unwrap();
        let mut sources = Sources::default();
        for count in [3, 5] {
            let path = dir.path().join(format!("{count}.png"));
            RgbaImage::from_fn(4, 4 * count, |_, y| {
                Rgba([count as u8, (y / 4) as u8, 0, 255])
            })
            .save(&path)
            .unwrap();
            sources.0.insert(path, count as u8);
        }
        let (image, sheet) = sources.pack().unwrap();
        assert_eq!(sheet.tiles.len(), 2);
        for (path, slot) in &sheet.tiles {
            let count = image::image_dimensions(path).unwrap().1 / 4;
            let first =
                Vec2::from(sheet.rect(*slot).min) * image.size().as_vec2();
            for i in 0..count {
                let pixel = first.as_uvec2() + bevy::math::UVec2::Y * (i * 8);
                assert_eq!(
                    image.pixel_bytes(pixel.extend(0)).unwrap(),
                    [count as u8, i as u8, 0, 255]
                );
            }
        }
    }

    /// Derive water mesh UVs from the actual frame count in the base pack.
    #[test]
    fn fluid_layer_and_frame_uv() {
        let (shore, strip) = Shore::new();
        assert_eq!(shore.atlas.stride(RenderLayer::Fluid), 1. / 32.);
        assert_eq!(strip.height(), 32 * strip.width());
        assert_eq!(shore.atlas.terrain.tiles.len(), 1);
        let meshes = shore.mesh(false);
        assert!(meshes[RenderLayer::Translucent].indices.is_empty());
        let water = &meshes[RenderLayer::Fluid];
        assert_eq!(water.indices.len(), 6 * 6);
        assert!(water.light.iter().all(|l| 1 << l[3] == 32));
        assert!(water.uvs.iter().all(|&[u, v]| (0.25..=0.75).contains(&u)
            && (0.25 / 32.0..=0.75 / 32.0).contains(&v)));
    }

    /// Check all frame origins against the original pixels in both shipped sheets.
    #[test]
    fn strip_frames_packed_contiguously() {
        let registry = crate::tests::Harness::pack().blocks.clone();
        let mut atlas = Atlas::from(&registry);
        // The shipped pictures have 32 pixels, and other packs may use fewer.
        let dir = tempfile::tempdir().unwrap();
        let small = dir.path().join("small.png");
        RgbaImage::from_fn(16, 32, |x, y| Rgba([x as u8, y as u8, 0, 255]))
            .save(&small)
            .unwrap();
        *atlas.terrain.0.entry(small).or_default() = 2;
        let packed = atlas.pack().unwrap();
        for (name, layer, image, count) in [
            (
                "kiln_embers.png",
                RenderLayer::Opaque,
                &packed.terrain,
                16u8,
            ),
            ("small.png", RenderLayer::Opaque, &packed.terrain, 2),
            (
                "water_still.png",
                RenderLayer::Fluid,
                &packed.translucent,
                32,
            ),
        ] {
            let sheet = packed.layout.sheet(layer);
            let (path, slot) = sheet
                .tiles
                .iter()
                .find(|(path, _)| path.ends_with(name))
                .unwrap();
            let source = image::open(path).unwrap().into_rgba8();
            let origin = Vec2::from(sheet.rect(*slot).min);
            for i in 0..count {
                let uv = origin
                    + Vec2::Y * f32::from(i) * packed.layout.stride(layer);
                let start = (uv * image.size().as_vec2()).round().as_uvec2();
                // Smaller pictures are enlarged to the common size.
                let scale = sheet.grid.tile_size / source.width();
                for y in 0..sheet.grid.tile_size {
                    for x in 0..sheet.grid.tile_size {
                        let pixel = start + bevy::math::UVec2::new(x, y);
                        assert_eq!(
                            image.pixel_bytes(pixel.extend(0)).unwrap(),
                            source
                                .get_pixel(
                                    x / scale,
                                    y / scale + u32::from(i) * source.width()
                                )
                                .0
                        );
                    }
                }
            }
        }
    }

    /// The coal bed of a kiln shows its own strip, and the logs on it the common one.
    #[test]
    fn box_texture_override_meshes_part_uv() {
        use voxelith_core::{ChunkPos, ChunkStorage, LocalIndex};
        use voxelith_mesh::{ColumnTints, MeshInput};
        let content = crate::tests::Harness::pack();
        let codes = ["core:air", "base:kiln-lit"];
        let registry = Shore::negotiated(&content, &codes);
        let layout = Atlas::from(&registry).pack().unwrap().layout;
        let tables = layout.tables(&registry);
        let block = tables.blocks[1].as_ref().unwrap();
        let mut center = ChunkStorage::Uniform(BlockId::AIR);
        center.set(LocalIndex::new(4, 4, 4), BlockId(1));
        let mut chunks = [None; 27];
        chunks[13] = Some(&center);
        let meshes = MeshInput::builder()
            .chunks(chunks)
            .light([None; 27])
            .blocks(&tables.blocks)
            .tints(&ColumnTints::default())
            .build()
            .mesh_at(ChunkPos(Default::default()));
        let mesh = &meshes[RenderLayer::Opaque];
        assert_eq!(mesh.indices.len(), 36 * 5);
        let (bed, frames) = block.parts[0].tile.unwrap();
        assert_eq!(frames, 16);
        assert_ne!(bed, block.uvs[0]);
        for (i, (&uv, light)) in mesh.uvs.iter().zip(&mesh.light).enumerate() {
            let rect = if i / 4 % 5 == 0 { bed } else { block.uvs[0] };
            // Both strips play sixteen frames.
            assert_eq!(light[3], 4);
            assert!((0..2).all(|axis| {
                (rect.min[axis]..=rect.max[axis]).contains(&uv[axis])
            }));
        }
    }

    /// The opaque ice bottom and the inset water top must both survive culling.
    #[test]
    fn water_under_ice_lowered_no_shared_plane() {
        let (shore, _) = Shore::new();
        let meshes = shore.mesh(true);
        let water = &meshes[RenderLayer::Fluid];
        let ice = &meshes[RenderLayer::Opaque];
        assert_eq!(ice.indices.len(), 6 * 6);
        assert_eq!(water.indices.len(), 6 * 6);
        assert!(
            ice.positions
                .as_chunks::<4>()
                .0
                .iter()
                .any(|q| q.iter().all(|p| (p[1] - 4.).abs() < f32::EPSILON))
        );
        assert!(
            water
                .positions
                .as_chunks::<4>()
                .0
                .iter()
                .any(|q| q.iter().all(|p| (p[1] - 3.875).abs() < f32::EPSILON))
        );
        assert!(water.positions.iter().all(|p| p[1] <= 3.875));
    }

    /// Inspect every uploaded mip, including padding and unused slots.
    #[test]
    fn mip_levels_do_not_bleed_between_tiles() {
        let dir = tempfile::tempdir().unwrap();
        let mut tiles = BTreeMap::new();
        let colors = [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]];
        for (index, color) in colors.into_iter().enumerate() {
            let path = dir.path().join(format!("{index}.png"));
            RgbaImage::from_pixel(16, 16, Rgba(color))
                .save(&path)
                .unwrap();
            tiles.insert(path, 0);
        }
        let (packed, _) = Sources(tiles).pack().unwrap();
        assert_eq!(packed.texture_descriptor.mip_level_count, 5);
        let mut bytes = packed.data.as_deref().unwrap();
        for stride in [32, 16, 8, 4, 2] {
            let side = stride * 2;
            let (level, rest) = bytes.split_at(side * side * 4);
            for (i, pixel) in level.as_chunks::<4>().0.iter().enumerate() {
                let slot = i / side / stride * 2 + i % side / stride;
                assert_eq!(pixel, colors.get(slot).unwrap_or(&[0; 4]));
            }
            bytes = rest;
        }
        assert!(bytes.is_empty());
    }

    /// Bilinear samples at the very corners of a tile stay within its last level.
    #[test]
    fn last_mip_filters_within_its_tile() {
        let dir = tempfile::tempdir().unwrap();
        let mut sources = Sources::default();
        for (index, gray) in [0, 255, 0, 255].into_iter().enumerate() {
            let path = dir.path().join(format!("{index}.png"));
            RgbaImage::from_pixel(16, 16, Rgba([gray; 4]))
                .save(&path)
                .unwrap();
            sources.0.insert(path, 0);
        }
        let (packed, sheet) = sources.pack().unwrap();
        // One texel per tile and one around it make two columns of four.
        let bytes = packed.data.as_deref().unwrap();
        let last = &bytes[bytes.len() - 4 * 4 * 4..];
        for (index, &tile) in sheet.tiles.values().enumerate() {
            let UvRect { min, max } = sheet.rect(tile);
            for corner in [min, max] {
                // The texels that weigh in lie half a texel around the place.
                for side in [-0.49, 0.49] {
                    let at = (Vec2::from(corner) * 4. + side).as_uvec2();
                    let texel = (at.y * 4 + at.x) as usize * 4;
                    assert_eq!(last[texel], [0, 255, 0, 255][index], "{at}");
                }
            }
        }
    }

    /// The gaps of a plant turn into fractions, which the shader spreads over its samples.
    #[test]
    fn gaps_of_plants_average_in_mips() {
        // A quarter of all texels is visible, in single dots.
        let tile = RgbaImage::from_fn(16, 16, |x, y| {
            if x % 2 == 0 && y % 2 == 0 {
                Rgba([0, 255, 0, 255])
            } else {
                Rgba([255, 0, 0, 0])
            }
        });
        let grid = TileGrid {
            columns: 1,
            rows: 1,
            tile_size: 16,
        };
        let (packed, _) = grid.pack(vec![(0, tile)]);
        assert_eq!(packed.texture_descriptor.mip_level_count, 5);
        // Invisible red must not contaminate the visible green.
        let smaller = &packed.data.as_deref().unwrap()[32 * 32 * 4..];
        let mut pixels = smaller.as_chunks::<4>().0.iter();
        assert!(pixels.all(|pixel| *pixel == [0, 255, 0, 64]));
    }

    /// Filtering across the edge of a leaf fades it out without any darkness from the gap.
    #[test]
    fn gaps_have_the_color_of_the_leaves() {
        let tile = RgbaImage::from_fn(16, 16, |x, _| {
            if x < 8 {
                Rgba([40, 200, 60, 255])
            } else {
                Rgba([0; 4])
            }
        });
        let grid = TileGrid {
            columns: 1,
            rows: 1,
            tile_size: 16,
        };
        let (packed, _) = grid.pack(vec![(0, tile)]);
        let pixels = packed.data.as_deref().unwrap().as_chunks::<4>().0;
        for &[r, g, b, a] in pixels {
            assert_eq!([r, g, b], [40, 200, 60], "{a}");
        }
        assert!(pixels.iter().any(|it| it[3] == 0));
    }

    /// Every surface uses real box averages.
    #[test]
    fn blended_mips_average_in_linear_light() {
        let tile = RgbaImage::from_fn(4, 4, |x, y| {
            let gray = if x % 2 == 0 { 0 } else { 255 };
            let alpha = if y % 2 == 0 { 255 } else { 0 };
            Rgba([gray, gray, gray, alpha])
        });
        let next = tile.downsample();
        // Half intensity in linear light encodes to 188 in sRGB.
        assert!(next.pixels().all(|p| p.0 == [188, 188, 188, 128]));
    }

    /// Report the offending file and dimensions for both invalid shape cases.
    #[test]
    fn non_square_texture_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("invalid.png");
        for (width, height) in [(4, 8), (3, 3)] {
            let atlas = Sources(BTreeMap::from([(path.clone(), 0)]));
            RgbaImage::new(width, height).save(&path).unwrap();
            let error = atlas.pack().unwrap_err();
            assert!(error.contains("invalid.png"));
            assert!(error.contains(&format!("{width}x{height}")));
            assert!(error.contains("square") && error.contains("power-of-two"));
        }
    }

    /// The server can assign a grass soil ID one even though the local pack does not.
    #[test]
    fn reordered_faces_point_to_their_packed_pixels() {
        let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
        let content = crate::tests::Harness::pack();
        let local = &content.blocks;
        let atlas = Atlas::from(local);
        let PackedAtlas {
            terrain: image,
            layout: atlas,
            ..
        } = atlas.pack().unwrap();
        assert!(image.texture_descriptor.mip_level_count > 1);
        assert_eq!(
            image.sampler,
            ImageSampler::Descriptor(ImageSamplerDescriptor {
                mag_filter: ImageFilterMode::Nearest,
                ..ImageSamplerDescriptor::linear()
            })
        );
        let codes = [
            "core:air",
            "base:soil-medium-grass",
            "base:slab-planks",
            "base:snow-layer-8",
        ];
        let registry = Shore::negotiated(&content, &codes);
        let tables = atlas.tables(&registry);
        // Air stays invisible even though its definition defaults to opaque.
        assert!(tables.blocks[0].is_none());
        // Negotiation must preserve both partial geometry and full snow coverage.
        let slab = tables.blocks[2].as_ref().unwrap();
        assert!(!slab.shape.is_full());
        assert_eq!(slab.shape, registry.def(BlockId(2)).unwrap().shape);
        assert!(tables.blocks[3].as_ref().unwrap().shape.is_full());
        let soil = tables.blocks[1].as_ref().unwrap();
        assert_eq!(soil.layer, RenderLayer::Opaque);
        // Grass keeps an independently masked tile after registry reordering.
        assert!(soil.occluder && soil.random_rotation && !slab.occluder);
        assert_eq!(soil.light_opacity, 15);
        let overlay = soil.overlay.unwrap();
        let path = root
            .canonicalize()
            .unwrap()
            .join("base/textures/block/grass_side_overlay.png");
        let slot = atlas.terrain.tiles[&path];
        assert!(overlay.tint);
        assert_eq!(overlay.uv, atlas.terrain.rect(slot));
        assert!(!soil.uvs.contains(&overlay.uv));
        for (rect, path) in soil
            .uvs
            .iter()
            .zip(&registry.def(BlockId(1)).unwrap().art.textures)
        {
            let top_left =
                (Vec2::from(rect.min) * image.size().as_vec2()).as_uvec2();
            let tile = image::open(path).unwrap().into_rgba8();
            assert_eq!(
                image.pixel_bytes(top_left.extend(0)).unwrap(),
                tile.get_pixel(0, 0).0
            );
        }
    }

    /// Check the entire expanded gutter against the source edge pixels.
    #[test]
    fn atlas_tiles_have_edge_gutters() {
        let atlas = Atlas::from(&crate::tests::Harness::pack().blocks);
        let PackedAtlas {
            terrain: packed,
            layout: atlas,
            ..
        } = atlas.pack().unwrap();
        for (path, &slot) in &atlas.terrain.tiles {
            let tile = image::open(path).unwrap().into_rgba8();
            let rect = atlas.terrain.rect(slot);
            let size = packed.size().as_vec2();
            let start = (Vec2::from(rect.min) * size).round().as_ivec2();
            let end = (Vec2::from(rect.max) * size).round().as_ivec2();
            // Smaller source frames repeat pixels up to the common slot size.
            let width = atlas.terrain.grid.tile_size as i32;
            let scale = width / tile.width() as i32;
            assert_eq!(end - start, IVec2::splat(width));
            let gutter = width / 2;
            for y in -gutter..width + gutter {
                for x in -gutter..width + gutter {
                    let offset = IVec2::new(x, y);
                    let pixel = (start + offset).as_uvec2();
                    let source = (offset
                        .clamp(IVec2::ZERO, IVec2::splat(width - 1))
                        / scale)
                        .as_uvec2();
                    let shown = packed.pixel_bytes(pixel.extend(0)).unwrap();
                    let source = tile.get_pixel(source.x, source.y).0;
                    // Gaps take the color of what surrounds them.
                    let kept = if source[3] == 0 { 3.. } else { 0.. };
                    assert_eq!(shown[kept.clone()], source[kept]);
                }
            }
        }
    }

    /// Aliased slots and out-of-range UVs corrupt face textures.
    #[test]
    fn atlas_uv_rects_distinct_and_in_unit_square() {
        let registry = crate::tests::Harness::pack().blocks.clone();
        // Validate the final UVs after the source dimensions are known.
        let atlas = Atlas::from(&registry);
        let atlas = atlas.pack().unwrap().layout;
        let mut previous = Vec::<UvRect>::new();
        for &slot in atlas.terrain.tiles.values() {
            let rect = atlas.terrain.rect(slot);
            let [x, y] = rect.min;
            let [u, v] = rect.max;
            assert!(0. <= x && x < u && u <= 1.);
            assert!(0. <= y && y < v && v <= 1.);
            for other in &previous {
                assert!(
                    u <= other.min[0]
                        || x >= other.max[0]
                        || v <= other.min[1]
                        || y >= other.max[1]
                );
            }
            previous.push(rect);
        }
        assert!(previous.len() > 1);
    }
}
