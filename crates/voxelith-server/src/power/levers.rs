//! Change gears, straps and whatever moves by itself.
use bevy::{
    platform::collections::{HashMap, HashSet},
    prelude::*,
};
use voxelith_core::{
    BlockId, BlockPos, CellNote, Drive, Feat, GameMode, HeldSlot, ItemStack,
    PartKind, PowerLand, PowerNetwork, PowerNode, PowerPart, Strap,
    StrapAction, StrapStop, Strung, Trouble, Windmill,
};
use voxelith_protocol::PlayerPose;

use super::{Machinery, Network, Piece, Yard, water::Paddle};
use crate::{Edits, PlayerInventory, reports::Why, terrain::TerrainWriter};

/// The land as it would be with some levers the other way.
struct Shut<'a> {
    yard: &'a Yard<'a>,
    levers: HashMap<BlockPos, BlockId>,
}

impl PowerLand for Shut<'_> {
    /// Read a cell.
    fn block(&self, pos: BlockPos) -> Option<BlockId> {
        let known = self.levers.get(&pos).copied();
        known.or_else(|| self.yard.block(pos))
    }

    /// Read the note of a pulley.
    fn strap(&self, pos: BlockPos) -> Option<Strap> {
        self.yard.strap(pos)
    }
}

impl Machinery {
    /// How many seconds a part stays as it is after it has changed by itself.
    pub(super) const PAUSE: f32 = 1.;
    /// How many seconds a freewheel waits that would not keep hold for long.
    const AGAIN: f32 = 10.;
    /// One step tries freewheels out until it has looked at so many parts. The rest waits for the
    /// next one.
    const TRIAL: usize = 4000;
    /// A shaft that catches up with the front of a freewheel is a little faster than that.
    const AHEAD: f32 = 1.01;

    /// List the parts that change by themselves now: brakes in and after a storm, freewheels
    /// whenever the other end becomes the faster one. Pumps get in line for [`Self::pour`].
    ///
    /// Whether one of them keeps hold depends on everything that it joins. So each network only
    /// joins one other in a step, and nothing else in both of them changes
    /// then that others hang on. Water in a pump makes no difference to the shafts.
    pub(super) fn flips(
        &mut self,
        seconds: f32,
        due: &[u32],
        yard: &Yard<'_>,
    ) -> Vec<BlockPos> {
        self.settled.retain(|_, left| {
            *left -= seconds;
            *left > 0.
        });
        let mut taken = HashSet::new();
        let mut flips = Vec::new();
        let mut waits = Vec::new();
        let (mut looked, mut pumps) = (0, Vec::new());
        for &number in due {
            let Some(network) = self.networks.get(&number) else {
                continue;
            };
            if network.levers.is_empty() {
                continue;
            }
            let (joins, changes): (Vec<_>, Vec<_>) = self
                .turned(number, network)
                .into_iter()
                .partition(|it| it.1.is_some());
            let pos =
                |place: usize| network.shafts.nodes.get(place).map(|it| it.pos);
            let before = flips.len();
            for (place, _) in changes {
                let Some(node) = network.shafts.nodes.get(place) else {
                    continue;
                };
                if let PartKind::Machine(_) = node.part.kind {
                    pumps.push(node.pos);
                } else {
                    flips.push(node.pos);
                }
            }
            // Water changes nothing about how the parts hang together, but all others do.
            if flips.len() > before {
                taken.insert(number);
            }
            for (place, back) in joins {
                let both = [Some(number), back].into_iter().flatten();
                let mut busy = both.clone();
                if looked > Self::TRIAL || busy.any(|it| taken.contains(&it)) {
                    continue;
                }
                let Some(pos) = pos(place) else { continue };
                let (parts, holds) = self.trial(pos, yard);
                looked += parts;
                if holds {
                    taken.extend(both);
                    flips.push(pos);
                } else {
                    waits.push((pos, Self::AGAIN));
                }
            }
        }
        if !pumps.is_empty() {
            let known: HashSet<_> = self.spouts.iter().copied().collect();
            pumps.retain(|it| !known.contains(it));
            self.spouts.extend(pumps);
        }
        self.settled.extend(waits);
        self.settled
            .extend(flips.iter().map(|&it| (it, Self::PAUSE)));
        flips
    }

    /// Find out whether a freewheel would keep hold if it caught hold now, or let go again in
    /// the same wind and with the same work. Tell how many parts that takes a look at.
    fn trial(&self, pos: BlockPos, yard: &Yard<'_>) -> (usize, bool) {
        /// Others can let go because of this one, and then this one because of them. Nobody has
        /// so many in a row.
        const ROUNDS: usize = 6;
        let power = &yard.content.power;
        let levers = HashMap::new();
        let mut land = Shut { yard, levers };
        let turn = |land: &mut Shut<'_>, pos: BlockPos| {
            let next = land.block(pos).and_then(|it| power.next(it));
            next.is_some_and(|it| land.levers.insert(pos, it).is_none())
        };
        let mut looked = 0;
        if !turn(&mut land, pos) {
            return (looked, false);
        }
        for _ in 0..ROUNDS {
            let shafts = PowerNetwork::explore(pos, power, &land);
            let Some(shafts) = shafts.filter(|it| it.jam.is_none()) else {
                return (looked, false);
            };
            looked += shafts.nodes.len();
            let loose = self.loose(&shafts);
            if loose.is_empty() {
                return (looked, true);
            }
            // All of them let go at once.
            let turned = loose.iter().filter(|&&it| turn(&mut land, it));
            if turned.count() < loose.len() || loose.contains(&pos) {
                return (looked, false);
            }
        }
        (looked, false)
    }

    /// Find the freewheels that would let go in a network of parts that all belong to others
    /// right now.
    fn loose(&self, shafts: &PowerNetwork) -> Vec<BlockPos> {
        let (mut drives, mut pulls) = (Vec::new(), Vec::new());
        for (node, it) in shafts.nodes.iter().enumerate() {
            let network = self.owners.get(&it.pos);
            let network = network.and_then(|it| self.networks.get(&it.0));
            let Some(network) = network else { continue };
            match it.part.kind {
                PartKind::Rotor(kind) => {
                    let mut mills = network.mills.iter();
                    let mill = mills.find(|mill| mill.pos == it.pos);
                    let wind = mill.map_or(0., |it| it.wind);
                    drives.push(Drive {
                        node,
                        stall: kind.stall(wind),
                        free: kind.free_rpm(wind),
                    });
                },
                PartKind::Wheel(_) => {
                    let mut wheels = network.wheels.iter();
                    let wheel = wheels.find(|wheel| wheel.pos == it.pos);
                    let drive = wheel.map(Paddle::drive);
                    drives.extend(drive.map(|it| Drive { node, ..it }));
                },
                PartKind::Machine(_) => {
                    let mut engines = network.engines.iter();
                    let engine = engines.find(|engine| engine.pos == it.pos);
                    let engine = engine.filter(|it| !it.state.is_resting());
                    pulls.extend(engine.map(|it| it.kind.pull(node)));
                },
                _ => {},
            }
        }
        let loose = shafts.balance(&drives, &pulls).loose.into_iter();
        let nodes = loose.filter_map(|it| shafts.nodes.get(it));
        nodes.map(|it| it.pos).collect()
    }

    /// Find the parts of a network that should look the other way by now, by their places. A
    /// freewheel that catches hold comes with the number of the network behind it.
    fn turned(
        &self,
        number: u32,
        network: &Network,
    ) -> Vec<(usize, Option<u32>)> {
        let kinds = network.levers.iter();
        let mut kinds = kinds.filter_map(|&it| network.shafts.nodes.get(it));
        // A brake has nothing to do with the mills in front of a freewheel, which would only
        // let go of it.
        let winds = kinds
            .any(|it| matches!(it.part.kind, PartKind::Governor { .. }))
            .then(|| {
                let mills = network.mills.iter();
                let mills = mills.filter(|it| it.kind.sails > 0);
                network.shafts.strongest(mills.map(|it| (it.node, it.wind)))
            });
        let held = network.held_behind();
        // Whichever way round a circle goes, it cannot jam with a gap in it.
        let jams = matches!(network.trouble, Some(Trouble::Jam(_)));
        let levers = network.levers.iter().copied();
        let turned = levers.filter_map(|place| {
            let node = network.shafts.nodes.get(place)?;
            // Whatever has just changed stays so for a moment. Only a freewheel lets go at
            // once, because it must not turn anything back until then.
            let drives = PartKind::Freewheel { loose: false };
            if node.part.kind != drives && self.settled.contains_key(&node.pos)
            {
                return None;
            }
            let wind = winds.as_ref().and_then(|it| it.get(place).copied());
            let wind = wind.unwrap_or_default();
            let flips = match node.part.kind {
                PartKind::Governor { set: true } => wind < Windmill::CALM,
                PartKind::Governor { set: false } => wind >= Windmill::STORM,
                PartKind::Freewheel { loose: false } => {
                    // Both lists are in the order of the parts.
                    jams || network.balance.loose.binary_search(&place).is_ok()
                        || held.binary_search(&place).is_ok()
                },
                PartKind::Freewheel { loose: true } => {
                    let own = network.rpm * node.turn.abs();
                    let (back, turn) = self.behind(node.pos, &node.part)?;
                    let behind = self.networks.get(&back)?;
                    // Shafts that already hang together in another way would only jam.
                    let fits = !jams && back != number;
                    // Machines there that have let go would come back with the help from the
                    // front, so they count as well.
                    let rpm = behind.rpm.min(behind.balance.loaded) * turn;
                    let ahead = rpm > own * Self::AHEAD + 0.1;
                    let flips = fits && ahead;
                    return flips.then_some((place, Some(back)));
                },
                PartKind::Machine(kind) => network.pours_on(place, &kind),
                _ => false,
            };
            flips.then_some((place, None))
        });
        turned.collect()
    }

    /// Find the network right behind a freewheel and the turn of its shaft there, unless
    /// something holds that.
    fn behind(&self, pos: BlockPos, wheel: &PowerPart) -> Option<(u32, f32)> {
        let back = BlockPos(pos.0 - wheel.front.normal());
        let &(number, place) = self.owners.get(&back)?;
        let network = self.networks.get(&number)?;
        let is_held = network.trouble.is_some_and(Trouble::holds);
        let turn = network.shafts.shaft(place, wheel.front);
        turn.filter(|_| !is_held).map(|turn| (number, turn))
    }

    /// Forget what a chain has borne that somebody takes down, because the next one in its place
    /// is another one.
    fn forget(&mut self, pulley: BlockPos, owner: BlockPos) {
        let network = self.owners.get(&pulley);
        let network = network.and_then(|it| self.networks.get_mut(&it.0));
        if let Some(network) = network {
            let (pos, chain) = (owner, true);
            network.strained.remove(&Piece { pos, chain });
        }
    }
}

impl Network {
    /// Find the freewheels that can save their front from whatever holds the network.
    fn held_behind(&self) -> Vec<usize> {
        let holds = |node: &PowerNode| match self.trouble {
            Some(Trouble::Braked) => node.part.kind.holds(),
            Some(Trouble::Blocked(at)) => node.is_sweeping() && node.sweeps(at),
            _ => false,
        };
        if !self.trouble.is_some_and(Trouble::holds) {
            return Vec::new();
        }
        let nodes = self.shafts.nodes.iter().enumerate();
        let holding = nodes.filter(|(_, node)| holds(node)).map(|it| it.0);
        self.shafts.frees(holding)
    }
}

impl TerrainWriter<'_, '_> {
    /// Take the strap off a pulley and off the other one, and hand it over.
    ///
    /// If only one end is there, the strap belongs to the pulley that stands for it, see
    /// [`Strap::owner`]. Whatever is left at the other one is worth nothing, so that nobody
    /// gets the same strap twice.
    pub(crate) fn untie(&mut self, pos: BlockPos) -> Option<ItemStack> {
        let chunk = self.chunks.0.get(&pos.chunk())?;
        let strung = *chunk.strap(pos.local())?;
        let yard = Yard {
            chunks: &self.chunks,
            content: &self.registry.0,
        };
        let far = BlockPos(pos.0 + strung.way);
        let whole = yard.is_whole(pos);
        let strap = yard.content.straps.strap(strung.stack.item, strung.way);
        let owner = strap.map(|it| it.owner(pos));
        let own = owner == Some(pos);
        if let Some(owner) = owner {
            self.machinery.forget(pos, owner);
        }
        self.loosen(pos);
        if whole {
            self.loosen(far);
        }
        (whole || own).then_some(strung.stack)
    }

    /// Hang a strap around two pulleys, and remember since when it is there.
    pub(super) fn string(&mut self, pos: BlockPos, strung: Strung, hour: u32) {
        let Strung { way, stack } = strung;
        let far = BlockPos(pos.0 + way);
        for (at, way) in [(pos, way), (far, -way)] {
            let note = Some(CellNote::Strap(Strung { way, stack }));
            self.amend(at, None, |chunk, index| chunk.set_note(index, note));
            self.tend(at, hour);
            self.machinery.tie(at);
        }
    }

    /// Forget the strap at one end. The other one can be out of memory, and then it holds
    /// nothing as long as this one is gone.
    fn loosen(&mut self, pos: BlockPos) {
        let chunk = self.chunks.0.get(&pos.chunk());
        if chunk.is_some_and(|it| it.strap(pos.local()).is_some()) {
            self.amend(pos, None, |chunk, index| chunk.set_note(index, None));
            self.machinery.tie(pos);
        }
    }
}

impl Edits<'_, '_> {
    /// Change a gear or the place of some cams, as long as the shaft hardly turns.
    pub(crate) fn shift(&mut self, pos: BlockPos) -> Result<(), Why> {
        let cell = self.reach().cell(pos)?;
        let next = self.content().power.shifted(cell.occupant());
        let next = next.ok_or(Why::Idle)?;
        let speed = self.terrain.machinery.speed(pos).unwrap_or_default();
        if speed >= PowerPart::SHIFT {
            return Err(Why::Rule("the shaft turns too fast"));
        }
        self.apply(pos, cell.with_occupant(next));
        Ok(())
    }

    /// Hang a strap up between a pulley and the nearest other one, or take it down.
    pub(crate) fn strap(
        &mut self,
        id: Entity,
        pos: BlockPos,
        player: &mut PlayerInventory,
        pose: &PlayerPose,
        slot: HeldSlot,
    ) -> Result<(), Why> {
        let held = player.inventory.held(slot).copied();
        if held.is_none() && slot == HeldSlot::Offhand {
            return Err(Why::Rule("only the main hand takes a strap down"));
        }
        let yard = Yard {
            chunks: &self.terrain.chunks,
            content: self.content(),
        };
        let action = Strap::click(held.as_ref(), pos, yard.content, &yard);
        let action = action.ok_or(Why::Idle)?.map_err(StrapStop::key)?;
        match (action, held) {
            (StrapAction::Hang { way, pieces }, Some(_)) => {
                let far = BlockPos(pos.0 + way);
                self.reach().unclaimed(far)?;
                // A changed pack can have made a pulley of something that still holds a thing.
                let holds = |at: BlockPos| {
                    let chunk = self.terrain.chunks.0.get(&at.chunk());
                    let note = chunk.and_then(|it| it.notes.get(&at.local()));
                    note.is_some_and(|it| !matches!(it, CellNote::Strap(_)))
                };
                if [pos, far].into_iter().any(holds) {
                    return Err(Why::Rule("something else is in there"));
                }
                let stack = player.spend(slot, pieces).ok_or(Why::Idle)?;
                // The ends of old ones that have lost the other make room for this. Both have to
                // go first, or the second one would take the new strap for its own.
                for at in [pos, far] {
                    if let Some(old) = self.terrain.untie(at) {
                        self.no_room(id, pose, [old]);
                    }
                }
                let hour = self.environment.hour();
                self.terrain.string(pos, Strung { way, stack }, hour);
                self.reports.did(id, Feat::Belt);
            },
            (StrapAction::Renew { pieces }, Some(_)) => {
                if !yard.is_whole(pos) {
                    return Err(Why::NotLoaded);
                }
                let chunk = self.terrain.chunks.0.get(&pos.chunk());
                let way = chunk.and_then(|it| it.strap(pos.local()));
                let way = way.ok_or(Why::Idle)?.way;
                self.reach().unclaimed(BlockPos(pos.0 + way))?;
                let stack = player.spend(slot, pieces).ok_or(Why::Idle)?;
                let old = self.terrain.untie(pos);
                let hour = self.environment.hour();
                self.terrain.string(pos, Strung { way, stack }, hour);
                if player.mode == GameMode::Survival {
                    let content = &self.terrain.registry.0;
                    let rest = old
                        .and_then(|old| player.inventory.insert(old, content));
                    self.no_room(id, pose, rest);
                }
                self.reports.did(id, Feat::Tend);
            },
            (StrapAction::Take, None) => {
                if !yard.is_whole(pos) {
                    return Err(Why::NotLoaded);
                }
                let stack = self.terrain.untie(pos).ok_or(Why::Idle)?;
                if player.mode == GameMode::Survival {
                    let content = &self.terrain.registry.0;
                    let rest = player.inventory.insert(stack, content);
                    self.no_room(id, pose, rest);
                }
            },
            _ => return Err(Why::Idle),
        }
        player.queue_snapshot();
        Ok(())
    }
}
