//! Turn the shafts, gears and sails of the loaded land, and let them be heard.
//!
//! The server only tells how fast each network turns. All parts of one share a single angle
//! here, so that teeth keep meeting gaps however long they run.
mod arms;
mod diagnosis;
mod strands;
mod streams;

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
    BlockId, BlockModel, BlockPos, Content, Face, Labor, Machine, PartKind,
    PowerPart, RenderLayer, Strap, Trouble, approach,
};
use voxelith_mesh::ChunkMeshData;
use voxelith_protocol::{
    EngineState, EngineView, MillView, Noise, ShaftBreak, ShaftPace, ShaftPart,
    ShaftParts, Welcome, WheelView,
};

use arms::{HelveArm, Slider};
pub(crate) use diagnosis::Diagnosis;
use strands::Strand;
use streams::Stream;

use crate::{
    AppState, ClientAssets, ClientContent, ClientLight, ClientSet, ClientState,
    Motion, Paused,
    atlas::AtlasLayout,
    hud::Notice,
    render::{RenderOrigin, Terrain},
    session::SessionResources,
};

pub(crate) struct ShaftPlugin;

impl Plugin for ShaftPlugin {
    /// Take over what the server has sent, and turn everything after the origin has settled.
    fn build(&self, app: &mut App) {
        app.add_message::<Rumble>()
            .session_resource::<Shafts>()
            .session_resource::<Diagnosis>()
            .add_systems(
                Update,
                (
                    Shafts::follow,
                    Shafts::watch,
                    Shafts::draw.run_if(resource_exists::<Terrain>),
                    (
                        (Shafts::remember, Shafts::forget).chain(),
                        Shafts::turn.run_if(not(Paused::is_paused)),
                    ),
                    (
                        Turning::place,
                        HelveArm::swing,
                        Slider::slide,
                        Strand::run,
                        Stream::fall,
                    ),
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
#[derive(Resource, Default, TypedBuilder)]
#[builder(field_defaults(default))]
pub(crate) struct Shafts {
    /// The replica of each part, and its place in there.
    places: HashMap<BlockPos, (Entity, usize)>,
    wheels: HashMap<u32, Wheel>,
    /// What stands for each replica on the screen.
    drawn: HashMap<Entity, Vec<Entity>>,
    /// Replicas without anything on the screen yet.
    fresh: HashSet<Entity>,
    /// One mesh for each model, and for each length of a strand.
    meshes: HashMap<(usize, u8), Handle<Mesh>>,
    /// What bears almost too much or more, in percent of what it stands. A strap counts for its
    /// pulleys.
    tense: HashMap<BlockPos, u8>,
    /// The pulleys whose strap slips.
    slipping: Vec<BlockPos>,
    /// The part that somebody has looked at last.
    last_seen: Option<BlockPos>,
    /// Whether the crosshair is on that part right now.
    looking: bool,
    /// What has broken nearby, the latest at the end.
    broken: Vec<Broken>,
    /// Nothing wears in this world.
    carefree: bool,
}

impl From<&Welcome> for Shafts {
    /// Follow the rules of the world.
    fn from(welcome: &Welcome) -> Self {
        Self::builder().carefree(!welcome.wear).build()
    }
}

impl Shafts {
    /// Tell whether mills need any care in this world.
    pub(crate) fn wears(&self) -> bool {
        !self.carefree
    }
}

/// Something that has broken, as far as this client has heard of it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Broken {
    pub(crate) news: ShaftBreak,
    /// When that was, in seconds since the start of the game.
    since: f32,
    /// It is missing, so that whoever puts it back has mended this.
    gone: bool,
}

/// How far a network has turned.
#[derive(Default)]
pub(crate) struct Wheel {
    rpm: f32,
    /// Whether everything goes the other way round than its numbers say, so that wheels follow
    /// their water.
    turns_back: bool,
    /// The angle of a part with a turn of one, in radians. It never wraps, because the gears
    /// turn at all kinds of ratios.
    angle: f64,
}

impl Wheel {
    /// Tell the angle of a part that turns so many times as fast, within a full turn.
    fn angle_at(&self, turn: f32) -> f64 {
        (self.angle * f64::from(turn)).rem_euclid(TAU)
    }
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
    /// From this percentage on a part shows that it bears a lot.
    const TENSE: u8 = 85;
    /// The handbook tells about a break for so many seconds, or until somebody mends it.
    const ALARM: f32 = 600.;
    /// So many breaks are worth remembering.
    const BREAKS: usize = 4;

    /// Note what breaks nearby, and what it was, and say so on the screen.
    fn remember(
        mut shafts: ResMut<'_, Self>,
        mut breaks: MessageReader<'_, '_, ShaftBreak>,
        mut notice: ResMut<'_, Notice>,
        time: Res<'_, Time>,
    ) {
        for news in breaks.read() {
            // It can be in land that this client knows nothing about.
            let mut around = news.witnesses().chain([&news.pos]);
            if !around.any(|it| shafts.places.contains_key(it)) {
                continue;
            }
            let key = match news.noise {
                Noise::Chain => "power.chain",
                Noise::Strip => "power.stripped",
                _ => "power.snapped",
            };
            let broken = Broken {
                news: news.clone(),
                since: time.elapsed_secs(),
                gone: false,
            };
            tracing::debug!("something broke: {broken:?}");
            if shafts.broken.len() >= Self::BREAKS {
                shafts.broken.remove(0);
            }
            shafts.broken.push(broken);
            // The handbook opens at whatever it was.
            let mut near = news.witnesses();
            let near = near.find(|it| shafts.places.contains_key(*it));
            let near = near.copied().unwrap_or(news.pos);
            shafts.last_seen = Some(near);
            notice.say(key);
        }
    }

    /// Forget what somebody has mended, and what is too long ago.
    fn forget(
        mut shafts: ResMut<'_, Self>,
        replicas: Query<'_, '_, &ShaftParts>,
        content: Res<'_, ClientContent>,
        time: Res<'_, Time>,
    ) {
        if shafts.broken.is_empty() {
            return;
        }
        let now = time.elapsed_secs();
        let power = &content.0.power;
        let mut broken = std::mem::take(&mut shafts.broken);
        broken.retain_mut(|it| {
            let news = &it.news;
            let part =
                shafts.places.get(&news.pos).and_then(|&(replica, at)| {
                    replicas.get(replica).ok()?.parts.get(at)
                });
            let network = |pos: &BlockPos| {
                let place = shafts.places.get(pos)?;
                Some(replicas.get(place.0).ok()?.network)
            };
            let own = network(&news.pos);
            let stands = part.is_some_and(|part| {
                let kind = power.part(news.block).map(|it| it.kind);
                match kind {
                    // A chain leaves its pulleys behind, which can carry another one since.
                    _ if news.noise == Noise::Chain => {
                        part.strap.is_some_and(|strap| {
                            let end = BlockPos(news.pos.0 + strap.way);
                            news.near.contains(&end)
                        })
                    },
                    // A storm only takes the sails of a hub.
                    Some(PartKind::Rotor(_)) => part.block == news.block,
                    // Whatever takes its place has to hold on to all that is left.
                    _ => {
                        let mut near = news.near.iter().filter_map(network);
                        near.all(|it| own == Some(it))
                    },
                }
            });
            let is_mended = it.gone && stands;
            it.gone = !stands;
            !is_mended && now - it.since < Self::ALARM
        });
        shafts.broken = broken;
    }

    /// List the pulleys whose strap slips.
    pub(crate) fn slipping(&self) -> impl Iterator<Item = BlockPos> {
        self.slipping.iter().copied()
    }

    /// Tell whether a remark on the screen is about something that has just broken.
    pub(crate) fn is_break(key: &str) -> bool {
        ["power.snapped", "power.stripped", "power.chain"].contains(&key)
    }

    /// Tell in the tag of a mesh how red a part glows.
    fn glow(&self, pos: BlockPos) -> u32 {
        /// The bits above both levels of the light.
        const SHIFT: u32 = 8;
        let level = match self.tense.get(&pos) {
            None => 0,
            Some(..=100) => 1,
            Some(_) => 3,
        };
        level << SHIFT
    }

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
        let mut look = |model: &Arc<BlockModel>, blocks: u8| {
            let key = (Arc::as_ptr(model).addr(), blocks);
            let mesh = known.entry(key);
            let mesh = mesh.or_insert_with(|| {
                meshes.add(Self::mesh(model, blocks, &assets))
            });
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
                    show(commands.spawn((look(model, 1), arm)));
                }
                if let Some(slide) = power.slide(part.block) {
                    let sliders =
                        Slider::all(news.network, part, slide, &content.0);
                    for slider in sliders {
                        show(commands.spawn((look(&slide.model, 1), slider)));
                    }
                }
                if let Some(model) = power.stream(part.block) {
                    let stream = Stream::new(part.pos);
                    show(commands.spawn((look(model, 1), stream)));
                }
                let known = power.part(part.block);
                let Some((known, model)) = known.zip(power.model(part.block))
                else {
                    continue;
                };
                for turning in Turning::of(news.network, part, known) {
                    show(commands.spawn((look(model, 1), turning)));
                }
                let straps = &content.0.straps;
                let kind = part.strap.and_then(|it| straps.kind(it.item));
                let Some((strap, kind)) = part.strap.zip(kind) else {
                    continue;
                };
                for ring in Turning::of(news.network, part, known) {
                    show(commands.spawn((look(&kind.ring, 1), ring)));
                }
                for strand in Strand::of(news.network, part, known.front, strap)
                {
                    let look = look(&kind.strand, strand.blocks());
                    show(commands.spawn((look, strand)));
                }
            }
            shafts.drawn.insert(replica, drawn);
        }
    }

    /// Build a model around the middle of its block, or so many of them in a row from the
    /// north to the south around the middle of all.
    fn mesh(model: &BlockModel, blocks: u8, assets: &ClientAssets) -> Mesh {
        let mut data = ChunkMeshData::default();
        for block in 0..blocks {
            let first = data.positions.len();
            data.push_cards(model, |texture| assets.atlas.uv(texture));
            for [x, y, z] in data.positions.iter_mut().skip(first) {
                *x -= 0.5;
                *y -= 0.5;
                *z += f32::from(block) - f32::from(blocks) / 2.;
            }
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
        content: Res<'_, ClientContent>,
        replicas: Query<'_, '_, (&ShaftParts, &ShaftPace)>,
    ) {
        if shafts.wheels.is_empty() {
            return;
        }
        let seconds = time.delta_secs();
        // All columns of a network tell the same speed.
        let mut paces = HashMap::new();
        let mut backwards = HashMap::new();
        shafts.tense.clear();
        shafts.slipping.clear();
        for (parts, pace) in &replicas {
            paces.insert(parts.network, pace);
            let back = Stream::turns_back(parts, pace, &content.0);
            backwards.extend(back.map(|back| (parts.network, back)));
            let own =
                parts.parts.iter().map(|it| it.pos).zip(pace.strain.iter());
            let own = own.map(|(pos, &share)| (pos, share));
            let links = pace.links.iter().map(|it| (it.pos, it.strain));
            for (pos, share) in own.chain(links) {
                if share >= Self::TENSE {
                    let known = shafts.tense.entry(pos).or_default();
                    *known = share.max(*known);
                }
            }
            let worst = pace.slipping.iter().copied();
            let storm = match pace.trouble {
                Some(Trouble::Storm(at)) => Some(at),
                _ => None,
            };
            let worst = worst.chain(storm).map(|pos| (pos, u8::MAX));
            shafts.tense.extend(worst);
            shafts.slipping.extend(&pace.slipping);
        }
        shafts.wheels.retain(|network, wheel| {
            let Some(pace) = paces.get(network) else {
                return false;
            };
            wheel.rpm += (pace.rpm - wheel.rpm) * approach(seconds, Self::EASE);
            if let Some(back) = backwards.get(network) {
                wheel.turns_back = *back;
            }
            let sense = if wheel.turns_back { -1. } else { 1. };
            wheel.angle += f64::from(wheel.rpm * seconds) * sense * TAU / 60.;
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
        if let PartKind::Gearbox { .. } = known.kind {
            // Each half of the shaft turns with a gear of its own.
            let sides = [known.front, known.front.opposite()];
            let turn = |side| known.turn_at(part.turn, part.from, side);
            return sides.map(|side| at(side, turn(side), 0.)).into();
        }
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
    /// trembles and glows, and nothing else does.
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
            let angle = wheel.angle_at(it.turn);
            let turned = Quat::from_axis_angle(it.axis, angle as f32) * it.lay;
            let middle = it.pos.0.as_dvec3() + DVec3::splat(0.5);
            let mut at = origin.relative(middle);
            if let Some(share) = shafts.tense.get(&it.pos) {
                // Before the limit it only shivers a little.
                let most = if *share <= 100 { 0.3 } else { 1. };
                at += (Vec3::ONE - it.axis) * sway * most;
            }
            place.set_if_neq(
                Transform::from_translation(at).with_rotation(turned),
            );
            level.set_if_neq(MeshTag::new(
                u32::from(light.sample(it.pos)) | shafts.glow(it.pos),
            ));
        }
    }
}

/// What the crosshair and the ears know about shafts.
#[derive(SystemParam)]
pub(crate) struct Drivetrain<'w, 's> {
    shafts: Res<'w, Shafts>,
    content: Res<'w, ClientContent>,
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
    pub(crate) wheel: Option<WheelView>,
    #[builder(default)]
    pub(crate) engine: Option<EngineState>,
    /// The speed of the shaft in front of a gearbox, where another one turns at the back.
    #[builder(default)]
    pub(crate) front: Option<f32>,
    #[builder(default)]
    pub(crate) strap: Option<Strap>,
    /// How much of what that stands goes through it, in percent.
    #[builder(default)]
    pub(crate) pull: u8,
    /// Whether that strap slips.
    #[builder(default)]
    pub(crate) slips: bool,
}

impl Drivetrain<'_, '_> {
    /// Tell how the part in a cell turns, if there is one.
    pub(crate) fn at(&self, pos: BlockPos) -> Option<ShaftNews> {
        let &(replica, place) = self.shafts.places.get(&pos)?;
        let (parts, pace) = self.replicas.get(replica).ok()?;
        let part = parts.parts.get(place)?;
        let engines = pace.engines.iter();
        // The highest part of a pump tells about all below it.
        let lifts = self.content.0.power.machine(part.block);
        let lifts = lifts.is_some_and(Machine::lifts);
        let engine = engines
            .filter(|it| {
                let up = it.pos.0 - pos.0;
                up == IVec3::ZERO || lifts && up.x == 0 && up.z == 0 && up.y > 0
            })
            .min_by_key(|it| it.pos.0.y);
        let link = pace.links.iter().find(|it| it.pos == pos);
        Some(
            ShaftNews::builder()
                .block(part.block)
                .rpm(pace.rpm * part.turn.abs())
                .strain(pace.strain.get(place).copied().unwrap_or_default())
                .trouble(pace.trouble)
                .mill(pace.mills.iter().find(|it| it.pos == pos).copied())
                .wheel(pace.wheel(pos).copied())
                .engine(engine.map(|it| it.state))
                .front(self.front(part, pace.rpm))
                .strap(part.strap)
                .pull(link.map_or(0, |it| it.strain))
                .slips(pace.slipping.contains(&pos))
                .build(),
        )
    }

    /// Look at the water of a wheel.
    pub(super) fn wheel(&self, pos: BlockPos) -> Option<&WheelView> {
        let &(replica, _) = self.shafts.places.get(&pos)?;
        self.replicas.get(replica).ok()?.1.wheel(pos)
    }

    /// Tell how fast the front of a gearbox turns.
    fn front(&self, part: &ShaftPart, rpm: f32) -> Option<f32> {
        let known = self.content.0.power.part(part.block)?;
        let gears = matches!(known.kind, PartKind::Gearbox { .. });
        let turn = known.turn_at(part.turn, part.from, known.front);
        gears.then_some(rpm * turn.abs())
    }

    /// Name the part that the crosshair is on.
    pub(crate) fn aimed(&self) -> Option<BlockPos> {
        self.shafts.last_seen.filter(|_| self.shafts.looking)
    }

    /// Look at the strap on a pulley.
    pub(crate) fn strap(&self, pos: BlockPos) -> Option<Strap> {
        let &(replica, place) = self.shafts.places.get(&pos)?;
        let (parts, _) = self.replicas.get(replica).ok()?;
        parts.parts.get(place)?.strap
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
    const SPLASH: &str = "water-wheel";
    const CREAK: &str = "shaft-creak";
    const SQUEAL: &str = "belt-squeal";
    /// A furnace that burns, which turns nothing at all.
    pub(crate) const ROAR: &str = "bloomery-roar";
    /// The same behind thick walls of bricks.
    pub(crate) const KILN: &str = "kiln-roar";
    /// A little shorter than a recording, so that they run into each other.
    pub(crate) const PAUSE: Duration = Duration::from_millis(1500);
    /// How far the ear looks for machines.
    const REACH: f64 = 24.;
    /// Slower mills turn without a sound.
    const LOUD: f32 = 2.;

    /// Name the recording of a machine at work. A saw on a crank goes up and down.
    fn work(labor: Labor, cranks: bool) -> Option<&'static str> {
        match labor {
            Labor::Grind => Some("mill-grind"),
            Labor::Saw if cranks => Some("frame-saw"),
            Labor::Saw => Some("mill-saw"),
            Labor::Crush => Some("crusher"),
            Labor::Press => Some("screw-press"),
            Labor::Blow => Some("mill-bellows"),
            Labor::Lift => Some("screw-pump"),
            Labor::Weave => Some("power-loom"),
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
                let sound = part.and_then(|it| {
                    let cranks = power.slide(it.block).is_some();
                    Self::work(power.machine(it.block)?.labor, cranks)
                });
                if let Some(sound) = sound {
                    hear(sound, pos);
                }
            }
            for &pos in &pace.slipping {
                hear(Self::SQUEAL, pos);
            }
            let creaks = |it: &Trouble| {
                matches!(
                    it,
                    Trouble::Strain(_) | Trouble::Taut(_) | Trouble::Storm(_)
                )
            };
            let trouble = pace.trouble.filter(creaks);
            if let Some(at) = trouble.and_then(Trouble::place) {
                hear(Self::CREAK, at);
            }
            // Dry bearings complain as soon as they turn, whatever they bear.
            for part in &parts.parts {
                let power = &content.0.power;
                if pace.rpm * part.turn.abs() > Self::LOUD
                    && power.mended(part.block).is_some()
                    && power
                        .part(part.block)
                        .is_some_and(|it| it.kind == PartKind::Bearing)
                {
                    hear(Self::CREAK, part.pos);
                }
            }
            if pace.rpm > Self::LOUD {
                for mill in &pace.mills {
                    hear(Self::TURN, mill.pos);
                }
                for wheel in pace.wheels.iter().filter(|it| it.kw > 0.) {
                    hear(Self::SPLASH, wheel.pos);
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
    use voxelith_core::{WaterFlaw, WaterSite, WindSite};
    use voxelith_protocol::{LinkView, WorldNoise};

    impl Rumble {
        /// List all recordings, which the pack has to have.
        pub(crate) fn sounds() -> [&'static str; 14] {
            let work = [
                (Labor::Grind, false),
                (Labor::Saw, false),
                (Labor::Saw, true),
                (Labor::Crush, true),
                (Labor::Press, false),
                (Labor::Blow, true),
                (Labor::Lift, false),
                (Labor::Weave, true),
            ];
            let work = work.map(|(labor, cranks)| Self::work(labor, cranks));
            let [grind, saw, frame, crush, press, blow, lift, weave] =
                work.map(Option::unwrap);
            let [turn, creak] = [Self::TURN, Self::CREAK];
            [
                grind,
                saw,
                frame,
                crush,
                press,
                blow,
                lift,
                weave,
                Self::SPLASH,
                turn,
                creak,
                Self::SQUEAL,
                Self::ROAR,
                Self::KILN,
            ]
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
                .gives(7.)
                .takes(1.)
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

        /// Read what the handbook says about the network.
        fn page(&mut self) -> Vec<String> {
            use bevy::ecs::system::RunSystemOnce;
            let world = self.session.0.world_mut();
            world.run_system_once(Diagnosis::update).unwrap();
            let lang = crate::i18n::Lang::bundled();
            let words = crate::i18n::Words {
                lang: &lang.0,
                code: "zh_cn",
            };
            let content = &world.resource::<ClientContent>().0;
            world.resource::<Diagnosis>().lines(content, words)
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

    /// Each stamp of a crusher rises together with the cam below it, whichever way it looks.
    #[test]
    fn crusher_cams_lift_their_stamps() {
        let mut session = Harness::bundled(None);
        let pos = BlockPos(Bench::HUB);
        for code in ["", "-east", "-south", "-west"] {
            let world = session.0.world_mut();
            let content = &world.resource::<ClientContent>().0;
            let block = format!("base:steel-crusher{code}");
            let block = content.blocks.id(&block).unwrap();
            let part = ShaftPart::builder().pos(pos).block(block).turn(1.);
            let parts = vec![part.sides(0).build()];
            let state = EngineState::Idle;
            let pace = ShaftPace::builder().rpm(0.).strain(vec![0]);
            let pace = pace.gives(0.).takes(0.).mills(Vec::new());
            let pace = pace.engines(vec![EngineView { pos, state }]).build();
            let parts = ShaftParts { network: 21, parts };
            let replica = world.spawn((parts, pace)).id();
            session.0.update();
            let mut shafts = session.0.world_mut().resource_mut::<Shafts>();
            let wheel = shafts.wheels.get_mut(&21).unwrap();
            wheel.angle = std::f64::consts::FRAC_PI_2;
            session.0.update();
            let world = session.0.world_mut();
            let mut cams = world.query_filtered::<&Transform, With<Turning>>();
            let cam = *cams.single(world).unwrap();
            let mut all = world.query_filtered::<&Transform, With<Slider>>();
            let stamps: Vec<_> = all.iter(world).copied().collect();
            let content = &world.resource::<ClientContent>().0;
            let power = &content.power;
            let axis = power.part(block).unwrap().front.normal().as_vec3();
            let middle = |corners: [Vec3; 4]| {
                corners.iter().sum::<Vec3>() / 4. - Vec3::splat(0.5)
            };
            // The wood of the only stamp in the model is on one side of the shaft.
            let slide = power.slide(block).unwrap();
            let wood = middle(slide.model.0[0].corners);
            let heights = stamps.iter().map(|stamp| {
                let side = (stamp.rotation * wood).dot(axis);
                let cards = power.model(block).unwrap().0.iter();
                let cards = cards.map(|it| cam.rotation * middle(it.corners));
                let own = cards.filter(|it| it.dot(axis) * side > 0.);
                let far = |a: &Vec3, b: &Vec3| a.y.abs().total_cmp(&b.y.abs());
                let lobe = own.max_by(far).unwrap().y;
                let height = stamp.translation.y - cam.translation.y;
                assert!(height * lobe > 0.02, "{code}: {height} {lobe}");
                height
            });
            let heights: Vec<_> = heights.collect();
            assert_eq!(heights.len(), 2);
            assert!((heights[0] + heights[1]).abs() < 1e-4, "{heights:?}");
            world.despawn(replica);
            session.0.update();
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
            pace.gives(7.)
                .takes(3.)
                .mills(Vec::new())
                .engines(vec![engine])
                .build()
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
        // It neither rises nor falls before the shaft is fast enough.
        for state in [EngineState::Idle, EngineState::Starting] {
            let world = session.0.world_mut();
            *world.get_mut::<ShaftPace>(replica).unwrap() = pace(state);
            for _ in 0..60 {
                assert!(lift(&mut session) > 0.99);
            }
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

    /// Two hammers whose cams sit half a stroke apart never move alike, even where nobody hears
    /// them.
    #[test]
    fn silent_hammers_take_turns() {
        let mut session = Harness::bundled(None);
        let world = session.0.world_mut();
        let content = &world.resource::<ClientContent>().0;
        let part = |x: i32, code: &str| {
            let block = content.blocks.id(&format!("base:{code}")).unwrap();
            let pos = BlockPos(Bench::HUB + IVec3::X * x);
            ShaftPart::builder()
                .pos(pos)
                .block(block)
                .turn(1.)
                .sides(0)
                .build()
        };
        let parts = vec![part(0, "helve-hammer"), part(1, "helve-hammer-late")];
        let engines = parts.iter().map(|it| EngineView {
            pos: it.pos,
            state: EngineState::Working,
        });
        let pace = ShaftPace::builder().rpm(10.).strain(vec![50; 2]);
        let pace = pace
            .gives(7.)
            .takes(3.)
            .mills(Vec::new())
            .engines(engines.collect())
            .build();
        world.spawn((ShaftParts { network: 3, parts }, pace));
        let step = Duration::from_millis(50);
        session
            .0
            .insert_resource(TimeUpdateStrategy::ManualDuration(step));
        // Ten turns in a minute and three cams bring each of them down every two seconds.
        let mut down = [Vec::new(), Vec::new()];
        let mut high = [0_f32; 2];
        for tick in 0..120 {
            session.0.update();
            let world = session.0.world_mut();
            let mut arms = world.query::<&HelveArm>();
            for arm in arms.iter(world) {
                let place = usize::from(arm.pos.0.x != Bench::HUB.x);
                high[place] = high[place].max(arm.lift);
                if arm.lift < 0.2 && down[place].last() != Some(&(tick - 1)) {
                    down[place].push(tick);
                } else if arm.lift < 0.2 {
                    *down[place].last_mut().unwrap() = tick;
                }
            }
        }
        assert!(high.iter().all(|it| *it > 0.95), "{high:?}");
        let mut blows: Vec<_> =
            down.iter().flatten().copied().collect::<Vec<i32>>();
        blows.sort_unstable();
        assert!(down.iter().all(|it| it.len() >= 2), "{down:?}");
        for pair in blows.windows(2) {
            let apart = pair[1] - pair[0];
            assert!((15..=25).contains(&apart), "{down:?}");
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
            ("screw-press", EngineState::Working, Some("screw-press")),
            ("mill-bellows", EngineState::Working, Some("mill-bellows")),
            ("screw-pump", EngineState::Working, Some("screw-pump")),
            ("sawmill-west", EngineState::Slow, None),
            ("millstone", EngineState::Held, None),
            ("millstone", EngineState::Starting, None),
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
        // A dry bearing creaks as long as it turns, without any load.
        for (code, rpm, creaks) in [
            ("bearing-dry", 10., true),
            ("bearing", 10., false),
            ("bearing-dry", 0., false),
        ] {
            let mut parts = world.get_mut::<ShaftParts>(bench.replica).unwrap();
            parts.parts[2].block =
                content.blocks.id(&format!("base:{code}")).unwrap();
            let mut pace = world.get_mut::<ShaftPace>(bench.replica).unwrap();
            pace.rpm = rpm;
            world.resource_mut::<Messages<Rumble>>().clear();
            world.run_system_once(Rumble::listen).unwrap();
            let mut heard = world.resource_mut::<Messages<Rumble>>();
            let heard = heard.drain().any(|it| it.sound == Rumble::CREAK);
            assert_eq!(heard, creaks, "{code} {rpm}");
        }
    }

    /// A wheel turns the way that its water pushes it, together with everything behind it, and
    /// only water from above falls from the channel.
    #[test]
    fn wheels_follow_their_water() {
        let mut bench = Bench::new();
        let content = &bench.session.0.world().resource::<ClientContent>().0;
        let wheel = content.blocks.id("base:water-wheel").unwrap();
        let pos = BlockPos(Bench::HUB);
        let part = |turn| ShaftPart::builder().pos(pos).block(wheel).turn(turn);
        // The shaft lies from the north to the south.
        for (top, over, turn) in [
            (IVec3::X, true, 1.),
            (IVec3::NEG_X, true, 1.),
            (IVec3::X, false, -1.),
        ] {
            let site = WaterSite::builder().over(over).top(Ok(top)).build();
            let world = bench.session.0.world_mut();
            let parts = vec![part(turn).sides(0).build()];
            let pace = ShaftPace::builder().rpm(10.).strain(vec![5]);
            let pace = pace.gives(3.).takes(0.).mills(Vec::new());
            let pace = pace.engines(Vec::new());
            let pace = pace.wheels(vec![WheelView { pos, kw: 3., site }]);
            let parts = ShaftParts { network: 9, parts };
            let replica = world.spawn((parts, pace.build())).id();
            for _ in 0..4 {
                bench.session.0.update();
            }
            let world = bench.session.0.world_mut();
            let angle = world.resource::<Shafts>().wheels[&9].angle_at(turn);
            let turned = Quat::from_rotation_z(angle as f32) * Vec3::Y;
            assert!(turned.dot(top.as_vec3()) > 0.01, "{top} {turned}");
            let mut streams = world
                .query_filtered::<(&Transform, &Visibility), With<Stream>>();
            let (at, shows) = streams.single(world).unwrap();
            assert_eq!(*shows == Visibility::Inherited, over);
            if over {
                let ahead = at.rotation * Vec3::NEG_Z;
                assert!(ahead.dot(top.as_vec3()) > 0.99, "{ahead}");
            }
            world.entity_mut(replica).despawn();
            bench.session.0.update();
        }
    }

    /// A wheel tells what its water gives and what costs it the most, worn parts tell what they
    /// need, and the page about the network gathers all of that.
    #[test]
    fn water_and_wear_are_explained() {
        let mut bench = Bench::new();
        let world = bench.session.0.world_mut();
        let content = Arc::clone(&world.resource::<ClientContent>().0);
        let id =
            |code: &str| content.blocks.id(&format!("base:{code}")).unwrap();
        let mut parts = world.get_mut::<ShaftParts>(bench.replica).unwrap();
        parts.parts[0].block = id("water-wheel");
        parts.parts[2].block = id("bearing-dry");
        let pos = parts.parts[0].pos;
        let site = WaterSite::builder().over(true).top(Ok(IVec3::X));
        let good = site.clone().build();
        let still = WaterSite::builder().over(false);
        for (site, kw, label, page) in [
            (good, 3., "上射，3.0 kW", None),
            (
                site.clone().sharers(2).build(),
                1.5,
                "2 座水车分一个进水口的水",
                Some("另挖一条渠"),
            ),
            (
                site.frozen(true).build(),
                0.,
                "进水口结冰了",
                Some("结冰了，要等开春"),
            ),
            (
                still.top(Err(WaterFlaw::Still)).build(),
                0.,
                "水是死的",
                Some("让水落下去"),
            ),
        ] {
            let world = bench.session.0.world_mut();
            let mut pace = world.get_mut::<ShaftPace>(bench.replica).unwrap();
            pace.mills.clear();
            pace.gives = kw * 1.125;
            pace.wheels = vec![WheelView { pos, kw, site }];
            let shown = bench.label(Aim::Shaft, 0);
            assert!(shown.contains(label), "{shown}");
            let lines = bench.page().join("\n");
            assert!(page.is_none_or(|it| lines.contains(it)), "{lines}");
            assert!(
                lines.contains("有 1 处要照看，先看缺油的轴承座"),
                "{lines}"
            );
            assert!(!lines.contains("没有风力"), "{lines}");
        }
        let dry = |pos| Aim::Station {
            pos,
            block: id("bearing-dry"),
        };
        // Both ends of a worn belt count as one, wherever they are.
        let world = bench.session.0.world_mut();
        let item = content.items.id("base:worn-leather-belt").unwrap();
        let way = IVec3::Y * 3;
        let belt = content.straps.strap(item, way);
        let back = content.straps.strap(item, -way);
        assert!(belt.is_some());
        let mut parts = world.get_mut::<ShaftParts>(bench.replica).unwrap();
        let [low, high] = [3, 4].map(|at| parts.parts[at].pos);
        parts.parts[3].strap = belt;
        parts.parts[4].strap = back;
        parts.parts[4].pos = BlockPos(low.0 + way);
        let lines = bench.page().join("\n");
        assert!(lines.contains("有 2 处要照看"), "{lines}");
        let world = bench.session.0.world_mut();
        let mut parts = world.get_mut::<ShaftParts>(bench.replica).unwrap();
        parts.parts[4].pos = high;
        for at in [3, 4] {
            parts.parts[at].strap = None;
        }
        let shown = bench.label(dry, 2);
        assert!(shown.contains("缺油的轴承座 · 缺油，白费力气"), "{shown}");
        assert!(!shown.contains("手拿"), "{shown}");
        // Nothing of that is an emergency, which would open the page by itself.
        let world = bench.session.0.world_mut();
        let place =
            world.get::<ShaftParts>(bench.replica).unwrap().parts[1].pos;
        let mut state =
            bevy::ecs::system::SystemState::<Drivetrain<'_, '_>>::new(world);
        assert!(!state.get(world).unwrap().ails(place));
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

    /// A gearbox tells both of its speeds and its gear, and only shifts at rest. A pulley tells
    /// what is around it.
    #[test]
    fn labels_tell_about_gears_and_straps() {
        let mut bench = Bench::new();
        let world = bench.session.0.world_mut();
        let content = Arc::clone(&world.resource::<ClientContent>().0);
        let id = |code: &str| content.blocks.id(&format!("base:{code}"));
        let belt = content.items.id("base:leather-belt").unwrap();
        let mut parts = world.get_mut::<ShaftParts>(bench.replica).unwrap();
        parts.parts[2].block = id("gearbox-high").unwrap();
        parts.parts[3].block = id("pulley").unwrap();
        let gears = bench.label(Aim::Lever, 2);
        let speeds = "变速箱 · 后面 10 转/分，前面 30 转/分";
        let words = format!("{speeds} · 受力 30%，还能加 3850 N·m");
        let rest = "挡位 1:3 · 转着换不了挡，先脱开离合器或者刹住";
        assert_eq!(gears, format!("{words} · {rest}"));
        let pulley = bench.label(Aim::Pulley, 3);
        assert!(pulley.ends_with("拿皮带或铁链右键挂上"), "{pulley}");
        let world = bench.session.0.world_mut();
        let mut parts = world.get_mut::<ShaftParts>(bench.replica).unwrap();
        let way = IVec3::new(0, 0, 4);
        parts.parts[3].strap = content.straps.strap(belt, way);
        let at = parts.parts[3].pos;
        let pulley = bench.label(Aim::Pulley, 3);
        assert!(pulley.ends_with("挂着皮带，空手右键取下"), "{pulley}");
        // What the strap bears counts against its own limit, not against that of the pulley.
        let world = bench.session.0.world_mut();
        let mut pace = world.get_mut::<ShaftPace>(bench.replica).unwrap();
        pace.links = vec![LinkView {
            pos: at,
            strain: 60,
        }];
        let pulley = bench.label(Aim::Pulley, 3);
        assert!(pulley.contains("受力 5%，还能加 5700 N·m"), "{pulley}");
        assert!(pulley.ends_with("受力 60%，还能加 800 N·m"), "{pulley}");
        let world = bench.session.0.world_mut();
        // Two strands and a ring come up with it.
        let mut strands = world.query::<&Strand>();
        assert_eq!(strands.iter(world).count(), 2);
        let mut pace = world.get_mut::<ShaftPace>(bench.replica).unwrap();
        pace.slipping = vec![at];
        pace.trouble = Some(Trouble::Slip(at));
        pace.rpm = 0.;
        let pulley = bench.label(Aim::Pulley, 3);
        assert!(pulley.contains("皮带打滑"), "{pulley}");
        let gears = bench.label(Aim::Lever, 2);
        assert!(gears.contains("右键换挡"), "{gears}");
        let shafts = bench.session.0.world().resource::<Shafts>();
        assert_eq!(shafts.slipping().collect::<Vec<_>>(), [at]);
        assert!(shafts.glow(at) > 0);
        assert_eq!(shafts.glow(BlockPos(Bench::HUB)), 0);
    }

    /// Each client only knows the columns around it. The handbook still tells what the server
    /// says about the rest, and claims nothing about a wind that nobody sees.
    #[test]
    fn the_handbook_knows_its_limits() {
        let mut bench = Bench::new();
        let world = bench.session.0.world_mut();
        let content = Arc::clone(&world.resource::<ClientContent>().0);
        let chain = content.items.id("base:iron-chain").unwrap();
        let pulley = content.blocks.id("base:pulley").unwrap();
        let far = BlockPos(Bench::HUB - IVec3::Z * 60);
        let replica = bench.replica;
        // A gear bears too much as well, but the server knows what breaks first.
        for trouble in [Trouble::Strain(far), Trouble::Taut(far)] {
            let world = bench.session.0.world_mut();
            let mut pace = world.get_mut::<ShaftPace>(replica).unwrap();
            (pace.trouble, pace.strain[1]) = (Some(trouble), 110);
            let lines = bench.page();
            assert!(lines[1].starts_with("远处有一段受力太大"), "{lines:?}");
            assert!(lines[2].starts_with("角齿轮受力 110%"), "{lines:?}");
        }
        // The chain is the weakest piece here, though nothing bears too much.
        let world = bench.session.0.world_mut();
        let mut parts = world.get_mut::<ShaftParts>(replica).unwrap();
        parts.parts[3].block = pulley;
        parts.parts[3].strap = content.straps.strap(chain, IVec3::Z * 4);
        let pos = parts.parts[3].pos;
        let mut pace = world.get_mut::<ShaftPace>(replica).unwrap();
        (pace.trouble, pace.strain[1]) = (None, 30);
        pace.links = vec![LinkView { pos, strain: 95 }];
        let lines = bench.page();
        assert!(lines[1].contains("最吃力的是铁链，受力 95%"), "{lines:?}");
        // The mill lies in a column that nobody has sent.
        let world = bench.session.0.world_mut();
        let mut parts = world.get_mut::<ShaftParts>(replica).unwrap();
        parts.parts.remove(0);
        let mut pace = world.get_mut::<ShaftPace>(replica).unwrap();
        pace.strain.remove(0);
        pace.mills.clear();
        pace.engines[0].state = EngineState::Slow;
        let lines = bench.page();
        assert!(lines[0].contains("给得出 7.0 kW"), "{lines:?}");
        assert!(lines[1].starts_with("动力石磨带不动"), "{lines:?}");
        // Something breaks far away, and only the rest of the same network is in sight.
        let world = bench.session.0.world_mut();
        let seen = world.get::<ShaftParts>(replica).unwrap().parts[1].pos;
        let axle = content.blocks.id("base:axle").unwrap();
        for (columns, tells) in [(Vec::new(), false), (vec![seen], true)] {
            let world = bench.session.0.world_mut();
            let news = ShaftBreak::builder().pos(far).noise(Noise::Snap);
            let near = vec![BlockPos(far.0 + IVec3::X)];
            let news = news.block(axle).near(near).columns(columns).build();
            world.write_message(news);
            bench.session.0.update();
            let shafts = bench.session.0.world().resource::<Shafts>();
            assert_eq!(shafts.last_seen == Some(seen), tells);
            let lines = bench.page();
            assert_eq!(lines[1].starts_with("木轴断了"), tells, "{lines:?}");
        }
        let world = bench.session.0.world_mut();
        world.resource_mut::<Shafts>().broken.clear();
        // A breath of wind is still a wind.
        let world = bench.session.0.world_mut();
        world.get_mut::<ShaftPace>(replica).unwrap().gives = 0.035;
        let lines = bench.page();
        assert!(lines[0].contains("给得出 <0.1 kW"), "{lines:?}");
        assert!(lines[1].starts_with("动力石磨带不动"), "{lines:?}");
        // Nothing turns this at all, and that is all there is to say about its machines.
        let world = bench.session.0.world_mut();
        world.get_mut::<ShaftPace>(replica).unwrap().gives = 0.;
        let lines = bench.page();
        assert!(lines[0].contains("给得出 0.0 kW"), "{lines:?}");
        assert!(lines[1].starts_with("没有风力"), "{lines:?}");
    }

    /// The handbook names the bottleneck of the network that the player has looked at, where it
    /// is, and what has broken there, until somebody has mended it.
    #[test]
    fn the_handbook_finds_the_bottleneck() {
        use bevy::ecs::system::RunSystemOnce;
        let mut bench = Bench::new();
        let world = bench.session.0.world();
        let content = Arc::clone(&world.resource::<ClientContent>().0);
        let world = bench.session.0.world_mut();
        let eye = Bench::HUB.as_dvec3() + DVec3::new(0.5, -1., 8.5);
        world.resource_mut::<Motion>().pose.position = eye;
        let lines = bench.page();
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[0].contains("5 个部件，主轴 10.0 转/分"), "{lines:?}");
        assert!(lines[0].ends_with("全速要 1.0 kW。"), "{lines:?}");
        assert!(
            lines[1].contains("没有毛病。最吃力的是八帆风车"),
            "{lines:?}"
        );
        assert!(lines[1].contains("正北方向 8 格"), "{lines:?}");
        let replica = bench.replica;
        let change = |bench: &mut Bench, change: &dyn Fn(&mut ShaftPace)| {
            let world = bench.session.0.world_mut();
            change(&mut world.get_mut::<ShaftPace>(replica).unwrap());
        };
        change(&mut bench, &|pace| pace.strain[2] = 115);
        let lines = bench.page();
        assert!(lines[1].starts_with("大齿轮受力 115%"), "{lines:?}");
        // Another part bears more by now, but this one has done so for longer.
        change(&mut bench, &|pace| pace.strain[1] = 140);
        assert!(bench.page()[1].starts_with("角齿轮受力 140%"));
        let gear = BlockPos(Bench::HUB + IVec3::new(0, -1, -1));
        change(&mut bench, &|pace| {
            pace.trouble = Some(Trouble::Strain(gear))
        });
        let lines = bench.page();
        assert!(lines[1].starts_with("大齿轮受力 115%"), "{lines:?}");
        // Only the far end of a strap is in sight, and still it slips.
        change(&mut bench, &|pace| {
            pace.strain[1] = 20;
            pace.strain[2] = 20;
            pace.trouble = Some(Trouble::Slip(gear));
        });
        assert!(bench.page()[1].starts_with("皮带打滑"));
        change(&mut bench, &|pace| {
            pace.trouble = None;
            pace.strain[2] = 20;
            pace.rpm = 0.5;
            pace.engines[0].state = EngineState::Slow;
        });
        let lines = bench.page();
        assert!(
            lines[1].starts_with("动力石磨太慢，只有 2.8 转"),
            "{lines:?}"
        );
        // Any part of the network leads to that page.
        let ails = |bench: &mut Bench| {
            let world = bench.session.0.world_mut();
            let mut parts = world.query::<&ShaftParts>();
            let gear = parts.single(world).unwrap().parts[2].pos;
            let ails = move |train: Drivetrain<'_, '_>| train.ails(gear);
            world.run_system_once(ails).unwrap()
        };
        assert!(ails(&mut bench));
        change(&mut bench, &|pace| pace.rpm = 10.);
        let lines = bench.page();
        assert!(lines[1].starts_with("动力石磨带不动"), "{lines:?}");
        change(&mut bench, &|pace| pace.trouble = Some(Trouble::Braked));
        let lines = bench.page();
        assert!(lines[1].starts_with("刹着。"), "{lines:?}");
        change(&mut bench, &|pace| {
            pace.trouble = None;
            pace.engines[0].state = EngineState::Working;
        });
        assert!(!ails(&mut bench));
        // The gear breaks, and the news of that comes before that of the rest.
        let world = bench.session.0.world_mut();
        let gear = world.get::<ShaftParts>(replica).unwrap().parts[2].pos;
        let near = world.get::<ShaftParts>(replica).unwrap().parts[1].pos;
        let news = ShaftBreak::builder().pos(gear).noise(Noise::Strip);
        let block = content.blocks.id("base:large-gear-upright").unwrap();
        world.write_message(news.block(block).near(vec![near]).build());
        bench.session.0.update();
        let world = bench.session.0.world_mut();
        let mut parts = world.get_mut::<ShaftParts>(replica).unwrap();
        let old = parts.parts[2];
        parts.parts[2].pos.0.y -= 20;
        bench.session.0.update();
        let lines = bench.page();
        assert!(lines[1].starts_with("大齿轮崩了齿"), "{lines:?}");
        let world = bench.session.0.world_mut();
        world.get_mut::<ShaftParts>(replica).unwrap().parts[2] = old;
        bench.session.0.update();
        let lines = bench.page();
        assert!(!lines[1].contains("崩了齿"), "{lines:?}");
        // Neither does something else in its place that holds on to nothing of it mend that.
        let mut end = old;
        end.pos.0 += IVec3::new(2, 0, 0);
        end.pos.0.y -= 40;
        let world = bench.session.0.world_mut();
        let news = ShaftBreak::builder().pos(gear).noise(Noise::Strip);
        world
            .write_message(news.block(block).near(vec![near, end.pos]).build());
        world.get_mut::<ShaftParts>(replica).unwrap().parts[2]
            .pos
            .0
            .y -= 20;
        bench.session.0.update();
        let world = bench.session.0.world();
        let mut pace = world.get::<ShaftPace>(replica).unwrap().clone();
        pace.strain.truncate(2);
        let parts = ShaftParts {
            network: 9,
            parts: vec![end, old],
        };
        let world = bench.session.0.world_mut();
        let other = world.spawn((parts, pace)).id();
        bench.session.0.update();
        let hub = BlockPos(Bench::HUB);
        let world = bench.session.0.world_mut();
        world.resource_mut::<Shafts>().last_seen = Some(hub);
        let lines = bench.page();
        assert!(lines[1].starts_with("大齿轮崩了齿"), "{lines:?}");
        // Nor does it if one end holds on to the new part and the other one does not.
        let world = bench.session.0.world_mut();
        world.get_mut::<ShaftParts>(other).unwrap().parts.pop();
        world.get_mut::<ShaftPace>(other).unwrap().strain.pop();
        world.get_mut::<ShaftParts>(replica).unwrap().parts[2] = old;
        bench.session.0.update();
        let lines = bench.page();
        assert!(lines[1].starts_with("大齿轮崩了齿"), "{lines:?}");
        let world = bench.session.0.world_mut();
        let mut parts = world.get_mut::<ShaftParts>(other).unwrap();
        parts.network = 7;
        bench.session.0.update();
        let lines = bench.page();
        assert!(!lines[1].contains("崩了齿"), "{lines:?}");
        bench.session.0.world_mut().despawn(other);
        // Whoever takes the new one away on purpose has broken nothing.
        let world = bench.session.0.world_mut();
        let mut parts = world.get_mut::<ShaftParts>(replica).unwrap();
        parts.parts[2].pos.0.y -= 20;
        bench.session.0.update();
        let lines = bench.page();
        assert!(!lines[1].contains("崩了齿"), "{lines:?}");
        // What breaks in the workshop next door is none of its business, whichever news of it
        // comes first.
        let world = bench.session.0.world_mut();
        let pos = BlockPos(Bench::HUB + IVec3::new(2, 0, -1));
        let next = BlockPos(pos.0 + IVec3::X);
        let news = ShaftBreak::builder().pos(pos).noise(Noise::Snap);
        let axle = content.blocks.id("base:axle").unwrap();
        world.write_message(news.block(axle).near(vec![next]).build());
        bench.session.0.update();
        let world = bench.session.0.world_mut();
        world.resource_mut::<Shafts>().last_seen = Some(hub);
        let lines = bench.page();
        assert!(!lines[1].contains("断了"), "{lines:?}");
        // A storm leaves the hub, and somebody hangs the sails up again.
        let world = bench.session.0.world_mut();
        let sails = |code: &str| content.blocks.id(&format!("base:{code}"));
        let [eight, four] = ["windmill-rotor-8", "windmill-rotor-4"].map(sails);
        let news = ShaftBreak::builder().pos(hub).noise(Noise::Snap);
        // It may stand alone.
        let news = news.block(eight.unwrap()).near(vec![hub]);
        world.write_message(news.build());
        for (block, torn) in [(four, true), (eight, false)] {
            let world = bench.session.0.world_mut();
            let mut parts = world.get_mut::<ShaftParts>(replica).unwrap();
            parts.parts[0].block = block.unwrap();
            bench.session.0.update();
            let lines = bench.page();
            let tells = lines[1].starts_with("风暴扯掉了四面帆");
            assert_eq!(tells, torn, "{lines:?}");
        }
        bench.session.0.world_mut().despawn(replica);
        bench.session.0.update();
        assert!(bench.page()[0].starts_with("附近没有"));
    }

    /// The crosshair tells the speed, the load, the wind and what is wrong with the place.
    #[test]
    fn labels_tell_how_it_turns() {
        let mut bench = Bench::new();
        let gear = bench.label(Aim::Shaft, 2);
        assert_eq!(gear, "大齿轮 · 转速 10 转/分 · 受力 30%，还能加 3850 N·m");
        let stone = bench.label(Aim::Shaft, 4);
        assert_eq!(stone, "动力石磨 · 转速 55 转/分 · 受力 5%");
        let hub = bench.label(Aim::Shaft, 0);
        let wind = "风速 5.2 米/秒 · 四周 60% 被挡住";
        let expected = format!(
            "八帆风车 · {wind} · 转速 10 转/分 · 受力 30%，还能加 8400 N·m"
        );
        assert_eq!(hub, expected);
        let world = bench.session.0.world_mut();
        let mut pace = world.get_mut::<ShaftPace>(bench.replica).unwrap();
        pace.trouble = Some(Trouble::Braked);
        pace.rpm = 0.;
        let gear = bench.label(Aim::Shaft, 2);
        assert_eq!(gear, "大齿轮 · 停着 · 受力 30%，还能加 3850 N·m · 刹着");
    }
}
