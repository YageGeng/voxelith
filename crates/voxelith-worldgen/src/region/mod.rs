//! World-aligned maps with complete filter footprints at shared region edges.
mod landform;
mod ocean;

use glam::{DVec2, IVec2};
use typed_builder::TypedBuilder;

use crate::climate::CellClimate;
use crate::seed::Field2;
use crate::{Landform, WorldSeed};
pub(crate) use landform::BlendedLandform;
use voxelith_climate::Latitude;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) struct RegionPos(pub IVec2);

impl RegionPos {
    // Seasonal interpolation must share the exact map boundaries.
    pub(crate) const SIZE: i32 = 512;

    /// Return near and far weights separately so whole rows can reuse an axis.
    pub(crate) fn axis(offset: i32, step: i32) -> [f32; 2] {
        let t = offset as f32 / step as f32;
        [1. - t, t]
    }

    /// Share X-fastest corner weights across padded grids and single-cell patches.
    pub(crate) fn weights(offset: IVec2, step: i32) -> [f32; 4] {
        let [west, east] = Self::axis(offset.x, step);
        let [north, south] = Self::axis(offset.y, step);
        [west * north, east * north, west * south, east * south]
    }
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
    seed: WorldSeed,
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
            .seed(seed)
            .temperature(field(WorldSeed::TEMPERATURE))
            .rainfall(field(WorldSeed::RAINFALL))
            .forest(field(WorldSeed::FOREST))
            .landform(WorldSeed::LANDFORM_WARP.map(field))
            .ocean(WorldSeed::OCEAN_WARP.map(field))
            .continents(WorldSeed::CONTINENTS.map(field))
            .build()
    }
}

impl RegionFields {
    const TEMP_MIN_OFFSET: f32 = -8.;
    const TEMP_RANGE: f32 = 11.5;
    const TEMP_WAVELENGTH: f64 = 2048.;
    const RAIN_WAVELENGTH: f64 = 768.;
    const FOREST_WAVELENGTH: f64 = 256.;

    /// Sample both climate pixels and landform cell centers in world space.
    fn climate_pixel(&self, p: IVec2) -> [f32; 3] {
        let lat = Latitude::at(p.y);
        // Stretch the low-amplitude simplex output across the unit interval.
        let unit = |field: &Field2, wavelength: f64| {
            let q = p.as_dvec2() / wavelength;
            (0.5 + field.sample(q.x, q.y)).clamp(0.0, 1.0) as f32
        };
        let jitter = Self::TEMP_MIN_OFFSET
            + Self::TEMP_RANGE * unit(&self.temperature, Self::TEMP_WAVELENGTH);
        [
            lat.base_temperature() + jitter,
            unit(&self.rainfall, Self::RAIN_WAVELENGTH),
            unit(&self.forest, Self::FOREST_WAVELENGTH),
        ]
    }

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
        let [nw, ne, sw, se] = RegionPos::weights(shifted % STEP, STEP);
        let i = cell.y.cast_unsigned() as usize * Self::SIDE
            + cell.x.cast_unsigned() as usize;
        [
            (i, nw),
            (i + 1, ne),
            (i + Self::SIDE, sw),
            (i + Self::SIDE + 1, se),
        ]
    }
}

#[derive(TypedBuilder)]
pub(crate) struct RegionMaps {
    // Keep the jitter seed with the sampled grid, independent of its generator.
    seed: WorldSeed,
    origin: IVec2,
    climate: Grid<[f32; 3], 32>,
    ocean: Grid<f32, 32>,
    landforms: landform::LandformMap,
}

impl RegionFields {
    /// Build independent maps without retaining references to the pack or noise tables.
    pub fn maps(
        &self,
        pos: RegionPos,
        cover: f32,
        forms: &[Landform],
    ) -> RegionMaps {
        let origin = pos.0 * RegionPos::SIZE;
        RegionMaps::builder()
            .origin(origin)
            .seed(self.seed)
            .climate(Grid(Grid::<_, 32>::sample(origin, 0, |p| {
                self.climate_pixel(p)
            })))
            .ocean(self.ocean_map(origin, cover))
            .landforms(landform::LandformMap::build(self, forms, origin))
            .build()
    }
}

impl RegionMaps {
    /// Borrow the pack's curve whenever interpolation selects only one form.
    pub fn landform<'a>(
        &self,
        forms: &'a [Landform],
        p: IVec2,
    ) -> BlendedLandform<'a> {
        BlendedLandform::blend(forms, self.landforms.weights(p - self.origin))
    }

    /// Jitter climate reads only, keeping terrain geometry smooth across columns.
    pub fn climate(&self, x: i32, z: i32) -> CellClimate {
        let p = IVec2::new(x, z);
        let local = p - self.origin;
        let draw = self.seed.at(p, 0);
        let jitter = WorldSeed::CLIMATE_JITTER
            .map(|channel| (draw.hash(channel) % 9) as i32 - 4);
        let mut climate = [0.0; 3];
        for (pixel, weight) in
            self.climate.corners(local + IVec2::from_array(jitter))
        {
            for (value, sample) in climate.iter_mut().zip(pixel) {
                *value += weight * sample;
            }
        }
        let [temperature, rainfall, forest_noise] = climate;
        let offshore = self
            .ocean
            .corners(local)
            .into_iter()
            .map(|(o, w)| o * w)
            .sum::<f32>();
        CellClimate::builder()
            .temperature(temperature)
            .rainfall(rainfall)
            .forest_noise(forest_noise)
            .offshore(offshore)
            .build()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Generator, WorldGenConfig, config::ClimateRange};
    use std::path::Path;
    use std::thread;
    use voxelith_core::ColumnPos;
    use voxelith_core::Content;

    struct Fixture(WorldGenConfig);

    impl Fixture {
        /// Use the complete test pack independently of the base content release.
        fn load() -> Self {
            let root = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/config/fixtures/valid");
            // Resolve the fixture palette before constructing the generator.
            let registry = Content::load(&root).unwrap().blocks;
            Self(WorldGenConfig::load(&root, &registry).unwrap())
        }

        /// Give each instance its own cache and seeded noise fields.
        fn generator(&self) -> Generator {
            Generator::new(
                -42,
                voxelith_core::WorldBorder::DEFAULT_RADIUS,
                self.0.clone(),
            )
        }
    }

    /// Compare every row with point sampling across independently selected regions.
    #[test]
    fn column_climate_matches_region_cells() {
        let seed = WorldSeed(7);
        let world = Generator::new(
            seed.0,
            voxelith_core::WorldBorder::DEFAULT_RADIUS,
            Fixture::load().0,
        );
        let mut shelf = 0;
        for i in 0..8 {
            let draw = seed.at(IVec2::X * i, 0);
            let column =
                ColumnPos(IVec2::from_array([0, 1].map(|axis| {
                    (draw.hash(axis) % 1_800_000) as i32 - 900_000
                })));
            let data = world.column_climate(column);
            let side = voxelith_core::CHUNK_SIZE;
            let origin = column.0 * side;
            for (i, ((&temperature, &rainfall), &sea)) in data
                .temperature
                .iter()
                .zip(data.rainfall.iter())
                .zip(data.sea.iter())
                .enumerate()
            {
                let sample = world.region((origin.x, origin.y).into()).climate(
                    origin.x + i as i32 % side,
                    origin.y + i as i32 / side,
                );
                assert_eq!(
                    (temperature, rainfall, sea),
                    (sample.temperature, sample.rainfall, sample.oceanicity())
                );
                shelf += usize::from(sea > 0. && sea < 1.);
            }
        }
        assert!(shelf > 0, "no sample lies between land and the open sea");
    }

    /// Draw random blocks in both hemispheres, reusing each sampled region.
    #[test]
    fn base_temperature_range() {
        let world = Fixture::load().generator();
        let random = WorldSeed(11);
        for i in 0..100 {
            let draw = random.at(IVec2::X * i, 0);
            let origin = IVec2::from_array(
                [0, 1].map(|axis| (draw.hash(axis) % 116_000) as i32 - 58_000),
            ) * 512;
            for j in 0..100 {
                let draw = random.at(IVec2::X * i, j);
                let p = origin
                    + IVec2::from_array(
                        [2, 3].map(|axis| (draw.hash(axis) % 512) as i32),
                    );
                let climate = world.region((p.x, p.y).into()).climate(p.x, p.y);
                assert!((-28.0..=33.5).contains(&climate.temperature));
                // The interpolated temperature stays close to the local latitude band.
                let base = Latitude::at(p.y).base_temperature();
                assert!((-8.1..=3.6).contains(&(climate.temperature - base)));
            }
        }
    }

    /// Only the part of the column above sea level contributes cooling.
    #[test]
    fn lapse_rate() {
        let world = Fixture::load().generator();
        let c = world.region((0, 0).into()).climate(0, 0);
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
                let c = maps.climate(x, z);
                for y in [0, 160, 225, 310, 383] {
                    assert!((0.0..=1.0).contains(&CellClimate::fertility(
                        c.temperature_at(y),
                        c.rainfall,
                        y
                    )));
                    assert!((0.0..=1.0).contains(&c.forest_at(y)));
                }
            }
        }
    }

    /// Pin both smoothstep midpoints and the independent altitude penalty.
    #[test]
    fn vegetation_uses_local_temperature_and_altitude() {
        let world = Fixture::load().generator();
        let mut c = world.region((0, 0).into()).climate(0, 0);
        c.rainfall = 0.4;
        c.forest_noise = 0.8;
        c.temperature = 5.0;
        // Exercise the production surface formula directly at sea level.
        assert!(
            (CellClimate::fertility(
                c.temperature,
                c.rainfall,
                voxelith_core::SEA_LEVEL
            ) - 0.2)
                .abs()
                < 1e-6
        );
        assert!((c.forest_at(voxelith_core::SEA_LEVEL) - 0.4).abs() < 1e-6);
        // After 100 blocks of cooling the local temperature is -5 degrees.
        c.temperature = 10.0;
        assert!(
            CellClimate::fertility(c.temperature_at(260), c.rainfall, 260)
                .abs()
                < 1e-6
        );
        assert!((c.forest_at(260) - 0.2).abs() < 1e-6);
        c.temperature = 30.0;
        assert!(
            (CellClimate::fertility(c.temperature_at(235), c.rainfall, 235)
                - 0.3)
                .abs()
                < 1e-6
        );
    }

    /// Fully land or water packs must retain exact coverage after filtering.
    #[test]
    fn sea_respects_land_cover_extremes() {
        let mut fixture = Fixture::load();
        for cover in [0.0, 1.0] {
            fixture.0.land_cover = cover;
            let world = fixture.generator();
            let maps = world.region((-1, 0).into());
            for x in (-512..0).step_by(17) {
                let c = maps.climate(x, x + 512);
                assert_eq!(c.oceanicity(), 1.0 - cover);
                assert_eq!(c.offshore > 1.2, cover == 0.0);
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
                let expected = maps[0].climate(x, z);
                for map in &maps[1..] {
                    assert_eq!(map.climate(x, z), expected);
                    let p = IVec2::new(x, z);
                    assert_eq!(
                        map.landform(&world.rules().landforms, p),
                        maps[0].landform(&world.rules().landforms, p)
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
            let draw = random.at(IVec2::X * i, 0);
            let z = (draw.hash(WorldSeed::SITE[0]) % 58_000_000) as i32
                - 29_000_000;
            let left = world.region((511, z).into());
            let right = world.region((512, z).into());
            let a = left.climate(511, z);
            let b = right.climate(512, z);
            assert_eq!(a, right.climate(511, z));
            assert_eq!(b, left.climate(512, z));
            assert!((a.temperature - b.temperature).abs() / 60.0 < 0.05);
            assert!((a.rainfall - b.rainfall).abs() < 0.05);
            assert!((a.offshore - b.offshore).abs() < 0.05);
            let a = left.landform(&world.rules().landforms, IVec2::new(511, z));
            let b =
                right.landform(&world.rules().landforms, IVec2::new(512, z));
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
                if maps.climate(p.x, p.y).temperature > 30.0 {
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
                points.map(|(x, z)| a.region((x, z).into()).climate(x, z))
            });
            let mut expected = Vec::new();
            for (x, z) in points.into_iter().rev() {
                expected.push(b.region((x, z).into()).climate(x, z));
            }
            expected.reverse();
            assert_eq!(other.join().unwrap().as_slice(), expected);
        });
    }
}
