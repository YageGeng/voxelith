use noise::{NoiseFn, OpenSimplex};

/// Stateless source for independently addressable terrain channels.
#[derive(Debug, Copy, Clone)]
pub(crate) struct WorldSeed(pub(crate) i64);

impl WorldSeed {
    // Coordinate draws and noise tables share one dense channel space.
    // Group weather and overlay channels before landform and tree draws.
    pub(crate) const CLIMATE: u32 = 0;
    pub(crate) const CLIMATE_JITTER: [u32; 2] = [1, 2];
    pub(crate) const SNOW_JITTER: u32 = 3;
    pub(crate) const ICE_JITTER: u32 = 4;
    pub(crate) const LANDFORM: u32 = 5;
    pub(crate) const SITE: [u32; 2] = [6, 7];
    pub(crate) const TREE_JITTER: [u32; 2] = [8, 9];
    pub(crate) const TREE_DENSITY: u32 = 10;
    pub(crate) const SPECIES: u32 = 11;
    pub(crate) const TREE_SEED: u32 = 12;
    pub(crate) const TRUNK: u32 = 13;
    pub(crate) const CROWN: u32 = 14;
    pub(crate) const TEMPERATURE: u32 = 15;
    pub(crate) const RAINFALL: u32 = 16;
    pub(crate) const FOREST: u32 = 17;
    pub(crate) const LANDFORM_WARP: [u32; 2] = [18, 19];
    pub(crate) const OCEAN_WARP: [u32; 2] = [20, 21];
    pub(crate) const CONTINENTS: [u32; 6] = [22, 23, 24, 25, 26, 27];
    pub(crate) const DENSITY: u32 = 28;
    // The unbounded list of rock beds follows the fixed octave range.
    pub(crate) const STRATA: u32 =
        Self::DENSITY + crate::Landform::OCTAVES as u32;

    /// Jitter bolete sites independently of loose items on the same grid.
    pub(crate) const BOLETE_JITTER: [u32; 2] = [u32::MAX - 8, u32::MAX - 7];
    /// Draw bolete density independently of the candidate offset.
    pub(crate) const BOLETE_DRAW: u32 = u32::MAX - 6;
    /// Jitter blueberry sites without shifting any existing seed channels.
    pub(crate) const BLUEBERRY_JITTER: [u32; 2] = [u32::MAX - 5, u32::MAX - 4];
    /// Draw blueberry density independently of the candidate offset.
    pub(crate) const BLUEBERRY_DRAW: u32 = u32::MAX - 3;
    /// Reserve high channels for scatter without renumbering existing rock beds.
    pub(crate) const SCATTER_JITTER: [u32; 2] = [u32::MAX - 2, u32::MAX - 1];
    /// Share one draw between mutually exclusive loose items.
    pub(crate) const SCATTER_DRAW: u32 = u32::MAX;

    /// Draw an eligible index in pack order, retaining the last for rounding ties.
    pub(crate) fn weighted_pick(
        unit: f64,
        choices: impl Iterator<Item = (usize, f32)> + Clone,
    ) -> Option<usize> {
        let mut draw = unit
            * choices
                .clone()
                .map(|(_, weight)| f64::from(weight))
                .sum::<f64>();
        let mut selected = None;
        for (index, weight) in choices {
            selected = Some(index);
            draw -= f64::from(weight);
            if draw < 0.0 {
                break;
            }
        }
        selected
    }

    /// Mix each coordinate in order with the SplitMix64 finalizer.
    pub(crate) fn hash(&self, x: i64, y: i64, z: i64, channel: u32) -> u64 {
        // Mix the seed separately so equal changes to seed and X cannot cancel.
        let mut state = 0_u64;
        for word in [
            self.0.cast_unsigned(),
            x.cast_unsigned(),
            y.cast_unsigned(),
            z.cast_unsigned(),
            u64::from(channel),
        ] {
            // Terrain feeds back the mixed output, unlike sequential weather draws.
            state = voxelith_core::SplitMix64(state ^ word).draw();
        }
        state
    }

    /// Use exactly 53 random bits so rounding cannot produce the endpoint 1.0.
    pub(crate) fn unit(&self, x: i64, y: i64, z: i64, channel: u32) -> f64 {
        (self.hash(x, y, z, channel) >> 11) as f64 / (1_u64 << 53) as f64
    }

    /// Derive a fixed OpenSimplex seed independent of sampling coordinates.
    fn noise_seed(&self, channel: u32) -> u32 {
        self.hash(0, 0, 0, channel) as u32
    }
}

pub(crate) struct Field2(OpenSimplex);

impl Field2 {
    /// Initialize one horizontal field for a world and channel.
    pub(crate) fn new(seed: &WorldSeed, channel: u32) -> Self {
        Self(OpenSimplex::new(seed.noise_seed(channel)))
    }

    /// Sample a single octave at frequency-scaled world coordinates.
    pub(crate) fn sample(&self, x: f64, z: f64) -> f64 {
        self.0.get([x, z]).clamp(-1.0, 1.0)
    }
}

pub(crate) struct Field3(OpenSimplex);

impl Field3 {
    /// Initialize one volumetric field for a world and channel.
    pub(crate) fn new(seed: &WorldSeed, channel: u32) -> Self {
        Self(OpenSimplex::new(seed.noise_seed(channel)))
    }

    /// Keep all three axes in double precision even near the world border.
    pub(crate) fn sample(&self, x: f64, y: f64, z: f64) -> f64 {
        self.0.get([x, y, z]).clamp(-1.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hash results must be repeatable and sensitive to every input dimension.
    #[test]
    fn hash_is_pure_and_channel_sensitive() {
        let seed = WorldSeed(i64::MIN);
        let [x, z] = WorldSeed::CLIMATE_JITTER;
        let first = seed.hash(-12, 8, i64::MAX, x);
        assert_ne!(first, seed.hash(-12, 8, i64::MAX, z));
        assert_ne!(first, seed.hash(-11, 8, i64::MAX, x));
        assert_ne!(first, seed.hash(-12, -8, i64::MAX, x));
        assert_ne!(first, seed.hash(-12, 8, i64::MIN, x));
        assert_ne!(first, WorldSeed(1).hash(-12, 8, i64::MAX, x));
        assert_eq!(first, seed.hash(-12, 8, i64::MAX, x));
        assert_ne!(
            seed.noise_seed(WorldSeed::TEMPERATURE),
            seed.noise_seed(WorldSeed::RAINFALL)
        );
        assert_ne!(
            WorldSeed(0).hash(0, 0, 0, WorldSeed::SPECIES),
            WorldSeed(1).hash(1, 0, 0, WorldSeed::SPECIES)
        );
    }

    /// Cover positive and negative coordinates in the half-open unit interval.
    #[test]
    fn unit_in_range() {
        let seed = WorldSeed(-1);
        for x in -5000..5000 {
            assert!((0.0..1.0).contains(&seed.unit(
                x,
                5,
                -x,
                WorldSeed::TREE_DENSITY
            )));
        }
    }

    /// Compare both wrappers with the seeded, unscaled library sampler at large X.
    #[test]
    fn fields_sample_channel_at_f64_coordinates() {
        let seed = WorldSeed(45);
        let channel = WorldSeed::DENSITY;
        let noise = OpenSimplex::new(seed.noise_seed(channel));
        let (x, y, z) = (29_000_000.25, 0.3, -1.75);
        let a = Field2::new(&seed, channel).sample(x, z);
        let b = Field3::new(&seed, channel).sample(x, y, z);
        assert!((-1.0..=1.0).contains(&a) && (-1.0..=1.0).contains(&b));
        assert!((a - noise.get([x, z])).abs() < f64::EPSILON);
        assert!((b - noise.get([x, y, z])).abs() < f64::EPSILON);
    }
}
