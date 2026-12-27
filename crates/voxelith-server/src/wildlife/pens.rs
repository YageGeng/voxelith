//! Look after the animals that people keep: find out what they can reach, let their hours
//! pass, and carry the results into the terrain.
use std::{collections::VecDeque, sync::Arc, time::Duration};

use bevy::{
    math::DVec3,
    platform::collections::{HashMap, HashSet},
    prelude::*,
};
use typed_builder::TypedBuilder;
use voxelith_climate::{GameTime, Latitude, Season};
use voxelith_core::{
    AnimalDef, BlockId, BlockPos, Feat, Individual, ItemStack, Pen, Plight,
    Sex, Sire, Spell, StableBook, Store, StoreKind, ToolKind,
};
use voxelith_protocol::AnimalCare;

use super::{
    Animal, Chore, Herds, Neighbour, Pack, PackId, Packs, Wildlife,
    body::Ground,
};
use crate::{DropSpawn, deeds::Did};

/// The ground that some animals can walk over, and what stands on it.
#[derive(TypedBuilder)]
pub(super) struct Yard {
    /// Where feet can stand, as the animals spread over it.
    floor: Vec<BlockPos>,
    /// Nothing leads out of here.
    closed: bool,
    /// Some of the land around is not in memory, so nobody can tell what is there.
    #[builder(default)]
    cut: bool,
    /// Fresh water that nobody has to carry.
    pond: bool,
    stores: Vec<(BlockPos, BlockId)>,
}

impl Yard {
    /// Nobody looks for a trough farther away than this, on the level and up.
    const REACH: IVec3 = IVec3::new(16, 4, 16);
    /// The most cells within this reach, with some on top of each other.
    const LARGEST: usize = 2048;
    /// Dung covers no more than one cell out of so many.
    const CLEAN: usize = 8;

    /// Name the cell that an animal stands in, also on top of something low.
    fn cell(feet: DVec3) -> BlockPos {
        BlockPos((feet + DVec3::Y * 0.1).floor().as_ivec3())
    }

    /// Tell whether animals in this yard have something to eat out of.
    fn has_trough(&self, stables: &StableBook) -> bool {
        self.stores
            .iter()
            .any(|&(_, block)| stables.is_manger(block))
    }
}

impl Ground<'_> {
    /// Spread out from some feet like an animal that explores its surroundings.
    fn explore(
        &self,
        from: BlockPos,
        tall: i32,
        fresh: Option<BlockId>,
    ) -> Yard {
        let sides = [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z];
        let mut yard = Yard::builder()
            .floor(vec![from])
            .closed(true)
            .pond(false)
            .stores(Vec::new())
            .build();
        let mut seen = HashSet::from([from]);
        let mut queue = VecDeque::from([from]);
        while let Some(feet) = queue.pop_front() {
            for side in sides {
                let at = BlockPos(feet.0 + side);
                let Some(next) = self.next(at, tall, false) else {
                    if self.chunks.block(at).is_none() {
                        yard.cut = true;
                        yard.closed = false;
                    }
                    yard.pond |=
                        [at, BlockPos(at.0 - IVec3::Y)].into_iter().any(|at| {
                            fresh.is_some() && self.chunks.block(at) == fresh
                        });
                    continue;
                };
                let away = (next.0 - from.0).abs();
                if away.cmpgt(Yard::REACH).any()
                    || yard.floor.len() >= Yard::LARGEST
                {
                    yard.closed = false;
                } else if seen.insert(next) {
                    yard.floor.push(next);
                    queue.push_back(next);
                }
            }
        }
        yard
    }
}

impl Animal {
    /// Sum up how it fares. Nobody asks that of an animal that never lives with people.
    pub(super) fn care(&self, def: &AnimalDef, now: f64) -> Option<AnimalCare> {
        def.husbandry.as_ref()?;
        let own = &self.own;
        #[expect(clippy::cast_sign_loss, reason = "no weight is negative")]
        let weight = (own.weight * 100.).round() as u8;
        let care = AnimalCare::builder()
            .generation(own.generation)
            .weight(weight)
            .kept(!self.pack.wild)
            .fed(own.care.food > 0.)
            .watered(own.care.water > 0.)
            .expecting(own.pregnancy.is_some())
            .milk(own.has_milk(def, now))
            .led(self.leash.is_some())
            .ill(own.is_ill())
            .crowded(own.care.crowded)
            .foul(own.care.foul);
        Some(care.build())
    }
}

impl Neighbour {
    /// Look at an animal of a herd, unless it is dead or in a trap.
    fn new(own: &Individual, pack: PackId, def: &AnimalDef) -> Option<Self> {
        let joined = own.care.joined;
        let sire = (own.grown_at(def).max(joined), Sire::from(own));
        let (since, until) = own.illness();
        let neighbour = Self::builder()
            .pack(pack)
            .at(Yard::cell(own.pos))
            .born(own.born.max(joined))
            .unborn(own.pregnancy.map_or(0, |it| it.litter))
            .sire((own.sex == Sex::Male).then_some(sire))
            .ill((since.max(joined), until));
        (own.plight == Plight::Free).then(|| neighbour.build())
    }
}

impl Wildlife {
    /// Move an awake animal from its herd to the one that people keep in the column where it
    /// is now. Tell whether that worked, since the other herd can still be asleep.
    pub(super) fn rehome(
        &mut self,
        member: Entity,
        animal: &mut Animal,
        now: f64,
    ) -> bool {
        let at = BlockPos(animal.own.pos.floor().as_ivec3());
        let column = at.chunk().0.xz();
        let new = PackId {
            column,
            species: animal.pack.species,
            wild: false,
        };
        if new == animal.pack {
            return true;
        }
        let Some(packs) = self.columns.get_mut(&column) else {
            return false;
        };
        // What it has not lived through yet with the old herd is still to come.
        let since = now.floor().min(animal.own.hour);
        let host = packs.host(new.species, at, since);
        if !host.awake && !host.herd.animals.is_empty() {
            return false;
        }
        host.awake = true;
        host.members.push(member);
        if let Some(packs) = self.columns.get_mut(&animal.pack.column) {
            packs.dirty = true;
            if let Some(old) = packs.find(new.species, animal.pack.wild) {
                old.dismiss(member);
                // It is lost to the wild like one that was shot.
                old.herd.lose_one();
            }
        }
        animal.own.care.joined = now;
        tracing::debug!("{member} moved to the kept herd of {column}");
        animal.pack = new;
        true
    }
}

impl Herds<'_, '_> {
    /// How long to wait for land that is not in memory before the next look.
    const RETRY: Duration = Duration::from_secs(10);
    /// Whoever is this near takes part in a birth.
    const WITNESS: f64 = 48.;
    /// Whoever has bred so many generations has chosen the parents.
    const LINEAGE: u16 = 3;

    /// Survey the land around some feet.
    fn yard(&self, feet: DVec3, def: &AnimalDef) -> Yard {
        let [_, height] = def.body(true);
        let tall = height.ceil().max(1.) as i32;
        let content = &self.registry.0;
        let fresh = self.fires.blocks.pot.map(|pot| pot.water);
        let from = Yard::cell(feet);
        let ground = self.ground();
        let mut yard = ground.explore(from, tall, fresh);
        // Troughs stand beside the floor, and nests on it.
        let sides =
            [IVec3::ZERO, IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z];
        let mut seen = HashSet::new();
        let mut stores = Vec::new();
        for (feet, side) in yard
            .floor
            .iter()
            .flat_map(|&feet| sides.map(|side| (feet, side)))
        {
            let at = BlockPos(feet.0 + side);
            let block = ground.chunks.block(at);
            let block = block.filter(|&id| id != BlockId::AIR);
            if let Some(block) = block
                && content.stables.at(block).next().is_some()
                && seen.insert(at)
            {
                stores.push((at, block));
            }
        }
        yard.stores = stores;
        yard
    }

    /// Count the cells of a yard that are good for something, up to a number.
    fn count(
        yard: &Yard,
        most: usize,
        wanted: impl Fn(BlockPos) -> bool,
    ) -> usize {
        let cells = yard.floor.iter().copied();
        cells.filter(|&at| wanted(at)).take(most).count()
    }

    /// Describe a yard in plain numbers. The stores are those of the yard, without the ones
    /// that hold nothing useful. Nobody asks for a roof unless it is cold.
    fn pen(&self, yard: &Yard, cold: bool) -> (Pen, Vec<(BlockPos, BlockId)>) {
        let content = &self.registry.0;
        let (blocks, stables) = (&content.blocks, &content.stables);
        let chunks = self.world.chunks();
        let layer = |chunk| Some(&chunks.0.get(&chunk)?.cells);
        let mut places = Vec::new();
        let mut stores = Vec::new();
        for &(at, block) in &yard.stores {
            // Others can have eaten out of the same trough in this very tick.
            let mut chores = self.wildlife.chores.iter().rev();
            let eaten = chores.find_map(|chore| match *chore {
                Chore::Shift { at: other, to, .. } if other == at => Some(to),
                _ => None,
            });
            let block = eaten.unwrap_or(block);
            let Some((kind, level, most)) = stables.stock(block) else {
                continue;
            };
            // The rain of these hours falls once, however many herds drink of it.
            let open = kind == StoreKind::Water
                && !self.wildlife.rained.contains(&at)
                && !blocks.is_sheltered(at, layer);
            let store = Store::builder()
                .kind(kind)
                .level(level)
                .most(most)
                .open(open);
            stores.push(store.build());
            places.push((at, block));
        }
        let roofed = |at: BlockPos| blocks.is_sheltered(at, layer);
        let grass = |at: BlockPos| {
            let below = chunks.block(BlockPos(at.0 - IVec3::Y));
            below.and_then(|id| blocks.def(id)).is_some_and(|def| {
                def.mining.tool == Some(ToolKind::Shovel)
                    && def.fertility().is_none()
            })
        };
        let kept = yard.has_trough(stables);
        // Looking for a roof goes up to the sky, for each of the cells.
        let roof = if kept && cold {
            Self::count(yard, Pen::CROWDED, roofed)
        } else {
            0
        };
        // Nobody expects a clean corner where there is hardly room for one animal, and what
        // finds no free ground makes none foul either. Another herd may have used the same
        // ground a moment ago.
        let soiled = self.soiled(yard);
        let free = |at| chunks.can_soil(at, content) && !soiled.contains(&at);
        let clean = self.clean(yard).saturating_sub(soiled.len());
        let clean = Some(clean).filter(|&clean| {
            yard.floor.len() >= Yard::CLEAN
                && Self::count(yard, clean, free) == clean
        });
        let clean = clean.unwrap_or(usize::MAX);
        // More than that is no use to the largest herd.
        let meadow = Pen::CROWDED * Pen::PASTURE_EACH;
        let pen = Pen::builder()
            .stores(stores)
            .kept(kept)
            .pond(yard.pond)
            .roof(roof)
            .grass(Self::count(yard, meadow, grass))
            .floor(yard.floor.len())
            .clean(clean)
            .build();
        (pen, places)
    }

    /// List all free animals in the care of people, whether they are awake or not.
    pub(super) fn census(
        &self,
        columns: &HashMap<IVec2, Packs>,
    ) -> Vec<Neighbour> {
        let mut all = Vec::new();
        for (&column, packs) in columns {
            for pack in packs.list.iter().filter(|it| !it.herd.is_wild()) {
                let def = pack.herd.def(&self.registry.0);
                let members = pack.members.iter();
                let awake = members.filter_map(|&it| self.animals.get(it).ok());
                let awake = awake.map(|animal| &animal.own);
                let id = pack.id(column);
                let both = awake.chain(&pack.herd.animals);
                all.extend(both.filter_map(|own| Neighbour::new(own, id, def)));
            }
        }
        all
    }

    /// Look up the weather that some hours ended with.
    fn spell(&self, home: BlockPos, now: f64, hours: f64) -> Spell {
        let time = GameTime { total_hours: now };
        let north = Latitude::at(home.0.z).northern;
        let winter = time.season(&self.clock.calendar(), north);
        let year = Wildlife::local_year(&self.clock, home, time);
        let season = Individual::season_weight(year);
        let spell = Spell::builder()
            .now(now)
            .hours(hours)
            .winter(winter == Season::Winter)
            .season(season);
        let Some(climate) = self.loader.climate(home.chunk().0.xz()) else {
            return spell.build();
        };
        let instant = self.environment.simulation.model.weather(&time);
        let weather = climate.weather_at(home, &instant);
        spell
            .temperature(weather.temperature)
            .rain(weather.is_rain())
            .build()
    }

    /// Let the full hours since the last look pass for a herd that people keep, wherever each
    /// of its animals lives. Those of one yard share everything there.
    ///
    /// All herds do this when the hour strikes, so that those of one yard do it together.
    pub(super) fn keep(&mut self, column: IVec2, pack: &mut Pack) {
        let now = self.clock.time().total_hours.floor();
        let content = Arc::clone(&self.registry.0);
        let def = pack.herd.def(&content);
        // Nobody can tell what happened more than a year ago.
        let year = self.clock.calendar().hours_per_year();
        let start = pack.kept.max(now - year);
        if !pack.is_due(now, self.clock.elapsed) || def.husbandry.is_none() {
            return;
        }
        // The entities come first, and then those that wait to become some.
        let awake: Vec<_> = pack
            .members
            .iter()
            .filter_map(|&it| Some((it, self.animals.get(it).ok()?.own)))
            .collect();
        let entities = awake.iter().map(|&(_, own)| own);
        let mut all: Vec<Individual> =
            entities.chain(pack.herd.animals.iter().copied()).collect();
        let Some(yards) = self.share_out(&all, def) else {
            pack.blocked = self.clock.elapsed + Self::RETRY;
            return;
        };
        pack.kept = now;
        for own in &mut all {
            // Whoever sits in a trap has nothing to eat, but it is not for long.
            if let Plight::Trapped { .. } = own.plight {
                own.pass(def, now, own.weight);
            }
        }
        // All of them have the weather of their home.
        let mut spells = Vec::new();
        let mut hour = start;
        while hour < now {
            // A step ends where somebody came to see the rest.
            let end = if hour < pack.woke {
                pack.woke.min(now)
            } else {
                now
            };
            let hours = (end - hour).min(Spell::LONGEST);
            hour += hours;
            spells.push(self.spell(pack.herd.home, hour, hours));
        }
        let id = pack.id(column);
        for (yard, group) in yards {
            let mut herd: Vec<_> =
                group.iter().filter_map(|&i| all.get(i).copied()).collect();
            let (mut pen, places) =
                self.pen(&yard, spells.iter().any(Spell::is_cold));
            let floor: HashSet<_> = yard.floor.iter().copied().collect();
            let census = self.wildlife.census.iter();
            for other in
                census.filter(|it| it.pack != id && floor.contains(&it.at))
            {
                pen.others.push(other.born);
                pen.unborn += usize::from(other.unborn);
                pen.ill.push(other.ill);
                let same = other.pack.species == id.species;
                pen.sires.extend(other.sire.filter(|_| same));
            }
            let before: Vec<_> = pen.stores.iter().map(|it| it.level).collect();
            for spell in &spells {
                pen.pass(&mut herd, def, spell, &mut self.wildlife.rng);
                // Nobody finds an egg any more that has lain in the open for days.
                if spell.now <= pack.woke {
                    pen.loose.clear();
                }
            }
            let young = herd.split_off(group.len());
            let lineage = young.iter().map(|own| own.generation).max();
            for (&i, own) in group.iter().zip(herd) {
                if let Some(old) = all.get_mut(i) {
                    *old = own;
                }
            }
            // They are numbers until the next roll call finds a place for them.
            all.extend(young);
            for ((&(at, from), store), before) in
                places.iter().zip(&pen.stores).zip(before)
            {
                self.wildlife.rained.push(at);
                let by = store.level as i8 - before as i8;
                let to = content.stables.shifted(from, store.kind, by);
                if let Some(to) = to.filter(|_| by != 0) {
                    let chore = Chore::Shift { at, from, to };
                    self.wildlife.chores.push(chore);
                }
            }
            self.leave(&yard, &pen, lineage, def);
        }
        // The herds that come after this one share the land with whoever is there now.
        let census = &mut self.wildlife.census;
        census.retain(|it| it.pack != id);
        census
            .extend(all.iter().filter_map(|own| Neighbour::new(own, id, def)));
        let mut all = all.into_iter();
        for (entity, _) in &awake {
            if let Some(own) = all.next()
                && let Ok(mut animal) = self.animals.get_mut(*entity)
            {
                animal.own = own;
            }
        }
        pack.herd.animals = all.collect();
    }

    /// Survey the yards in which the free animals of a herd live, and tell who is in which.
    /// Returns nothing while a part of that land is not in memory.
    fn share_out(
        &self,
        all: &[Individual],
        def: &AnimalDef,
    ) -> Option<Vec<(Yard, Vec<usize>)>> {
        let free = all.iter().enumerate();
        let free = free.filter(|(_, own)| own.plight == Plight::Free);
        let mut rest: Vec<_> = free.map(|(i, own)| (i, own.pos)).collect();
        let mut yards = Vec::new();
        while let Some(&(first, feet)) = rest.first() {
            let yard = self.yard(feet, def);
            if yard.cut {
                return None;
            }
            let floor: HashSet<_> = yard.floor.iter().copied().collect();
            let (group, others): (Vec<_>, Vec<_>) =
                rest.into_iter().partition(|&(i, pos)| {
                    i == first || floor.contains(&Yard::cell(pos))
                });
            rest = others;
            yards.push((yard, group.into_iter().map(|(i, _)| i).collect()));
        }
        Some(yards)
    }

    /// Find where other herds of this roll call leave something behind in a yard.
    fn soiled(&self, yard: &Yard) -> HashSet<BlockPos> {
        let chores = self.wildlife.chores.iter();
        let places = chores.filter_map(|chore| match *chore {
            Chore::Soil(at) if yard.floor.contains(&at) => Some(at),
            _ => None,
        });
        places.collect()
    }

    /// Count how much more dung fits on the ground of a yard before that is foul.
    fn clean(&self, yard: &Yard) -> usize {
        let dung = self.registry.0.stables.dung();
        let lies = |at: BlockPos| {
            dung.is_some() && self.world.chunks().block(at) == dung
        };
        let most = yard.floor.len() / Yard::CLEAN;
        most.saturating_sub(Self::count(yard, most, lies))
    }

    /// Put into the terrain what a yard got out of its animals, and praise whoever is near.
    fn leave(
        &mut self,
        yard: &Yard,
        pen: &Pen,
        lineage: Option<u16>,
        def: &AnimalDef,
    ) {
        let content = Arc::clone(&self.registry.0);
        let room = self.clean(yard);
        let mut soiled = self.soiled(yard);
        for _ in 0..room.saturating_sub(soiled.len()).min(pen.dung as usize) {
            let start = self.wildlife.rng.usize(..yard.floor.len());
            let (rest, first) = yard.floor.split_at(start);
            let chunks = self.world.chunks();
            let mut places = first.iter().chain(rest);
            let free = places.find(|&&at| {
                chunks.can_soil(at, &content) && !soiled.contains(&at)
            });
            let Some(&at) = free else {
                break;
            };
            soiled.insert(at);
            self.wildlife.chores.push(Chore::Soil(at));
        }
        let laying = def.husbandry.as_ref().and_then(|it| it.laying);
        if let Some(laying) = laying {
            for &at in &pen.loose {
                if let Some(egg) = ItemStack::fresh(laying.item, 1, &content) {
                    let drop = DropSpawn::builder()
                        .pos(at + DVec3::Y * 0.2)
                        .stack(egg)
                        .velocity(Vec3::ZERO);
                    self.drops.write(drop.build());
                }
            }
        }
        let Some(lineage) = lineage else {
            return;
        };
        tracing::debug!("{} young {} were born", pen.born, def.code);
        let Some(home) = yard.floor.first().map(|at| at.0.as_dvec3()) else {
            return;
        };
        for hunter in &self.wildlife.hunters {
            if hunter.at.distance(home) >= Self::WITNESS {
                continue;
            }
            let player = hunter.who;
            let feat = Feat::Birth;
            self.deeds.write(Did { player, feat });
            if lineage >= Self::LINEAGE {
                let feat = Feat::Lineage;
                self.deeds.write(Did { player, feat });
            }
        }
    }

    /// Take over the wild animals that somebody has fenced in together with a trough.
    /// Returns those that belong to people from now on.
    pub(super) fn fenced_in(&self, pack: &Pack) -> Vec<Entity> {
        let def = pack.herd.def(&self.registry.0);
        let stables = &self.registry.0.stables;
        let mut kept = Vec::new();
        if !pack.herd.is_wild() || def.husbandry.is_none() {
            return kept;
        }
        for &member in &pack.members {
            let Ok(animal) = self.animals.get(member) else {
                continue;
            };
            if !animal.is_free() {
                continue;
            }
            let at = animal.own.pos;
            let cell = BlockPos(at.floor().as_ivec3());
            let troughs = self
                .world
                .chunks()
                .find(cell, Yard::REACH, |id| stables.is_manger(id));
            if troughs.is_empty() {
                continue;
            }
            let yard = self.yard(at, def);
            if yard.closed && yard.has_trough(stables) {
                kept.push(member);
            }
        }
        kept
    }
}
