use super::Surface;
use crate::{
    BlockLayers, ColumnRules, LayerBlock, LayerGate, WorldSeed,
    climate::CellClimate,
    config::{BedPatch, LakeBed, Rocks, SeaBed},
    seed::NoisePatch,
};
use glam::IVec2;
use voxelith_core::{BlockId, SEA_LEVEL};

/// What a group of rocks does to one place on the floor of the sea.
#[derive(Clone, Copy, Default)]
pub(super) struct Outcrop {
    /// The block that replaces the common bed, with the number of its layers.
    pub cover: Option<(BlockId, u8)>,
    /// The number of blocks that the place stands above the common bed.
    pub rise: f32,
}

impl Surface {
    const PERMANENT_ICE_TEMP: f32 = -15.;
    const BEACH_ALTITUDE: std::ops::RangeInclusive<i32> = -2..=1;

    /// Count the cells up to the sea level, where flooding ends.
    fn flood_depth(&self) -> i32 {
        SEA_LEVEL - 1 - self.y
    }

    /// Count the open water above this surface. Dry ground has none.
    pub(crate) fn water_depth(&self) -> i32 {
        // A carved pool retains its original waterline above the removed cells.
        self.flood_depth().max(self.pool_depth.into())
    }

    /// Sand replaces the ground on both sides of a waterline by the sea.
    fn is_beach(&self) -> bool {
        self.seaside && Self::BEACH_ALTITUDE.contains(&(self.y - SEA_LEVEL))
    }

    /// Accept dry ground as high as the water of a lake, which lies next to it.
    pub(crate) fn is_shore(&self) -> bool {
        self.flood_depth() == 0 && !self.is_beach()
    }

    /// Only exposed fresh water can freeze, using temperature at sea level.
    pub(super) fn frozen(&self) -> bool {
        // A raised pool can have a bed below sea level but freezes only seasonally.
        self.pool_depth == 0
            && self.flood_depth() > 0
            && !self.seaside
            && self.temperature <= Self::PERMANENT_ICE_TEMP
    }
}

impl LayerGate {
    /// Apply all inclusive limits and any landform restriction at the rock surface.
    fn accepts(&self, s: &Surface, fertility: f32) -> bool {
        (self.min_y..=self.max_y).contains(&s.y)
            && (self.min_temp..=self.max_temp).contains(&s.temperature)
            && (self.min_rain..=self.max_rain).contains(&s.rainfall)
            && s.forest >= self.min_forest
            && (self.landforms.is_empty()
                || self.landforms.contains(&s.landform))
            && (self.min_fertility..=self.max_fertility).contains(&fertility)
    }
}

impl LakeBed {
    /// Bind each patch to its own noise field, preserving the pack's priority.
    pub(crate) fn seeded(self, seed: WorldSeed) -> LakeBed<NoisePatch> {
        LakeBed {
            block: self.block,
            thickness: self.thickness,
            patches: (WorldSeed::BED_PATCH..)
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

impl LakeBed<NoisePatch> {
    /// Pick the first patch at this place and depth, or else the common bed.
    fn block(&self, p: IVec2, depth: i32) -> BlockId {
        self.patches
            .iter()
            .find(|patch| patch.depth.contains(depth) && patch.noise.covers(p))
            .map_or(self.block, |patch| patch.block)
    }
}

impl SeaBed {
    /// Give the rocks noise fields of their own.
    pub(crate) fn seeded(self, seed: WorldSeed) -> SeaBed<NoisePatch> {
        let [patch, detail] = WorldSeed::SEA_ROCKS;
        SeaBed {
            block: self.block,
            thickness: self.thickness,
            rocks: self.rocks.map(|rocks| {
                Rocks::builder()
                    .block(rocks.block)
                    .rim(rocks.rim)
                    .height(rocks.height)
                    .patch(NoisePatch::new(seed, patch, rocks.patch))
                    .detail(NoisePatch::new(seed, detail, rocks.detail))
                    .build()
            }),
        }
    }
}

impl SeaBed<NoisePatch> {
    /// Shape the rocks of one place before the terrain is built.
    pub(super) fn outcrop(&self, p: IVec2, climate: &CellClimate) -> Outcrop {
        match &self.rocks {
            Some(rocks) if climate.is_seaside() => {
                rocks.outcrop(p, climate.offshore)
            },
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
    fn outcrop(&self, p: IVec2, offshore: f32) -> Outcrop {
        let depth = self.patch.intensity(p);
        if depth <= 0. {
            return Outcrop::default();
        }
        let detail =
            Self::GULLY + (1. - Self::GULLY) * self.detail.intensity(p);
        let shore =
            ((offshore - Self::FLAT) / (Self::FULL - Self::FLAT)).clamp(0., 1.);
        Outcrop {
            cover: Some(if depth > Self::RIM {
                // Enough to reach below the foot of most steps.
                (self.block, 4)
            } else {
                (self.rim, 2)
            }),
            rise: f32::from(self.height) * depth.sqrt() * detail * shore,
        }
    }
}

impl ColumnRules {
    /// Replace the exposed rock by the layers of dry ground or by a bed below water.
    pub(crate) fn cover(&self, s: &Surface, p: IVec2, line: &mut [BlockId]) {
        let depth = s.flood_depth();
        if depth <= 0 {
            return self.layers.cover(s, line);
        }
        let (block, thickness) = if !s.seaside {
            (self.lakebed.block(p, depth), self.lakebed.thickness)
        } else if let Some(rule) = &self.layers.shallows
            && depth <= rule.max_depth
            && s.temperature >= rule.min_temp
            && s.rainfall >= rule.min_rain
        {
            // Mangroves root in mud, even among rocks.
            (rule.block, 1)
        } else if let Some(rocks) = s.rocks {
            rocks
        } else if s.is_beach() {
            (self.layers.beach, self.seabed.thickness)
        } else {
            (self.seabed.block, self.seabed.thickness)
        };
        let solids = line
            .iter_mut()
            .take((s.y + 1).cast_unsigned() as usize)
            .rev()
            .take_while(|id| **id != BlockId::AIR);
        for id in solids.take(thickness.into()) {
            *id = block;
        }
    }
}

impl BlockLayers {
    /// Full soil cover sets the zero-exposure reference for loose stones.
    pub(crate) const MAX_SOIL_DEPTH: i32 = 4;
    const SOIL_HEIGHT_STEP: i32 = 40;

    /// Cover dry ground in file order without bridging gaps below a ledge.
    pub(super) fn cover(&self, s: &Surface, line: &mut [BlockId]) {
        let mut solids = line
            .iter_mut()
            .take((s.y + 1).cast_unsigned() as usize)
            .rev();
        let Some(top) = solids.next() else { return };
        let fertility = CellClimate::fertility(s.temperature, s.rainfall, s.y);
        let depth = (Self::MAX_SOIL_DEPTH
            - (s.y - SEA_LEVEL) / Self::SOIL_HEIGHT_STEP)
            .clamp(1, Self::MAX_SOIL_DEPTH)
            .cast_unsigned() as usize;
        let mut soil = std::iter::once(&mut *top)
            .chain(solids)
            .take(depth)
            .take_while(|id| **id != BlockId::AIR);
        for layer in &self.layers {
            if !layer.gate.accepts(s, fertility) {
                continue;
            }
            // Carving removes the glacier crust over a pool. Replaying the
            // profile for its bed (including tree roots) exposes the bog soil.
            if s.pool_depth > 0
                && matches!(layer.block, LayerBlock::Single(id) if id == self.ice)
            {
                continue;
            }
            let block = match &layer.block {
                LayerBlock::Single(id) => *id,
                LayerBlock::ByFertility(choices) => {
                    let Some(&(_, id)) =
                        choices.iter().find(|(min, _)| fertility >= *min)
                    else {
                        continue;
                    };
                    id
                },
            };
            for _ in 0..layer.thickness {
                let Some(id) = soil.next() else { break };
                *id = block;
            }
        }
        if s.is_beach() {
            *top = self.beach;
        } else if let Some(&grass) = self.grass.get(top) {
            *top = grass;
        }
    }

    /// Name the water that fills this place up to the sea level.
    pub(crate) fn water(&self, s: &Surface) -> BlockId {
        if s.seaside {
            self.salt_water
        } else {
            self.fresh_water
        }
    }

    /// Recognize both kinds of water.
    pub(crate) fn is_water(&self, id: BlockId) -> bool {
        [self.fresh_water, self.salt_water].contains(&id)
    }

    /// Flood all voids below sea level, freezing only the open lake surface.
    pub(super) fn flood(&self, s: &Surface, line: &mut [BlockId]) {
        let water = self.water(s);
        let submerged = line
            .get_mut(..SEA_LEVEL as usize)
            .expect("world includes sea level");
        for id in submerged.iter_mut() {
            if *id == BlockId::AIR {
                *id = water;
            }
        }
        if s.frozen() {
            *submerged.last_mut().expect("positive sea level") = self.ice;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Generator, WorldGenConfig};
    use std::path::Path;
    use voxelith_core::{BlockRegistry, Content, WorldBorder};

    struct Fixture {
        registry: BlockRegistry,
        world: Generator,
        surface: Surface,
    }

    impl From<&Path> for Fixture {
        /// Use identical surface conditions for both the bundled and fixture packs.
        fn from(root: &Path) -> Self {
            // Resolve each pack's own IDs so tests also exercise load-time rules.
            let registry = Content::load(root).unwrap().blocks;
            let config = WorldGenConfig::load(root, &registry).unwrap();
            let world = Generator::new(7, WorldBorder::DEFAULT_RADIUS, config);
            let surface = Surface::builder()
                .y(voxelith_core::SEA_LEVEL)
                .temperature(10.0)
                .rainfall(0.55)
                .forest(0.0)
                .build();
            Self {
                registry,
                world,
                surface,
            }
        }
    }

    impl Fixture {
        /// Keep the original surface tests on the bundled content.
        fn load() -> Self {
            Self::from(Path::new(BlockRegistry::BUNDLED_CONTENT))
        }

        /// The fixture maps wetland layers to a different landform index.
        fn biomes() -> Self {
            Self::from(Path::new(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/config/fixtures/valid"
            )))
        }

        /// Read the five uppermost cells from top down after applying the real rules.
        fn profile(&self) -> [BlockId; 5] {
            self.profile_at(IVec2::ZERO)
        }

        /// Repeat the profile elsewhere, where the patches of a lakebed differ.
        fn profile_at(&self, p: IVec2) -> [BlockId; 5] {
            let mut line = vec![
                self.id("granite");
                self.surface.y.cast_unsigned() as usize + 1
            ];
            self.world.rules().cover(&self.surface, p, &mut line);
            std::array::from_fn(|i| line[line.len() - 1 - i])
        }

        /// Describe a mild place at a distance from the coast.
        fn climate(offshore: f32) -> CellClimate {
            CellClimate::builder()
                .temperature(10.)
                .rainfall(0.5)
                .forest_noise(0.)
                .offshore(offshore)
                .build()
        }

        /// Use named materials so palette numbering cannot mask a wrong layer.
        fn id(&self, name: &str) -> BlockId {
            self.registry.id(&format!("base:{name}")).unwrap()
        }
    }

    /// Forest and temperature are inclusive, with snow and tundra taking priority.
    #[test]
    fn podzol_needs_forest() {
        // Exercise the actual pack's forest gate and tundra priority.
        let mut f = Fixture::load();
        for (temperature, forest, top) in [
            (4.0, 0.5, "podzol"),
            (4.0, 0.499, "soil-low-grass"),
            (4.01, 1.0, "soil-low-grass"),
            (-3.0, 1.0, "soil-tundra"),
            (-2.99, 1.0, "podzol"),
            (-10.0, 1.0, "snow"),
        ] {
            f.surface.temperature = temperature;
            f.surface.forest = forest;
            assert_eq!(f.profile()[0], f.id(top), "{temperature}, {forest}");
        }
    }

    /// Test both the fixture's lakeland gate and the shipped wetland gate.
    #[test]
    fn layer_restricted_to_landform() {
        // Both packs begin with flatlands. Only the base pack has an eighth
        // form, and its marsh gate must start at the first f32 above 5 °C.
        for (mut f, wet) in [(Fixture::biomes(), 6), (Fixture::load(), 7)] {
            for (landform, temperature, top) in [
                (0, 5.0, "soil-low-grass"),
                (0, 5.0_f32.next_up(), "soil-low-grass"),
                (wet, -18.0, "ice"),
                (wet, -10.0, "snow"),
                (wet, -3.0, "peat"),
                (wet, 5.0, "peat"),
                (wet, 5.0_f32.next_up(), "mud"),
            ] {
                f.surface.landform = landform;
                f.surface.temperature = temperature;
                assert_eq!(
                    f.profile()[0],
                    f.id(top),
                    "{landform}, {temperature}"
                );
            }
        }
    }

    /// The narrower hot desert wins at both thresholds and falls back to sand.
    #[test]
    fn red_sand_precedes_desert() {
        // A reversed order in the shipped pack would hide all red sand.
        let mut f = Fixture::load();
        for (temperature, rain, material) in [
            (26.0, 0.12, "sand-red"),
            (25.99, 0.12, "sand"),
            (26.0, 0.121, "sand"),
        ] {
            f.surface.temperature = temperature;
            f.surface.rainfall = rain;
            assert_eq!(f.profile()[..4], [f.id(material); 4]);
        }
    }

    /// Count actual water cells, retaining beaches on both sides of the waterline.
    #[test]
    fn tropical_shallows_use_mud() {
        // Check the depth and climate limits that the game actually loads.
        let mut f = Fixture::load();
        // Mangroves need the mud even where rocks stand.
        for rocks in [None, Some((f.id("andesite"), 4))] {
            f.surface.rocks = rocks;
            f.surface.seaside = true;
            for (depth, temp, rain, bed) in [
                (0, 20.0, 0.5, "sand"),
                (1, 20.0, 0.5, "mud"),
                (3, 20.0, 0.5, "mud"),
                (4, 20.0, 0.5, "sand"),
                (2, 19.99, 0.5, "sand"),
                (2, 20.0, 0.499, "sand"),
            ] {
                f.surface.y = voxelith_core::SEA_LEVEL - 1 - depth;
                f.surface.temperature = temp;
                f.surface.rainfall = rain;
                let profile = f.profile();
                let rocky = depth > 0 && rocks.is_some();
                let bed = match bed {
                    "sand" if rocky => "andesite",
                    bed => bed,
                };
                let case = format!("{depth}, {temp}, {rain}");
                assert_eq!(profile[0], f.id(bed), "{case}");
                if bed == "mud" {
                    assert_eq!(profile[1], f.id("granite"), "{case}");
                }
            }
        }
        // The same depth in fresh water stays a lake.
        f.surface.y = voxelith_core::SEA_LEVEL - 2;
        (f.surface.temperature, f.surface.rainfall) = (20., 0.5);
        f.surface.seaside = false;
        assert_ne!(f.profile()[0], f.id("mud"));
    }

    /// Glacier and snowfield rules take priority over the underlying soil.
    #[test]
    fn glacier_below_minus_18() {
        let mut f = Fixture::load();
        for t in [-22.0, -18.0] {
            f.surface.temperature = t;
            assert_eq!(f.profile()[..3], [f.id("ice"); 3]);
        }
        // Below the snowfield, tundra begins exactly at its cold threshold.
        for (temp, soil) in [
            (-14.01, "soil-low"),
            (-14.0, "soil-tundra"),
            (-10.0, "soil-tundra"),
        ] {
            f.surface.temperature = temp;
            assert_eq!(f.profile()[..2], [f.id("snow"), f.id(soil)], "{temp}");
        }
    }

    /// Both heat and dryness must pass, including their exact thresholds.
    #[test]
    fn desert_hot_dry() {
        let mut f = Fixture::load();
        f.surface.temperature = 20.0;
        f.surface.rainfall = 0.25;
        assert_eq!(f.profile()[..4], [f.id("sand"); 4]);
        f.surface.rainfall = 0.26;
        assert_ne!(f.profile()[0], f.id("sand"));
        f.surface.rainfall = 0.25;
        f.surface.temperature = 19.99;
        assert_ne!(f.profile()[0], f.id("sand"));
    }

    /// Select the highest matching fertility tier.
    #[test]
    fn topsoil_by_fertility() {
        let mut f = Fixture::load();
        for (fertility, tier) in [
            (0.0, "low"),
            (0.299, "low"),
            (0.3, "medium"),
            (0.599, "medium"),
            (0.6, "high"),
            (1.0, "high"),
        ] {
            // At 15 degrees and sea level the warmth and altitude factors are one.
            f.surface.temperature = 15.0;
            f.surface.rainfall = fertility;
            assert_eq!(f.profile()[0], f.id(&format!("soil-{tier}-grass")));
        }
    }

    /// Grass conversion must preserve the three underlying soil blocks.
    #[test]
    fn grass_only_on_top() {
        let f = Fixture::load();
        let profile = f.profile();
        assert_eq!(profile[0], f.id("soil-medium-grass"));
        assert_eq!(profile[1..4], [f.id("soil-medium"); 3]);
        assert_eq!(profile[4], f.id("granite"));
    }

    /// Depth drops every forty blocks but never below one.
    #[test]
    fn soil_depth_shrinks_with_altitude() {
        let mut f = Fixture::load();
        for (altitude, depth) in
            [(0, 4), (39, 4), (40, 3), (80, 2), (120, 1), (200, 1)]
        {
            f.surface.y = voxelith_core::SEA_LEVEL + altitude;
            assert_eq!(
                f.profile().iter().position(|&id| id == f.id("granite")),
                Some(depth)
            );
        }
    }

    /// Beaches and the sea both start where land has sunk almost to the waterline.
    #[test]
    fn beach_on_both_sides_of_the_waterline() {
        let mut f = Fixture::load();
        // Give the beach a material of its own, unlike the bed below.
        let red = f.id("sand-red");
        f.world.rules.layers.beach = red;
        for altitude in -3..=2 {
            f.surface.y = voxelith_core::SEA_LEVEL + altitude;
            f.surface.seaside = false;
            assert_ne!(f.profile()[0], red);
            f.surface.seaside = true;
            assert_eq!(f.profile()[0] == red, (-2..=1).contains(&altitude));
        }
    }

    /// Water changes from fresh to salt in the same place as the bed below it.
    #[test]
    fn beds_of_lakes_and_of_the_sea() {
        let mut f = Fixture::load();
        f.surface.y -= 10;
        let [gravel, mud, sand, stone, rock] =
            ["gravel", "mud", "sand", "andesite", "granite"]
                .map(|code| f.id(code));
        let layers = &f.world.rules().layers;
        let [fresh, salt] = [layers.fresh_water, layers.salt_water];
        let [top, below, base, ..] = f.profile();
        assert!([gravel, mud].contains(&top));
        assert_eq!([below, base], [top, rock]);
        assert_eq!(f.world.rules().layers.water(&f.surface), fresh);
        f.surface.seaside = true;
        assert_eq!(f.world.rules().layers.water(&f.surface), salt);
        assert_eq!(f.profile(), [sand, sand, sand, rock, rock]);
        f.surface.rocks = Some((stone, 4));
        assert_eq!(f.profile(), [stone, stone, stone, stone, rock]);
    }

    /// Rocks cover their share of the shelf and rise from the beach on.
    #[test]
    fn rocks_rise_from_the_shelf() {
        let f = Fixture::load();
        let seabed = &f.world.rules().seabed;
        let height = f32::from(seabed.rocks.as_ref().unwrap().height);
        let covers = [("gravel", 2), ("andesite", 4)]
            .map(|(code, layers)| Some((f.id(code), layers)));
        let [land, edge, shore, shelf] =
            [0.2, 0.201, 0.3, 0.8].map(Fixture::climate);
        let (mut rocky, mut highest) = (0, 0_f32);
        for i in 0..128 * 128 {
            let p = IVec2::new(i % 128, i / 128) * 7;
            let rock = seabed.outcrop(p, &shelf);
            assert!((0. ..=height).contains(&rock.rise));
            assert_eq!(rock.rise > 0., covers.contains(&rock.cover));
            rocky += usize::from(rock.cover.is_some());
            highest = highest.max(rock.rise);
            // The same patch lies flat at the beach and is missing on land.
            for beach in [&edge, &shore].map(|c| seabed.outcrop(p, c)) {
                assert_eq!((beach.cover, beach.rise), (rock.cover, 0.));
            }
            assert_eq!(seabed.outcrop(p, &land).cover, None);
        }
        let share = rocky as f64 / f64::from(128 * 128);
        assert!((share - 0.35).abs() < 0.05, "{share}");
        assert!(highest > 0.9 * height, "{highest}");
    }

    /// The ground follows its rocks, compared with the same sea without any.
    #[test]
    fn rocks_lift_the_ground() {
        let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
        let registry = Content::load(root).unwrap().blocks;
        let mut config = WorldGenConfig::load(root, &registry).unwrap();
        config.land_cover = 0.;
        let generator =
            |config| Generator::new(7, WorldBorder::DEFAULT_RADIUS, config);
        let rocky = generator(config.clone());
        config.seabed.rocks = None;
        let bare = generator(config);
        let sea = Fixture::climate(2.);
        let mut highest = 0;
        for i in 0..64 * 64 {
            let p = IVec2::new(i % 64, i / 64) * 3;
            let [ground, sand] =
                [&rocky, &bare].map(|world| world.surface_height(p.x, p.y));
            let [rise, none] = [&rocky, &bare]
                .map(|world| world.rules().seabed.outcrop(p, &sea).rise);
            assert_eq!(none, 0.);
            let lifted = (ground - sand) as f32;
            assert!((lifted - rise).abs() < 1.5, "{p}: {lifted}, {rise}");
            highest = highest.max(ground - sand);
        }
        assert!(highest >= 3, "{highest}");
    }

    /// Mud lies in deep water and sand near the shore, each on its share of the bed.
    #[test]
    fn lakebed_patches_match_their_cover() {
        let mut f = Fixture::load();
        let materials = ["mud", "sand", "gravel"].map(|code| f.id(code));
        // At four blocks both can occur, and mud takes its share first.
        for (depth, expected) in [
            (2, [0., 0.4, 0.6]),
            (4, [0.4, 0.24, 0.36]),
            (9, [0.4, 0., 0.6]),
        ] {
            f.surface.y = SEA_LEVEL - 1 - depth;
            let mut counts = [0; 3];
            for z in -64..64 {
                for x in -64..64 {
                    let top = f.profile_at(IVec2::new(x, z) * 9)[0];
                    let i = materials.iter().position(|&id| id == top).unwrap();
                    counts[i] += 1;
                }
            }
            for (count, share) in counts.into_iter().zip(expected) {
                let actual = f64::from(count) / f64::from(128 * 128);
                assert!(
                    (actual - share).abs() < 0.05,
                    "depth {depth}: {counts:?}"
                );
            }
        }
    }
}
