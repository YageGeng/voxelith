use std::{collections::BTreeMap, path::PathBuf};

use bevy::{asset::RenderAssetUsages, image::ImageSampler, prelude::Image};
use image::RgbaImage;
use voxelith_core::BlockRegistry;
use voxelith_mesh::{MeshBlock, UvRect};

pub struct Atlas {
    tiles: BTreeMap<PathBuf, u32>,
    side: u32,
}

impl From<&BlockRegistry> for Atlas {
    /// Allocate a single slot for each texture referenced by the local packs.
    fn from(registry: &BlockRegistry) -> Self {
        let mut tiles = BTreeMap::new();
        for (_, def) in registry.iter().skip(1) {
            // Built-in air has no texture files.
            for path in &def.textures {
                let next = tiles.len() as u32;
                tiles.entry(path.clone()).or_insert(next);
            }
        }
        // Reserve at least one tile even when the only registered block is air.
        let side = (tiles.len() as u32).saturating_sub(1).isqrt() + 1;
        Self { tiles, side }
    }
}

/// Worker inputs follow the negotiated ID order, independent of packing order.
pub struct BlockTables {
    /// Keep culling and texture data together so each ID needs one lookup.
    pub blocks: Vec<Option<MeshBlock>>,
}

impl Atlas {
    const TILE: u32 = 32;
    // Nearest sampling can cross a tile edge at oblique viewing angles.
    const GUTTER: u32 = 2;
    const STRIDE: u32 = Self::TILE + 2 * Self::GUTTER;

    /// Decode each PNG once and upload one sRGB level with nearest sampling.
    pub fn pack(&self) -> Result<Image, String> {
        let size = self.side * Self::STRIDE;
        let mut pixels = RgbaImage::new(size, size);
        for (path, &slot) in &self.tiles {
            let tile = image::open(path)
                .map_err(|err| format!("{}: {err}", path.display()))?;
            if (tile.width(), tile.height()) != (Self::TILE, Self::TILE) {
                return Err(format!(
                    "{}: expected a 32x32 texture",
                    path.display()
                ));
            }
            let tile = tile.into_rgba8();
            let x = (slot % self.side) * Self::STRIDE;
            let y = (slot / self.side) * Self::STRIDE;
            // Clamp both axes so corner samples get the same protection.
            let edge =
                |i: u32| i.saturating_sub(Self::GUTTER).min(Self::TILE - 1);
            for v in 0..Self::STRIDE {
                for u in 0..Self::STRIDE {
                    pixels.put_pixel(
                        x + u,
                        y + v,
                        *tile.get_pixel(edge(u), edge(v)),
                    );
                }
            }
        }
        let mut image = Image::from_dynamic(
            pixels.into(),
            true,
            RenderAssetUsages::RENDER_WORLD,
        );
        image.sampler = ImageSampler::nearest();
        Ok(image)
    }

    /// Map the server's subset of local definitions to the packed tile slots.
    pub fn tables(&self, registry: &BlockRegistry) -> BlockTables {
        // Air never emits faces, but must still occupy row zero.
        let mut blocks = Vec::with_capacity(registry.len());
        blocks.push(None);
        for (_, def) in registry.iter().skip(1) {
            // Reordering block IDs preserves local map IDs and face masks.
            blocks.push(Some(
                MeshBlock::builder()
                    .layer(def.render)
                    .fluid(def.fluid)
                    .tint(def.tint)
                    .uvs(def.textures.each_ref().map(|path| {
                        self.rect(*self.tiles.get(path).expect("local texture"))
                    }))
                    .build(),
            ));
        }
        BlockTables { blocks }
    }

    /// Return normalized bounds for one packed texture.
    fn rect(&self, tile: u32) -> UvRect {
        // Map the face to the original 32 pixels, excluding the padding.
        let x = tile % self.side * Self::STRIDE + Self::GUTTER;
        let y = tile / self.side * Self::STRIDE + Self::GUTTER;
        let side = (self.side * Self::STRIDE) as f32;
        UvRect {
            min: [x as f32 / side, y as f32 / side],
            max: [
                (x + Self::TILE) as f32 / side,
                (y + Self::TILE) as f32 / side,
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::math::{IVec2, Vec2};
    use std::path::Path;
    use voxelith_core::{BlockId, RenderLayer};

    /// The server can assign a grass soil ID one even though the local pack does not.
    #[test]
    fn reordered_faces_point_to_their_packed_pixels() {
        let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
        let local = BlockRegistry::load(root).unwrap();
        let atlas = Atlas::from(&local);
        let image = atlas.pack().unwrap();
        assert_eq!(image.texture_descriptor.mip_level_count, 1);
        assert_eq!(image.sampler, ImageSampler::nearest());
        let registry = local
            .reordered(&["core:air".into(), "base:soil-medium-grass".into()])
            .unwrap();
        let tables = atlas.tables(&registry);
        // Air stays invisible even though its definition defaults to opaque.
        assert!(tables.blocks[0].is_none());
        let soil = tables.blocks[1].unwrap();
        assert_eq!(soil.layer, RenderLayer::Opaque);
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

    /// Check both rings, including corners, against the source edge pixels.
    #[test]
    fn atlas_tiles_have_edge_gutters() {
        let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
        let atlas = Atlas::from(&BlockRegistry::load(root).unwrap());
        let packed = atlas.pack().unwrap();
        for (path, &slot) in &atlas.tiles {
            let tile = image::open(path).unwrap().into_rgba8();
            let rect = atlas.rect(slot);
            let size = packed.size().as_vec2();
            let start = (Vec2::from(rect.min) * size).round().as_ivec2();
            let end = (Vec2::from(rect.max) * size).round().as_ivec2();
            assert_eq!(end - start, IVec2::splat(32));
            for y in -2..34 {
                for x in -2..34 {
                    let offset = IVec2::new(x, y);
                    let pixel = (start + offset).as_uvec2();
                    let source =
                        offset.clamp(IVec2::ZERO, IVec2::splat(31)).as_uvec2();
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
        let registry = BlockRegistry::load(root).expect("shipped content");
        let atlas = Atlas::from(&registry);
        let mut previous = Vec::<UvRect>::new();
        for &slot in atlas.tiles.values() {
            let rect = atlas.rect(slot);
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
