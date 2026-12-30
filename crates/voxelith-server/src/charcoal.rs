//! Pile firewood up, set the piles on fire, and follow each kiln by the minute.
use bevy::{
    ecs::system::SystemParam,
    platform::collections::{HashMap, HashSet, hash_map::Entry},
    prelude::*,
};
use typed_builder::TypedBuilder;
use voxelith_climate::{GameTime, WeatherInstant};
use voxelith_core::{
    BlockId, BlockPos, BlockRegistry, CHUNK_SIZE, CellState, Charring,
    FireState, HeldSlot, Lighter, PileAction, Room, Smoulder,
};

use crate::{
    ChunkMap, ColumnLoader, Edits, PlayerInventory, WorldClock,
    environment::Environment, fire::Fires, rooms::ServerRooms, world::Registry,
};

impl Edits<'_, '_> {
    /// Do what one click can do to a pile, which the caller has targeted.
    pub(crate) fn tend_pile(
        &mut self,
        player: Entity,
        pos: BlockPos,
        slot: HeldSlot,
        inventory: &mut PlayerInventory,
    ) {
        let held = inventory.inventory.held(slot);
        let Some((charring, block)) = self
            .terrain
            .fires
            .blocks
            .charring
            .zip(self.terrain.block(pos))
        else {
            return;
        };
        let fires = &self.terrain.fires.blocks;
        let items = &self.content().items;
        match charring.choose(block, held, fires, items) {
            Some(PileAction::Add(grown)) => {
                if self.reach().overlaps_player(pos, grown, block) {
                    let reason = "player overlap";
                    self.reports.refuse(player, "pile", Some(pos), reason);
                    return;
                }
                inventory.spend(slot, Charring::BUNDLE.into());
                self.apply(pos, grown.into());
            },
            Some(PileAction::Light(Lighter::Torch)) => {
                self.light(player, pos);
            },
            // Rubbing takes a timed HoldUse, and a few logs wait for more.
            Some(PileAction::Light(Lighter::Drill(_)) | PileAction::TooFew)
            | None => {
                let reason = "nothing to do with this in the hand";
                self.reports.refuse(player, "pile", Some(pos), reason);
            },
        }
    }

    /// Set a pile on fire together with those that touch it, and tell whether they burn.
    ///
    /// The burning ones fill their cells, so nobody can stand on a low one meanwhile.
    pub(crate) fn light_piles(
        &mut self,
        player: Entity,
        pos: BlockPos,
        charring: Charring,
    ) -> bool {
        let cold = |at| {
            let block = self.terrain.block(at);
            block.is_some_and(|block| charring.logs(block).is_some())
        };
        let piles = Charring::joined(pos, Charring::MOST, cold);
        let lit = charring.lit;
        // Those of other people would burn down together with them.
        let ours = piles.iter().map(|&at| self.reach().unclaimed(at));
        if let Err(reason) = ours.collect::<Result<(), _>>() {
            self.reports.refuse(player, "pile", Some(pos), reason);
            return false;
        }
        if piles
            .iter()
            .any(|&at| self.reach().overlaps_player(at, lit, BlockId::AIR))
        {
            let reason = "player overlap";
            self.reports.refuse(player, "pile", Some(pos), reason);
            return false;
        }
        tracing::debug!("{player} lit {} piles at {pos:?}", piles.len());
        let cells = piles.iter().map(|&at| (at, CellState::from(lit)));
        self.apply_all(&cells.collect::<Vec<_>>());
        true
    }
}

impl ChunkMap {
    /// Borrow a burning pile, and whether its chunk has to be saved.
    fn pile_mut(
        &mut self,
        pos: BlockPos,
    ) -> Option<(&mut Smoulder, &mut bool)> {
        match self.fire_mut(pos)? {
            (FireState::Pile(pile), dirty) => Some((pile, dirty)),
            _ => None,
        }
    }

    /// Tell whether the rain gets to the roof over a pile.
    fn is_wet(&self, pile: BlockPos, blocks: &BlockRegistry) -> bool {
        let roof = Charring::roof(pile, blocks, |at| self.cell(at));
        let layer = |chunk| Some(&self.0.get(&chunk)?.cells);
        roof.is_none_or(|roof| !blocks.is_sheltered(roof, layer))
    }
}

/// The rain of past hours, of which each one is worked out once.
struct Showers<'a> {
    environment: &'a Environment,
    loader: &'a ColumnLoader,
    instants: HashMap<u64, WeatherInstant<'a>>,
}

impl Showers<'_> {
    /// Tell whether it rains on a cell in a whole hour of world time.
    fn at(&mut self, pos: BlockPos, hour: u64) -> bool {
        let model = &self.environment.simulation.model;
        let instants = &mut self.instants;
        let instant = instants.entry(hour).or_insert_with(|| {
            let total_hours = hour as f64;
            model.weather(&GameTime { total_hours })
        });
        let grid = self.loader.climate(pos.column());
        grid.is_some_and(|grid| grid.weather_at(pos, instant).is_rain())
    }
}

/// Everything that decides what has become of the burning piles by now.
#[derive(SystemParam)]
pub(crate) struct Kilns<'w> {
    fires: ResMut<'w, Fires>,
    chunks: ResMut<'w, ChunkMap>,
    rooms: ResMut<'w, ServerRooms>,
    registry: Res<'w, Registry>,
    environment: Res<'w, Environment>,
    loader: Res<'w, ColumnLoader>,
    clock: Res<'w, WorldClock>,
}

impl Fires {
    /// How far away a block can close or open the space beside a pile, with its walls.
    pub(crate) const NEAR: i32 = Room::CELLAR + 2;

    /// So many columns away such a block still can be.
    const COLUMNS: i32 = (Self::NEAR + CHUNK_SIZE - 1) / CHUNK_SIZE;

    /// Tell whether a change in a cell can open or close a pile, or expose it to the rain.
    /// The roof can be anywhere above it.
    pub(crate) fn reaches(change: BlockPos, pile: BlockPos) -> bool {
        let step = change.0 - pile.0;
        let above = step.xz() == IVec2::ZERO && step.y > 0;
        above || step.abs().max_element() <= Self::NEAR
    }

    /// Remember a change, which can matter to the kilns around it.
    pub(crate) fn disturb(&mut self, pos: BlockPos) {
        if !self.piles.is_empty() {
            self.changed.insert(pos);
        }
    }

    /// Forget a pile that has gone or that leaves memory.
    pub(crate) fn forget_pile(&mut self, pos: BlockPos) {
        if let Entry::Occupied(mut piles) = self.piles.entry(pos.column()) {
            piles.get_mut().remove(&pos);
            if piles.get().is_empty() {
                piles.remove();
            }
        }
        self.disturbed.remove(&pos);
    }

    /// Take all piles that somebody has to look at, together with those around all changes
    /// since the last time. A whole tree falls at once, so its cells are looked at together.
    pub(crate) fn take_disturbed(&mut self) -> HashSet<BlockPos> {
        let mut columns: HashMap<_, Vec<_>> = HashMap::new();
        for pos in self.changed.drain() {
            columns.entry(pos.column()).or_default().push(pos);
        }
        let mut found = std::mem::take(&mut self.disturbed);
        let around = -Self::COLUMNS..=Self::COLUMNS;
        for (column, changes) in columns {
            let beside = around.clone().flat_map(|x| {
                around.clone().map(move |z| column + IVec2::new(x, z))
            });
            let piles = beside.filter_map(|it| self.piles.get(&it)).flatten();
            for &pile in piles {
                if !found.contains(&pile)
                    && changes.iter().any(|&it| Self::reaches(it, pile))
                {
                    found.insert(pile);
                }
            }
        }
        found
    }
}

impl Kilns<'_> {
    /// Look at every kiln of firewood once per game minute, and at some of them right after
    /// something around them has changed.
    ///
    /// The time since the last look counts by what was true then. That includes a whole
    /// absence, because nothing changes in terrain that is not loaded. As long as nobody can
    /// tell whether a kiln is closed, its clock waits for the missing part.
    pub(crate) fn smoulder(mut kilns: Kilns<'_>, mut last: Local<'_, i64>) {
        let hours = kilns.clock.time().total_hours;
        let minute = (hours * 60.).floor() as i64;
        let same = std::mem::replace(&mut *last, minute) == minute;
        if !same && !kilns.fires.piles.is_empty() {
            let Fires {
                piles, disturbed, ..
            } = &mut *kilns.fires;
            disturbed.extend(piles.values().flatten());
        }
        Self::settle(kilns);
    }

    /// Bring the kilns up to date around which something has changed.
    ///
    /// This also has to run before any terrain leaves and before every save, or a long absence
    /// would count by what was true before the last change.
    pub(crate) fn settle(mut kilns: Kilns<'_>) {
        let disturbed = kilns.fires.take_disturbed();
        if disturbed.is_empty() {
            return;
        }
        let Some(charring) = kilns.fires.blocks.charring else {
            return;
        };
        #[expect(
            clippy::cast_sign_loss,
            reason = "world time never is negative"
        )]
        let now = (kilns.clock.time().total_hours * 3600.) as u64;
        let mut showers = Showers {
            environment: &kilns.environment,
            loader: &kilns.loader,
            instants: HashMap::new(),
        };
        let mut burning = Burning::builder()
            .charring(&charring)
            .blocks(&kilns.registry.0.blocks)
            .chunks(&mut kilns.chunks)
            .rooms(&mut kilns.rooms)
            .build();
        let mut starts: Vec<_> = disturbed.into_iter().collect();
        // Large kilns fall into the same parts every time.
        starts.sort_unstable_by_key(|pos| pos.0.to_array());
        let mut seen = HashSet::new();
        for start in starts {
            if seen.contains(&start) {
                continue;
            }
            let chunks = &burning.chunks;
            let piles = Charring::joined(start, Charring::JOINED, |at| {
                !seen.contains(&at) && chunks.block(at) == Some(charring.lit)
            });
            seen.extend(piles.iter().copied());
            burning.follow(&piles, now, &mut showers);
        }
    }
}

/// The land around the piles while somebody looks at them.
#[derive(TypedBuilder)]
struct Burning<'a> {
    charring: &'a Charring,
    blocks: &'a BlockRegistry,
    chunks: &'a mut ChunkMap,
    rooms: &'a mut ServerRooms,
}

impl Burning<'_> {
    /// Bring the piles of one kiln up to a second of world time, and note how it stands now.
    fn follow(
        &mut self,
        piles: &[BlockPos],
        now: u64,
        showers: &mut Showers<'_>,
    ) {
        let blocks = self.blocks;
        let (chunks, rooms) = (&mut *self.chunks, &mut *self.rooms);
        let cover = self.charring.cover(
            piles,
            blocks,
            |at| chunks.cell(at),
            |at| rooms.around(at, chunks, blocks),
        );
        if cover.flaw.is_none() && cover.unknown {
            return;
        }
        // The one that has been watched for longest knows what happened to the others.
        let known = piles.iter().filter_map(|&at| match chunks.fire(at)? {
            FireState::Pile(pile) => Some(*pile),
            _ => None,
        });
        let leader = known.max_by_key(|pile| pile.at);
        let count = u8::try_from(piles.len()).unwrap_or(u8::MAX);
        let open = cover.flaw.is_some();
        for &at in piles {
            let wet = chunks.is_wet(at, blocks);
            let Some((pile, dirty)) = chunks.pile_mut(at) else {
                continue;
            };
            let before = *pile;
            if pile.at == 0 {
                // Somebody has just lit it.
                pile.at = now;
                pile.piles = count;
            } else if let Some(leader) = &leader {
                pile.follow(leader, |hour| showers.at(at, hour));
            }
            let gap = now.saturating_sub(pile.at);
            let aired = if pile.open { gap } else { 0 };
            pile.pass(now, aired, |hour| showers.at(at, hour));
            pile.open = open;
            pile.wet = wet;
            // An opened kiln still yields by what it was while it was closed.
            if !open {
                pile.hollow = cover.hollow.contains(&at);
                pile.piles = count;
            }
            // The time alone follows again from the last save.
            let state = |it: &Smoulder| {
                (it.open, it.wet, it.hollow, it.piles, it.at == 0)
            };
            if state(&before) != state(pile) {
                tracing::debug!("the pile at {at:?} is {pile:?} now");
                *dirty = true;
            }
        }
    }
}
