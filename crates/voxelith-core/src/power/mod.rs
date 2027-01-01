//! Turn shafts: which parts hang together, how fast they turn, and how hard it is on them.
//!
//! Power is measured in kW, speed in turns per minute (rpm) and torque in N·m. A network has a
//! single speed, that of its first part. All others turn along at fixed ratios.
mod curve;
mod network;
mod race;
mod site;
mod strap;

use glam::{IVec3, Vec2, Vec3};
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use crate::{
    AnvilView, Barrel, BlockId, BlockPos, ChestSlots, Container, Content, Face,
    Feat, Ingredient, ItemStack, Process, Tub, Workpiece, content::Quotable,
};
pub use network::{Balance, Drive, PowerNetwork, PowerNode, Pull};
pub use race::{Bed, Race, WaterFlaw, WaterSite};
pub use site::{SiteFlaw, WindSite};
pub use strap::{PowerLand, Strap, StrapAction, StrapStop, Strung};

/// What a block does among shafts and gears.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PartKind {
    /// A bare shaft, which sags without anything to carry it.
    Axle,
    /// A stand that carries the shaft inside of it.
    Bearing,
    /// Bevel gears in a frame, which pass the turning on to every other side.
    Bevel,
    /// Its rim turns the pinions around it.
    LargeGear,
    Pinion,
    /// Lets go of whatever is behind it while it is open.
    Clutch {
        open: bool,
    },
    /// Holds the whole network while it is set.
    Brake {
        set: bool,
    },
    /// A brake that a storm sets, and that comes loose by itself afterwards.
    Governor {
        set: bool,
    },
    /// Two shafts in a line with gears between them. The one in front turns so many times as
    /// fast as the one behind.
    Gearbox {
        ratio: f32,
    },
    /// Passes the turning on to the front and never back. While it is loose it lets go of
    /// whatever is behind it.
    Freewheel {
        loose: bool,
    },
    /// So heavy that the speed around it only changes slowly. The number tells how many times
    /// the weight of everything else it adds to a shaft as fast as the first one.
    Flywheel {
        mass: f32,
    },
    /// Carries a strap that turns another one.
    Pulley,
    /// The hub of a windmill.
    Rotor(Windmill),
    /// Water turns it, from above or from below.
    Wheel(WaterWheel),
    /// Does the work.
    Machine(Machine),
}

impl PartKind {
    /// Tell whether this changes by itself, so that hands cannot do it.
    pub fn is_automatic(self) -> bool {
        matches!(
            self,
            Self::Governor { .. }
                | Self::Freewheel { .. }
                | Self::Machine(Machine {
                    task: Task::Lift { .. },
                    ..
                })
        )
    }

    /// Tell whether the front of this is where its power goes, as the arrow on top says.
    pub fn is_directed(self) -> bool {
        matches!(self, Self::Gearbox { .. } | Self::Freewheel { .. })
    }

    /// Count the sails on a hub.
    pub fn sails(self) -> u8 {
        match self {
            Self::Rotor(mill) => mill.sails,
            _ => 0,
        }
    }

    /// Tell how much this gives at its rated speed at best, if it turns the others.
    pub fn gives(self) -> Option<f32> {
        match self {
            Self::Rotor(mill) => Some(mill.sail_kw * f32::from(mill.sails)),
            Self::Wheel(wheel) => Some(wheel.over_kw),
            _ => None,
        }
    }

    /// Tell whether hands can shift this, once it stands still.
    pub fn is_shifted(self) -> bool {
        let cams = |it: Machine| matches!(it.task, Task::Beats { .. });
        matches!(self, Self::Gearbox { .. })
            || matches!(self, Self::Machine(machine) if cams(machine))
    }

    /// Tell whether this can turn into another kind when somebody moves a lever, or by itself.
    fn turns_into(self, other: Self) -> bool {
        let same = match [self, other] {
            [Self::Gearbox { .. }, Self::Gearbox { .. }]
            | [Self::Governor { .. }, Self::Governor { .. }]
            | [Self::Freewheel { .. }, Self::Freewheel { .. }] => true,
            [Self::Machine(old), Self::Machine(new)] => {
                old.in_step() == new.in_step()
            },
            _ => false,
        };
        same && self != other
    }

    /// Tell whether this holds everything that turns together with it.
    pub fn holds(self) -> bool {
        matches!(
            self,
            Self::Brake { set: true } | Self::Governor { set: true }
        )
    }
}

/// The curve of a windmill, whose torque falls in a straight line from a standstill to the
/// speed at which it turns freely.
#[derive(Clone, Copy, Debug, PartialEq, TypedBuilder)]
pub struct Windmill {
    /// How many sails the hub carries.
    pub sails: u8,
    /// What each sail gives in its rated wind at its rated speed.
    pub sail_kw: f32,
    /// In meters per second.
    pub rated_wind: f32,
    pub rated_rpm: f32,
}

/// The curve of a water wheel, which is a straight line like that of a windmill.
#[derive(Clone, Copy, Debug, PartialEq, TypedBuilder)]
pub struct WaterWheel {
    /// What it gives at its rated speed if water falls into its buckets.
    pub over_kw: f32,
    /// The same if water only runs along below it.
    pub under_kw: f32,
    pub rated_rpm: f32,
}

/// What a machine does, whatever it is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Labor {
    /// Grinds between two stones.
    Grind,
    /// Cuts wood.
    Saw,
    /// Beats the slag out of blooms, and ingots flat.
    Hammer,
    /// Breaks stones into powder.
    Crush,
    /// Squeezes oil and juice out of plants.
    Press,
    /// Blows into a forge.
    Blow,
    /// Lifts water.
    Lift,
    /// Spins and weaves.
    Weave,
}

/// Where a machine finds its work.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Task {
    /// Between its own slots, by the processes of hands.
    Batches {
        /// The block whose processes it carries out, which can be the machine itself.
        station: BlockId,
        /// How often it does in its rated speed what a hand does once.
        pace: f32,
        /// What it has in place of the tool in the other hand.
        tool: Option<Ingredient>,
    },
    /// On the anvil in front of it.
    Beats {
        /// The hardest metal that the hammer moves, by the anvil that this takes.
        tier: u8,
        /// How often the hammer comes down in one turn of the shaft.
        cams: f32,
        /// By which share of a stroke the cams sit ahead of those of other hammers.
        phase: f32,
    },
    /// Into the burning forge in front of it, for as long as it runs.
    Blow,
    /// Up a column of such machines, of which the highest one counts for all.
    Lift {
        /// Water comes out here, as good as that of a lake for channels and gutters.
        pours: bool,
    },
}

/// What a machine takes, and what it does with that.
#[derive(Clone, Copy, Debug, PartialEq, TypedBuilder)]
pub struct Machine {
    pub labor: Labor,
    pub kw: f32,
    pub rated_rpm: f32,
    /// Below this speed it does nothing, and lets go of the shaft.
    pub least_rpm: f32,
    pub task: Task,
}

/// How a block takes part in a network, whichever way it lies.
#[derive(Clone, Copy, Debug, PartialEq, TypedBuilder)]
pub struct PowerPart {
    pub kind: PartKind,
    /// The side at which the shaft leaves. All but rotors, whatever has let go and machines on
    /// a stand have another end on the far side.
    pub front: Face,
    /// Whether the shaft goes on at the far side.
    pub through: bool,
    /// The share of the power that gets lost on the way into this part. Gears lose it between
    /// their teeth.
    pub loss: f32,
    /// The most torque that it stands, in N·m.
    #[builder(default)]
    pub limit: Option<f32>,
}

impl PowerPart {
    /// Tell whether this can be the same piece as another one that was there before. A lever
    /// opens and shuts it, and hands change its sails, but none of that mends it.
    pub fn is_same_piece(&self, other: &Self) -> bool {
        let kinds = [self.kind, other.kind];
        let kind = match kinds {
            [PartKind::Clutch { .. }, PartKind::Clutch { .. }]
            | [PartKind::Brake { .. }, PartKind::Brake { .. }]
            | [PartKind::Governor { .. }, PartKind::Governor { .. }]
            | [PartKind::Freewheel { .. }, PartKind::Freewheel { .. }]
            | [PartKind::Gearbox { .. }, PartKind::Gearbox { .. }]
            | [PartKind::Rotor(_), PartKind::Rotor(_)]
            | [PartKind::Wheel(_), PartKind::Wheel(_)] => true,
            [PartKind::Machine(old), PartKind::Machine(new)] => {
                old.labor == new.labor
            },
            [old, new] => old == new,
        };
        kind && self.front == other.front
    }

    /// Tell whether this can turn into another part when somebody moves a lever, or by itself.
    /// Nothing gets stronger by that, or turns around.
    pub fn turns_into(&self, other: &Self) -> bool {
        self.kind.turns_into(other.kind)
            && (self.front, self.limit) == (other.front, other.limit)
            && self.loss.to_bits() == other.loss.to_bits()
    }
}

/// How two parts hold on to each other.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Grip {
    /// End to end at this side of the first one.
    Shaft(Face),
    /// Tooth in tooth. The second one turns so many times as fast.
    Teeth(f32),
    /// By a strap around both of them.
    Strap(Strap),
}

impl Face {
    /// Tell apart the axes, whichever end of one this side is.
    fn axis(self) -> Vec3 {
        self.normal().as_vec3().abs()
    }

    /// Tell whether the side looks along its axis or against it.
    fn sense(self) -> f32 {
        self.normal().as_vec3().element_sum()
    }
}

impl Windmill {
    /// How much faster than rated a mill turns that has nothing to do.
    const FREE: f32 = 1.5;
    /// From this wind on, in meters per second, a mill that nobody holds takes harm.
    pub const STORM: f32 = 15.;
    /// Below this wind a storm is over.
    pub const CALM: f32 = Self::STORM * 0.85;
    /// So many hours of falling snow cover the sails.
    pub const SNOWED: f64 = 3.;
    /// How far the sails reach from the middle of the hub, in blocks.
    pub const REACH: f32 = 3.5;
    /// Mills closer than this many blocks take the wind from each other.
    pub const APART: f64 = 12.;

    /// Tell how fast the mill turns in this wind without any load.
    pub fn free_rpm(&self, wind: f32) -> f32 {
        self.rated_rpm * Self::FREE * wind / self.rated_wind
    }

    /// Tell the most power that this wind can give, in kW. That is in the middle of the line.
    pub fn peak(&self, wind: f32) -> f32 {
        Machine::power(self.stall(wind) / 2., self.free_rpm(wind) / 2.)
    }

    /// Tell the torque with which the wind pushes against sails that stand still.
    pub fn stall(&self, wind: f32) -> f32 {
        let rated = self.sail_kw * f32::from(self.sails);
        Self::start(rated, self.rated_rpm) * (wind / self.rated_wind).powi(2)
    }

    /// Tell the torque at a standstill of something that gives this power at its rated speed.
    fn start(kw: f32, rated_rpm: f32) -> f32 {
        // The straight line passes the rated point at a share of the free speed.
        Machine::torque(kw, rated_rpm) / (1. - 1. / Self::FREE)
    }
}

impl WaterWheel {
    /// Tell how fast the wheel turns without any load, however much water there is.
    pub fn free_rpm(&self) -> f32 {
        self.rated_rpm * Windmill::FREE
    }

    /// Tell the torque with which water of this power pushes against a wheel that stands still.
    pub fn stall(&self, kw: f32) -> f32 {
        Windmill::start(kw, self.rated_rpm)
    }

    /// Tell the most that the wheel gives with water of this power, at the best speed.
    pub fn peak(&self, kw: f32) -> f32 {
        Machine::power(self.stall(kw) / 2., self.free_rpm() / 2.)
    }
}

impl Machine {
    /// The most parts of a pump that lift water in one go, one above the other.
    pub const LIFT: u32 = 8;
    /// So many cells of water are a lake, which nobody can pump out.
    pub const POOL: usize = 600;
    /// A pump takes so many seconds of its rated speed for one cell of a pool.
    pub const CELL: f32 = 4.;
    /// A channel stays full for so many seconds after its pump has stopped, so that no lull of
    /// the wind lays a field dry.
    pub const LULL: f32 = 30.;
    /// Beyond this many times the rated speed nothing gets any faster.
    const RUSH: f32 = 1.5;

    /// Tell the torque behind some power at some speed.
    pub fn torque(kw: f32, rpm: f32) -> f32 {
        kw * 1000. / (rpm * std::f32::consts::TAU / 60.)
    }

    /// Tell the power behind some torque at some speed, in kW.
    pub fn power(torque: f32, rpm: f32) -> f32 {
        torque * rpm * std::f32::consts::TAU / 60. / 1000.
    }

    /// Tell whether the machine does anything at this speed.
    pub fn runs_at(&self, rpm: f32) -> bool {
        rpm.is_finite() && rpm >= self.least_rpm
    }

    /// Tell how many seconds of handwork the machine does in one second, or how often its
    /// hammer comes down.
    pub fn speed(&self, rpm: f32) -> f32 {
        if !self.runs_at(rpm) {
            return 0.;
        }
        match self.task {
            Task::Batches { pace, .. } => {
                pace * (rpm / self.rated_rpm).min(Self::RUSH)
            },
            Task::Blow | Task::Lift { .. } => {
                (rpm / self.rated_rpm).min(Self::RUSH)
            },
            // Every cam that passes lifts the arm, however fast the shaft is.
            Task::Beats { cams, .. } => cams * rpm / 60.,
        }
    }

    /// Leave out when its cams come and whether water comes out, which is all that ever changes
    /// about a machine.
    fn in_step(mut self) -> Self {
        match &mut self.task {
            Task::Beats { phase, .. } => *phase = 0.,
            Task::Lift { pours } => *pours = false,
            Task::Batches { .. } | Task::Blow => {},
        }
        self
    }

    /// Tell whether water comes out of this part of a pump.
    pub fn pours(&self) -> bool {
        self.task == Task::Lift { pours: true }
    }

    /// Tell whether this is a part of a pump.
    pub fn lifts(&self) -> bool {
        matches!(self.task, Task::Lift { .. })
    }

    /// Tell how many strokes a hammer has begun after so many turns of its shaft.
    pub fn strokes(&self, turns: f64) -> f64 {
        match self.task {
            Task::Beats { cams, phase, .. } => {
                turns.abs() * f64::from(cams) + f64::from(phase)
            },
            _ => 0.,
        }
    }

    /// Tell how the machine pulls at its place in a network while it works. Cams pull in jerks,
    /// and those of two hammers with half a stroke between them make up for each other.
    pub fn pull(&self, node: usize) -> Pull {
        let torque = Self::torque(self.kw, self.rated_rpm);
        let jerk = match self.task {
            Task::Beats { phase, .. } => {
                Vec2::from_angle(phase * std::f32::consts::TAU) * torque
            },
            _ => Vec2::ZERO,
        };
        let pull = Pull::builder().node(node).torque(torque);
        pull.least(self.least_rpm).jerk(jerk).build()
    }

    /// Name the block at which hands do the same work, if it has slots of its own for that.
    pub fn station(&self) -> Option<BlockId> {
        match self.task {
            Task::Batches { station, .. } => Some(station),
            _ => None,
        }
    }

    /// Tell whether the machine does what hands do in this way. What takes a harder tool than it
    /// has stays as it is.
    pub fn does(&self, process: &Process) -> bool {
        let Task::Batches { station, tool, .. } = self.task else {
            return false;
        };
        process.is_at(station) && process.is_automatic(tool)
    }

    /// Find the bloom or the ingot on an anvil that this hammer can work on, with what becomes
    /// of it, whether it is still hot enough or not.
    pub fn beats<'a>(&self, anvil: &AnvilView<'a>) -> Option<Workpiece<'a>> {
        let Task::Beats { tier, .. } = self.task else {
            return None;
        };
        let piece = anvil.beaten()?;
        piece.metal.yields_to(tier).then_some(piece)
    }

    /// List every batch that has everything it takes, whether there is room for what comes of it
    /// or not: the slot of the material and the process.
    ///
    /// The first half of the slots is for material, the second one for the products.
    fn ready<'a>(
        &self,
        bench: &Bench,
        content: &'a Content,
    ) -> impl Iterator<Item = (usize, &'a Process)> {
        let station = self.station();
        let half = usize::from(bench.layout.slots) / 2;
        let material = bench.slots.0.iter().take(half).enumerate();
        material
            .filter_map(|(slot, stack)| Some((slot, stack.as_ref()?)))
            .filter_map(move |(slot, stack)| {
                let items = &content.items;
                let process =
                    content.processing.find(station?, Some(stack), items)?;
                let ready =
                    self.does(process) && process.is_fed_by(Some(stack));
                ready.then_some((slot, process))
            })
    }

    /// Find the next batch for which there is also room.
    pub fn batch<'a>(
        &self,
        bench: &Bench,
        content: &'a Content,
    ) -> Option<(usize, &'a Process)> {
        self.ready(bench, content).find(|&batch| {
            let mut bench = *bench;
            bench.carry_out(batch, content)
        })
    }

    /// Tell whether a machine without any batch only misses a barrel for its juice.
    pub fn lacks_tub(&self, bench: &Bench, content: &Content) -> bool {
        let mut ready = self.ready(bench, content);
        ready.any(|batch| {
            let mut bench = *bench;
            bench.tub = Some(Tub {
                barrel: Barrel::default(),
                holds: Barrel::MOST,
            });
            batch.1.is_wet(&content.items) && bench.carry_out(batch, content)
        })
    }
}

/// Everything that a machine has to work with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bench {
    pub layout: Container,
    pub slots: ChestSlots,
    /// The barrel below it, if there is one.
    pub tub: Option<Tub>,
}

impl Bench {
    /// Turn the material of one batch into its products. Without room for all of them the
    /// bench is of no use afterwards.
    pub fn carry_out(
        &mut self,
        (slot, process): (usize, &Process),
        content: &Content,
    ) -> bool {
        let Self { layout, slots, tub } = self;
        let count = process.input.map_or(0, |input| input.count);
        let Some(source) = slots
            .0
            .get_mut(slot)
            .and_then(|slot| ItemStack::take(slot, count))
        else {
            return false;
        };
        let half = usize::from(layout.slots) / 2;
        let Some(row) = slots.0.get_mut(half..2 * half) else {
            return false;
        };
        let mut products = process.products(Some(&source), content).into_iter();
        products.all(|stack| {
            if content.items.is_liquid(stack.item) {
                return tub.as_mut().is_some_and(|tub| tub.pour(stack));
            }
            let def = content.items.def(stack.item);
            let room = |_, slot| {
                let fits = def.filter(|def| layout.takes(half + slot, def));
                fits.map_or(0, |def| def.max_stack)
            };
            stack.store(&mut [&mut *row], room, |_, _, _| {}).is_none()
        })
    }
}

impl Labor {
    /// What players learn from watching it.
    pub fn feat(self) -> Feat {
        match self {
            Self::Grind => Feat::Grind,
            Self::Saw => Feat::Saw,
            Self::Hammer => Feat::Helve,
            Self::Crush => Feat::Crush,
            Self::Press => Feat::Press,
            Self::Blow => Feat::Draft,
            Self::Lift => Feat::Pump,
            Self::Weave => Feat::Weave,
        }
    }
}

impl Quotable for Machine {
    /// Tell what the machine needs.
    fn quote(&self, field: &str) -> Option<String> {
        Some(match field {
            "kw" => self.kw.to_string(),
            "rated" => self.rated_rpm.to_string(),
            "least" => self.least_rpm.to_string(),
            _ => {
                return match (field, self.task) {
                    ("pace", Task::Batches { pace, .. }) => {
                        Some(pace.to_string())
                    },
                    ("cams", Task::Beats { cams, .. }) => {
                        Some(cams.to_string())
                    },
                    _ => None,
                };
            },
        })
    }
}

impl PowerPart {
    /// A pinion turns so many times while a large gear turns once. The radii of 1.692 and
    /// 0.308 blocks fill the two blocks between the shafts.
    pub const RATIO: f32 = 5.5;
    /// The blocks between the shafts of a large gear and its pinion.
    const MESH: i32 = 2;
    /// So many bare shafts carry each other between two stands.
    pub const SPAN: u32 = 4;
    /// The most bearings that one lump of grease is good for.
    pub const GREASED: usize = 8;
    /// The share that every further one costs in addition.
    pub const SAG: f32 = 0.02;
    /// Gears and cams only change while their own shaft is slower than this, in rpm.
    pub const SHIFT: f32 = 3.;

    /// Tell whether a shaft can go on at this side.
    fn ends_at(&self, side: Face) -> bool {
        match self.kind {
            PartKind::Bevel => true,
            _ => {
                side == self.front
                    || self.through && side == self.front.opposite()
            },
        }
    }

    /// Tell whether two gears can mesh here, and how much faster the other one turns.
    fn meshes(&self, other: &Self) -> Option<f32> {
        let ratio = match (self.kind, other.kind) {
            (PartKind::LargeGear, PartKind::Pinion) => Self::RATIO,
            (PartKind::Pinion, PartKind::LargeGear) => 1. / Self::RATIO,
            _ => return None,
        };
        (self.front.axis() == other.front.axis()).then_some(ratio)
    }

    /// List the places where another part could hold on to this one.
    fn neighbors(&self) -> impl Iterator<Item = (IVec3, Option<Face>)> {
        let toothed =
            matches!(self.kind, PartKind::LargeGear | PartKind::Pinion);
        let axis = self.front.axis();
        let part = *self;
        let ends = Face::ALL.into_iter().filter(move |&it| part.ends_at(it));
        let rim = Face::ALL
            .into_iter()
            .filter(move |side| toothed && side.axis() != axis);
        ends.map(|side| (side.normal(), Some(side)))
            .chain(rim.map(|side| (side.normal() * Self::MESH, None)))
    }

    /// Find out how a part in one of those places holds on to this one.
    fn grips(&self, side: Option<Face>, other: &Self) -> Option<Grip> {
        match side {
            Some(side) => {
                other.ends_at(side.opposite()).then_some(Grip::Shaft(side))
            },
            None => self.meshes(other).map(Grip::Teeth),
        }
    }

    /// Tell how a shaft at one side of this part turns while the part itself has this speed.
    ///
    /// All speeds count around the positive axes. Bevel gears beside each other roll off
    /// each other, and those at both ends of one shaft turn alike.
    pub fn turn_at(&self, turn: f32, from: Option<Face>, side: Face) -> f32 {
        match (self.kind, from) {
            (PartKind::Bevel, Some(from)) if from.axis() != side.axis() => {
                -turn * from.sense() * side.sense()
            },
            (PartKind::Gearbox { ratio }, _) if side == self.front => {
                turn * ratio
            },
            _ => turn,
        }
    }

    /// Tell how the part turns while the shaft at one side of it has this speed.
    fn turned_from(&self, turn: f32, side: Face) -> f32 {
        match self.kind {
            PartKind::Gearbox { ratio } if side == self.front => turn / ratio,
            _ => turn,
        }
    }

    /// Write the gear of a box the way that a carpenter would, such as `1:3`.
    pub fn gear(&self) -> Option<String> {
        let PartKind::Gearbox { ratio } = self.kind else {
            return None;
        };
        let round = |it: f32| (it * 10.).round() / 10.;
        Some(if ratio >= 1. {
            format!("1:{}", round(ratio))
        } else {
            format!("{}:1", round(1. / ratio))
        })
    }
}

/// Why a network stands still, or is about to break.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Trouble {
    /// A part of it lies in land that is not in memory.
    Edge,
    /// Two ways around a circle need two speeds here.
    Jam(BlockPos),
    /// Something is in the way of sails, a large gear, a flywheel or a strap here.
    Blocked(BlockPos),
    /// Somebody has set a brake.
    Braked,
    /// More torque goes through this part than it stands.
    Strain(BlockPos),
    /// More torque goes through the chain on this pulley than it stands.
    Taut(BlockPos),
    /// The strap on this pulley slips, and machines behind it stand still.
    Slip(BlockPos),
    /// The sails here have more wind than they stand.
    Storm(BlockPos),
}

impl Trouble {
    /// Name the text that explains it.
    pub fn key(self) -> &'static str {
        match self {
            Self::Edge => "power.edge",
            Self::Jam(_) => "power.jam",
            Self::Blocked(_) => "power.blocked",
            Self::Braked => "power.braked",
            Self::Strain(_) => "power.strain",
            Self::Taut(_) => "power.taut",
            Self::Slip(_) => "power.slip",
            Self::Storm(_) => "power.storm",
        }
    }

    /// Tell whether nothing turns because of it.
    pub fn holds(self) -> bool {
        !matches!(
            self,
            Self::Strain(_) | Self::Taut(_) | Self::Slip(_) | Self::Storm(_)
        )
    }

    /// Name the block that it is about, unless that is the whole network.
    pub fn place(self) -> Option<BlockPos> {
        match self {
            Self::Edge | Self::Braked => None,
            Self::Jam(at)
            | Self::Blocked(at)
            | Self::Strain(at)
            | Self::Taut(at)
            | Self::Slip(at)
            | Self::Storm(at) => Some(at),
        }
    }
}
