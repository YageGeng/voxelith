//! The beds of lakes, and rocks and reefs on top of the finished floor of the sea.
use std::ops::RangeInclusive;

use glam::IVec2;
use voxelith_core::{BlockId, SEA_LEVEL, smoothstep};

use super::Surface;
use crate::{
    WorldSeed,
    climate::CellClimate,
    config::{Bed, BedPatch, Curve, Reef, Rocks, SeaBed},
    seed::{NoisePatch, PatchSize},
};

impl Bed {
    /// Bind each patch to its own noise field from `channel` on, preserving the
    /// pack's priority.
    pub(crate) fn seeded(
        self,
        seed: WorldSeed,
        channel: u32,
    ) -> Bed<NoisePatch> {
        Bed {
            block: self.block,
            thickness: self.thickness,
            patches: (channel..)
                .zip(self.patches)
                .map(|(channel, patch)| BedPatch {
                    block: patch.block,
                    depth: patch.depth,
                    noise: NoisePatch::new(seed, channel, patch.noise),
                })
                .collect(),
        }
    }
}

impl Bed<NoisePatch> {
    /// Pick the first patch at this place and depth, or else the common bed.
    pub(super) fn block(&self, p: IVec2, depth: i32) -> BlockId {
        self.patches
            .iter()
            .find(|patch| patch.depth.contains(depth) && patch.noise.covers(p))
            .map_or(self.block, |patch| patch.block)
    }
}

/// What rocks or a reef do to one place on the floor of the sea.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Outcrop {
    /// The block that replaces the common bed, with the number of its layers.
    pub cover: Option<(BlockId, u8)>,
    /// The number of blocks on top of the old floor.
    pub rise: u8,
}

impl SeaBed {
    /// Steps of three to four blocks in width, for rocks as well as for reefs.
    pub(crate) const STEPS: PatchSize = PatchSize {
        wavelength: 7.,
        cover: 0.6,
    };

    /// Give the rocks and the reefs noise fields of their own.
    pub(crate) fn seeded(self, seed: WorldSeed) -> SeaBed<NoisePatch> {
        let noise = |channel, size| NoisePatch::new(seed, channel, size);
        let rocks = self.rocks.map(|rocks| {
            let [patch, detail] = WorldSeed::SEA_ROCKS;
            Rocks::builder()
                .block(rocks.block)
                .rim(rocks.rim)
                .height(rocks.height)
                .patch(noise(patch, rocks.patch))
                .detail(noise(detail, rocks.detail))
                .build()
        });
        let reef = self.reef.map(|reef| {
            let [patch, detail, grooves] = WorldSeed::REEF;
            Reef::builder()
                .min_temp(reef.min_temp)
                .height(reef.height)
                .crest(reef.crest)
                .rim(reef.rim)
                .rock(reef.rock.seeded(seed, WorldSeed::REEF_PATCH))
                .patch(noise(patch, reef.patch))
                .detail(noise(detail, reef.detail))
                .grooves(noise(grooves, reef.grooves))
                .build()
        });
        SeaBed::builder()
            .block(self.block)
            .thickness(self.thickness)
            .rocks(rocks)
            .reef(reef)
            .build()
    }
}

impl SeaBed<NoisePatch> {
    /// Rocks and reefs need this many degrees to grow from nothing to their full height.
    const FADE: f32 = 2.;

    /// Shape the rocks or the reef on one place of the finished floor.
    pub(super) fn outcrop(
        &self,
        p: IVec2,
        climate: &CellClimate,
        floor: i32,
    ) -> Outcrop {
        if !climate.is_seaside() {
            return Outcrop::default();
        }
        let warmth = self.reef.as_ref().map_or(f32::NEG_INFINITY, |reef| {
            (climate.temperature - reef.min_temp) / Self::FADE
        });
        // The climate scatters the border between both, so nothing may stand there.
        let growth = warmth.abs().min(1.);
        match (&self.reef, &self.rocks) {
            (Some(reef), _) if warmth >= 0. => {
                reef.outcrop(p, climate.offshore, growth, floor)
            },
            (_, Some(rocks)) => rocks.outcrop(p, climate.offshore, growth),
            _ => Outcrop::default(),
        }
    }
}

impl Rocks<NoisePatch> {
    /// The share of a patch that belongs to its rim.
    const RIM: f32 = 0.13;
    /// Rocks lie flat near the beach and reach their full height at this distance.
    const FLAT: f32 = 0.3;
    const FULL: f32 = 0.5;
    /// Even the lowest gully keeps this share of the height around it.
    const GULLY: f32 = 0.35;

    /// Raise the middle of a patch and cut it into steps and gullies.
    #[expect(clippy::cast_sign_loss, reason = "all factors are positive")]
    fn outcrop(&self, p: IVec2, offshore: f32, growth: f32) -> Outcrop {
        let depth = self.patch.intensity(p);
        if depth <= 0. {
            return Outcrop::default();
        }
        let detail =
            Self::GULLY + (1. - Self::GULLY) * self.detail.intensity(p);
        let shore =
            ((offshore - Self::FLAT) / (Self::FULL - Self::FLAT)).clamp(0., 1.);
        let height = f32::from(self.height) * growth * shore;
        Outcrop {
            cover: Some(if depth > Self::RIM {
                // Enough to reach below the foot of most steps.
                (self.block, 4)
            } else {
                (self.rim, 2)
            }),
            rise: (height * depth.sqrt() * detail).round() as u8,
        }
    }
}

impl Reef {
    /// Half of the world on either side makes the longest borders for the grooves.
    pub(crate) const GROOVES: PatchSize = PatchSize {
        wavelength: 26.,
        cover: 0.5,
    };
}

impl Reef<NoisePatch> {
    /// How much the distance from the coast lowers the noise of the patches. Reefs
    /// crowd along the outer edge of the shelf and leave a lagoon behind them.
    const CROWD: [(f32, f32); 6] = [
        (0.30, -0.91),
        (0.46, -0.52),
        (0.58, -0.26),
        (0.66, 0.),
        (0.78, 0.),
        (0.90, -0.61),
    ];
    /// Shallower floors have no room for a reef, and deeper ones no light for corals.
    const DEPTH: RangeInclusive<i32> = 3..=Surface::DAYLIGHT;
    /// So many blocks before that end a reef begins to sink to the floor.
    const DIM: f32 = 4.;
    /// So far below the edge of the patches the noise still leaves a ring of sand.
    const RING: f32 = 0.05;
    /// So far above the edge a reef has reached its full height.
    const SLOPE: f32 = 0.12;
    /// Grooves are bare up to this margin and need another one to close.
    const GROOVE: f32 = 0.05;
    /// The wall of a groove starts at this share of the height.
    const WALL: f32 = 0.25;
    /// The steps in the top are up to this deep.
    const STEP: f32 = 2.;

    /// Stack rock on the floor up to an even level below the surface.
    #[expect(
        clippy::cast_sign_loss,
        reason = "the rise is clamped to nonnegative values"
    )]
    fn outcrop(
        &self,
        p: IVec2,
        offshore: f32,
        growth: f32,
        floor: i32,
    ) -> Outcrop {
        let depth = SEA_LEVEL - 1 - floor;
        if !Self::DEPTH.contains(&depth) {
            return Outcrop::default();
        }
        let crowd = Curve::follow(&Self::CROWD, offshore);
        let margin = self.patch.margin(p) as f32 + crowd;
        if margin <= -Self::RING {
            return Outcrop::default();
        }
        let root = self.rock.thickness;
        // From zero in the middle of a groove to one at its edge
        let aside = self.grooves.margin(p).abs() as f32 / Self::GROOVE;
        if margin <= 0. || aside <= 1. {
            return Outcrop {
                cover: Some((self.rim, root)),
                rise: 0,
            };
        }
        let room = (depth - i32::from(self.crest)) as f32;
        let light = (Self::DEPTH.end() + 1 - depth) as f32 / Self::DIM;
        let height = (f32::from(self.height) * growth.min(light)).min(room);
        let wall = Self::WALL + (1. - Self::WALL) * smoothstep(aside - 1.);
        let steps = Self::STEP * self.detail.intensity(p);
        let rise = smoothstep(margin / Self::SLOPE) * (height * wall - steps);
        let rise = rise.max(0.).round() as u8;
        let rock = self.rock.block(p, depth - i32::from(rise));
        Outcrop {
            cover: Some((rock, root + rise)),
            rise,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeSet, path::Path};

    use super::*;
    use crate::{Generator, WorldGenConfig};
    use voxelith_core::{BlockRegistry, Content, WorldBorder};

    /// The floor of the bundled sea, tried at any depth, warmth and distance.
    struct Floor {
        registry: BlockRegistry,
        config: WorldGenConfig,
        bed: SeaBed<NoisePatch>,
    }

    impl Floor {
        /// Halfway along the outer edge of the shelf, where reefs crowd most.
        const EDGE: f32 = 0.72;
        /// Warm enough for reefs of full height.
        const REEFS: [f32; 2] = [26., Self::EDGE];
        const SIDE: i32 = 128;

        /// Load the bundled pack with one change to its floor of the sea.
        fn with(change: impl FnOnce(&mut SeaBed)) -> Self {
            let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
            let registry = Content::load(root).unwrap().blocks;
            let mut config = WorldGenConfig::load(root, &registry).unwrap();
            change(&mut config.seabed);
            Self {
                bed: config.seabed.clone().seeded(WorldSeed(7)),
                registry,
                config,
            }
        }

        /// Look up a block of the bundled pack.
        fn id(&self, code: &str) -> BlockId {
            self.registry.id(&format!("base:{code}")).unwrap()
        }

        /// Shape one place of an even floor below so many cells of water.
        fn at(
            &self,
            p: IVec2,
            [temperature, offshore]: [f32; 2],
            depth: i32,
        ) -> Outcrop {
            let climate = CellClimate::builder()
                .temperature(temperature)
                .rainfall(0.5)
                .forest_noise(0.)
                .offshore(offshore)
                .build();
            self.bed.outcrop(p, &climate, SEA_LEVEL - 1 - depth)
        }

        /// Spread many places over a wide area.
        fn places() -> impl Iterator<Item = IVec2> {
            (0..Self::SIDE * Self::SIDE)
                .map(|i| IVec2::new(i % Self::SIDE, i / Self::SIDE) * 7)
        }

        /// Shape all of them with one temperature and distance from the coast.
        fn everywhere(
            &self,
            climate: [f32; 2],
            depth: i32,
        ) -> impl Iterator<Item = Outcrop> {
            Self::places().map(move |p| self.at(p, climate, depth))
        }

        /// Measure the share of all places that some of the blocks cover.
        fn share(
            &self,
            climate: [f32; 2],
            depth: i32,
            test: impl Fn(BlockId) -> bool,
        ) -> f64 {
            let covers = self.everywhere(climate, depth);
            let blocks = covers.filter_map(|p| p.cover).map(|(id, _)| id);
            blocks.filter(|&id| test(id)).count() as f64
                / f64::from(Self::SIDE * Self::SIDE)
        }
    }

    /// Rocks cover their share of the shelf and rise from the beach on.
    #[test]
    fn rocks_rise_from_the_shelf() {
        let floor = Floor::with(|_| {});
        let height = floor.config.seabed.rocks.as_ref().unwrap().height;
        let covers = [("gravel", 2), ("andesite", 4)]
            .map(|(code, layers)| Some((floor.id(code), layers)));
        let mut highest = 0;
        for p in Floor::places() {
            let [shelf, shore, edge, land] = [0.8, 0.3, 0.201, 0.2]
                .map(|offshore| floor.at(p, [10., offshore], 9));
            assert!(shelf.cover.is_none() || covers.contains(&shelf.cover));
            assert!(shelf.rise == 0 || shelf.cover.is_some());
            highest = highest.max(shelf.rise);
            // The same patch lies flat at the beach and is missing on land.
            for beach in [shore, edge] {
                assert_eq!((beach.cover, beach.rise), (shelf.cover, 0));
            }
            assert_eq!(land, Outcrop::default());
        }
        assert_eq!(highest, height);
        let share = floor.share([10., 0.8], 9, |_| true);
        assert!((share - 0.35).abs() < 0.05, "{share}");
    }

    /// The ground follows its rocks, compared with the same sea without any.
    #[test]
    fn rocks_lift_the_ground() {
        let rocky = Floor::with(|_| {});
        let bare = Floor::with(|bed| (bed.rocks, bed.reef) = (None, None));
        let worlds = [&rocky, &bare].map(|floor| {
            let mut config = floor.config.clone();
            config.land_cover = 0.;
            Generator::new(7, WorldBorder::DEFAULT_RADIUS, config)
        });
        let mut highest = 0;
        for i in 0..64 * 64 {
            let p = IVec2::new(i % 64, i / 64) * 3;
            let [ground, sand] = worlds
                .each_ref()
                .map(|world| world.surface_height(p.x, p.y));
            // A cold sea far from any coast
            let [rocks, none] = [&rocky, &bare]
                .map(|floor| floor.at(p, [-5., 2.], SEA_LEVEL - 1 - sand));
            assert_eq!(ground - sand, i32::from(rocks.rise), "{p}");
            assert_eq!(none, Outcrop::default());
            highest = highest.max(rocks.rise);
        }
        assert!(highest >= 3, "{highest}");
    }

    /// The top of a reef is even, whatever the depth of the floor, and never comes
    /// closer to the surface than its crest. Towards the deep it sinks to the floor.
    #[test]
    fn reefs_stop_below_the_surface() {
        let floor = Floor::with(|_| {});
        let reef = floor.config.seabed.reef.as_ref().unwrap();
        let (height, crest) = (i32::from(reef.height), i32::from(reef.crest));
        let sand = floor.id("sand-coral");
        for depth in 0..=20 {
            let places: Vec<_> =
                floor.everywhere(Floor::REEFS, depth).collect();
            let highest =
                places.iter().map(|place| i32::from(place.rise)).max();
            if !(3..=16).contains(&depth) {
                assert!(places.iter().all(|&p| p == Outcrop::default()));
                continue;
            }
            let height = match depth {
                14 => 7,
                15 => 5,
                16 => 2,
                _ => height.min(depth - crest),
            };
            assert_eq!(highest, Some(height), "{depth}");
            for Outcrop { cover, rise } in places {
                let Some((block, layers)) = cover else {
                    assert_eq!(rise, 0);
                    continue;
                };
                // Sand lies flat, and the rock reaches below the old floor.
                assert!(rise == 0 || block != sand, "{depth}");
                assert_eq!(layers, 3 + rise, "{depth}");
            }
        }
    }

    /// Neither a tall nor a deep reef of a custom pack leaves the water.
    #[test]
    fn extreme_reefs_stay_in_the_water() {
        for (height, crest) in [(255, 1), (255, 9), (1, 255)] {
            let floor = Floor::with(|bed| {
                let reef = bed.reef.as_mut().unwrap();
                (reef.height, reef.crest) = (height, crest);
            });
            for depth in [3, 16] {
                let most = (depth - i32::from(crest)).clamp(0, height.into());
                let places = floor.everywhere(Floor::REEFS, depth);
                let highest = places.map(|place| i32::from(place.rise)).max();
                assert_eq!(highest, Some(most), "{height}, {crest}, {depth}");
            }
        }
    }

    /// Grooves of sand cut through the rock. Their walls start low, and between them
    /// only small steps lower the top.
    #[test]
    fn grooves_cut_through_reefs() {
        let floor = Floor::with(|_| {});
        let sand = floor.id("sand-coral");
        let share = floor.share(Floor::REEFS, 10, |id| id == sand);
        // The ring around the patches alone makes less than half of that.
        assert!((0.13..0.20).contains(&share), "{share}");
        let reef = floor.bed.reef.as_ref().unwrap();
        let mut counts = [0; 3];
        for p in Floor::places().filter(|&p| reef.patch.margin(p) > 0.12) {
            let (kind, rises) = match reef.grooves.margin(p).abs() {
                ..0.05 => (0, 0..=0),
                ..0.06 => (1, 0..=3),
                0.10.. => (2, 7..=9),
                _ => continue,
            };
            let Outcrop { rise, .. } = floor.at(p, Floor::REEFS, 13);
            assert!(rises.contains(&rise), "{p}: {rise}, not in {rises:?}");
            counts[kind] += 1;
        }
        assert!(counts.into_iter().all(|count| count > 100), "{counts:?}");
    }

    /// Reefs crowd along the outer edge of the shelf and leave a lagoon near the coast.
    #[test]
    fn reefs_crowd_along_the_shelf() {
        let floor = Floor::with(|_| {});
        let cover = floor.config.seabed.reef.as_ref().unwrap().patch.cover;
        let sand = floor.id("sand-coral");
        let share =
            |offshore| floor.share([26., offshore], 10, |id| id != sand);
        // The grooves take their part of the patches.
        let most = share(Floor::EDGE);
        assert!((0.7 * cover..cover).contains(&most), "{most}");
        for (offshore, range) in [
            (0.25, 0. ..0.001),
            (0.40, 0. ..0.03),
            (0.46, 0.01..0.10),
            (0.58, 0.20..0.40),
            (0.92, 0. ..0.03),
        ] {
            let share = share(offshore);
            assert!(range.contains(&share), "{offshore}: {share}");
        }
        // Patches that cover nothing leave no sand behind either.
        let bare =
            Floor::with(|bed| bed.reef.as_mut().unwrap().patch.cover = 0.);
        let mut places = bare.everywhere(Floor::REEFS, 10);
        assert!(places.all(|place| place == Outcrop::default()));
    }

    /// Where the climate changes from rocks to reefs, neither of them stands up.
    #[test]
    fn rocks_and_reefs_meet_flat() {
        let floor = Floor::with(|_| {});
        let stone = [floor.id("andesite"), floor.id("gravel")];
        let highest = |temperature| {
            let mut kinds = BTreeSet::new();
            let mut highest = 0;
            for Outcrop { cover, rise } in
                floor.everywhere([temperature, Floor::EDGE], 12)
            {
                highest = highest.max(rise);
                kinds.extend(cover.map(|(id, _)| stone.contains(&id)));
            }
            let [rocks] = kinds.into_iter().collect::<Vec<_>>()[..] else {
                panic!("rocks among the reefs at {temperature}");
            };
            (rocks, highest)
        };
        for (temperature, expected) in [
            (-10., (true, 4)),
            (20., (true, 4)),
            (21., (true, 2)),
            (21.99, (true, 0)),
            (22., (false, 0)),
            (23., (false, 5)),
            (24., (false, 9)),
            (30., (false, 9)),
        ] {
            assert_eq!(highest(temperature), expected, "{temperature}");
        }
        // Without reefs the rocks of the cold sea lie everywhere.
        let floor = Floor::with(|bed| bed.reef = None);
        let share = floor.share(Floor::REEFS, 12, |id| stone.contains(&id));
        assert!((share - 0.35).abs() < 0.05, "{share}");
    }

    /// Every colour of the rock takes its part.
    #[test]
    fn reefs_change_their_colour() {
        let floor = Floor::with(|_| {});
        let share = |code| {
            let rock = floor.id(code);
            floor.share(Floor::REEFS, 10, |id| id == rock)
        };
        for code in ["reef-rock-gray", "reef-rock-rose", "reef-rock-olive"] {
            assert!(share(code) > 0.1, "{code}");
        }
    }
}
