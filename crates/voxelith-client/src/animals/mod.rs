//! Show the animals that the server sends, between and beyond its samples.
mod arms;
mod model;
mod rope;

use std::{collections::HashMap, sync::Arc};

use bevy::{
    asset::RenderAssetUsages,
    camera::{
        primitives::{Frustum, Sphere},
        visibility::NoFrustumCulling,
    },
    ecs::system::SystemParam,
    image::ImageSampler,
    math::DVec3,
    mesh::MeshTag,
    prelude::*,
    render::batching::NoAutomaticBatching,
};
use image::RgbaImage;
use typed_builder::TypedBuilder;
use voxelith_core::{
    AnimalBook, AnimalDef, AnimalId, BlockPos, CHUNK_SIZE, Gait, Ray, Sex,
};
use voxelith_protocol::{
    AnimalAct, AnimalCare, AnimalLook, AnimalPose, AnimalTraits,
};
use voxelith_server::ServerPlugin;

use crate::{
    ClientLight, ClientSet, ClientState, Motion, Paused, TerrainMaterial,
    avatar::AvatarSet,
    chunks::WorldBounds,
    render::{RenderOrigin, Terrain},
    session::SessionResources,
    ui::Shown,
    view::WorldCamera,
    vitals::LocalVitals,
};
pub(crate) use arms::Arms;
use arms::Burden;
use model::{AnimalModel, Clip};
use rope::Rope;

pub(crate) struct AnimalPlugin;

impl Plugin for AnimalPlugin {
    /// Only windowed boot installs models, and nothing else needs the figures.
    fn build(&self, app: &mut App) {
        // Nothing draws lines without a window, as in most tests.
        if app.world().contains_resource::<GizmoConfigStore>() {
            app.insert_gizmo_config(Rope, Rope::config());
        }
        app.session_resource::<Arms>().add_systems(
            RunFixedMainLoop,
            // The load limits the very next step.
            Arms::sync
                .after(LocalVitals::sync)
                .in_set(RunFixedMainLoopSystems::BeforeFixedMainLoop)
                .run_if(resource_exists::<LocalVitals>),
        );
        app.add_systems(
            Update,
            // A pause also holds every animal in its step.
            (
                Animal::sync,
                Animal::advance.run_if(not(Paused::is_paused)),
                // The rope starts at the coil where this frame shows it.
                Rope::draw.after(AvatarSet).run_if(
                    in_state(ClientState::Playing)
                        .and_then(resource_exists::<GizmoConfigStore>),
                ),
            )
                .chain()
                .after(WorldCamera::follow)
                .after(ClientLight::update)
                .in_set(ClientSet::Present)
                .run_if(resource_exists::<AnimalModels>),
        )
        .add_systems(
            Update,
            (Burden::sync, Burden::animate.run_if(not(Paused::is_paused)))
                .chain()
                .after(ClientLight::update)
                .in_set(ClientSet::Present)
                .run_if(resource_exists::<AnimalModels>),
        );
    }
}

/// The models of all species by their codes. They outlast every session.
#[derive(Resource)]
pub(crate) struct AnimalModels(HashMap<Arc<str>, Arc<Species>>);

/// Everything that all animals of one species share.
#[derive(TypedBuilder)]
struct Species {
    model: AnimalModel,
    gait: Gait,
    /// One mesh per part, whatever the sex and age.
    meshes: Vec<Handle<Mesh>>,
    /// The materials of grown and young ones, each for the world and for two arms.
    hides: [[Handle<TerrainMaterial>; 2]; 2],
}

/// Models that passed every check but have not reached the asset stores yet.
pub(crate) struct LoadedModels(Vec<LoadedModel>);

/// The code and the speeds of a species with its checked files.
type LoadedModel = ((Arc<str>, Gait), AnimalModel, [RgbaImage; 2]);

impl AnimalModels {
    /// Read all models before any save is opened, so a broken one fails at boot.
    pub(crate) fn load(animals: &AnimalBook) -> Result<LoadedModels, String> {
        let models = animals.iter().map(|(_, def)| {
            let (model, sheets) =
                AnimalModel::load(&def.model).inspect_err(|reason| {
                    tracing::error!("cannot load an animal model: {reason}");
                })?;
            Ok(((Arc::clone(&def.code), def.speed), model, sheets))
        });
        models.collect::<Result<_, String>>().map(LoadedModels)
    }
}

impl LoadedModels {
    /// Upload each mesh and sheet once, after the terrain has published its materials.
    pub(crate) fn install(self, app: &mut App) {
        let species =
            self.0.into_iter().map(|((code, gait), model, sheets)| {
                let world = app.world_mut();
                let mut meshes = world.resource_mut::<Assets<Mesh>>();
                let meshes = model
                    .parts
                    .iter()
                    .map(|part| meshes.add(Terrain::mesh(model.mesh(part))))
                    .collect();
                let mut images = world.resource_mut::<Assets<Image>>();
                let sheets = sheets.map(|sheet| {
                    let mut image = Image::from_dynamic(
                        sheet.into(),
                        true,
                        RenderAssetUsages::RENDER_WORLD,
                    );
                    image.sampler = ImageSampler::nearest();
                    images.add(image)
                });
                let hides = world.resource_scope(
                    |world, mut materials: Mut<'_, Assets<TerrainMaterial>>| {
                        let terrain = world.resource::<Terrain>();
                        sheets.map(|sheet| terrain.hide(&mut materials, sheet))
                    },
                );
                let species = Species::builder()
                    .model(model)
                    .gait(gait)
                    .meshes(meshes)
                    .hides(hides)
                    .build();
                (code, Arc::new(species))
            });
        let models = AnimalModels(species.collect());
        tracing::info!("installed the models of {} animals", models.0.len());
        app.insert_resource(models);
    }
}

/// One part of a figure, marked so that joints of travellers never match its queries.
#[derive(Component)]
pub(crate) struct AnimalPart;

/// The joints of a figure, borrowed by everything that shows an animal.
pub(crate) type Joints<'w, 's> = Query<
    'w,
    's,
    (&'static mut Transform, &'static mut MeshTag),
    With<AnimalPart>,
>;

/// The body of one animal, wherever it is attached.
struct Figure {
    look: AnimalLook,
    /// Kept at hand, because every frame needs it.
    species: Arc<Species>,
    /// The places of its parts in the model and their entities.
    parts: Vec<(usize, Entity)>,
}

impl Figure {
    /// Assemble the parts that this animal has below a root.
    fn spawn(
        commands: &mut Commands<'_, '_>,
        species: &Arc<Species>,
        root: Entity,
        look: &AnimalLook,
        in_arms: bool,
    ) -> Self {
        let [grown, young] = &species.hides;
        let [world, arms] = if look.grown { grown } else { young };
        let hide = if in_arms { arms } else { world };
        let mut entities: Vec<Option<Entity>> = Vec::new();
        let worn = species.model.worn(look);
        let parts = species.model.parts.iter().zip(&species.meshes);
        for ((part, mesh), worn) in parts.zip(worn) {
            let parent =
                part.parent.and_then(|i| entities.get(i).copied().flatten());
            entities.push(worn.then(|| {
                let mut entity = commands.spawn((
                    AnimalPart,
                    ChildOf(parent.unwrap_or(root)),
                    Transform::default(),
                    Mesh3d(mesh.clone()),
                    MeshTag::default(),
                    MeshMaterial3d(hide.clone()),
                ));
                if in_arms {
                    // The projection of the hands moves it away from its bounds.
                    entity.insert((NoFrustumCulling, NoAutomaticBatching));
                }
                entity.id()
            }));
        }
        let parts = entities.into_iter().enumerate();
        Self {
            look: look.clone(),
            species: Arc::clone(species),
            parts: parts.filter_map(|(i, id)| Some((i, id?))).collect(),
        }
    }

    /// Find the joint between the neck and the head, which every model has.
    fn neck(&self) -> Option<Entity> {
        let head =
            self.species.model.parts.iter().position(|part| part.head)?;
        let (_, entity) = self.parts.iter().find(|(i, _)| *i == head)?;
        Some(*entity)
    }

    /// Take the figure apart, but keep what it was attached to.
    fn despawn(&self, commands: &mut Commands<'_, '_>) {
        for (_, entity) in &self.parts {
            // A part may already be gone along with its parent.
            commands.entity(*entity).try_despawn();
        }
    }

    /// Bend all joints and light them alike, touching only what changes. Tell whether all of
    /// them were there.
    fn show(
        &self,
        playback: &Playback,
        share: f32,
        level: u8,
        joints: &mut Joints<'_, '_>,
    ) -> bool {
        let light = MeshTag::new(level.into());
        let mut complete = true;
        for &(index, entity) in &self.parts {
            // The parts of a fresh figure arrive with the next frame.
            let Ok((mut joint, mut tag)) = joints.get_mut(entity) else {
                complete = false;
                continue;
            };
            let pose = self.species.model.pose(
                index,
                playback.clip,
                playback.phase,
                self.look.grown,
            );
            let pose = if share < 1. {
                Transform {
                    translation: joint
                        .translation
                        .lerp(pose.translation, share),
                    rotation: joint.rotation.slerp(pose.rotation, share),
                    scale: pose.scale,
                }
            } else {
                pose
            };
            joint.set_if_neq(pose);
            tag.set_if_neq(light.clone());
        }
        complete
    }
}

/// A clip on its way, and the rest of the blend from the one before.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Playback {
    clip: Clip,
    phase: f32,
    blend: f32,
}

impl Playback {
    /// Joints glide into a new clip for this long.
    const BLEND_SECONDS: f32 = 0.15;

    /// Go on by some time and way. Returns how much of the pose to take over right now.
    fn advance(
        &mut self,
        model: &AnimalModel,
        clip: Clip,
        seconds: f32,
        blocks: f32,
    ) -> f32 {
        if clip != self.clip {
            // A cycle of steps goes on between walk and run, so no foot starts anew.
            if !matches!(
                (self.clip, clip),
                (Clip::Walk, Clip::Run) | (Clip::Run, Clip::Walk)
            ) {
                self.phase = 0.;
            }
            self.clip = clip;
            self.blend = Self::BLEND_SECONDS;
        }
        self.phase = model.advance(clip, self.phase, seconds, blocks);
        let share = if self.blend > seconds {
            seconds / self.blend
        } else {
            1.
        };
        self.blend = (self.blend - seconds).max(0.);
        share
    }
}

/// The way between two samples of the server.
#[derive(Clone, Copy, Debug, TypedBuilder)]
struct Course {
    from: AnimalPose,
    to: AnimalPose,
    /// Seconds since the last sample.
    #[builder(default)]
    since: f32,
    /// Seconds that this way takes.
    #[builder(default)]
    span: f32,
}

impl Course {
    /// Arrive a little late, or every sample that is late itself would stop the animal.
    const SLACK: f32 = 1.2;
    const TICK: f32 = ServerPlugin::TICK.as_secs_f32();
    /// Nothing covers this many blocks at once and as many more in each second.
    const JUMP: [f32; 2] = [2., 16.];

    /// Tell how often the server sends an animal at this distance.
    fn cadence(distance: f64) -> f32 {
        AnimalPose::send_ticks(distance) as f32 * Self::TICK
    }

    /// Start from where the eye sees it. Only a leap that no legs could do is instant.
    fn sample(&mut self, sample: AnimalPose, cadence: f32) {
        let shown = self.shown();
        let [start, speed] = Self::JUMP;
        let leap = shown.position.distance(sample.position) as f32;
        let far = leap > start + speed * self.since.min(1.);
        // Changes in quick succession must not queue up.
        self.span = self.since.clamp(Self::TICK, cadence) * Self::SLACK;
        self.from = if far { sample } else { shown };
        self.to = sample;
        self.since = 0.;
    }

    /// Give the pose at this moment, turning the shorter way round.
    fn shown(&self) -> AnimalPose {
        let share = if self.span > 0. {
            (self.since / self.span).min(1.)
        } else {
            1.
        };
        let turn = self.to.yaw - self.from.yaw;
        let turn = turn
            - (turn / std::f32::consts::TAU).round() * std::f32::consts::TAU;
        AnimalPose {
            position: self.from.position.lerp(self.to.position, share.into()),
            yaw: self.from.yaw + turn * share,
        }
    }
}

/// One animal of the server with its body in this client.
#[derive(Component, TypedBuilder)]
pub(crate) struct Animal {
    figure: Figure,
    course: Course,
    playback: Playback,
    /// Blocks per second as the eye sees them, without the jitter of single frames.
    #[builder(default)]
    speed: f32,
    /// The seconds and the way that the joints of a distant animal have not followed yet.
    #[builder(default)]
    owed: [f32; 2],
    /// All joints have been in place since the eye saw it again.
    #[builder(default)]
    posed: bool,
    /// The light on a body that lies still for good.
    #[builder(default)]
    settled: Option<u8>,
}

/// What a replica of an animal brings along.
type Replica = (
    Entity,
    &'static AnimalLook,
    &'static AnimalPose,
    &'static AnimalAct,
    Option<&'static mut Animal>,
);

/// Replicas with a new look, or whose last component has only just arrived.
type Arrived = Or<(Changed<AnimalLook>, Added<AnimalPose>, Added<AnimalAct>)>;

/// The replica and the root of its body, which are one entity.
type Moving = (
    &'static mut Animal,
    Ref<'static, AnimalPose>,
    &'static AnimalAct,
    &'static mut Transform,
    &'static mut Visibility,
);

/// Where the eye is, and how far it sees animals.
#[derive(SystemParam)]
struct Eye<'w, 's> {
    frustum: Single<'w, 's, &'static Frustum, With<WorldCamera>>,
    motion: Res<'w, Motion>,
    bounds: Res<'w, WorldBounds>,
    origin: Res<'w, RenderOrigin>,
    light: Res<'w, ClientLight>,
}

impl Eye<'_, '_> {
    /// Compare whole columns like the server does.
    fn reaches(&self, position: DVec3) -> bool {
        let column = |at: DVec3| {
            at.floor()
                .as_ivec3()
                .xz()
                .div_euclid(IVec2::splat(CHUNK_SIZE))
        };
        let gap = column(position) - column(self.motion.pose.position);
        let reach = AnimalPose::COLUMNS.min(self.bounds.view_radius);
        gap.abs().max_element().cast_unsigned() <= reach
    }

    /// Use the frustum of the last frame with a margin for turning around.
    fn sees(&self, center: Vec3, radius: f32) -> bool {
        const MARGIN: f32 = 2.;
        let sphere = Sphere {
            center: center.into(),
            radius: radius + MARGIN,
        };
        self.frustum.intersects_sphere(&sphere, false)
    }
}

impl Animal {
    /// The measured speed settles within about this time.
    const SPEED_SECONDS: f32 = 0.12;
    /// The joints of distant animals move this often. Nobody sees smaller steps there.
    const DISTANT_SECONDS: f32 = 0.1;

    /// Forget what the joints still owe while nobody sees them, so that the first frame in
    /// sight shows the present act.
    fn rest(&mut self) {
        self.posed = false;
        self.owed = default();
    }

    /// Give every new replica a body, and a new one to an animal that has grown up.
    fn sync(
        mut commands: Commands<'_, '_>,
        models: Res<'_, AnimalModels>,
        mut animals: Query<'_, '_, Replica, Arrived>,
    ) {
        for (entity, look, pose, act, animal) in &mut animals {
            let Some(species) = models.0.get(&look.species) else {
                // Boot refuses a pack without them, so the server knows more species.
                tracing::error!(
                    "cannot show an animal without a model: {}",
                    look.species
                );
                continue;
            };
            if let Some(mut animal) = animal {
                if animal.figure.look != *look {
                    animal.figure.despawn(&mut commands);
                    animal.figure = Figure::spawn(
                        &mut commands,
                        species,
                        entity,
                        look,
                        false,
                    );
                    animal.posed = false;
                    animal.settled = None;
                }
                continue;
            }
            let figure =
                Figure::spawn(&mut commands, species, entity, look, false);
            // Whoever died before is found lying, and a herd never nods in step.
            let playback = if *act == AnimalAct::Dead {
                Playback {
                    clip: Clip::Dead,
                    phase: 1.,
                    ..default()
                }
            } else {
                Playback {
                    phase: fastrand::f32(),
                    ..default()
                }
            };
            commands.entity(entity).insert((
                Self::builder()
                    .figure(figure)
                    .course(Course::builder().from(*pose).to(*pose).build())
                    .playback(playback)
                    .build(),
                Transform::default(),
                Visibility::Hidden,
            ));
        }
    }

    /// Move all animals and bend those that the eye can see.
    fn advance(
        time: Res<'_, Time>,
        eye: Eye<'_, '_>,
        mut animals: Query<'_, '_, Moving, Without<AnimalPart>>,
        mut joints: Joints<'_, '_>,
    ) {
        let seconds = time.delta_secs();
        for (mut animal, sample, act, mut root, mut visible) in &mut animals {
            // Only this system reads it again.
            let animal = animal.bypass_change_detection();
            let Species { model, gait, .. } = &*animal.figure.species;
            if sample.is_changed() && *sample != animal.course.to {
                let distance =
                    sample.position.distance(eye.motion.pose.position);
                animal.course.sample(*sample, Course::cadence(distance));
            }
            // A leap is no way that its legs went, so measure after it.
            let before = animal.course.shown();
            animal.course.since += seconds;
            let shown = animal.course.shown();
            let shows = eye.reaches(shown.position);
            visible.set_if_neq(Visibility::shown(shows));
            if !shows {
                animal.rest();
                continue;
            }
            let blocks =
                before.position.xz().distance(shown.position.xz()) as f32;
            if seconds > 0. {
                let share = (seconds / Self::SPEED_SECONDS).min(1.);
                animal.speed += (blocks / seconds - animal.speed) * share;
            }
            let look = &animal.figure.look;
            let scale = model.scale(look.grown);
            let position = eye.origin.relative(shown.position);
            root.set_if_neq(
                Transform::from_translation(position)
                    .with_rotation(Quat::from_rotation_y(shown.yaw))
                    .with_scale(Vec3::splat(scale)),
            );
            let clip = Clip::choose(*act, animal.speed, *gait);
            // No step costs anything out of sight, but the cycle stays where it was.
            if !eye.sees(position + Vec3::Y * scale, 2. * scale) {
                animal.rest();
                continue;
            }
            let [owed_seconds, owed_blocks] = &mut animal.owed;
            *owed_seconds += seconds;
            *owed_blocks += blocks / scale;
            let distance = shown.position.distance(eye.motion.pose.position);
            if animal.posed
                && distance > AnimalPose::NEAR
                && *owed_seconds < Self::DISTANT_SECONDS
            {
                continue;
            }
            let [seconds, blocks] = std::mem::take(&mut animal.owed);
            let cell = shown.position + DVec3::Y * 0.5;
            let level = eye.light.sample(BlockPos::from(cell));
            if animal.posed && animal.settled == Some(level) {
                continue;
            }
            let playback = &mut animal.playback;
            let share = playback.advance(model, clip, seconds, blocks);
            animal.posed =
                animal.figure.show(playback, share, level, &mut joints);
            let still =
                clip == Clip::Dead && playback.phase >= 1. && share >= 1.;
            animal.settled = still.then_some(level);
        }
    }
}

/// Every animal around, where the server last had it, for weapons, knives and names.
#[derive(SystemParam)]
pub(crate) struct Quarry<'w, 's> {
    animals: Query<'w, 's, Quarried<'static>>,
}

/// Everything that the server tells about one animal.
type Quarried<'a> = (
    Entity,
    &'a AnimalLook,
    &'a AnimalPose,
    &'a AnimalAct,
    Option<&'a AnimalCare>,
    Option<&'a AnimalTraits>,
);

/// An animal on a line of sight.
#[derive(Clone, Copy, Debug, PartialEq, Eq, TypedBuilder)]
pub(crate) struct Sighted {
    pub(crate) entity: Entity,
    pub(crate) species: AnimalId,
    pub(crate) grown: bool,
    pub(crate) dead: bool,
    /// The trap that it sits in.
    #[builder(default)]
    pub(crate) cage: Option<BlockPos>,
    pub(crate) sex: Sex,
    /// How it fares, if it can live with people.
    #[builder(default)]
    pub(crate) care: Option<AnimalCare>,
    /// What it is good for by birth.
    #[builder(default)]
    pub(crate) traits: Option<AnimalTraits>,
}

impl Quarry<'_, '_> {
    /// Find the nearest animal on a line that does something wanted, with its distance.
    ///
    /// This only gives hints. The server decides what really gets hit.
    pub(crate) fn nearest(
        &self,
        animals: &AnimalBook,
        sight: &Ray,
        wanted: impl Fn(AnimalAct) -> bool,
    ) -> Option<(f64, Sighted)> {
        let reach = (sight.max_dist + AnimalDef::RADIUS).powi(2);
        self.animals
            .iter()
            .filter(|(_, _, pose, act, ..)| {
                wanted(**act)
                    && pose.position.distance_squared(sight.origin) <= reach
            })
            .filter_map(|(entity, look, pose, act, care, traits)| {
                let species = animals.id(&look.species)?;
                let dead = *act == AnimalAct::Dead;
                let def = animals.def(species)?;
                let bounds = def.bounds(pose.position, look.grown, dead);
                // It sits on the floor of its trap.
                let cage = (*act == AnimalAct::Held)
                    .then(|| BlockPos::from(pose.position));
                let sighted = Sighted::builder()
                    .entity(entity)
                    .species(species)
                    .grown(look.grown)
                    .dead(dead)
                    .cage(cage)
                    .sex(look.sex)
                    .care(care.copied())
                    .traits(traits.copied())
                    .build();
                Some((sight.distance(&bounds)?, sighted))
            })
            .min_by(|(a, _), (b, _)| a.total_cmp(b))
    }
}

#[cfg(test)]
mod tests {
    use std::{f32::consts::PI, time::Duration};

    use bevy::{camera::CameraProjection, time::TimeUpdateStrategy};
    use voxelith_protocol::{Carrying, PlayerName};

    use super::*;
    use crate::{
        ClientContent, avatar::AvatarSkin, tests::Harness, view::Perspective,
    };

    impl Course {
        /// Stand somewhere along one axis.
        fn along(x: f64, yaw: f32) -> AnimalPose {
            AnimalPose {
                position: DVec3::X * x,
                yaw,
            }
        }
    }

    impl Harness {
        /// Start a session with the bundled animals and a clock of 20 frames per second.
        fn zoo() -> Self {
            let mut session = Self::bundled(None);
            let app = &mut session.0;
            let content = &app.world().resource::<ClientContent>().0;
            let models = AnimalModels::load(&content.animals).unwrap();
            models.install(app);
            app.insert_resource(TimeUpdateStrategy::ManualDuration(
                Duration::from_millis(50),
            ));
            app.insert_resource(AvatarSkin::default()).update();
            session
        }

        /// Replicate a rabbit some blocks east of the player.
        fn rabbit(&mut self, east: f64, act: AnimalAct) -> Entity {
            let look = AnimalLook {
                species: "base:rabbit".into(),
                sex: Sex::Male,
                grown: true,
            };
            let position = Self::pose().position + DVec3::X * east;
            let pose = AnimalPose { position, yaw: 0. };
            let animal = self.0.world_mut().spawn((look, pose, act)).id();
            // The body arrives after the replica.
            self.0.update();
            self.0.update();
            animal
        }

        /// Collect all meshes of the parts below one animal, in their order.
        fn hide(&self, animal: Entity) -> Vec<Handle<Mesh>> {
            let world = self.0.world();
            let figure = &world.get::<Animal>(animal).unwrap().figure;
            let mesh = |part| world.get::<Mesh3d>(part).unwrap().0.clone();
            figure.parts.iter().map(|&(_, part)| mesh(part)).collect()
        }

        /// Count the parts of all animals.
        fn parts(&mut self) -> usize {
            let world = self.0.world_mut();
            world.query::<&AnimalPart>().iter(world).count()
        }
    }

    /// A rope hangs from between the neck and the head of every species, and follows it down
    /// to the grass.
    #[test]
    fn ropes_follow_the_neck() {
        use crate::cord::Cords;
        use bevy::ecs::system::RunSystemOnce;
        let mut session = Harness::zoo();
        let content = &session.0.world().resource::<ClientContent>().0;
        let codes: Vec<_> = content
            .animals
            .iter()
            .map(|(_, def)| (Arc::clone(&def.code), def.size[1]))
            .collect();
        for (species, height) in codes {
            for grown in [true, false] {
                let look = AnimalLook {
                    species: species.clone(),
                    sex: Sex::Male,
                    grown,
                };
                let position = Harness::pose().position + DVec3::X * 4.;
                let pose = AnimalPose { position, yaw: 0. };
                let world = session.0.world_mut();
                let id = world.spawn((look, pose, AnimalAct::Idle)).id();
                let mut necks =
                    [AnimalAct::Idle, AnimalAct::Graze].map(|act| {
                        session.0.world_mut().entity_mut(id).insert(act);
                        // One second, in which every blend ends.
                        for _ in 0..20 {
                            session.0.update();
                        }
                        let world = session.0.world_mut();
                        let find = move |cords: Cords<'_, '_>,
                                     animals: Query<'_, '_, &Animal>| {
                        let figure = &animals.get(id).unwrap().figure;
                        let model = &figure.species.model;
                        let neck = figure.neck().unwrap();
                        let neck = cords.joint(neck).unwrap();
                        (neck - cords.relative(position)) / model.scale(grown)
                    };
                        world.run_system_once(find).unwrap()
                    });
                let [idle, graze] = &mut necks;
                // It lies above the ground and before the middle of the body.
                let high = 0.2 * height..1.4 * height;
                assert!(high.contains(&idle.y), "{species}: {idle}");
                assert!(idle.z < 0., "{species}: {idle}");
                assert!(graze.y <= idle.y + 0.05, "{species}: {graze}");
                session.0.world_mut().despawn(id);
            }
        }
    }

    /// The eye sees an even way between samples, and only a leap is instant.
    #[test]
    fn samples_blend_into_one_way() {
        let start = Course::along(0., 0.);
        let mut course = Course::builder().from(start).to(start).build();
        course.since = 1.;
        course.sample(Course::along(1., 0.), 0.2);
        assert_eq!(course.shown(), start);
        // Every tenth of a second covers as much, and the way ends a little late.
        for (since, x) in [(0.06, 0.25), (0.12, 0.5), (0.24, 1.), (9., 1.)] {
            course.since = since;
            assert!((course.shown().position.x - x).abs() < 1e-6, "{since}");
        }
        // A sample during the way starts from what the eye sees by then.
        course.since = 0.12;
        course.sample(Course::along(2., 0.), 0.2);
        assert!((course.shown().position.x - 0.5).abs() < 1e-6);
        course.sample(Course::along(40., 0.), 0.2);
        assert_eq!(course.shown().position.x, 40.);
    }

    /// Nothing turns more than half around, whichever way the angles count.
    #[test]
    fn turns_take_the_shorter_way() {
        for (from, to, half) in [
            (0.1, 0.5, 0.3),
            (3., -3., PI),
            (-3., 3., -PI),
            (0.2, 0.2 + 6. * PI, 0.2),
        ] {
            let [from, to] = [from, to].map(|yaw| Course::along(0., yaw));
            let course = Course::builder()
                .from(from)
                .to(to)
                .since(0.5)
                .span(1.)
                .build();
            let turn = (course.shown().yaw - half).rem_euclid(2. * PI);
            assert!(turn.min(2. * PI - turn) < 1e-5, "{from:?} {to:?}");
        }
    }

    /// Animals share their meshes, walk between samples and leave nothing behind.
    #[test]
    fn replicas_get_bodies_that_go_with_them() {
        let mut session = Harness::zoo();
        let near = session.rabbit(4., AnimalAct::Idle);
        let dead = session.rabbit(6., AnimalAct::Dead);
        let far = session.rabbit(100., AnimalAct::Idle);
        let body = session.hide(near);
        assert!(body.len() > 4);
        assert_eq!(body, session.hide(dead));
        assert_eq!(session.parts(), 3 * body.len());
        let world = session.0.world_mut();
        let at =
            |world: &World| world.get::<Transform>(near).unwrap().translation;
        assert_eq!(
            *world.get::<Visibility>(near).unwrap(),
            Visibility::Inherited
        );
        assert_eq!(*world.get::<Visibility>(far).unwrap(), Visibility::Hidden);
        // Whoever was dead before is found lying.
        let playback = world.get::<Animal>(dead).unwrap().playback;
        assert_eq!((playback.clip, playback.phase), (Clip::Dead, 1.));
        // It covers half a block, and never the whole of it in the first frame.
        let start = at(world);
        world.get_mut::<AnimalPose>(near).unwrap().position.x += 0.5;
        session.0.update();
        let step = at(session.0.world()).x - start.x;
        assert!(step > 0.1 && step < 0.5, "{step}");
        assert_eq!(
            session.0.world().get::<Animal>(near).unwrap().playback.clip,
            Clip::Run
        );
        session.0.update();
        assert!((at(session.0.world()).x - start.x - 0.5).abs() < 1e-3);
        let world = session.0.world_mut();
        for animal in [near, dead, far] {
            world.despawn(animal);
        }
        session.0.update();
        assert_eq!(session.parts(), 0);
    }

    /// No joint moves out of sight, and none is written without a change.
    #[test]
    fn hidden_animals_do_not_bend() {
        let mut session = Harness::zoo();
        let animal = session.rabbit(4., AnimalAct::Idle);
        let phase = |session: &Harness| {
            session
                .0
                .world()
                .get::<Animal>(animal)
                .unwrap()
                .playback
                .phase
        };
        let before = phase(&session);
        session.0.update();
        assert_ne!(phase(&session), before);
        // The rabbit is in the east, so look to the west.
        let lens = PerspectiveProjection::default();
        let back = Transform::from_translation(Vec3::ZERO)
            .looking_to(Vec3::NEG_X, Vec3::Y);
        let back = GlobalTransform::from(back);
        let world = session.0.world_mut();
        let mut frusta =
            world.query_filtered::<&mut Frustum, With<WorldCamera>>();
        let mut frustum = frusta.single_mut(world).unwrap();
        *frustum = CameraProjection::compute_frustum(&lens, &back);
        let before = phase(&session);
        session.0.update();
        assert_eq!(phase(&session), before);
    }

    /// Bodies that lie still cost nothing, and distant ones bend in larger steps. A pause
    /// stops everybody.
    #[test]
    fn joints_move_only_as_often_as_one_sees() {
        let mut session = Harness::zoo();
        session
            .0
            .world_mut()
            .resource_mut::<WorldBounds>()
            .view_radius = 6;
        let near = session.rabbit(4., AnimalAct::Idle);
        let dead = session.rabbit(6., AnimalAct::Dead);
        let far = session.rabbit(40., AnimalAct::Idle);
        let phases = |session: &Harness| {
            let world = session.0.world();
            [near, dead, far].map(|id| {
                let animal = world.get::<Animal>(id).unwrap();
                (animal.playback.phase, animal.settled.is_some())
            })
        };
        for _ in 0..4 {
            session.0.update();
        }
        let mut steps = [0; 3];
        for _ in 0..12 {
            let before = phases(&session);
            session.0.update();
            let after = phases(&session);
            for (i, step) in steps.iter_mut().enumerate() {
                *step += usize::from((before[i].0 - after[i].0).abs() > 0.);
            }
        }
        // Two frames of a twentieth of a second make one step of a distant animal.
        assert_eq!(steps, [12, 0, 6]);
        assert_eq!(phases(&session).map(|it| it.1), [false, true, false]);
        session.0.world_mut().resource_mut::<Paused>().0 = true;
        let before = phases(&session);
        session.0.update();
        session.0.update();
        assert_eq!(phases(&session), before);
    }

    /// Whoever comes back into sight shows the present act in the first frame.
    #[test]
    fn hidden_animals_owe_no_old_steps() {
        let mut session = Harness::zoo();
        let radius = |session: &mut Harness, columns| {
            let world = session.0.world_mut();
            world.resource_mut::<WorldBounds>().view_radius = columns;
        };
        radius(&mut session, 6);
        let far = session.rabbit(80., AnimalAct::Idle);
        for _ in 0..4 {
            session.0.update();
        }
        assert!(session.0.world().get::<Animal>(far).unwrap().posed);
        radius(&mut session, 1);
        session
            .0
            .world_mut()
            .entity_mut(far)
            .insert(AnimalAct::Dead);
        for _ in 0..5 {
            session.0.update();
        }
        let hidden = session.0.world().get::<Visibility>(far);
        assert_eq!(hidden, Some(&Visibility::Hidden));
        radius(&mut session, 6);
        session.0.update();
        let animal = session.0.world().get::<Animal>(far).unwrap();
        assert_eq!(animal.playback.clip, Clip::Dead);
    }

    /// An animal gets its body even if the parts of its replica come one after the other.
    #[test]
    fn late_components_still_make_a_body() {
        let mut session = Harness::zoo();
        let look = AnimalLook {
            species: "base:rabbit".into(),
            sex: Sex::Male,
            grown: true,
        };
        let position = Harness::pose().position + DVec3::X * 4.;
        let animal = session.0.world_mut().spawn(look).id();
        session.0.update();
        let mut late = session.0.world_mut().entity_mut(animal);
        late.insert(AnimalPose { position, yaw: 0. });
        session.0.update();
        let mut late = session.0.world_mut().entity_mut(animal);
        late.insert(AnimalAct::Idle);
        session.0.update();
        assert!(session.0.world().get::<Animal>(animal).is_some());
    }

    /// A young animal that has grown up trades its body for a new one.
    #[test]
    fn growing_up_changes_the_body() {
        let mut session = Harness::zoo();
        let animal = session.rabbit(4., AnimalAct::Idle);
        let count = session.parts();
        let hide = |session: &Harness| {
            let world = session.0.world();
            let (_, part) =
                world.get::<Animal>(animal).unwrap().figure.parts[0];
            let hide = world.get::<MeshMaterial3d<TerrainMaterial>>(part);
            hide.unwrap().0.clone()
        };
        let grown = hide(&session);
        let world = session.0.world_mut();
        world.get_mut::<AnimalLook>(animal).unwrap().grown = false;
        session.0.update();
        session.0.update();
        assert_ne!(hide(&session), grown);
        assert_eq!(session.parts(), count);
        let scale = session.0.world().get::<Transform>(animal).unwrap().scale;
        assert!(scale.x < 1.);
    }

    /// The carried animal lies before the eyes or the chest, until it gets away.
    #[test]
    fn arms_hold_and_lose_an_animal() {
        let mut session = Harness::zoo();
        let look = AnimalLook {
            species: "base:chicken".into(),
            sex: Sex::Female,
            grown: true,
        };
        let own = PlayerName("Player".into());
        let carrying = Carrying { look, seconds: 9 };
        let world = session.0.world_mut();
        let own = world.spawn((own, carrying)).id();
        for view in [Perspective::First, Perspective::Back] {
            session.0.insert_resource(view);
            session.0.update();
            session.0.update();
            let world = session.0.world_mut();
            let mut burdens = world.query_filtered::<&ChildOf, With<Burden>>();
            let holder = burdens.single(world).unwrap().parent();
            let first = world.get::<WorldCamera>(holder).is_some();
            assert_eq!(first, view == Perspective::First);
            assert!(session.parts() > 4);
        }
        session.0.world_mut().entity_mut(own).remove::<Carrying>();
        session.0.update();
        session.0.update();
        assert!(session.0.world().resource::<Arms>().0.is_none());
        assert_eq!(session.parts(), 0);
    }

    /// Lines of sight find living and dead animals, but nothing inside a trap.
    #[test]
    fn sight_meets_the_nearest_animal() {
        use bevy::ecs::system::RunSystemOnce;
        let mut session = Harness::zoo();
        for (east, act) in [
            (3., AnimalAct::Held),
            (5., AnimalAct::Dead),
            (7., AnimalAct::Idle),
        ] {
            session.rabbit(east, act);
        }
        let origin = Harness::pose().position + DVec3::Y * 0.1;
        for (dir, max_dist, expected) in [
            (DVec3::X, 9., Some(true)),
            (DVec3::X, 4., None),
            (DVec3::Z, 9., None),
        ] {
            let sight = Ray {
                origin,
                dir,
                max_dist,
            };
            let world = session.0.world_mut();
            let look =
                move |quarry: Quarry<'_, '_>,
                      content: Res<'_, ClientContent>| {
                    quarry
                        .nearest(&content.0.animals, &sight, |act| {
                            act != AnimalAct::Held
                        })
                        .map(|(_, it)| it.dead)
                };
            assert_eq!(world.run_system_once(look).unwrap(), expected);
        }
    }
}
