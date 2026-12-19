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
        self.y < voxelith_core::SEA_LEVEL - 1
            && !self.is_salt()
            && self.temperature <= Self::PERMANENT_ICE_TEMP
    }
}

impl LayerGate {
    /// Apply inclusive climate and altitude limits at the original rock surface.
    fn accepts(&self, s: &Surface, fertility: f32) -> bool {
        (self.min_y..=self.max_y).contains(&s.y)
            && (self.min_temp..=self.max_temp).contains(&s.temperature)
            && (self.min_rain..=self.max_rain).contains(&s.rainfall)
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
        // A bed needs at least one water cell above it. A beach at y=158
        // takes precedence over gravel in the fresh part of a coastal inlet.
        let beach = Self::BEACH_ALTITUDE.contains(&altitude)
            && s.oceanicity > Self::BEACH_OCEANICITY;
        if altitude < -1 {
            *top = if beach {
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

    impl Fixture {
        /// Start with a temperate, dry-land profile and vary one gate at a time.
        fn load() -> Self {
            let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
            // Load pack references before selecting the terrain layers.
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

    /// Glacier and snowfield rules run before ordinary topsoil.
    #[test]
    fn glacier_below_minus_18() {
        let mut f = Fixture::load();
        for t in [-22.0, -18.0] {
            f.surface.temperature = t;
            assert_eq!(f.profile()[..3], [f.layers.ice; 3]);
        }
        f.surface.temperature = -10.0;
        assert_eq!(f.profile()[..2], [f.id("snow"), f.id("soil-low")]);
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
