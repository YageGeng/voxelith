//! Animals in the resident world. A herd belongs to one column and sleeps as plain numbers
//! until a player comes near. Only then do its animals become entities.
mod arms;
mod body;
mod chores;
mod fishing;
mod handling;
mod herding;
mod hives;
mod hunt;
mod mind;
mod packs;
mod pens;
mod shoals;
mod snapshot;
mod traps;
mod voices;
mod yards;

pub(crate) use arms::Arms;
pub use arms::Carried;
use arms::Stray;
pub(crate) use fishing::Fishery;
pub(crate) use handling::Handout;
pub(crate) use herding::Herds;
pub(crate) use hives::{HiveChanged, Hives, Stirred, Swarm};
pub(crate) use hunt::Beasts;
pub(crate) use mind::Minds;
use mind::{Errand, Hunt, Mood, Threat};
pub(crate) use shoals::Shoals;
pub(crate) use snapshot::HerdSnapshots;
pub(crate) use traps::{Hands, Lifting, Traps};
pub(crate) use voices::Voices;

use std::time::Duration;

use bevy::{
    ecs::{schedule::ScheduleConfigs, system::ScheduleSystem},
    math::{DVec2, DVec3},
    platform::collections::{HashMap, HashSet, hash_map::Entry},
    prelude::*,
};
use typed_builder::TypedBuilder;
use voxelith_climate::{GameTime, Latitude};
use voxelith_core::{
    AnimalDef, AnimalId, BlockPos, ColumnPos, Content, Fauna, Gear, Herd,
    Individual, ItemId, Plight,
};
use voxelith_protocol::{AnimalAct, AnimalPose};

use crate::{WorldClock, luck::Luck, world::Registry};
use body::{Body, Tread};
use chores::{Chore, Chores};
use packs::Packs;

/// The herd of an animal. A column has at most one wild herd of each species, and one more
/// with the animals that got there in the arms of a player or by a trap.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct PackId {
    column: ColumnPos,
    species: AnimalId,
    wild: bool,
}

impl Wildlife {
    /// Install what goes on between the clicks of the players and their weapons, in the order
    /// of one tick.
    pub(crate) fn live() -> ScheduleConfigs<ScheduleSystem> {
        (
            // Another trap can stand there by now, which is for others.
            Traps::release,
            Arms::receive,
            Beasts::receive,
            Herds::watch,
            Herds::follow,
            Hives::tend,
            Minds::live,
            Shoals::swim,
            // What they ate must be gone before anybody digs up the trough.
            Traps::settle,
        )
            .chain()
    }
}

impl PackId {
    /// Find the herd among those in memory.
    fn find(
        self,
        columns: &mut HashMap<ColumnPos, Packs>,
    ) -> Option<&mut Pack> {
        columns.get_mut(&self.column)?.find(self.species, self.wild)
    }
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
    /// Hunters that have given up leave everybody alone until this hour.
    #[builder(default)]
    truce_until: f64,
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
    /// Whether hardly anything grows around the home of a wild herd, and the full hour in
    /// which somebody looked.
    #[builder(default)]
    barren: Option<(f64, bool)>,
}

impl From<Herd> for Pack {
    /// Every herd arrives asleep.
    fn from(herd: Herd) -> Self {
        Self::builder().kept(herd.hour).herd(herd).build()
    }
}

/// What there is to know about the land while an animal changes its herd.
#[derive(Clone, Copy)]
struct Land<'a> {
    content: &'a Content,
    clock: &'a WorldClock,
}

/// A player as the animals see one, measured once per tick for all of them.
#[derive(Clone, Copy, Debug, TypedBuilder)]
struct Hunter {
    who: Entity,
    at: DVec3,
    /// How much of the sight of an animal this one is worth, by speed and posture.
    bearing: f32,
    /// Nobody minds the dead, and no builder in creative mode.
    minded: bool,
    /// Whether there is a rope in a hand, on which an animal can hang.
    rope: bool,
}

/// All herds of the resident columns, and what their animals leave for other systems.
#[derive(Resource)]
pub(crate) struct Wildlife {
    /// Every column in memory has an entry, also without any herd.
    columns: HashMap<ColumnPos, Packs>,
    /// Those of them with a file that nobody could read or put aside. It must stay as it is,
    /// so whatever lives there is gone after the session, and no animal may move there.
    sealed: HashSet<ColumnPos>,
    hunters: Vec<Hunter>,
    chores: Chores,
    /// Whoever had an animal on a rope that this was the last use of.
    slipped: Vec<Entity>,
    /// Somebody has put an animal down, which nobody should have to wait for.
    arrived: bool,
    /// Wolves only howl in the first night of a world.
    truce: bool,
    treads: Box<[Tread]>,
    /// The first rod of the pack, which tells what the fish of the waters look like.
    rod: Option<ItemId>,
    rng: Luck,
}

impl FromWorld for Wildlife {
    /// Sort the blocks of this session by what they mean to feet.
    fn from_world(world: &mut World) -> Self {
        let rng = Luck::from_world(world);
        let content = &world.resource::<Registry>().0;
        let treads = Tread::table(content);
        let mut items = content.items.iter();
        let rod = items.find(|(_, it)| matches!(it.gear(), Some(Gear::Rod(_))));
        let rod = rod.map(|(id, _)| id);
        // Bevy alone makes one of these, so it needs no builder.
        Self {
            columns: HashMap::default(),
            sealed: HashSet::default(),
            hunters: Vec::new(),
            chores: Chores::default(),
            slipped: Vec::new(),
            arrived: false,
            truce: false,
            treads,
            rod,
            rng,
        }
    }
}

impl Wildlife {
    /// Take over the animals of a column that has just been published.
    ///
    /// Those that are in memory already know more than the disk, and their entities would
    /// belong to nobody any more. Without anything, the file stays as it is.
    pub(crate) fn load(&mut self, column: ColumnPos, fauna: Option<Fauna>) {
        match self.columns.entry(column) {
            Entry::Vacant(place) => {
                if fauna.is_none() {
                    self.sealed.insert(column);
                }
                place.insert(fauna.unwrap_or_default().into());
            },
            Entry::Occupied(_) => tracing::warn!(
                "the animals of {column} came twice, those in memory stay"
            ),
        }
    }

    /// Tell whether nobody can leave an animal here for the rest of the session.
    pub(crate) fn is_sealed(&self, at: DVec3) -> bool {
        self.sealed.contains(&BlockPos::from(at).column())
    }

    /// Tell the part of the local year since January at some time, which can exceed one.
    fn local_year(clock: &WorldClock, home: BlockPos, time: GameTime) -> f64 {
        let north = time.year_rel(&clock.calendar());
        north + Latitude::at(home.0.z).hemisphere.year_shift()
    }

    /// Tell how fat wild animals are around a place at this time of the year.
    fn season(clock: &WorldClock, home: BlockPos) -> f32 {
        Individual::season_weight(Self::local_year(clock, home, clock.time()))
    }

    /// Give an animal to the column where it is, and tell whether that can take it, which it
    /// has to be in memory and on good terms with the disk for. It is saved from now on, and
    /// becomes an entity in the next round of the herds.
    ///
    /// A trap and the animal in it are always in the same column, so that they come and go
    /// together.
    fn adopt(&mut self, mut stray: Stray, land: Land<'_>) -> bool {
        let at = BlockPos::from(stray.own.pos);
        let hour = land.clock.time().total_hours;
        let host = self.columns.get_mut(&at.column());
        let host = host.filter(|_| !self.sealed.contains(&at.column()));
        let Some(pack) =
            host.map(|it| it.host(stray.species, at, hour.floor()))
        else {
            return false;
        };
        // It has no part in the time that the others have slept, which goes on for them.
        let season = Self::season(land.clock, at);
        stray.own.pass(pack.herd.def(land.content), hour, season);
        stray.own.care.joined = hour;
        stray.own.settle();
        pack.herd.animals.push(stray.own);
        if let Some(threat) = stray.from
            && matches!(stray.own.plight, Plight::Free)
        {
            pack.scare(threat, land.clock.elapsed);
        }
        self.arrived = true;
        true
    }

    /// Give an animal to the column of the trap that has caught it.
    fn lock_up(&mut self, stray: Stray, land: Land<'_>) {
        let at = stray.own.pos;
        if !self.adopt(stray, land) {
            tracing::error!("a trap at {at} is in no column, its prey is lost");
        }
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
    const LENGTH: f64 = Individual::ROPE;
    /// The animal walks up to this distance, and hurries beyond the other one.
    const SLACK: f64 = 2.5;
    const TIGHT: f64 = 5.;
    /// An animal from the wild fights for so long.
    const FIGHT: Duration = Individual::STRUGGLE;
    /// One that was let go minds nobody for so long.
    const EASE: Duration = Duration::from_secs(20);
    /// Closer than this to the middle of a cell counts as having been there. Whoever walks
    /// close to a fence leaves a trail in the cells of the fence, where no animal fits in.
    const REACHED: f64 = 0.75;

    /// Tell whether the animal has fought its way out by now.
    fn is_fought_off(&self, now: Duration) -> bool {
        self.until.is_some_and(|until| now >= until)
    }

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
    idle_ticks: u32,
    #[builder(default)]
    errand: Option<Errand>,
    /// When its teeth are ready again.
    #[builder(default)]
    bite_ready: Duration,
    /// It looks for food again after this moment, whether it got to the last one or not.
    #[builder(default)]
    sated: Duration,
    #[builder(default)]
    leash: Option<Leash>,
    /// Whoever has just led it here has until this moment to get out of the pen.
    #[builder(default)]
    eased: Duration,
    /// Its bell is quiet until then, however far it goes.
    #[builder(default)]
    rings: Duration,
}

impl Animal {
    /// An animal at less than this share of its health limps, and a wolf gives up.
    const WEAK: f32 = 0.4;
    /// How fast a weak animal still is.
    const LIMP: f32 = 0.6;

    /// Tell whether it is hurt badly.
    fn is_weak(&self, def: &AnimalDef) -> bool {
        Self::is_hurt(&self.own, def)
    }

    /// Tell the same of an animal that is no entity. The dead weaken nobody.
    fn is_hurt(own: &Individual, def: &AnimalDef) -> bool {
        own.is_alive() && own.health < def.health * Self::WEAK
    }

    /// Describe it as whoever leads it leaves it behind. A rope is not saved, so an animal
    /// with a bell stays around this place from then on.
    fn left(&self) -> Individual {
        let mut own = self.own;
        if self.leash.is_some() {
            own.settle();
        }
        own
    }

    /// Tell whether it can go where it wants.
    fn is_free(&self) -> bool {
        matches!(self.own.plight, Plight::Free)
    }

    /// Tell whether this player can lay hands on it, because no trap has it and nobody else
    /// leads it.
    fn allows(&self, who: Entity) -> bool {
        self.is_free() && self.leash.as_ref().is_none_or(|it| it.holder == who)
    }
}

#[cfg(test)]
mod tests {
    use bevy::prelude::*;
    use voxelith_core::ColumnPos;
    use voxelith_core::{BlockPos, Fauna, Herd};

    use super::Wildlife;
    use crate::{tests::Harness, world::Registry};

    /// A column that comes a second time leaves those in peace who are here already. Their
    /// entities would belong to nobody any more.
    #[test]
    fn animals_come_only_once() {
        let mut harness = Harness::new("wildlife-twice");
        let world = harness.app.world_mut();
        let content = &world.resource::<Registry>().0;
        let species = content.animals.id("base:sheep").expect("sheep");
        let fauna = |room| Fauna {
            herds: vec![
                Herd::builder()
                    .species(species)
                    .home(BlockPos(IVec3::ZERO))
                    .room(room)
                    .stock(0.)
                    .hour(0.)
                    .build(),
            ],
            ..Fauna::default()
        };
        let member = world.spawn_empty().id();
        let mut wildlife = world.resource_mut::<Wildlife>();
        wildlife.load(ColumnPos::default(), Some(fauna(2)));
        let packs = wildlife
            .columns
            .get_mut(&ColumnPos::default())
            .expect("loaded");
        packs.list[0].members.push(member);
        wildlife.load(ColumnPos::default(), Some(fauna(3)));
        let packs = &wildlife.columns[&ColumnPos::default()];
        assert_eq!(packs.list.len(), 1);
        assert_eq!(packs.list[0].members, [member]);
        assert_eq!(packs.list[0].herd.room, 2);
    }
}
