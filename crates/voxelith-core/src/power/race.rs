//! Find the water that turns a wheel: where a channel takes it out of a lake, and where it falls
//! away again.
use std::collections::{HashMap, HashSet, VecDeque};

use glam::IVec3;
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use crate::{BlockPos, Flow};

/// What a cell means to the water on its way to a wheel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bed {
    /// Fresh water of nature, frozen or not.
    Lake,
    /// A channel full of water.
    Run,
    /// The sea, into which water falls, but which turns nothing.
    Sea,
    /// Water falls through here.
    Gap,
    /// Nothing gets through.
    Solid,
    /// It is not in memory.
    Unseen,
}

/// The way of the water to a wheel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Race {
    /// The first cell of the channel. All wheels behind the same one share its water.
    pub inlet: BlockPos,
    /// The water of nature beside that.
    pub lake: BlockPos,
    /// The way in which the water moves the top of the wheel.
    pub top: IVec3,
}

/// What costs a wheel the most of its power.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WaterFlaw {
    /// There is no channel with water of a lake above or below it.
    Dry,
    /// The channel below ends in nothing, so that its water stands still.
    Still,
    /// The channel above does not end right above the shaft, or comes from the side.
    Passing,
    /// It comes out of a puddle.
    Puddle,
    /// Some of the land around the channel is not in memory.
    Unseen,
    /// The lake is frozen where the channel begins.
    Frozen,
    /// Other wheels take their part of the same water.
    Shared,
    /// Little rain falls in this land or in this season.
    Low,
}

impl WaterFlaw {
    /// Name the text that explains it.
    pub fn key(self) -> &'static str {
        match self {
            Self::Dry => "water.dry",
            Self::Still => "water.still",
            Self::Passing => "water.passing",
            Self::Puddle => "water.puddle",
            Self::Unseen => "water.unseen",
            Self::Frozen => "water.frozen",
            Self::Shared => "water.shared",
            Self::Low => "water.low",
        }
    }

    /// Name the advice that goes with it in the handbook.
    pub fn reason(self) -> &'static str {
        match self {
            Self::Dry => "diagnosis.dry",
            Self::Still => "diagnosis.still",
            Self::Passing => "diagnosis.passing",
            Self::Puddle => "diagnosis.puddle",
            Self::Unseen => "diagnosis.unseen",
            Self::Frozen => "diagnosis.frozen",
            Self::Shared => "diagnosis.shared",
            Self::Low => "diagnosis.low",
        }
    }
}

/// How good a place is for a water wheel, which players see at the wheel.
#[derive(
    Clone, Copy, Debug, PartialEq, Serialize, Deserialize, TypedBuilder,
)]
pub struct WaterSite {
    /// The water falls into the buckets instead of running along below.
    pub over: bool,
    /// The way in which it moves the top of the wheel, or why there is none.
    pub top: Result<IVec3, WaterFlaw>,
    #[builder(default)]
    pub frozen: bool,
    /// How many wheels have the same inlet, with this one.
    #[builder(default = 1)]
    pub sharers: u8,
    /// What the season and the climate leave of the water.
    #[builder(default = 1.)]
    pub level: f32,
}

impl WaterSite {
    /// What is left of the water in spring, summer, autumn and winter.
    pub const SEASONS: [f32; 4] = [1.1, 0.75, 0.9, 1.];
    /// The yearly rain at which water is scarce, and from which on there is plenty.
    const RAIN: [f32; 2] = [0.15, 0.45];
    /// What is left of it in the driest land.
    const DROUGHT: f32 = 0.7;

    /// Tell what a season and the rain of a whole year leave of the water.
    pub fn level_at(season: f32, rainfall: f32) -> f32 {
        let [least, enough] = Self::RAIN;
        let wet = ((rainfall - least) / (enough - least)).clamp(0., 1.);
        season * (Self::DROUGHT + (1. - Self::DROUGHT) * wet)
    }

    /// Tell which part of its rated power the water gives here.
    pub fn factor(&self) -> f32 {
        if self.top.is_err() || self.frozen {
            return 0.;
        }
        self.level / f32::from(self.sharers.max(1))
    }

    /// Name what costs the most here, unless the place is good.
    pub fn flaw(&self) -> Option<WaterFlaw> {
        match self.top {
            Err(flaw) => Some(flaw),
            Ok(_) if self.frozen => Some(WaterFlaw::Frozen),
            Ok(_) if self.sharers > 1 => Some(WaterFlaw::Shared),
            Ok(_) => (self.level < 0.85).then_some(WaterFlaw::Low),
        }
    }
}

/// Somebody who follows the channels around one wheel.
struct Surveyor<F> {
    look: F,
    /// Cells of nature whose water somebody has measured, and whether that is a lake, if anybody
    /// can tell.
    lakes: HashMap<IVec3, Option<bool>>,
    /// The race that somebody has found before. Its lake stays one if some of it goes out of sight,
    /// or the wheel would suddenly share the water of another one.
    trusted: Option<Race>,
}

/// What lies on the four sides of a cell.
struct Around([(IVec3, Bed); 4]);

/// What a channel leads to on one side of a wheel, each with the cells on the way there.
#[derive(TypedBuilder)]
struct Arm {
    /// The nearest inlet at a lake that is large enough.
    #[builder(default)]
    inlet: Option<(Inlet, usize)>,
    /// The nearest end at which the water falls away.
    #[builder(default)]
    falls: Option<usize>,
    /// Some inlet only leads to a puddle.
    #[builder(default)]
    puddle: bool,
    /// The channel can go on in land that is not in memory, even around the wheel.
    #[builder(default)]
    blind: bool,
    /// Only a lake or a drop beside it can be there, which matters as long as there is no other.
    #[builder(default)]
    unsure: bool,
    /// Nobody has followed all of it, because it is so large.
    #[builder(default)]
    vast: bool,
    /// It leads around the wheel to its other side.
    #[builder(default)]
    loops: bool,
}

/// The first cell of a channel, and the water beside it.
#[derive(Clone, Copy)]
struct Inlet {
    pos: IVec3,
    lake: IVec3,
}

impl Race {
    /// The channel below a wheel, or above it, is so far from the shaft.
    const REACH: i32 = 2;
    /// A lake has at least so many cells of open water beside each other.
    pub const LAKE: usize = 64;
    /// The four ways out of a cell at the same height.
    pub const SIDES: [IVec3; 4] =
        [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z];

    /// Look for the water of a wheel that turns in the plane of this side. Tells whether it comes
    /// from above, and its way or what is wrong with that.
    ///
    /// The wheel goes on with the race that somebody has found before as long as nobody can tell
    /// any better, but no longer than its lake is known to be one.
    pub fn find(
        hub: BlockPos,
        along: IVec3,
        known: &mut Option<Self>,
        look: impl FnMut(BlockPos) -> Bed,
    ) -> (bool, Result<Self, WaterFlaw>) {
        let mut way = Surveyor {
            look,
            lakes: HashMap::new(),
            trusted: None,
        };
        // It is gone, or too small by now, whatever else is out of sight.
        *known = known.filter(|race| match way.bed(race.lake.0) {
            Bed::Lake => way.is_lake(race.lake.0) != Some(false),
            bed => bed == Bed::Unseen,
        });
        way.trusted = *known;
        let above = way.over(hub, along);
        if let Ok(race) = above {
            *known = Some(race);
            return (true, above);
        }
        let below = way.under(hub, along);
        *known = below.ok().or(*known);
        match (above, below) {
            (_, Ok(_)) => (false, below),
            // Like everything else that turns, a wheel waits for the land that it needs.
            (Err(WaterFlaw::Unseen), _) => (true, above),
            // The one that has more to it tells more.
            (_, Err(WaterFlaw::Dry)) => (above != Err(WaterFlaw::Dry), above),
            _ => (false, below),
        }
    }
}

impl<F: FnMut(BlockPos) -> Bed> Surveyor<F> {
    /// Look into a cell. Nothing lies above or below the world.
    fn bed(&mut self, pos: IVec3) -> Bed {
        let pos = BlockPos(pos);
        if pos.in_world() {
            (self.look)(pos)
        } else {
            Bed::Solid
        }
    }

    /// Find the water that falls onto the wheel, out of a channel that ends right above its
    /// shaft.
    fn over(&mut self, hub: BlockPos, along: IVec3) -> Result<Race, WaterFlaw> {
        let tip = hub.0 + IVec3::Y * Race::REACH;
        match self.bed(tip) {
            Bed::Run => {},
            Bed::Unseen => return Err(WaterFlaw::Unseen),
            _ => return Err(WaterFlaw::Dry),
        }
        let back = self.around(tip).back()?;
        if back.abs() != along.abs() {
            return Err(WaterFlaw::Passing);
        }
        let arm = self.follow(tip, &mut HashSet::new(), None);
        let (inlet, _) = arm.inlet.ok_or(arm.flaw())?;
        Ok(inlet.race(-back))
    }

    /// Find the water that runs along below the wheel: straight from a lake on one side of it to
    /// where it falls away on the other.
    fn under(
        &mut self,
        hub: BlockPos,
        along: IVec3,
    ) -> Result<Race, WaterFlaw> {
        let middle = hub.0 - IVec3::Y * Race::REACH;
        match self.bed(middle) {
            Bed::Run => {},
            Bed::Unseen => return Err(WaterFlaw::Unseen),
            _ => return Err(WaterFlaw::Dry),
        }
        // Water that gets around the wheel in another way leaves it alone.
        let around = HashSet::from([middle - along]);
        let (ahead, known) = self.arm(middle, along, &around);
        if ahead.loops {
            return Err(WaterFlaw::Still);
        }
        let (back, _) = self.arm(middle, -along, &known);
        // Water has ways enough in so many channels, unless all of one side is known.
        if back.loops || ahead.vast && back.vast {
            return Err(WaterFlaw::Still);
        }
        // The lake has to reach the end by itself. Otherwise a pump could keep up the water that
        // turns the wheel. Whichever way the wheel looks, the shortest race counts.
        let races = [(&ahead, &back, along), (&back, &ahead, -along)];
        let races = races.into_iter().filter_map(|(from, to, side)| {
            let (inlet, cells) = from.inlet?;
            let length = cells + 1 + to.falls?;
            let order = (length, inlet.pos.to_array());
            // The bottom goes with the water, and the top against it.
            (length <= Flow::LENGTH).then_some((order, inlet.race(side)))
        });
        let race = races.min_by_key(|it| it.0).map(|it| it.1);
        // Two channels that both go on out of sight can be the same one, or one that is too large
        // for that.
        let unseen = if race.is_some() {
            [&ahead, &back].iter().all(|it| it.blind || it.vast)
        } else {
            [&ahead, &back].iter().any(|it| it.blind || it.unsure)
        };
        if unseen {
            return Err(WaterFlaw::Unseen);
        }
        let is_fed = ahead.inlet.or(back.inlet).is_some();
        race.ok_or(match (ahead.flaw(), back.flaw()) {
            _ if is_fed => WaterFlaw::Still,
            (WaterFlaw::Dry, flaw) | (flaw, _) => flaw,
        })
    }

    /// Follow the channel below a wheel to one side, but not through below the wheel itself. It
    /// must not meet the other side. Lists its cells as well.
    fn arm(
        &mut self,
        middle: IVec3,
        side: IVec3,
        other: &HashSet<IVec3>,
    ) -> (Arm, HashSet<IVec3>) {
        let mut known = HashSet::from([middle]);
        let next = middle + side;
        let arm = match self.bed(next) {
            Bed::Run => self.follow(next, &mut known, Some(other)),
            Bed::Lake => {
                let mut arm = Arm::builder().build();
                let inlet = Inlet {
                    pos: middle,
                    lake: next,
                };
                self.enter(inlet, 0, &mut arm);
                arm
            },
            Bed::Unseen => Arm::builder().blind(true).build(),
            // The channel ends right here.
            _ => {
                let around = self.around(middle);
                let falls = self.falls(middle, &around);
                let end = falls == Some(true) && around.back() == Ok(-side);
                let arm = Arm::builder().falls(end.then_some(0));
                let blind = around.0.iter().any(|it| it.1 == Bed::Unseen);
                arm.blind(blind).unsure(falls.is_none()).build()
            },
        };
        known.remove(&middle);
        (arm, known)
    }

    /// Look at all four sides of a cell.
    fn around(&mut self, pos: IVec3) -> Around {
        Around(Race::SIDES.map(|side| (side, self.bed(pos + side))))
    }

    /// Tell whether water falls away at one cell of a channel. Only its last cell is open, and
    /// only straight ahead. Nobody knows that as long as something beside it is out of sight.
    fn falls(&mut self, pos: IVec3, around: &Around) -> Option<bool> {
        let back = match around.back() {
            Ok(back) => back,
            Err(WaterFlaw::Unseen) => return None,
            Err(_) => return Some(false),
        };
        if !around.0.contains(&(-back, Bed::Gap)) {
            return Some(false);
        }
        match self.bed(pos - back - IVec3::Y) {
            Bed::Gap | Bed::Lake | Bed::Sea => Some(true),
            Bed::Run | Bed::Solid => Some(false),
            Bed::Unseen => None,
        }
    }

    /// Remember an inlet of a channel, unless a nearer one is known.
    fn enter(&mut self, inlet: Inlet, cells: usize, arm: &mut Arm) {
        if arm.inlet.is_some() {
            return;
        }
        match self.is_lake(inlet.lake) {
            Some(true) => arm.inlet = Some((inlet, cells)),
            Some(false) => arm.puddle = true,
            None if self.trusts(inlet) => {
                arm.inlet = Some((inlet, cells));
            },
            None => arm.unsure = true,
        }
    }

    /// Tell whether this is the water that somebody has found before.
    fn trusts(&self, inlet: Inlet) -> bool {
        let own = inlet.race(IVec3::ZERO);
        let known = self.trusted.map(|it| (it.inlet, it.lake));
        known == Some((own.inlet, own.lake))
    }

    /// Follow a channel from one cell on, the nearest ones first, and find what lies as near as
    /// water ever gets.
    ///
    /// Without another side to look for, the nearest inlet is enough. Otherwise the channel must
    /// not get there on any way, however long that is.
    fn follow(
        &mut self,
        start: IVec3,
        known: &mut HashSet<IVec3>,
        other: Option<&HashSet<IVec3>>,
    ) -> Arm {
        /// Nobody follows more channels than this. All near ones are among them.
        const MOST: usize = 5_000;
        let mut arm = Arm::builder().build();
        let mut open = VecDeque::from([(start, 1)]);
        known.insert(start);
        while let Some((pos, steps)) = open.pop_front() {
            let near = steps <= Flow::LENGTH;
            let around = self.around(pos);
            if near && other.is_some() && arm.falls.is_none() {
                match self.falls(pos, &around) {
                    Some(falls) => arm.falls = falls.then_some(steps),
                    None => arm.unsure = true,
                }
            }
            for (side, bed) in around.0 {
                let next = pos + side;
                match bed {
                    Bed::Lake if near => {
                        let inlet = Inlet { pos, lake: next };
                        self.enter(inlet, steps, &mut arm);
                    },
                    Bed::Run if other.is_some_and(|it| it.contains(&next)) => {
                        arm.loops = true;
                        return arm;
                    },
                    Bed::Run if known.len() > MOST => {
                        arm.vast = true;
                        return arm;
                    },
                    Bed::Run => {
                        let goes_on = other.is_some() || steps < Flow::LENGTH;
                        if goes_on && known.insert(next) {
                            open.push_back((next, steps + 1));
                        }
                    },
                    // Water can come in there, or go on. The lake itself does not go anywhere.
                    Bed::Unseen => {
                        let inlet = Inlet { pos, lake: next };
                        if near && self.trusts(inlet) {
                            let found = Some((inlet, steps));
                            arm.inlet = arm.inlet.or(found);
                        } else {
                            arm.blind = true;
                        }
                    },
                    Bed::Lake | Bed::Sea | Bed::Gap | Bed::Solid => {},
                }
            }
            if other.is_none() && arm.inlet.is_some() {
                break;
            }
        }
        arm
    }

    /// Tell whether the water in a cell belongs to a lake, and not only to a puddle. If some of a
    /// small one is out of sight, nobody can tell.
    fn is_lake(&mut self, pos: IVec3) -> Option<bool> {
        if let Some(known) = self.lakes.get(&pos) {
            return *known;
        }
        let mut known = HashSet::from([pos]);
        let mut open = VecDeque::from([pos]);
        let mut whole = true;
        while let Some(pos) = open.pop_front() {
            if known.len() >= Race::LAKE {
                break;
            }
            for (side, bed) in self.around(pos).0 {
                whole &= bed != Bed::Unseen;
                if bed == Bed::Lake && known.insert(pos + side) {
                    open.push_back(pos + side);
                }
            }
        }
        let is_lake = known.len() >= Race::LAKE;
        let is_lake = (is_lake || whole).then_some(is_lake);
        self.lakes.extend(known.into_iter().map(|it| (it, is_lake)));
        is_lake
    }
}

impl Around {
    /// Name the only side on which a channel goes on, or a lake begins.
    fn back(&self) -> Result<IVec3, WaterFlaw> {
        let count = |bed| self.0.iter().filter(|it| it.1 == bed).count();
        let runs = |it: &&(IVec3, Bed)| matches!(it.1, Bed::Run | Bed::Lake);
        let mut sides = self.0.iter().filter(runs);
        match (sides.next(), sides.next()) {
            (_, Some(_)) => Err(WaterFlaw::Passing),
            _ if count(Bed::Unseen) > 0 => Err(WaterFlaw::Unseen),
            (Some((side, _)), None) => Ok(*side),
            (None, None) => Err(WaterFlaw::Dry),
        }
    }
}

impl Inlet {
    /// Tell what water from here does to a wheel.
    fn race(self, top: IVec3) -> Race {
        Race {
            inlet: BlockPos(self.pos),
            lake: BlockPos(self.lake),
            top,
        }
    }
}

impl Arm {
    /// Tell why no water comes through here.
    fn flaw(&self) -> WaterFlaw {
        if self.blind || self.unsure {
            WaterFlaw::Unseen
        } else if self.puddle {
            WaterFlaw::Puddle
        } else {
            WaterFlaw::Dry
        }
    }
}
