//! Local precipitation shares the terrain mirror and floating render origin.

use bevy::{
    asset::RenderAssetUsages, camera::visibility::NoFrustumCulling,
    ecs::system::SystemParam, math::DVec3, mesh::VertexAttributeValues,
    platform::collections::HashMap, prelude::*,
    render::render_resource::PrimitiveTopology,
};

use voxelith_core::{
    BlockId, BlockPos, BlockRegistry, CHUNK_LAYERS, CHUNK_SIZE, COLUMN_CELLS,
    ChunkPos, ChunkStorage, LocalIndex,
};

use crate::{
    ClientSet, ClientState,
    chunks::ClientChunks,
    climate::{LocalWeather, WeatherSample},
    render::RenderOrigin,
    sky::Lightmap,
    view::{CameraView, WorldCamera},
};

pub struct WeatherPlugin;

impl Plugin for WeatherPlugin {
    /// Sample the same frame's clock, terrain and origin as the camera.
    fn build(&self, app: &mut App) {
        // ChunkPlugin maintains the roof cache even without precipitation visuals.
        app.add_systems(OnEnter(ClientState::Playing), Precipitation::spawn)
            .add_systems(
                Update,
                Precipitation::update
                    .in_set(ClientSet::Present)
                    .after(WorldCamera::follow),
            );
    }
}

/// A missing grid means at least one layer could still hide a roof.
#[derive(Resource, Default)]
pub struct RainHeightmap {
    columns: HashMap<IVec2, Box<[i32; COLUMN_CELLS]>>,
}

impl RainHeightmap {
    /// Find the highest roof in one layer below the exclusive local ceiling.
    fn layer_top(
        blocks: &BlockRegistry,
        storage: &ChunkStorage,
        cell: usize,
        ceiling: u8,
    ) -> Option<u8> {
        match storage {
            ChunkStorage::Uniform(id) => {
                ceiling.checked_sub(1).filter(|_| blocks.stops_rain(*id))
            },
            _ => (0..ceiling).rev().find(|&y| {
                blocks.stops_rain(storage.get(LocalIndex::from_column(cell, y)))
            }),
        }
    }

    /// Borrow each layer once per snapshot and reuse the existing grid on replacement.
    pub fn refresh(
        &mut self,
        column: IVec2,
        chunks: &ClientChunks,
        blocks: &BlockRegistry,
    ) {
        // A fixed stack of references avoids allocating a scratch vector per scan.
        let mut layers = ChunkPos::column_layers(column);
        let stack: [_; CHUNK_LAYERS as usize] = std::array::from_fn(|_| {
            Some(&chunks.0.get(&layers.next()?)?.storage)
        });
        if stack.iter().any(Option::is_none) {
            return;
        }
        let grid = self
            .columns
            .entry(column)
            .or_insert_with(|| Box::new([-1; COLUMN_CELLS]));
        for (cell, height) in grid.iter_mut().enumerate() {
            *height = stack
                .iter()
                .enumerate()
                .rev()
                .find_map(|(layer, storage)| {
                    let y = Self::layer_top(
                        blocks,
                        storage.as_ref()?,
                        cell,
                        CHUNK_SIZE as u8,
                    )?;
                    Some(layer as i32 * CHUNK_SIZE + i32::from(y))
                })
                .unwrap_or(-1);
        }
    }

    /// Update every changed roof against one borrowed grid for the layer.
    pub fn edit_layer(
        &mut self,
        chunk: ChunkPos,
        changes: impl IntoIterator<Item = (LocalIndex, BlockId)>,
        chunks: &ClientChunks,
        blocks: &BlockRegistry,
    ) {
        // Reuse the batch's local coordinates instead of unpacking a world position.
        let Some(grid) = self.columns.get_mut(&chunk.0.xz()) else {
            return;
        };
        for (index, block) in changes {
            let cell = index.column();
            let mut ceiling = index.xyz().1;
            let height = chunk.0.y * CHUNK_SIZE + i32::from(ceiling);
            let top = grid.get_mut(cell).expect("horizontal cell");
            if height < *top {
                continue;
            }
            if blocks.stops_rain(block) {
                *top = height;
            } else if height == *top {
                // The grid guarantees a complete column. Stop looking up layers at the first roof.
                *top = (0..=chunk.0.y)
                    .rev()
                    .find_map(|layer| {
                        let layer_pos = ChunkPos(chunk.0.with_y(layer));
                        let storage = &chunks.0.get(&layer_pos)?.storage;
                        let y = Self::layer_top(blocks, storage, cell, ceiling);
                        ceiling = CHUNK_SIZE as u8;
                        y.map(|y| layer * CHUNK_SIZE + i32::from(y))
                    })
                    .unwrap_or(-1);
            }
        }
    }

    /// Drop the grid of a column that leaves the mirror.
    pub fn unload(&mut self, column: IVec2) {
        self.columns.remove(&column);
    }

    /// Resolve signed world coordinates using the same floor division as chunk storage.
    pub fn height(&self, x: i32, z: i32) -> Option<i32> {
        let pos = BlockPos(IVec3::new(x, 0, z));
        self.columns
            .get(&pos.chunk().0.xz())?
            .get(pos.local().column())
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
#[derive(SystemParam)]
struct WeatherView<'w, 's> {
    // Anchor the field to the interpolated camera after collision.
    camera: Single<'w, 's, &'static CameraView>,
    origin: Res<'w, RenderOrigin>,
    heights: Res<'w, RainHeightmap>,
    lightmap: Res<'w, Lightmap>,
}

/// What falls from the sky. The climate decides which.
#[derive(Default, Debug, PartialEq, Eq, Clone, Copy)]
enum Form {
    #[default]
    Rain,
    Snow,
}

impl From<WeatherSample> for Form {
    /// Convert the shared phase decision to the particle type used for rendering.
    fn from(sample: WeatherSample) -> Self {
        if sample.is_snow() {
            Self::Snow
        } else {
            Self::Rain
        }
    }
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

    /// Tint both forms with the display-space level-15 light, preserving opacity.
    fn color(self, light: Vec3) -> Color {
        match self {
            Self::Rain => {
                Color::srgba(0.72 * light.x, 0.86 * light.y, light.z, 0.48)
            },
            Self::Snow => Color::srgba(light.x, light.y, light.z, 0.90),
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
                base_color: Form::Rain.color(Vec3::ONE),
                ..default()
            })),
            Visibility::Hidden,
            NoFrustumCulling,
            // Keep this root scoped to its world, including the saving screen.
            DespawnOnExit(crate::AppState::Session),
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
        weather: Res<'_, LocalWeather>,
        view: WeatherView<'_, '_>,
        time: Res<'_, Time>,
        mut meshes: ResMut<'_, Assets<Mesh>>,
        mut materials: ResMut<'_, Assets<StandardMaterial>>,
    ) {
        let (mut field, mesh, material, mut visibility) = field.into_inner();
        let local = weather.0;
        let intensity = local.map_or(0., |weather| weather.precipitation);
        if let Some(weather) = local {
            // Derive particle form from the shared weather sample.
            field.form = weather.into();
        }
        // Sample sky alone so fire flicker never colors precipitation.
        let color = field.form.color(view.lightmap.open_sky());
        let mut material =
            materials.get_mut(&material.0).expect("weather material");
        if material.base_color != color {
            material.base_color = color;
        }
        let eye = view.camera.eye();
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
    use crate::tests::Harness;
    use voxelith_climate::{ClimateClock, Latitude};
    use voxelith_protocol::{ColumnUnload, TerrainEvent};

    impl RainHeightmap {
        /// Load the shipped blocks, which decide what stops the rain.
        fn blocks() -> BlockRegistry {
            let root = std::path::Path::new(BlockRegistry::BUNDLED_CONTENT);
            voxelith_core::Content::load(root).unwrap().blocks
        }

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

    /// Both particle and HUD labels must use the strict climate threshold.
    #[test]
    fn snow_only_below_threshold() {
        let mut local = WeatherSample {
            latitude: Latitude::at(0),
            temperature: ClimateClock::SNOW_BELOW,
            precipitation: 1.,
        };
        assert_eq!(Form::from(local), Form::Rain);
        local.temperature = ClimateClock::SNOW_BELOW.next_down();
        assert_eq!(Form::from(local), Form::Snow);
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
        let night = Lightmap(Lightmap::sample(0., 1., 0.)).open_sky();
        for form in [Form::Snow, Form::Rain] {
            let day = form.color(Vec3::ONE).to_srgba();
            let dark = form.color(night).to_srgba();
            assert_eq!(
                dark,
                Srgba::new(
                    day.red * night.x,
                    day.green * night.y,
                    day.blue * night.z,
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

    /// Fast edits need no chunk stack. Only a removed roof reads the mirror.
    #[test]
    fn heightmap_edit_fast_paths() {
        let mut map = RainHeightmap::flat();
        let mut chunks = ClientChunks::default();
        let blocks = RainHeightmap::blocks();
        let rock = blocks.id("base:granite").unwrap();
        let water = blocks.id("base:water-fresh").unwrap();
        let pos = |y| BlockPos(IVec3::Y * y);
        // A missing stack makes any accidental full scan observable on insertion.
        for (y, block, expected) in [
            (9, rock, 10),
            (10, rock, 10),
            (35, rock, 35),
            (40, water, 40),
            (20, BlockId::AIR, 40),
        ] {
            // Supply the chunk and local index just like the terrain mirror.
            let change = [(pos(y).local(), block)];
            map.edit_layer(pos(y).chunk(), change, &chunks, &blocks);
            assert_eq!(map.height(0, 0), Some(expected));
        }
        for pos in ChunkPos::column_layers(IVec2::ZERO) {
            chunks
                .0
                .insert(pos, ChunkStorage::Uniform(BlockId::AIR).into());
        }
        let lower = pos(10);
        let cells = chunks.0.get_mut(&lower.chunk()).unwrap();
        cells.set(lower.local(), rock.into());
        map.edit_layer(
            pos(40).chunk(),
            [(pos(40).local(), BlockId::AIR)],
            &chunks,
            &blocks,
        );
        assert_eq!(map.height(0, 0), Some(10));
        let change = [(lower.local(), BlockId::AIR)];
        map.edit_layer(lower.chunk(), change, &chunks, &blocks);
        assert_eq!(map.height(0, 0), Some(-1));
    }

    /// Glass stops rain on a full column scan and after a live roof edit, but
    /// nothing with gaps does.
    #[test]
    fn glass_roof_stops_rain() {
        let registry = RainHeightmap::blocks();
        let mut chunks = ClientChunks::default();
        for pos in ChunkPos::column_layers(IVec2::ZERO) {
            chunks
                .0
                .insert(pos, ChunkStorage::Uniform(BlockId::AIR).into());
        }
        let roof = BlockPos(IVec3::new(0, 40, 0));
        let glass = registry.id("base:glass").expect("clear glass");
        let cells = chunks.0.get_mut(&roof.chunk()).unwrap();
        cells.set(roof.local(), glass.into());
        let mut map = RainHeightmap::default();
        map.refresh(IVec2::ZERO, &chunks, &registry);
        assert_eq!(map.height(0, 0), Some(40));
        assert_eq!(map.height(1, 0), Some(-1));

        let next = BlockPos(roof.0 + IVec3::X);
        let tinted = registry.id("base:glass-blue").expect("blue glass");
        let cells = chunks.0.get_mut(&next.chunk()).unwrap();
        cells.set(next.local(), tinted.into());
        let change = [(next.local(), tinted)];
        map.edit_layer(next.chunk(), change, &chunks, &registry);
        assert_eq!(map.height(1, 0), Some(40));

        // The curtain ends where a fire below would get wet, so it passes a plant, a
        // fence and an open door.
        let above = BlockPos(next.0 + IVec3::Y);
        for (code, height) in [
            ("base:grass-short", 40),
            ("base:fence-planks-nesw", 40),
            ("base:door-open", 40),
            ("base:door", 41),
        ] {
            let block = registry.id(code).expect(code);
            let cells = chunks.0.get_mut(&above.chunk()).unwrap();
            cells.set(above.local(), block.into());
            let change = [(above.local(), block)];
            map.edit_layer(above.chunk(), change, &chunks, &registry);
            assert_eq!(map.height(1, 0), Some(height), "{code}");
            map.refresh(IVec2::ZERO, &chunks, &registry);
            assert_eq!(map.height(1, 0), Some(height), "{code}");
        }
    }

    /// A roof edit changes one cell, while replacement and unload affect only its grid.
    #[test]
    fn heightmap_invalidated_only_for_edited_column() {
        let Harness(mut app, _peer) = Harness::new();
        for column in [IVec2::NEG_X, IVec2::ZERO] {
            for pos in ChunkPos::column_layers(column) {
                let block = match pos.0.y {
                    0 => BlockId(1),
                    1 => BlockId(2),
                    _ => BlockId::AIR,
                };
                app.world_mut().write_message(Harness::layer(
                    pos,
                    ChunkStorage::Uniform(block),
                ));
            }
        }
        app.update();
        let pos = voxelith_core::BlockPos(IVec3::new(-1, 90, 0));
        let roofs = |app: &App| {
            [-2, -1, 0]
                .map(|x| app.world().resource::<RainHeightmap>().height(x, 0))
        };
        assert_eq!(roofs(&app), [Some(63); 3]);
        // Bypass notifications for the two controls. An accidental broader
        // rescan would pick up these hidden changes and report 90 instead of 63.
        for x in [-2, 0] {
            let control = voxelith_core::BlockPos(pos.0.with_x(x));
            let mut chunks = app.world_mut().resource_mut::<ClientChunks>();
            let cells = chunks.0.get_mut(&control.chunk()).unwrap();
            cells.set(control.local(), BlockId(1).into());
        }
        app.world_mut()
            .write_message(Harness::edit(pos, BlockId(2)));
        app.update();
        assert_eq!(roofs(&app), [Some(63), Some(90), Some(63)]);
        app.world_mut()
            .write_message(Harness::edit(pos, BlockId::AIR));
        app.update();
        assert_eq!(roofs(&app), [Some(63); 3]);
        app.world_mut().write_message(Harness::layer(
            pos.chunk(),
            ChunkStorage::Uniform(BlockId(1)),
        ));
        app.update();
        assert_eq!(roofs(&app), [Some(95), Some(95), Some(63)]);
        app.world_mut()
            .write_message(TerrainEvent::Unload(ColumnUnload(
                pos.chunk().0.xz(),
            )));
        app.update();
        assert_eq!(roofs(&app), [None, None, Some(63)]);
    }
}
