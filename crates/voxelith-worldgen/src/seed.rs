use std::sync::OnceLock;

use glam::IVec2;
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
        voxelith_core::SplitMix64::unit(self.hash(channel))
    }

    /// Draw a whole number between two others, which are both possible.
    pub(crate) fn between(&self, channel: u32, bounds: [i32; 2]) -> i32 {
        voxelith_core::SplitMix64::within(self.hash(channel), bounds)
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

    /// Every list of a pack has room for so many entries before the channels of the next one
    /// begin. The loader refuses longer lists.
    pub(crate) const LIST: u32 = 1 << 16;

    /// Seed one patch field per flower, indexed by position in the pack.
    pub(crate) const FLOWER_PATCH: u32 = 1 << 20;
    /// Reserve all patch channels before density draws in the same list order.
    pub(crate) const FLOWER_DRAW: u32 = Self::FLOWER_PATCH + Self::LIST;
    /// Pick one of the shells independently of the draw that places it.
    pub(crate) const SHELL_PICK: u32 = u32::MAX - 14;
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
    /// Jitter the sites of berry bushes independently of all other plants.
    pub(crate) const BERRY_JITTER: [u32; 2] = [u32::MAX - 5, u32::MAX - 4];
    /// Draw the kind and the density of the bushes independently of the offset.
    pub(crate) const BERRY_DRAW: u32 = u32::MAX - 3;
    /// Reserve high channels for scatter without renumbering existing rock beds.
    pub(crate) const SCATTER_JITTER: [u32; 2] = [u32::MAX - 2, u32::MAX - 1];
    /// Share one draw between mutually exclusive loose items.
    pub(crate) const SCATTER_DRAW: u32 = u32::MAX;

    /// Keep the wetland footprint independent of the tree and flower palettes.
    pub(crate) const POOL_PATCH: u32 = 1 << 22;
    /// Use a second continuous field for the one- and two-block pool beds.
    pub(crate) const POOL_DEPTH: u32 = Self::POOL_PATCH + 1;

    /// Seed one patch field per lakebed material, indexed by position in the pack.
    pub(crate) const BED_PATCH: u32 = 1 << 23;
    /// Give every water plant its own region, patches and density in pack order.
    pub(crate) const AQUATIC_RANGE: u32 = Self::BED_PATCH + Self::LIST;
    pub(crate) const AQUATIC_PATCH: u32 = Self::AQUATIC_RANGE + Self::LIST;
    pub(crate) const AQUATIC_DRAW: u32 = Self::AQUATIC_PATCH + Self::LIST;
    /// Place the rocks of the sea and cut them into steps.
    pub(crate) const SEA_ROCKS: [u32; 2] = [
        Self::AQUATIC_DRAW + Self::LIST,
        Self::AQUATIC_DRAW + Self::LIST + 1,
    ];

    /// Place the reefs, cut their steps and wind their grooves.
    pub(crate) const REEF: [u32; 3] = [1 << 24, (1 << 24) + 1, (1 << 24) + 2];
    /// Seed one patch field per colour of the reefs, indexed by position in the pack.
    pub(crate) const REEF_PATCH: u32 = (1 << 24) + 3;

    /// Seed one patch field per deposit on land, indexed by position in the pack.
    pub(crate) const DEPOSIT_PATCH: u32 = 1 << 25;

    /// Pick the column and the ground of a den, its chance and its size, once per species.
    pub(crate) const DEN: u32 = 1 << 26;

    /// Decide whether wild bees live in a tree.
    pub(crate) const NEST: u32 = 1 << 27;

    /// Decide whether a square has a ruin, pick its plan, turn it and move it around.
    pub(crate) const RUIN: u32 = 1 << 28;
    pub(crate) const RUIN_PLAN: u32 = Self::RUIN + 1;
    pub(crate) const RUIN_TURN: u32 = Self::RUIN_PLAN + 1;
    pub(crate) const RUIN_JITTER: [u32; 2] =
        [Self::RUIN_PLAN + 2, Self::RUIN_PLAN + 3];
    /// Choose the material, the vessel or the direction in one cell of a ruin.
    pub(crate) const RUIN_PART: u32 = Self::RUIN_PLAN + 4;
    /// Take the blocks off the top of a wall, one channel for each of them.
    pub(crate) const RUIN_DECAY: u32 = Self::RUIN_PLAN + 5;

    /// Decide whether a square has a settlement, and look at one place after the other, with
    /// its turn and its offsets. Every kind has channels of its own.
    pub(crate) const SETTLEMENT: u32 = (1 << 28) + Self::LIST;
    /// The channels of one place.
    pub(crate) const SETTLEMENT_TRY: u32 = 3;
    /// The channels of one kind.
    pub(crate) const SETTLEMENT_KIND: u32 = 1 << 8;

    /// Jitter the outcrops of each mineral on a wide grid of their own, in pack order.
    pub(crate) const OUTCROP_JITTER: [u32; 2] =
        [1 << 30, (1 << 30) + Self::LIST];
    /// Decide whether a site has an outcrop, how large it is and where it points.
    pub(crate) const OUTCROP_DRAW: u32 = (1 << 30) + 2 * Self::LIST;
    pub(crate) const OUTCROP_SIZE: u32 = Self::OUTCROP_DRAW + Self::LIST;
    pub(crate) const OUTCROP_TURN: u32 = Self::OUTCROP_SIZE + Self::LIST;

    /// Shape the field of an ore. All channels of ores draw from the seed of one of them.
    pub(crate) const ORE_FIELD: u32 = 1 << 29;
    /// Decide whether a lode lies in a square, and move it around there.
    pub(crate) const LODE: u32 = Self::ORE_FIELD + 1;
    pub(crate) const LODE_JITTER: [u32; 2] =
        [Self::ORE_FIELD + 2, Self::ORE_FIELD + 3];
    /// Choose the depth and the shape of a lode.
    pub(crate) const LODE_DEPTH: u32 = Self::ORE_FIELD + 4;
    pub(crate) const LODE_SIZE: u32 = Self::ORE_FIELD + 5;
    pub(crate) const LODE_HEIGHT: u32 = Self::ORE_FIELD + 6;
    pub(crate) const LODE_TURN: u32 = Self::ORE_FIELD + 7;
    pub(crate) const LODE_SLOPE: u32 = Self::ORE_FIELD + 8;
    /// Decide how many stones lie above a lode, and where.
    pub(crate) const LODE_STONES: u32 = Self::ORE_FIELD + 9;
    /// Decide which cells of a lode have ore, and which blocks they become.
    pub(crate) const ORE_FILL: u32 = Self::ORE_FIELD + 10;
    pub(crate) const ORE_GRADE: u32 = Self::ORE_FIELD + 11;
    pub(crate) const ORE_CRYSTAL: u32 = Self::ORE_FIELD + 12;
    /// Move the field of an ore away from the origin of its noise.
    pub(crate) const ORE_SHIFT: [u32; 2] =
        [Self::ORE_FIELD + 13, Self::ORE_FIELD + 14];

    /// Derive the seed of something from its name, whatever else there is.
    pub(crate) fn named(&self, name: &str) -> Self {
        let start = self.0.cast_unsigned();
        let seed = name.bytes().fold(start, |state, byte| {
            voxelith_core::SplitMix64(state ^ u64::from(byte)).draw()
        });
        Self(seed.cast_signed())
    }

    /// Decide whether a square has a cave, lay it out, and bend its walls.
    pub(crate) const CAVE: u32 = 3 << 28;
    pub(crate) const CAVE_PLAN: u32 = Self::CAVE + 1;
    pub(crate) const CAVE_WAVE: u32 = Self::CAVE + 2;
    /// Pick the hunters that live in a cave, and how many there are.
    pub(crate) const CAVE_DEN: u32 = Self::CAVE + 3;
    /// Grow dripstone and crust in one cell of a cave.
    pub(crate) const DRIPSTONE: u32 = Self::CAVE + 4;
    pub(crate) const DRIPSTONE_SIZE: u32 = Self::CAVE + 5;
    pub(crate) const CRUST: u32 = Self::CAVE + 6;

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

    /// Mix a place and a height once for every channel that draws there.
    ///
    /// Grids without a height pass zero.
    pub(crate) fn at(&self, p: IVec2, y: i32) -> PositionSeed {
        // Mix the seed separately so equal changes to seed and X cannot cancel.
        let mut state = 0_u64;
        for word in [self.0, p.x.into(), y.into(), p.y.into()] {
            // Terrain feeds back the mixed output, unlike sequential weather draws.
            state =
                voxelith_core::SplitMix64(state ^ word.cast_unsigned()).draw();
        }
        PositionSeed(state)
    }

    /// Derive a fixed OpenSimplex seed independent of sampling coordinates.
    fn noise_seed(&self, channel: u32) -> u32 {
        self.at(IVec2::ZERO, 0).hash(channel) as u32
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

/// The wavelength of a patch in blocks and the share of the world that it covers.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PatchSize {
    pub wavelength: f64,
    pub cover: f64,
}

impl TryFrom<(f64, f64)> for PatchSize {
    type Error = &'static str;

    /// Reject pack values before they become divisors and quantiles at seeding.
    fn try_from((wavelength, cover): (f64, f64)) -> Result<Self, Self::Error> {
        // Sub-block divisors can push world coordinates outside the noise lattice.
        if !wavelength.is_finite() || wavelength < 1. {
            return Err("patch must be finite and at least one block");
        }
        if !(0.0..=1.0).contains(&cover) {
            return Err("cover must be in 0..=1");
        }
        Ok(Self { wavelength, cover })
    }
}

/// A noise field that covers a share of the world with patches.
pub(crate) struct NoisePatch {
    field: Field2,
    size: PatchSize,
    // Tens of patches take thousands of samples each. The first column that needs
    // one pays for it, so opening a world does not wait for all of them.
    threshold: OnceLock<f64>,
}

impl NoisePatch {
    const SAMPLE_SIDE: u32 = 256;
    // A non-integral stride covers 360 wavelengths without locking samples
    // to the same fractional location in every cell of the noise lattice.
    const SAMPLE_STRIDE: f64 = std::f64::consts::SQRT_2;
    /// One place in a thousand passes this value, which marks the middle of a patch.
    const PEAK: f64 = 0.5;

    /// Give a patch the noise field of one channel.
    pub(crate) fn new(seed: WorldSeed, channel: u32, size: PatchSize) -> Self {
        Self {
            field: Field2::new(&seed, channel),
            size,
            threshold: OnceLock::new(),
        }
    }

    /// Measure which value the requested share of this very field exceeds.
    #[expect(clippy::cast_sign_loss, reason = "cover is validated in 0..=1")]
    fn calibrated(&self) -> f64 {
        let mut samples: Vec<_> = (0..Self::SAMPLE_SIDE)
            .flat_map(|z| (0..Self::SAMPLE_SIDE).map(move |x| [x, z]))
            .map(|p| {
                let [x, z] = p.map(|i| f64::from(i) * Self::SAMPLE_STRIDE);
                self.field.sample(x, z)
            })
            .collect();
        // Partition only at the requested quantile rather than sorting the full grid.
        let rank =
            ((1. - self.size.cover) * (samples.len() - 1) as f64) as usize;
        *samples.select_nth_unstable_by(rank, f64::total_cmp).1
    }

    /// Look up the edge of the patches, which the first caller measures.
    fn edge(&self) -> f64 {
        *self.threshold.get_or_init(|| self.calibrated())
    }

    /// Sample the noise at the configured wavelength in world blocks.
    fn value(&self, p: IVec2) -> f64 {
        let q = p.as_dvec2() / self.size.wavelength;
        self.field.sample(q.x, q.y)
    }

    /// Tell how far the noise lies above the edge of the patches, or below it.
    pub(crate) fn margin(&self, p: IVec2) -> f64 {
        // Patches that cover nothing need neither the noise nor its threshold.
        if self.size.cover <= 0. {
            return f64::NEG_INFINITY;
        }
        self.value(p) - self.edge()
    }

    /// Tell whether a patch covers this place.
    pub(crate) fn covers(&self, p: IVec2) -> bool {
        self.size.cover >= 1. || self.margin(p) > 0.
    }

    /// Tell how far inside a patch this place lies, from zero at its edge to one.
    pub(crate) fn intensity(&self, p: IVec2) -> f32 {
        let margin = self.margin(p);
        if margin <= 0. {
            return 0.;
        }
        // The edge of very rare patches lies beyond the usual peak.
        let span = (Self::PEAK - self.edge()).max(f64::EPSILON);
        (margin / span).min(1.) as f32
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
            for [x, y, z] in [[-1, 168, 0], [0, 0, 0], [i32::MAX, 7, i32::MIN]]
            {
                let position = world.at(IVec2::new(x, z), y);
                for channel in [
                    0,
                    WorldSeed::FLOWER_DRAW,
                    WorldSeed::VEGETATION_PICK,
                    u32::MAX,
                ] {
                    let mut state = 0;
                    for word in
                        [seed, x.into(), y.into(), z.into(), channel.into()]
                    {
                        state = voxelith_core::SplitMix64(
                            state ^ word.cast_unsigned(),
                        )
                        .draw();
                    }
                    let unit = (state >> 11) as f64 / (1_u64 << 53) as f64;
                    assert_eq!(position.hash(channel), state);
                    assert_eq!(
                        position.unit(channel).to_bits(),
                        unit.to_bits()
                    );
                }
            }
        }
    }

    /// Only a patch with an edge measures its field, and only once it is needed.
    #[test]
    fn patches_calibrate_on_first_use() {
        for (cover, constant) in
            [(0., Some(false)), (1., Some(true)), (0.3, None)]
        {
            let size = PatchSize::try_from((20., cover)).unwrap();
            let patch = NoisePatch::new(WorldSeed(7), 0, size);
            assert!(patch.threshold.get().is_none());
            let covered = patch.covers(IVec2::ONE);
            assert!(constant.is_none_or(|expected| covered == expected));
            assert_eq!(patch.threshold.get().is_some(), constant.is_none());
        }
    }

    /// A patch rises where it covers the ground and nowhere else, however rare it is.
    #[test]
    fn intensity_stays_inside_the_patches() {
        for cover in [0., 0.0002, 0.35, 0.9] {
            let size = PatchSize::try_from((20., cover)).unwrap();
            let patch = NoisePatch::new(WorldSeed(7), 0, size);
            let places = (-150..150)
                .flat_map(|z| (-150..150).map(move |x| IVec2::new(x, z) * 5));
            for p in places {
                assert_eq!(patch.intensity(p) > 0., patch.covers(p), "{cover}");
            }
        }
    }

    /// Every channel, single or a range for a list, belongs to one feature only. Features with
    /// a seed of their own (ores) still keep apart, so that a shared seed later costs nothing.
    #[test]
    fn channels_are_disjoint() {
        use WorldSeed as Seed;
        let one = |channel: u32| (channel, 1);
        let list = |channel: u32| (channel, Seed::LIST);
        let mut spans = vec![
            one(Seed::CLIMATE),
            one(Seed::SNOW_JITTER),
            one(Seed::ICE_JITTER),
            one(Seed::LANDFORM),
            one(Seed::TREE_DENSITY),
            one(Seed::SPECIES),
            one(Seed::TREE_SEED),
            one(Seed::TEMPERATURE),
            one(Seed::RAINFALL),
            one(Seed::FOREST),
            (Seed::DENSITY, Seed::STRATA - Seed::DENSITY),
            list(Seed::STRATA),
            list(Seed::FLOWER_PATCH),
            list(Seed::FLOWER_DRAW),
            one(Seed::SHELL_PICK),
            one(Seed::COMMUNITY_DRAW),
            one(Seed::VEGETATION_STACK),
            one(Seed::FERN_DRAW),
            one(Seed::VEGETATION_PICK),
            one(Seed::VEGETATION_COVER),
            one(Seed::BOLETE_DRAW),
            one(Seed::BERRY_DRAW),
            one(Seed::SCATTER_DRAW),
            one(Seed::POOL_PATCH),
            one(Seed::POOL_DEPTH),
            list(Seed::BED_PATCH),
            list(Seed::AQUATIC_RANGE),
            list(Seed::AQUATIC_PATCH),
            list(Seed::AQUATIC_DRAW),
            list(Seed::REEF_PATCH),
            list(Seed::DEPOSIT_PATCH),
            // Two offsets, the chance, the size, then one channel for every try.
            (Seed::DEN, 4 + crate::wildlife::Den::TRIES),
            one(Seed::NEST),
            one(Seed::RUIN),
            one(Seed::RUIN_PLAN),
            one(Seed::RUIN_TURN),
            one(Seed::RUIN_PART),
            (Seed::RUIN_DECAY, crate::config::Ruins::LOST),
            list(Seed::SETTLEMENT),
            list(Seed::OUTCROP_JITTER[0]),
            list(Seed::OUTCROP_JITTER[1]),
            list(Seed::OUTCROP_DRAW),
            list(Seed::OUTCROP_SIZE),
            list(Seed::OUTCROP_TURN),
            one(Seed::ORE_FIELD),
            one(Seed::LODE),
            one(Seed::LODE_DEPTH),
            one(Seed::LODE_SIZE),
            one(Seed::LODE_HEIGHT),
            one(Seed::LODE_TURN),
            one(Seed::LODE_SLOPE),
            one(Seed::LODE_STONES),
            one(Seed::ORE_FILL),
            one(Seed::ORE_GRADE),
            one(Seed::ORE_CRYSTAL),
            one(Seed::CAVE),
            one(Seed::CAVE_PLAN),
            one(Seed::CAVE_WAVE),
            one(Seed::CAVE_DEN),
            // The size of a cave den draws far above its pick.
            one(Seed::CAVE_DEN + (1 << 16)),
            one(Seed::DRIPSTONE),
            one(Seed::DRIPSTONE_SIZE),
            one(Seed::CRUST),
        ];
        for pair in [
            Seed::CLIMATE_JITTER,
            Seed::SITE,
            Seed::TREE_JITTER,
            Seed::LANDFORM_WARP,
            Seed::OCEAN_WARP,
            Seed::BOLETE_JITTER,
            Seed::BERRY_JITTER,
            Seed::SCATTER_JITTER,
            Seed::SEA_ROCKS,
            Seed::RUIN_JITTER,
            Seed::LODE_JITTER,
            Seed::ORE_SHIFT,
        ] {
            spans.extend(pair.map(one));
        }
        spans.extend(Seed::CONTINENTS.map(one));
        spans.extend(Seed::REEF.map(one));
        // Every kind of settlement fits its tries into its own share of the list.
        let tries = 1 + crate::config::Settlement::TRIES * Seed::SETTLEMENT_TRY;
        assert!(
            tries <= Seed::SETTLEMENT_KIND,
            "{tries} settlement channels"
        );
        // Sorted by start, each span must end before the next one begins.
        spans.sort_unstable();
        for pair in spans.windows(2) {
            let [(a, len), (b, _)] = pair else { continue };
            let end = u64::from(*a) + u64::from(*len);
            assert!(end <= u64::from(*b), "channels {a}+{len} reach into {b}");
        }
    }

    /// Hash results must be repeatable and sensitive to every input dimension.
    #[test]
    fn hash_is_pure_and_channel_sensitive() {
        let seed = WorldSeed(i64::MIN);
        let [a, b] = WorldSeed::CLIMATE_JITTER;
        let p = IVec2::new(-12, i32::MAX);
        let first = seed.at(p, 8).hash(a);
        assert_ne!(first, seed.at(p, 8).hash(b));
        assert_ne!(first, seed.at(p + IVec2::X, 8).hash(a));
        assert_ne!(first, seed.at(p, -8).hash(a));
        assert_ne!(first, seed.at(p.with_y(i32::MIN), 8).hash(a));
        assert_ne!(first, WorldSeed(1).at(p, 8).hash(a));
        assert_eq!(first, seed.at(p, 8).hash(a));
        assert_ne!(
            seed.noise_seed(WorldSeed::TEMPERATURE),
            seed.noise_seed(WorldSeed::RAINFALL)
        );
        assert_ne!(
            WorldSeed(0).at(IVec2::ZERO, 0).hash(WorldSeed::SPECIES),
            WorldSeed(1).at(IVec2::X, 0).hash(WorldSeed::SPECIES)
        );
    }

    /// Cover positive and negative coordinates in the half-open unit interval.
    #[test]
    fn unit_in_range() {
        let seed = WorldSeed(-1);
        for x in -5000..5000 {
            let draw = seed.at(IVec2::new(x, -x), 5);
            assert!((0.0..1.0).contains(&draw.unit(WorldSeed::TREE_DENSITY)));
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
