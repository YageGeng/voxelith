//! Local precipitation shares the terrain mirror and floating render origin.

use bevy::{
    asset::RenderAssetUsages,
    camera::visibility::NoFrustumCulling,
    ecs::system::SystemParam,
    math::{DVec2, DVec3},
    mesh::VertexAttributeValues,
    platform::collections::HashMap,
    prelude::*,
    render::render_resource::PrimitiveTopology,
};

use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockId, BlockPos, BlockRegistry, CHUNK_LAYERS, CHUNK_SIZE, COLUMN_CELLS,
    ChunkPos, ChunkStorage, ColumnPos, LocalIndex,
};

use crate::{
    ClientSet, ClientState,
    chunks::ClientChunks,
    climate::{ClientClock, LocalWeather, WeatherSample},
    render::RenderOrigin,
    sky::Lightmap,
    view::{CameraView, WorldCamera},
    wind::LocalWind,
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
    columns: HashMap<ColumnPos, Box<[i32; COLUMN_CELLS]>>,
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
        column: ColumnPos,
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
        let Some(grid) = self.columns.get_mut(&chunk.column()) else {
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
    pub fn unload(&mut self, column: ColumnPos) {
        self.columns.remove(&column);
    }

    /// Check that a drop passes above the roofs of all columns on its way.
    ///
    /// It is lowest where it leaves a column, so only these places and the end count. An
    /// unknown roof stops it as well.
    fn is_clear(&self, start: DVec3, step: DVec3) -> bool {
        let blocked = |cell: DVec2, y: f64| {
            let cell = cell.as_ivec2();
            let roof = self.height(cell.x, cell.y);
            roof.is_none_or(|roof| y < f64::from(roof + 1))
        };
        // The end may lie right on the border of a column that the loop never enters.
        let end = start + step;
        if blocked(end.xz().floor(), end.y) {
            return false;
        }
        let side = step.xz();
        let sign = side.signum();
        let mut cell = start.xz().floor();
        // The share of the step at which it leaves its column along each axis.
        let mut exit = (cell + sign.max(DVec2::ZERO) - start.xz()) / side;
        loop {
            let share = exit.x.min(exit.y).min(1.);
            if blocked(cell, start.y + step.y * share) {
                return false;
            }
            if share >= 1. {
                return true;
            }
            if exit.x <= exit.y {
                cell.x += sign.x;
                exit.x += side.x.recip().abs();
            } else {
                cell.y += sign.y;
                exit.y += side.y.recip().abs();
            }
        }
    }

    /// Resolve signed world coordinates using the same floor division as chunk storage.
    pub fn height(&self, x: i32, z: i32) -> Option<i32> {
        let pos = BlockPos(IVec3::new(x, 0, z));
        self.columns
            .get(&pos.column())?
            .get(pos.local().column())
            .copied()
    }
}

/// World-space particles survive origin shifts without losing sub-block motion.
#[derive(Component, TypedBuilder)]
#[builder(field_defaults(default))]
struct Precipitation {
    particles: Vec<DVec3>,
    form: Form,
    /// The wind at the eye in blocks per second.
    wind: DVec2,
    rng: fastrand::Rng,
    /// What the mesh shows right now.
    shown: Option<Moment>,
    /// How many random places in a row had no open sky.
    misses: u32,
}

/// Everything besides the roofs that decides where the drops are while the world stands
/// still.
#[derive(Clone, Copy, PartialEq, TypedBuilder)]
struct Moment {
    eye: DVec3,
    origin: IVec3,
    form: Form,
    intensity: f32,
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
    wind: Res<'w, LocalWind>,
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

    /// Tell how readily it follows the wind. Rain drifts more than it should, or nobody
    /// would see it slant.
    fn drift(self) -> f64 {
        match self {
            Self::Rain => 2.,
            Self::Snow => 0.5,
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
    /// Tell where everything goes within a second.
    fn velocity(&self) -> DVec3 {
        let side = self.wind * self.form.drift();
        DVec3::new(side.x, -self.form.speed(), side.y)
    }

    const MAX_PARTICLES: usize = 600;
    const CEILING_ABOVE_EYE: f64 = 16.;
    const RADIUS: f64 = 24.;
    /// So many places in a row without open sky mean that there is hardly any. A gap over a
    /// hundredth of the disk hides from them once in thirteen times.
    const PATIENCE: u32 = 256;
    /// How many places a frame still tries after that.
    const PROBES: usize = 8;

    /// Retain CPU-side positions for updates and avoid stale bounds after rebasing.
    fn spawn(
        mut commands: Commands<'_, '_>,
        meshes: Res<'_, Assets<Mesh>>,
        mut materials: ResMut<'_, Assets<StandardMaterial>>,
    ) {
        commands.spawn((
            Self::builder().build(),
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
        let step = self.velocity() * dt;
        self.particles.retain_mut(|p| {
            let mut step = step;
            if self.form == Form::Snow {
                // Each flake also swings by itself.
                step.x += (p.y + p.z).sin() * 0.28 * dt;
            }
            let clear = map.is_clear(*p, step);
            *p += step;
            clear
                && p.xz().distance_squared(eye.xz()) <= Self::RADIUS.powi(2)
                && p.y <= ceiling
        });
        // Bound retries at stream edges and underground, where no valid spawn may exist.
        let missing = count - self.particles.len();
        let tries = if self.misses < Self::PATIENCE {
            missing * 4
        } else {
            missing.min(Self::PROBES)
        };
        for _ in 0..tries {
            let angle = self.rng.f64() * std::f64::consts::TAU;
            let radius = Self::RADIUS * self.rng.f64().sqrt();
            let mut p = eye + DVec3::new(angle.cos(), 0., angle.sin()) * radius;
            if let Some(y) = floor(p)
                && y <= ceiling
            {
                p.y = y + self.rng.f64() * (ceiling - y);
                self.particles.push(p);
                self.misses = 0;
                if self.particles.len() == count {
                    break;
                }
            } else {
                self.misses = self.misses.saturating_add(1);
                if self.misses == Self::PATIENCE {
                    break;
                }
            }
        }
    }

    /// Write two triangles per drop, which face the eye as far as their long axis allows.
    ///
    /// Drops point where they fall, and flakes stay upright.
    fn write_mesh(&self, mesh: &mut Mesh, origin: &RenderOrigin, eye: DVec3) {
        let Some(VertexAttributeValues::Float32x3(vertices)) =
            mesh.attribute_mut(Mesh::ATTRIBUTE_POSITION)
        else {
            unreachable!("precipitation positions are float triples");
        };
        vertices.clear();
        vertices.reserve(self.particles.len() * 6);
        let (width, height) = self.form.size();
        let axis = match self.form {
            Form::Rain => -self.velocity().as_vec3().normalize(),
            Form::Snow => Vec3::Y,
        };
        for &p in &self.particles {
            let right = axis.cross((eye - p).as_vec3()).normalize_or(Vec3::X);
            let bottom = origin.relative(p);
            let left = bottom - right * (width * 0.5);
            let right = bottom + right * (width * 0.5);
            let up = axis * height;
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
        (time, clock): (Res<'_, Time>, Res<'_, ClientClock>),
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
        let moment = Moment::builder()
            .eye(eye)
            .origin(view.origin.0)
            .form(field.form)
            .intensity(intensity)
            .build();
        let last = field.shown.replace(moment);
        let rebuilt = view.heights.is_changed();
        // Drops hang in the air while the world is paused, and nothing else moves them.
        if clock.paused && !rebuilt && last == Some(moment) {
            return;
        }
        // Another place or another roof can open the view to the sky at once.
        if rebuilt || last.is_none_or(|it| it.eye.floor() != eye.floor()) {
            field.misses = 0;
        }
        field.wind = view.wind.0.velocity(eye.xz()).as_dvec2();
        let dt = if clock.paused {
            0.
        } else {
            time.delta_secs_f64()
        };
        field.advance(&view.heights, eye, intensity, dt);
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
    use crate::{Motion, tests::Harness};
    use voxelith_climate::{ClimateClock, Latitude};
    use voxelith_protocol::{ColumnUnload, PlayerPose, TerrainEvent};

    impl RainHeightmap {
        /// Load the shipped blocks, which decide what stops the rain.
        fn blocks() -> BlockRegistry {
            crate::tests::Harness::pack().blocks.clone()
        }

        /// Cover the full test disk on both sides of the origin.
        fn flat() -> Self {
            let mut map = Self::default();
            for x in -1..=0 {
                for z in -1..=0 {
                    map.columns.insert(
                        ColumnPos::new(x, z),
                        Box::new([10; COLUMN_CELLS]),
                    );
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
        let mut field = Precipitation::builder().build();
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
        let mut field = Precipitation::builder().form(Form::Snow).build();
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
        map.unload(ColumnPos::default());
        field.particles[0] = start;
        field.advance(
            &map,
            DVec3::Y * 12.,
            1. / Precipitation::MAX_PARTICLES as f32,
            1.,
        );
        assert!(field.particles.iter().all(|p| p.x < 0. || p.z < 0.));
    }

    /// The wind carries drops along their own axis, and flakes sideways.
    #[test]
    fn wind_slants_the_rain() {
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, default())
            .with_inserted_attribute(
                Mesh::ATTRIBUTE_POSITION,
                Vec::<[f32; 3]>::new(),
            );
        let start = DVec3::new(1., 20., 1.);
        for (form, slants) in [(Form::Rain, true), (Form::Snow, false)] {
            let mut field = Precipitation::builder()
                .form(form)
                .wind(DVec2::new(3., -1.))
                .particles(vec![start])
                .build();
            let one = 1. / Precipitation::MAX_PARTICLES as f32;
            field.advance(&RainHeightmap::flat(), DVec3::Y * 12., one, 0.1);
            let way = field.particles[0] - start;
            assert!(way.x > 0.1 && way.z < -0.04 && way.y < 0., "{way}");
            let eye = start + DVec3::new(5., 0., 4.);
            field.write_mesh(&mut mesh, &RenderOrigin::default(), eye);
            let Some(VertexAttributeValues::Float32x3(v)) =
                mesh.attribute(Mesh::ATTRIBUTE_POSITION)
            else {
                unreachable!()
            };
            let long = (Vec3::from(v[2]) - Vec3::from(v[1])).normalize();
            let fall = way.as_vec3().normalize();
            assert_eq!(long.dot(-fall) > 0.999, slants, "{form:?}");
        }
    }

    /// Even in a slow frame, slanted rain stops at a roof one block wide.
    #[test]
    fn slanted_rain_stops_at_narrow_roofs() {
        let mut map = RainHeightmap::flat();
        let roof = BlockPos(IVec3::new(1, 0, 0));
        let grid = map.columns.get_mut(&roof.column()).unwrap();
        grid[roof.local().column()] = 30;
        let start = DVec3::new(0.9, 20., 0.5);
        for (z, survives) in [(0.5, false), (2.5, true)] {
            let mut field = Precipitation::builder()
                .wind(DVec2::X * 3.)
                .particles(vec![start.with_z(z)])
                .build();
            let one = 1. / Precipitation::MAX_PARTICLES as f32;
            field.advance(&map, DVec3::Y * 12., one, 0.25);
            let landed = start.with_z(z) + field.velocity() * 0.25;
            assert!(landed.x > 2.);
            let kept = field.particles[0].abs_diff_eq(landed, 1e-9);
            assert_eq!(kept, survives, "{z}");
        }
    }

    /// The swing of a flake is part of its way, so no roof stops it where it never was.
    #[test]
    fn swinging_flakes_keep_their_start() {
        let mut map = RainHeightmap::flat();
        let roof = BlockPos(IVec3::ZERO);
        let grid = map.columns.get_mut(&roof.column()).unwrap();
        grid[roof.local().column()] = 19;
        let start = DVec3::new(-0.01, 19.5, 0.5);
        let mut field = Precipitation::builder()
            .form(Form::Snow)
            .wind(DVec2::X * -2.)
            .particles(vec![start])
            .build();
        let one = 1. / Precipitation::MAX_PARTICLES as f32;
        field.advance(&map, DVec3::Y * 12., one, 0.1);
        let flake = field.particles[0];
        assert!((flake.y - 19.35).abs() < 1e-9 && flake.x < -0.05, "{flake}");
    }

    /// Drops cross the very corner of a roof, leave one sideways, and pass above it.
    #[test]
    fn drops_see_every_column_on_their_way() {
        let mut map = RainHeightmap::flat();
        let roof = BlockPos(IVec3::ZERO);
        let grid = map.columns.get_mut(&roof.column()).unwrap();
        grid[roof.local().column()] = 18;
        for (start, step, clear) in [
            // Only the column at (0, 0) has a roof, up to 19. The first two start and end
            // beside it.
            ([-0.01, 18.9, 0.96], [0.05, -0.2, 0.05], false),
            ([1.01, 18.9, 0.96], [-0.05, -0.2, 0.05], false),
            ([0.99, 19.04, 0.5], [0.04, -0.2, 0.], false),
            ([0.99, 19.05, 0.5], [0.04, -0.02, 0.], true),
            ([0.5, 19.5, 0.5], [0., -0.4, 0.], true),
            ([0.5, 19.5, 0.5], [0., -0.6, 0.], false),
            // The end lies right on its border.
            ([-0.125, 18.9, 0.5], [0.125, -0.25, 0.], false),
            ([1.5, 18., 1.5], [2.4, -1., -0.3], true),
            // Nothing is known beyond the loaded columns.
            ([31.9, 18., 1.5], [0.3, -0.1, 0.], false),
        ] {
            let [start, step] = [start, step].map(DVec3::from_array);
            assert_eq!(map.is_clear(start, step), clear, "{start} {step}");
        }
    }

    /// Reuse one position buffer and preserve upright quad dimensions near the border.
    #[test]
    fn billboard_dimensions_survive_rebasing() {
        let origin = RenderOrigin(IVec3::new(29_000_000, 180, -29_000_000));
        let p = origin.0.as_dvec3() + DVec3::new(0.25, 0., -0.5);
        let eye = p + DVec3::new(3., 6., 4.);
        let mut field = Precipitation::builder().build();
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
        let mut field = Precipitation::builder().build();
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

    /// Deep below the ground only a few places are tried in each frame, until a step or a
    /// new hole in the roof brings all of the rain back at once.
    #[test]
    fn hopeless_places_are_tried_rarely() {
        let mut map = RainHeightmap::flat();
        for grid in map.columns.values_mut() {
            grid.fill(90);
        }
        let deep = DVec3::Y * 12.;
        let mut field = Precipitation::builder().build();
        for frame in 0..4 {
            field.advance(&map, deep, 1., 0.);
            let probes = frame * Precipitation::PROBES as u32;
            assert_eq!(field.misses, Precipitation::PATIENCE + probes);
            assert!(field.particles.is_empty());
        }
        // Somebody who only climbs keeps looking, so the first hit ends the wait.
        let high = DVec3::Y * 92.;
        field.advance(&map, high, 1., 0.);
        assert_eq!((field.particles.len(), field.misses), (8, 0));
        field.advance(&map, high, 1., 0.);
        assert_eq!(field.particles.len(), Precipitation::MAX_PARTICLES);
    }

    /// A pause keeps the drops and their mesh, whatever moves is shown at once, and a new
    /// roof ends all waiting.
    #[test]
    fn pauses_keep_the_last_frame() {
        let Harness(mut app, _peer) = Harness::bundled(None);
        app.update();
        let world = app.world_mut();
        world.insert_resource(RainHeightmap::flat());
        world.insert_resource(LocalWeather(Some(WeatherSample {
            latitude: Latitude::at(0),
            temperature: 20.,
            precipitation: 1.,
        })));
        let update = world.register_system(Precipitation::update);
        let follow = world.register_system(WorldCamera::follow);
        let place = |world: &mut World, feet: DVec3| {
            let mut motion = world.resource_mut::<Motion>();
            *motion = Motion::from(PlayerPose {
                position: feet,
                ..motion.pose
            });
            world.run_system(follow).unwrap();
        };
        // Tell whether the last frame has written the mesh, and how it waits for the sky.
        let show = |world: &mut World| {
            world.run_system(update).unwrap();
            world.clear_trackers();
            let mut fields = world.query::<&mut Precipitation>();
            let mut field = fields.single_mut(world).unwrap();
            // Whoever works on the drops again fills the gap.
            let kept = field.particles.pop().is_some();
            (kept, field.particles.len() + 1, field.misses)
        };
        let all = Precipitation::MAX_PARTICLES;
        place(world, DVec3::Y * 12.);
        world.resource_mut::<ClientClock>().paused = false;
        assert_eq!(show(world), (true, all, 0));
        assert_eq!(show(world), (true, all, 0));
        world.resource_mut::<ClientClock>().paused = true;
        assert_eq!(show(world), (true, all - 1, 0));
        assert_eq!(show(world), (true, all - 2, 0));
        place(world, DVec3::new(0.1, 12., 0.));
        assert_eq!(show(world), (true, all, 0));
        assert_eq!(show(world), (true, all - 1, 0));
        world.resource_mut::<RenderOrigin>().0.x += 32;
        assert_eq!(show(world), (true, all, 0));
        // Under a roof the search gives up, and starts again as soon as the roof changes.
        world.resource_mut::<ClientClock>().paused = false;
        let mut map = world.resource_mut::<RainHeightmap>();
        for grid in map.columns.values_mut() {
            grid.fill(90);
        }
        assert_eq!(show(world).2, Precipitation::PATIENCE);
        let waits = Precipitation::PATIENCE + Precipitation::PROBES as u32;
        assert_eq!(show(world).2, waits);
        world.insert_resource(RainHeightmap::flat());
        assert_eq!(show(world), (true, all, 0));
    }

    /// Unloading must evict existing drops and prevent new ones over unknown cells.
    #[test]
    fn no_particles_over_unloaded_columns() {
        let mut map = RainHeightmap::flat();
        let mut field = Precipitation::builder().build();
        let eye = DVec3::Y * 12.;
        field.advance(&map, eye, 1., 0.);
        map.unload(ColumnPos::default());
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
        for pos in ChunkPos::column_layers(ColumnPos::default()) {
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
        for pos in ChunkPos::column_layers(ColumnPos::default()) {
            chunks
                .0
                .insert(pos, ChunkStorage::Uniform(BlockId::AIR).into());
        }
        let roof = BlockPos(IVec3::new(0, 40, 0));
        let glass = registry.id("base:glass").expect("clear glass");
        let cells = chunks.0.get_mut(&roof.chunk()).unwrap();
        cells.set(roof.local(), glass.into());
        let mut map = RainHeightmap::default();
        map.refresh(ColumnPos::default(), &chunks, &registry);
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
            map.refresh(ColumnPos::default(), &chunks, &registry);
            assert_eq!(map.height(1, 0), Some(height), "{code}");
        }
    }

    /// A roof edit changes one cell, while replacement and unload affect only its grid.
    #[test]
    fn heightmap_invalidated_only_for_edited_column() {
        let Harness(mut app, _peer) = Harness::new();
        for column in [ColumnPos(IVec2::NEG_X), ColumnPos(IVec2::ZERO)] {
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
            .write_message(TerrainEvent::Unload(ColumnUnload(pos.column())));
        app.update();
        assert_eq!(roofs(&app), [None, None, Some(63)]);
    }
}
