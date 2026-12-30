use std::f32::consts::{FRAC_PI_2, TAU};

use bevy::{
    asset::{AssetPath, RenderAssetUsages, embedded_path},
    mesh::Indices,
    pbr::{ExtendedMaterial, MaterialExtension},
    prelude::*,
    render::render_resource::{AsBindGroup, PrimitiveTopology},
    shader::ShaderRef,
};
use voxelith_climate::{Latitude, SunPosition};

use super::Environment;
use super::{SkyLayer, SkyState, SkyView};
use crate::{WorldCamera, climate::ClientClock};

#[derive(Debug, PartialEq)]
struct MoonPhase(u8);

impl MoonPhase {
    /// Advance by one quarter every 2.25 days from the start of the month.
    #[expect(
        clippy::cast_sign_loss,
        reason = "Euclidean remainder is nonnegative"
    )]
    fn at(day_in_month: u32, day_fraction: f32) -> Self {
        let phase = (day_in_month as f32 + day_fraction) * 4. / 9.;
        Self(phase.rem_euclid(4.).floor() as u8)
    }
}

/// Each entry packs a unit direction and a side length per hundred blocks.
#[derive(Debug, PartialEq)]
struct StarField(Vec<Vec4>);

impl StarField {
    /// Sample equal areas of the unit sphere with a session-independent seed.
    fn generate() -> Self {
        let mut rng = fastrand::Rng::with_seed(10842);
        Self(
            (0..1500)
                .map(|_| {
                    let y = 2. * rng.f32() - 1.;
                    let r = (1. - y * y).sqrt();
                    let (sin, cos) = (TAU * rng.f32()).sin_cos();
                    Vec4::new(r * cos, y, r * sin, 0.15 + 0.1 * rng.f32())
                })
                .collect(),
        )
    }

    /// Suppress stars in full daylight or complete rain cover.
    fn brightness(daylight: f32, rain: f32) -> f32 {
        0.5 * (1. - daylight) * (1. - rain)
    }
}

impl From<StarField> for Mesh {
    /// Bake inward-facing tangent quads once so the entire sky rotates as one mesh.
    fn from(field: StarField) -> Self {
        let mut positions = Vec::with_capacity(field.0.len() * 4);
        let mut normals = Vec::with_capacity(positions.capacity());
        let mut indices = Vec::with_capacity(field.0.len() * 6);
        for star in field.0 {
            let normal = -star.truncate();
            let center = -normal * Celestial::DISTANCE;
            let half = star.w * Celestial::DISTANCE / 200.;
            let (u, v) = normal.any_orthonormal_pair();
            let start = positions.len() as u32;
            for corner in [-u - v, u - v, u + v, -u + v] {
                positions.push((center + half * corner).to_array());
                normals.push(normal.to_array());
            }
            indices.extend([0, 1, 2, 0, 2, 3].map(|i| start + i));
        }
        Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::RENDER_WORLD,
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
        .with_inserted_indices(Indices::U32(indices))
    }
}

/// Clip individual stars in the rotating mesh and the lower edges of both discs.
#[derive(Asset, AsBindGroup, TypePath, Clone)]
pub(super) struct Horizon {
    // The shader clips at a fixed elevation and needs no per-body bindings.
}

impl MaterialExtension for Horizon {
    /// Fade in world space after the star mesh has rotated into the local frame.
    fn fragment_shader() -> ShaderRef {
        AssetPath::from_path_buf(embedded_path!("celestial.wesl"))
            .with_source("embedded")
            .into()
    }
}

pub(super) type CelestialMaterial = ExtendedMaterial<StandardMaterial, Horizon>;

#[derive(Component)]
// SkyEye::update exposes its query signature for system ordering.
pub(crate) enum Body {
    Sun,
    Moon,
    Stars,
}

impl Body {
    // The shader interpolates by the vertical component of a normalized view ray.
    const CUTOFF: f32 = -0.06975647; // sin(-4 degrees)

    /// Cull a whole disc below the fade band, keeping the rotating star field per-fragment.
    pub(super) fn visible(&self, sky: &SkyState) -> bool {
        let height = match self {
            Self::Sun => sky.sun.elevation.sin(),
            Self::Moon => -sky.sun.elevation.sin(),
            Self::Stars => 1.,
        };
        height > Self::CUTOFF && self.brightness(sky.daylight, sky.rain) > 0.
    }

    /// Attenuate both additive discs through rain so they cannot shine through overcast skies.
    fn brightness(&self, daylight: f32, rain: f32) -> f32 {
        match self {
            Self::Sun | Self::Moon => 1. - rain,
            Self::Stars => StarField::brightness(daylight, rain),
        }
    }
}

#[derive(Resource)]
pub(super) struct Celestial {
    pub(super) direction: Vec3,
    phases: [Handle<Image>; 4],
}

impl Celestial {
    const DISTANCE: f32 = 800.;

    /// Allocate the additive materials and immutable geometry for the session.
    pub(super) fn spawn(
        mut commands: Commands<'_, '_>,
        environment: Res<'_, Environment>,
        mut meshes: ResMut<'_, Assets<Mesh>>,
        mut materials: ResMut<'_, Assets<CelestialMaterial>>,
    ) {
        let quad = |ratio| {
            Mesh::from(Rectangle::from_size(Vec2::splat(
                Self::DISTANCE * ratio,
            )))
        };
        // Reuse the sprites validated before the session connected.
        for (body, mesh, texture) in [
            (Body::Sun, quad(0.3), Some(environment.sun.clone())),
            (Body::Moon, quad(0.2), Some(environment.phases[0].clone())),
            (Body::Stars, StarField::generate().into(), None),
        ] {
            let material = StandardMaterial {
                unlit: true,
                fog_enabled: false,
                alpha_mode: AlphaMode::Add,
                base_color_texture: texture,
                ..default()
            };
            commands.spawn((
                // No scene geometry may survive a world switch.
                DespawnOnExit(crate::AppState::Session),
                body,
                SkyLayer,
                Mesh3d(meshes.add(mesh)),
                MeshMaterial3d(materials.add(CelestialMaterial {
                    base: material,
                    extension: Horizon {},
                })),
            ));
        }
        commands.insert_resource(Self {
            direction: Vec3::Y,
            phases: environment.phases.clone(),
        });
    }

    /// Rotate the equatorial sky into the local frame, with east along positive X.
    fn orient(&mut self, clock: &ClientClock, view: &SkyView<'_>) -> Quat {
        let time = clock.now();
        // Sample latitude in the same absolute cell as the fog.
        let latitude = Latitude::at(view.eye.cell.z);
        let hour = TAU * (time.day_rel() as f32 - 0.5);
        let rotation = Quat::from_rotation_x(latitude.signed() * FRAC_PI_2)
            * Quat::from_rotation_z(hour);
        // At the north pole solar elevation equals declination. Reuse the climate
        // model rather than duplicating its seasonal constants to recover azimuth.
        let pole = Latitude {
            t: 0.,
            hemisphere: voxelith_climate::Hemisphere::North,
        };
        let delta =
            SunPosition::at(&pole, &time, view.climate.fields.calendar())
                .elevation;
        self.direction = rotation * Vec3::new(0., delta.cos(), -delta.sin());
        rotation
    }

    /// Select the active phase from the synchronized, one-based calendar date.
    fn moon(&self, clock: &ClientClock, view: &SkyView<'_>) -> &Handle<Image> {
        let time = clock.now();
        let phase = MoonPhase::at(
            u32::from(time.date(view.climate.fields.calendar()).day - 1),
            time.day_rel() as f32,
        );
        self.phases
            .get(usize::from(phase.0))
            .expect("four moon phases")
    }

    /// Track the camera and change material assets only when their inputs change.
    pub(super) fn update(
        mut sky: ResMut<'_, Self>,
        view: SkyView<'_>,
        clock: Res<'_, ClientClock>,
        mut bodies: Query<
            '_,
            '_,
            (&Body, &mut Transform, &MeshMaterial3d<CelestialMaterial>),
        >,
        mut materials: ResMut<'_, Assets<CelestialMaterial>>,
        // Keep the sun and stars centered on the terrain view.
        camera: Single<'_, '_, &Transform, (With<WorldCamera>, Without<Body>)>,
    ) {
        let rotation = sky.orient(&clock, &view);
        let center = camera.translation;
        for (body, mut transform, handle) in &mut bodies {
            // The shared sky layer controls visibility independently of the tint.
            let light = body.brightness(view.sky.daylight, view.sky.rain);
            let color = Color::linear_rgb(light, light, light);
            let mut material = materials
                .get_mut(&handle.0)
                .expect("installed celestial material");
            if material.base.base_color != color {
                material.base.base_color = color;
            }
            match body {
                Body::Stars => {
                    *transform = Transform::from_translation(center)
                        .with_rotation(rotation);
                },
                Body::Sun | Body::Moon => {
                    let mut direction = sky.direction;
                    if matches!(body, Body::Moon) {
                        direction = -direction;
                        let texture = sky.moon(&clock, &view);
                        if material.base.base_color_texture.as_ref()
                            != Some(texture)
                        {
                            material.base.base_color_texture =
                                Some(texture.clone());
                        }
                    }
                    *transform = Transform::from_translation(
                        center + Self::DISTANCE * direction,
                    )
                    // Rectangle fronts are +Z, opposite Bevy's -Z look axis.
                    .looking_to(direction, Vec3::Y);
                },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Check every phase boundary and the final fractional day.
    #[test]
    fn moon_phase_follows_month() {
        for (day, fraction, phase) in [
            (0, 0., 0),
            (2, 0.25, 1),
            (4, 0.5, 2),
            (6, 0.75, 3),
            (8, 0.99, 3),
        ] {
            assert_eq!(MoonPhase::at(day, fraction), MoonPhase(phase));
        }
    }

    /// Check both sides of the horizon and keep night stars for per-ray clipping.
    #[test]
    fn celestial_hidden_below_horizon() {
        let mut sky = SkyState::default();
        for (degrees, sun, moon) in [
            (-5_f32, false, true),
            (-2., true, true),
            (0., true, true),
            (2., true, true),
            (5., true, false),
        ] {
            sky.refresh(
                SunPosition {
                    elevation: degrees.to_radians(),
                },
                0.,
            );
            assert_eq!(Body::Sun.visible(&sky), sun);
            assert_eq!(Body::Moon.visible(&sky), moon);
        }
        assert!((-5_f32).to_radians().sin() < Body::CUTOFF);
        assert!((-2_f32).to_radians().sin() > Body::CUTOFF);
        sky.refresh(SunPosition { elevation: -1. }, 0.);
        assert!(Body::Stars.visible(&sky));
        sky.refresh(SunPosition { elevation: 1. }, 0.);
        assert!(!Body::Stars.visible(&sky));
    }

    /// Both discs must fade linearly and stay within range for extreme precipitation.
    #[test]
    fn sun_and_moon_fade_in_rain() {
        for body in [Body::Sun, Body::Moon] {
            for (rain, expected) in
                [(-1., 1.), (0., 1.), (0.5, 0.5), (1., 0.), (2., 0.)]
            {
                assert!(
                    (body.brightness(1., SkyState::quantize(rain)) - expected)
                        .abs()
                        < f32::EPSILON
                );
            }
        }
    }

    /// Rebuilding the mesh must not reshuffle stars or brighten overcast skies.
    #[test]
    fn stars_fixed_seed_and_brightness() {
        let stars = StarField::generate();
        assert_eq!(stars, StarField::generate());
        assert_eq!(stars.0.len(), 1500);
        for star in stars.0 {
            assert!((star.truncate().length() - 1.).abs() < 1e-6);
            assert!((0.15..=0.25).contains(&star.w));
        }
        for (day, rain, expected) in [(1., 0., 0.), (0., 0., 0.5), (0., 1., 0.)]
        {
            assert!(
                (StarField::brightness(day, rain) - expected).abs()
                    < f32::EPSILON
            );
        }
    }
}
