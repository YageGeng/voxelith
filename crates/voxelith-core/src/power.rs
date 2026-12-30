//! Turn shafts: which parts hang together, how fast they turn, and how hard it is on them.
//!
//! Power is measured in kW, speed in turns per minute (rpm) and torque in N·m. A network has a
//! single speed, that of its first part. All others turn along at fixed ratios.
use std::collections::{HashMap, hash_map::Entry};

use glam::{IVec3, Vec3};
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use crate::{
    AnvilView, BlockId, BlockPos, ChestSlots, ColumnPos, Container, Content,
    Face, Feat, Forgework, ItemStack, PowerBook, Process, SEA_LEVEL, Workpiece,
    content::Quotable,
};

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
    /// The hub of a windmill.
    Rotor(Windmill),
    /// Does the work.
    Machine(Machine),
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

/// What a machine does, whatever it is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Labor {
    /// Grinds between two stones.
    Grind,
    /// Cuts wood.
    Saw,
    /// Beats the slag out of blooms.
    Hammer,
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
    },
    /// On the anvil in front of it.
    Beats {
        /// The hardest metal that the hammer moves, by the anvil that this takes.
        tier: u8,
        /// How often the hammer comes down in one turn of the shaft.
        cams: f32,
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
    /// The side at which the shaft leaves. All but rotors, open clutches and machines on a
    /// stand have another end on the far side.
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
            | [PartKind::Rotor(_), PartKind::Rotor(_)] => true,
            [old, new] => old == new,
        };
        kind && self.front == other.front
    }
}

/// How two parts hold on to each other.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Grip {
    /// End to end at this side of the first one.
    Shaft(Face),
    /// Tooth in tooth. The second one turns so many times as fast.
    Teeth(f32),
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
    /// How far the sails reach from the middle of the hub, in blocks.
    pub const REACH: f32 = 3.5;
    /// Mills closer than this many blocks take the wind from each other.
    pub const APART: f64 = 12.;

    /// Tell how fast the mill turns in this wind without any load.
    pub fn free_rpm(&self, wind: f32) -> f32 {
        self.rated_rpm * Self::FREE * wind / self.rated_wind
    }

    /// Tell the torque with which the wind pushes against sails that stand still.
    pub fn stall(&self, wind: f32) -> f32 {
        // The straight line passes the rated point at a share of the free speed.
        let share = 1. - 1. / Self::FREE;
        let rated = Machine::torque(
            self.sail_kw * f32::from(self.sails),
            self.rated_rpm,
        );
        rated / share * (wind / self.rated_wind).powi(2)
    }
}

impl Machine {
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

    /// Tell how many seconds of handwork the machine does in one second, or how often its
    /// hammer comes down.
    pub fn speed(&self, rpm: f32) -> f32 {
        if !rpm.is_finite() || rpm < self.least_rpm {
            return 0.;
        }
        match self.task {
            Task::Batches { pace, .. } => {
                pace * (rpm / self.rated_rpm).min(Self::RUSH)
            },
            // Every cam that passes lifts the arm, however fast the shaft is.
            Task::Beats { cams, .. } => cams * rpm / 60.,
        }
    }

    /// Name the block at which hands do the same work, if it has slots of its own for that.
    pub fn station(&self) -> Option<BlockId> {
        match self.task {
            Task::Batches { station, .. } => Some(station),
            Task::Beats { .. } => None,
        }
    }

    /// Find the bloom on an anvil that this hammer can work on, whether it is still hot enough
    /// or not.
    pub fn bloom<'a>(&self, anvil: &AnvilView<'a>) -> Option<Forgework<'a>> {
        let Task::Beats { tier, .. } = self.task else {
            return None;
        };
        let Workpiece { metal, shape, .. } = anvil.piece().ok()?;
        let (shape, billet) = shape?;
        (shape.refines && metal.yields_to(tier))
            .then_some((metal, shape, billet))
    }

    /// Find the next batch that has everything it takes and room for what comes of it: the
    /// slot of the material and the process.
    ///
    /// The first half of the slots is for material, the second one for the products.
    pub fn batch<'a>(
        &self,
        slots: &ChestSlots,
        layout: Container,
        content: &'a Content,
    ) -> Option<(usize, &'a Process)> {
        let station = self.station()?;
        let half = usize::from(layout.slots) / 2;
        let material = slots.0.iter().take(half).enumerate();
        material
            .filter_map(|(slot, stack)| Some((slot, stack.as_ref()?)))
            .filter_map(|(slot, stack)| {
                let items = &content.items;
                let process =
                    content.processing.find(station, Some(stack), items)?;
                let ready =
                    process.is_automatic() && process.is_fed_by(Some(stack));
                ready.then_some((slot, process))
            })
            .find(|&(slot, process)| {
                let mut slots = *slots;
                Self::carry_out(&mut slots, layout, (slot, process), content)
            })
    }

    /// Turn the material of one batch into its products. Without room for all of them the
    /// slots are of no use afterwards.
    pub fn carry_out(
        slots: &mut ChestSlots,
        layout: Container,
        (slot, process): (usize, &Process),
        content: &Content,
    ) -> bool {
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
    /// The share that every further one costs in addition.
    pub const SAG: f32 = 0.02;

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
            _ => turn,
        }
    }
}

/// One part of a network.
#[derive(Clone, Copy, Debug, PartialEq, TypedBuilder)]
pub struct PowerNode {
    pub pos: BlockPos,
    pub part: PowerPart,
    /// Its speed as a multiple of that of the first part, below zero for the other way round.
    pub turn: f32,
    /// The part that turns it if the first one is the source, by its place in the list.
    #[builder(default)]
    parent: Option<usize>,
    /// The side at which that one is. Teeth have none.
    #[builder(default)]
    pub from: Option<Face>,
    /// Bits in the order of [`Face::ALL`] for the sides at which a shaft goes on.
    #[builder(default)]
    pub sides: u8,
    /// The share of the power that arrives from the parent.
    #[builder(default = 1.)]
    pass: f32,
    /// The share that arrives from the first part.
    #[builder(default = 1.)]
    reach: f32,
    /// How many bare shafts lie in a row up to here.
    #[builder(default)]
    span: u32,
}

/// Everything that turns together.
///
/// The parts are in the order in which a search from the first one finds them, so that
/// everybody comes after their parent.
#[derive(Clone, Debug, PartialEq, TypedBuilder)]
pub struct PowerNetwork {
    pub nodes: Vec<PowerNode>,
    /// Where two ways around a circle would need two speeds, so that nothing can turn.
    #[builder(default)]
    pub jam: Option<BlockPos>,
    /// Where the network, or what it sweeps, goes on into land that is not in memory.
    #[builder(default)]
    pub edge: Option<BlockPos>,
    /// Every column with a cell that decides about the network, whether there is a part in it
    /// or not. As soon as one of them comes or goes, somebody has to search again.
    #[builder(default)]
    pub columns: Vec<ColumnPos>,
}

/// A source at one part, as a straight line from its torque at a standstill to its free speed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drive {
    pub node: usize,
    pub stall: f32,
    pub free: f32,
}

/// A machine with something to do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pull {
    pub node: usize,
    pub torque: f32,
    pub least: f32,
}

/// Where the sources and the loads of a network come to rest.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Balance {
    /// The speed of the first part, in rpm.
    pub speed: f32,
    /// How much torque goes through each part, as a share of what it stands.
    pub strain: Vec<f32>,
    /// The loads that the network is too slow for, by their places in the list of loads.
    pub shed: Vec<usize>,
}

impl PowerNetwork {
    /// How much slower or faster than the first part anything may turn.
    const TURNS: std::ops::RangeInclusive<f32> = 1e-4..=1e4;

    /// Follow the shafts and gears from one part to all that hang together with it.
    ///
    /// The way of the power decides about the losses, so the search begins at the windmill
    /// with the most sails if there is any.
    pub fn explore(
        start: BlockPos,
        book: &PowerBook,
        cell: impl Fn(BlockPos) -> Option<BlockId>,
    ) -> Option<Self> {
        let network = Self::follow(start, book, &cell)?;
        let sails = |node: &&PowerNode| match node.part.kind {
            PartKind::Rotor(mill) => Some(mill.sails),
            _ => None,
        };
        let mills = network.nodes.iter().filter(|it| sails(it).is_some());
        // The place decides between equals, so that every start finds the same network.
        let best = mills
            .max_by_key(|node| (sails(node), node.pos.0.to_array()))
            .map(|node| node.pos);
        match best {
            Some(best) if best != start => Self::follow(best, book, &cell),
            _ => Some(network),
        }
    }

    /// List the parts that hold on to the one in a cell right away.
    pub fn joined(
        pos: BlockPos,
        book: &PowerBook,
        cell: impl Fn(BlockPos) -> Option<BlockId>,
    ) -> impl Iterator<Item = BlockPos> {
        let part = cell(pos).and_then(|block| book.part(block).copied());
        let ways = part.map(|part| {
            let ways: Vec<_> = part.neighbors().collect();
            ways.into_iter().map(move |it| (part, it))
        });
        ways.into_iter()
            .flatten()
            .filter_map(move |(part, (way, side))| {
                let near = BlockPos(pos.0 + way);
                let other = book.part(cell(near)?)?;
                part.grips(side, other).map(|_| near)
            })
    }

    /// Search from this part on, the nearest ones first.
    // ponytail: every edit searches its whole network again, which takes a tenth of a
    // millisecond for a thousand parts. Split and join networks if anybody builds far more.
    fn follow(
        start: BlockPos,
        book: &PowerBook,
        cell: impl Fn(BlockPos) -> Option<BlockId>,
    ) -> Option<Self> {
        let part = *book.part(cell(start)?)?;
        let first = PowerNode::builder().pos(start).part(part).turn(1.);
        let mut network = Self::builder().nodes(vec![first.build()]).build();
        let mut places = HashMap::from([(start, 0)]);
        let mut next = 0;
        while let Some(&node) = network.nodes.get(next) {
            for pos in node.swept().chain([node.pos]) {
                network.look(pos, &cell);
            }
            let mut sides = 0;
            for (way, side) in node.part.neighbors() {
                let pos = BlockPos(node.pos.0 + way);
                let Some(block) = network.look(pos, &cell) else {
                    continue;
                };
                let Some(&part) = book.part(block) else {
                    continue;
                };
                let Some(grip) = node.part.grips(side, &part) else {
                    continue;
                };
                if let Grip::Shaft(side) = grip {
                    sides |= 1 << side as u8;
                }
                let mut new = node.joined(next, pos, part, grip);
                // No shaft of wood stands such a speed, and no number would after a few more.
                if !Self::TURNS.contains(&new.turn.abs()) {
                    network.jam = network.jam.or(Some(pos));
                    new.turn = node.turn;
                }
                match places.entry(pos) {
                    Entry::Vacant(place) => {
                        place.insert(network.nodes.len());
                        network.nodes.push(new);
                    },
                    // A frame of bevel gears turns either way, so only the speed counts.
                    Entry::Occupied(place) => {
                        let known = network.nodes.get(*place.get());
                        let known = known.expect("numbered part").turn;
                        if (new.turn / known).abs().ln().abs() > 0.01 {
                            network.jam = network.jam.or(Some(pos));
                        }
                    },
                }
            }
            if let Some(node) = network.nodes.get_mut(next) {
                node.sides = sides;
            }
            next += 1;
        }
        Some(network)
    }

    /// Read a cell that decides about the network, and remember on whose land that depends.
    fn look(
        &mut self,
        pos: BlockPos,
        cell: impl Fn(BlockPos) -> Option<BlockId>,
    ) -> Option<BlockId> {
        let column = pos.column();
        if self.columns.last() != Some(&column)
            && !self.columns.contains(&column)
        {
            self.columns.push(column);
        }
        let block = cell(pos);
        // Nothing lies above or below the world.
        if block.is_none() && pos.in_world() {
            self.edge = self.edge.or(Some(pos));
        }
        block
    }

    /// Find where everything comes to rest: the speed at which the sources give as much as
    /// the machines take.
    ///
    /// Whoever would turn too slowly lets go, beginning with those that need the fastest
    /// shaft, so that nobody holds up all others. Once it turns well enough, each of them gets
    /// another chance, because the one that was too heavy may only have gone after it.
    pub fn balance(&self, drives: &[Drive], loads: &[Pull]) -> Balance {
        let node = |at: usize| self.nodes.get(at);
        // Everything is counted at the shaft of the first part. Whatever hangs at the end of a
        // long shaft is so heavy there that the rest would get lost behind it in an `f32`.
        let mut pull = 0.;
        let mut wanted = Vec::with_capacity(loads.len());
        for (place, load) in loads.iter().enumerate() {
            let Some(node) = node(load.node) else {
                continue;
            };
            let [turn, reach] = [node.turn.abs(), node.reach].map(f64::from);
            let torque = f64::from(load.torque) * turn / reach;
            pull += torque;
            wanted.push((f64::from(load.least) / turn, torque, place));
        }
        let sources: Vec<(f64, f64)> = drives
            .iter()
            .filter_map(|drive| {
                let node = node(drive.node)?;
                let [turn, reach] =
                    [node.turn.abs(), node.reach].map(f64::from);
                let stall = f64::from(drive.stall) * turn * reach;
                (stall > 0. && drive.free > 0.)
                    .then_some((stall, f64::from(drive.free) / turn))
            })
            .collect();
        // The last one needs the fastest shaft, and lets go first.
        wanted.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut shed: Vec<(f64, f64, usize)> = Vec::new();
        let mut speed;
        loop {
            speed = Self::meet(sources.clone(), pull);
            match wanted.last() {
                Some(&last) if speed < last.0 => {
                    pull -= last.1;
                    shed.push(last);
                    wanted.pop();
                },
                _ => break,
            }
        }
        let mut most = wanted.last().map_or(0., |it| it.0);
        shed.reverse();
        shed.retain(|&(least, torque, _)| {
            let with = Self::meet(sources.clone(), pull + torque);
            let fits = with >= most.max(least);
            if fits {
                (most, speed) = (most.max(least), with);
                pull += torque;
            }
            !fits
        });
        let shed: Vec<_> = shed.into_iter().map(|it| it.2).collect();
        let speed = speed as f32;
        Balance {
            speed,
            strain: self.strain(speed, drives, loads, &shed),
            shed,
        }
    }

    /// Find the speed at which some sources give just this torque. Whoever would have to turn
    /// faster than its wind is left out and only turns along.
    fn meet(mut sources: Vec<(f64, f64)>, pull: f64) -> f64 {
        loop {
            let stall: f64 = sources.iter().map(|it| it.0).sum();
            let slope: f64 = sources.iter().map(|it| it.0 / it.1).sum();
            if slope <= 0. {
                return 0.;
            }
            let speed = ((stall - pull) / slope).max(0.);
            let before = sources.len();
            // Without them the rest is faster still, so none of them ever comes back.
            sources.retain(|it| it.1 > speed);
            if sources.len() == before || sources.is_empty() {
                return speed;
            }
        }
    }

    /// Add up from the far ends what goes through each part.
    fn strain(
        &self,
        speed: f32,
        drives: &[Drive],
        loads: &[Pull],
        shed: &[usize],
    ) -> Vec<f32> {
        // What each part passes on to its children, below zero if they drive it.
        let mut flows = vec![0.; self.nodes.len()];
        for (place, load) in loads.iter().enumerate() {
            if let Some(flow) = flows.get_mut(load.node)
                && !shed.contains(&place)
            {
                *flow += load.torque;
            }
        }
        for drive in drives {
            let turn = self.nodes.get(drive.node).map_or(0., |it| it.turn);
            let left = 1. - speed * turn.abs() / drive.free;
            if let Some(flow) = flows.get_mut(drive.node)
                && left > 0.
            {
                *flow -= drive.stall * left;
            }
        }
        let mut most: Vec<f32> =
            flows.iter().map(|it: &f32| it.abs()).collect();
        for (place, node) in self.nodes.iter().enumerate().rev() {
            // A gear bears what all of its pinions take together.
            let own = flows.get(place).copied().unwrap_or_default();
            if let Some(most) = most.get_mut(place) {
                *most = most.max(own.abs());
            }
            let Some((parent, above)) =
                node.parent.and_then(|at| Some((at, self.nodes.get(at)?)))
            else {
                continue;
            };
            // Torque grows where the shaft slows down, and the losses always cost the source.
            let gear = (node.turn / above.turn).abs();
            let flow = if own > 0. {
                own * gear / node.pass
            } else {
                own * gear * node.pass
            };
            if let Some(sum) = flows.get_mut(parent) {
                *sum += flow;
            }
            if let Some(most) = most.get_mut(parent) {
                *most = most.max(flow.abs());
            }
        }
        let shares = most.into_iter().zip(&self.nodes);
        shares
            .map(|(torque, node)| {
                node.part.limit.map_or(0., |limit| torque / limit)
            })
            .collect()
    }
}

impl PowerNode {
    /// Attach another part to this one, which has a place in the list already.
    fn joined(
        &self,
        place: usize,
        pos: BlockPos,
        part: PowerPart,
        grip: Grip,
    ) -> Self {
        let bare = |part: &PowerPart| {
            let upright = part.front.axis() == Vec3::Y;
            part.kind == PartKind::Axle && !upright
        };
        let span = if bare(&part) { self.span + 1 } else { 0 };
        let (turn, from, loss) = match grip {
            Grip::Teeth(ratio) => {
                (-self.turn * ratio, None, part.loss.max(self.part.loss))
            },
            Grip::Shaft(side) => {
                let turn = self.part.turn_at(self.turn, self.from, side);
                let sag = f32::from(span > PowerPart::SPAN) * PowerPart::SAG;
                // Gears lose nothing on their own shaft.
                let toothed =
                    matches!(part.kind, PartKind::LargeGear | PartKind::Pinion);
                let loss = if toothed { 0. } else { part.loss };
                (turn, Some(side.opposite()), loss + sag)
            },
        };
        let pass = 1. - loss;
        Self::builder()
            .pos(pos)
            .part(part)
            .turn(turn)
            .parent(Some(place))
            .from(from)
            .pass(pass)
            // A shaft of any length passes something on.
            .reach((self.reach * pass).max(1e-6))
            .span(span)
            .build()
    }
}

/// How good a place is for a windmill, which players see at its hub.
#[derive(
    Clone, Copy, Debug, PartialEq, Serialize, Deserialize, TypedBuilder,
)]
pub struct WindSite {
    /// The height of the hub.
    pub height: i32,
    /// The share of the views around that nothing blocks.
    pub open: f32,
    /// The share of the open sea around.
    pub coast: f32,
    /// How many other mills take the wind away.
    pub crowd: u8,
    /// Something above keeps all wind out.
    pub roofed: bool,
}

/// What costs a mill the most of its wind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SiteFlaw {
    Roofed,
    Low,
    Hidden,
    Crowded,
}

impl SiteFlaw {
    /// Name the text that explains it.
    pub fn key(self) -> &'static str {
        match self {
            Self::Roofed => "wind.roofed",
            Self::Low => "wind.low",
            Self::Hidden => "wind.hidden",
            Self::Crowded => "wind.crowded",
        }
    }
}

impl WindSite {
    /// The wind over open land near the sea in fair weather, in meters per second.
    pub const FAIR: f32 = 8.;
    /// How far around a hill or a wood still takes some of the wind.
    pub const VIEW: i32 = 32;
    /// How the directions rise, in blocks per block: level, over a tree and over a hill.
    const RISES: [f32; 3] = [0., 0.2, 0.45];
    /// The share of the wind that gets over obstacles all around.
    const LEE: f32 = 0.35;
    /// The part of the wind at the height of the sea, what the way up adds to it, and the
    /// blocks over which it does so.
    const HEIGHT: (f32, f32, f32) = (0.7, 0.5, 80.);
    /// No mountain has more than this.
    const PEAK: f32 = 1.3;
    /// What the open sea adds.
    const SEA: f32 = 0.35;
    /// What each other mill costs, and how many of them count.
    const WAKE: (f32, u8) = (0.25, 2);

    /// Look around from a hub in eight directions, each at several angles. What is close
    /// hides more than what is far away.
    pub fn view(hub: BlockPos, blocks: impl Fn(BlockPos) -> bool) -> f32 {
        const WAYS: [(f32, f32); 8] = [
            (1., 0.),
            (0.71, 0.71),
            (0., 1.),
            (-0.71, 0.71),
            (-1., 0.),
            (-0.71, -0.71),
            (0., -1.),
            (0.71, -0.71),
        ];
        let views = WAYS
            .into_iter()
            .flat_map(|way| Self::RISES.map(|rise| (way, rise)));
        let mut sum = 0.;
        for ((x, z), rise) in views {
            // The tower of the mill itself stands right behind the hub.
            let hit = (3..=Self::VIEW).step_by(2).find(|&far| {
                // Only the way is short enough for these numbers.
                let way = Vec3::new(x, rise, z) * far as f32 + 0.5;
                blocks(BlockPos(hub.0 + way.floor().as_ivec3()))
            });
            sum += hit.map_or(1., |far| far as f32 / Self::VIEW as f32 * 0.5);
        }
        sum / (WAYS.len() * Self::RISES.len()) as f32
    }

    /// Tell what the height does.
    fn lift(&self) -> f32 {
        let (sea, more, way) = Self::HEIGHT;
        let up = (self.height - SEA_LEVEL) as f32;
        (sea + more * up / way).clamp(0.4, Self::PEAK)
    }

    /// Tell what the land around leaves.
    fn shelter(&self) -> f32 {
        Self::LEE + (1. - Self::LEE) * self.open
    }

    /// Tell what other mills leave.
    fn wake(&self) -> f32 {
        let (each, most) = Self::WAKE;
        1. - each * f32::from(self.crowd.min(most))
    }

    /// Tell which part of the fair wind arrives here.
    pub fn factor(&self) -> f32 {
        if self.roofed {
            return 0.;
        }
        let sea = 1. + Self::SEA * self.coast;
        self.lift() * self.shelter() * self.wake() * sea
    }

    /// Name what costs the most here, unless the place is good.
    pub fn flaw(&self) -> Option<SiteFlaw> {
        if self.roofed {
            return Some(SiteFlaw::Roofed);
        }
        let costs = [
            (self.shelter(), SiteFlaw::Hidden),
            (self.lift(), SiteFlaw::Low),
            (self.wake(), SiteFlaw::Crowded),
        ];
        let worst = costs.into_iter().min_by(|a, b| a.0.total_cmp(&b.0));
        worst.filter(|it| it.0 < 0.85).map(|(_, flaw)| flaw)
    }
}

/// Why a network stands still, or is about to break.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Trouble {
    /// A part of it lies in land that is not in memory.
    Edge,
    /// Two ways around a circle need two speeds here.
    Jam(BlockPos),
    /// Something is in the way of the sails or of a large gear here.
    Blocked(BlockPos),
    /// Somebody has set a brake.
    Braked,
    /// More torque goes through this part than it stands.
    Strain(BlockPos),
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
            Self::Storm(_) => "power.storm",
        }
    }

    /// Tell whether nothing turns because of it.
    pub fn holds(self) -> bool {
        !matches!(self, Self::Strain(_) | Self::Storm(_))
    }

    /// Name the block that it is about, unless that is the whole network.
    pub fn place(self) -> Option<BlockPos> {
        match self {
            Self::Edge | Self::Braked => None,
            Self::Jam(at)
            | Self::Blocked(at)
            | Self::Strain(at)
            | Self::Storm(at) => Some(at),
        }
    }
}

impl PowerNode {
    /// Tell how far from its shaft this part sweeps, which is nowhere for most of them.
    fn reach_around(&self) -> f32 {
        match self.part.kind {
            PartKind::LargeGear => 1.5,
            PartKind::Rotor(_) => Windmill::REACH,
            _ => 0.,
        }
    }

    /// Tell whether this part needs some free cells around.
    pub fn is_sweeping(&self) -> bool {
        self.reach_around() > 0.
    }

    /// Tell whether a cell is one of those in [`Self::swept`].
    pub fn sweeps(&self, pos: BlockPos) -> bool {
        let way = (pos.0 - self.pos.0).as_vec3();
        let reach = self.reach_around();
        way != Vec3::ZERO
            && way.dot(self.part.front.normal().as_vec3()) == 0.
            && way.length_squared() <= reach * reach
    }

    /// List the cells that this part sweeps when it turns, which have to be free.
    pub fn swept(&self) -> impl Iterator<Item = BlockPos> + use<> {
        let reach = self.reach_around();
        let across = |face: Face| self.part.front.axis() != face.axis();
        let mut plane = [Face::East, Face::Up, Face::South]
            .into_iter()
            .filter(|&it| across(it))
            .map(Face::normal);
        let [a, b] =
            [plane.next(), plane.next()].map(Option::unwrap_or_default);
        let most = reach as i32;
        let pos = self.pos.0;
        (-most..=most)
            .flat_map(move |x| (-most..=most).map(move |y| (x, y)))
            .filter(move |&(x, y)| {
                let far = (x * x + y * y) as f32;
                far > 0. && far <= reach * reach
            })
            .map(move |(x, y)| BlockPos(pos + a * x + b * y))
    }
}
