//! Local precipitation shares the terrain mirror and floating render origin.

use bevy::{
    asset::RenderAssetUsages, camera::visibility::NoFrustumCulling,
    ecs::system::SystemParam, math::DVec3, mesh::VertexAttributeValues,
    platform::collections::HashMap, prelude::*,
    render::render_resource::PrimitiveTopology,
};

use voxelith_core::{
    BlockId, BlockPos, BlockRegistry, CHUNK_SIZE, COLUMN_CELLS, ChunkPos,
    ChunkStorage, LocalIndex,
};

use crate::{
    boot::ClientState,
    chunks::ClientChunks,
    climate::{ClientSet, ClimateQuery, Form, SkyState},
    player::Motion,
    render::RenderOrigin,
};

pub struct WeatherPlugin;

impl Plugin for WeatherPlugin {
    /// Sample the same frame's clock, terrain and origin as the camera.
    fn build(&self, app: &mut App) {
        app.init_resource::<RainHeightmap>()
            .add_systems(OnEnter(ClientState::Playing), Precipitation::spawn)
            .add_systems(
                Update,
                Precipitation::update
                    .in_set(ClientSet::Present)
                    .run_if(in_state(ClientState::Playing)),
            );
    }
}

/// A missing grid means at least one layer could still hide a roof.
#[derive(Resource, Default)]
pub struct RainHeightmap {
    columns: HashMap<IVec2, Box<[i32; COLUMN_CELLS]>>,
}

/// Borrow the vertical stack once for a snapshot or an individual edit.
struct RoofScan<'a> {
    layers: Vec<&'a ChunkStorage>,
    registry: &'a BlockRegistry,
}

impl<'a> RoofScan<'a> {
    /// Require a complete stack before publishing heights, even during streaming.
    fn new(
        column: IVec2,
        chunks: &'a ClientChunks,
        registry: &'a BlockRegistry,
    ) -> Option<Self> {
        let layers = ChunkPos::column_layers(column)
            .map(|pos| chunks.0.get(&pos).map(AsRef::as_ref))
            .collect::<Option<Vec<_>>>()?;
        Some(Self { layers, registry })
    }

    /// Skip uniform air and liquid layers and stop at the first roof, including leaves.
    fn top(&self, cell: LocalIndex) -> i32 {
        let (x, _, z) = cell.xyz();
        let blocks = |id| {
            id != BlockId::AIR
                && self.registry.def(id).is_some_and(|def| !def.fluid)
        };
        for (layer, storage) in self.layers.iter().enumerate().rev() {
            let local = match storage {
                ChunkStorage::Uniform(id) => {
                    blocks(*id).then_some(CHUNK_SIZE as u8 - 1)
                },
                ChunkStorage::Paletted { .. } => (0..CHUNK_SIZE as u8)
                    .rev()
                    .find(|&y| blocks(storage.get(LocalIndex::new(x, y, z)))),
            };
            if let Some(y) = local {
                return layer as i32 * CHUNK_SIZE + i32::from(y);
            }
        }
        // An empty but known column permits rain down to the world floor.
        -1
    }
}

impl RainHeightmap {
    /// Replace just the grid whose snapshots changed.
    pub fn refresh(
        &mut self,
        column: IVec2,
        chunks: &ClientChunks,
        registry: &BlockRegistry,
    ) {
        if let Some(scan) = RoofScan::new(column, chunks, registry) {
            let grid = std::array::from_fn(|i| scan.top(LocalIndex(i as u16)));
            self.columns.insert(column, Box::new(grid));
        }
    }

    /// Recompute one vertical ray so removing the top block reveals the next roof.
    pub fn edit(
        &mut self,
        pos: BlockPos,
        chunks: &ClientChunks,
        registry: &BlockRegistry,
    ) {
        let column = pos.chunk().0.xz();
        if let Some(grid) = self.columns.get_mut(&column)
            && let Some(scan) = RoofScan::new(column, chunks, registry)
        {
            let cell = BlockPos(pos.0.with_y(0)).local();
            *grid.get_mut(usize::from(cell.0)).expect("horizontal cell") =
                scan.top(cell);
        }
    }

    /// Drop the grid as soon as any of its layers leaves the mirror.
    pub fn unload(&mut self, column: IVec2) {
        self.columns.remove(&column);
    }

    /// Resolve signed world coordinates using the same floor division as chunk storage.
    pub fn height(&self, x: i32, z: i32) -> Option<i32> {
        let pos = BlockPos(IVec3::new(x, 0, z));
        self.columns
            .get(&pos.chunk().0.xz())?
            .get(usize::from(pos.local().0))
            .copied()
    }
}

/// World-space particles survive origin shifts without losing sub-block motion.
#[derive(Component, Default)]
pub struct Precipitation {
    particles: Vec<DVec3>,
    form: Form,
    rng: fastrand::Rng,
}

/// The one precipitation entity owns both asset handles for the session.
type WeatherMesh<'w, 's> = Single<
    'w,
    's,
    (
        &'static mut Precipitation,
        &'static Mesh3d,
        &'static MeshMaterial3d<StandardMaterial>,
        &'static mut Visibility,
    ),
>;

/// Frame inputs used to simulate particles and place them relative to the camera.
#[derive(SystemParam, typed_builder::TypedBuilder)]
struct WeatherView<'w> {
    motion: Res<'w, Motion>,
    origin: Res<'w, RenderOrigin>,
    heights: Res<'w, RainHeightmap>,
    sky: Res<'w, SkyState>,
}

impl Form {
    /// Vertical speed in blocks per second.
    fn speed(self) -> f64 {
        match self {
            Self::Rain => 12.,
            Self::Snow => 1.5,
        }
    }

    /// Width and height in world blocks for one upright quad.
    fn size(self) -> (f32, f32) {
        match self {
            Self::Rain => (1. / 16., 0.8),
            Self::Snow => (0.12, 0.12),
        }
    }

    /// Match terrain's sRGB brightness without reducing particle opacity.
    fn color(self, brightness: f32) -> Color {
        match self {
            Self::Rain => Color::srgba(
                0.72 * brightness,
                0.86 * brightness,
                brightness,
                0.48,
            ),
            Self::Snow => {
                Color::srgba(brightness, brightness, brightness, 0.90)
            },
        }
    }
}

impl Precipitation {
    const MAX_PARTICLES: usize = 600;
    const CEILING_ABOVE_EYE: f64 = 16.;
    const RADIUS: f64 = 24.;

    /// Retain CPU-side positions for updates and avoid stale bounds after rebasing.
    fn spawn(
        mut commands: Commands<'_, '_>,
        meshes: Res<'_, Assets<Mesh>>,
        mut materials: ResMut<'_, Assets<StandardMaterial>>,
    ) {
        commands.spawn((
            Self::default(),
            // Defer allocation until the first shower so no empty mesh reaches the GPU.
            Mesh3d(meshes.reserve_handle()),
            MeshMaterial3d(materials.add(StandardMaterial {
                unlit: true,
                alpha_mode: AlphaMode::Blend,
                base_color: Form::Rain.color(1.),
                ..default()
            })),
            Visibility::Hidden,
            NoFrustumCulling,
            DespawnOnExit(ClientState::Playing),
        ));
    }

    /// Move surviving drops and refill the disk without ever guessing an unknown roof.
    fn advance(
        &mut self,
        map: &RainHeightmap,
        eye: DVec3,
        intensity: f32,
        dt: f64,
    ) {
        let count = usize::try_from(
            (intensity.clamp(0., 1.) * Self::MAX_PARTICLES as f32).round()
                as i32,
        )
        .unwrap_or_default();
        self.particles.truncate(count);
        let ceiling = eye.y + Self::CEILING_ABOVE_EYE;
        let floor = |p: DVec3| {
            let cell = p.floor().as_ivec3();
            map.height(cell.x, cell.z).map(|y| f64::from(y + 1))
        };
        self.particles.retain_mut(|p| {
            if self.form == Form::Snow {
                // Vary the sway phase across flakes without a global wind direction.
                p.x += (p.y + p.z).sin() * 0.28 * dt;
            }
            p.y -= self.form.speed() * dt;
            p.xz().distance_squared(eye.xz()) <= Self::RADIUS.powi(2)
                && p.y <= ceiling
                && floor(*p).is_some_and(|y| p.y >= y)
        });
        // Bound retries at stream edges and underground, where no valid spawn may exist.
        let missing = count - self.particles.len();
        for _ in 0..missing * 4 {
            let angle = self.rng.f64() * std::f64::consts::TAU;
            let radius = Self::RADIUS * self.rng.f64().sqrt();
            let mut p = eye + DVec3::new(angle.cos(), 0., angle.sin()) * radius;
            if let Some(y) = floor(p)
                && y <= ceiling
            {
                p.y = y + self.rng.f64() * (ceiling - y);
                self.particles.push(p);
                if self.particles.len() == count {
                    break;
                }
            }
        }
    }

    /// Write two front-facing triangles per drop with world Y fixed as the vertical axis.
    fn write_mesh(&self, mesh: &mut Mesh, origin: &RenderOrigin, eye: DVec3) {
        let Some(VertexAttributeValues::Float32x3(vertices)) =
            mesh.attribute_mut(Mesh::ATTRIBUTE_POSITION)
        else {
            unreachable!("precipitation positions are float triples");
        };
        vertices.clear();
        vertices.reserve(self.particles.len() * 6);
        let (width, height) = self.form.size();
        for &p in &self.particles {
            let right =
                Vec3::Y.cross((eye - p).as_vec3()).normalize_or(Vec3::X);
            let bottom = origin.relative(p);
            let left = bottom - right * (width * 0.5);
            let right = bottom + right * (width * 0.5);
            let up = Vec3::Y * height;
            vertices.extend(
                [left, right, right + up, left, right + up, left + up]
                    .map(|v| v.to_array()),
            );
        }
    }

    /// Use the HUD's player sample for all nearby particles, including across grid seams.
    fn update(
        field: WeatherMesh<'_, '_>,
        climate: ClimateQuery<'_>,
        view: WeatherView<'_>,
        time: Res<'_, Time>,
        mut meshes: ResMut<'_, Assets<Mesh>>,
        mut materials: ResMut<'_, Assets<StandardMaterial>>,
    ) {
        let (mut field, mesh, material, mut visibility) = field.into_inner();
        let local = climate.at_player();
        let intensity = local.map_or(0., |weather| weather.precipitation);
        if let Some(weather) = local {
            field.form = weather.form();
        }
        // Compare with the installed asset so both phase and brightness changes
        // propagate without marking the material modified on every frame.
        let color = field.form.color(view.sky.brightness);
        if materials
            .get(&material.0)
            .expect("weather material")
            .base_color
            != color
        {
            materials
                .get_mut(&material.0)
                .expect("weather material")
                .base_color = color;
        }
        let eye = view.motion.pose.eye();
        field.advance(&view.heights, eye, intensity, time.delta_secs_f64());
        if field.particles.is_empty() {
            visibility.set_if_neq(Visibility::Hidden);
            return;
        }
        visibility.set_if_neq(Visibility::Visible);
        let mut mesh = meshes
            .get_or_insert_with(&mesh.0, || {
                Mesh::new(
                    PrimitiveTopology::TriangleList,
                    RenderAssetUsages::default(),
                )
                .with_inserted_attribute(
                    Mesh::ATTRIBUTE_POSITION,
                    Vec::<[f32; 3]>::new(),
                )
            })
            .expect("weather mesh");
        field.write_mesh(&mut mesh, &view.origin, eye);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl RainHeightmap {
        /// Cover the full test disk on both sides of the origin.
        fn flat() -> Self {
            let mut map = Self::default();
            for x in -1..=0 {
                for z in -1..=0 {
                    map.columns
                        .insert(IVec2::new(x, z), Box::new([10; COLUMN_CELLS]));
                }
            }
            map
        }
    }

    /// Test rounding, saturation at full rain and clearing after a shower.
    #[test]
    fn particle_count_proportional_to_intensity() {
        let map = RainHeightmap::flat();
        let mut field = Precipitation::default();
        for (intensity, count) in [
            (0.25, Precipitation::MAX_PARTICLES / 4),
            (
                0.5 + 0.75 / Precipitation::MAX_PARTICLES as f32,
                Precipitation::MAX_PARTICLES / 2 + 1,
            ),
            (1., Precipitation::MAX_PARTICLES),
            (0., 0),
        ] {
            field.advance(&map, DVec3::Y * 12., intensity, 0.);
            assert_eq!(field.particles.len(), count);
            assert!(field.particles.iter().all(|p| {
                p.xz().length() <= Precipitation::RADIUS
                    && (11.0..=12. + Precipitation::CEILING_ABOVE_EYE)
                        .contains(&p.y)
            }));
        }
    }

    /// Dimming must affect RGB for both forms while preserving alpha.
    #[test]
    fn weather_material_follows_sky() {
        let night = SkyState::MIN_BRIGHTNESS * (1. - SkyState::RAIN_DIM);
        for form in [Form::Snow, Form::Rain] {
            let day = form.color(1.).to_srgba();
            let dark = form.color(night).to_srgba();
            assert_eq!(
                dark,
                Srgba::new(
                    day.red * night,
                    day.green * night,
                    day.blue * night,
                    day.alpha
                )
            );
        }
    }

    /// A flake drifts across a cell boundary and must recheck its new roof.
    #[test]
    fn snow_drift_checks_destination_column() {
        let mut field = Precipitation {
            form: Form::Snow,
            ..default()
        };
        let mut map = RainHeightmap::flat();
        let start = DVec3::new(-0.01, 20., 0.);
        field.particles.push(start);
        field.advance(
            &map,
            DVec3::Y * 12.,
            1. / Precipitation::MAX_PARTICLES as f32,
            1.,
        );
        let flake = field.particles[0];
        assert!(flake.x > 0. && flake.x < 0.28);
        assert!(
            (flake.y - (start.y - Form::Snow.speed())).abs() < f64::EPSILON
        );
        map.unload(IVec2::ZERO);
        field.particles[0] = start;
        field.advance(
            &map,
            DVec3::Y * 12.,
            1. / Precipitation::MAX_PARTICLES as f32,
            1.,
        );
        assert!(field.particles.iter().all(|p| p.x < 0. || p.z < 0.));
    }

    /// Reuse one position buffer and preserve upright quad dimensions near the border.
    #[test]
    fn billboard_dimensions_survive_rebasing() {
        let origin = RenderOrigin(IVec3::new(29_000_000, 180, -29_000_000));
        let p = origin.0.as_dvec3() + DVec3::new(0.25, 0., -0.5);
        let eye = p + DVec3::new(3., 6., 4.);
        let mut field = Precipitation::default();
        field.particles.push(p);
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, default())
            .with_inserted_attribute(
                Mesh::ATTRIBUTE_POSITION,
                Vec::<[f32; 3]>::new(),
            );
        for form in [Form::Rain, Form::Snow] {
            let (width, height) = form.size();
            field.form = form;
            field.write_mesh(&mut mesh, &origin, eye);
            let Some(VertexAttributeValues::Float32x3(v)) =
                mesh.attribute(Mesh::ATTRIBUTE_POSITION)
            else {
                unreachable!()
            };
            assert_eq!(v.len(), 6);
            let [a, b, c] = [v[0], v[1], v[2]].map(Vec3::from_array);
            assert!(((a + b) * 0.5).abs_diff_eq(origin.relative(p), 1e-6));
            assert!((a.distance(b) - width).abs() < 1e-6);
            assert!((c - b).abs_diff_eq(Vec3::Y * height, 1e-6));
            assert!((b - a).cross(c - b).dot((eye - p).as_vec3()) > 0.);
        }
    }

    /// A falling strip crossing the roof must be replaced above the solid surface.
    #[test]
    fn particles_respawn_below_rain_height() {
        let mut field = Precipitation::default();
        field.particles.extend([DVec3::Y * 11., DVec3::Y * 20.]);
        field.advance(
            &RainHeightmap::flat(),
            DVec3::Y * 12.,
            2. / Precipitation::MAX_PARTICLES as f32,
            0.25,
        );
        assert_eq!(field.particles.len(), 2);
        assert_eq!(
            field.particles.first(),
            Some(&(DVec3::Y * (20. - Form::Rain.speed() * 0.25)))
        );
        assert!(field.particles.iter().all(|p| {
            (11.0..=12. + Precipitation::CEILING_ABOVE_EYE).contains(&p.y)
        }));
    }

    /// Unloading must evict existing drops and prevent new ones over unknown cells.
    #[test]
    fn no_particles_over_unloaded_columns() {
        let mut map = RainHeightmap::flat();
        let mut field = Precipitation::default();
        let eye = DVec3::Y * 12.;
        field.advance(&map, eye, 1., 0.);
        map.unload(IVec2::ZERO);
        field.advance(&map, eye, 1., 0.);
        assert!(!field.particles.is_empty());
        assert!(field.particles.iter().all(|p| p.x < 0. || p.z < 0.));
        field.advance(&RainHeightmap::default(), eye, 1., 0.);
        assert!(field.particles.is_empty());
    }
}
