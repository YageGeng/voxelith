//! Count the caves of some worlds, and draw some of them from above and from the side.
use std::{collections::HashMap, error::Error, path::PathBuf, sync::Arc};

use clap::Parser;
use glam::{IVec2, IVec3, Vec3Swizzles};
use image::{Rgb, RgbImage};
use typed_builder::TypedBuilder;
use voxelith_core::{BlockPos, BlockRegistry, Content, SEA_LEVEL, WorldBorder};
use voxelith_worldgen::{Cave, Generator, WorldGenConfig};

#[derive(Parser)]
struct Args {
    #[arg(long, default_value_t = 1, allow_hyphen_values = true)]
    seed: i64,
    /// How many worlds to count, one seed after the other.
    #[arg(long, default_value_t = 1)]
    seeds: i64,
    /// How far around the spawn to look, in blocks.
    #[arg(long, default_value_t = 1000)]
    radius: i32,
    /// A folder for the drawings and the ways of the caves nearest to the spawn.
    #[arg(long)]
    out: Option<PathBuf>,
    #[arg(long, default_value_t = 3)]
    drawings: usize,
}

/// One world around its spawn.
#[derive(TypedBuilder)]
struct Survey {
    seed: i64,
    world: Generator,
    spawn: IVec3,
    /// The nearest mouth first.
    caves: Vec<Arc<Cave>>,
}

impl Survey {
    /// Look for all caves around the spawn of a world.
    fn new(seed: i64, radius: i32, config: WorldGenConfig) -> Self {
        let world = Generator::new(seed, WorldBorder::DEFAULT_RADIUS, config);
        let spawn = world.spawn_point().floor().as_ivec3();
        let (min, max) = (spawn.xz() - radius, spawn.xz() + radius);
        let mut caves: Vec<_> = world.caves_in(min, max).collect();
        caves.sort_by_key(|it| Self::away(spawn, it));
        Self::builder()
            .seed(seed)
            .world(world)
            .spawn(spawn)
            .caves(caves)
            .build()
    }

    /// Measure the way from the spawn to a mouth as the crow flies.
    fn away(spawn: IVec3, cave: &Cave) -> i32 {
        (cave.mouth.0 - spawn).xz().as_vec2().length() as i32
    }

    /// Name the ores beside the last steps of the ways that lead to lodes.
    fn ores(&self, cave: &Cave, blocks: &BlockRegistry) -> Vec<String> {
        let mut found = Vec::new();
        for way in cave.ways.iter().skip(1) {
            let Some(end) = way.last() else { continue };
            for side in [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z] {
                let at = BlockPos(end.0 + IVec3::Y + side);
                let layers = self.world.generate_column(at.column());
                let layer = at.chunk().0.y.cast_unsigned() as usize;
                let block = layers.get(layer).map(|it| it.get(at.local()));
                let def = block.and_then(|id| blocks.def(id));
                found.extend(def.map(|def| def.code.clone()).filter(|code| {
                    code.contains(":ore-") || code.contains(":quartz")
                }));
            }
        }
        found
    }

    /// Measure how far places on land are from the nearest mouth, on average.
    fn distance(&self, radius: i32, wanted: fn(&Cave) -> bool) -> f64 {
        let mouths = self.caves.iter().filter(|it| wanted(it));
        let mouths: Vec<_> = mouths.map(|it| it.mouth.0.xz()).collect();
        // Mouths beyond the edge are unknown, so the edge itself does not count.
        let steps = || (-radius + 400..radius - 400).step_by(64);
        let (mut sum, mut count) = (0., 0);
        for (x, z) in steps().flat_map(|z| steps().map(move |x| (x, z))) {
            let p = self.spawn.xz() + IVec2::new(x, z);
            if self.world.surface_height(p.x, p.y) < SEA_LEVEL {
                continue;
            }
            let near = mouths.iter().map(|it| it.distance_squared(p)).min();
            sum += f64::from(near.unwrap_or(radius * radius)).sqrt();
            count += 1;
        }
        sum / f64::from(count.max(1))
    }

    /// Print the numbers of this world.
    fn report(&self, radius: i32) {
        let count = self.caves.len();
        let share = |wanted: fn(&Cave) -> bool| {
            let all = self.caves.iter().filter(|it| wanted(it)).count();
            100 * all / count.max(1)
        };
        let mean = |value: fn(&Cave) -> i32| {
            let sum: i32 = self.caves.iter().map(|it| value(it)).sum();
            f64::from(sum) / count.max(1) as f64
        };
        let area = (f64::from(radius) / 500.).powi(2);
        println!(
            "seed {}: {count} caves, {:.1}/km², {}% slopes, {}% wet, spawn {:?} \
             to the nearest {} (slope {}), land to the nearest {:.0} \
             (slope {:.0}), depth {:.0}, length {:.0}",
            self.seed,
            count as f64 / area,
            share(|it| it.is_walkable),
            share(|it| it.water.is_some()),
            self.spawn.to_array(),
            self.caves
                .first()
                .map_or(-1, |it| Self::away(self.spawn, it)),
            self.caves
                .iter()
                .find(|it| it.is_walkable)
                .map_or(-1, |it| Self::away(self.spawn, it)),
            self.distance(radius, |_| true),
            self.distance(radius, |it| it.is_walkable),
            mean(|it| {
                let floors = it.halls.iter().map(|hall| hall.0.y);
                it.mouth.0.y - floors.min().unwrap_or(0)
            }),
            mean(|it| it.length.cast_signed()),
        );
    }
}

/// The cells of one cave with the land around them.
#[derive(TypedBuilder)]
struct Drawing<'a> {
    world: &'a Generator,
    cave: &'a Cave,
    min: IVec3,
    max: IVec3,
}

impl Drawing<'_> {
    /// The pixels of one cell.
    const SCALE: u32 = 4;

    /// Store one channel of a colour.
    #[expect(clippy::cast_sign_loss, reason = "clamped to the range of a byte")]
    fn channel(value: f32) -> u8 {
        value.clamp(0., 255.) as u8
    }

    /// Colour an open cell by its height, or as water.
    fn color(&self, y: i32) -> [u8; 3] {
        if self.cave.water.is_some_and(|level| y < level) {
            return [60, 120, 210];
        }
        let span = (self.max.y - self.min.y).max(1) as f32;
        let part = (y - self.min.y) as f32 / span;
        [part * 200. + 55., 190. - part * 60., 150. - part * 110.]
            .map(Self::channel)
    }

    /// Put the view from above beside the one from the south, which shows the deepest part of
    /// each line of sight in darker colours.
    fn draw(&self) -> RgbImage {
        let size = self.max - self.min + 1;
        let [width, height, depth] =
            size.to_array().map(|it| it.cast_unsigned());
        let mut plan = HashMap::new();
        let mut side: HashMap<_, u32> = HashMap::new();
        for BlockPos(at) in self.cave.cells() {
            let floor = plan.entry(at.xz()).or_insert(at.y);
            *floor = at.y.min(*floor);
            *side.entry(at.xy()).or_default() += 1;
        }
        let ways: Vec<_> =
            self.cave.ways.iter().flatten().map(|it| it.0).collect();
        let on_plan: Vec<_> = ways.iter().map(|it| it.xz()).collect();
        let on_side: Vec<_> = ways.iter().map(|it| it.xy()).collect();
        let middle = |x| {
            let line = (self.min.z..=self.max.z).step_by(4);
            let heights = line
                .map(|z| self.world.surface_height(x, z))
                .collect::<Vec<_>>();
            heights.iter().sum::<i32>() / heights.len().max(1) as i32
        };
        let skyline: Vec<_> = (self.min.x..=self.max.x).map(middle).collect();
        let s = Self::SCALE;
        RgbImage::from_fn(width * s, (depth + height + 4) * s, |x, y| {
            let x = (x / s).cast_signed();
            let y = (y / s).cast_signed();
            let world_x = self.min.x + x;
            let color = if y < depth.cast_signed() {
                let p = IVec2::new(world_x, self.min.z + y);
                match plan.get(&p) {
                    _ if on_plan.contains(&p) => [255, 240, 120],
                    Some(&floor) => self.color(floor),
                    None => [40, 40, 44],
                }
            } else if y < depth.cast_signed() + 4 {
                [255; 3]
            } else {
                let y = self.max.y - (y - depth.cast_signed() - 4);
                let p = IVec2::new(world_x, y);
                match side.get(&p) {
                    _ if on_side.contains(&p) => [255, 240, 120],
                    Some(&count) => {
                        let light = (0.5 + count as f32 / 16.).min(1.);
                        self.color(y)
                            .map(|it| Self::channel(f32::from(it) * light))
                    },
                    None if skyline
                        .get(x.cast_unsigned() as usize)
                        .is_some_and(|&top| y > top) =>
                    {
                        [170, 200, 225]
                    },
                    None => [40, 40, 44],
                }
            };
            Rgb(color)
        })
    }
}

/// Load the bundled pack and go through all seeds.
fn main() -> Result<(), Box<dyn Error>> {
    let args = Args::parse();
    let root = std::path::Path::new(BlockRegistry::BUNDLED_CONTENT);
    let content = Content::load(root)?;
    let config = WorldGenConfig::load(root, &content.blocks)?;
    for seed in args.seed..args.seed + args.seeds {
        let survey = Survey::new(seed, args.radius, config.clone());
        survey.report(args.radius);
        for (i, cave) in survey.caves.iter().take(args.drawings).enumerate() {
            let floors = cave.halls.iter().map(|it| it.0.y);
            let animals = &content.animals;
            let homes = cave.halls.iter().take(1);
            let homes = homes.map(|it| BlockPos(it.0 - IVec3::Y));
            let hunters: Vec<_> = homes
                .flat_map(|home| {
                    let dens = survey.world.dens(animals, home.column());
                    dens.filter(move |den| den.ground == home)
                })
                .filter_map(|den| {
                    Some((den.size, &*animals.def(den.species)?.code))
                })
                .collect();
            let shown = survey.ores(cave, &content.blocks);
            println!(
                "  {i}: mouth {:?}, slope {}, halls {:?}, water {:?}, length {}, \
                 depth {}, first way {} blocks, hunters {hunters:?}, ores {shown:?}",
                cave.mouth.0.to_array(),
                cave.is_walkable,
                cave.halls
                    .iter()
                    .map(|it| it.0.to_array())
                    .collect::<Vec<_>>(),
                cave.water,
                cave.length,
                cave.mouth.0.y - floors.min().unwrap_or(0),
                cave.ways.first().map_or(0, |way| way.len()),
            );
            let Some(out) = &args.out else { continue };
            std::fs::create_dir_all(out)?;
            // Every cell from the mouth to the first hall, or on to one of the lodes, for
            // scripts that walk there and back.
            let first = cave.ways.first().map_or(&[][..], |way| way);
            for n in 0..cave.ways.len() {
                let on = cave.ways.get(n).filter(|_| n > 0);
                let on = on.into_iter().flatten().skip(1);
                let way: String = first
                    .iter()
                    .chain(on)
                    .map(|BlockPos(it)| format!("{} {} {}\n", it.x, it.y, it.z))
                    .collect();
                let file = format!("cave-{seed}-{i}-way-{n}.txt");
                std::fs::write(out.join(file), way)?;
            }
            let cells = cave.cells().map(|it| it.0);
            let (min, max) = cells
                .fold((cave.mouth.0, cave.mouth.0), |(min, max), it| {
                    (min.min(it), max.max(it))
                });
            let drawing = Drawing::builder()
                .world(&survey.world)
                .cave(cave)
                .min(min - 6)
                .max(max + 10)
                .build();
            drawing
                .draw()
                .save(out.join(format!("cave-{seed}-{i}.png")))?;
        }
    }
    Ok(())
}
