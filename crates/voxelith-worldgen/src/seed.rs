use noise::{NoiseFn, OpenSimplex};

/// Stateless source for independently addressable terrain channels.
#[derive(Debug, Copy, Clone)]
pub(crate) struct WorldSeed(pub(crate) i64);

/// The mixed prefix shared by independent channel draws at one block.
pub(crate) struct PositionSeed(u64);

impl PositionSeed {
    /// Mix the channel last so the optimized draw preserves every old hash bit.
    // Inclusive stack heights also reuse this prefix without a second mix.
    pub(crate) fn hash(&self, channel: u32) -> u64 {
        voxelith_core::SplitMix64(self.0 ^ u64::from(channel)).draw()
    }

    /// Use exactly 53 random bits so rounding cannot produce the endpoint 1.0.
    pub(crate) fn unit(&self, channel: u32) -> f64 {
        (self.hash(channel) >> 11) as f64 / (1_u64 << 53) as f64
    }
}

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

    /// Seed one patch field per flower, indexed by position in the pack.
    pub(crate) const FLOWER_PATCH: u32 = 1 << 20;
    /// Reserve 65,536 patch channels before density draws in the same list order.
    pub(crate) const FLOWER_DRAW: u32 = Self::FLOWER_PATCH + (1 << 16);
    /// Test every climate gate at this cell against the same uniform draw.
    pub(crate) const COMMUNITY_DRAW: u32 = u32::MAX - 13;
    /// Keep plant height independent of the cover and species draws.
    pub(crate) const VEGETATION_STACK: u32 = u32::MAX - 12;
    /// Decide whether forest cover selects ferns instead of grass.
    pub(crate) const FERN_DRAW: u32 = u32::MAX - 11;
    /// Pick a species by weight within the selected fern or grass palette.
    pub(crate) const VEGETATION_PICK: u32 = u32::MAX - 10;
    /// Test ground cover independently of the species draw.
    pub(crate) const VEGETATION_COVER: u32 = u32::MAX - 9;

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

    /// Keep the wetland footprint independent of the tree and flower palettes.
    pub(crate) const POOL_PATCH: u32 = 1 << 22;
    /// Use a second continuous field for the one- and two-block pool beds.
    pub(crate) const POOL_DEPTH: u32 = Self::POOL_PATCH + 1;

    // Tree details use a separate range so new shapes never move existing sites.
    pub(crate) const TREE_DIRECTION: u32 = 1 << 21;
    pub(crate) const TREE_BEND: u32 = Self::TREE_DIRECTION + 1;
    pub(crate) const TREE_STRAND: u32 = Self::TREE_DIRECTION + 2;
    pub(crate) const TREE_VINE: u32 = Self::TREE_DIRECTION + 3;
    pub(crate) const TREE_VINE_LENGTH: u32 = Self::TREE_DIRECTION + 4;
    pub(crate) const TREE_ROOTS: u32 = Self::TREE_DIRECTION + 5;

    /// Draw a block ID or index in pack order, retaining the last for rounding ties.
    pub(crate) fn weighted_pick<T>(
        unit: f64,
        choices: impl Iterator<Item = (T, f32)> + Clone,
    ) -> Option<T> {
        let mut draw = unit
            * choices
                .clone()
                .map(|(_, weight)| f64::from(weight))
                .sum::<f64>();
        let mut selected = None;
        for (choice, weight) in choices {
            selected = Some(choice);
            draw -= f64::from(weight);
            if draw < 0.0 {
                break;
            }
        }
        selected
    }

    /// Mix the four common words once for all vegetation decisions at this site.
    pub(crate) fn at(&self, x: i64, y: i64, z: i64) -> PositionSeed {
        // Mix the seed separately so equal changes to seed and X cannot cancel.
        let mut state = 0_u64;
        for word in [
            self.0.cast_unsigned(),
            x.cast_unsigned(),
            y.cast_unsigned(),
            z.cast_unsigned(),
        ] {
            // Terrain feeds back the mixed output, unlike sequential weather draws.
            state = voxelith_core::SplitMix64(state ^ word).draw();
        }
        PositionSeed(state)
    }

    /// Keep single-channel callers on the same mixing path as repeated draws.
    pub(crate) fn hash(&self, x: i64, y: i64, z: i64, channel: u32) -> u64 {
        self.at(x, y, z).hash(channel)
    }

    /// Draw a unit value for callers that only need one channel at this position.
    pub(crate) fn unit(&self, x: i64, y: i64, z: i64, channel: u32) -> f64 {
        self.at(x, y, z).unit(channel)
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

    /// Compare cached draws with the original five consecutive SplitMix64 rounds.
    #[test]
    fn position_draws_preserve_the_original_sequence() {
        for seed in [i64::MIN, -1, 0, 7, i64::MAX] {
            let world = WorldSeed(seed);
            for [x, y, z] in [[-1, 168, 0], [0, 0, 0], [i64::MAX, 7, i64::MIN]]
            {
                let position = world.at(x, y, z);
                for channel in [
                    0,
                    WorldSeed::FLOWER_DRAW,
                    WorldSeed::VEGETATION_PICK,
                    u32::MAX,
                ] {
                    let mut state = 0;
                    for word in [seed, x, y, z, i64::from(channel)] {
                        state = voxelith_core::SplitMix64(
                            state ^ word.cast_unsigned(),
                        )
                        .draw();
                    }
                    let unit = (state >> 11) as f64 / (1_u64 << 53) as f64;
                    assert_eq!(world.hash(x, y, z, channel), state);
                    assert_eq!(
                        position.unit(channel).to_bits(),
                        unit.to_bits()
                    );
                }
            }
        }
    }

    /// Every flower needs separate patch and density channels, including later species.
    #[test]
    fn flower_channels_are_disjoint() {
        use WorldSeed as Seed;
        let mut used = std::collections::HashSet::from([
            Seed::CLIMATE,
            Seed::SNOW_JITTER,
            Seed::ICE_JITTER,
            Seed::LANDFORM,
            Seed::TREE_DENSITY,
            Seed::SPECIES,
            Seed::TREE_SEED,
            Seed::TRUNK,
            Seed::CROWN,
            Seed::TEMPERATURE,
            Seed::RAINFALL,
            Seed::FOREST,
            Seed::COMMUNITY_DRAW,
            Seed::VEGETATION_STACK,
            Seed::FERN_DRAW,
            Seed::VEGETATION_PICK,
            Seed::VEGETATION_COVER,
            Seed::BOLETE_DRAW,
            Seed::BLUEBERRY_DRAW,
            Seed::SCATTER_DRAW,
        ]);
        for channels in [
            Seed::CLIMATE_JITTER,
            Seed::SITE,
            Seed::TREE_JITTER,
            Seed::LANDFORM_WARP,
            Seed::OCEAN_WARP,
            Seed::BOLETE_JITTER,
            Seed::BLUEBERRY_JITTER,
            Seed::SCATTER_JITTER,
        ] {
            used.extend(channels);
        }
        used.extend(Seed::CONTINENTS);
        used.extend(Seed::DENSITY..=Seed::STRATA);
        for i in 0..64 {
            for channel in [Seed::FLOWER_PATCH + i, Seed::FLOWER_DRAW + i] {
                assert!(
                    used.insert(channel),
                    "flower {i} reuses channel {channel}"
                );
            }
        }
    }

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
