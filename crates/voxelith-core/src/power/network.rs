//! Follow what hangs together, and find where it comes to rest.
use std::collections::{BTreeMap, BTreeSet, HashMap, hash_map::Entry};

use glam::{IVec3, Vec2, Vec3};
use typed_builder::TypedBuilder;

use super::{
    Grip, PartKind, PowerLand, PowerPart, Strap, Windmill, curve::Curve,
};
use crate::{BlockId, BlockPos, ColumnPos, Face, PowerBook};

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
    /// The strap on this part, wherever it leads.
    #[builder(default)]
    pub strap: Option<Strap>,
    /// Whether the parent turns this part by that strap.
    #[builder(default)]
    tied: bool,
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
    /// How many times the weight of everything else its flywheels add.
    #[builder(default)]
    pub heft: f32,
    /// The parts that hang on a strap that can slip.
    #[builder(default)]
    belts: Vec<usize>,
    #[builder(default)]
    freewheels: Vec<usize>,
    /// The flywheels, and how much of their work each of them does when they run out.
    #[builder(default)]
    flywheels: Vec<(usize, f32)>,
}

/// A source at one part, as a straight line from its torque at a standstill to its free speed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drive {
    pub node: usize,
    pub stall: f32,
    pub free: f32,
}

/// A machine with something to do.
#[derive(Clone, Copy, Debug, PartialEq, TypedBuilder)]
pub struct Pull {
    pub node: usize,
    pub torque: f32,
    pub least: f32,
    /// Those with a higher number let go before all others.
    #[builder(default)]
    pub rank: u8,
    /// The jerks of its cams. The angle tells when they come within a stroke.
    #[builder(default)]
    pub jerk: Vec2,
}

/// Where the sources and the loads of a network come to rest.
#[derive(Clone, Debug, Default, PartialEq, TypedBuilder)]
pub struct Balance {
    /// The speed of the first part, in rpm.
    #[builder(default)]
    pub speed: f32,
    /// The speed that it would have if nobody let go, however slow that is.
    pub loaded: f32,
    /// How many times the weight of everything else the flywheels add that count for this.
    #[builder(default)]
    pub heft: f32,
    /// How much torque goes through each part, as a share of what it stands.
    #[builder(default)]
    pub strain: Vec<f32>,
    /// The loads that the network is too slow for, by their places in the list of loads.
    #[builder(default)]
    pub shed: Vec<usize>,
    /// The loads that a strap is too weak for, each with the part that hangs on that.
    #[builder(default)]
    pub slipped: Vec<(usize, usize)>,
    /// How much torque goes through each strap, as a share of what that stands, by the part
    /// that hangs on it.
    #[builder(default)]
    pub links: Vec<(usize, f32)>,
    /// Freewheels whose front is faster than anything behind them could be, or turns that.
    #[builder(default)]
    pub loose: Vec<usize>,
}

/// What a machine asks for, counted at the shaft of the first part.
#[derive(Clone, Copy, Debug)]
struct Want {
    /// Its place in the list of loads.
    place: usize,
    least: f64,
    torque: f64,
}

/// What goes through every part of a network, below zero from the children to the parent.
#[derive(TypedBuilder)]
struct Flows {
    torque: Vec<f32>,
    /// What the machines at work behind each part take, see [`Pull::takes`].
    takes: Vec<Vec3>,
    /// The same for the whole network.
    all: Vec3,
    /// What each part takes itself, or gives below zero, and the same as above for it alone.
    own: Vec<f32>,
    own_takes: Vec<Vec3>,
}

impl Flows {
    /// Read what goes over from a parent to a part.
    fn arriving(&self, place: usize) -> f32 {
        self.torque.get(place).copied().unwrap_or_default()
    }

    /// Add up what the machines take at the far side of the power, if this torque goes from
    /// its parent to a part, or back below zero.
    fn far(&self, place: usize, torque: f32) -> Vec3 {
        let own = self.takes.get(place).copied().unwrap_or_default();
        let far = if torque < 0. { self.all - own } else { own };
        // The rest of a sum is no machine.
        let counts = far.z > 1e-3 * self.all.z;
        if counts { far } else { Vec3::ZERO }
    }
}

/// What the shafts at one part bear.
#[derive(Clone, Copy, Default)]
struct Bears {
    /// The one that bears the most, at its worst moment.
    most: f32,
    /// All torque that comes in.
    gains: f32,
    /// All that goes on from here, with the jerks in that.
    gives: Vec3,
}

impl Bears {
    /// Add a shaft with some torque that leaves here, or arrives below zero, and the machines at
    /// the far side of it.
    fn add(&mut self, torque: f32, far: Vec3, jerk: f32) {
        let with = PowerNetwork::jerked(torque, far);
        self.most = self.most.max(PowerNetwork::felt(with, jerk));
        if torque > 0. {
            self.gives += with;
        } else {
            self.gains -= torque;
        }
    }

    /// Tell how much a part bears. The teeth of a gear pass on what all shafts bring together,
    /// and any other part only what goes through one of them.
    fn total(&self, kind: PartKind, jerk: f32) -> f32 {
        let toothed = matches!(
            kind,
            PartKind::Bevel | PartKind::LargeGear | PartKind::Pinion
        );
        if toothed {
            let torque = self.gives.z.max(self.gains);
            PowerNetwork::felt(self.gives.truncate().extend(torque), jerk)
        } else {
            self.most
        }
    }
}

impl Balance {
    /// List the parts that hang on straps that slip.
    pub fn slipping(&self) -> BTreeSet<usize> {
        self.slipped.iter().map(|it| it.1).collect()
    }
}

impl Pull {
    /// Count the jerks and the torque at the shaft of the first part, without any losses.
    fn takes(&self, turn: f32) -> Vec3 {
        self.jerk.extend(self.torque) * turn.abs()
    }
}

/// Which machines keep going, see [`PowerNetwork::settle`].
struct Rest {
    speed: f64,
    /// Those that let go because the shaft is too slow for them.
    shed: Vec<usize>,
    /// Those that could turn, but are too much for their belt.
    slipped: Vec<usize>,
}

/// What a balance is about, whoever lets go in the end.
#[derive(TypedBuilder)]
struct Forces<'a> {
    network: &'a PowerNetwork,
    curve: Curve,
    wants: Vec<Want>,
    drives: &'a [Drive],
    loads: &'a [Pull],
    /// The speed from which everything comes to rest, and the flywheels that count until then.
    rpm: f32,
    flywheels: Vec<(usize, f32)>,
}

/// Where everything comes to rest if some machines have let go of their straps.
#[derive(TypedBuilder)]
struct Trial {
    rest: Rest,
    /// The machines that stand still then.
    still: Vec<bool>,
    /// The speed that counts, and whether everything runs out at it.
    now: (f32, bool),
    flows: Flows,
}

impl Forces<'_> {
    /// Try it without those that are `idle`. The ones that are too much for their belt all
    /// `alone` are among these.
    fn rest(&self, idle: &[bool], alone: &[Option<usize>]) -> Trial {
        let rest = PowerNetwork::settle(&self.curve, &self.wants, idle, alone);
        let mut still = idle.to_vec();
        for &place in &rest.shed {
            if let Some(still) = still.get_mut(place) {
                *still = true;
            }
        }
        let speed = rest.speed as f32;
        let coasts = self.rpm > speed && !self.flywheels.is_empty();
        let now = (if coasts { self.rpm } else { speed }, coasts);
        let flows = self.network.flows(now, self, &still);
        let trial = Trial::builder().rest(rest).still(still);
        trial.now(now).flows(flows).build()
    }
}

/// A strap that has to pass on more than it can.
#[derive(TypedBuilder)]
struct Excess {
    torque: f32,
    /// The machines at its far side, see [`Flows::far`].
    far: Vec3,
    /// The work of those that are running, with the jerks in it, and of those that stay.
    #[builder(default)]
    work: Vec3,
    #[builder(default)]
    kept: Vec3,
    /// Whether these are below the strap in the network.
    is_down: bool,
    limit: f32,
}

impl PowerNetwork {
    /// How much slower or faster than the first part anything may turn.
    const TURNS: std::ops::RangeInclusive<f32> = 1e-4..=1e4;
    /// No flywheels add more than so many times the weight of the rest.
    const HEFT: f32 = 5.;
    /// The part of their torque by which cams jerk at a shaft without any flywheel.
    pub const JERK: f32 = 0.25;

    /// Follow the shafts and gears from one part to all that hang together with it.
    ///
    /// The way of the power decides about the losses, so the search begins at the strongest
    /// source if there is any.
    pub fn explore(
        start: BlockPos,
        book: &PowerBook,
        land: &impl PowerLand,
    ) -> Option<Self> {
        let network = Self::follow(start, book, land)?;
        let sources = network.nodes.iter();
        let sources =
            sources.filter_map(|it| Some((it.part.kind.gives()?, it.pos)));
        // The place decides between equals, so that every start finds the same network.
        let best = sources.max_by(|a, b| {
            let places = [a, b].map(|it| it.1.0.to_array());
            a.0.total_cmp(&b.0).then(places[0].cmp(&places[1]))
        });
        let best = best.map(|it| it.1);
        match best {
            Some(best) if best != start => Self::follow(best, book, land),
            _ => Some(network),
        }
    }

    /// List the parts that hold on to the one in a cell right away.
    pub fn joined(
        pos: BlockPos,
        book: &PowerBook,
        land: &impl PowerLand,
    ) -> impl Iterator<Item = BlockPos> {
        let part = land.block(pos).and_then(|block| book.part(block));
        let first = part.map(|&part| Self::first(pos, part, land));
        let mut near = Vec::new();
        if let Some(node) = first {
            let look = |at| land.block(at);
            node.holds(book, land, look, |it| near.push(it.0));
        }
        near.into_iter()
    }

    /// Begin a list with this part.
    fn first(
        pos: BlockPos,
        part: PowerPart,
        land: &impl PowerLand,
    ) -> PowerNode {
        let node = PowerNode::builder().pos(pos).part(part).turn(1.);
        node.strap(PowerNode::strapped(pos, &part, land)).build()
    }

    /// Search from this part on, the nearest ones first.
    // ponytail: every edit searches its whole network again, which takes a tenth of a
    // millisecond for a thousand parts. Split and join networks if anybody builds far more.
    fn follow(
        start: BlockPos,
        book: &PowerBook,
        land: &impl PowerLand,
    ) -> Option<Self> {
        let part = *book.part(land.block(start)?)?;
        let first = Self::first(start, part, land);
        let mut network = Self::builder().nodes(vec![first]).build();
        let mut places = HashMap::from([(start, 0)]);
        let mut next = 0;
        let mut held = Vec::new();
        while let Some(&node) = network.nodes.get(next) {
            for pos in node.swept().chain([node.pos]) {
                network.look(pos, land);
            }
            node.holds(
                book,
                land,
                |at| network.look(at, land),
                |it| held.push(it),
            );
            let mut sides = 0;
            for (pos, part, grip) in held.drain(..) {
                if let Grip::Shaft(side) = grip {
                    sides |= 1 << side as u8;
                }
                let mut new = node.joined(next, pos, part, grip);
                new.strap = PowerNode::strapped(pos, &part, land);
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
        network.sort();
        Some(network)
    }

    /// Remember which parts need a closer look at every balance.
    fn sort(&mut self) {
        let mut heft = 0.;
        for (place, node) in self.nodes.iter().enumerate() {
            let turn = node.turn.abs();
            match node.part.kind {
                PartKind::Flywheel { mass } => {
                    heft += mass * turn.powi(2);
                    self.flywheels.push((place, mass * turn));
                },
                PartKind::Freewheel { loose: false } => {
                    self.freewheels.push(place);
                },
                _ => {},
            }
            if node.belt().is_some() {
                self.belts.push(place);
            }
        }
        self.heft = heft.min(Self::HEFT);
    }

    /// Count for each freewheel how many of these parts are behind it, by their places in the
    /// list and in its order. None of the parts is a freewheel itself. One look at every part
    /// answers that for all of them.
    pub fn count_behind(
        &self,
        parts: impl IntoIterator<Item = usize>,
    ) -> Vec<(usize, u32)> {
        if self.freewheels.is_empty() {
            return Vec::new();
        }
        // How many of the parts hang on each one, which counts itself.
        let mut below = vec![0_u32; self.nodes.len()];
        let mut all = 0;
        for part in parts {
            if let Some(count) = below.get_mut(part) {
                *count += 1;
                all += 1;
            }
        }
        for (place, node) in self.nodes.iter().enumerate().rev() {
            let own = below.get(place).copied().unwrap_or_default();
            if let Some(sum) = node.parent.and_then(|at| below.get_mut(at)) {
                *sum += own;
            }
        }
        let wheels = self.freewheels.iter().copied();
        wheels
            .map(|place| {
                let below = below.get(place).copied().unwrap_or_default();
                let wheel = self.nodes.get(place);
                // Whatever does not hang on a wheel that is driven from behind is behind it.
                if wheel.is_some_and(PowerNode::is_driven_from_behind) {
                    (place, all - below)
                } else {
                    (place, below)
                }
            })
            .collect()
    }

    /// Find the strongest source that turns each part, from some with a number for each. Whatever
    /// is in front of a freewheel turns nothing behind it.
    pub fn strongest(
        &self,
        sources: impl IntoIterator<Item = (usize, f32)>,
    ) -> Vec<f32> {
        self.spread(sources, true)
    }

    /// Tell for each part whether some flywheel can keep it going.
    pub fn runs_out(&self) -> Vec<bool> {
        let heavy = self.strongest(self.flywheels.iter().copied());
        heavy.into_iter().map(|it| it > 0.).collect()
    }

    /// Find the freewheels that can let their front go on, although some parts hold the network.
    /// Whatever pushes against something that is held stands still as well, but nothing behind
    /// a freewheel holds its front.
    pub fn frees(
        &self,
        holding: impl IntoIterator<Item = usize>,
    ) -> Vec<usize> {
        if self.freewheels.is_empty() {
            return Vec::new();
        }
        let held = self.spread(holding.into_iter().map(|it| (it, 1.)), false);
        let is_held = |at: usize| held.get(at).is_some_and(|it| *it > 0.);
        // The part right behind each freewheel.
        let mut backs = HashMap::new();
        for (place, node) in self.nodes.iter().enumerate() {
            let Some(parent) = node.parent else { continue };
            if self.is_wheel(place, true) {
                backs.insert(place, parent);
            }
            if self.is_wheel(parent, false) {
                backs.insert(parent, place);
            }
        }
        let wheels = self.freewheels.iter().copied();
        wheels
            .filter(|it| {
                !is_held(*it)
                    && backs.get(it).is_some_and(|&back| is_held(back))
            })
            .collect()
    }

    /// Tell for each part whether it is behind one of these freewheels.
    pub fn behind(&self, wheels: &[usize]) -> Vec<bool> {
        let mut behind = vec![false; self.nodes.len()];
        for &wheel in wheels {
            let from_behind = self.is_wheel(wheel, true);
            let mut below = Vec::with_capacity(self.nodes.len());
            for (place, node) in self.nodes.iter().enumerate() {
                let hangs = node.parent.and_then(|at| below.get(at).copied());
                let hangs = hangs.unwrap_or_default() || place == wheel;
                below.push(hangs);
                if let Some(behind) = behind.get_mut(place) {
                    *behind |= hangs != from_behind && place != wheel;
                }
            }
        }
        behind
    }

    /// Tell whether a part is a freewheel that the search has come to from this side.
    fn is_wheel(&self, place: usize, from_behind: bool) -> bool {
        self.nodes.get(place).is_some_and(|it| {
            it.part.kind == PartKind::Freewheel { loose: false }
                && it.is_driven_from_behind() == from_behind
        })
    }

    /// Carry the highest number of all sources to each part, but only one way through the
    /// freewheels: `forward` like the power, or back like whatever holds it.
    fn spread(
        &self,
        sources: impl IntoIterator<Item = (usize, f32)>,
        forward: bool,
    ) -> Vec<f32> {
        let mut most = vec![0_f32; self.nodes.len()];
        for (place, number) in sources {
            if let Some(here) = most.get_mut(place) {
                *here = here.max(number);
            }
        }
        // Going up or down between a part and its parent, whether that leads from the front of a
        // freewheel to its back.
        let back = |place: usize, parent: usize, up: bool| {
            if up {
                self.is_wheel(place, true)
            } else {
                self.is_wheel(parent, false)
            }
        };
        let ahead = |place, parent, up: bool| back(place, parent, !up);
        let stops = |place, parent, up| {
            if forward {
                back(place, parent, up)
            } else {
                ahead(place, parent, up)
            }
        };
        let from = |most: &[f32], at| most.get(at).copied().unwrap_or(0.);
        for (place, node) in self.nodes.iter().enumerate().rev() {
            let number = from(&most, place);
            if let Some(parent) = node.parent
                && !stops(place, parent, true)
                && let Some(above) = most.get_mut(parent)
            {
                *above = above.max(number);
            }
        }
        for (place, node) in self.nodes.iter().enumerate() {
            let Some(parent) = node.parent else { continue };
            let number = from(&most, parent);
            if !stops(place, parent, false)
                && let Some(here) = most.get_mut(place)
            {
                *here = here.max(number);
            }
        }
        most
    }

    /// Tell how fast the shaft at one side of a part turns, as a multiple of the speed of the
    /// first one, if it has a shaft there.
    pub fn shaft(&self, place: usize, side: Face) -> Option<f32> {
        let node = self.nodes.get(place)?;
        let ends = node.part.ends_at(side);
        ends.then(|| node.part.turn_at(node.turn, node.from, side).abs())
    }

    /// Read a cell that decides about the network, and remember on whose land that depends.
    fn look(
        &mut self,
        pos: BlockPos,
        land: &impl PowerLand,
    ) -> Option<BlockId> {
        let column = pos.column();
        if self.columns.last() != Some(&column)
            && !self.columns.contains(&column)
        {
            self.columns.push(column);
        }
        let block = land.block(pos);
        // Nothing lies above or below the world.
        if block.is_none() && pos.in_world() {
            self.edge = self.edge.or(Some(pos));
        }
        block
    }

    /// Find where everything comes to rest: the speed at which the sources give as much as
    /// the machines take.
    ///
    /// Machines behind a strap that would have to pass on more than it can let go, until the
    /// others are no longer too much for it.
    pub fn balance(&self, drives: &[Drive], loads: &[Pull]) -> Balance {
        self.coast(0., drives, loads)
    }

    /// Find where everything comes to rest from some speed of the first part. As long as that is
    /// faster, the flywheels give what the machines take beyond the wind.
    pub fn coast(&self, rpm: f32, drives: &[Drive], loads: &[Pull]) -> Balance {
        let curve: Curve = drives
            .iter()
            .filter_map(|drive| {
                let node = self.nodes.get(drive.node)?;
                let [turn, reach] =
                    [node.turn.abs(), node.reach].map(f64::from);
                let stall = f64::from(drive.stall) * turn * reach;
                (stall > 0. && drive.free > 0.)
                    .then_some((stall, f64::from(drive.free) / turn))
            })
            .collect();
        let wants = self.wants(loads);
        let all: f64 = wants.iter().map(|it| it.torque).sum();
        let loaded = curve.speed(all) as f32;
        let forces = Forces::builder().network(self).curve(curve).wants(wants);
        let forces = forces.drives(drives).loads(loads).rpm(rpm);
        let mut forces = forces.flywheels(self.flywheels.clone()).build();
        loop {
            let mut done = self.solve(&forces);
            done.loaded = loaded;
            // A flywheel in front of a freewheel cannot help anybody behind it.
            let behind = self.behind(&done.loose);
            let mut fair = forces.flywheels.clone();
            fair.retain(|it| behind.get(it.0).is_some_and(|it| *it));
            if fair.is_empty() || fair.len() == forces.flywheels.len() {
                let heft = forces.flywheels.iter().filter_map(|it| {
                    Some(it.1 * self.nodes.get(it.0)?.turn.abs())
                });
                done.heft = heft.sum::<f32>().min(Self::HEFT);
                return done;
            }
            forces.flywheels = fair;
        }
    }

    /// Find out who has to let go.
    fn solve(&self, forces: &Forces<'_>) -> Balance {
        let loads = forces.loads;
        let mut done = Balance::builder().loaded(0.).build();
        let mut idle = vec![false; loads.len()];
        // The belts that slip under a single machine. Nobody needs them as long as all hold.
        let mut alone: Option<Vec<Option<usize>>> = None;
        let mut trial = loop {
            let known = alone.as_deref().unwrap_or_default();
            let trial = forces.rest(&idle, known);
            let over = self.over(&trial.flows);
            if !over.is_empty() && alone.is_none() {
                // Those would only come and go one after the other.
                let known = self.alone(trial.now.1, forces);
                for (idle, belt) in idle.iter_mut().zip(&known) {
                    *idle = belt.is_some();
                }
                let any = known.iter().any(Option::is_some);
                alone = Some(known);
                if any {
                    continue;
                }
            }
            // Whoever lets go never comes back in here, so this comes to an end.
            let gone = self.slip(over, forces, &trial.still, &idle);
            if gone.is_empty() {
                break trial;
            }
            for &(place, _) in &gone {
                if let Some(idle) = idle.get_mut(place) {
                    *idle = true;
                }
            }
            done.slipped.extend(gone);
        };
        let known = alone.as_deref().unwrap_or_default();
        // The shares of all mills and the jerks change with whoever has let go, so there can be
        // room again for some of them, the first ones first.
        while let Some((place, next)) =
            self.returns(forces, (&trial, known), &mut idle, &done.slipped)
        {
            done.slipped.retain(|it| it.0 != place);
            trial = next;
        }
        let rest = &trial.rest;
        done.speed = rest.speed as f32;
        let alone = rest.slipped.iter();
        let alone = alone.filter_map(|&at| Some((at, (*known.get(at)?)?)));
        done.slipped.extend(alone);
        done.shed.clone_from(&rest.shed);
        (done.strain, done.links) = self.strain(&trial.flows);
        done.loose = self.overrun(trial.now, forces.drives, &trial.flows);
        done
    }

    /// Find the first one of those that have let go who could work along with all others.
    fn returns(
        &self,
        forces: &Forces<'_>,
        (trial, known): (&Trial, &[Option<usize>]),
        idle: &mut [bool],
        gone: &[(usize, usize)],
    ) -> Option<(usize, Trial)> {
        // ponytail: a large workshop only asks whoever is lighter than those behind the same belt
        // that do not fit, though somebody with another way could. Everybody would take a search
        // of the whole network for each of hundreds of machines.
        const ALL: usize = 16;
        let gone: HashMap<_, _> = gone.iter().copied().collect();
        let first = forces.wants.iter().map(|it| it.place);
        let mut misses: Vec<(usize, Vec2, f32)> = Vec::new();
        for place in first {
            let Some(&belt) = gone.get(&place) else {
                continue;
            };
            let load = forces.loads.get(place)?;
            let node = self.nodes.get(load.node)?;
            let jerk = load.jerk / load.torque;
            let torque = load.torque * node.turn.abs() / node.reach;
            let heavy = |it: &(usize, Vec2, f32)| {
                (it.0, it.1) == (belt, jerk) && it.2 <= torque
            };
            if gone.len() > ALL && misses.iter().any(heavy) {
                continue;
            }
            *idle.get_mut(place)? = false;
            let next = forces.rest(idle, known);
            let costs = next.rest.shed.len() > trial.rest.shed.len();
            if !costs && self.over(&next.flows).is_empty() {
                return Some((place, next));
            }
            *idle.get_mut(place)? = true;
            misses.push((belt, jerk, torque));
        }
        None
    }

    /// Find the machines that make a belt on their way slip even if nobody else needs it, and
    /// name that belt for each of them.
    fn alone(&self, coasts: bool, forces: &Forces<'_>) -> Vec<Option<usize>> {
        // A mill behind a belt helps the machines there, and so does a flywheel that runs out.
        let mut driven = vec![false; self.nodes.len()];
        let mills = forces.drives.iter().filter(|it| it.stall > 0.);
        let heavy = forces.flywheels.iter().filter(|_| coasts).map(|it| it.0);
        for source in mills.map(|it| it.node).chain(heavy) {
            if let Some(driven) = driven.get_mut(source) {
                *driven = true;
            }
        }
        for (place, node) in self.nodes.iter().enumerate().rev() {
            if driven.get(place).is_some_and(|it| *it)
                && let Some(above) =
                    node.parent.and_then(|it| driven.get_mut(it))
            {
                *above = true;
            }
        }
        // The belt on the way to each part that bears the least, and how much that is at the
        // shaft of the first part.
        let mut weakest: Vec<Option<(usize, f32)>> =
            Vec::with_capacity(self.nodes.len());
        for (place, node) in self.nodes.iter().enumerate() {
            let above = node.parent.and_then(|at| *weakest.get(at)?);
            // Whatever helps behind one of them helps behind all of those further up.
            let helped = driven.get(place).is_some_and(|it| *it);
            let own = node
                .belt()
                .filter(|_| !helped)
                .map(|belt| (place, belt.limit * node.turn.abs() / node.reach));
            let both = above.into_iter().chain(own);
            weakest.push(both.min_by(|a, b| a.1.total_cmp(&b.1)));
        }
        let loads = forces.loads.iter().map(|load| {
            let node = self.nodes.get(load.node)?;
            let (belt, limit) = (*weakest.get(load.node)?)?;
            let felt = Self::felt(load.takes(node.turn), self.jerk());
            (felt / node.reach > limit).then_some(belt)
        });
        loads.collect()
    }

    /// Tell which part of a jerk the shafts feel. Flywheels take the rest.
    // ponytail: every jerk counts as if all cams turned equally fast. Hammers at different speeds
    // meet now and then, which nobody can feel in a sum over time.
    fn jerk(&self) -> f32 {
        Self::JERK / (1. + self.heft)
    }

    /// Find the jerks in some torque with these machines at its far side, which are the same
    /// share of it as they are of the work there. So mills and losses share in them.
    fn jerked(torque: f32, far: Vec3) -> Vec3 {
        let torque = torque.abs();
        if far.z > 0. {
            (far.truncate() * (torque / far.z)).extend(torque)
        } else {
            Vec3::Z * torque
        }
    }

    /// Tell how much some torque is at its worst moment if a shaft feels this part of the jerks.
    fn felt(with: Vec3, jerk: f32) -> f32 {
        with.z + with.truncate().length() * jerk
    }

    /// Count every load at the shaft of the first part. Whoever needs the fastest shaft comes
    /// last, and so does, among equals, whoever is farthest away and costs the most on the way.
    ///
    /// Whatever hangs at the end of a long shaft is so heavy there that the rest would get lost
    /// behind it in an `f32`.
    fn wants(&self, loads: &[Pull]) -> Vec<Want> {
        let wants = loads.iter().enumerate().filter_map(|(place, load)| {
            let node = self.nodes.get(load.node)?;
            let [turn, reach] = [node.turn.abs(), node.reach].map(f64::from);
            Some(Want {
                place,
                least: f64::from(load.least) / turn,
                torque: f64::from(load.torque) * turn / reach,
            })
        });
        let mut wants: Vec<_> = wants.collect();
        let node = |it: &Want| loads.get(it.place).map(|it| it.node);
        let rank = |it: &Want| loads.get(it.place).map(|it| it.rank);
        wants.sort_by(|a, b| {
            let fast = a.least.total_cmp(&b.least);
            rank(a)
                .cmp(&rank(b))
                .then(fast)
                .then_with(|| node(a).cmp(&node(b)))
        });
        wants
    }

    /// Find the speed for all loads that are not idle, and those that are too slow then.
    ///
    /// Whoever would turn too slowly lets go, beginning with those that need the fastest
    /// shaft, so that nobody holds up all others. Once it turns well enough, each of them gets
    /// another chance, because the one that was too heavy may only have gone after it.
    ///
    /// Those that are too much for their belt all `alone` never count, and only learn here
    /// whether the wind would be enough for them.
    fn settle(
        curve: &Curve,
        wants: &[Want],
        idle: &[bool],
        alone: &[Option<usize>],
    ) -> Rest {
        let is_idle = |it: &&Want| idle.get(it.place).is_some_and(|it| *it);
        let mut wanted: Vec<_> =
            wants.iter().filter(|it| !is_idle(it)).collect();
        let mut pull: f64 = wanted.iter().map(|it| it.torque).sum();
        let mut shed = Vec::new();
        let mut speed;
        loop {
            speed = curve.speed(pull);
            match wanted.last() {
                Some(last) if speed < last.least => {
                    pull -= last.torque;
                    shed.push(*last);
                    wanted.pop();
                },
                _ => break,
            }
        }
        let mut most = wanted.last().map_or(0., |it| it.least);
        shed.reverse();
        shed.retain(|it| {
            let with = curve.speed(pull + it.torque);
            let fits = with >= most.max(it.least);
            if fits {
                (most, speed) = (most.max(it.least), with);
                pull += it.torque;
            }
            !fits
        });
        let shed = shed.into_iter().map(|it| it.place);
        let mut rest = Rest {
            speed,
            shed: shed.collect(),
            slipped: Vec::new(),
        };
        let hopeless =
            |it: &&Want| alone.get(it.place).is_some_and(Option::is_some);
        for want in wants.iter().filter(hopeless) {
            // With the shaft for itself it would turn, and then the belt slips.
            if curve.speed(want.torque) >= want.least {
                rest.slipped.push(want.place);
            } else {
                rest.shed.push(want.place);
            }
        }
        rest
    }

    /// List the belts that have to pass on more than they can, the nearest ones first.
    fn over(&self, flows: &Flows) -> BTreeMap<usize, Excess> {
        let over = self.belts.iter().filter_map(|&at| {
            let node = self.nodes.get(at)?;
            let limit = node.belt()?.limit;
            let torque = node.delivers(flows.arriving(at));
            let far = flows.far(at, torque);
            let excess = Excess::builder()
                .torque(torque.abs())
                .far(far)
                .is_down(torque > 0.)
                .limit(limit);
            let felt = Self::felt(Self::jerked(torque, far), self.jerk());
            let slips = felt > limit;
            slips.then(|| (at, excess.build()))
        });
        over.collect()
    }

    /// Let machines go that hang on a strap which cannot pass on all of their torque. Those
    /// that need the slowest shaft stay first, as everywhere else, and then whoever still fits.
    /// Name whoever lets go now, each with the belt.
    fn slip(
        &self,
        mut over: BTreeMap<usize, Excess>,
        forces: &Forces<'_>,
        still: &[bool],
        idle: &[bool],
    ) -> Vec<(usize, usize)> {
        let mut gone = Vec::new();
        if over.is_empty() {
            return gone;
        }
        let excess = |it: &Excess| {
            Self::felt(Self::jerked(it.torque, it.far), self.jerk()) / it.limit
        };
        // The power of these comes from below, so the rest of the network hangs on them. They
        // wait until all others have enough room. What is enough for the one that has the most
        // to do is mostly enough for all.
        let has_down = over.values().any(|it| it.is_down);
        let upward = over
            .iter()
            .filter(|_| !has_down)
            .max_by(|a, b| excess(a.1).total_cmp(&excess(b.1)))
            .map(|it| *it.0);
        // A machine only counts for the nearest strap on its way that has too much to do.
        // Whatever lets go there may already be enough for those further up, so they wait for
        // the next round.
        let mut waits = Vec::new();
        let mut nearest: Vec<Option<usize>> =
            Vec::with_capacity(self.nodes.len());
        let mut below = Vec::with_capacity(self.nodes.len());
        for (place, node) in self.nodes.iter().enumerate() {
            let above = node.parent.and_then(|at| *nearest.get(at)?);
            let here = over.get(&place).is_some_and(|it| it.is_down);
            waits.extend(above.filter(|_| here));
            nearest.push(if here { Some(place) } else { above });
            let hangs = node.parent.and_then(|at| below.get(at).copied());
            below.push(hangs.unwrap_or_default() || upward == Some(place));
        }
        for place in waits {
            over.remove(&place);
        }
        over.retain(|place, it| it.is_down || upward == Some(*place));
        // Everybody behind the straps, the first ones to stay at the beginning.
        let jobs = forces.wants.iter().filter_map(|&Want { place, .. }| {
            let load = forces.loads.get(place)?;
            let node = self.nodes.get(load.node)?;
            let is_below = below.get(load.node).is_some_and(|it| *it);
            let behind = nearest.get(load.node).copied().flatten();
            let belt = behind.or(upward.filter(|_| !is_below))?;
            let weight = node.weight(self.nodes.get(belt)?);
            let work = load.jerk.extend(load.torque) * weight;
            let is_idle = idle.get(place).is_none_or(|it| *it);
            (!is_idle).then_some((place, belt, work))
        });
        let jobs: Vec<_> = jobs.collect();
        // Whoever is too slow has let go already.
        let works = |place: usize| still.get(place).is_some_and(|it| !*it);
        for (_, belt, work) in jobs.iter().filter(|it| works(it.0)) {
            if let Some(bears) = over.get_mut(belt) {
                bears.work += work;
            }
        }
        for &(place, belt, work) in &jobs {
            let Some(bears) = over.get_mut(&belt) else {
                continue;
            };
            // A strap has the same part in all of the work: less than everything if other mills
            // help, and more if the power has a longer way.
            let whole = Self::felt(bears.work, self.jerk()) / excess(bears);
            if Self::felt(bears.kept + work, self.jerk()) <= whole {
                bears.kept += work;
            } else {
                // Those that are too slow as well would only come back and slip.
                gone.push((place, belt));
            }
        }
        // Somebody slow can make up for the jerks of the others, but only if it ever comes back.
        if gone.is_empty() {
            let last = jobs.iter().rev().find(|it| works(it.0));
            gone.extend(last.map(|&(place, belt, _)| (place, belt)));
        }
        gone
    }

    /// Add up from the far ends what goes through each part.
    fn flows(
        &self,
        (speed, coasts): (f32, bool),
        forces: &Forces<'_>,
        idle: &[bool],
    ) -> Flows {
        // What each part takes itself, below zero if it drives the others.
        let mut own = vec![0.; self.nodes.len()];
        let mut takes = vec![Vec3::ZERO; self.nodes.len()];
        let loads = forces.loads.iter().zip(idle);
        for (load, _) in loads.filter(|it| !it.1) {
            if let (Some(own), Some(takes), Some(node)) = (
                own.get_mut(load.node),
                takes.get_mut(load.node),
                self.nodes.get(load.node),
            ) {
                *own += load.torque;
                *takes += load.takes(node.turn);
            }
        }
        for drive in forces.drives {
            let turn = self.nodes.get(drive.node).map_or(0., |it| it.turn);
            let left = 1. - speed * turn.abs() / drive.free;
            if let Some(own) = own.get_mut(drive.node)
                && left > 0.
            {
                *own -= drive.stall * left;
            }
        }
        let mut torque = self.gather(&own);
        if coasts {
            self.run_out(&forces.flywheels, &mut torque, &mut own);
        }
        self.trim(&mut torque, &mut own);
        let own_takes = takes.clone();
        for (place, node) in self.nodes.iter().enumerate().rev() {
            let needs = takes.get(place).copied().unwrap_or_default();
            if let Some(sum) = node.parent.and_then(|it| takes.get_mut(it)) {
                *sum += needs;
            }
        }
        let all = takes.first().copied().unwrap_or_default();
        let flows = Flows::builder().torque(torque).takes(takes).all(all);
        flows.own(own).own_takes(own_takes).build()
    }

    /// Find out how much each part bears.
    fn bears(&self, flows: &Flows) -> impl Iterator<Item = f32> {
        let jerk = self.jerk();
        let mut bears = Vec::<Bears>::with_capacity(self.nodes.len());
        let own = flows.own.iter().zip(&flows.own_takes);
        for ((place, node), (&own, &takes)) in
            self.nodes.iter().enumerate().zip(own)
        {
            let mut here = Bears::default();
            let far = if own < 0. { flows.all - takes } else { takes };
            here.add(own, far, jerk);
            let torque = flows.arriving(place);
            let far = flows.far(place, torque);
            // Whatever arrives from above leaves there.
            here.add(-torque, far, jerk);
            bears.push(here);
            if let Some((parent, above)) = self.above(node)
                && let Some(bears) = bears.get_mut(parent)
            {
                bears.add(node.passes(torque, above), far, jerk);
            }
        }
        let bears = self.nodes.iter().zip(bears);
        bears.map(move |(node, it)| it.total(node.part.kind, jerk))
    }

    /// Add up what each part gets from the one above it, or gives back below zero, if the parts
    /// take so much themselves.
    fn gather(&self, own: &[f32]) -> Vec<f32> {
        let mut torque = own.to_vec();
        for (place, node) in self.nodes.iter().enumerate().rev() {
            let here = torque.get(place).copied().unwrap_or_default();
            if let Some((parent, above)) = self.above(node)
                && let Some(sum) = torque.get_mut(parent)
            {
                *sum += node.passes(here, above);
            }
        }
        torque
    }

    /// Let the flywheels give what the wind does not, each of them by its weight and its speed.
    fn run_out(
        &self,
        flywheels: &[(usize, f32)],
        torque: &mut Vec<f32>,
        own: &mut [f32],
    ) {
        /// The part of what is missing that nobody notices, and how often to come nearer to it. A
        /// little at the far end of a long shaft is a lot at the wheels.
        /// The sum goes in a line until some shaft gets its power from the other end.
        const NONE: f32 = 1e-6;
        const TRIES: usize = 40;
        let gap = torque.first().copied().unwrap_or_default();
        let whole = flywheels.iter().filter_map(|&(place, weight)| {
            let node = self.nodes.get(place)?;
            Some(weight * node.turn.abs() * node.reach)
        });
        let whole: f32 = whole.sum();
        if gap <= 0. || whole <= 0. {
            return;
        }
        let before = own.to_vec();
        // How much each of them gives for its weight, and what is still missing then.
        let (mut low, mut high) = ((0., gap), None);
        let mut effort = gap / whole;
        let mut last = 0.;
        for _ in 0..TRIES {
            own.copy_from_slice(&before);
            for &(place, weight) in flywheels {
                if let Some(own) = own.get_mut(place) {
                    *own -= weight * effort;
                }
            }
            *torque = self.gather(own);
            let left = torque.first().copied().unwrap_or_default();
            if left.abs() <= NONE * gap {
                return;
            }
            if left > 0. {
                low = (effort, left);
            } else {
                high = Some((effort, left));
            }
            // The losses change where some shaft turns around, so the line can miss it again and
            // again on the same side. Half of the way never does.
            let same = left * last > 0.;
            last = left;
            effort = high.map_or(effort * 2., |high: (f32, f32)| {
                let part = low.1 / (low.1 - high.1);
                low.0 + (high.0 - low.0) * if same { 0.5 } else { part }
            });
        }
    }

    /// Find the part that a part hangs on, with its place.
    fn above(&self, node: &PowerNode) -> Option<(usize, &PowerNode)> {
        let parent = node.parent?;
        Some((parent, self.nodes.get(parent)?))
    }

    /// Take away what nobody uses.
    ///
    /// The speed counts the losses as if all power came from the first part. Mills elsewhere
    /// then make a little more than the machines around them take, and the rest would run to the
    /// first part for nothing. From there on back, everybody who drives gives so much less.
    fn trim(&self, torque: &mut [f32], own: &mut [f32]) {
        /// The part of the torque that is no more than the rest of a sum.
        const NONE: f32 = 1e-3;
        let mut gives: Vec<_> = own.iter().map(|it| -it.min(0.)).collect();
        for (place, node) in self.nodes.iter().enumerate() {
            let here = torque.get(place).copied().unwrap_or_default();
            if let Some((parent, above)) = self.above(node)
                && let Some(sum) = gives.get_mut(parent)
            {
                *sum -= node.passes(here, above).min(0.);
            }
        }
        let [Some(&end), Some(&all)] = [torque.first(), gives.first()] else {
            return;
        };
        if -end <= NONE * all {
            return;
        }
        // The share of what arrives at each part that is too much there.
        let mut shares = Vec::with_capacity(self.nodes.len());
        for (place, node) in self.nodes.iter().enumerate() {
            let (Some(here), Some(own), Some(&gives)) =
                (torque.get_mut(place), own.get_mut(place), gives.get(place))
            else {
                continue;
            };
            let spare = match node.parent {
                None => -*here,
                // Whoever takes something from above still needs all of it.
                Some(at) if *here < 0. => {
                    -*here * shares.get(at).copied().unwrap_or_default()
                },
                Some(_) => 0.,
            };
            let share = if gives > 0. { spare / gives } else { 0. };
            *here += spare;
            if *own < 0. {
                *own *= 1. - share;
            }
            shares.push(share);
        }
    }

    /// Compare what goes through each part with what it stands, and the same for the straps. A
    /// strap only feels what goes over it, whatever else its pulleys bear.
    fn strain(&self, flows: &Flows) -> (Vec<f32>, Vec<(usize, f32)>) {
        let nodes = self.nodes.iter().enumerate();
        let parts =
            nodes.zip(self.bears(flows)).map(|((place, node), most)| {
                let most = match (node.part.kind, node.from) {
                    (PartKind::Gearbox { ratio }, Some(from)) => {
                        let torque = flows.arriving(place);
                        let with =
                            Self::jerked(torque, flows.far(place, torque));
                        let far = Self::felt(with, self.jerk());
                        let near = far * node.loss(torque);
                        // The torque is that behind the box on both sides of its teeth.
                        let [behind, ahead] = if from == node.part.front {
                            [far, near]
                        } else {
                            [near, far]
                        };
                        behind.max(ahead / ratio)
                    },
                    _ => most,
                };
                node.part.limit.map_or(0., |limit| most / limit)
            });
        let links =
            self.nodes.iter().enumerate().filter_map(|(place, node)| {
                let strap = node.strap.filter(|_| node.tied)?;
                let torque = node.delivers(flows.arriving(place));
                let with = Self::jerked(torque, flows.far(place, torque));
                Some((place, Self::felt(with, self.jerk()) / strap.limit))
            });
        (parts.collect(), links.collect())
    }

    /// Find the freewheels that nothing behind them drives. While everything runs out, only those
    /// count that would have to turn something back.
    fn overrun(
        &self,
        (speed, coasts): (f32, bool),
        drives: &[Drive],
        flows: &Flows,
    ) -> Vec<usize> {
        /// So much slower than the network a source only turns along.
        const NEAR: f32 = 0.999;
        /// So small a part of the work on the other side, or of all work, is only the rest of a
        /// sum.
        const NONE: [f32; 2] = [0.01, 1e-5];
        // Nobody can overtake anybody while everything stands still.
        if self.freewheels.is_empty() || speed <= 0. {
            return Vec::new();
        }
        let able = drives.iter().filter(|drive| {
            let turn = self.nodes.get(drive.node);
            let turn = turn.map_or(0., |it| it.turn.abs());
            drive.stall > 0. && drive.free >= speed * turn * NEAR
        });
        let wheels = self.count_behind(able.map(|drive| drive.node));
        wheels
            .into_iter()
            .filter(|&(wheel, driving)| {
                let flow = flows.torque.get(wheel).copied();
                let flow = flow.unwrap_or_default();
                let behind = self.nodes.get(wheel);
                let behind =
                    behind.is_some_and(PowerNode::is_driven_from_behind);
                // Whatever goes on to the front comes from behind. All work counts at the shaft of
                // the first part, and so has this.
                let turn = self.nodes.get(wheel).map_or(0., |it| it.turn);
                let flow = flow * turn.abs();
                let forward = if behind { flow } else { -flow };
                let far = flows.far(wheel, flow).z;
                let none = (NONE[0] * far).max(NONE[1] * flows.all.z);
                forward < -none || !coasts && driving == 0
            })
            .map(|it| it.0)
            .collect()
    }
}

impl PowerNode {
    /// Read the strap on a part, if it carries one that somebody has hung up there.
    fn strapped(
        pos: BlockPos,
        part: &PowerPart,
        land: &impl PowerLand,
    ) -> Option<Strap> {
        let carries = part.kind == PartKind::Pulley;
        carries.then(|| land.strap(pos)).flatten()
    }

    /// Find the strap that turns this part, if that can slip.
    fn belt(&self) -> Option<Strap> {
        self.strap.filter(|it| self.tied && it.slips)
    }

    /// Tell how many times as much torque goes into a part from its parent as comes out on this
    /// side, or how much of it arrives there the other way round. The losses always cost the
    /// source.
    fn loss(&self, torque: f32) -> f32 {
        if torque > 0. {
            1. / self.pass
        } else {
            self.pass
        }
    }

    /// Tell how much some torque of this part is at the shaft of the one above it. It grows where
    /// the shaft slows down.
    fn passes(&self, torque: f32, above: &Self) -> f32 {
        torque * (self.turn / above.turn).abs() * self.loss(torque)
    }

    /// Tell how much of some torque comes out at the far end of the strap to this part, whichever
    /// way it goes.
    fn delivers(&self, torque: f32) -> f32 {
        if torque < 0. {
            torque * self.pass
        } else {
            torque
        }
    }

    /// Tell how much torque at another part comes of a unit at this one.
    fn weight(&self, at: &Self) -> f32 {
        (self.turn / at.turn).abs() * at.reach / self.reach
    }

    /// Tell whether the search has come to this freewheel from behind.
    fn is_driven_from_behind(&self) -> bool {
        self.from == Some(self.part.front.opposite())
    }

    /// Visit everything that holds on to this part, one after the other. Every cell that
    /// decides about it goes through `look`.
    fn holds(
        &self,
        book: &PowerBook,
        land: &impl PowerLand,
        mut look: impl FnMut(BlockPos) -> Option<BlockId>,
        mut visit: impl FnMut((BlockPos, PowerPart, Grip)),
    ) {
        let mut other = |way: IVec3| {
            let pos = BlockPos(self.pos.0 + way);
            Some((pos, *book.part(look(pos)?)?))
        };
        for (way, side) in self.part.neighbors() {
            if let Some((pos, part)) = other(way)
                && let Some(grip) = self.part.grips(side, &part)
            {
                visit((pos, part, grip));
            }
        }
        // Only a strap that both ends know of holds.
        if let Some(strap) = self.strap
            && let Some((pos, part)) = other(strap.way)
            && part.front.axis() == self.part.front.axis()
            && Self::strapped(pos, &part, land)
                .is_some_and(|it| it.is_other_end(&strap))
        {
            visit((pos, part, Grip::Strap(strap)));
        }
    }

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
            Grip::Strap(strap) => (self.turn, None, part.loss + strap.loss),
            Grip::Shaft(side) => {
                let turn = self.part.turn_at(self.turn, self.from, side);
                let sag = f32::from(span > PowerPart::SPAN) * PowerPart::SAG;
                // Gears lose nothing on their own shaft.
                let toothed =
                    matches!(part.kind, PartKind::LargeGear | PartKind::Pinion);
                let loss = if toothed { 0. } else { part.loss };
                let side = side.opposite();
                (part.turned_from(turn, side), Some(side), loss + sag)
            },
        };
        let pass = 1. - loss;
        Self::builder()
            .pos(pos)
            .part(part)
            .turn(turn)
            .parent(Some(place))
            .from(from)
            .tied(matches!(grip, Grip::Strap(_)))
            .pass(pass)
            // A shaft of any length passes something on.
            .reach((self.reach * pass).max(1e-6))
            .span(span)
            .build()
    }
}

impl PowerNode {
    /// Tell how far from its shaft this part sweeps, which is nowhere for most of them.
    fn reach_around(&self) -> f32 {
        match self.part.kind {
            PartKind::LargeGear
            | PartKind::Flywheel { .. }
            | PartKind::Wheel(_) => 1.5,
            PartKind::Rotor(_) => Windmill::REACH,
            _ => 0.,
        }
    }

    /// Tell whether this part needs some free cells around.
    pub fn is_sweeping(&self) -> bool {
        self.reach_around() > 0. || self.strap.is_some()
    }

    /// Tell whether a cell is one of those in [`Self::swept`].
    pub fn sweeps(&self, pos: BlockPos) -> bool {
        let way = (pos.0 - self.pos.0).as_vec3();
        let reach = self.reach_around();
        let around = way != Vec3::ZERO
            && way.dot(self.part.front.normal().as_vec3()) == 0.
            && way.length_squared() <= reach * reach;
        let mut strap = self.strap.into_iter();
        around || strap.any(|it| Strap::covers(it.way, pos.0 - self.pos.0))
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
            .chain(
                self.strap
                    .into_iter()
                    .flat_map(|it| Strap::path(it.way))
                    .map(move |way| BlockPos(pos + way)),
            )
    }
}
