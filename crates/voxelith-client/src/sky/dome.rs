use bevy::{
    asset::{AssetPath, embedded_path},
    prelude::*,
    render::render_resource::{AsBindGroup, ShaderType},
    shader::ShaderRef,
};
use typed_builder::TypedBuilder;

use super::{SkyEye, SkyState, celestial::Celestial};

struct SunriseGlow {
    color: Vec3,
    alpha: f32,
}

impl SunriseGlow {
    const STOPS: [(f32, Vec4); 7] = [
        (-14., Vec4::new(187., 53., 51., 0.)),
        (-10., Vec4::new(187., 53., 51., 0.12)),
        (-6., Vec4::new(204., 71., 51., 0.76)),
        (-2., Vec4::new(218., 99., 51., 1.)),
        (2., Vec4::new(231., 135., 51., 0.69)),
        (6., Vec4::new(239., 163., 51., 0.37)),
        (12., Vec4::new(239., 163., 51., 0.)),
    ];

    /// Hold the nearest visible hue at transparent endpoints to avoid dark fringes.
    fn at(elevation_deg: f32) -> Self {
        let e = elevation_deg.clamp(-14., 12.);
        let &[(lo, a), (hi, b)] = Self::STOPS
            .array_windows()
            .find(|[_, (hi, _)]| e <= *hi)
            .expect("clamped solar elevation");
        let glow = a.lerp(b, (e - lo) / (hi - lo));
        Self {
            color: glow.truncate() / 255.,
            alpha: glow.w,
        }
    }
}

/// The dome bypasses PBR lighting and fog, with display-space gradient endpoints.
#[derive(Asset, AsBindGroup, Clone, TypePath)]
pub(super) struct SkyMaterial {
    #[uniform(0)]
    gradient: DomeUniform,
}

/// Upload all changing endpoints and twilight parameters in one aligned buffer.
#[derive(ShaderType, Clone, TypedBuilder, PartialEq)]
struct DomeUniform {
    sky: Vec3,
    horizon: Vec3,
    glow: Vec4,
    azimuth: Vec2,
}

impl Material for SkyMaterial {
    /// Retain Bevy's standard sphere vertex layout.
    fn fragment_shader() -> ShaderRef {
        AssetPath::from_path_buf(embedded_path!("dome.wesl"))
            .with_source("embedded")
            .into()
    }
}

impl SkyMaterial {
    // Enclose Celestial::DISTANCE (800) and the cloud reach (~576), but stay
    // inside the camera far plane so all sky layers retain their depth order.
    const RADIUS: f32 = 900.;

    /// Reverse only winding so interpolated normals still point toward the sky.
    pub(super) fn spawn(
        mut commands: Commands<'_, '_>,
        mut meshes: ResMut<'_, Assets<Mesh>>,
        mut materials: ResMut<'_, Assets<Self>>,
    ) {
        let sphere = Sphere::new(Self::RADIUS)
            .mesh()
            .uv(64, 32)
            .with_inverted_winding()
            .expect("indexed sphere triangles");
        let initial = DomeUniform::builder()
            .sky(Vec3::ZERO)
            .horizon(Vec3::ZERO)
            .glow(Vec4::ZERO)
            .azimuth(Vec2::ZERO)
            .build();
        commands.spawn((
            Mesh3d(meshes.add(sphere)),
            MeshMaterial3d(materials.add(Self { gradient: initial })),
        ));
    }

    /// Read the actual camera fog so terrain, clear color and horizon cannot drift apart.
    pub(super) fn update(
        camera: Single<'_, '_, (&Transform, &DistanceFog), With<Camera3d>>,
        mut dome: Single<
            '_,
            '_,
            (&mut Transform, &MeshMaterial3d<Self>),
            Without<Camera3d>,
        >,
        mut materials: ResMut<'_, Assets<Self>>,
        sky: Res<'_, SkyState>,
        sun: Res<'_, Celestial>,
        eye: Res<'_, SkyEye>,
    ) {
        let (view, fog) = *camera;
        dome.0.translation = view.translation;
        let horizon = fog.color.to_srgba().to_vec3();
        // Flatten both gradient endpoints and suppress twilight through the water surface.
        let (zenith, glow) = if eye.underwater {
            (horizon, Vec4::ZERO)
        } else {
            // The glow extends beyond daylight saturation. Snap its own angle to 1/16 degree.
            let angle = (sky.sun.elevation.to_degrees() * 16.).round() / 16.;
            let glow = SunriseGlow::at(angle);
            (sky.colors.sky, glow.color.extend(glow.alpha))
        };
        let next = DomeUniform::builder()
            .sky(zenith)
            .horizon(horizon)
            .glow(glow)
            .azimuth(if glow.w > 0. {
                (sun.direction.xz().normalize_or_zero() * 256.).round() / 256.
            } else {
                Vec2::ZERO
            })
            .build();
        // Keep both the asset and its store unchanged within the current fog bucket.
        let handle = &dome.1.0;
        let current = materials.get(handle).expect("installed dome material");
        if current.gradient != next {
            materials
                .get_mut(handle)
                .expect("installed dome material")
                .gradient = next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{sky::SkyLayer, tests::Harness};
    use voxelith_climate::SunPosition;

    /// Pin each reference stop and the interpolation across the morning band.
    #[test]
    fn sunrise_glow_table() {
        for (e, alpha, red, green) in [
            (-14., 0., 187., 53.),
            (-10., 0.12, 187., 53.),
            (-6., 0.76, 204., 71.),
            (-2., 1., 218., 99.),
            (2., 0.69, 231., 135.),
            (4., 0.53, 235., 149.),
            (6., 0.37, 239., 163.),
            (12., 0., 239., 163.),
        ] {
            let glow = SunriseGlow::at(e);
            assert!((glow.alpha - alpha).abs() < 1e-6);
            assert!(
                glow.color
                    .abs_diff_eq(Vec3::new(red, green, 51.) / 255., 1e-6)
            );
        }
    }

    impl Harness {
        /// Look up the dome bound to the scene rather than inspecting an unused asset.
        fn dome(&mut self) -> &DomeUniform {
            let world = self.0.world_mut();
            let handle = world
                .query::<&MeshMaterial3d<SkyMaterial>>()
                .single(world)
                .unwrap();
            &world
                .resource::<Assets<SkyMaterial>>()
                .get(&handle.0)
                .unwrap()
                .gradient
        }
    }

    /// Avoid dirtying the material store for adaptation below a single color step.
    #[test]
    fn underwater_dome_changes_only_at_bucket_boundaries() {
        let mut view = Harness::view();
        view.frame(1.8, 0);
        let changed = |world: &World| {
            world.resource_ref::<Assets<SkyMaterial>>().last_changed()
        };
        let initial = changed(view.0.world());
        // Apply the sub-bucket step through the harness clock.
        view.0
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_millis(5),
            ));
        view.0.update();
        assert_eq!(changed(view.0.world()), initial);
        view.frame(1.8, 1);
        assert_ne!(changed(view.0.world()), initial);
    }

    /// Check the uploaded horizon uniform against both other background paths.
    #[test]
    fn fog_and_dome_horizon_share_color() {
        let mut view = Harness::view();
        for degrees in [-90_f32, 0., 90.] {
            for rain in [0., 1.] {
                view.0.world_mut().resource_mut::<SkyState>().refresh(
                    SunPosition {
                        elevation: degrees.to_radians(),
                    },
                    rain,
                );
                let fog = view.frame(2., 0);
                assert_eq!(
                    view.0.world().resource::<ClearColor>().0,
                    fog.color
                );
                let dome = view.dome();
                assert_eq!(fog.color.to_srgba().to_vec3(), dome.horizon);
            }
        }
    }

    /// Hide every unfogged layer even at zero elapsed time and restore the twilight sky on exit.
    #[test]
    fn sky_hidden_underwater() {
        let mut view = Harness::view();
        // Only the material binding and visibility are needed for the cloud layer.
        view.0.world_mut().spawn((SkyLayer, Visibility::Inherited));
        for (height, expected) in
            [(1.8, Visibility::Hidden), (1.9, Visibility::Inherited)]
        {
            let fog = view.frame(height, 0);
            let world = view.0.world_mut();
            type Layer = With<SkyLayer>;
            let mut layers = world.query_filtered::<&Visibility, Layer>();
            assert_eq!(
                layers.iter(world).copied().collect::<Vec<_>>(),
                [expected; 4]
            );
            assert_eq!(world.resource::<ClearColor>().0, fog.color);
            let dome = view.dome();
            assert_eq!(dome.horizon, fog.color.to_srgba().to_vec3());
            if expected == Visibility::Hidden {
                assert_eq!(dome.sky, dome.horizon);
                assert_eq!(dome.glow, Vec4::ZERO);
            } else {
                assert_ne!(dome.sky, dome.horizon);
                assert!(dome.glow.w > 0.);
            }
        }
    }
}
