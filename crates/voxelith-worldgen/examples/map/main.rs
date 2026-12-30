//! Render the actual generated surface. Size is in pixels and step in blocks.
use std::{
    error::Error,
    fs::File,
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
    thread,
};

use clap::Parser;
use glam::IVec2;
use image::{Rgb, RgbImage};
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockId, BlockRegistry, CHUNK_SIZE, COLUMN_CELLS, ChunkCells, ChunkStorage,
    ColumnPos, Content, LocalIndex,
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
    /// Write an SVG key for the surface and root block codes in this PNG.
    #[arg(long)]
    #[builder(default)]
    legend: Option<PathBuf>,
}

/// Resolve the registry once so canopy and ground-cover checks stay cheap.
struct Palette<'a> {
    blocks: Vec<Paint<'a>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Cover,
    Root,
    Surface,
}

struct Paint<'a> {
    code: &'a str,
    kind: Kind,
    color: [u8; 3],
}

impl<'a> Palette<'a> {
    /// Classify generated blocks using the same tree IDs and attachments as the pack.
    fn new(registry: &'a BlockRegistry, config: &WorldGenConfig) -> Self {
        let trees: Vec<_> = config.tree_blocks().collect();
        let blocks = registry
            .iter()
            .map(|(id, def)| {
                let kind = if trees.iter().any(|&[log, ..]| log == id) {
                    Kind::Root
                } else if def.fluid {
                    // Water and solid ground both stop the surface scan.
                    Kind::Surface
                } else if !def.solid
                    || def.support.is_some()
                    || trees.iter().any(|[_, crown @ ..]| crown.contains(&id))
                {
                    // Even solid cacti and loose items must reveal the bed below.
                    Kind::Cover
                } else {
                    Kind::Surface
                };
                let color = match def.code.as_str() {
                    "core:air" => [23, 28, 35],
                    "base:water-salt" => [35, 91, 151],
                    "base:water-fresh" => [65, 158, 202],
                    "base:ice" => [184, 220, 237],
                    "base:lake-ice" => [147, 193, 224],
                    "base:snow" => [240, 246, 250],
                    "base:sand" => [235, 207, 127],
                    "base:sand-red" => [212, 113, 68],
                    "base:gravel" => [146, 141, 132],
                    // Steep exposures can show bedrock instead of a soil layer.
                    "base:andesite" => [134, 136, 139],
                    "base:basalt" => [75, 75, 84],
                    "base:granite" => [158, 130, 125],
                    "base:limestone" => [201, 198, 174],
                    "base:rock-salt" => [236, 226, 232],
                    "base:sandstone" => [201, 162, 112],
                    "base:slate" => [94, 106, 121],
                    // Walls of old buildings stand out from the rock around them.
                    "base:weathered-bricks-andesite" => [112, 60, 120],
                    "base:weathered-bricks-basalt" => [130, 40, 110],
                    "base:weathered-bricks-granite" => [190, 70, 150],
                    "base:weathered-bricks-limestone" => [214, 60, 90],
                    "base:weathered-bricks-sandstone" => [225, 90, 40],
                    "base:weathered-bricks-slate" => [150, 60, 170],
                    "base:bony-soil" => [226, 214, 190],
                    "base:soil-high-grass" => [53, 125, 64],
                    "base:soil-medium-grass" => [107, 162, 78],
                    "base:soil-low-grass" => [182, 188, 101],
                    "base:soil-poor-grass" => [204, 200, 128],
                    "base:soil-high" => [100, 73, 51],
                    "base:soil-medium" => [144, 100, 66],
                    "base:soil-low" => [180, 145, 90],
                    "base:soil-poor" => [204, 176, 122],
                    "base:soil-tundra" => [174, 161, 144],
                    "base:podzol" => [142, 95, 76],
                    "base:peat" => [89, 61, 71],
                    "base:mud" => [112, 102, 70],
                    "base:clay-soil-grass" => [120, 144, 176],
                    "base:clay-soil" => [92, 116, 156],
                    // Saturated markers stay distinct from the shaded ground.
                    "base:log-oak" => [13, 59, 23],
                    "base:log-birch" => [255, 252, 196],
                    "base:log-pine" => [23, 37, 77],
                    "base:log-spruce" => [0, 220, 198],
                    "base:log-acacia" => [170, 36, 23],
                    "base:log-jungle" => [209, 249, 36],
                    "base:log-willow" => [255, 184, 44],
                    "base:log-mangrove" => [252, 117, 179],
                    _ => [136, 137, 140],
                };
                Paint {
                    code: &def.code,
                    kind,
                    color,
                }
            })
            .collect();
        Self { blocks }
    }

    /// Look through all logs and canopies. Only the generator can identify a tree origin.
    fn sample(
        &self,
        chunks: &[ChunkCells],
        x: u8,
        z: u8,
        root: Option<BlockId>,
    ) -> Pixel {
        for (layer, chunk) in chunks.iter().enumerate().rev() {
            if matches!(*chunk.storage, ChunkStorage::Uniform(BlockId::AIR)) {
                continue;
            }
            for y in (0..CHUNK_SIZE as u8).rev() {
                let block = chunk.get(LocalIndex::new(x, y, z));
                let paint = self
                    .blocks
                    .get(usize::from(block.0))
                    .expect("registered block");
                if paint.kind == Kind::Surface {
                    return Pixel {
                        height: layer as i32 * CHUNK_SIZE + i32::from(y),
                        block,
                        root,
                    };
                }
            }
        }
        Pixel::EMPTY
    }

    /// Draw the key separately so every PNG pixel retains its world coordinate.
    fn legend(&self, mut out: impl Write, pixels: &[Pixel]) -> io::Result<()> {
        let mut seen = vec![false; self.blocks.len()];
        for pixel in pixels {
            let id = pixel.root.unwrap_or(pixel.block);
            *seen.get_mut(usize::from(id.0)).expect("registered pixel") = true;
        }
        let height = 112 + 26 * seen.iter().filter(|&&v| v).count();
        writeln!(
            out,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="288" height="{height}" font-family="monospace" font-size="15">"#
        )?;
        writeln!(
            out,
            r##"<rect width="100%" height="100%" fill="#f5f6f2"/>"##
        )?;
        let mut y = 0;
        for (title, roots) in [("Surface", false), ("Tree roots", true)] {
            y += 38;
            writeln!(
                out,
                r#"<text x="18" y="{y}" font-weight="bold">{title}</text>"#
            )?;
            for (paint, &used) in self.blocks.iter().zip(&seen) {
                if !used || (paint.kind == Kind::Root) != roots {
                    continue;
                }
                let [r, g, b] = paint.color;
                y += 26;
                writeln!(
                    out,
                    r##"<rect x="18" y="{}" width="20" height="16" fill="#{r:02x}{g:02x}{b:02x}" stroke="#c7ccc7"/><text x="49" y="{y}">{}</text>"##,
                    y - 13,
                    paint
                        .code
                        .replace('&', "&amp;")
                        .replace('<', "&lt;")
                        .replace('>', "&gt;")
                )?;
            }
        }
        writeln!(out, "</svg>")?;
        out.flush()
    }
}

#[derive(Clone, Copy)]
struct Pixel {
    height: i32,
    block: BlockId,
    root: Option<BlockId>,
}

impl Pixel {
    const EMPTY: Self = Self {
        height: 0,
        block: BlockId::AIR,
        root: None,
    };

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
        if self.root.is_some() {
            return Rgb(color);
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
        palette: &Palette<'_>,
    ) -> io::Result<RgbImage> {
        let width = self.width.unwrap_or(self.size);
        let xs = self.axis(self.x, width);
        let zs = self.axis(self.z, self.size);
        let mut pixels = vec![Pixel::EMPTY; xs.len() * zs.len()];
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
                            let chunks = world.generate_column(ColumnPos(pos));
                            // A giant has four shafts and mangroves have many grounded feet.
                            // Index origins once per column so stepped samples remain exact.
                            let mut roots = [None; COLUMN_CELLS];
                            for (origin, log) in
                                world.tree_roots(ColumnPos(pos))
                            {
                                roots[origin.local().column()] = Some(log);
                            }
                            for &(row, z) in z_group {
                                for &(col, x) in x_group {
                                    let index =
                                        (row - lines[0].0) * xs.len() + col;
                                    let x = x.rem_euclid(CHUNK_SIZE) as u8;
                                    let z = z.rem_euclid(CHUNK_SIZE) as u8;
                                    band[index] = palette.sample(
                                        &chunks,
                                        x,
                                        z,
                                        roots[LocalIndex::column_index(x, z)],
                                    );
                                }
                            }
                        }
                    }
                });
            }
        });
        // Report only sampled colors and use the same palette for both outputs.
        if let Some(path) = &self.legend {
            palette.legend(BufWriter::new(File::create(path)?), &pixels)?;
        }
        Ok(RgbImage::from_fn(width, self.size, |x, z| {
            let at =
                |x: u32, z: u32| pixels[z as usize * xs.len() + x as usize];
            let p = at(x, z);
            p.shade(
                at(x.saturating_sub(1), z),
                at(x, z.saturating_sub(1)),
                self.step,
                palette.blocks[usize::from(p.root.unwrap_or(p.block).0)].color,
            )
        }))
    }
}

/// Resolve the palette once from the bundled registry and save a north-up PNG.
fn main() -> Result<(), Box<dyn Error>> {
    let args = Map::parse();
    // A shared path would silently replace the newly written key with the PNG.
    if args.legend.as_ref() == Some(&args.out) {
        return Err("--legend and --out require distinct files".into());
    }
    let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
    // Resolve the same block IDs as a full game session.
    let registry = Content::load(root)?.blocks;
    let config = WorldGenConfig::load(root, &registry)?;
    // Keep map colors and the optional key tied to the same resolved IDs.
    let palette = Palette::new(&registry, &config);
    let world = Generator::new(
        args.seed,
        voxelith_core::WorldBorder::DEFAULT_RADIUS,
        config,
    );
    args.render(&world, &palette)?
        .save_with_format(&args.out, image::ImageFormat::Png)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bundled blocks beside the terrain rules that refer to them.
    struct Bundled {
        registry: BlockRegistry,
        config: WorldGenConfig,
    }

    impl Bundled {
        /// Resolve the pack like the preview itself.
        fn load() -> Self {
            let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
            let registry = Content::load(root).expect("bundled blocks").blocks;
            let config =
                WorldGenConfig::load(root, &registry).expect("terrain");
            Self { registry, config }
        }

        /// Color every block of the pack.
        fn palette(&self) -> Palette<'_> {
            Palette::new(&self.registry, &self.config)
        }
    }

    /// Plants and floating pads must reveal the material underneath them.
    #[test]
    fn ground_cover_does_not_hide_the_surface() {
        let pack = Bundled::load();
        let (registry, palette) = (&pack.registry, pack.palette());
        for (ground, cover) in [
            ("base:peat", "base:cottongrass"),
            ("base:water-fresh", "base:lily-pad"),
            ("base:sand-red", "base:cactus"),
            ("base:podzol", "base:loose-sticks"),
        ] {
            let bed = registry.id(ground).expect("surface");
            let mut chunk = ChunkStorage::Uniform(BlockId::AIR);
            chunk.set(LocalIndex::new(0, 0, 0), bed);
            chunk.set(
                LocalIndex::new(0, 1, 0),
                registry.id(cover).expect("cover"),
            );
            let pixel = palette.sample(&[chunk.into()], 0, 0, None);
            assert_eq!(pixel.block, bed, "{cover} on {ground}");
            assert_eq!(pixel.height, 0);
        }
    }

    /// Count origins, never the extra grounded shafts of giants or mangrove feet.
    #[test]
    fn map_marks_only_actual_tree_origins() {
        let pack = Bundled::load();
        let (registry, palette) = (&pack.registry, pack.palette());
        let world = Generator::new(
            0,
            voxelith_core::WorldBorder::DEFAULT_RADIUS,
            pack.config.clone(),
        );
        for (x, z, code) in [
            (-61, 422, "base:log-mangrove"),
            (-310, 354, "base:log-jungle"),
        ] {
            let map = Map::builder()
                .seed(0)
                .x(x * CHUNK_SIZE)
                .z(z * CHUNK_SIZE)
                .size(CHUNK_SIZE as u32)
                .step(1)
                .out(PathBuf::new())
                .build();
            let image = map.render(&world, &palette).unwrap();
            let log = registry.id(code).unwrap();
            let color = palette.blocks[usize::from(log.0)].color;
            let marks = image.pixels().filter(|p| p.0 == color).count();
            let roots = world.tree_roots(ColumnPos(glam::IVec2::new(x, z)));
            assert_eq!(marks, roots.filter(|(_, id)| *id == log).count());
            assert!(marks > 0, "{code}");
        }
    }

    /// Even a grounded log can be a branch or a foot instead of a tree origin.
    #[test]
    fn grounded_logs_without_origins_do_not_mark_roots() {
        let pack = Bundled::load();
        let (registry, palette) = (&pack.registry, pack.palette());
        let log = registry.id("base:log-acacia").expect("acacia");
        let mut chunk = ChunkStorage::Uniform(BlockId::AIR);
        chunk.set(
            LocalIndex::new(0, 0, 0),
            registry.id("base:soil-low-grass").expect("soil"),
        );
        chunk.set(LocalIndex::new(0, 3, 0), log);
        let pixel = palette.sample(&[chunk.clone().into()], 0, 0, None);
        assert_eq!(pixel.root, None);
        chunk.set(LocalIndex::new(0, 1, 0), log);
        assert_eq!(palette.sample(&[chunk.into()], 0, 0, None).root, None);
    }

    /// Match the key to the logs at a vertical seam, excluding unsampled trees.
    #[test]
    fn legend_distinguishes_sampled_species() {
        let pack = Bundled::load();
        let (registry, palette) = (&pack.registry, pack.palette());
        let bed = registry.id("base:podzol").expect("soil");
        let mut canopy = ChunkStorage::Uniform(BlockId::AIR);
        let logs = ["base:log-pine", "base:log-spruce"];
        for (x, log) in logs.iter().enumerate() {
            canopy.set(
                LocalIndex::new(x as u8, 0, 0),
                registry.id(log).expect("log"),
            );
        }
        let column = [ChunkStorage::Uniform(bed).into(), canopy.into()];
        // Mark only the roots belonging to these two sample coordinates.
        let pixels = [0, 1, 2].map(|x| {
            let origin =
                logs.get(usize::from(x)).and_then(|code| registry.id(code));
            palette.sample(&column, x, 0, origin)
        });
        let mut key = Vec::new();
        palette.legend(&mut key, &pixels).expect("SVG key");
        let key = String::from_utf8(key).expect("block codes");
        for (pixel, code) in pixels.iter().zip(logs) {
            assert_eq!(pixel.root, registry.id(code));
            assert!(key.contains(code));
        }
        assert!(key.contains("base:podzol"));
        assert!(!key.contains("base:log-willow"));
    }
}
