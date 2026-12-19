use noise::{NoiseFn, OpenSimplex};

/// Stateless source for independently addressable terrain channels.
#[derive(Debug, Copy, Clone)]
pub struct WorldSeed(pub i64);

impl WorldSeed {
    // Noise tables use the high half of the ID space. Strip the domain bit
    // when seeding OpenSimplex to preserve the original world format.
    const NOISE: u32 = 1 << 31;
    pub(crate) const TEMPERATURE: u32 = Self::NOISE;
    pub(crate) const RAINFALL: u32 = Self::NOISE + 1;
    pub(crate) const FOREST: u32 = Self::NOISE + 2;
    pub(crate) const LANDFORM_WARP: [u32; 2] =
        [Self::NOISE + 3, Self::NOISE + 4];
    pub(crate) const OCEAN_WARP: [u32; 2] = [Self::NOISE + 5, Self::NOISE + 6];
    pub(crate) const CONTINENTS: [u32; 6] = [
        Self::NOISE + 9,
        Self::NOISE + 11,
        Self::NOISE + 12,
        Self::NOISE + 13,
        Self::NOISE + 14,
        Self::NOISE + 15,
    ];
    pub(crate) const DENSITY: u32 = Self::NOISE + 16; // One per octave.
    pub(crate) const STRATA: u32 = Self::NOISE + 256; // One per bed.

    // Coordinate draws use the low half. Shape draws run on a derived tree seed.
    pub(crate) const TRUNK: u32 = 0;
    pub(crate) const CROWN: u32 = 1;
    pub(crate) const CLIMATE_JITTER: [u32; 2] = [7, 8];
    pub(crate) const LANDFORM: u32 = 10;
    pub(crate) const SITE: [u32; 2] = [32, 33];
    pub(crate) const TREE_JITTER: [u32; 2] = [40, 41];
    pub(crate) const TREE_DENSITY: u32 = 42;
    pub(crate) const SPECIES: u32 = 43;
    pub(crate) const TREE_SEED: u32 = 44;
    // Runtime weather uses a separate draw from the static terrain fields.
    pub(crate) const CLIMATE: u32 = 45;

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
    pub fn hash(&self, x: i64, y: i64, z: i64, channel: u32) -> u64 {
        // Mix the seed separately so equal changes to seed and X cannot cancel.
        let mut state = 0_u64;
        for word in [
            self.0.cast_unsigned(),
            x.cast_unsigned(),
            y.cast_unsigned(),
            z.cast_unsigned(),
            u64::from(channel),
        ] {
            // Add a Weyl increment so zero fields also advance the state.
            state = (state ^ word).wrapping_add(0x9e37_79b9_7f4a_7c15);
            state = (state ^ (state >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            state = (state ^ (state >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            state ^= state >> 31;
        }
        state
    }

    /// Use exactly 53 random bits so rounding cannot produce the endpoint 1.0.
    pub fn unit(&self, x: i64, y: i64, z: i64, channel: u32) -> f64 {
        (self.hash(x, y, z, channel) >> 11) as f64 / (1_u64 << 53) as f64
    }

    /// Derive a fixed OpenSimplex seed independent of sampling coordinates.
    fn noise_seed(&self, channel: u32) -> u32 {
        // Reject accidental use of a coordinate channel at the table boundary.
        let index = channel.checked_sub(Self::NOISE).expect("noise channel");
        self.hash(0, 0, 0, index) as u32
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
