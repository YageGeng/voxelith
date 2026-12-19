//! World-aligned maps with complete filter footprints at shared region edges.
mod landform;
mod ocean;

use glam::{DVec2, IVec2};
use typed_builder::TypedBuilder;

use crate::climate::CellClimate;
use crate::seed::Field2;
use crate::{Generator, Landform, Latitude, WorldSeed};
pub(crate) use landform::BlendedLandform;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) struct RegionPos(pub IVec2);

impl RegionPos {
    const SIZE: i32 = 512;
}

impl From<(i32, i32)> for RegionPos {
    /// Map negative block coordinates to the region below the boundary.
    fn from((x, z): (i32, i32)) -> Self {
        Self(IVec2::new(x, z).div_euclid(IVec2::splat(Self::SIZE)))
    }
}

/// Keep permutation tables on the generator, independent of map eviction.
#[derive(TypedBuilder)]
pub(crate) struct RegionFields {
    temperature: Field2,
    rainfall: Field2,
    forest: Field2,
    landform: [Field2; 2],
    ocean: [Field2; 2],
    // Independent continent octaves prevent coincident features across scales.
    continents: [Field2; 6],
}

impl From<WorldSeed> for RegionFields {
    /// Assign separate channels to each noise field and displacement axis.
    fn from(seed: WorldSeed) -> Self {
        let field = |channel| Field2::new(&seed, channel);
        Self::builder()
            .temperature(field(WorldSeed::TEMPERATURE))
            .rainfall(field(WorldSeed::RAINFALL))
            .forest(field(WorldSeed::FOREST))
            .landform(WorldSeed::LANDFORM_WARP.map(field))
            .ocean(WorldSeed::OCEAN_WARP.map(field))
            .continents(WorldSeed::CONTINENTS.map(field))
            .build()
    }
}

impl Generator {
    /// Sample both climate pixels and landform cell centers in world space.
    fn climate_pixel(&self, p: IVec2) -> [f32; 3] {
        let lat = Latitude::at(p.y, self.polar_equator_distance());
        // Stretch the low-amplitude simplex output across the unit interval.
        let unit = |field: &Field2, wavelength: f64| {
            let q = p.as_dvec2() / wavelength;
            (0.5 + field.sample(q.x, q.y)).clamp(0.0, 1.0) as f32
        };
        let jitter = -8.0 + 11.5 * unit(&self.fields.temperature, 2048.0);
        [
            lat.base_temperature() + jitter,
            unit(&self.fields.rainfall, 768.0),
            unit(&self.fields.forest, 256.0),
        ]
    }
}

impl RegionFields {
    /// Displace world coordinates continuously before sampling either horizontal map.
    fn warp(
        p: IVec2,
        fields: &[Field2; 2],
        wavelength: f64,
        amplitude: f64,
    ) -> DVec2 {
        let point = p.as_dvec2();
        let q = point / wavelength;
        let offset = fields.each_ref().map(|field| {
            // Mix broad bends with smaller headlands without reintroducing cell edges.
            let a = field.sample(q.x, q.y);
            let b = field.sample(2.0 * q.x, 2.0 * q.y);
            let c = field.sample(4.0 * q.x, 4.0 * q.y);
            amplitude * ((4.0 * a + 2.0 * b + c) / 3.5).clamp(-1.0, 1.0)
        });
        point + DVec2::from_array(offset)
    }
}

/// A square lattice with one extra pixel beyond both inclusive region edges.
struct Grid<T, const STEP: i32>(Vec<T>);

impl<T, const STEP: i32> Grid<T, STEP> {
    const SIDE: usize = (RegionPos::SIZE / STEP + 3).cast_unsigned() as usize;

    /// Extend the interpolation margin by the raw filter radius before sampling.
    fn sample(
        origin: IVec2,
        radius: i32,
        mut pixel: impl FnMut(IVec2) -> T,
    ) -> Vec<T> {
        let range = -1 - radius..RegionPos::SIZE / STEP + 2 + radius;
        let mut pixels = Vec::with_capacity(range.len() * range.len());
        for z in range.clone() {
            for x in range.clone() {
                pixels.push(pixel(origin + IVec2::new(x, z) * STEP));
            }
        }
        pixels
    }

    /// Look up scalar or fixed-size samples inside the padded grid.
    fn corners(&self, local: IVec2) -> [(&T, f32); 4] {
        Self::indices(local)
            .map(|(i, w)| (self.0.get(i).expect("padded grid"), w))
    }

    /// Keep interpolation geometry independent of each pixel's storage stride.
    fn indices(local: IVec2) -> [(usize, f32); 4] {
        let shifted = local + IVec2::splat(STEP);
        let cell = shifted / STEP;
        let [x, z] = (shifted % STEP)
            .as_vec2()
            .to_array()
            .map(|v| v / STEP as f32);
        let i = cell.y.cast_unsigned() as usize * Self::SIDE
            + cell.x.cast_unsigned() as usize;
        [
            (i, (1.0 - x) * (1.0 - z)),
            (i + 1, x * (1.0 - z)),
            (i + Self::SIDE, (1.0 - x) * z),
            (i + Self::SIDE + 1, x * z),
        ]
    }
}

#[derive(TypedBuilder)]
pub(crate) struct RegionMaps {
    // Cell queries must match the scale used when sampling the cached pixels.
    polar_equator_distance: f64,
    origin: IVec2,
    climate: Grid<[f32; 3], 32>,
    ocean: Grid<f32, 32>,
    landforms: landform::LandformMap,
}

impl RegionMaps {
    /// Retain only sampled values so maps cannot keep a pack or seed alive.
    pub fn build(world: &Generator, pos: RegionPos) -> Self {
        let origin = pos.0 * RegionPos::SIZE;
        let fields = &world.fields;
        Self::builder()
            .origin(origin)
            .polar_equator_distance(world.polar_equator_distance())
            .climate(Grid(Grid::<_, 32>::sample(origin, 0, |p| {
                world.climate_pixel(p)
            })))
            .ocean(fields.ocean_map(origin, world.land_cover))
            .landforms(landform::LandformMap::build(world, origin))
            .build()
    }

    /// Borrow the pack's curve whenever interpolation selects only one form.
    pub fn landform<'a>(
        &self,
        forms: &'a [Landform],
        p: IVec2,
    ) -> BlendedLandform<'a> {
        BlendedLandform::blend(forms, self.landforms.weights(p - self.origin))
    }

    /// Jitter climate reads only, keeping terrain geometry smooth across columns.
    pub fn climate(&self, seed: WorldSeed, x: i32, z: i32) -> CellClimate {
        let local = IVec2::new(x, z) - self.origin;
        let jitter = WorldSeed::CLIMATE_JITTER.map(|channel| {
            (seed.hash(x.into(), 0, z.into(), channel) % 9) as i32 - 4
        });
        let mut climate = [0.0; 3];
        for (pixel, weight) in
            self.climate.corners(local + IVec2::from_array(jitter))
        {
            for (value, sample) in climate.iter_mut().zip(pixel) {
                *value += weight * sample;
            }
        }
        let [temperature, rainfall, forest_noise] = climate;
        let oceanicity = self
            .ocean
            .corners(local)
            .into_iter()
            .map(|(o, w)| o * w)
            .sum::<f32>();
        CellClimate::builder()
            .temperature(temperature)
            .rainfall(rainfall)
            .forest_noise(forest_noise)
            .latitude(Latitude::at(z, self.polar_equator_distance))
            .oceanicity(oceanicity)
            .build()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ClimateSample, WorldGenConfig, config::ClimateRange};
    use std::path::Path;
    use std::thread;
    use voxelith_core::BlockRegistry;

    struct Fixture(WorldGenConfig);

    impl Fixture {
        /// Use the complete test pack independently of the base content release.
        fn load() -> Self {
            let root = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/config/fixtures/valid");
            let registry = BlockRegistry::load(&root).unwrap();
            Self(WorldGenConfig::load(&root, &registry).unwrap())
        }

        /// Give each instance its own cache and seeded noise fields.
        fn generator(&self) -> Generator {
            Generator::new(
                -42,
                voxelith_core::WorldBorder::DEFAULT,
                self.0.clone(),
            )
        }
    }

    /// Draw random blocks in both hemispheres, reusing each sampled region.
    #[test]
    fn base_temperature_range() {
        let world = Fixture::load().generator();
        let random = WorldSeed(11);
        for i in 0..100 {
            let origin = IVec2::from_array([0, 1].map(|axis| {
                (random.hash(i, 0, 0, axis) % 116_000) as i32 - 58_000
            })) * 512;
            for j in 0..100 {
                let p =
                    origin
                        + IVec2::from_array([2, 3].map(|axis| {
                            (random.hash(i, j, 0, axis) % 512) as i32
                        }));
                let climate = world.climate_at(p.x, p.y);
                assert!((-28.0..=33.5).contains(&climate.temperature));
                assert_eq!(
                    climate.latitude,
                    Latitude::at(p.y, world.polar_equator_distance())
                );
            }
        }
    }

    /// Only the part of the column above sea level contributes cooling.
    #[test]
    fn lapse_rate() {
        let world = Fixture::load().generator();
        let c = world.region((0, 0).into()).climate(world.seed, 0, 0);
        assert!(
            (c.temperature_at(260) - c.temperature_at(160) + 15.0).abs() < 1e-5
        );
        assert!((c.temperature_at(0) - c.temperature_at(160)).abs() < 1e-5);
    }

    /// Altitude and climate corrections stay normalized across latitude bands.
    #[test]
    fn fertility_and_forest_in_unit_range() {
        let world = Fixture::load().generator();
        for z in (-30_000..=20_000).step_by(512) {
            let maps = world.region((0, z).into());
            for x in (0..512).step_by(8) {
                let c = maps.climate(world.seed, x, z);
                for y in [0, 160, 225, 310, 383] {
                    assert!((0.0..=1.0).contains(&c.fertility_at(y)));
                    assert!((0.0..=1.0).contains(&c.forest_at(y)));
                }
            }
        }
    }

    /// Pin both smoothstep midpoints and the independent altitude penalty.
    #[test]
    fn vegetation_uses_local_temperature_and_altitude() {
        let world = Fixture::load().generator();
        let mut c = world.region((0, 0).into()).climate(world.seed, 0, 0);
        c.rainfall = 0.4;
        c.forest_noise = 0.8;
        c.temperature = 5.0;
        let sea = ClimateSample::from(c.clone());
        assert!((sea.fertility - 0.2).abs() < 1e-6);
        assert!((sea.forest - 0.4).abs() < 1e-6);
        // After 100 blocks of cooling the local temperature is -5 degrees.
        c.temperature = 10.0;
        assert!(c.fertility_at(260).abs() < 1e-6);
        assert!((c.forest_at(260) - 0.2).abs() < 1e-6);
        c.temperature = 30.0;
        assert!((c.fertility_at(235) - 0.3).abs() < 1e-6);
    }

    /// Fully land or water packs must retain exact coverage after filtering.
    #[test]
    fn oceanicity_respects_land_cover_extremes() {
        let mut fixture = Fixture::load();
        for cover in [0.0, 1.0] {
            fixture.0.land_cover = cover;
            let world = fixture.generator();
            let maps = world.region((-1, 0).into());
            for x in (-512..0).step_by(17) {
                let c = maps.climate(world.seed, x, x + 512);
                assert!((c.oceanicity - (1.0 - cover)).abs() < f32::EPSILON);
            }
        }
    }

    /// All four maps must agree across both axes at a negative region corner.
    #[test]
    fn padded_corners_agree() {
        let world = Fixture::load().generator();
        let maps = [(-513, -1), (-512, -1), (-513, 0), (-512, 0)]
            .map(|p| world.region(p.into()));
        for z in -4..=4 {
            for x in -516..=-508 {
                let expected = maps[0].climate(world.seed, x, z);
                for map in &maps[1..] {
                    assert_eq!(map.climate(world.seed, x, z), expected);
                    let p = IVec2::new(x, z);
                    assert_eq!(
                        map.landform(&world.landforms, p),
                        maps[0].landform(&world.landforms, p)
                    );
                }
            }
        }
    }

    /// A seam must share its padded samples and have a bounded one-block slope.
    #[test]
    fn columns_continuous_across_region_border() {
        let world = Fixture::load().generator();
        let random = WorldSeed(23);
        for i in 0..1000 {
            let z = (random.hash(i, 0, 0, WorldSeed::SITE[0]) % 58_000_000)
                as i32
                - 29_000_000;
            let left = world.region((511, z).into());
            let right = world.region((512, z).into());
            let a = left.climate(world.seed, 511, z);
            let b = right.climate(world.seed, 512, z);
            assert_eq!(a, right.climate(world.seed, 511, z));
            assert_eq!(b, left.climate(world.seed, 512, z));
            assert!((a.temperature - b.temperature).abs() / 60.0 < 0.05);
            assert!((a.rainfall - b.rainfall).abs() < 0.05);
            assert!((a.oceanicity - b.oceanicity).abs() < 0.05);
            let a = left.landform(&world.landforms, IVec2::new(511, z));
            let b = right.landform(&world.landforms, IVec2::new(512, z));
            for (x, y) in a.octaves.into_iter().zip(b.octaves) {
                assert!((x - y).abs() < 0.05);
            }
        }
    }

    /// Check the actual interpolated weights including mixed and pure pixels.
    #[test]
    fn blend_weights_sum_to_one() {
        let world = Fixture::load().generator();
        let region = world.region((-1, -1).into());
        assert_eq!(region.origin, IVec2::splat(-512));
        let mut mixed = false;
        for z in (0..512).step_by(7) {
            for x in (0..512).step_by(11) {
                let weights = region.landforms.weights(IVec2::new(x, z));
                assert!((weights.clone().sum::<f32>() - 1.0).abs() < 1e-6);
                mixed |= weights.filter(|&w| w > 0.0).count() > 1;
            }
        }
        assert!(mixed);
    }

    /// Only the final form is eligible in hot cells, even with a tiny weight.
    #[test]
    fn landform_respects_climate_gate() {
        let mut fixture = Fixture::load();
        let (hot, others) = fixture.0.landforms.split_last_mut().unwrap();
        hot.weight = 0.001;
        for form in others {
            form.climate = ClimateRange::builder().max_temp(25.0).build();
        }
        let world = fixture.generator();
        let mut found = 0;
        for x in (-32_768..32_768).step_by(512) {
            let maps = world.region((x, 20_000).into());
            for dx in (0..512).step_by(8) {
                let p = IVec2::new(x + dx, 20_000);
                if maps.climate(world.seed, p.x, p.y).temperature > 30.0 {
                    found += 1;
                    assert!(
                        maps.landforms.weights(p - maps.origin).last().unwrap()
                            > 0.99
                    );
                }
            }
        }
        assert!(found > 0);
    }

    /// Compare full column data across independent caches and query orders.
    #[test]
    fn deterministic_across_instances() {
        let fixture = Fixture::load();
        let a = fixture.generator();
        let b = fixture.generator();
        let points =
            [(-513, 0), (29_000_000, -29_000_000), (0, 511), (512, 512)];
        thread::scope(|scope| {
            let other = scope.spawn(|| {
                points
                    .map(|(x, z)| a.region((x, z).into()).climate(a.seed, x, z))
            });
            let mut expected = Vec::new();
            for (x, z) in points.into_iter().rev() {
                expected.push(b.region((x, z).into()).climate(b.seed, x, z));
            }
            expected.reverse();
            assert_eq!(other.join().unwrap().as_slice(), expected);
        });
    }
}
