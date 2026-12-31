//! Survey the rocks and ores of real worlds, block by block, to tune the rules of the pack.
#![expect(
    clippy::indexing_slicing,
    clippy::string_slice,
    clippy::cast_sign_loss,
    reason = "a survey that nobody ships may stop at its first mistake"
)]
use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    error::Error,
    path::Path,
    thread,
};

use clap::Parser;
use glam::{IVec2, IVec3, Vec3Swizzles};
use typed_builder::TypedBuilder;
use voxelith_core::{
    Abundance, BlockId, BlockPos, BlockRegistry, CELL_COUNT, CHUNK_SIZE,
    ChunkCells, ColumnPos, Content, LocalIndex, SEA_LEVEL, WorldBorder,
};
use voxelith_worldgen::{Generator, OreId, WorldGenConfig};

#[derive(Parser)]
struct Args {
    /// The first seed.
    #[arg(long, default_value_t = 1, allow_hyphen_values = true)]
    from: i64,
    #[arg(long, default_value_t = 100)]
    seeds: usize,
    /// How far around the spawn to look, in blocks.
    #[arg(long, default_value_t = 500)]
    radius: i32,
    /// Set 0.5 or 2 to try the rules of scarce and rich worlds.
    #[arg(long, default_value_t = 1.0)]
    ore: f32,
    /// Only measure which rocks lie below the soil, far and wide.
    #[arg(long)]
    rocks: bool,
    /// List the best places of each world for whoever wants to look at them.
    #[arg(long)]
    places: bool,
}

/// What a block means to this survey.
#[derive(Clone)]
enum Find {
    Ore {
        ore: usize,
        grade: usize,
        crystal: bool,
    },
    Stones(usize),
    Bricks(String),
}

/// The pack, with the meaning of its blocks.
#[derive(TypedBuilder)]
struct Survey {
    args: Args,
    config: WorldGenConfig,
    finds: HashMap<BlockId, Find>,
    /// The rock that each block is, or that holds this ore.
    rocks: HashMap<BlockId, &'static str>,
    ores: Vec<String>,
}

/// Everything that one world has shown.
#[derive(TypedBuilder)]
#[builder(field_defaults(default))]
struct Tally {
    #[builder(!default)]
    seed: i64,
    #[builder(!default)]
    spawn: IVec3,
    /// Square kilometres that somebody can walk to, and those within a field of copper.
    land: f64,
    field: f64,
    /// All lodes of each ore with their blocks, and the counts of blocks by grade.
    lodes: Vec<Vec<Vec<IVec3>>>,
    grades: Vec<[usize; 4]>,
    crystals: Vec<usize>,
    /// The places with stones, and whether somebody can walk there.
    stones: Vec<(usize, IVec3, bool)>,
    bricks: BTreeMap<String, Vec<IVec3>>,
    /// Whether there is a field of copper on any land, and on land that one can walk to.
    #[builder(default)]
    has_field: [bool; 2],
    /// The groups of copper stones on land within a field of copper.
    groups: usize,
    ground: HashMap<IVec2, i32>,
}

impl Survey {
    const GRADES: [&str; 4] = ["poor", "medium", "rich", "bountiful"];
    const ROCKS: [&str; 6] = [
        "sandstone",
        "limestone",
        "slate",
        "granite",
        "andesite",
        "basalt",
    ];

    /// Load the shipped pack and tell its ores apart by their codes.
    fn load(args: Args) -> Result<Self, Box<dyn Error>> {
        let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
        let registry = Content::load(root)?.blocks;
        let config = WorldGenConfig::load(root, &registry)?;
        let world =
            Generator::new(0, WorldBorder::DEFAULT_RADIUS, config.clone());
        let ores: Vec<_> =
            world.ores().map(|(_, code)| code.to_owned()).collect();
        let mut finds = HashMap::new();
        let mut rocks = HashMap::new();
        for (id, def) in registry.iter() {
            let code = def.code.trim_start_matches("base:");
            let rock = Self::ROCKS.iter().find(|rock| {
                code == **rock
                    || code.starts_with("ore-")
                        && code.ends_with(&format!("-{rock}"))
            });
            // A vein says nothing about its host, so the survey looks for the rock below it.
            if let Some(rock) = rock {
                rocks.insert(id, *rock);
            }
            let ore = |prefix: &str| {
                let rest = code.strip_prefix(prefix)?;
                let mut all = ores.iter().enumerate();
                all.find(|(_, ore)| rest.starts_with(ore.as_str()))
                    .map(|(index, ore)| (index, &rest[ore.len()..]))
            };
            let find = if let Some((ore, _)) = ore("ore-stones-") {
                Some(Find::Stones(ore))
            } else if let Some((ore, rest)) = ore("ore-") {
                let grade = Self::GRADES
                    .iter()
                    .position(|it| rest.trim_start_matches('-').starts_with(it))
                    .unwrap_or(0);
                let crystal = rest.contains("-crystal-");
                Some(Find::Ore {
                    ore,
                    grade,
                    crystal,
                })
            } else if code.starts_with("quartz-vein") {
                let ore = ores.iter().position(|it| it == "quartz");
                ore.map(|ore| Find::Ore {
                    ore,
                    grade: 0,
                    crystal: code.ends_with("crystal"),
                })
            } else {
                code.strip_prefix("weathered-bricks-")
                    .map(|rock| Find::Bricks(rock.to_owned()))
            };
            finds.extend(find.map(|find| (id, find)));
        }
        Ok(Self::builder()
            .args(args)
            .config(config)
            .finds(finds)
            .rocks(rocks)
            .ores(ores)
            .build())
    }

    /// Create one of the worlds.
    fn world(&self, seed: i64) -> Generator {
        let abundance = match self.args.ore {
            ..0.75 => Abundance::Scarce,
            1.5.. => Abundance::Rich,
            _ => Abundance::Standard,
        };
        Generator::new(seed, WorldBorder::DEFAULT_RADIUS, self.config.clone())
            .with_ores(abundance)
    }

    /// Tell whether this is one of the two ores of copper.
    fn is_copper(&self, ore: usize) -> bool {
        ["native-copper", "malachite"].contains(&self.ores[ore].as_str())
    }

    /// Walk through all blocks around the spawn of one world.
    fn tally(&self, seed: i64) -> Tally {
        let world = self.world(seed);
        let radius = self.args.radius;
        let spawn = world.spawn_point().floor().as_ivec3();
        let mut tally = Tally::builder()
            .seed(seed)
            .spawn(spawn)
            .lodes(vec![Vec::new(); self.ores.len()])
            .grades(vec![[0; 4]; self.ores.len()])
            .crystals(vec![0; self.ores.len()])
            .build();
        let mut cells = vec![HashSet::new(); self.ores.len()];
        let size = IVec2::splat(CHUNK_SIZE);
        let start = (spawn.xz() - radius).div_euclid(size);
        let end = (spawn.xz() + radius).div_euclid(size);
        for z in start.y..=end.y {
            for x in start.x..=end.x {
                let column = ColumnPos::new(x, z);
                let chunks = world.generate_column(column);
                self.search(column, &chunks, &mut tally, &mut cells);
                for index in 0..(CHUNK_SIZE * CHUNK_SIZE) {
                    let p = column.origin()
                        + IVec2::new(index % CHUNK_SIZE, index / CHUNK_SIZE);
                    if p.distance_squared(spawn.xz()) <= radius * radius {
                        let height = world.surface_height(p.x, p.y);
                        tally.ground.insert(p, height);
                    }
                }
            }
        }
        for (lodes, cells) in tally.lodes.iter_mut().zip(cells) {
            *lodes = Self::groups(cells, 2);
        }
        let ground = std::mem::take(&mut tally.ground);
        let walkable = Self::walk(&ground, spawn.xz());
        let ids: Vec<OreId> = world.ores().map(|(id, _)| id).collect();
        let in_field = |p: IVec2| {
            ids.iter().enumerate().any(|(i, &id)| {
                self.is_copper(i) && world.ore_density(id, p) > 0.
            })
        };
        // Every sixteenth place is enough for an area.
        let sampled = walkable.iter().filter(|p| **p % 4 == IVec2::ZERO);
        for &p in sampled {
            tally.land += 16e-6;
            tally.field += if in_field(p) { 16e-6 } else { 0. };
        }
        // A single dry place is enough, so this looks at all of them.
        let dry = |p: &IVec2| ground[p] >= SEA_LEVEL - 1 && in_field(*p);
        tally.has_field = [ground.keys().any(dry), walkable.iter().any(dry)];
        tally
            .stones
            .retain(|(_, p, _)| ground.contains_key(&p.xz()));
        for (_, p, reached) in &mut tally.stones {
            *reached = walkable.contains(&p.xz());
        }
        let copper = tally.stones.iter().filter(|(ore, p, reached)| {
            *reached && self.is_copper(*ore) && in_field(p.xz())
        });
        let copper = copper.map(|(_, p, _)| p.with_y(0)).collect();
        tally.groups = Self::groups(copper, 12).len();
        tally.ground = ground;
        tally
    }

    /// Note everything of interest in one column.
    fn search(
        &self,
        column: ColumnPos,
        chunks: &[ChunkCells],
        tally: &mut Tally,
        cells: &mut [HashSet<IVec3>],
    ) {
        let radius = self.args.radius;
        for (layer, chunk) in chunks.iter().enumerate() {
            let palette = chunk.storage.palette();
            if !palette.iter().any(|id| self.finds.contains_key(id)) {
                continue;
            }
            for i in 0..CELL_COUNT as u16 {
                let Some(find) = self.finds.get(&chunk.get(LocalIndex(i)))
                else {
                    continue;
                };
                let (x, y, z) = LocalIndex(i).xyz();
                let p = IVec3::new(x.into(), y.into(), z.into())
                    + IVec3::new(column.x, layer as i32, column.y) * CHUNK_SIZE;
                let away = p.xz().distance_squared(tally.spawn.xz());
                if away > radius * radius {
                    continue;
                }
                match find {
                    Find::Ore {
                        ore,
                        grade,
                        crystal,
                    } => {
                        cells[*ore].insert(p);
                        tally.grades[*ore][*grade] += 1;
                        tally.crystals[*ore] += usize::from(*crystal);
                    },
                    Find::Stones(ore) => tally.stones.push((*ore, p, false)),
                    Find::Bricks(rock) => {
                        tally.bricks.entry(rock.clone()).or_default().push(p);
                    },
                }
            }
        }
    }

    /// Join all cells that are at most so far apart along each axis.
    fn groups(mut cells: HashSet<IVec3>, reach: i32) -> Vec<Vec<IVec3>> {
        let mut groups = Vec::new();
        let spans = |flat: bool| if flat { 0..=0 } else { -reach..=reach };
        while let Some(&first) = cells.iter().next() {
            cells.remove(&first);
            let mut group = vec![first];
            let mut next = 0;
            while let Some(&p) = group.get(next) {
                next += 1;
                for y in spans(reach > 2) {
                    for z in spans(false) {
                        for x in spans(false) {
                            let q = p + IVec3::new(x, y, z);
                            if cells.remove(&q) {
                                group.push(q);
                            }
                        }
                    }
                }
            }
            groups.push(group);
        }
        groups
    }

    /// Follow the land from the spawn as far as somebody gets who neither swims nor climbs.
    fn walk(ground: &HashMap<IVec2, i32>, spawn: IVec2) -> HashSet<IVec2> {
        let mut seen = HashSet::from([spawn]);
        let mut open = VecDeque::from([spawn]);
        while let Some(p) = open.pop_front() {
            let here = ground.get(&p).copied().unwrap_or_default();
            for way in [IVec2::X, IVec2::Y, IVec2::NEG_X, IVec2::NEG_Y] {
                let q = p + way;
                let Some(&there) = ground.get(&q) else {
                    continue;
                };
                // Knee-deep water stops nobody.
                if there >= SEA_LEVEL - 2
                    && (-3..=1).contains(&(there - here))
                    && seen.insert(q)
                {
                    open.push_back(q);
                }
            }
        }
        seen
    }

    /// Count the topmost rock at places far apart, on all land and on the plains.
    fn rocks(&self, seed: i64) -> [BTreeMap<&'static str, usize>; 2] {
        let world = self.world(seed);
        let mut counts = [BTreeMap::new(), BTreeMap::new()];
        for i in 0..400 {
            let column = ColumnPos::new((i % 20 - 10) * 13, (i / 20 - 10) * 13);
            let chunks = world.generate_column(column);
            for (x, z) in [(3, 5), (19, 8), (9, 21), (28, 27)] {
                let p = column.origin() + IVec2::new(x, z);
                let ground = world.surface_height(p.x, p.y);
                if ground < SEA_LEVEL {
                    continue;
                }
                let rock = (0..=ground).rev().find_map(|y| {
                    let pos = BlockPos(IVec3::new(p.x, y, p.y));
                    let chunk = &chunks[(y / CHUNK_SIZE) as usize];
                    self.rocks.get(&chunk.get(pos.local())).copied()
                });
                let Some(rock) = rock else { continue };
                *counts[0].entry(rock).or_default() += 1;
                if ground <= SEA_LEVEL + 12 {
                    *counts[1].entry(rock).or_default() += 1;
                }
            }
        }
        counts
    }

    /// Share the seeds between some threads and keep the results in their order.
    fn all<T: Send>(&self, job: impl Fn(i64) -> T + Sync) -> Vec<T> {
        let seeds: Vec<_> = (self.args.from..).take(self.args.seeds).collect();
        let next = std::sync::atomic::AtomicUsize::new(0);
        let workers =
            thread::available_parallelism().map_or(1, usize::from) / 2;
        let mut results: Vec<(usize, T)> = thread::scope(|scope| {
            let jobs: Vec<_> = (0..workers.clamp(1, 10))
                .map(|_| {
                    scope.spawn(|| {
                        let mut done = Vec::new();
                        loop {
                            let index = next.fetch_add(
                                1,
                                std::sync::atomic::Ordering::Relaxed,
                            );
                            let Some(&seed) = seeds.get(index) else {
                                return done;
                            };
                            done.push((index, job(seed)));
                        }
                    })
                })
                .collect();
            jobs.into_iter()
                .flat_map(|it| it.join().expect("survey"))
                .collect()
        });
        results.sort_by_key(|(index, _)| *index);
        results.into_iter().map(|(_, result)| result).collect()
    }

    /// Print the deciles and the ends of a distribution.
    fn spread(name: &str, mut values: Vec<f64>) {
        if values.is_empty() {
            println!("{name}: none");
            return;
        }
        values.sort_by(f64::total_cmp);
        let mean = values.iter().sum::<f64>() / values.len() as f64;
        let parts = [0, 5, 10, 25, 50, 75, 90, 95, 100]
            .map(|it| values[it * (values.len() - 1) / 100].round());
        println!(
            "{name}: mean {mean:.1}, at 0/5/10/25/50/75/90/95/100% {parts:?}"
        );
    }

    /// Print everything about the ores.
    fn report(&self, tallies: &[Tally]) {
        let radius = f64::from(self.args.radius);
        let whole = std::f64::consts::PI * radius * radius * 1e-6;
        let area = whole * tallies.len() as f64;
        println!("{} worlds, {area:.1} km² with the sea", tallies.len());
        let nearest = |tally: &Tally, all: bool| {
            let stones = tally.stones.iter().filter(|(ore, _, reached)| {
                self.is_copper(*ore) && (all || *reached)
            });
            let spawn = tally.spawn.xz().as_dvec2();
            stones
                .map(|(_, p, _)| p.xz().as_dvec2().distance(spawn))
                .min_by(f64::total_cmp)
        };
        for (i, name) in ["on land", "within a walk"].iter().enumerate() {
            let (found, missed): (Vec<_>, Vec<_>) =
                tallies.iter().partition(|it| it.has_field[i]);
            let missed: Vec<_> = missed.iter().map(|it| it.seed).collect();
            println!(
                "copper fields {name}: {} of {}, none in seeds {missed:?}",
                found.len(),
                tallies.len()
            );
        }
        for (name, all) in [("anywhere", true), ("within a walk", false)] {
            let found: Vec<_> =
                tallies.iter().filter_map(|it| nearest(it, all)).collect();
            println!(
                "copper stones {name}: {} of {}",
                found.len(),
                tallies.len()
            );
            Self::spread("  the nearest", found);
        }
        let missed: Vec<_> = tallies
            .iter()
            .filter(|it| nearest(it, false).is_none())
            .map(|it| (it.seed, (it.land * 1000.).round() / 1000.))
            .collect();
        println!("  none in (seed, km² of land) {missed:?}");
        let nuggets = tallies.iter().map(|tally| {
            let stones = tally.stones.iter();
            // Each of them holds one to three.
            2. * stones
                .filter(|(ore, _, reached)| *reached && self.is_copper(*ore))
                .count() as f64
        });
        Self::spread(
            "copper nuggets on the ground, two for each stone",
            nuggets.collect(),
        );
        let land: f64 = tallies.iter().map(|it| it.land).sum();
        let field: f64 = tallies.iter().map(|it| it.field).sum();
        let groups: usize = tallies.iter().map(|it| it.groups).sum();
        let density = groups as f64 / field;
        println!(
            "{groups} groups of stones on {field:.1} km² of copper fields \
             ({:.0}% of the land): {density:.1} per km², on average about \
             {:.0} blocks apart",
            100. * field / land,
            1000. / density.sqrt()
        );
        for (i, code) in self.ores.iter().enumerate() {
            let lodes: Vec<_> =
                tallies.iter().flat_map(|it| &it.lodes[i]).collect();
            let mut grades = [0; 4];
            for tally in tallies {
                for (sum, count) in grades.iter_mut().zip(tally.grades[i]) {
                    *sum += count;
                }
            }
            let blocks = grades.iter().sum::<usize>().max(1) as f64;
            let crystals: usize = tallies.iter().map(|it| it.crystals[i]).sum();
            let stones = tallies.iter().flat_map(|it| &it.stones);
            let stones = stones.filter(|(ore, ..)| *ore == i).count();
            println!(
                "{code}: {:.1} lodes per km², {:.1} stones, grades {:?}%, \
                 {:.1}% crystals",
                lodes.len() as f64 / area,
                stones as f64 / area,
                grades.map(|it| (100. * it as f64 / blocks).round()),
                100. * crystals as f64 / blocks
            );
            let sizes = lodes.iter().map(|it| it.len() as f64);
            Self::spread("  blocks", sizes.collect());
        }
    }

    /// Tell where to look at the ruins of volcanic rock and at the signs of copper.
    fn places(&self, tally: &Tally) -> String {
        let spawn = tally.spawn;
        let mut text = format!("seed {}, spawn {spawn}\n", tally.seed);
        let near = |p: &IVec3| p.xz().distance_squared(spawn.xz());
        for rock in ["basalt", "andesite"] {
            let bricks = tally.bricks.get(rock).into_iter().flatten();
            let bricks = bricks.map(|p| p.with_y(0)).collect();
            let mut ruins = Self::groups(bricks, 12);
            ruins.sort_by_key(|it| near(&it[0]));
            let ruins = ruins.iter().take(3).map(|ruin| {
                let p = ruin[0].xz();
                IVec3::new(p.x, tally.ground.get(&p).copied().unwrap_or(0), p.y)
            });
            text += &format!(
                "  ruins of {rock}: {:?}\n",
                ruins.collect::<Vec<_>>()
            );
        }
        let copper = tally.stones.iter();
        let copper = copper.filter(|(ore, ..)| self.is_copper(*ore));
        let heights: HashMap<_, _> =
            copper.map(|(_, p, _)| (p.xz(), p.y)).collect();
        let flat = heights.keys().map(|p| p.extend(0).xzy()).collect();
        let mut groups = Self::groups(flat, 12);
        groups.retain(|it| it.len() > 1);
        groups.sort_by_key(|it| near(&it[0]));
        let groups = groups.iter().take(3).map(|group| {
            let p = group[0].xz();
            (group.len(), IVec3::new(p.x, heights[&p], p.y))
        });
        text += &format!("  copper stones: {:?}\n", groups.collect::<Vec<_>>());
        // How deep the highest block of a lode lies below the ground, and where.
        let lodes = tally.lodes.iter().enumerate();
        let lodes = lodes.filter(|(ore, _)| self.is_copper(*ore));
        let tops = lodes.flat_map(|(_, lodes)| lodes).filter_map(|lode| {
            let depths = lode
                .iter()
                .filter_map(|p| Some((tally.ground.get(&p.xz())? - p.y, *p)));
            depths.min_by_key(|(depth, p)| (*depth, p.to_array()))
        });
        let mut tops: Vec<_> = tops
            .filter(|(depth, p)| *depth <= 4 && p.y >= SEA_LEVEL - 4)
            .collect();
        tops.sort_by_key(|(_, p)| near(p));
        tops.truncate(4);
        text += &format!("  copper just below the ground: {tops:?}\n");
        for (i, code) in self.ores.iter().enumerate() {
            // Whatever lies higher than the land right beside it shows on a slope.
            let open = tally.lodes[i].iter().filter_map(|lode| {
                let bare = lode.iter().filter(|p| {
                    let ways = [IVec2::X, IVec2::Y, IVec2::NEG_X, IVec2::NEG_Y];
                    ways.iter().any(|way| {
                        let beside = tally.ground.get(&(p.xz() + way));
                        beside.is_some_and(|y| (SEA_LEVEL..p.y).contains(y))
                    })
                });
                let bare: Vec<_> = bare.collect();
                Some((bare.len(), **bare.first()?))
            });
            let mut open: Vec<_> = open.filter(|it| it.0 > 2).collect();
            open.sort_by_key(|(_, p)| near(p));
            open.truncate(2);
            text += &format!("  open {code}: {open:?}\n");
        }
        text
    }
}

/// Survey as many worlds as asked for and print what they have.
fn main() -> Result<(), Box<dyn Error>> {
    let survey = Survey::load(Args::parse())?;
    if survey.args.rocks {
        let counts = survey.all(|seed| survey.rocks(seed));
        for (i, name) in ["all land", "plains"].into_iter().enumerate() {
            let mut sums = BTreeMap::<_, usize>::new();
            for (rock, count) in counts.iter().flat_map(|it| &it[i]) {
                *sums.entry(*rock).or_default() += count;
            }
            let all = sums.values().sum::<usize>() as f64;
            println!("{name}, {all} places:");
            for (rock, count) in sums {
                println!("  {rock}: {:.1}%", 100. * count as f64 / all);
            }
        }
        return Ok(());
    }
    let tallies = survey.all(|seed| {
        let mut tally = survey.tally(seed);
        let places = survey.args.places.then(|| survey.places(&tally));
        // The heights take more memory than everything else.
        tally.ground = HashMap::new();
        (tally, places)
    });
    let (tallies, places): (Vec<_>, Vec<_>) = tallies.into_iter().unzip();
    survey.report(&tallies);
    places.iter().flatten().for_each(|it| print!("{it}"));
    Ok(())
}
