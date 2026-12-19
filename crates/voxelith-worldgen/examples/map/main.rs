//! Render the actual generated surface. Size is in pixels and step in blocks.
use std::{
    error::Error,
    path::{Path, PathBuf},
    thread,
};

use clap::Parser;
use glam::IVec2;
use image::{Rgb, RgbImage};
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockId, BlockRegistry, CHUNK_SIZE, ChunkStorage, Content, LocalIndex,
};
use voxelith_worldgen::{Generator, WorldGenConfig};

#[derive(Parser, TypedBuilder)]
struct Map {
    #[arg(long, default_value_t = 1, allow_hyphen_values = true)]
    seed: i64,
    #[arg(long, default_value_t = 0, allow_hyphen_values = true)]
    x: i32,
    #[arg(long, default_value_t = 0, allow_hyphen_values = true)]
    z: i32,
    #[arg(long,value_parser=clap::value_parser!(u32).range(1..))]
    size: u32,
    /// Override the pixel width for long latitude strips.
    #[arg(long,value_parser=clap::value_parser!(u32).range(1..))]
    #[builder(default)]
    width: Option<u32>,
    #[arg(long,default_value_t=1,value_parser=clap::value_parser!(i32).range(1..))]
    step: i32,
    #[arg(long)]
    out: PathBuf,
}

#[derive(Clone, Copy)]
struct Pixel {
    height: i32,
    block: BlockId,
    root: bool,
}

impl Pixel {
    /// Look through the canopy and remember trunk locations while sampling relief.
    fn sample(
        chunks: &[ChunkStorage],
        x: u8,
        z: u8,
        trees: &[(BlockId, BlockId)],
    ) -> Self {
        let mut root = false;
        for (layer, chunk) in chunks.iter().enumerate().rev() {
            if matches!(chunk, ChunkStorage::Uniform(BlockId::AIR)) {
                continue;
            }
            for y in (0..CHUNK_SIZE as u8).rev() {
                let block = chunk.get(LocalIndex::new(x, y, z));
                if block == BlockId::AIR
                    || trees.iter().any(|&(_, leaves)| leaves == block)
                {
                    continue;
                }
                if trees.iter().any(|&(log, _)| log == block) {
                    root = true;
                    continue;
                }
                return Self {
                    root,
                    height: layer as i32 * CHUNK_SIZE + i32::from(y),
                    block,
                };
            }
        }
        Self {
            height: 0,
            block: BlockId::AIR,
            root: false,
        }
    }

    /// Highlight northwest slopes, with subtle contours at eight-block intervals.
    #[expect(
        clippy::cast_sign_loss,
        reason = "the minimum light multiplier is positive"
    )]
    fn shade(
        self,
        west: Self,
        north: Self,
        step: i32,
        color: [u8; 3],
    ) -> Rgb<u8> {
        // Keep a one-pixel root marker independent of slope and contour shading.
        if self.root {
            return Rgb([8, 55, 29]);
        }
        let slope =
            (2 * self.height - west.height - north.height) as f32 / step as f32;
        let elevation = (self.height - voxelith_core::SEA_LEVEL).max(0) as f32;
        let contour = if self.height % 8 == 0 { 0.055 } else { 0.0 };
        let light = 1.0 + 0.002 * elevation - contour
            + (0.19 * slope).clamp(-0.48, 0.46);
        Rgb(color.map(|v| (f32::from(v) * light).round() as u8))
    }
}

impl Map {
    /// Pair each pixel index with its stepped world coordinate along one axis.
    fn axis(&self, start: i32, count: u32) -> Vec<(usize, i32)> {
        (0..count)
            .map(|i| (i as usize, start + i as i32 * self.step))
            .collect()
    }

    /// Rasterize disjoint row bands, then shade across band and chunk boundaries.
    #[expect(
        clippy::indexing_slicing,
        reason = "row and column indices are enumerated from the image dimensions"
    )]
    fn render(
        &self,
        world: &Generator,
        trees: &[(BlockId, BlockId)],
        colors: &[[u8; 3]],
    ) -> RgbImage {
        let width = self.width.unwrap_or(self.size);
        let xs = self.axis(self.x, width);
        let zs = self.axis(self.z, self.size);
        let mut pixels = vec![
            Pixel {
                height: 0,
                block: BlockId::AIR,
                root: false,
            };
            xs.len() * zs.len()
        ];
        let workers = thread::available_parallelism().map_or(1, usize::from);
        let rows = zs.len().div_ceil(workers);
        let same_chunk = |a: &(usize, i32), b: &(usize, i32)| {
            a.1.div_euclid(CHUNK_SIZE) == b.1.div_euclid(CHUNK_SIZE)
        };
        thread::scope(|scope| {
            for (band, lines) in
                pixels.chunks_mut(rows * xs.len()).zip(zs.chunks(rows))
            {
                let xs = &xs;
                scope.spawn(move || {
                    for z_group in lines.chunk_by(same_chunk) {
                        for x_group in xs.chunk_by(same_chunk) {
                            let pos = IVec2::new(x_group[0].1, z_group[0].1)
                                .div_euclid(IVec2::splat(CHUNK_SIZE));
                            let chunks = world.generate_column(pos);
                            for &(row, z) in z_group {
                                for &(col, x) in x_group {
                                    let index =
                                        (row - lines[0].0) * xs.len() + col;
                                    band[index] = Pixel::sample(
                                        &chunks,
                                        x.rem_euclid(CHUNK_SIZE) as u8,
                                        z.rem_euclid(CHUNK_SIZE) as u8,
                                        trees,
                                    );
                                }
                            }
                        }
                    }
                });
            }
        });
        RgbImage::from_fn(width, self.size, |x, z| {
            let at =
                |x: u32, z: u32| pixels[z as usize * xs.len() + x as usize];
            let p = at(x, z);
            p.shade(
                at(x.saturating_sub(1), z),
                at(x, z.saturating_sub(1)),
                self.step,
                colors[usize::from(p.block.0)],
            )
        })
    }
}

/// Resolve the palette once from the bundled registry and save a north-up PNG.
fn main() -> Result<(), Box<dyn Error>> {
    let args = Map::parse();
    let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
    // Resolve the same block IDs as a full game session.
    let registry = Content::load(root)?.blocks;
    let config = WorldGenConfig::load(root, &registry)?;
    // Use pack IDs so the preview also recognizes newly configured species.
    let trees: Vec<_> = config.tree_blocks().collect();
    let world = Generator::new(
        args.seed,
        voxelith_core::WorldBorder::DEFAULT_RADIUS,
        config,
    );
    let colors: Vec<_> = registry
        .iter()
        .map(|(_, def)| match def.code.as_str() {
            "core:air" => [23, 28, 35],
            "base:water-salt" => [35, 91, 151],
            "base:water-fresh" => [65, 146, 196],
            "base:ice" | "base:snow" => [235, 245, 252],
            "base:sand" => [235, 207, 127],
            "base:soil-high" | "base:soil-high-grass" => [53, 125, 64],
            "base:soil-medium" | "base:soil-medium-grass" => [107, 162, 78],
            "base:soil-low" | "base:soil-low-grass" => [166, 186, 105],
            _ => [136, 137, 140],
        })
        .collect();
    args.render(&world, &trees, &colors)
        .save_with_format(&args.out, image::ImageFormat::Png)?;
    Ok(())
}
