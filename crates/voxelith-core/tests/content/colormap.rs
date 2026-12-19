use glam::Vec3;
use voxelith_core::{Face, TintSample};

use super::Fixtures;

impl Fixtures {
    /// Sample the local test map with independent climate and frost inputs.
    fn sample(mean: f32, rain: f32, season: f32, temperature: f32) -> Vec3 {
        let registry = Self::load("layers").expect("load layered pack");
        let tint = registry
            .id("test:leaves")
            .and_then(|id| registry.def(id))
            .and_then(|def| def.tint)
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
    let leaves = registry.def(registry.id("test:leaves").unwrap()).unwrap();
    assert_eq!(leaves.tint.unwrap().faces, [true; 6]);
    let water = registry.def(registry.id("test:water").unwrap()).unwrap();
    assert!(water.tint.is_none());
}

/// A later pack can supply the same local name without shadowing the local map.
#[test]
fn cross_pack_tint_survives_reordering() {
    let registry = Fixtures::load("layers").unwrap();
    let mut codes = registry.codes();
    codes[1..].reverse();
    let reordered = registry.reordered(&codes).unwrap();
    assert_eq!(reordered.colormaps().len(), 2);
    let rock = reordered.def(reordered.id("test:rock").unwrap()).unwrap();
    let tint = rock.tint.unwrap();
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

/// Retain the unresolved reference and its originating field.
#[test]
fn unknown_colormap_rejected() {
    let error = Fixtures::error("unknown_colormap").to_string();
    assert!(
        error.contains("rock.json")
            && error.contains("tint.colormap")
            && error.contains("missing"),
        "{error}"
    );
}

/// Identify the offending element inside the face list.
#[test]
fn unknown_tint_face_rejected() {
    let error = Fixtures::error("unknown_tint_face").to_string();
    assert!(
        error.contains("rock.json")
            && error.contains("tint.faces[1]")
            && error.contains("top"),
        "{error}"
    );
}

/// Reject decreasing times instead of silently sorting user data.
#[test]
fn unsorted_season_keys_rejected() {
    let error = Fixtures::error("unsorted_season_keys").to_string();
    assert!(
        error.contains("grass.json") && error.contains("season[1].at"),
        "{error}"
    );
}

/// A malformed hex string must retain the exact corner path.
#[test]
fn bad_colour_rejected() {
    let error = Fixtures::error("bad_colour").to_string();
    assert!(
        error.contains("grass.json") && error.contains("climate.hot_wet"),
        "{error}"
    );
}

/// Reject unrecognized fields in a nested keyframe.
#[test]
fn unknown_season_field_rejected() {
    let error = Fixtures::error("unknown_season_field").to_string();
    assert!(
        error.contains("grass.json")
            && error.contains("season[0]")
            && error.contains("weigth"),
        "{error}"
    );
}
