use super::Surface;
use crate::{
    BlockLayers, ColumnRules, Deposit, LayerBlock, LayerGate,
    climate::CellClimate,
};
use glam::IVec2;
use voxelith_core::{BlockId, SEA_LEVEL};

impl Surface {
    const PERMANENT_ICE_TEMP: f32 = -15.;
    const BEACH_ALTITUDE: std::ops::RangeInclusive<i32> = -2..=1;
    /// Each cell of water takes one of the sixteen levels of light.
    pub(super) const DAYLIGHT: i32 = 16;

    /// Count the cells up to the sea level, where flooding ends.
    fn flood_depth(&self) -> i32 {
        // Caves only open on dry land, and no water gets into their mouths.
        SEA_LEVEL - 1 - self.natural().y
    }

    /// Count the open water above this surface. Dry ground has none.
    pub(crate) fn water_depth(&self) -> i32 {
        // A carved pool retains its original waterline above the removed cells.
        self.flood_depth().max(self.pool_depth.into())
    }

    /// Find open water that is not part of the sea.
    pub(crate) fn has_fresh_water(&self) -> bool {
        self.water_depth() > 0 && !self.seaside && !self.frozen()
    }

    /// Sand replaces the ground on both sides of a waterline by the sea.
    pub(crate) fn is_beach(&self) -> bool {
        self.seaside
            && !self.is_barren()
            && Self::BEACH_ALTITUDE.contains(&(self.y - SEA_LEVEL))
    }

    /// Find the ground that the sea washes: its beaches, and its floor as deep as light
    /// reaches.
    pub(crate) fn is_washed(&self) -> bool {
        self.is_beach()
            || self.seaside
                && (1..=Self::DAYLIGHT).contains(&self.flood_depth())
    }

    /// Accept dry ground as high as the water of a lake, which lies next to it.
    pub(crate) fn is_shore(&self) -> bool {
        self.flood_depth() == 0 && !self.is_barren() && !self.is_beach()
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

impl Deposit {
    /// Check the height and the climate, which cost less than the noise of the patches.
    fn suits(&self, s: &Surface) -> bool {
        -s.flood_depth() <= self.max_rise.into()
            && s.temperature >= self.min_temp
            && s.rainfall >= self.min_rain
    }
}

impl ColumnRules {
    /// Name the ground of a place. A carved pool keeps the soil below the removed cells.
    pub(crate) fn ground(&self, surface: &Surface, p: IVec2) -> BlockId {
        let mut original = *surface;
        original.y += i32::from(surface.pool_depth);
        let mut soil =
            [self.strata.base_rock; BlockLayers::MAX_SOIL_DEPTH as usize];
        let cells = soil
            .get_mut(..=usize::from(surface.pool_depth))
            .expect("shallow pool");
        self.cover(&original, p, cells);
        soil[0]
    }

    /// Replace the exposed rock by the layers of dry ground or by a bed below water.
    pub(crate) fn cover(&self, s: &Surface, p: IVec2, line: &mut [BlockId]) {
        let depth = s.flood_depth();
        let grown = depth <= 0 && self.layers.cover(s, line);
        let mut solids = line
            .iter_mut()
            .take((s.y + 1).cast_unsigned() as usize)
            .rev()
            .take_while(|id| **id != BlockId::AIR);
        let (block, thickness) = if depth <= 0 {
            // Only grass gives way, so beaches, bogs and tundra stay as they are.
            if grown
                && let Some((deposit, _)) =
                    self.deposits.iter().find(|(deposit, patch)| {
                        deposit.suits(s) && patch.covers(p)
                    })
                && let Some(top) = solids.next()
            {
                *top = deposit.top;
                (deposit.block, deposit.thickness - 1)
            } else {
                return;
            }
        } else if !s.seaside {
            (self.lakebed.block(p, depth), self.lakebed.thickness)
        } else if let Some(cover) = s.cover {
            cover
        } else if let Some(rule) = &self.layers.shallows
            && depth <= rule.max_depth
            && s.temperature >= rule.min_temp
            && s.rainfall >= rule.min_rain
        {
            // Mangroves root in the mud between the rocks.
            (rule.block, 1)
        } else if s.is_beach() {
            (self.layers.beach, self.seabed.thickness)
        } else {
            (self.seabed.block, self.seabed.thickness)
        };
        for id in solids.take(thickness.into()) {
            *id = block;
        }
    }
}

impl BlockLayers {
    /// Full soil cover sets the zero-exposure reference for loose stones.
    pub(crate) const MAX_SOIL_DEPTH: i32 = 4;
    const SOIL_HEIGHT_STEP: i32 = 40;

    /// Cover dry ground in file order without bridging gaps below a ledge, and tell
    /// whether grass grows on it.
    fn cover(&self, s: &Surface, line: &mut [BlockId]) -> bool {
        let mut solids = line
            .iter_mut()
            .take((s.y + 1).cast_unsigned() as usize)
            .rev();
        let Some(top) = solids.next() else {
            return false;
        };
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
            return false;
        }
        let Some(&grass) = self.grass.get(top) else {
            return false;
        };
        *top = grass;
        true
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
    use crate::tests::Bundled;
    use crate::{
        Generator, WorldGenConfig, WorldSeed,
        seed::{NoisePatch, PatchSize},
    };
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
            Self::new(registry, config)
        }
    }

    impl Fixture {
        /// Grow a world from a pack that is already loaded.
        fn new(registry: BlockRegistry, config: WorldGenConfig) -> Self {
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

        /// Keep the original surface tests on the bundled content.
        fn load() -> Self {
            let Bundled { registry, config } = Bundled::load();
            Self::new(registry, config)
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
        // Mangroves need the mud, but rocks and reefs stand first.
        for rocks in [None, Some((f.id("andesite"), 4))] {
            f.surface.cover = rocks;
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
                let bed = if rocky { "andesite" } else { bed };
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
            (-14.01, "soil-poor"),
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
            (0.0, "poor"),
            (0.119, "poor"),
            (0.12, "low"),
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

    /// Clay takes the place of the grass in low, mild and damp places, below its own turf.
    #[test]
    fn clay_replaces_the_grass_of_low_damp_land() {
        let mut f = Fixture::load();
        // Patches without a gap leave the choice to the place alone.
        let everywhere = PatchSize {
            wavelength: 1.,
            cover: 1.,
        };
        let [(_, patch)] = f.world.rules.deposits.as_mut() else {
            panic!("clay is the only deposit");
        };
        *patch = NoisePatch::new(WorldSeed(7), 0, everywhere);
        let [turf, clay, soil, rock] =
            ["clay-soil-grass", "clay-soil", "soil-medium", "granite"]
                .map(|code| f.id(code));
        assert_eq!(f.profile(), [turf, clay, clay, soil, rock]);
        // Plants and trees ask for the ground before anything is written.
        assert_eq!(f.world.rules().ground(&f.surface, IVec2::ZERO), turf);
        // A ledge keeps its clay above the gap.
        let y = f.surface.y.cast_unsigned() as usize;
        let mut ledge = vec![rock; y + 1];
        ledge[y - 2] = BlockId::AIR;
        f.world.rules().cover(&f.surface, IVec2::ZERO, &mut ledge);
        assert_eq!(ledge[y - 3..], [rock, BlockId::AIR, clay, turf]);

        let shore = SEA_LEVEL - 1;
        for (rise, temperature, rainfall, top) in [
            (0, 10., 0.55, "clay-soil-grass"),
            (8, 10., 0.55, "clay-soil-grass"),
            (9, 10., 0.55, "soil-medium-grass"),
            (4, 10., 0.3, "clay-soil-grass"),
            (4, 10., 0.299, "soil-low-grass"),
            (4, -2.99, 0.55, "clay-soil-grass"),
            (4, -3., 0.55, "soil-tundra"),
        ] {
            f.surface.y = shore + rise;
            f.surface.temperature = temperature;
            f.surface.rainfall = rainfall;
            let case = format!("{rise}, {temperature}, {rainfall}");
            assert_eq!(f.profile()[0], f.id(top), "{case}");
        }
        // Tundra hides the coldest limit of the pack, so try a milder one.
        f.world.rules.deposits[0].0.min_temp = 8.;
        for (temperature, top) in
            [(8., "clay-soil-grass"), (7.99, "soil-low-grass")]
        {
            f.surface.temperature = temperature;
            f.surface.rainfall = 0.3;
            assert_eq!(f.profile()[0], f.id(top), "{temperature}");
        }
        // Everything without grass keeps its own material.
        f.world.rules.deposits[0].0.min_temp = -100.;
        f.surface.y = SEA_LEVEL + 1;
        for (temperature, forest, landform, seaside, top) in [
            (4., 0.5, 0, false, "podzol"),
            (5., 0., 7, false, "peat"),
            (12., 0., 7, false, "mud"),
            (12., 0., 0, true, "sand"),
            (-12., 0., 0, false, "snow"),
        ] {
            f.surface.temperature = temperature;
            f.surface.forest = forest;
            f.surface.landform = landform;
            f.surface.seaside = seaside;
            let profile = f.profile();
            assert_eq!(profile[0], f.id(top));
            assert!(!profile.contains(&clay), "{top}");
        }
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
        f.surface.cover = Some((stone, 4));
        assert_eq!(f.profile(), [stone, stone, stone, stone, rock]);
    }

    /// Clay and sand lie near the shore and mud in deep water, each on its share of
    /// the bed.
    #[test]
    fn lakebed_patches_match_their_cover() {
        let mut f = Fixture::load();
        let materials =
            ["clay-soil", "mud", "sand", "gravel"].map(|code| f.id(code));
        // Four blocks deep all of them occur, and clay and mud take their shares first.
        for (depth, expected) in [
            (2, [0.15, 0., 0.34, 0.51]),
            (4, [0.15, 0.34, 0.2, 0.31]),
            (5, [0., 0.4, 0.24, 0.36]),
            (9, [0., 0.4, 0., 0.6]),
        ] {
            f.surface.y = SEA_LEVEL - 1 - depth;
            let mut counts = [0; 4];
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
