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
    Rgba, RgbaImage,
    imageops::{self, FilterType},
};
use voxelith_core::{BlockRegistry, Content, RenderLayer, TextureRef};
use voxelith_mesh::{ChunkMeshData, MeshBlock, UvRect};

/// Water and glass share one atlas, while opaque and cutout tiles use the other.
#[derive(Default)]
pub struct Atlas {
    terrain: Sources,
    translucent: Sources,
}

#[derive(Default)]
struct Sources(BTreeMap<PathBuf, Source>);

#[derive(Default)]
struct Source {
    cutout: bool,
    // Zero denotes a static tile, otherwise core supplies the validated strip length.
    frames: u8,
}

#[derive(Debug)]
pub struct AtlasLayout {
    terrain: Sheet,
    translucent: Sheet,
}

#[derive(Debug)]
struct Sheet {
    tiles: BTreeMap<PathBuf, TileSlot>,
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
        for (_, item) in content.items.iter() {
            // A standalone item needs both its original UI crop and its model surfaces.
            if item.icon_block(&content.blocks).is_none() {
                atlas
                    .terrain
                    .0
                    .entry(item.texture.clone())
                    .or_default()
                    .cutout = true;
            }
            for model in item.model.as_deref().into_iter().chain(&item.drawn) {
                atlas.terrain.include(
                    &model.textures,
                    &model.part_textures,
                    false,
                );
                for card in model.cards.iter().flat_map(|cards| &cards.0) {
                    let texture = card.texture.clone();
                    atlas.terrain.0.entry(texture).or_default().cutout = true;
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
                sources.include(
                    &def.art.textures,
                    &def.art.part_textures,
                    def.art.render == RenderLayer::Cutout,
                );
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
                atlas.terrain.0.entry(texture.clone()).or_default().cutout =
                    true;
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

/// The material determines how alpha is reduced within this texture.
#[derive(Clone, Copy, Debug, Default)]
struct TileSlot {
    index: u32,
    cutout: bool,
}

/// Terrain, icons and particles prepare individual RGBA tiles before packing their sheets.
pub(crate) trait TileFilter: Sized {
    /// Share the transfer table between filtering and face shading.
    fn linear_channels() -> &'static [f32; 256];

    /// Halve a square tile, weighting its colors by alpha.
    fn downsample(&self) -> Self;

    /// Cut a strip into its square frames, each enlarged to the given size.
    fn frames(&self, size: u32) -> impl Iterator<Item = Self>;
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
}

impl TileSlot {
    /// Preserve mask coverage only for terrain, since UI images blend their edges.
    fn downsample(self, tile: &RgbaImage) -> RgbaImage {
        let mut next = tile.downsample();
        self.preserve_coverage(tile, &mut next);
        next
    }

    /// Keep the nearest whole number of texels passing the material's 0.5 mask.
    fn preserve_coverage(self, tile: &RgbaImage, next: &mut RgbaImage) {
        if !self.cutout {
            return;
        }
        let covered = tile.pixels().filter(|p| p[3] >= 128).count();
        let mut remaining = (covered + 2) / 4;
        let mut histogram = [0_usize; 256];
        for pixel in next.pixels() {
            *histogram
                .get_mut(usize::from(pixel[3]))
                .expect("one bin per u8 alpha") += 1;
        }
        // Find the alpha where the highest-coverage samples fill the quota.
        // No sorting or auxiliary per-texel buffer is needed.
        for (cutoff, count) in (0..=u8::MAX).zip(histogram).rev() {
            if count == 0 || remaining > count {
                remaining -= count;
                continue;
            }
            // Spread ties across the image instead of retaining one solid
            // half of a checkerboard whose boxes all average to 128.
            let mut error = 0;
            for pixel in next.pixels_mut() {
                let alpha = &mut pixel[3];
                let visible = if *alpha == cutoff {
                    error += remaining;
                    let keep = error >= count;
                    error %= count;
                    keep
                } else {
                    *alpha > cutoff
                };
                // Change only samples on the wrong side of the mask.
                *alpha = if visible {
                    (*alpha).max(128)
                } else {
                    (*alpha).min(127)
                };
            }
            break;
        }
    }
}

impl Atlas {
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
    /// Deduplicate face and box assignments while preserving strip and mask requirements.
    fn include(
        &mut self,
        faces: &[TextureRef; 6],
        parts: &[Option<TextureRef>],
        cutout: bool,
    ) {
        for texture in faces.iter().chain(parts.iter().flatten()) {
            let source = self.0.entry(texture.path().to_owned()).or_default();
            source.cutout |= cutout;
            source.frames = source.frames.max(texture.frames());
        }
    }

    /// Place tall strips first, then fill the remaining column space with tiles.
    fn pack(self) -> Result<(Image, Sheet), String> {
        let mut decoded = Vec::with_capacity(self.0.len());
        let mut tile_size = 2;
        let mut total = 0;
        for (path, source) in self.0 {
            let pixels = image::open(&path)
                .map_err(|err| format!("{}: {err}", path.display()))?
                .into_rgba8();
            let (width, height) = pixels.dimensions();
            // Static images are decoded here for the first time. Reject stale strip
            // dimensions before cropping if artwork changed since pack loading.
            let count = source.frames.max(1);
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
            decoded.push((path, source, pixels, count));
        }
        decoded.sort_by_key(|entry| std::cmp::Reverse(entry.3));
        // Limit the width for very tall strips without wrapping any frame.
        let rows = (total.max(1) - 1).isqrt() + 1;
        let rows =
            rows.max(decoded.first().map_or(1, |entry| u32::from(entry.3)));
        // A power-of-two row stride keeps tile corners exact in fixed-point UVs.
        // Frame indices depend on this stride, so pad before placing any strip.
        let columns = total.div_ceil(rows).max(1).next_power_of_two();
        let mut heights = vec![0u32; columns as usize];
        let mut tiles = BTreeMap::new();
        let mut frames = Vec::with_capacity(total as usize);
        let mut used_rows = 1;
        for (path, source, pixels, count) in decoded {
            let (column, height) = heights
                .iter_mut()
                .enumerate()
                .min_by_key(|(_, h)| **h)
                .expect("at least one column");
            let index = *height * columns + column as u32;
            *height += u32::from(count);
            used_rows = used_rows.max(*height);
            let slot = TileSlot {
                index,
                cutout: source.cutout,
            };
            tiles.insert(path, slot);
            // Bring all artwork to one size before building isolated mips.
            for (row, tile) in (0..).zip(pixels.frames(tile_size)) {
                let index = index + row * columns;
                frames.push((TileSlot { index, ..slot }, tile));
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
            Sheet {
                tiles,
                grid,
                opaque,
            },
        ))
    }
}

impl TileGrid {
    /// Upload one texture with a complete chain of isolated, padded levels.
    ///
    /// Its opaque texels stay behind, since the pixels move to the GPU.
    fn pack(
        &self,
        mut decoded: Vec<(TileSlot, RgbaImage)>,
    ) -> (Image, Box<[bool]>) {
        // A 2N stride leaves N/2 texels of clamped padding on each side.
        // Stop at N=2: one more level would leave only half a texel per edge.
        let levels = self.tile_size.ilog2();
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
        // Keep close-up pixels sharp. wgpu rejects anisotropy above one
        // with nearest magnification, so use trilinear minification alone.
        image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
            mag_filter: ImageFilterMode::Nearest,
            ..ImageSamplerDescriptor::linear()
        });
        (image, opaque)
    }

    /// Rebuild each gutter from its own mip so filtering never mixes neighbors.
    fn level(
        &self,
        decoded: &mut [(TileSlot, RgbaImage)],
        size: u32,
    ) -> RgbaImage {
        let stride = size * 2;
        // Frame indices already include the full row stride.
        let mut pixels =
            RgbaImage::new(self.columns * stride, self.rows * stride);
        for (slot, tile) in decoded {
            // Each successive level halves every native tile exactly once.
            if tile.width() > size {
                *tile = slot.downsample(tile);
            }
            let x = (slot.index % self.columns) * stride;
            let y = (slot.index / self.columns) * stride;
            // A one-pixel input repeats its sole texel across the padded slot.
            let edge =
                |i: u32| i.saturating_sub(size / 2).min(tile.width() - 1);
            for v in 0..stride {
                for u in 0..stride {
                    pixels.put_pixel(
                        x + u,
                        y + v,
                        *tile.get_pixel(edge(u), edge(v)),
                    );
                }
            }
        }
        pixels
    }
}

impl AtlasLayout {
    /// Texture coordinates are stored in whole steps of this binary grid.
    pub(crate) const UV_STEPS: f32 = 65_536.;

    /// Find a sprite or an item texture, which share the sheet of the opaque blocks.
    pub(crate) fn uv(&self, path: &Path) -> UvRect {
        self.tile(RenderLayer::Opaque, path)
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
        sheet.rect(sheet.tiles.get(path).expect("registered texture").index)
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
        /// Keep the fixture independent of the shipped runtime ID order.
        fn new() -> (Self, Image) {
            // Only block faces from the validated pack enter the atlas.
            let registry =
                Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT))
                    .unwrap()
                    .blocks
                    .reordered(&[
                        "core:air".into(),
                        "base:water-fresh".into(),
                        "base:lake-ice".into(),
                    ])
                    .unwrap();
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
        let content =
            Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT)).unwrap();
        let packed = Atlas::from(&content).pack().unwrap();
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
                sheet.0.entry(path.clone()).or_default().frames = 3;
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
        let (strip, _) = Sources(BTreeMap::from([(
            path,
            Source {
                frames: 3,
                cutout: false,
            },
        )]))
        .pack()
        .unwrap();
        // The fourth slot pads the sheet without adding a frame to the strip.
        assert_eq!(strip.size().to_array(), [16, 64]);
        assert_eq!(strip.texture_descriptor.mip_level_count, 3);
        let mut bytes = strip.data.as_deref().unwrap();
        for stride in [16, 8, 4] {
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
            sources.0.insert(
                path,
                Source {
                    frames: count as u8,
                    cutout: false,
                },
            );
        }
        let (image, sheet) = sources.pack().unwrap();
        assert_eq!(sheet.tiles.len(), 2);
        for (path, slot) in &sheet.tiles {
            let count = image::image_dimensions(path).unwrap().1 / 4;
            let first =
                Vec2::from(sheet.rect(slot.index).min) * image.size().as_vec2();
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
        let registry = Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT))
            .unwrap()
            .blocks;
        let mut atlas = Atlas::from(&registry);
        // The shipped pictures have 32 pixels, and other packs may use fewer.
        let dir = tempfile::tempdir().unwrap();
        let small = dir.path().join("small.png");
        RgbaImage::from_fn(16, 32, |x, y| Rgba([x as u8, y as u8, 0, 255]))
            .save(&small)
            .unwrap();
        atlas.terrain.0.entry(small).or_default().frames = 2;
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
            let origin = Vec2::from(sheet.rect(slot.index).min);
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
        let registry = Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT))
            .unwrap()
            .blocks
            .reordered(&["core:air".into(), "base:kiln-lit".into()])
            .unwrap();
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
            tiles.insert(path, Source::default());
        }
        let (packed, _) = Sources(tiles).pack().unwrap();
        assert_eq!(packed.texture_descriptor.mip_level_count, 4);
        let mut bytes = packed.data.as_deref().unwrap();
        for stride in [32, 16, 8, 4] {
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

    /// A checkerboard forces every first-level box to tie at the mask cutoff.
    #[test]
    fn cutout_alpha_survives_mips() {
        // Exercise the cutout filter directly with a known alpha distribution.
        let tile = RgbaImage::from_fn(16, 16, |x, y| {
            if (x + y) % 2 == 0 {
                Rgba([0, 255, 0, 255])
            } else {
                Rgba([255, 0, 0, 0])
            }
        });
        let (packed, _) = TileGrid {
            columns: 1,
            rows: 1,
            tile_size: 16,
        }
        .pack(vec![(
            TileSlot {
                index: 0,
                cutout: true,
            },
            tile,
        )]);
        assert_eq!(packed.texture_descriptor.mip_level_count, 4);
        let mut bytes = &packed.data.as_deref().unwrap()[32 * 32 * 4..];
        for size in [8, 4, 2] {
            let stride = 2 * size;
            let (level, rest) = bytes.split_at(stride * stride * 4);
            // Equal-alpha ties must not turn one half into a solid rectangle.
            for y in size / 2..size + size / 2 {
                let mut covered = 0;
                for x in size / 2..size + size / 2 {
                    let offset = (y * stride + x) * 4;
                    // Invisible red must not contaminate the visible green.
                    assert_eq!(&level[offset..offset + 3], &[0, 255, 0]);
                    covered += usize::from(level[offset + 3] >= 128);
                }
                assert_eq!(covered * 2, size);
            }
            bytes = rest;
        }
    }

    /// Blended surfaces use real box averages, never the cutout coverage rule.
    #[test]
    fn blended_mips_average_in_linear_light() {
        let tile = RgbaImage::from_fn(4, 4, |x, y| {
            let gray = if x % 2 == 0 { 0 } else { 255 };
            let alpha = if y % 2 == 0 { 255 } else { 0 };
            Rgba([gray, gray, gray, alpha])
        });
        let next = TileSlot::default().downsample(&tile);
        // Half intensity in linear light encodes to 188 in sRGB.
        assert!(next.pixels().all(|p| p.0 == [188, 188, 188, 128]));
    }

    /// Report the offending file and dimensions for both invalid shape cases.
    #[test]
    fn non_square_texture_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("invalid.png");
        for (width, height) in [(4, 8), (3, 3)] {
            let atlas =
                Sources(BTreeMap::from([(path.clone(), Source::default())]));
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
        let local = Content::load(root).unwrap().blocks;
        let atlas = Atlas::from(&local);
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
        let registry = local
            .reordered(&[
                "core:air".into(),
                "base:soil-medium-grass".into(),
                "base:slab-planks".into(),
                "base:snow-layer-8".into(),
            ])
            .unwrap();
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
        assert!(slot.cutout && overlay.tint);
        assert_eq!(overlay.uv, atlas.terrain.rect(slot.index));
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

    /// The cards of an item keep their gaps at a distance, like those of plants.
    #[test]
    fn cards_of_items_are_cutouts() {
        let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
        let content = Content::load(root).unwrap();
        let atlas = Atlas::from(&content);
        let models = content
            .items
            .iter()
            .filter_map(|(_, def)| def.model.as_ref());
        let cards = models.flat_map(|model| &model.cards);
        let mut cards = cards.flat_map(|cards| &cards.0).peekable();
        assert!(cards.peek().is_some());
        assert!(cards.all(|card| atlas.terrain.0[&card.texture].cutout));
    }

    /// Check the entire expanded gutter against the source edge pixels.
    #[test]
    fn atlas_tiles_have_edge_gutters() {
        let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
        let atlas = Atlas::from(&Content::load(root).unwrap().blocks);
        let PackedAtlas {
            terrain: packed,
            layout: atlas,
            ..
        } = atlas.pack().unwrap();
        for (path, &slot) in &atlas.terrain.tiles {
            let tile = image::open(path).unwrap().into_rgba8();
            let rect = atlas.terrain.rect(slot.index);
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
                    assert_eq!(
                        packed.pixel_bytes(pixel.extend(0)).unwrap(),
                        tile.get_pixel(source.x, source.y).0
                    );
                }
            }
        }
    }

    /// Aliased slots and out-of-range UVs corrupt face textures.
    #[test]
    fn atlas_uv_rects_distinct_and_in_unit_square() {
        let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
        let registry = Content::load(root).expect("shipped content").blocks;
        // Validate the final UVs after the source dimensions are known.
        let atlas = Atlas::from(&registry);
        let atlas = atlas.pack().unwrap().layout;
        let mut previous = Vec::<UvRect>::new();
        for &slot in atlas.terrain.tiles.values() {
            let rect = atlas.terrain.rect(slot.index);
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
