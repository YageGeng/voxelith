use std::{collections::BTreeMap, path::PathBuf};

use bevy::{
    asset::RenderAssetUsages,
    color::{ColorToComponents, ColorToPacked, LinearRgba, Srgba},
    image::{ImageFilterMode, ImageSampler, ImageSamplerDescriptor},
    prelude::{Image, Vec3},
};
use image::{Rgba, RgbaImage};
use voxelith_core::{BlockRegistry, Content, RenderLayer};
use voxelith_mesh::{MeshBlock, MeshOverlay, UvRect};

pub struct Atlas {
    tiles: BTreeMap<PathBuf, TileSlot>,
    side: u32,
    fluid: Option<PathBuf>,
}

/// Fluid UVs depend on the frame count decoded from the registry strip.
#[derive(Debug)]
pub struct AtlasLayout {
    tiles: BTreeMap<PathBuf, TileSlot>,
    side: u32,
    pub frames: u32,
}

#[derive(Debug)]
pub struct PackedAtlas {
    pub terrain: Image,
    pub fluid: Option<Image>,
    pub layout: AtlasLayout,
}

/// Both the square atlas and the one-column strip use identically padded slots.
struct TileGrid {
    columns: u32,
    rows: u32,
    tile_size: u32,
}

impl From<&Content> for Atlas {
    /// Include cutout sprites without duplicating any of the block face tiles.
    fn from(content: &Content) -> Self {
        let mut atlas = Self::from(&content.blocks);
        for (_, item) in content
            .items
            .iter()
            .filter(|(_, item)| item.block.is_none())
        {
            let index = atlas.tiles.len() as u32;
            atlas
                .tiles
                .entry(item.texture.clone())
                .or_insert(TileSlot {
                    index,
                    cutout: true,
                })
                .cutout = true;
        }
        atlas.side = (atlas.tiles.len() as u32).saturating_sub(1).isqrt() + 1;
        atlas
    }
}

impl From<&BlockRegistry> for Atlas {
    /// Allocate a single slot for each texture referenced by the local packs.
    fn from(registry: &BlockRegistry) -> Self {
        let mut tiles = BTreeMap::new();
        let mut fluid = None;
        for (_, def) in registry.iter().skip(1) {
            // The registry has validated a single shared strip across all fluid faces.
            if def.fluid && fluid.is_none() {
                fluid = Some(def.textures[0].clone());
            }
            // Keep cutout overlays in the atlas even on a fluid base.
            let base = def
                .textures
                .iter()
                .filter(|_| !def.fluid)
                .map(|path| (path, def.render == RenderLayer::Cutout));
            let overlay =
                def.overlay.as_ref().map(|layer| (&layer.texture, true));
            for (path, cutout) in base.chain(overlay) {
                let index = tiles.len() as u32;
                tiles
                    .entry(path.clone())
                    .or_insert(TileSlot { index, cutout })
                    .cutout |= cutout;
            }
        }
        // Reserve at least one tile even when the only registered block is air.
        let side = (tiles.len() as u32).saturating_sub(1).isqrt() + 1;
        Self { tiles, side, fluid }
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

impl TileSlot {
    /// Box-filter a single unpadded tile in linear light with straight-alpha output.
    fn downsample(self, tile: &RgbaImage) -> RgbaImage {
        let size = tile.width() / 2;
        let mut next = RgbaImage::from_fn(size, size, |x, y| {
            let mut rgb = Vec3::ZERO;
            let mut alpha = 0.;
            for v in 2 * y..2 * y + 2 {
                for u in 2 * x..2 * x + 2 {
                    let color = LinearRgba::from(Srgba::from_u8_array(
                        tile.get_pixel(u, v).0,
                    ));
                    rgb += color.to_vec3() * color.alpha;
                    alpha += color.alpha;
                }
            }
            // Transparent PNG texels often contain black or unrelated RGB.
            if alpha == 0. {
                return Rgba([0; 4]);
            }
            let mut color = LinearRgba::from_vec3(rgb / alpha);
            color.alpha = alpha * 0.25;
            Rgba(Srgba::from(color).to_u8_array())
        });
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
    /// Pack registry artwork at its native resolution, keeping fluids separate.
    pub fn pack(self) -> Result<PackedAtlas, String> {
        let mut decoded = Vec::with_capacity(self.tiles.len());
        let mut tile_size = None;
        for (path, &slot) in &self.tiles {
            let tile = image::open(path)
                .map_err(|err| format!("{}: {err}", path.display()))?
                .into_rgba8();
            let (width, height) = tile.dimensions();
            if !width.is_power_of_two() || width != height {
                return Err(format!(
                    "{}: expected a square texture with power-of-two sides, got {width}x{height}",
                    path.display()
                ));
            }
            // A single native stride keeps every tile aligned at every mip.
            let expected = tile_size.get_or_insert(width);
            if width != *expected {
                return Err(format!(
                    "{}: expected {expected}x{expected} atlas tile, got {width}x{height}",
                    path.display()
                ));
            }
            decoded.push((slot, tile));
        }
        let terrain = TileGrid {
            columns: self.side,
            rows: self.side,
            // Empty and single-pixel atlases still need integral gutters.
            tile_size: tile_size.unwrap_or(2).max(2),
        }
        .pack(decoded);
        // Derive UV stride and the shader loop length from the same validated strip.
        let (fluid, frames) = if let Some(path) = &self.fluid {
            let pixels = image::open(path)
                .map_err(|err| format!("{}: {err}", path.display()))?
                .into_rgba8();
            let (width, height) = pixels.dimensions();
            if !width.is_power_of_two() || !height.is_multiple_of(width) {
                return Err(format!(
                    "{}: expected a vertical strip of square power-of-two frames, got {width}x{height}",
                    path.display()
                ));
            }
            let count = height / width;
            (Some(TileGrid::strip(pixels, count)), count)
        } else {
            (None, 1)
        };
        Ok(PackedAtlas {
            terrain,
            fluid,
            layout: AtlasLayout {
                tiles: self.tiles,
                side: self.side,
                frames,
            },
        })
    }
}

impl TileGrid {
    /// Split before filtering so no mip ever samples another animation frame.
    fn strip(pixels: RgbaImage, count: u32) -> Image {
        let size = pixels.width();
        let frames = (0..count)
            .map(|index| {
                let frame = image::imageops::crop_imm(
                    &pixels,
                    0,
                    index * size,
                    size,
                    size,
                )
                .to_image();
                (
                    TileSlot {
                        index,
                        cutout: false,
                    },
                    frame,
                )
            })
            .collect();
        TileGrid {
            columns: 1,
            rows: count,
            tile_size: size.max(2),
        }
        .pack(frames)
    }

    /// Upload one texture with a complete chain of isolated, padded levels.
    fn pack(&self, mut decoded: Vec<(TileSlot, RgbaImage)>) -> Image {
        // A 2N stride leaves N/2 texels of clamped padding on each side.
        // Stop at N=2: one more level would leave only half a texel per edge.
        let levels = self.tile_size.ilog2();
        let base = self.level(&mut decoded, self.tile_size);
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
        image
    }

    /// Rebuild each gutter from its own mip so filtering never mixes neighbors.
    fn level(
        &self,
        decoded: &mut [(TileSlot, RgbaImage)],
        size: u32,
    ) -> RgbaImage {
        let stride = size * 2;
        // A strip has one column and one row per frame.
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
    /// Resolve both standalone sprites and block faces against the same padded slots.
    pub(crate) fn uv(&self, path: &PathBuf) -> UvRect {
        self.rect(self.tiles.get(path).expect("local texture").index)
    }

    /// Map the server's subset of local definitions to the packed tile slots.
    pub fn tables(&self, registry: &BlockRegistry) -> BlockTables {
        // Air never emits faces, but must still occupy row zero.
        let mut blocks = Vec::with_capacity(registry.len());
        blocks.push(None);
        for (_, def) in registry.iter().skip(1) {
            // Reordering block IDs preserves local map IDs and face masks.
            let full = def.shape.is_full();
            // Resolve both layers against the same slots after ID negotiation.
            let uv = |path: &PathBuf| self.uv(path);
            let overlay = def.overlay.as_ref().map(|o| MeshOverlay {
                faces: o.faces,
                uv: uv(&o.texture),
                tint: o.tint,
            });
            // The fluid shader offsets the middle half of the first padded frame.
            let uvs = if def.fluid {
                let frames = self.frames as f32;
                [UvRect {
                    min: [0.25, 0.25 / frames],
                    max: [0.75, 0.75 / frames],
                }; 6]
            } else {
                def.textures.each_ref().map(uv)
            };
            blocks.push(Some(
                MeshBlock::builder()
                    .layer(def.render)
                    // Mesh jobs share this table, so keep coverage on the shape.
                    .shape(def.shape.clone())
                    .occluder(def.solid && full)
                    .light_opacity(def.light_opacity)
                    .random_rotation(def.random_rotation)
                    .overlay(overlay)
                    .tint(def.tint)
                    .uvs(uvs)
                    .build(),
            ));
        }
        BlockTables { blocks }
    }

    /// Return normalized bounds for one packed texture.
    fn rect(&self, tile: u32) -> UvRect {
        // Each tile spans the middle half of its slot at every resolution.
        let x = (tile % self.side) as f32;
        let y = (tile / self.side) as f32;
        let side = self.side as f32;
        UvRect {
            min: [(x + 0.25) / side, (y + 0.25) / side],
            max: [(x + 0.75) / side, (y + 0.75) / side],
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
                packed.fluid.unwrap(),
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

    /// Every mip must isolate even the gutters of adjacent animation frames.
    #[test]
    fn fluid_frame_mips_are_isolated() {
        let colors = [[255, 0, 0, 180], [0, 255, 0, 90], [0, 0, 255, 210]];
        // Distinct solid frames reveal any cross-frame filtering.
        let pixels =
            RgbaImage::from_fn(8, 24, |_, y| Rgba(colors[(y / 8) as usize]));
        let strip = TileGrid::strip(pixels, 3);
        assert_eq!(strip.size().to_array(), [16, 48]);
        assert_eq!(strip.texture_descriptor.mip_level_count, 3);
        let mut bytes = strip.data.as_deref().unwrap();
        for stride in [16, 8, 4] {
            for color in colors {
                let (frame, rest) = bytes.split_at(stride * stride * 4);
                assert!(frame.as_chunks::<4>().0.iter().all(|p| *p == color));
                bytes = rest;
            }
        }
        assert!(bytes.is_empty());
    }

    /// Derive water mesh UVs from the actual frame count in the base pack.
    #[test]
    fn fluid_layer_and_frame_uv() {
        let (shore, strip) = Shore::new();
        assert_eq!(shore.atlas.frames, 32);
        assert_eq!(strip.height(), 32 * strip.width());
        assert_eq!(shore.atlas.tiles.len(), 1);
        let meshes = shore.mesh(false);
        assert_eq!(meshes[RenderLayer::Translucent].face_count(), 0);
        let water = &meshes[RenderLayer::Fluid];
        assert_eq!(water.face_count(), 6);
        assert!(water.uvs.iter().all(|&[u, v]| (0.25..=0.75).contains(&u)
            && (0.25 / 32.0..=0.75 / 32.0).contains(&v)));
    }

    /// The opaque ice bottom and the inset water top must both survive culling.
    #[test]
    fn water_under_ice_lowered_no_shared_plane() {
        let (shore, _) = Shore::new();
        let meshes = shore.mesh(true);
        let water = &meshes[RenderLayer::Fluid];
        let ice = &meshes[RenderLayer::Opaque];
        assert_eq!(ice.face_count(), 6);
        assert_eq!(water.face_count(), 6);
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
            tiles.insert(
                path,
                TileSlot {
                    index: index as u32,
                    ..TileSlot::default()
                },
            );
        }
        let atlas = Atlas {
            tiles,
            side: 2,
            fluid: None,
        };
        let packed = atlas.pack().unwrap().terrain;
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
        let packed = TileGrid {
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
            let atlas = Atlas {
                tiles: BTreeMap::from([(path.clone(), TileSlot::default())]),
                side: 1,
                fluid: None,
            };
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
        let slot = atlas.tiles[&path];
        assert!(slot.cutout && overlay.tint);
        assert_eq!(overlay.uv, atlas.rect(slot.index));
        assert!(!soil.uvs.contains(&overlay.uv));
        for (rect, path) in soil
            .uvs
            .iter()
            .zip(&registry.def(BlockId(1)).unwrap().textures)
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
        let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
        let atlas = Atlas::from(&Content::load(root).unwrap().blocks);
        let PackedAtlas {
            terrain: packed,
            layout: atlas,
            ..
        } = atlas.pack().unwrap();
        for (path, &slot) in &atlas.tiles {
            let tile = image::open(path).unwrap().into_rgba8();
            let rect = atlas.rect(slot.index);
            let size = packed.size().as_vec2();
            let start = (Vec2::from(rect.min) * size).round().as_ivec2();
            let end = (Vec2::from(rect.max) * size).round().as_ivec2();
            // Derive the expected bounds from the shipped source image.
            let width = tile.width() as i32;
            assert_eq!(end - start, IVec2::splat(width));
            let gutter = width / 2;
            for y in -gutter..width + gutter {
                for x in -gutter..width + gutter {
                    let offset = IVec2::new(x, y);
                    let pixel = (start + offset).as_uvec2();
                    let source = offset
                        .clamp(IVec2::ZERO, IVec2::splat(width - 1))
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
        for &slot in atlas.tiles.values() {
            let rect = atlas.rect(slot.index);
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
