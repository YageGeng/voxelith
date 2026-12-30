//! Choose the place where a world begins.
mod camp;
mod survey;

use std::time::Instant;

use glam::{DVec3, IVec2, IVec3};
use voxelith_core::SEA_LEVEL;

use crate::Generator;
use camp::Camp;
use survey::{Provisions, Survey};

/// The place where a world begins, and what the search has found around it.
struct Spawn {
    ground: IVec3,
    provisions: Provisions,
    /// The nearest camp with as much as this world lets anybody hope for.
    camp: Option<(IVec2, Camp)>,
}

impl Generator {
    /// The distance between two candidates for the spawn.
    const SPAWN_STEP: i32 = 16;
    /// How far the search goes.
    const SPAWN_RADIUS: i32 = 2048;

    /// Share the first deterministic search across concurrent joins and respawns.
    pub fn spawn_point(&self) -> DVec3 {
        *self.spawn.get_or_init(|| {
            let start = Instant::now();
            let mut survey = Survey::new(self);
            let Some(spawn) = self.choose_spawn(&mut survey) else {
                // Without land in reach, players start on the open water.
                let y = self.surface_height(0, 0).max(SEA_LEVEL - 1);
                tracing::warn!(
                    "found no land to begin on, using the origin after {} \
                     in {:.0?}",
                    survey.work(),
                    start.elapsed()
                );
                return DVec3::new(0.5, f64::from(y + 1), 0.5);
            };
            let Spawn {
                ground,
                provisions,
                camp,
            } = spawn;
            if provisions.met() < Provisions::ALL {
                tracing::warn!(
                    "no place meets every need of the first day, {ground} has {provisions:?}"
                );
            }
            if camp.is_none_or(|(_, camp)| camp.met() < Camp::ENOUGH) {
                tracing::warn!(
                    "no spawn has a good camp nearby, {ground} has {camp:?}"
                );
            }
            tracing::info!(
                "chose the spawn {ground} with the camp {camp:?} after {} \
                 in {:.0?}",
                survey.work(),
                start.elapsed()
            );
            ground.as_dvec3() + DVec3::new(0.5, 1.0, 0.5)
        })
    }

    /// Begin in the north of the temperate zone, whatever other places have to offer, and
    /// elsewhere only in a world without any land there.
    fn choose_spawn(&self, survey: &mut Survey<'_>) -> Option<Spawn> {
        let reach = self.rules().border.0.min(Self::SPAWN_RADIUS);
        let grid: Vec<Vec<_>> = (0..=reach / Self::SPAWN_STEP)
            .map(|ring| Self::spawn_sites(ring).collect())
            .collect();
        if let Some(spawn) = survey.search(&grid, true) {
            return Some(spawn);
        }
        // In a small world, a strip of temperate land fits between the candidates.
        let rest = [survey.temperate_places(reach)];
        tracing::debug!(
            "no candidate is temperate, looking at {} more places",
            rest[0].len()
        );
        survey.search(&rest, true).or_else(|| {
            tracing::warn!(
                "found no temperate land to begin on, looking at other climates"
            );
            survey.search(&grid, false)
        })
    }

    /// List the candidates at one distance from the origin.
    fn spawn_sites(ring: i32) -> impl Iterator<Item = IVec2> {
        let radius = Self::SPAWN_RADIUS;
        Self::ring(ring)
            .map(|cell| cell * Self::SPAWN_STEP)
            .filter(move |p| p.length_squared() <= radius * radius)
    }

    /// Visit every cell at this Chebyshev distance from the origin exactly once.
    pub(crate) fn ring(radius: i32) -> impl Iterator<Item = IVec2> {
        // Each side starts on one corner and leaves the next to its successor.
        let sides = [IVec2::Y, IVec2::NEG_X, IVec2::NEG_Y, IVec2::X];
        let corners = [(1, -1), (1, 1), (-1, 1), (-1, -1)];
        let center = (radius == 0).then_some(IVec2::ZERO);
        center
            .into_iter()
            .chain(corners.into_iter().zip(sides).flat_map(
                move |((x, y), side)| {
                    (0..2 * radius).map(move |step| {
                        IVec2::new(x, y) * radius + side * step
                    })
                },
            ))
    }
}

impl Survey<'_> {
    /// Take the nearest place with everything for the first day and a camp not far away,
    /// or else with the most. The first day counts more than the camp. The candidates come
    /// in rings, the nearest first.
    fn search(
        &mut self,
        rings: &[Vec<IVec2>],
        temperate: bool,
    ) -> Option<Spawn> {
        let camps = self.camp_goal;
        // Every goal goes through the rings in the same order, so only the first one to get
        // this far finds places that nobody has judged.
        let mut judged = 0;
        for goal in (0..=self.limit.met()).rev() {
            for camp_goal in (0..=camps).rev() {
                for (ring, places) in rings.iter().enumerate() {
                    if ring == judged {
                        self.judge(places);
                        judged += 1;
                    }
                    let spawn = places.iter().find_map(|&p| {
                        self.settle(p, temperate, goal, camp_goal)
                    });
                    if spawn.is_some() {
                        return spawn;
                    }
                }
            }
        }
        None
    }

    /// Begin at a judged place if it meets both goals. Otherwise remember how little it
    /// has, so that no later goal has to look at its land again.
    fn settle(
        &mut self,
        p: IVec2,
        temperate: bool,
        goal: u32,
        camp_goal: u32,
    ) -> Option<Spawn> {
        // The bare terrain rules out nearly every place at a small price.
        let mut site = self.sites.get(&p).copied().flatten()?;
        if temperate && !site.temperate || site.needs < goal {
            return None;
        }
        if camp_goal > 0 {
            if site.camp.is_none() {
                site.camp = Some(self.best_hope(p));
                self.sites.insert(p, Some(site));
            }
            if site.camp < Some(camp_goal) {
                return None;
            }
        }
        if site.provisions.is_none() {
            site.provisions = self.provisions(site.ground);
            site.needs = site.provisions.map_or(0, Provisions::met);
            // Nobody can stand on a place without any provisions, whatever the goal.
            let stands = site.provisions.is_some();
            self.sites.insert(p, stands.then_some(site));
        }
        let provisions = site.provisions.filter(|it| it.met() >= goal)?;
        let camp = self.nearest_camp(p, camp_goal);
        if camp.is_none() && camp_goal > 0 {
            site.camp = Some(camp_goal - 1);
            self.sites.insert(p, Some(site));
            return None;
        }
        Some(Spawn {
            ground: site.ground,
            provisions,
            camp,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{Bundled, Grove};
    use glam::Vec3Swizzles;
    use std::collections::HashSet;
    use voxelith_climate::StartSeason;
    use voxelith_core::ColumnPos;
    use voxelith_core::{
        Aabb, BlockId, BlockPos, CHUNK_SIZE, COLUMN_CELLS, WorldBorder,
    };

    /// Loose items share air's clearance while forage, solid blocks and liquids do not.
    #[test]
    fn spawn_clearance_uses_the_resolved_palette() {
        let Bundled { registry, config } = Bundled::load();
        for (code, allowed) in [
            ("core:air", true),
            ("base:loose-stones", true),
            ("base:loose-sticks", true),
            ("base:mushroom-bolete", false),
            ("base:leaves-oak", false),
            ("base:water-fresh", false),
            ("base:water-salt", false),
        ] {
            let id = registry.id(code).unwrap();
            assert_eq!(
                config.spawn.passable[usize::from(id.0)],
                allowed,
                "{code}"
            );
        }
    }

    /// Check the actual candidate so the origin fallback cannot hide a rejected pair.
    #[test]
    fn spawn_accepts_grass_at_feet_and_head() {
        let mut config = Bundled::load().config;
        // Isolate the fallback grassland so no specific community can win first.
        let mut meadow = config.vegetation.communities.last().unwrap().clone();
        meadow.flowers = Box::default();
        meadow.cover.rain = vec![(0., 1.)].try_into().unwrap();
        meadow.cover.forest_penalty = 0.;
        meadow.understory = None;
        let mut grasses = meadow.plants.into_iter().map(|(plant, _)| plant);
        let grass = grasses.find(|plant| plant.upper.is_some()).unwrap();
        let pair = [grass.block, grass.upper.unwrap()];
        meadow.plants =
            Box::new([(grass, crate::config::Weight::Constant(1.))]);
        config.vegetation.communities = Box::new([meadow]);
        let world = Generator::new(7, WorldBorder::DEFAULT_RADIUS, config);
        let ground = IVec3::Y * world.surface_height(0, 0);
        let origin = world.generate_column(ColumnPos::default());
        let body = [1, 2].map(|dy| {
            let pos = BlockPos(ground + IVec3::Y * dy);
            origin[pos.chunk().0.y.cast_unsigned() as usize].get(pos.local())
        });
        assert_eq!(body, pair);
        assert!(Survey::new(&world).provisions(ground).is_some());
    }

    /// Together the rings cover a full square without gaps or repeats.
    #[test]
    fn rings_cover_the_square_once() {
        let mut seen = HashSet::new();
        for radius in 0..6 {
            for cell in Generator::ring(radius) {
                assert_eq!(cell.abs().max_element(), radius);
                assert!(seen.insert(cell), "repeated {cell}");
            }
        }
        assert_eq!(seen.len(), 11 * 11);
    }

    /// A trunk or a leaf touching only the head must disqualify the origin.
    #[test]
    fn spawn_body_is_clear() {
        let mut grove = Grove::load();
        // Keep the foot cell empty so the leaf alone must reject the head-only case.
        grove.pack.config.vegetation.communities = Box::default();
        grove.pack.config.trees.spacing = 1;
        grove.surface.forest = 0.0;
        let trees = &mut grove.pack.config.trees.species;
        trees.truncate(1);
        // The leaves around the tip start one block above the ground.
        Grove::shrink(&mut trees[0]);
        trees[0].growth.tip = 2.7;
        trees[0].growth.pads.flat = 1.;
        let (log, leaf) = (trees[0].log, trees[0].leaves);
        for (root, expected) in
            [(IVec2::ZERO, [log, log]), (IVec2::X, [BlockId::AIR, leaf])]
        {
            grove.lone_root = Some(root);
            let world = grove.world(1);
            let origin = world.generate_column(ColumnPos::default());
            let occupied = [1, 2].map(|dy| {
                let p = BlockPos(IVec3::Y * (grove.surface.y + dy));
                origin[p.chunk().0.y.cast_unsigned() as usize].get(p.local())
            });
            assert_eq!(occupied, expected);
            let feet = world.spawn_point();
            let pos = feet.floor().as_ivec3();
            assert_ne!(pos.xz(), IVec2::ZERO);
            let chunks = world.generate_column(BlockPos(pos).column());
            let body = Aabb {
                min: feet - DVec3::new(0.3, 0.0, 0.3),
                max: feet + DVec3::new(0.3, 1.8, 0.3),
            };
            // Preserve the fixture's full-cell occupancy check with the box API.
            assert!(!body.intersects(|p, boxes| {
                let id = chunks[p.chunk().0.y.cast_unsigned() as usize]
                    .get(p.local());
                if id != BlockId::AIR {
                    boxes.push(voxelith_core::ShapeBox::FULL.to_aabb(p));
                }
            }));
        }
    }

    /// Nobody begins between old walls, also where there is room to stand.
    #[test]
    fn worlds_never_begin_in_a_ruin() {
        let mut pack = Bundled::load();
        let world = pack.world(1);
        pack.config.ruins = None;
        let bare = pack.world(1);
        let mut kept = 0;
        for p in (0..9).flat_map(Generator::ring).map(|cell| cell * 32) {
            let near = crate::area::IRect {
                min: p,
                max: p + 31,
            };
            let Some(ruin) = world.ruins_near(near).next() else {
                continue;
            };
            let corner = ruin.area.min;
            assert!(world.is_built(corner) && !bare.is_built(corner));
            let y = world.surface_height(corner.x, corner.y);
            let ground = corner.extend(y).xzy();
            assert!(Survey::new(&world).provisions(ground).is_none());
            kept += u32::from(Survey::new(&bare).provisions(ground).is_some());
        }
        assert!(kept > 0);
        for seed in 0..4 {
            let world = Bundled::load().world(seed);
            let spawn = world.spawn_point().floor().as_ivec3();
            assert!(!world.is_built(spawn.xz()), "{seed}");
        }
    }

    /// Where something is missing for good, the search still takes what comes closest.
    #[test]
    fn spawn_falls_back_to_the_most_provisions() {
        let mut grove = Grove::load();
        // Dense woods without a drop of water, and only one shell of terrain.
        grove.pack.config.vegetation.communities = Box::default();
        let world = grove.world(3);
        let mut survey = Survey::new(&world);
        let spawn = world.choose_spawn(&mut survey).unwrap();
        let (ground, found) = (spawn.ground, spawn.provisions);
        assert!(!found.water);
        // Without water and reeds the search also settles for a poorer camp.
        assert_eq!(survey.camp_goal, Camp::ENOUGH);
        let (_, camp) = spawn.camp.unwrap();
        assert_eq!(camp, Camp::CLAY | Camp::FOOD | Camp::TREES);
        for candidate in (0..2).flat_map(Generator::spawn_sites) {
            let ground = candidate.extend(0).xzy().with_y(grove.surface.y);
            let other = survey.provisions(ground);
            assert!(other.is_none_or(|other| other.met() <= found.met()));
        }
        let feet = ground.as_dvec3() + DVec3::new(0.5, 1., 0.5);
        assert_eq!(world.spawn_point(), feet);
    }

    /// Nobody looks for what the pack does not have, however far the search could go.
    #[test]
    fn spawn_searches_only_for_what_exists() {
        type Change = fn(&mut crate::WorldGenConfig);
        let cases: [(&str, u32, Change); 5] = [
            ("no plants or loose items", 1, |config| {
                config.layers.forage = None;
                config.layers.scatter = None;
            }),
            ("no ground for loose items", 2, |config| {
                let scatter = config.layers.scatter.as_mut();
                scatter.unwrap().ground = Box::default();
            }),
            // Berries grow without the shade of real trees.
            ("no trees", 4, |config| config.trees.species.clear()),
            ("no soil", 3, |config| config.layers.layers.clear()),
            // The loader takes the grass for each of these lists that is empty.
            ("no ground for plants", 3, |config| {
                config.layers.grass.clear();
                config.trees.ground = Box::default();
                let forage = config.layers.forage.as_mut();
                forage.unwrap().ground = Box::default();
            }),
        ];
        for (name, needs, change) in cases {
            let mut config = Bundled::load().config;
            change(&mut config);
            let world = Generator::new(0, WorldBorder::DEFAULT_RADIUS, config);
            let mut survey = Survey::new(&world);
            // What a camp needs can be a long way off without soil or forage.
            survey.camp_goal = 0;
            let spawn = world.choose_spawn(&mut survey).unwrap();
            let (ground, found) = (spawn.ground, spawn.provisions);
            assert_eq!(found, survey.limit, "{name}");
            assert_eq!(found.met(), needs, "{name}");
            // The search ends at the first place with all of it, not at its last ring.
            assert!(ground.xz().abs().max_element() < 512, "{name}: {ground}");
            let work = survey.work();
            assert!(work.generated < 1_000, "{name}: {work}");
        }
    }

    /// A search that fails for every goal but the last still judges each place once.
    #[test]
    fn a_cold_and_barren_world_stays_within_its_budget() {
        let mut cold = Grove::load().surface;
        (cold.temperature, cold.rainfall, cold.forest) = (-10., 0., 0.);
        // The terrain is flat, so only the search itself takes its time.
        let border = 512;
        let mut config = Bundled::load().config;
        // Nobody could begin in the ruin that stands at the origin.
        config.ruins = None;
        let world = Generator::new(1, border, config);
        let edge = border / CHUNK_SIZE + 6;
        for column in (-edge..edge)
            .flat_map(|z| (-edge..edge).map(move |x| ColumnPos::new(x, z)))
        {
            world.reliefs.get_or_build(column, || {
                let surfaces = vec![cold; COLUMN_CELLS];
                crate::ColumnTerrain::new(surfaces, Vec::new())
            });
        }
        let mut survey = Survey::new(&world);
        let spawn = world.choose_spawn(&mut survey).unwrap();
        // Not even stones lie here, which only shows once the land is finished.
        assert_eq!(spawn.ground.xz(), IVec2::ZERO);
        assert_eq!(spawn.provisions.met(), 0);
        assert_eq!(survey.camp_goal, Camp::ENOUGH);
        let work = survey.work();
        // Rings of 16 blocks up to 512, whose last places touch the border.
        assert_eq!(work.candidates, 65 * 65, "{work}");
        // The columns that camps around the outermost candidates could reach.
        assert!(work.scouted <= 44 * 44, "{work}");
        // The columns around all candidates, each of them generated once.
        assert!(work.generated <= 36 * 36, "{work}");
        let once = work.candidates + work.scouted + work.generated;
        assert!(work.looks <= once, "{work}");
    }

    /// Only bushes that bear fruit in the first month feed somebody on the first day.
    #[test]
    fn berries_need_their_season_and_ground() {
        let Bundled { registry, config } = Bundled::load();
        let bush = |name: &str| registry.id(&format!("base:berry-bush-{name}"));
        for (start, ripe, green) in [
            (StartSeason::LateSummer, "blueberry", "strawberry"),
            (StartSeason::LateSummer, "lingonberry", "strawberry"),
            (StartSeason::Spring, "strawberry", "blueberry"),
        ] {
            let mut config = config.clone();
            let world = |config: &crate::WorldGenConfig| {
                let border = WorldBorder::DEFAULT_RADIUS;
                Generator::new(0, border, config.clone()).starting_in(start)
            };
            let first = world(&config);
            let berries = |z| -> Vec<_> {
                let berries = first.rules().first_berries(z);
                berries.map(|berry| Some(berry.green)).collect()
            };
            let north = berries(0);
            assert!(north.contains(&bush(ripe)), "{start:?}");
            assert!(!north.contains(&bush(green)), "{start:?}");
            // It is winter or late autumn south of the equator.
            let south = voxelith_climate::Latitude::at(60_000).hemisphere;
            assert_eq!(south, voxelith_climate::Hemisphere::South);
            assert_eq!(berries(60_000), []);
            assert!(first.rules().has_berries());
            let forage = config.layers.forage.as_mut().unwrap();
            let all = forage.berries.clone();
            forage.berries = all
                .iter()
                .filter(|berry| !north.contains(&Some(berry.green)))
                .cloned()
                .collect();
            assert!(!forage.berries.is_empty());
            assert!(!world(&config).rules().has_berries());
            let forage = config.layers.forage.as_mut().unwrap();
            forage.berries = all;
            forage.ground = Box::default();
            assert!(!world(&config).rules().has_berries());
        }
    }

    /// Measure how many worlds begin elsewhere because of the camp, and what that costs.
    #[test]
    #[ignore = "takes a minute"]
    fn camps_move_some_spawns() {
        let config = Bundled::load().config;
        let mut times = [Vec::new(), Vec::new()];
        let mut moved = Vec::new();
        for seed in 0..100 {
            let choices = [false, true].map(|camps| {
                let border = WorldBorder::DEFAULT_RADIUS;
                let world = Generator::new(seed, border, config.clone());
                let start = Instant::now();
                let mut survey = Survey::new(&world);
                if !camps {
                    survey.camp_goal = 0;
                }
                let spawn = world.choose_spawn(&mut survey).unwrap();
                times[usize::from(camps)].push(start.elapsed());
                spawn
            });
            let [before, after] = &choices;
            if before.ground != after.ground {
                moved.push(seed);
            }
            eprintln!(
                "seed {seed}: {} -> {}, camp {:?} in {:.0?}",
                before.ground,
                after.ground,
                after.camp,
                times[1].last().unwrap()
            );
            assert_eq!(after.provisions.met(), Provisions::ALL, "{seed}");
        }
        eprintln!("{} worlds begin elsewhere: {moved:?}", moved.len());
        for (name, times) in ["without", "with"].into_iter().zip(times) {
            let total: std::time::Duration = times.iter().sum();
            let longest = times.iter().max().unwrap();
            eprintln!(
                "{name} camps: average {:.2?}, longest {longest:.2?}",
                total / times.len() as u32
            );
        }
    }

    /// A pack needs both some shade and some ground for its boletes.
    #[test]
    fn boletes_need_trees_and_ground() {
        let mut config = Bundled::load().config;
        // A single species with ground of its own is enough of a forest.
        config.trees.ground = Box::default();
        let has_boletes = |config: &crate::WorldGenConfig| {
            let border = WorldBorder::DEFAULT_RADIUS;
            let world = Generator::new(0, border, config.clone());
            world.rules().has_boletes()
        };
        assert!(has_boletes(&config));
        config.trees.species.retain(|tree| tree.ground.is_empty());
        assert!(!config.trees.species.is_empty() && !has_boletes(&config));
        config.trees.ground = Box::new([config.layers.beach]);
        assert!(has_boletes(&config));
        // Bare rock serves as well where a pack wants it so.
        config.layers.layers.clear();
        assert!(!has_boletes(&config));
        let rock = config.strata.beds[0].block;
        config.layers.forage.as_mut().unwrap().ground = Box::new([rock]);
        assert!(has_boletes(&config));
    }

    /// A world without land starts at the origin, on the water instead of below it.
    #[test]
    fn spawn_falls_back_to_origin() {
        let mut grove = Grove::load();
        grove.surface.y = voxelith_core::SEA_LEVEL - 5;
        let world = grove.world(1);
        let water = f64::from(voxelith_core::SEA_LEVEL);
        assert_eq!(world.spawn_point(), DVec3::new(0.5, water, 0.5));
    }
}
