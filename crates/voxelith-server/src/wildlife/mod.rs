//! Animals in the resident world. A herd belongs to one column and sleeps as plain numbers
//! until a player comes near. Only then do its animals become entities.
mod arms;
mod body;
mod fishing;
mod herding;
mod hives;
mod hunt;
mod mind;
mod pens;
mod snapshot;
mod traps;
mod voices;

pub(crate) use arms::Arms;
pub use arms::Carried;
use arms::Stray;
pub(crate) use fishing::Fishery;
pub(crate) use herding::Herds;
pub(crate) use hives::{HiveChanged, Stirred, Swarm};
pub(crate) use hunt::{Milking, Prey};
pub(crate) use mind::Minds;
pub(crate) use snapshot::HerdSnapshots;
pub(crate) use traps::{Catch, Hands, Traps};
pub(crate) use voices::Voices;

use std::time::Duration;

use bevy::{
    math::{DVec2, DVec3},
    platform::collections::HashMap,
    prelude::*,
};
use bevy_replicon::shared::replication::visibility::VisibilityFilter;
use typed_builder::TypedBuilder;
use voxelith_climate::{GameTime, Latitude};
use voxelith_core::{
    AnimalDef, AnimalId, BlockId, BlockPos, Content, Fauna, Herd, Hive,
    Individual, Plight, School, Sire,
};
use voxelith_protocol::{AnimalAct, AnimalLook, AnimalPose};

use crate::{ChunkMap, WorldClock, fire::Fires, world::Registry};
use body::{Body, Tread};

/// The herd of an animal. A column has at most one wild herd of each species, and one more
/// with the animals that got there in the arms of a player or by a trap.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct PackId {
    column: IVec2,
    species: AnimalId,
    wild: bool,
}

impl PackId {
    /// Find the herd among those in memory.
    fn find(self, columns: &mut HashMap<IVec2, Packs>) -> Option<&mut Pack> {
        columns.get_mut(&self.column)?.find(self.species, self.wild)
    }
}

/// Somebody whom a herd runs away from, and where that was last.
#[derive(Clone, Copy, Debug)]
struct Threat {
    who: Entity,
    at: DVec3,
}

/// What a whole herd is up to. One member notices something for all of them.
#[derive(Clone, Copy, Debug, Default)]
enum Mood {
    #[default]
    Calm,
    /// Everybody looks up until this moment, and then runs.
    Alert {
        threat: Threat,
        until: Duration,
    },
    /// Goes on until nobody has been too near for a while.
    Flee {
        threat: Threat,
        until: Duration,
    },
    /// A hunter that lives alone stands up and growls. Whoever is still there at this moment
    /// has it coming.
    Warn {
        threat: Threat,
        until: Duration,
        /// Where the one stands that does, whoever else is on that land.
        post: DVec3,
    },
    Hunt(Hunt),
}

/// A pack of wolves on one player, or a bear.
#[derive(Clone, Copy, Debug, TypedBuilder)]
struct Hunt {
    prey: Entity,
    /// They only circle until this moment.
    strikes: Duration,
    /// They give up some time after this one, which is the last bite.
    bitten: Duration,
    /// Where it left its place, if it only defends that.
    #[builder(default)]
    post: Option<DVec3>,
}

/// One herd in memory. While it is awake, its members are entities, and the list of the herd
/// has only those that wait for a place in the crowd.
#[derive(TypedBuilder)]
struct Pack {
    herd: Herd,
    #[builder(default)]
    members: Vec<Entity>,
    #[builder(default)]
    awake: bool,
    #[builder(default)]
    mood: Mood,
    /// Nobody in it bites before this moment, whoever was bitten last.
    #[builder(default)]
    turn: Duration,
    /// Whether anybody in it is hurt badly. Such a pack hunts nobody.
    #[builder(default)]
    weak: bool,
    /// Wolves that have given up leave everybody alone until this hour.
    #[builder(default)]
    rests: f64,
    /// It sleeps through the winter, unless somebody comes too near.
    #[builder(default)]
    dormant: bool,
    /// Somebody in it is not grown up.
    #[builder(default)]
    cubs: bool,
    /// When it howls next.
    #[builder(default)]
    howls: Duration,
    /// The hours up to this one have passed for animals in the care of people, which is
    /// done in larger steps than everything else.
    kept: f64,
    /// Nobody has seen what happened to them before this hour.
    #[builder(default)]
    woke: f64,
    /// A part of their land was missing, so nobody looks again before this moment.
    #[builder(default)]
    blocked: Duration,
}

impl From<Herd> for Pack {
    /// Every herd arrives asleep.
    fn from(herd: Herd) -> Self {
        Self::builder().kept(herd.hour).herd(herd).build()
    }
}

/// Everything alive in one resident column.
#[derive(TypedBuilder)]
struct Packs {
    list: Vec<Pack>,
    /// Nobody has ever fished here without one.
    #[builder(default)]
    school: Option<School>,
    hives: Vec<Hive>,
    /// Whether somebody has looked for hives here since the column came into memory. From
    /// then on every change is reported.
    #[builder(default)]
    searched: bool,
    /// Whether the disk has another state than this one.
    #[builder(default)]
    dirty: bool,
}

/// What there is to know about the land while an animal changes its herd.
#[derive(Clone, Copy)]
struct Land<'a> {
    content: &'a Content,
    chunks: &'a ChunkMap,
    clock: &'a WorldClock,
}

/// A change of the terrain that an animal causes. All of them are made in one place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Chore {
    /// A baited trap falls shut.
    Shut(BlockPos),
    /// The animal has got out of this trap.
    Open(BlockPos),
    /// A crop is eaten up.
    Eat(BlockPos),
    /// The cover of a pit gives way.
    Collapse(BlockPos),
    /// Something was taken out of a trough or a nest, or put into it.
    Shift {
        at: BlockPos,
        from: BlockId,
        to: BlockId,
    },
    /// An animal has left something behind.
    Soil(BlockPos),
}

/// A player as the animals see one, measured once per tick for all of them.
#[derive(Clone, Copy, Debug, TypedBuilder)]
struct Hunter {
    who: Entity,
    at: DVec3,
    /// How much of the sight of an animal this one is worth, by speed and posture.
    bearing: f32,
    /// Whether the feet move at all, in any posture.
    moving: bool,
    /// The blocks on the level since the speed was last measured.
    path: f64,
    /// Nobody minds the dead, and no builder in creative mode.
    minded: bool,
    /// Whether there is a rope in a hand, on which an animal can hang.
    rope: bool,
}

/// An animal in the care of people, as the herds that share its ground see it.
#[derive(Debug, TypedBuilder)]
struct Neighbour {
    pack: PackId,
    at: BlockPos,
    /// The hour from which on it is here, by its birth or by hand.
    born: f64,
    unborn: u8,
    /// What a male passes on, from the hour at which he has grown up and is around.
    #[builder(default)]
    sire: Option<(f64, Sire)>,
    /// From when until when it was ill the last time.
    ill: (f64, f64),
}

/// All herds of the resident columns, and what their animals leave for other systems.
#[derive(Resource)]
pub(crate) struct Wildlife {
    /// Every column in memory has an entry, also without any herd.
    columns: HashMap<IVec2, Packs>,
    hunters: Vec<Hunter>,
    chores: Vec<Chore>,
    /// All kept animals of this roll call, asleep or not, while some of them are due.
    census: Vec<Neighbour>,
    /// The troughs that have got their rain in this roll call.
    rained: Vec<BlockPos>,
    /// Whoever had an animal on a rope that this was the last use of.
    slipped: Vec<Entity>,
    /// Animals that a trap caught while their herds were lent out.
    caught: Vec<Stray>,
    /// Somebody has put an animal down, which nobody should have to wait for.
    arrived: bool,
    /// Wolves only howl in the first night of a world.
    truce: bool,
    treads: Box<[Tread]>,
    rng: fastrand::Rng,
}

impl FromWorld for Wildlife {
    /// Sort the blocks of this session by what they mean to feet.
    fn from_world(world: &mut World) -> Self {
        let content = &world.resource::<Registry>().0;
        let fires = &world.resource::<Fires>().blocks;
        Self {
            columns: HashMap::default(),
            hunters: Vec::new(),
            chores: Vec::new(),
            census: Vec::new(),
            rained: Vec::new(),
            slipped: Vec::new(),
            caught: Vec::new(),
            arrived: false,
            truce: false,
            treads: Tread::table(content, fires),
            rng: fastrand::Rng::new(),
        }
    }
}

impl Wildlife {
    /// Take over the animals of a column that has just been published.
    pub(crate) fn load(&mut self, column: IVec2, fauna: Fauna) {
        let packs = Packs::builder()
            .list(fauna.herds.into_iter().map(Pack::from).collect())
            .school(fauna.school)
            .hives(fauna.hives);
        self.columns.insert(column, packs.build());
    }

    /// Tell the part of the local year since January at some time, which can exceed one.
    fn local_year(clock: &WorldClock, home: BlockPos, time: GameTime) -> f64 {
        let north = time.year_rel(&clock.calendar());
        let shift = if Latitude::at(home.0.z).northern {
            0.
        } else {
            0.5
        };
        north + shift
    }

    /// Tell how fat wild animals are around a place at this time of the year.
    fn season(clock: &WorldClock, home: BlockPos) -> f32 {
        Individual::season_weight(Self::local_year(clock, home, clock.time()))
    }

    /// Tell whether this player crouches and really moves that slowly.
    pub(crate) fn is_low(&self, player: Entity) -> bool {
        self.hunters
            .iter()
            .any(|it| it.who == player && it.is_low())
    }

    /// The chance that a baited trap catches something in an hour that nobody sees.
    const LUCK: f64 = 0.04;
    /// How far around its home a herd finds traps while nobody sees it.
    const PROWL: i32 = 24;

    /// Give an animal to the column where it is, and tell whether that is in memory. It is
    /// saved from now on, and becomes an entity in the next round of the herds.
    ///
    /// A trap and the animal in it are always in the same column, so that they come and go
    /// together.
    fn adopt(&mut self, mut stray: Stray, land: Land<'_>) -> bool {
        let at = BlockPos(stray.own.pos.floor().as_ivec3());
        let hour = land.clock.time().total_hours;
        let host = self.columns.get_mut(&at.chunk().0.xz());
        let Some(pack) =
            host.map(|it| it.host(stray.species, at, hour.floor()))
        else {
            return false;
        };
        // It has no part in the time that the others have slept, which goes on for them.
        let season = Self::season(land.clock, at);
        stray.own.pass(pack.herd.def(land.content), hour, season);
        stray.own.care.joined = hour;
        pack.herd.animals.push(stray.own);
        if let Some(threat) = stray.from
            && matches!(stray.own.plight, Plight::Free)
        {
            pack.mood = Mood::Flee {
                threat,
                until: land.clock.elapsed + Mood::CALMING,
            };
        }
        self.arrived = true;
        true
    }

    /// Let one animal walk into a trap while nobody was there to see it. It leaves its herd
    /// for the column of the trap.
    fn try_luck(&mut self, pack: &mut Pack, land: Land<'_>) -> Option<Stray> {
        let Land {
            content,
            chunks,
            clock,
        } = land;
        let def = pack.herd.def(content);
        def.carried_seconds?;
        let now = clock.time().total_hours;
        // Whoever has been at large for longest has met the most traps.
        let free = pack.herd.animals.iter().enumerate();
        let free = free.filter(|(_, own)| matches!(own.plight, Plight::Free));
        let (place, own) =
            free.min_by(|(_, a), (_, b)| a.hour.total_cmp(&b.hour))?;
        let hours = now - own.hour;
        if hours <= Herds::HOMESICK {
            return None;
        }
        let traps = &content.traps;
        let baits = chunks.find(
            pack.herd.home,
            IVec3::new(Self::PROWL, 8, Self::PROWL),
            |id| traps.of(id).is_some_and(|trap| trap.baited == id),
        );
        for (at, block) in baits {
            let chance = 1. - (1. - Self::LUCK).powf(hours);
            let shut = Chore::Shut(at);
            if self.rng.f64() >= chance || self.chores.contains(&shut) {
                continue;
            }
            let Some(trap) = traps.of(block) else {
                continue;
            };
            let mut own = pack.herd.animals.swap_remove(place);
            // Nobody knows when it happened, but it is still in there.
            let left = trap.hours * (1. - 0.5 * self.rng.f64());
            own.pos = Animal::caught_at(at);
            own.plight = Plight::Trapped {
                trap: at,
                until: now + left,
            };
            tracing::debug!("a {} was caught at {at:?}", def.code);
            self.chores.push(shut);
            return Some(Stray {
                species: pack.herd.species,
                own,
                from: None,
            });
        }
        None
    }

    /// Tell whether this player moves, by the measure of the animals.
    pub(crate) fn is_moving(&self, player: Entity) -> bool {
        self.hunters.iter().any(|it| it.who == player && it.moving)
    }
}

/// How often an animal near or far from the players thinks, moves and is sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Pace {
    /// All of them in ticks.
    think: u32,
    walk: u32,
    send: u32,
}

impl Pace {
    const FAR: Self = Self::at(f64::INFINITY);

    /// Choose by the distance to the nearest player.
    const fn at(distance: f64) -> Self {
        let (think, walk) = if distance <= AnimalPose::NEAR {
            (5, 1)
        } else if distance <= AnimalPose::HALFWAY {
            (20, 1)
        } else {
            (40, 4)
        };
        Self {
            think,
            walk,
            send: AnimalPose::send_ticks(distance),
        }
    }
}

/// What a calm animal is doing by itself.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Errand {
    /// Where it walks to. Without a place it stays.
    to: Option<DVec3>,
    until: Duration,
    /// What it wants to eat there.
    food: Option<BlockPos>,
}

/// The rope between an animal and whoever holds the other end.
#[derive(Clone, Debug, TypedBuilder)]
pub(crate) struct Leash {
    holder: Entity,
    /// The cells that the holder came through and the animal has not reached yet.
    #[builder(default)]
    trail: Vec<IVec2>,
    /// When it has fought its way out, unless it is used to people.
    #[builder(default)]
    until: Option<Duration>,
    /// The rope breaks when the animal comes off.
    last: bool,
}

impl Leash {
    /// The rope slips off beyond this distance.
    const LENGTH: f64 = 10.;
    /// The animal walks up to this distance, and hurries beyond the other one.
    const SLACK: f64 = 2.5;
    const TIGHT: f64 = 5.;
    /// An animal from the wild fights for so long.
    const FIGHT: Duration = Duration::from_secs(90);
    /// One that was let go minds nobody for so long.
    const EASE: Duration = Duration::from_secs(20);
    /// Closer than this to the middle of a cell counts as having been there. Whoever walks
    /// close to a fence leaves a trail in the cells of the fence, where no animal fits in.
    const REACHED: f64 = 0.75;

    /// Tell where to go next. The animal follows in the steps of the holder, because the
    /// straight way ends at the fence beside a gate.
    fn lead(&mut self, holder: DVec2, at: DVec2) -> DVec2 {
        let cell = holder.floor().as_ivec2();
        // Whoever comes back along the way makes it shorter.
        match self.trail.iter().position(|&it| it == cell) {
            Some(known) => self.trail.truncate(known + 1),
            None => self.trail.push(cell),
        }
        let middle = |cell: IVec2| cell.as_dvec2() + 0.5;
        let away = |it: IVec2| middle(it).distance_squared(at);
        let all = self.trail.iter().copied().enumerate();
        let nearest = all.min_by(|a, b| away(a.1).total_cmp(&away(b.1)));
        let (mut next, near) = nearest.unwrap_or((0, cell));
        if away(near) < Self::REACHED * Self::REACHED {
            next = (next + 1).min(self.trail.len() - 1);
        }
        self.trail.drain(..next);
        middle(self.trail.first().copied().unwrap_or(cell))
    }
}

/// One awake animal, of which clients only see the look, the pose and the act.
#[derive(Component, TypedBuilder)]
pub(crate) struct Animal {
    own: Individual,
    pack: PackId,
    grown: bool,
    #[builder(default)]
    body: Body,
    #[builder(default)]
    act: AnimalAct,
    #[builder(default = Pace::FAR)]
    pace: Pace,
    /// The ticks until its next thought.
    #[builder(default)]
    rest: u32,
    #[builder(default)]
    errand: Option<Errand>,
    /// When its teeth are ready again.
    #[builder(default)]
    bites: Duration,
    /// It looks for food again after this moment, whether it got to the last one or not.
    #[builder(default)]
    sated: Duration,
    #[builder(default)]
    leash: Option<Leash>,
    /// Whoever has just led it here has until this moment to get out of the pen.
    #[builder(default)]
    eased: Duration,
}

impl Animal {
    /// An animal at less than this share of its health limps, and a wolf gives up.
    const WEAK: f32 = 0.4;
    /// How fast a weak animal still is.
    const LIMP: f32 = 0.6;

    /// Tell clients what to draw.
    fn look(&self, def: &AnimalDef) -> AnimalLook {
        AnimalLook {
            species: def.code.clone(),
            sex: self.own.sex,
            grown: self.grown,
        }
    }

    /// Tell whether it is hurt badly.
    fn is_weak(&self, def: &AnimalDef) -> bool {
        Self::is_hurt(&self.own, def)
    }

    /// Tell the same of an animal that is no entity. The dead weaken nobody.
    fn is_hurt(own: &Individual, def: &AnimalDef) -> bool {
        own.is_alive() && own.health < def.health * Self::WEAK
    }

    /// Tell whether it can go where it wants.
    fn is_free(&self) -> bool {
        matches!(self.own.plight, Plight::Free)
    }
}

/// The column of an animal, by which each client hears only of what is near.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
#[component(immutable)]
pub(crate) struct Locale(IVec2);

/// The column that a client watches from.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
#[component(immutable)]
pub(crate) struct Vantage(IVec2);

impl VisibilityFilter for Locale {
    type ClientComponent = Vantage;
    type Scope = Entity;

    /// Animals farther away than any herd stays awake are nobody's business.
    fn is_visible(&self, _client: Entity, from: Option<&Vantage>) -> bool {
        from.is_some_and(|from| {
            from.0.chebyshev_distance(self.0) <= Herds::SLEEP
        })
    }
}
