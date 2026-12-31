//! Let the wind turn shafts, and the shafts turn machines.
//!
//! Which parts hang together follows from the blocks and the straps on pulleys alone, and is
//! never saved by itself. An edit has the
//! networks searched again that it really touches, and so has a column that comes or goes
//! beside them. Everything else only follows the numbers of the last search.
mod levers;
mod publish;
mod run;

use bevy::{
    math::DVec3,
    platform::collections::{HashMap, HashSet},
    prelude::*,
};
use typed_builder::TypedBuilder;
use voxelith_core::{
    Balance, BlockId, BlockPos, ColumnPos, Container, Content, Face, ItemId,
    Machine, PartKind, PowerBook, PowerLand, PowerNetwork, PowerNode,
    PowerPart, ProcessId, Strap, Trouble, WindSite, Windmill,
};
use voxelith_protocol::EngineState;

use crate::ChunkMap;

/// Everything that turns in the loaded land.
#[derive(Resource, Default)]
pub(crate) struct Machinery {
    networks: HashMap<u32, Network>,
    /// The network of each part, and its place in the list there.
    owners: HashMap<BlockPos, (u32, usize)>,
    /// The networks that depend on each column, see [`PowerNetwork::columns`].
    columns: HashMap<ColumnPos, HashSet<u32>>,
    /// Where parts have come, gone or changed since the last search.
    changed: HashSet<BlockPos>,
    /// Networks beside a column that has come or gone.
    stale: HashSet<u32>,
    /// The number of the last network.
    last: u32,
    /// Parts that have just changed by themselves, and for how many seconds they stay so.
    settled: HashMap<BlockPos, f32>,
    /// What clients see of networks that are gone.
    retired: Vec<Entity>,
    /// Pulleys with a strap whose other end is gone.
    frayed: Vec<BlockPos>,
}

/// The loaded land as shafts see it.
pub(crate) struct Yard<'a> {
    pub(crate) chunks: &'a ChunkMap,
    pub(crate) content: &'a Content,
}

impl Yard<'_> {
    /// Tell whether both ends of the strap on a pulley are in memory and know of each other.
    fn is_whole(&self, pos: BlockPos) -> bool {
        let strung = |pos: BlockPos| {
            let chunk = self.chunks.0.get(&pos.chunk())?;
            chunk.strap(pos.local())
        };
        strung(pos).is_some_and(|own| {
            let far = strung(BlockPos(pos.0 + own.way));
            far.is_some_and(|it| it.is_other_end(own))
        })
    }
}

impl Yard<'_> {
    /// Tell whether a pulley still holds a strap whose other end has gone while that was in
    /// memory and this one was not.
    fn is_frayed(&self, node: &PowerNode) -> bool {
        let chunk = self.chunks.0.get(&node.pos.chunk());
        let hangs =
            chunk.is_some_and(|it| it.strap(node.pos.local()).is_some());
        hangs && node.strap.is_none()
    }
}

impl PowerLand for Yard<'_> {
    /// Read a cell.
    fn block(&self, pos: BlockPos) -> Option<BlockId> {
        self.chunks.block(pos)
    }

    /// Read the note of a pulley. It counts for nothing without the one at the far end, which
    /// can have gone while this one was out of memory.
    fn strap(&self, pos: BlockPos) -> Option<Strap> {
        let chunk = self.chunks.0.get(&pos.chunk())?;
        let strung = chunk.strap(pos.local())?;
        let far = BlockPos(pos.0 + strung.way);
        if self.chunks.0.contains_key(&far.chunk()) && !self.is_whole(pos) {
            return None;
        }
        self.content.straps.strap(strung.stack.item, strung.way)
    }
}

/// Parts that turn together, and what they are doing.
#[derive(TypedBuilder)]
#[builder(builder_method(vis = ""), builder_type(vis = ""))]
struct Network {
    shafts: PowerNetwork,
    /// The block of each part, for the clients.
    blocks: Vec<BlockId>,
    mills: Vec<Mill>,
    engines: Vec<Engine>,
    /// The parts that need free cells around.
    sweepers: Vec<usize>,
    /// The parts that change by themselves.
    levers: Vec<usize>,
    braked: bool,
    /// The corners of the box around all parts.
    bounds: [DVec3; 2],
    /// The speed of the first part right now.
    #[builder(default)]
    rpm: f32,
    /// How often the first part has turned. Cams follow it.
    #[builder(default)]
    turned: f64,
    #[builder(default)]
    balance: Balance,
    #[builder(default)]
    trouble: Option<Trouble>,
    /// What bears too much, and for how many seconds each piece has.
    #[builder(default)]
    strained: HashMap<Piece, f32>,
    /// Nothing in the way of what sweeps around has changed since the last look.
    #[builder(default)]
    clear: bool,
    /// What is in their way.
    #[builder(default)]
    blocked: Option<BlockPos>,
    /// The seconds since the last look at the wind and the loads.
    #[builder(default)]
    waited: f32,
    /// Nobody has looked at it since the last search.
    #[builder(default = true)]
    fresh: bool,
    /// What clients see, by column.
    #[builder(default)]
    shown: Vec<publish::Shown>,
    /// The parts have changed since then, or nobody has seen them yet.
    #[builder(default = true)]
    outdated: bool,
    /// The seconds since clients have heard of it.
    #[builder(default = f32::INFINITY)]
    silent: f32,
}

/// A windmill in a network.
#[derive(Clone, Copy, TypedBuilder)]
struct Mill {
    node: usize,
    pos: BlockPos,
    kind: Windmill,
    /// Nothing before the first look around.
    #[builder(default)]
    site: Option<WindSite>,
    #[builder(default)]
    wind: f32,
    /// The seconds until the next look at the land around. The first one is overdue.
    #[builder(default = f32::NEG_INFINITY)]
    patrol: f32,
    /// How many seconds a storm has torn at the sails.
    #[builder(default)]
    torn: f32,
}

/// A machine in a network.
#[derive(Clone, Copy, TypedBuilder)]
struct Engine {
    node: usize,
    pos: BlockPos,
    kind: Machine,
    /// The slots of a machine that has any.
    #[builder(default)]
    layout: Option<Container>,
    /// Where the anvil of a hammer belongs.
    #[builder(default)]
    anvil: Option<BlockPos>,
    /// What the present batch is, and the seconds of handwork that have gone into it. A hammer
    /// keeps the blows here that it has not told about yet.
    #[builder(default)]
    batch: Option<(ProcessId, ItemId)>,
    #[builder(default)]
    done: f32,
    /// It has used up what the flywheels had for it, and waits until the mills can do it alone.
    #[builder(default)]
    spent: bool,
    #[builder(default = EngineState::Idle)]
    state: EngineState,
}

/// What the parts of some networks did before somebody searched them again.
#[derive(TypedBuilder)]
struct Before {
    #[builder(default)]
    parts: HashMap<BlockPos, Motion>,
    #[builder(default)]
    mills: HashMap<BlockPos, Mill>,
    #[builder(default)]
    engines: HashMap<BlockPos, Engine>,
    /// For how many seconds each piece that bears too much has done so. Chains are always the
    /// same as long as they hang.
    #[builder(default)]
    strained: HashMap<Piece, (PowerPart, f32)>,
    #[builder(default)]
    networks: HashMap<u32, Network>,
}

/// Something that breaks by itself under too much load.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Piece {
    /// A part, or the pulley that stands for a chain.
    pos: BlockPos,
    chain: bool,
}

/// How a part turned, whichever way.
#[derive(Clone, Copy)]
struct Motion {
    network: u32,
    rpm: f32,
    turned: f64,
}

impl Machinery {
    /// Remember that somebody has hung a strap on a pulley or taken it down.
    pub(crate) fn tie(&mut self, pos: BlockPos) {
        self.changed.insert(pos);
    }

    /// Name one part of the same network in each of its columns.
    fn columns_of(&self, pos: BlockPos) -> Vec<BlockPos> {
        let network = self.owners.get(&pos);
        let network = network.and_then(|it| self.networks.get(&it.0));
        let nodes = network.into_iter().flat_map(|it| &it.shafts.nodes);
        // What breaks is no witness for itself.
        let nodes = nodes.map(|it| it.pos).filter(|it| *it != pos);
        let columns: HashMap<_, _> =
            nodes.map(|it| (it.column(), it)).collect();
        columns.into_values().collect()
    }

    /// Tell how fast a part turns, in rpm.
    pub(crate) fn speed(&self, pos: BlockPos) -> Option<f32> {
        let (number, place) = self.owners.get(&pos)?;
        let network = self.networks.get(number)?;
        let node = network.shafts.nodes.get(*place)?;
        Some(network.rpm * node.turn.abs())
    }

    /// Remember an edit if a part has come, gone or changed, or if it is in the way of sails,
    /// gears or straps.
    pub(crate) fn note(
        &mut self,
        pos: BlockPos,
        [old, new]: [BlockId; 2],
        book: &PowerBook,
    ) {
        if old == new {
            return;
        }
        let parts = [old, new].map(|it| book.part(it));
        if parts.iter().any(Option::is_some) {
            self.changed.insert(pos);
        }
        // A lever that moves is no more in the way than before.
        let [old, new] = parts;
        let same = old.zip(new).is_some_and(|(a, b)| a.is_same_piece(b));
        if !same {
            self.disturb(pos);
        }
    }

    /// Remember that something else is in a cell, which can be in the way of sails, gears or
    /// straps.
    pub(crate) fn disturb(&mut self, pos: BlockPos) {
        for number in self.columns.get(&pos.column()).into_iter().flatten() {
            if let Some(network) = self.networks.get_mut(number) {
                network.clear = network.clear && !network.sweeps(pos);
            }
        }
    }

    /// Look at all parts of a column that has just been published, and at the networks beside
    /// it, which can also end at its empty land.
    pub(crate) fn load(&mut self, column: ColumnPos, parts: Vec<BlockPos>) {
        self.changed.extend(parts);
        self.stale
            .extend(self.columns.get(&column).into_iter().flatten());
    }

    /// Search every network again that loses a part to the disk, or the sight of a neighbour.
    pub(crate) fn unload(&mut self, leaving: &HashSet<ColumnPos>) {
        let lost = leaving.iter().filter_map(|it| self.columns.get(it));
        self.stale.extend(lost.flatten());
    }

    /// Take a network apart, and remember what it did.
    fn take_down(&mut self, number: u32, before: &mut Before) {
        let Some(mut old) = self.networks.remove(&number) else {
            return;
        };
        old.close();
        for node in &old.shafts.nodes {
            self.owners.remove(&node.pos);
            let turn = node.turn.abs();
            let motion = Motion {
                network: number,
                rpm: old.rpm * turn,
                turned: old.turned * f64::from(turn),
            };
            before.parts.insert(node.pos, motion);
            for chain in [false, true] {
                let piece = Piece {
                    pos: node.pos,
                    chain,
                };
                if let Some(&borne) = old.strained.get(&piece) {
                    before.strained.insert(piece, (node.part, borne));
                }
            }
        }
        for column in &old.shafts.columns {
            if let Some(known) = self.columns.get_mut(column) {
                known.remove(&number);
                if known.is_empty() {
                    self.columns.remove(column);
                }
            }
        }
        before
            .mills
            .extend(old.mills.iter().map(|it| (it.pos, *it)));
        let engines = old.engines.iter().map(|it| (it.pos, *it));
        before.engines.extend(engines);
        before.networks.insert(number, old);
    }

    /// Search all networks again that something has touched since the last time.
    fn rebuild(&mut self, chunks: &ChunkMap, content: &Content) {
        if self.changed.is_empty() && self.stale.is_empty() {
            return;
        }
        let yard = Yard { chunks, content };
        let changed = std::mem::take(&mut self.changed);
        let mut torn = std::mem::take(&mut self.stale);
        for &pos in &changed {
            let joined = PowerNetwork::joined(pos, &content.power, &yard);
            let touched = joined.chain([pos]);
            let owners = touched.filter_map(|it| self.owners.get(&it));
            torn.extend(owners.map(|it| it.0));
        }
        let mut before = Before::builder().build();
        for number in torn {
            self.take_down(number, &mut before);
        }
        // The first part of a network comes first, so that the network keeps its number.
        let old = before.networks.values();
        let old = old.flat_map(|it| &it.shafts.nodes).map(|it| it.pos);
        let starts: Vec<_> = old.chain(changed).collect();
        for start in starts {
            if self.owners.contains_key(&start) {
                continue;
            }
            let shafts = PowerNetwork::explore(start, &content.power, &yard);
            if let Some(shafts) = shafts {
                self.take_up(shafts, &mut before, chunks, content);
            }
        }
        for left in before.networks.into_values() {
            self.retired.extend(left.shown.iter().map(|it| it.entity));
        }
    }

    /// Begin with a network that somebody has just searched, and go on with what its parts did
    /// before.
    fn take_up(
        &mut self,
        shafts: PowerNetwork,
        before: &mut Before,
        chunks: &ChunkMap,
        content: &Content,
    ) {
        let first = shafts.nodes.first();
        let known = first.and_then(|it| before.parts.get(&it.pos)).copied();
        // Only one part of a network that somebody has cut keeps the number.
        let old = known.and_then(|it| {
            Some((it.network, before.networks.remove(&it.network)?))
        });
        let mut network = Network::new(shafts, chunks, content);
        if let Some(known) = known {
            (network.rpm, network.turned) = (known.rpm, known.turned);
        }
        // Wherever a part belongs from now on, it stays as weak as it was.
        for node in &network.shafts.nodes {
            for chain in [false, true] {
                let piece = Piece {
                    pos: node.pos,
                    chain,
                };
                let borne = before.strained.get(&piece);
                let borne = borne.filter(|(part, _)| {
                    part.is_same_piece(&node.part)
                        && (!chain || node.strap.is_some())
                });
                if let Some(&(_, borne)) = borne {
                    network.strained.insert(piece, borne);
                }
            }
        }
        for mill in &mut network.mills {
            if let Some(old) = before.mills.get(&mill.pos) {
                (mill.site, mill.wind) = (old.site, old.wind);
                (mill.patrol, mill.torn) = (old.patrol, old.torn);
            }
        }
        for engine in &mut network.engines {
            // Another machine in the same place counts something else.
            let old = before.engines.get(&engine.pos).filter(|old| {
                (old.kind, old.anvil) == (engine.kind, engine.anvil)
            });
            if let Some(old) = old {
                (engine.done, engine.state) = (old.done, old.state);
                (engine.batch, engine.spent) = (old.batch, old.spent);
            }
        }
        let yard = Yard { chunks, content };
        let nodes = network.shafts.nodes.iter();
        let frayed = nodes.filter(|it| yard.is_frayed(it)).map(|it| it.pos);
        self.frayed.extend(frayed);
        let number = match old {
            Some((number, old)) => {
                network.follow(old);
                number
            },
            None => {
                self.last = self.last.wrapping_add(1);
                self.last
            },
        };
        for (place, node) in network.shafts.nodes.iter().enumerate() {
            self.owners.insert(node.pos, (number, place));
        }
        for &column in &network.shafts.columns {
            self.columns.entry(column).or_default().insert(number);
        }
        tracing::debug!(
            "shaft network {number} has {} parts around {:?}",
            network.shafts.nodes.len(),
            network.shafts.nodes.first().map(|it| it.pos)
        );
        self.networks.insert(number, network);
    }
}

impl Network {
    /// Sort the parts of a network by what they do.
    fn new(shafts: PowerNetwork, chunks: &ChunkMap, content: &Content) -> Self {
        let (mut mills, mut engines) = (Vec::new(), Vec::new());
        let (mut sweepers, mut levers) = (Vec::new(), Vec::new());
        let mut braked = false;
        let mut blocks = Vec::with_capacity(shafts.nodes.len());
        let mut bounds = [DVec3::INFINITY, DVec3::NEG_INFINITY];
        for (node, it) in shafts.nodes.iter().enumerate() {
            let &PowerNode { pos, part, .. } = it;
            sweepers.extend(it.is_sweeping().then_some(node));
            levers.extend(part.kind.is_automatic().then_some(node));
            braked |= part.kind.holds();
            let block = chunks.block(pos).unwrap_or(BlockId::AIR);
            blocks.push(block);
            let [min, max] = bounds;
            let at = pos.0.as_dvec3();
            bounds = [min.min(at), max.max(at)];
            match part.kind {
                PartKind::Rotor(kind) => {
                    let mill = Mill::builder().node(node).pos(pos);
                    mills.push(mill.kind(kind).build());
                },
                PartKind::Machine(kind) => {
                    let def = content.blocks.def(block);
                    let ahead = def.and_then(|def| def.facing());
                    let ahead = ahead.map(|it| Face::from(it).normal());
                    let engine = Engine::builder()
                        .node(node)
                        .pos(pos)
                        .kind(kind)
                        .layout(def.and_then(|def| def.container))
                        .anvil(ahead.map(|way| BlockPos(pos.0 + way)));
                    engines.push(engine.build());
                },
                _ => {},
            }
        }
        Self::builder()
            .shafts(shafts)
            .blocks(blocks)
            .mills(mills)
            .engines(engines)
            .sweepers(sweepers)
            .levers(levers)
            .braked(braked)
            .bounds(bounds)
            .build()
    }

    /// Tell whether sails, a gear, a flywheel or a strap need this cell to be free.
    fn sweeps(&self, pos: BlockPos) -> bool {
        self.sweeping().any(|it| it.sweeps(pos))
    }

    /// List the parts that need free cells around.
    fn sweeping(&self) -> impl Iterator<Item = &PowerNode> {
        let nodes = &self.shafts.nodes;
        self.sweepers.iter().filter_map(|&it| nodes.get(it))
    }

    /// Go on in the place of a network that had the same first part. Clients keep what they
    /// have seen of that until somebody compares it with the new parts.
    fn follow(&mut self, old: Self) {
        self.outdated =
            self.shafts.nodes != old.shafts.nodes || self.blocks != old.blocks;
        self.shown = old.shown;
        if !self.outdated {
            self.balance = old.balance;
            self.trouble = old.trouble;
            self.silent = old.silent;
        }
    }
}
