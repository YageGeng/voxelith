//! Stream a single camera-local cloud patch while its world-space pattern drifts.

use std::sync::Arc;

use bevy::{
    asset::{AssetPath, RenderAssetUsages, embedded_path},
    ecs::system::SystemParam,
    math::{DVec2, DVec3},
    mesh::Indices,
    prelude::*,
    render::render_resource::{AsBindGroup, PrimitiveTopology},
    shader::ShaderRef,
    tasks::{AsyncComputeTaskPool, Task, futures::check_ready},
};
use typed_builder::TypedBuilder;
use voxelith_climate::{ClimateClock, GameTime};
use voxelith_mesh::clouds::{CloudDensity, CloudMesher, RainGrid};

use crate::{
    ClientSet, ClientState,
    boot::Environment,
    climate::{ClientClimate, ClientClock},
    render::{RenderOrigin, Terrain},
    sky::{SkyLayer, SkyState},
    view::{CameraView, WorldCamera},
    wind::LocalWind,
};

pub(super) struct CloudPlugin;

impl Plugin for CloudPlugin {
    /// Share the sky's presentation phase so the clock, weather and origin agree.
    fn build(&self, app: &mut App) {
        app.add_systems(OnEnter(ClientState::Playing), CloudLayer::spawn)
            .add_systems(
                Update,
                CloudLayer::update
                    .in_set(ClientSet::Present)
                    .after(WorldCamera::follow),
            );
    }
}

#[derive(Asset, AsBindGroup, TypePath, Clone, PartialEq)]
// The camera-relative fade stays live while the patch drifts.
pub(super) struct CloudMaterial {
    #[uniform(0)]
    tint: Vec4,
}

impl Material for CloudMaterial {
    /// Use the standard back-face culling and bypass terrain lighting and fog.
    fn fragment_shader() -> ShaderRef {
        AssetPath::from_path_buf(embedded_path!("clouds.wesl"))
            .with_source("embedded")
            .into()
    }

    /// Blend the cloud opacity and the outer ring over the sky.
    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Blend
    }

    /// Flames and smoke rise in front of the clouds.
    fn depth_bias(&self) -> f32 {
        Terrain::BACKDROP_SORT_BIAS
    }
}

impl From<&SkyState> for CloudMaterial {
    /// Only the weather tint varies at runtime. Fade distances are shader constants.
    fn from(sky: &SkyState) -> Self {
        Self {
            tint: sky.colors.clouds.extend(0.8),
        }
    }
}

/// Record the inputs of the displayed mesh independently of the next job.
#[derive(Clone, Copy)]
struct Patch {
    center: DVec2,
    drift: Vec2,
    time: GameTime,
}

impl Patch {
    const HEIGHT_ABOVE_SEA: f64 = 129.33;

    /// Choose the shortest signed displacement across the periodic texture seam.
    fn shift(&self, drift: Vec2) -> Vec2 {
        let way = drift - self.drift;
        way - (way / CloudMesher::PERIOD).round() * CloudMesher::PERIOD
    }

    /// Tell whether the wind has moved on so far that the old mesh would leave the sky, as
    /// after a night in bed.
    fn is_lost(&self, drift: Vec2) -> bool {
        self.shift(drift).length() > 2. * CloudMesher::MARGIN
    }

    /// Rebuild when either motion consumes the extra ring or weather ages an hour.
    fn needs_rebuild(&self, next: Self) -> bool {
        let limit = f64::from(CloudMesher::MARGIN);
        let camera = next.center - self.center;
        let shift = self.shift(next.drift).as_dvec2();
        camera.length() >= limit || shift.length() >= limit
            // Opposing motions can exhaust the same margin together.
            || (camera - shift).length() >= limit
            || (self.time.total_hours - next.time.total_hours).abs() >= 1.
    }

    /// Move the old mesh continuously even if the phase wrapped while its successor builds.
    fn position(&self, origin: DVec2, drift: Vec2) -> DVec3 {
        let at = origin + self.shift(drift).as_dvec2();
        DVec3::new(
            at.x,
            f64::from(voxelith_core::SEA_LEVEL) + Self::HEIGHT_ABOVE_SEA,
            at.y,
        )
    }

    /// Snapshot only sparse annual means; evaluate the noise and build buffers off-thread.
    fn rebuild(
        self,
        climate: &ClientClimate,
        density: Arc<CloudDensity>,
    ) -> Task<(Self, DVec2, Mesh)> {
        // Remove whole texture periods before narrowing, even near the world border.
        let period = f64::from(CloudMesher::PERIOD);
        let anchor = (self.center / period).round() * period;
        let center = (self.center - anchor).as_vec2();
        let base = anchor.as_ivec2();
        // Beyond streamed terrain, extend the local mean but evaluate noise at each site.
        let local = climate
            .annual_rainfall(self.center.floor().as_ivec2())
            .unwrap_or(ClimateClock::NEUTRAL_RAINFALL as f32);
        let mut rain = RainGrid::sample(center, |p| {
            climate.annual_rainfall(base + p).unwrap_or(local)
        });
        let clock = Arc::clone(&climate.fields);
        AsyncComputeTaskPool::get().spawn(async move {
            let instant = clock.instant(&self.time);
            rain.update(|p, mean| {
                let world = base + p;
                instant.precipitation(world.x, world.y, mean)
            });
            let mesher = CloudMesher::builder()
                .density(&density)
                .rain(&rain)
                .center(center)
                .drift(self.drift)
                .build();
            let data = mesher.mesh();
            let mesh = Mesh::new(
                PrimitiveTopology::TriangleList,
                RenderAssetUsages::RENDER_WORLD,
            )
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, data.positions)
            .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, data.colors)
            .with_inserted_indices(Indices::U32(data.indices));
            (self, anchor + mesher.origin().as_dvec2(), mesh)
        })
    }
}

#[derive(SystemParam)]
struct CloudView<'w, 's> {
    // Anchor the field to the interpolated camera after collision.
    camera: Single<'w, 's, &'static CameraView>,
    origin: Res<'w, RenderOrigin>,
    sky: Res<'w, SkyState>,
    climate: Res<'w, ClientClimate>,
    clock: Res<'w, ClientClock>,
    wind: Res<'w, LocalWind>,
    real: Res<'w, Time<Real>>,
}

#[derive(Component, TypedBuilder)]
struct CloudLayer {
    density: Arc<CloudDensity>,
    #[builder(default)]
    shown: Option<(Patch, DVec2)>,
    #[builder(default)]
    task: Option<Task<(Patch, DVec2, Mesh)>>,
    #[builder(default)]
    next_build: f64,
}

impl CloudLayer {
    const REBUILD_INTERVAL_SECS: f64 = 1.;

    /// Share the validated density map with the asynchronous mesh workers.
    fn spawn(
        mut commands: Commands<'_, '_>,
        meshes: Res<'_, Assets<Mesh>>,
        environment: Res<'_, Environment>,
        sky: Res<'_, SkyState>,
        mut materials: ResMut<'_, Assets<CloudMaterial>>,
    ) {
        commands.spawn((
            // No scene geometry may survive a world switch.
            DespawnOnExit(crate::AppState::Session),
            Self::builder()
                .density(Arc::clone(&environment.clouds))
                .build(),
            SkyLayer,
            // Retain the same asset identity across asynchronous patch replacements.
            Mesh3d(meshes.reserve_handle()),
            MeshMaterial3d(materials.add(CloudMaterial::from(&*sky))),
        ));
    }

    /// Publish finished work atomically and keep drift and tint live between rebuilds.
    fn update(
        view: CloudView<'_, '_>,
        layer: Single<
            '_,
            '_,
            (
                &mut Self,
                &mut Transform,
                &Mesh3d,
                &MeshMaterial3d<CloudMaterial>,
            ),
        >,
        mut meshes: ResMut<'_, Assets<Mesh>>,
        mut materials: ResMut<'_, Assets<CloudMaterial>>,
    ) {
        let (mut layer, mut transform, mesh, material) = layer.into_inner();
        let tint = CloudMaterial::from(&*view.sky);
        let mut current = materials
            .get_mut(&material.0)
            .expect("installed cloud material");
        if *current != tint {
            *current = tint;
        }
        if let Some((patch, origin, data)) =
            layer.task.as_mut().and_then(check_ready)
        {
            meshes.insert(mesh.0.id(), data).expect("live cloud handle");
            layer.shown = Some((patch, origin));
            layer.task = None;
        }
        let time = view.clock.now();
        let next = Patch {
            center: view.camera.eye().xz(),
            drift: CloudMesher::offset(view.wind.0.travelled),
            time,
        };
        let lost = layer
            .shown
            .is_some_and(|(patch, _)| patch.is_lost(next.drift));
        // Keep the old clouds in place until the new ones are ready.
        if let Some((patch, origin)) = layer.shown.filter(|_| !lost) {
            transform.translation =
                view.origin.relative(patch.position(origin, next.drift));
        }
        let now = view.real.elapsed_secs_f64();
        if layer.task.is_none()
            && (lost || now >= layer.next_build)
            && layer
                .shown
                .is_none_or(|(patch, _)| patch.needs_rebuild(next))
        {
            layer.task =
                Some(next.rebuild(&view.climate, Arc::clone(&layer.density)));
            layer.next_build = now + Self::REBUILD_INTERVAL_SECS;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rebuild after crossing the patch margin without replacing the entity's mesh handle.
    #[test]
    fn rebuild_keeps_cloud_mesh_handle() {
        use crate::{Motion, tests::Harness};
        use std::time::{Duration, Instant};

        let mut view = Harness::view();
        view.0
            .init_resource::<RenderOrigin>()
            .init_resource::<LocalWind>()
            .init_resource::<Assets<CloudMaterial>>()
            // MinimalPlugins already provides the worker pool.
            .add_plugins(CloudPlugin);
        let mut original = None;
        for x in [0., f64::from(CloudMesher::MARGIN)] {
            view.0.world_mut().resource_mut::<Motion>().pose.position.x = x;
            // Advance past the cooldown, then poll at fixed time until the new patch is visible.
            view.frame(2., 1);
            let start = Instant::now();
            loop {
                let world = view.0.world_mut();
                let (layer, mesh) = world
                    .query::<(&CloudLayer, &Mesh3d)>()
                    .single(world)
                    .unwrap();
                assert_eq!(*original.get_or_insert(mesh.0.id()), mesh.0.id());
                if let Some((patch, _)) = layer.shown
                    && (patch.center.x - x).abs() < f64::EPSILON
                {
                    assert!(
                        world.resource::<Assets<Mesh>>().contains(mesh.0.id())
                    );
                    break;
                }
                assert!(start.elapsed() < Duration::from_secs(5));
                std::thread::yield_now();
                view.frame(2., 0);
            }
        }
    }

    /// The middle of a cloud patch can be near, but flames still belong in front.
    #[test]
    fn clouds_are_painted_before_flames() {
        let clouds = CloudMaterial::from(&SkyState::default());
        let bias = clouds.depth_bias();
        assert!((bias - Terrain::BACKDROP_SORT_BIAS).abs() < f32::EPSILON);
    }

    /// Measure cumulative motion from the last build, including a wrapped drift.
    #[test]
    fn cloud_rebuild_only_after_half_fade() {
        let patch = Patch {
            center: DVec2::ZERO,
            drift: Vec2::new(5., CloudMesher::PERIOD - 8.),
            time: GameTime { total_hours: 0. },
        };
        for (distance, expected) in [(12., false), (63.9, false), (64., true)] {
            assert_eq!(
                patch.needs_rebuild(Patch {
                    center: DVec2::Y * distance,
                    ..patch
                }),
                expected
            );
            assert_eq!(
                patch.needs_rebuild(Patch {
                    drift: Vec2::new(5., distance as f32 - 8.),
                    ..patch
                }),
                expected
            );
        }
        // A late rebuild still finds its clouds near by, but not after a whole night.
        assert!(!patch.is_lost(patch.drift + Vec2::X * 100.));
        assert!(patch.is_lost(patch.drift + 800.));
        assert!(patch.needs_rebuild(Patch {
            time: GameTime { total_hours: 1. },
            ..patch
        }));
    }
}
