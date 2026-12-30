//! Turn the shafts, gears and sails of the loaded land, and let them be heard.
//!
//! The server only tells how fast each network turns. All parts of one share a single angle
//! here, so that teeth keep meeting gaps however long they run.
use std::{f64::consts::TAU, sync::Arc, time::Duration};

use bevy::{
    ecs::system::SystemParam,
    math::DVec3,
    mesh::MeshTag,
    platform::collections::{HashMap, HashSet},
    prelude::*,
    time::common_conditions::on_timer,
};
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockDef, BlockId, BlockModel, BlockPos, Content, Face, Labor, PartKind,
    PowerPart, RenderLayer, Task, Trouble, approach,
};
use voxelith_mesh::ChunkMeshData;
use voxelith_protocol::{
    EngineState, EngineView, MillView, Noise, ShaftPace, ShaftPart, ShaftParts,
    WorldNoise,
};

use crate::{
    AppState, ClientAssets, ClientContent, ClientLight, ClientSet, ClientState,
    Motion, Paused,
    atlas::AtlasLayout,
    render::{RenderOrigin, Terrain},
    session::SessionResources,
};

pub(crate) struct ShaftPlugin;

impl Plugin for ShaftPlugin {
    /// Take over what the server has sent, and turn everything after the origin has settled.
    fn build(&self, app: &mut App) {
        app.add_message::<Rumble>()
            .session_resource::<Shafts>()
            .add_systems(
                Update,
                (
                    Shafts::follow,
                    Shafts::draw.run_if(resource_exists::<Terrain>),
                    Shafts::turn.run_if(not(Paused::is_paused)),
                    (Turning::place, HelveArm::swing),
                    Rumble::listen
                        .run_if(not(Paused::is_paused))
                        .run_if(on_timer(Rumble::PAUSE)),
                )
                    .chain()
                    .in_set(ClientSet::Present)
                    .run_if(in_state(ClientState::Playing)),
            );
    }
}

/// All parts that the server has told about.
#[derive(Resource, Default)]
pub(crate) struct Shafts {
    /// The replica of each part, and its place in there.
    places: HashMap<BlockPos, (Entity, usize)>,
    wheels: HashMap<u32, Wheel>,
    /// What stands for each replica on the screen.
    drawn: HashMap<Entity, Vec<Entity>>,
    /// Replicas without anything on the screen yet.
    fresh: HashSet<Entity>,
    /// One mesh for each model.
    meshes: HashMap<usize, Handle<Mesh>>,
}

/// How far a network has turned.
#[derive(Default)]
struct Wheel {
    rpm: f32,
    /// The angle of a part with a turn of one, in radians. It never wraps, because the gears
    /// turn at all kinds of ratios.
    angle: f64,
    strained: bool,
}

/// Something that turns on the screen.
#[derive(Component, TypedBuilder)]
struct Turning {
    network: u32,
    pos: BlockPos,
    /// Lays the model, whose shaft runs from the north to the south, along its own.
    lay: Quat,
    axis: Vec3,
    /// The speed as a multiple of that of the network.
    turn: f32,
}

impl Shafts {
    /// How quickly the speed on the screen follows the reports.
    const EASE: f32 = 0.4;

    /// Take over new and changed networks, and forget those that are gone.
    fn follow(
        mut commands: Commands<'_, '_>,
        mut shafts: ResMut<'_, Self>,
        changed: Query<'_, '_, (Entity, &ShaftParts), Changed<ShaftParts>>,
        mut gone: RemovedComponents<'_, '_, ShaftParts>,
    ) {
        let left: Vec<_> = gone.read().collect();
        if left.is_empty() && changed.is_empty() {
            return;
        }
        let shafts = &mut *shafts;
        let old = left.into_iter().chain(changed.iter().map(|it| it.0));
        // Whatever is new has nothing to forget.
        let old: HashSet<_> =
            old.filter(|it| shafts.drawn.contains_key(it)).collect();
        for replica in &old {
            for it in shafts.drawn.remove(replica).into_iter().flatten() {
                commands.entity(it).despawn();
            }
        }
        if !old.is_empty() {
            shafts.places.retain(|_, place| !old.contains(&place.0));
        }
        for (replica, news) in &changed {
            shafts.wheels.entry(news.network).or_default();
            shafts.fresh.insert(replica);
            shafts.drawn.entry(replica).or_default();
            for (place, part) in news.parts.iter().enumerate() {
                shafts.places.insert(part.pos, (replica, place));
            }
        }
    }

    /// Put models up for new networks.
    fn draw(
        mut commands: Commands<'_, '_>,
        mut shafts: ResMut<'_, Self>,
        replicas: Query<'_, '_, &ShaftParts>,
        (content, assets, terrain): (
            Res<'_, ClientContent>,
            Res<'_, ClientAssets>,
            Res<'_, Terrain>,
        ),
        mut meshes: ResMut<'_, Assets<Mesh>>,
    ) {
        if shafts.fresh.is_empty() {
            return;
        }
        let shafts = &mut *shafts;
        let known = &mut shafts.meshes;
        // Many parts share a model.
        let mut look = |model: &Arc<BlockModel>| {
            let key = Arc::as_ptr(model).addr();
            let mesh = known.entry(key);
            let mesh =
                mesh.or_insert_with(|| meshes.add(Self::mesh(model, &assets)));
            (
                DespawnOnExit(AppState::Session),
                Mesh3d(mesh.clone()),
                MeshTag::default(),
                Transform::default(),
            )
        };
        for replica in shafts.fresh.drain() {
            let Ok(news) = replicas.get(replica) else {
                continue;
            };
            let mut drawn = Vec::with_capacity(news.parts.len());
            let mut show = |mut entity: EntityCommands<'_>| {
                terrain.bind(&mut entity, RenderLayer::Foliage, false);
                drawn.push(entity.id());
            };
            for part in &news.parts {
                let power = &content.0.power;
                if let Some(model) = power.arm(part.block) {
                    let arm = HelveArm::new(news.network, part, &content.0);
                    show(commands.spawn((look(model), arm)));
                }
                let known = power.part(part.block);
                let Some((known, model)) = known.zip(power.model(part.block))
                else {
                    continue;
                };
                for turning in Turning::of(news.network, part, known) {
                    show(commands.spawn((look(model), turning)));
                }
            }
            shafts.drawn.insert(replica, drawn);
        }
    }

    /// Build a model around the middle of its block.
    fn mesh(model: &BlockModel, assets: &ClientAssets) -> Mesh {
        let mut data = ChunkMeshData::default();
        data.push_cards(model, |texture| assets.atlas.uv(texture));
        for axis in data.positions.iter_mut().flatten() {
            *axis -= 0.5;
        }
        Terrain::mesh(data)
    }

    /// Add what turns inside a block to its item, where it stands still. A frame shows two of
    /// its bevel gears.
    pub(crate) fn rest(
        mesh: &mut ChunkMeshData,
        block: BlockId,
        content: &Content,
        atlas: &AtlasLayout,
    ) {
        let power = &content.power;
        let Some((known, model)) = power.part(block).zip(power.model(block))
        else {
            return;
        };
        let part = ShaftPart::builder()
            .pos(BlockPos(IVec3::ZERO))
            .block(block)
            .turn(1.)
            .sides(1 << Face::Up as u8 | 1 << Face::South as u8);
        for turning in Turning::of(0, &part.build(), known) {
            let first = mesh.positions.len();
            mesh.push_cards(model, |texture| atlas.uv(texture));
            for at in mesh.positions.iter_mut().skip(first) {
                let way = turning.lay * (Vec3::from(*at) - 0.5);
                *at = (way + 0.5).to_array();
            }
        }
    }

    /// Let every network go on turning.
    fn turn(
        mut shafts: ResMut<'_, Self>,
        time: Res<'_, Time>,
        replicas: Query<'_, '_, (&ShaftParts, &ShaftPace)>,
    ) {
        if shafts.wheels.is_empty() {
            return;
        }
        let seconds = time.delta_secs();
        // All columns of a network tell the same speed.
        let mut paces = HashMap::new();
        for (parts, pace) in &replicas {
            paces.insert(parts.network, pace);
        }
        shafts.wheels.retain(|network, wheel| {
            let Some(pace) = paces.get(network) else {
                return false;
            };
            wheel.rpm += (pace.rpm - wheel.rpm) * approach(seconds, Self::EASE);
            wheel.angle += f64::from(wheel.rpm * seconds) * TAU / 60.;
            wheel.strained = pace.trouble.is_some_and(|it| !it.holds());
            true
        });
    }
}

impl Turning {
    /// So many teeth of a bevel gear fit into a whole turn.
    const BEVELS: f32 = 12.;

    /// List what turns inside one part. A frame has a bevel gear for each of its shafts.
    fn of(network: u32, part: &ShaftPart, known: &PowerPart) -> Vec<Self> {
        let at = |face: Face, turn: f32, ahead: f32| {
            let axis = face.normal().as_vec3().abs();
            let lay = Self::lay(face) * Quat::from_rotation_z(ahead);
            Self::builder()
                .network(network)
                .pos(part.pos)
                .lay(lay)
                .axis(axis)
                .turn(turn)
                .build()
        };
        if known.kind != PartKind::Bevel {
            return vec![at(known.front, part.turn, 0.)];
        }
        let sides = Face::ALL.into_iter();
        let sides = sides.filter(|&it| part.sides & 1 << it as u8 != 0);
        let first = part.from.unwrap_or(Face::Up);
        sides
            .map(|side| {
                let turn = known.turn_at(part.turn, Some(first), side);
                // The teeth of the others go into the gaps of the first one.
                let half = std::f32::consts::PI / Self::BEVELS;
                at(side, turn, if side == first { 0. } else { half })
            })
            .collect()
    }

    /// Turn the north of a model to a side.
    fn lay(face: Face) -> Quat {
        use std::f32::consts::{FRAC_PI_2, PI};
        match face {
            Face::North => Quat::IDENTITY,
            Face::South => Quat::from_rotation_y(PI),
            Face::East => Quat::from_rotation_y(-FRAC_PI_2),
            Face::West => Quat::from_rotation_y(FRAC_PI_2),
            Face::Up => Quat::from_rotation_x(FRAC_PI_2),
            Face::Down => Quat::from_rotation_x(-FRAC_PI_2),
        }
    }

    /// Show everything at the present angle and in the present light. What bears too much
    /// trembles.
    fn place(
        shafts: Res<'_, Shafts>,
        (origin, light): (Res<'_, RenderOrigin>, Res<'_, ClientLight>),
        time: Res<'_, Time>,
        mut all: Query<'_, '_, (&Self, &mut Transform, &mut MeshTag)>,
    ) {
        /// How far, in blocks, and how often in a second.
        const TREMBLE: (f32, f32) = (0.012, 90.);
        let (far, fast) = TREMBLE;
        let sway = (time.elapsed_secs_wrapped() * fast).sin() * far;
        for (it, mut place, mut level) in &mut all {
            let Some(wheel) = shafts.wheels.get(&it.network) else {
                continue;
            };
            let angle = (wheel.angle * f64::from(it.turn)).rem_euclid(TAU);
            let turned = Quat::from_axis_angle(it.axis, angle as f32) * it.lay;
            let middle = it.pos.0.as_dvec3() + DVec3::splat(0.5);
            let mut at = origin.relative(middle);
            if wheel.strained {
                at += (Vec3::ONE - it.axis) * sway;
            }
            place.set_if_neq(
                Transform::from_translation(at).with_rotation(turned),
            );
            level.set_if_neq(MeshTag::new(light.sample(it.pos).into()));
        }
    }
}

/// The long arm of a helve hammer, which the cams of its shaft lift and let go.
#[derive(Component, TypedBuilder)]
struct HelveArm {
    network: u32,
    pos: BlockPos,
    /// Turns the model, which looks to the north, the way that the block looks.
    lay: Quat,
    /// The anvil that it hits.
    anvil: BlockPos,
    /// The speed of its shaft as a multiple of that of the network.
    turn: f32,
    cams: f32,
    /// The angle of the network at the last blow, in radians.
    #[builder(default)]
    struck: f64,
    /// How high it is, from the anvil to the highest point.
    #[builder(default = 1.)]
    lift: f32,
}

impl HelveArm {
    /// Where the arm turns within its block, from the middle and in blocks.
    const PIVOT: Vec3 = Vec3::new(0., 9. / 16., 6. / 16.);
    /// How far a cam lifts the arm, in radians.
    const HIGHEST: f32 = 0.35;
    /// The share of the time between two blows in which it goes up. The rest is the fall.
    const RISE: f32 = 0.84;
    /// How quickly it comes to rest without any work.
    const EASE: f32 = 0.25;

    /// Look at a part with an arm.
    fn new(network: u32, part: &ShaftPart, content: &Content) -> Self {
        let ahead = content.blocks.def(part.block).and_then(BlockDef::facing);
        let ahead = Face::from(ahead.unwrap_or_default());
        let cams = content.power.machine(part.block).map(|it| it.task);
        let cams = match cams {
            Some(Task::Beats { cams, .. }) => cams,
            _ => 1.,
        };
        Self::builder()
            .network(network)
            .pos(part.pos)
            .lay(Turning::lay(ahead))
            .anvil(BlockPos(part.pos.0 + ahead.normal()))
            .turn(part.turn.abs())
            .cams(cams)
            .build()
    }

    /// Tell how high the arm is at some share of the time from one blow to the next.
    fn height(share: f32) -> f32 {
        if share < Self::RISE {
            let up = share / Self::RISE;
            // It leaves the anvil and comes to a stop without a jerk.
            up * up * (3. - 2. * up)
        } else {
            let down = (share - Self::RISE) / (1. - Self::RISE);
            1. - down * down
        }
    }

    /// Move every arm along with its shaft. Each blow that the server tells about begins the
    /// next stroke, and an arm without any work rests in the air.
    fn swing(
        shafts: Res<'_, Shafts>,
        (origin, light): (Res<'_, RenderOrigin>, Res<'_, ClientLight>),
        time: Res<'_, Time>,
        train: Drivetrain<'_, '_>,
        mut noises: MessageReader<'_, '_, WorldNoise>,
        mut all: Query<'_, '_, (&mut Self, &mut Transform, &mut MeshTag)>,
    ) {
        let blows = noises.read().filter(|it| it.noise == Noise::Helve);
        let blows: Vec<_> =
            blows.map(|it| it.position - DVec3::Y * 0.5).collect();
        for (mut arm, mut place, mut level) in &mut all {
            let Some(wheel) = shafts.wheels.get(&arm.network) else {
                continue;
            };
            // Another hammer can beat on the same anvil from another side.
            let side = (arm.pos.0 - arm.anvil.0).as_dvec3();
            let middle = arm.anvil.0.as_dvec3() + DVec3::splat(0.5);
            let own = |it: &DVec3| {
                BlockPos::from(*it) == arm.anvil
                    && (it - middle).dot(side) > Noise::SIDE / 2.
            };
            if blows.iter().any(own) {
                arm.struck = wheel.angle;
            }
            let news = train.at(arm.pos).and_then(|it| it.engine);
            if news == Some(EngineState::Working) {
                let turned = (wheel.angle - arm.struck).abs();
                let strokes = turned * f64::from(arm.turn * arm.cams) / TAU;
                arm.lift = Self::height(strokes.fract() as f32);
            } else {
                let ease = approach(time.delta_secs(), Self::EASE);
                arm.lift += (1. - arm.lift) * ease;
            }
            let swing = Quat::from_rotation_x(Self::HIGHEST * arm.lift);
            let middle = arm.pos.0.as_dvec3() + DVec3::splat(0.5);
            let hung = arm.lay * (Self::PIVOT - swing * Self::PIVOT);
            let at = origin.relative(middle) + hung;
            place.set_if_neq(
                Transform::from_translation(at).with_rotation(arm.lay * swing),
            );
            level.set_if_neq(MeshTag::new(light.sample(arm.pos).into()));
        }
    }
}

/// What the crosshair and the ears know about shafts.
#[derive(SystemParam)]
pub(crate) struct Drivetrain<'w, 's> {
    shafts: Res<'w, Shafts>,
    replicas: Query<'w, 's, (&'static ShaftParts, &'static ShaftPace)>,
}

/// What there is to know about one part, rounded like the server does.
#[derive(Clone, Copy, Debug, PartialEq, TypedBuilder)]
pub(crate) struct ShaftNews {
    pub(crate) block: BlockId,
    pub(crate) rpm: f32,
    /// In percent of what the part stands.
    pub(crate) strain: u8,
    #[builder(default)]
    pub(crate) trouble: Option<Trouble>,
    #[builder(default)]
    pub(crate) mill: Option<MillView>,
    #[builder(default)]
    pub(crate) engine: Option<EngineState>,
}

impl Drivetrain<'_, '_> {
    /// Tell how the part in a cell turns, if there is one.
    pub(crate) fn at(&self, pos: BlockPos) -> Option<ShaftNews> {
        let &(replica, place) = self.shafts.places.get(&pos)?;
        let (parts, pace) = self.replicas.get(replica).ok()?;
        let part = parts.parts.get(place)?;
        let engine = pace.engines.iter().find(|it| it.pos == pos);
        Some(
            ShaftNews::builder()
                .block(part.block)
                .rpm(pace.rpm * part.turn.abs())
                .strain(pace.strain.get(place).copied().unwrap_or_default())
                .trouble(pace.trouble)
                .mill(pace.mills.iter().find(|it| it.pos == pos).copied())
                .engine(engine.map(|it| it.state))
                .build(),
        )
    }
}

/// Something turns or burns loudly here, which every client hears by itself.
#[derive(Message)]
pub(crate) struct Rumble {
    /// The name of its recording.
    pub(crate) sound: &'static str,
    pub(crate) at: DVec3,
}

impl Rumble {
    const TURN: &str = "mill-turn";
    const CREAK: &str = "shaft-creak";
    /// A furnace that burns, which turns nothing at all.
    pub(crate) const ROAR: &str = "bloomery-roar";
    /// A little shorter than a recording, so that they run into each other.
    const PAUSE: Duration = Duration::from_millis(1500);
    /// How far the ear looks for machines.
    const REACH: f64 = 24.;
    /// Slower mills turn without a sound.
    const LOUD: f32 = 2.;

    /// Name the recording of a machine at work.
    fn work(labor: Labor) -> Option<&'static str> {
        match labor {
            Labor::Grind => Some("mill-grind"),
            Labor::Saw => Some("mill-saw"),
            // The server tells about every blow.
            Labor::Hammer => None,
        }
    }

    /// Let the nearest machine of each kind be heard, the nearest mill, and whatever is about
    /// to break.
    fn listen(
        train: Drivetrain<'_, '_>,
        content: Res<'_, ClientContent>,
        motion: Res<'_, Motion>,
        mut rumbles: MessageWriter<'_, Self>,
    ) {
        let ear = motion.pose.eye();
        let mut nearest = HashMap::<&'static str, (f64, DVec3)>::new();
        let mut hear = |sound, pos: BlockPos| {
            let at = pos.0.as_dvec3() + 0.5;
            let far = at.distance(ear);
            let known = nearest.get(sound).is_none_or(|it| far < it.0);
            if far < Self::REACH && known {
                nearest.insert(sound, (far, at));
            }
        };
        for (parts, pace) in &train.replicas {
            let engines = pace
                .engines
                .iter()
                .filter(|it| it.state == EngineState::Working && pace.rpm > 0.);
            for &EngineView { pos, .. } in engines {
                let place = train.shafts.places.get(&pos);
                let part = place.and_then(|&(_, at)| parts.parts.get(at));
                let power = &content.0.power;
                let machine = part.and_then(|it| power.machine(it.block));
                if let Some(sound) = machine.and_then(|it| Self::work(it.labor))
                {
                    hear(sound, pos);
                }
            }
            let trouble = pace.trouble.filter(|it| !it.holds());
            if let Some(at) = trouble.and_then(Trouble::place) {
                hear(Self::CREAK, at);
            }
            if pace.rpm > Self::LOUD {
                for mill in &pace.mills {
                    hear(Self::TURN, mill.pos);
                }
            }
        }
        rumbles.write_batch(
            nearest
                .into_iter()
                .map(|(sound, (_, at))| Self { sound, at }),
        );
    }
}

#[cfg(test)]
mod tests {
    use bevy::time::TimeUpdateStrategy;
    use voxelith_core::WindSite;

    impl Rumble {
        /// List all recordings, which the pack has to have.
        pub(crate) fn sounds() -> [&'static str; 5] {
            let work = [Labor::Grind, Labor::Saw].map(Self::work);
            let [grind, saw] = work.map(Option::unwrap);
            [grind, saw, Self::TURN, Self::CREAK, Self::ROAR]
        }
    }

    use super::*;
    use crate::{
        hud::selection::SelectionPanel, interaction::Aim, tests::Harness,
    };

    /// A mill of a few parts, as the server would tell about it.
    struct Bench {
        session: Harness,
        replica: Entity,
    }

    impl Bench {
        const HUB: IVec3 = IVec3::new(8, 40, 8);

        /// Tell a client about a hub, a frame of bevel gears, a large gear and its pinion.
        fn new() -> Self {
            let mut session = Harness::bundled(None);
            let content = &session.0.world().resource::<ClientContent>().0;
            let id = |code: &str| {
                content.blocks.id(&format!("base:{code}")).expect(code)
            };
            let part = |at: [i32; 3], code: &str, turn: f32| {
                let pos = BlockPos(Self::HUB + IVec3::from(at));
                let part = ShaftPart::builder().pos(pos).block(id(code));
                part.turn(turn).from(None).sides(0).build()
            };
            let mut frame = part([0, 0, -1], "angle-gear", 1.);
            frame.from = Some(Face::South);
            frame.sides = 1 << Face::South as u8 | 1 << Face::Down as u8;
            let parts = vec![
                part([0, 0, 0], "windmill-rotor-8", 1.),
                frame,
                part([0, -1, -1], "large-gear-upright", 1.),
                part([2, -1, -1], "pinion-upright", -PowerPart::RATIO),
                part([2, -2, -1], "millstone", -PowerPart::RATIO),
            ];
            let site = WindSite::builder().height(170).open(0.4).coast(0.);
            let mill = MillView::builder().pos(parts[0].pos).wind(5.25);
            let pace = ShaftPace::builder()
                .rpm(10.)
                .strain(vec![30, 30, 30, 5, 5])
                .trouble(None)
                .mills(vec![
                    mill.site(site.crowd(0).roofed(false).build()).build(),
                ])
                .engines(vec![EngineView {
                    pos: parts[4].pos,
                    state: EngineState::Working,
                }]);
            let news = (ShaftParts { network: 7, parts }, pace.build());
            let replica = session.0.world_mut().spawn(news).id();
            let step = Duration::from_millis(50);
            session
                .0
                .insert_resource(TimeUpdateStrategy::ManualDuration(step));
            session.0.update();
            session.0.update();
            Self { session, replica }
        }

        /// Read the angle of the network.
        fn angle(&self) -> f64 {
            let shafts = self.session.0.world().resource::<Shafts>();
            shafts.wheels.get(&7).map_or(0., |it| it.angle)
        }

        /// Read where everything on the screen points.
        fn places(&mut self) -> Vec<(BlockPos, Transform)> {
            let world = self.session.0.world_mut();
            let mut all = world.query::<(&Turning, &Transform)>();
            all.iter(world).map(|(it, at)| (it.pos, *at)).collect()
        }

        /// Read the label for a part.
        fn label(
            &mut self,
            aim: impl Fn(BlockPos) -> Aim,
            at: usize,
        ) -> String {
            let world = self.session.0.world_mut();
            let mut parts = world.query::<&ShaftParts>();
            let pos = parts.single(world).unwrap().parts[at].pos;
            world.insert_resource(crate::i18n::Lang::bundled());
            world.resource_mut::<crate::Settings>().language = "zh_cn".into();
            world.insert_resource(aim(pos));
            self.session.0.update();
            SelectionPanel::shown(&mut self.session.0)
        }
    }

    /// An arm rests in the air without any work. With some it goes up and comes down again
    /// three times in a turn, and meets the anvil when the server says so.
    #[test]
    fn helve_hammers_swing_with_their_shaft() {
        let mut session = Harness::bundled(None);
        let world = session.0.world_mut();
        let content = &world.resource::<ClientContent>().0;
        let block = content.blocks.id("base:helve-hammer").unwrap();
        let pos = BlockPos(Bench::HUB);
        let part = ShaftPart::builder().pos(pos).block(block).turn(1.);
        let parts = vec![part.sides(0).build()];
        let pace = |state| {
            let engine = EngineView { pos, state };
            let pace = ShaftPace::builder().rpm(10.).strain(vec![50]);
            pace.mills(Vec::new()).engines(vec![engine]).build()
        };
        let news = (ShaftParts { network: 3, parts }, pace(EngineState::Idle));
        let replica = world.spawn(news).id();
        let step = Duration::from_millis(50);
        session
            .0
            .insert_resource(TimeUpdateStrategy::ManualDuration(step));
        let lift = |session: &mut Harness| {
            session.0.update();
            let world = session.0.world_mut();
            let mut arms = world.query::<&HelveArm>();
            arms.single(world).unwrap().lift
        };
        session.0.update();
        for _ in 0..60 {
            assert!(lift(&mut session) > 0.99);
        }
        // Its head hangs over the anvil to the north of it, and never in front of the post.
        let world = session.0.world_mut();
        let mut arms = world.query_filtered::<&Transform, With<HelveArm>>();
        let place = *arms.single(world).unwrap();
        let head = place.transform_point(Vec3::new(0., 0.5, -1.));
        let hinge = place.transform_point(HelveArm::PIVOT);
        assert!(head.y > hinge.y + 0.3 && head.z < hinge.z - 1., "{head}");
        *world.get_mut::<ShaftPace>(replica).unwrap() =
            pace(EngineState::Working);
        let side = DVec3::Z * Noise::SIDE;
        let ahead = pos.0.as_dvec3() + DVec3::new(0.5, 1., -0.5);
        let mut heights = Vec::new();
        for tick in 0..120 {
            // Ten turns in a minute and three cams give a blow every two seconds.
            if tick % 40 == 0 {
                session.0.world_mut().write_message(WorldNoise {
                    noise: Noise::Helve,
                    position: ahead + side,
                });
            }
            // One from the far side of the anvil has a pace of its own.
            if tick % 40 == 25 {
                session.0.world_mut().write_message(WorldNoise {
                    noise: Noise::Helve,
                    position: ahead - side,
                });
            }
            heights.push(lift(&mut session));
        }
        for blow in heights.chunks(40) {
            assert!(blow[0] < 0.05 && blow[39] < 0.45, "{blow:?}");
            assert!(blow[30] > 0.9, "{blow:?}");
        }
    }

    /// Everything turns about its own axis at its own pace, and a tooth always meets a gap.
    #[test]
    fn gears_stay_in_step() {
        let mut bench = Bench::new();
        // The frame has two gears, and everything else a single model.
        assert_eq!(bench.places().len(), 6);
        for _ in 0..200 {
            bench.session.0.update();
        }
        let angle = bench.angle();
        assert!((9. ..11.).contains(&angle), "{angle}");
        let turned = |bench: &mut Bench, at: IVec3| {
            let pos = BlockPos(Bench::HUB + at);
            let all = bench.places();
            all.iter().find(|it| it.0 == pos).unwrap().1.rotation
        };
        // Teeth lie at every 8.18 and every 45 degrees, half of one apart where they meet.
        let gear = turned(&mut bench, IVec3::new(0, -1, -1)) * Vec3::X;
        let pinion = turned(&mut bench, IVec3::new(2, -1, -1)) * Vec3::X;
        let angle = |way: Vec3| way.x.atan2(way.z);
        let phase = |angle: f32, teeth: f32| {
            (angle * teeth / std::f32::consts::TAU).rem_euclid(1.)
        };
        // Seen from the point of contact, both rims move the same way.
        let sum = phase(angle(gear), 44.) + phase(angle(pinion), 8.);
        let rest = (sum + 0.01).rem_euclid(1.);
        assert!(rest < 0.03, "{rest}");
        // Both turn about the upright axis.
        assert!(gear.y.abs() < 1e-4 && pinion.y.abs() < 1e-4);
        // Whatever the server takes away is gone from the screen as well.
        let replica = bench.replica;
        bench.session.0.world_mut().despawn(replica);
        bench.session.0.update();
        bench.session.0.update();
        assert!(bench.places().is_empty());
        let shafts = bench.session.0.world().resource::<Shafts>();
        assert!(shafts.places.is_empty() && shafts.wheels.is_empty());
    }

    /// Every part that only turns in the world can be seen in a hand and on the ground as well.
    #[test]
    fn items_show_what_turns() {
        let mut session = Harness::bundled(None);
        session.0.update();
        let world = session.0.world();
        let content = &world.resource::<ClientContent>().0;
        let atlas = &world.resource::<ClientAssets>().atlas;
        let clear = ["axle", "pinion", "large-gear", "windmill-rotor"];
        for code in clear.into_iter().chain(["millstone", "angle-gear"]) {
            let block = content.blocks.id(&format!("base:{code}")).unwrap();
            let mut mesh = ChunkMeshData::default();
            Shafts::rest(&mut mesh, block, content, atlas);
            assert!(mesh.positions.len() > 12, "{code}");
            // Its middle stays that of the block, whichever way the shaft goes.
            let places = mesh.positions.iter().map(|&at| Vec3::from(at));
            let count = mesh.positions.len() as f32;
            let middle = places.sum::<Vec3>() / count;
            assert!(middle.distance(Vec3::splat(0.5)) < 0.5, "{code}");
        }
        let mut nothing = ChunkMeshData::default();
        let stone = content.blocks.id("base:granite").unwrap();
        Shafts::rest(&mut nothing, stone, content, atlas);
        assert!(nothing.positions.is_empty());
    }

    /// The nearest machine of each kind is heard, whichever way it faces, and only at work.
    #[test]
    fn machines_sound_like_their_work() {
        use bevy::ecs::system::RunSystemOnce;
        let mut bench = Bench::new();
        let world = bench.session.0.world_mut();
        let content = Arc::clone(&world.resource::<ClientContent>().0);
        let parts = world.get::<ShaftParts>(bench.replica).unwrap();
        let stone = parts.parts[4].pos;
        world.resource_mut::<Motion>().pose.position = stone.0.as_dvec3();
        for (code, state, sound) in [
            ("millstone-east", EngineState::Working, Some("mill-grind")),
            ("sawmill", EngineState::Working, Some("mill-saw")),
            ("sawmill-west", EngineState::Working, Some("mill-saw")),
            ("sawmill-west", EngineState::Slow, None),
            ("millstone", EngineState::Held, None),
        ] {
            let mut parts = world.get_mut::<ShaftParts>(bench.replica).unwrap();
            let block = content.blocks.id(&format!("base:{code}"));
            parts.parts[4].block = block.unwrap();
            let mut pace = world.get_mut::<ShaftPace>(bench.replica).unwrap();
            pace.engines[0].state = state;
            world.resource_mut::<Messages<Rumble>>().clear();
            world.run_system_once(Rumble::listen).unwrap();
            let mut heard = world.resource_mut::<Messages<Rumble>>();
            let heard: Vec<_> = heard.drain().map(|it| it.sound).collect();
            let work = heard.iter().find(|it| **it != Rumble::TURN);
            assert_eq!(work.copied(), sound, "{code} {state:?}");
            assert!(heard.contains(&Rumble::TURN));
        }
    }

    /// Whoever holds more sails reads how to put them up, and an empty hand how to take them
    /// down.
    #[test]
    fn hubs_answer_to_the_hand() {
        let mut bench = Bench::new();
        let world = bench.session.0.world_mut();
        let content = Arc::clone(&world.resource::<ClientContent>().0);
        let four = content.blocks.id("base:windmill-rotor-4").unwrap();
        let mut parts = world.get_mut::<ShaftParts>(bench.replica).unwrap();
        parts.parts[0].block = four;
        let sails = bench.session.stack("base:windmill-sail", 4);
        let aim = |pos| Aim::Station { pos, block: four };
        let hub = bench.label(aim, 0);
        assert!(hub.contains("空着手取出 风车帆 ×4"), "{hub}");
        // The empty main hand goes first, whatever the other one holds.
        bench.session.player().inventory.offhand = sails;
        let hub = bench.label(aim, 0);
        assert!(hub.contains("空着手取出 风车帆 ×4"), "{hub}");
        bench.session.player().inventory.hotbar[0] = sails;
        let hub = bench.label(aim, 0);
        assert!(hub.contains("按住右键放入 风车帆 ×4"), "{hub}");
    }

    /// The crosshair tells the speed, the load, the wind and what is wrong with the place.
    #[test]
    fn labels_tell_how_it_turns() {
        let mut bench = Bench::new();
        let gear = bench.label(Aim::Shaft, 2);
        assert_eq!(gear, "大齿轮 · 转速 10 转/分 · 受力 30%");
        let stone = bench.label(Aim::Shaft, 4);
        assert_eq!(stone, "动力石磨 · 转速 55 转/分 · 受力 5%");
        let hub = bench.label(Aim::Shaft, 0);
        let wind = "风速 5.2 米/秒 · 四周 60% 被挡住";
        let expected = format!("八帆风车 · {wind} · 转速 10 转/分 · 受力 30%");
        assert_eq!(hub, expected);
        let world = bench.session.0.world_mut();
        let mut pace = world.get_mut::<ShaftPace>(bench.replica).unwrap();
        pace.trouble = Some(Trouble::Braked);
        pace.rpm = 0.;
        let gear = bench.label(Aim::Shaft, 2);
        assert_eq!(gear, "大齿轮 · 停着 · 受力 30% · 刹着");
    }
}
