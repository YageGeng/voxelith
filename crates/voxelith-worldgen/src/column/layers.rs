use super::Surface;
use crate::{BlockLayers, LayerBlock, LayerGate, climate::CellClimate};
use voxelith_core::BlockId;

impl Surface {
    const SALT_THRESHOLD: f32 = 0.5;
    const PERMANENT_ICE_TEMP: f32 = -15.;

    /// Water, freezing and seabed rules share one strict salinity threshold.
    fn is_salt(&self) -> bool {
        self.oceanicity > Self::SALT_THRESHOLD
    }

    /// Only exposed fresh water can freeze, using temperature at sea level.
    pub(super) fn frozen(&self) -> bool {
        // A raised pool can have a bed below sea level but freezes only seasonally.
        self.pool_depth == 0
            && self.y < voxelith_core::SEA_LEVEL - 1
            && !self.is_salt()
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

impl BlockLayers {
    const BEACH_ALTITUDE: std::ops::RangeInclusive<i32> = -2..=1;
    const BEACH_OCEANICITY: f32 = 0.3;
    /// Full soil cover sets the zero-exposure reference for loose stones.
    pub(crate) const MAX_SOIL_DEPTH: i32 = 4;
    const SOIL_HEIGHT_STEP: i32 = 40;

    /// Replace exposed rock in file order without bridging gaps below a ledge.
    pub(crate) fn cover(&self, s: &Surface, line: &mut [BlockId]) {
        let mut solids = line
            .iter_mut()
            .take((s.y + 1).cast_unsigned() as usize)
            .rev();
        let Some(top) = solids.next() else { return };
        let altitude = s.y - voxelith_core::SEA_LEVEL;
        let beach = Self::BEACH_ALTITUDE.contains(&altitude)
            && s.oceanicity > Self::BEACH_OCEANICITY;
        // Flooding stops at SEA_LEVEL - 1. A single saltwater cell can cover
        // a tropical bed, while a fresh coastal inlet still keeps its beach.
        let water_depth = -1 - altitude;
        if water_depth > 0 {
            *top = if let Some(rule) = self.shallows
                && s.is_salt()
                && water_depth <= rule.max_depth
                && s.temperature >= rule.min_temp
                && s.rainfall >= rule.min_rain
            {
                rule.block
            } else if beach {
                self.beach
            } else if s.is_salt() {
                self.oceanbed
            } else {
                self.lakebed
            };
            return;
        }
        let fertility = CellClimate::fertility(s.temperature, s.rainfall, s.y);
        let depth = (Self::MAX_SOIL_DEPTH - altitude / Self::SOIL_HEIGHT_STEP)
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
        if beach {
            *top = self.beach;
        } else if let Some(&grass) = self.grass.get(top) {
            *top = grass;
        }
    }

    /// Flood all voids below sea level, freezing only the open lake surface.
    pub(super) fn flood(&self, s: &Surface, line: &mut [BlockId]) {
        let water = if s.is_salt() {
            self.salt_water
        } else {
            self.fresh_water
        };
        let submerged = line
            .get_mut(..voxelith_core::SEA_LEVEL as usize)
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
    use crate::WorldGenConfig;
    use std::path::Path;
    use voxelith_core::{BlockRegistry, Content};

    struct Fixture {
        registry: BlockRegistry,
        layers: BlockLayers,
        surface: Surface,
    }

    impl From<&Path> for Fixture {
        /// Use identical surface conditions for both the bundled and fixture packs.
        fn from(root: &Path) -> Self {
            // Resolve each pack's own IDs so tests also exercise load-time rules.
            let registry = Content::load(root).unwrap().blocks;
            let layers = WorldGenConfig::load(root, &registry).unwrap().layers;
            let surface = Surface::builder()
                .y(voxelith_core::SEA_LEVEL)
                .temperature(10.0)
                .rainfall(0.55)
                .forest(0.0)
                .oceanicity(0.0)
                .build();
            Self {
                registry,
                layers,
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
            let mut line = vec![
                self.id("granite");
                self.surface.y.cast_unsigned() as usize + 1
            ];
            self.layers.cover(&self.surface, &mut line);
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

    /// Count actual water cells, retaining beaches above water and freshwater beds.
    #[test]
    fn tropical_shallows_use_mud() {
        // Check the depth and climate limits that the game actually loads.
        let mut f = Fixture::load();
        for (depth, ocean, temp, rain, bed) in [
            (0, 1.0, 20.0, 0.5, "sand"),
            (1, 1.0, 20.0, 0.5, "mud"),
            (3, 0.501, 20.0, 0.5, "mud"),
            (4, 1.0, 20.0, 0.5, "sand"),
            (2, 0.5, 20.0, 0.5, "gravel"),
            (1, 0.5, 20.0, 0.5, "sand"),
            (2, 1.0, 19.99, 0.5, "sand"),
            (2, 1.0, 20.0, 0.499, "sand"),
        ] {
            f.surface.y = voxelith_core::SEA_LEVEL - 1 - depth;
            f.surface.oceanicity = ocean;
            f.surface.temperature = temp;
            f.surface.rainfall = rain;
            let profile = f.profile();
            assert_eq!(
                profile[0],
                f.id(bed),
                "{depth}, {ocean}, {temp}, {rain}"
            );
            if depth > 0 {
                assert_eq!(profile[1], f.id("granite"));
            }
        }
    }

    /// Glacier and snowfield rules take priority over the underlying soil.
    #[test]
    fn glacier_below_minus_18() {
        let mut f = Fixture::load();
        for t in [-22.0, -18.0] {
            f.surface.temperature = t;
            assert_eq!(f.profile()[..3], [f.layers.ice; 3]);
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

    /// The shallowest submerged beach overrides a freshwater gravel bed.
    #[test]
    fn beach_near_sea_level_in_ocean_columns() {
        let mut f = Fixture::load();
        for altitude in -3..=2 {
            f.surface.y = voxelith_core::SEA_LEVEL + altitude;
            f.surface.oceanicity = 0.3;
            assert_ne!(f.profile()[0], f.layers.beach);
            f.surface.oceanicity = 0.31;
            assert_eq!(
                f.profile()[0] == f.layers.beach,
                (-2..=1).contains(&altitude)
            );
        }
    }

    /// Deep beds occupy one block only and share the water salinity threshold.
    #[test]
    fn lakebed_and_oceanbed() {
        let mut f = Fixture::load();
        f.surface.y -= 10;
        for (ocean, bed) in [(0.5, "gravel"), (0.501, "sand")] {
            f.surface.oceanicity = ocean;
            assert_eq!(f.profile()[..2], [f.id(bed), f.id("granite")]);
        }
    }
}
