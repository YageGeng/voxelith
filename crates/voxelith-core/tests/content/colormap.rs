//! Climate, season and sea in the colors of the maps.
use glam::Vec3;
use serde_json::{Value, json};
use voxelith_core::{Content, Face, TintSample};

use super::Fixtures;

impl Fixtures {
    /// Sample the local test map with independent climate and frost inputs.
    fn sample(mean: f32, rain: f32, season: f32, temperature: f32) -> Vec3 {
        let registry = Self::load("layers").expect("load layered pack");
        let tint = registry
            .id("test:leaves")
            .and_then(|id| registry.def(id))
            .and_then(|def| def.art.tint)
            .expect("tinted test leaves");
        let map = registry
            .colormaps()
            .get(usize::from(tint.colormap.0))
            .expect("local map");
        let sample = TintSample::builder()
            .mean_temperature(mean)
            .rainfall(rain)
            .season(map.season_at(season))
            .seasonal_temperature(temperature)
            .build();
        map.sample_with(sample).into()
    }
}

/// The midpoint of the four climate corners is their linear average.
#[test]
fn summer_samples_base_climate_colour() {
    let summer = Fixtures::sample(7.5, 0.5, 0.5, 10.0);
    assert!(summer.abs_diff_eq(Vec3::splat(0.25), 1e-6));
}

/// At 25 degrees even a full-weight red key leaves the climate unchanged.
#[test]
fn tropics_ignore_season() {
    let tropical = Fixtures::sample(25.0, 0.0, 0.25, 10.0);
    assert!(tropical.abs_diff_eq(Vec3::Y * (45.0 / 55.0), 1e-6));
}

/// Frost overrides the season in linear RGB, including the dark sRGB branch.
#[test]
fn frost_full_at_minus_four() {
    let frost = Vec3::new(0.2158605, 0.00303527, 1.0);
    let frozen = Fixtures::sample(-20.0, 0.0, 0.25, -4.0);
    assert!(frozen.abs_diff_eq(frost, 1e-6));
    let partial = Fixtures::sample(-20.0, 0.0, 0.25, -1.0);
    assert!(partial.abs_diff_eq(Vec3::X.lerp(frost, 0.15625), 1e-6));
}

/// Neither climate axis may be transposed or extrapolated.
#[test]
fn climate_bilinear_corners() {
    for (mean, rain, expected) in [
        (-20.0, 0.0, Vec3::ZERO),
        (-20.0, 1.0, Vec3::X),
        (35.0, 0.0, Vec3::Y),
        (35.0, 1.0, Vec3::Z),
        (40.0, -1.0, Vec3::Y),
        (-30.0, 2.0, Vec3::X),
    ] {
        assert!(
            Fixtures::sample(mean, rain, 0.5, 0.0).abs_diff_eq(expected, 1e-6)
        );
    }
}

/// Interpolate the two finished endpoint tints on both sides of the year boundary.
#[test]
fn season_keys_wrap_cyclically() {
    for (season, fraction) in [(0.875, 0.25), (0.0, 0.5), (0.125, 0.75)] {
        let expected = (Vec3::Z * 0.5).lerp(Vec3::X, fraction);
        let tint = Fixtures::sample(-20.0, 0.0, season, 0.0);
        assert!(tint.abs_diff_eq(expected, 1e-6));
    }
}

/// A black placeholder contributes no color on either side of summer.
#[test]
fn zero_weight_key_does_not_darken_neighbors() {
    let base = Fixtures::sample(10.0, 0.0, 0.5, 1.0);
    // Halfway to each key, a temperate cell also halves its influence.
    for (phase, color, weight) in [(0.375, Vec3::X, 1.0), (0.625, Vec3::Z, 0.5)]
    {
        let expected = base.lerp(color, weight * 0.5 * 0.5);
        let actual = Fixtures::sample(10.0, 0.0, phase, 1.0);
        assert!(actual.abs_diff_eq(expected, 1e-6), "{actual} != {expected}");
    }
}

/// Half the seasonal influence remains at a mean of ten degrees.
#[test]
fn temperate_season_weight() {
    let tint = Fixtures::sample(10.0, 0.0, 0.25, 1.0);
    assert!(tint.abs_diff_eq(Vec3::new(0.5, 15.0 / 55.0, 0.0), 1e-6));
}

/// A missing face list tints all faces, while untinted blocks stay unmarked.
#[test]
fn tint_faces_default_all() {
    let registry = Fixtures::load("layers").unwrap();
    let leaves = Fixtures::block(&registry, "test:leaves");
    assert_eq!(leaves.art.tint.unwrap().faces, [true; 6]);
    let water = Fixtures::block(&registry, "test:water");
    assert!(water.art.tint.is_none());
}

/// A later pack can supply the same local name without shadowing the local map.
#[test]
fn cross_pack_tint_survives_reordering() {
    let content = Fixtures::content("layers").unwrap();
    let mut codes = content.blocks.codes();
    codes[1..].reverse();
    let reordered = Fixtures::negotiated(&content, &codes).unwrap();
    assert_eq!(reordered.colormaps().len(), 2);
    let rock = Fixtures::block(&reordered, "test:rock");
    let tint = rock.art.tint.unwrap();
    assert_eq!(tint.faces, Face::ALL.map(|face| face == Face::Up));
    // Verify the resolved map through its public frost behavior.
    let map = reordered
        .colormaps()
        .get(usize::from(tint.colormap.0))
        .expect("cross-pack map");
    let frost = Vec3::from(
        map.sample_with(
            TintSample::builder()
                .season(map.season_at(0.0))
                .mean_temperature(0.0)
                .rainfall(0.0)
                .seasonal_temperature(-4.0)
                .build(),
        ),
    );
    assert!(frost.abs_diff_eq(Vec3::ONE, 1e-6));
}

/// Every mistake in a map or in its use must name the file and the exact field.
#[test]
fn mistakes_name_their_field() {
    for (pack, file, field, word) in [
        ("unknown_colormap", "rock", "tint.colormap", "missing"),
        ("unknown_tint_face", "rock", "tint.faces[1]", "top"),
        // The loader never sorts user data silently.
        ("unsorted_season_keys", "grass", "season[1].at", "season"),
        ("bad_colour", "grass", "climate.hot_wet", "climate"),
        ("unknown_season_field", "grass", "season[0].weigth", "color"),
    ] {
        Fixtures::rejected(pack, file, field, &[word]);
    }
}

/// Water clamps and interpolates in linear RGB independently of weather and season.
#[test]
fn temperature_stops_colormap() {
    let registry = Fixtures::base();
    let [fresh, salt] = ["base:water-fresh", "base:water-salt"]
        .map(|code| Fixtures::block(&registry, code).art.tint.unwrap());
    assert_eq!(fresh, salt);
    assert_eq!(fresh.faces, [true; 6]);
    let map = &registry.colormaps()[usize::from(fresh.colormap.0)];
    // All four reference colors are above the linear segment of the sRGB curve.
    let linear = |rgb: [u8; 3]| {
        Vec3::from(
            rgb.map(|v| ((f32::from(v) / 255. + 0.055) / 1.055).powf(2.4)),
        )
    };
    for (mean, expected) in [
        (-10., linear([0x3f, 0x62, 0x6a])),
        (40., linear([0x4f, 0xae, 0x9a])),
        (
            17.,
            (linear([0x3c, 0x7a, 0x74]) + linear([0x42, 0x92, 0x84])) * 0.5,
        ),
    ] {
        let mut sample = TintSample::builder()
            .mean_temperature(mean)
            .rainfall(0.)
            .season(map.season_at(0.))
            .seasonal_temperature(-20.)
            .build();
        let winter = map.sample_with(sample);
        assert!(Vec3::from(winter).abs_diff_eq(expected, 1e-6));
        sample.season = map.season_at(0.5);
        sample.rainfall = 1.;
        sample.seasonal_temperature = 25.;
        assert_eq!(map.sample_with(sample), winter);
    }
    // Out at sea the second list takes over, and half way both have their share.
    let [lake, coast, ocean] = [0., 0.5, 1.].map(|sea| {
        let sample = TintSample::builder()
            .mean_temperature(-10.)
            .rainfall(0.)
            .sea(sea)
            .build();
        Vec3::from(map.sample_with(sample))
    });
    assert!(lake.abs_diff_eq(linear([0x3f, 0x62, 0x6a]), 1e-6));
    assert!(ocean.abs_diff_eq(linear([0x35, 0x56, 0x6e]), 1e-6));
    assert!(coast.abs_diff_eq((lake + ocean) * 0.5, 1e-6));
}

/// Reject incomplete or unordered interpolation intervals at the source file.
#[test]
fn temperature_stops_validation() {
    let dir = Fixtures::pack();
    let rejected = |map: Value, field: &str| {
        Fixtures::write(&dir, "colormaps/bad", map);
        Fixtures::rejected(&dir, "colormaps/bad", field, &[]);
    };
    let good = [(5, "#112233"), (12, "#112233")];
    for (temps, at) in [
        (vec![12, 5], "[1][0]"),
        (vec![12, 12], "[1][0]"),
        (vec![12], ""),
        (vec![], ""),
    ] {
        let stops: Vec<_> = temps.iter().map(|t| (t, "#112233")).collect();
        let land = json!({"temperature_stops": stops});
        rejected(land, &format!("temperature_stops{at}"));
        let sea = json!({"temperature_stops": good, "sea_stops": stops});
        rejected(sea, &format!("sea_stops{at}"));
    }
    rejected(json!({"sea_stops": good}), "sea_stops");
    let both = json!({"temperature_stops": good, "sea_stops": good});
    Fixtures::write(&dir, "colormaps/bad", both);
    Content::load(dir.path()).unwrap();
}
