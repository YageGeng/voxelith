use bevy::{
    asset::{AssetPath, embedded_path},
    prelude::*,
    render::{render_resource::AsBindGroup, storage::ShaderBuffer},
    shader::ShaderRef,
};

use bytemuck::{Pod, Zeroable};
use typed_builder::TypedBuilder;

use super::{SkyView, celestial::Celestial, fog::FogRange};
use crate::WorldCamera;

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
    // The binding stays fixed as weather, twilight and water visibility change.
    #[storage(102, read_only)]
    atmosphere: Handle<ShaderBuffer>,
}

/// Mirror the four storage rows in atmosphere.wesl without implicit vec3 padding.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Pod, Zeroable, TypedBuilder)]
struct AtmosphereData {
    sky: Vec4,
    horizon: Vec4,
    glow: Vec4,
    // The horizontal sun direction and linear fog interval share the last row.
    direction_range: Vec4,
}

/// One storage allocation supplies the dome and all terrain material variants.
#[derive(Resource)]
pub(crate) struct Atmosphere(pub Handle<ShaderBuffer>);

impl FromWorld for Atmosphere {
    /// Allocate four aligned rows once, before either material is created.
    fn from_world(world: &mut World) -> Self {
        let mut buffers = world.resource_mut::<Assets<ShaderBuffer>>();
        Self(buffers.add(ShaderBuffer::from(vec![AtmosphereData::zeroed()])))
    }
}

impl Material for SkyMaterial {
    /// Save the prepass, which exists only for the depth that water reads.
    fn enable_prepass() -> bool {
        false
    }

    /// Retain Bevy's standard sphere vertex layout.
    fn fragment_shader() -> ShaderRef {
        AssetPath::from_path_buf(embedded_path!("dome.wesl"))
            .with_source("embedded")
            .into()
    }

    /// Draw in the masked phase, after opaque terrain has hidden most of the sky.
    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Mask(0.)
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
        atmosphere: Res<'_, Atmosphere>,
    ) {
        let sphere = Sphere::new(Self::RADIUS)
            .mesh()
            .uv(64, 32)
            .with_inverted_winding()
            .expect("indexed sphere triangles");
        commands.spawn((
            // No scene geometry may survive a world switch.
            DespawnOnExit(crate::AppState::Session),
            Mesh3d(meshes.add(sphere)),
            MeshMaterial3d(materials.add(Self {
                atmosphere: atmosphere.0.clone(),
            })),
        ));
    }

    /// Use the fog decision directly so the shader needs no camera falloff conversion.
    pub(super) fn update(
        In((horizon, range)): In<(Vec3, FogRange)>,
        // A separate overlay view must not shift the atmospheric dome.
        camera: Single<'_, '_, &Transform, With<WorldCamera>>,
        mut dome: Single<
            '_,
            '_,
            &mut Transform,
            (With<MeshMaterial3d<Self>>, Without<WorldCamera>),
        >,
        (atmosphere, mut buffers): (
            Res<'_, Atmosphere>,
            ResMut<'_, Assets<ShaderBuffer>>,
        ),
        view: SkyView<'_>,
        sun: Res<'_, Celestial>,
    ) {
        // Use the same eye and sky sample as the camera's fog calculation.
        let SkyView { eye, sky, .. } = view;
        dome.translation = camera.translation;
        // Flatten both gradient endpoints and suppress twilight through the water surface.
        let (zenith, glow) = if eye.underwater {
            (horizon, Vec4::ZERO)
        } else {
            // The glow extends beyond daylight saturation. Snap its own angle to 1/16 degree.
            let angle = (sky.sun.elevation.to_degrees() * 16.).round() / 16.;
            let glow = SunriseGlow::at(angle);
            (sky.colors.sky, glow.color.extend(glow.alpha))
        };
        let azimuth = if glow.w > 0. {
            (sun.direction.xz().normalize_or_zero() * 256.).round() / 256.
        } else {
            Vec2::ZERO
        };
        let next = AtmosphereData::builder()
            .sky(zenith.extend(0.))
            .horizon(horizon.extend(0.))
            .glow(glow)
            .direction_range(Vec4::new(
                azimuth.x,
                azimuth.y,
                range.start,
                range.end,
            ))
            .build();
        let handle = &atmosphere.0;
        let current = buffers.get(handle).expect("installed atmosphere");
        if current.cast_slice::<AtmosphereData>() != Some(&[next]) {
            // Only notify the renderer when a color bucket or the continuous range changes.
            buffers
                .get_mut(handle)
                .expect("installed atmosphere")
                .cast_slice_mut::<AtmosphereData>()
                .expect("CPU atmosphere")
                .copy_from_slice(&[next]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        sky::{SkyLayer, SkyState},
        tests::Harness,
    };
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
        fn dome(&mut self) -> AtmosphereData {
            let world = self.0.world_mut();
            let handle = world
                .query::<&MeshMaterial3d<SkyMaterial>>()
                .single(world)
                .unwrap();
            let material = world
                .resource::<Assets<SkyMaterial>>()
                .get(&handle.0)
                .unwrap();
            assert_eq!(material.atmosphere, world.resource::<Atmosphere>().0);
            let [data] = world
                .resource::<Assets<ShaderBuffer>>()
                .get(&material.atmosphere)
                .unwrap()
                .cast_slice::<AtmosphereData>()
                .unwrap()
                .try_into()
                .unwrap();
            data
        }
    }

    /// Avoid uploading changes of the adaptation that are smaller than one step.
    #[test]
    fn underwater_dome_changes_only_at_bucket_boundaries() {
        let mut view = Harness::view();
        view.frame(1.8, 0);
        let changed = |world: &World| {
            world.resource_ref::<Assets<ShaderBuffer>>().last_changed()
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

    /// A changing range must update the shared rows without touching either material store.
    #[test]
    fn fog_range_updates_only_the_shared_buffer() {
        use crate::{
            ClientContent, TerrainMaterial, atlas::Atlas, render::Terrain,
        };

        let mut view = Harness::view();
        view.frame(2., 0);
        // Install the real terrain passes alongside the fixture's fixed sun.
        let atlas = Atlas::from(&view.0.world().resource::<ClientContent>().0)
            .pack()
            .unwrap();
        view.0.init_resource::<Assets<TerrainMaterial>>();
        Terrain::install(&mut view.0, atlas);
        let changes = |world: &World| {
            (
                world.resource_ref::<Assets<SkyMaterial>>().last_changed(),
                world
                    .resource_ref::<Assets<TerrainMaterial>>()
                    .last_changed(),
            )
        };
        let initial = changes(view.0.world());
        for (height, seconds, range) in [
            (2., 0, Vec2::new(172.8, 192.)),
            (1.8, 0, Vec2::new(-8., 20.)),
            (1.8, 5, Vec2::new(-8., 41.65625)),
            (1.8, 25, Vec2::new(-8., 56.)),
            (2., 0, Vec2::new(172.8, 192.)),
        ] {
            view.frame(height, seconds);
            assert!(view.dome().direction_range.zw().abs_diff_eq(range, 1e-5));
            assert_eq!(changes(view.0.world()), initial);
        }
    }

    /// Check the uploaded horizon row against both other background paths.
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
                // Verify both endpoints and the sunward direction in the actual GPU layout.
                let dome = view.dome();
                assert_eq!(
                    dome.sky.truncate(),
                    view.0.world().resource::<SkyState>().colors.sky
                );
                assert_eq!(
                    fog.color.to_srgba().to_vec3(),
                    dome.horizon.truncate()
                );
                assert_eq!(dome.glow.w, SunriseGlow::at(degrees).alpha);
                assert_eq!(
                    dome.direction_range.xy() != Vec2::ZERO,
                    dome.glow.w > 0.
                );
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
            assert_eq!(dome.horizon.truncate(), fog.color.to_srgba().to_vec3());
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
