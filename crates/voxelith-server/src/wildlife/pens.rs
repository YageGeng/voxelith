//! Look after the animals that people keep: find out what they can reach, let their hours
//! pass, and carry the results into the terrain.
use std::{sync::Arc, time::Duration};

use bevy::{
    math::DVec3,
    platform::collections::{HashMap, HashSet},
    prelude::*,
};
use typed_builder::TypedBuilder;
use voxelith_climate::{GameTime, Latitude, Season};
use voxelith_core::{
    AnimalDef, BlockDef, BlockId, BlockPos, Feat, Individual, ItemStack,
    Neighbour, Outcome, Pen, Plight, Sex, Sire, Spell, StableBook, Vicinity,
};
use voxelith_protocol::AnimalCare;

use super::{
    Animal, Chore, Herds, Pack, PackId, Packs, Stray, Wildlife,
    body::{Ground, Tread},
};
use crate::{ChunkMap, DropSpawn, deeds::Did, world::Stamp};

/// The ground that some animals can walk over, and what stands on it.
#[derive(TypedBuilder)]
pub(super) struct Yard {
    /// Where feet can stand, as the animals spread over it, and the same in no order.
    floor: Vec<BlockPos>,
    cells: HashSet<BlockPos>,
    /// The cells with a way back to where the walk began, if some may have none. Animals drop
    /// farther than they climb, so what is true for one of them can be wrong for another.
    #[builder(default)]
    home: Option<HashSet<BlockPos>>,
    /// How high the animals are that can walk there.
    tall: i32,
    /// Nothing leads out of here.
    #[builder(default = true)]
    closed: bool,
    /// The first cell that is too far away for the walk.
    #[builder(default)]
    exit: Option<BlockPos>,
    /// Some of the land around is not in memory, so nobody can tell what is there.
    #[builder(default)]
    cut: bool,
    /// A lake with fresh water that nobody has to carry, frozen or not.
    #[builder(default)]
    pond: bool,
    #[builder(default)]
    stores: Vec<(BlockPos, BlockId)>,
    /// The terrain on which all of this depends. While that stays the same, nobody has to
    /// look again.
    seen: Stamp,
}

impl Yard {
    /// Nobody looks for a trough farther away than this, on the level and up.
    const REACH: IVec3 = IVec3::new(16, 4, 16);
    /// Troughs stand beside the floor.
    const TROUGHS: IVec3 = IVec3::new(17, 4, 17);
    /// The most cells within this reach, with some on top of each other.
    const LARGEST: usize = 2048;
    /// Dung covers no more than one cell out of so many.
    const CLEAN: usize = 8;

    /// Name the cell that an animal stands in, also on top of something low.
    fn cell(feet: DVec3) -> BlockPos {
        BlockPos::from(feet + DVec3::Y * 0.1)
    }

    /// Tell how many cells on top of each other a grown animal needs.
    fn headroom(def: &AnimalDef) -> i32 {
        let [_, height] = def.body(true);
        height.ceil().max(1.) as i32
    }

    /// Put a box around some cells, with a margin.
    fn bounds(
        cells: impl Iterator<Item = BlockPos>,
        margin: IVec3,
    ) -> Option<Vicinity> {
        let ends = cells.fold(None, |ends: Option<(IVec3, IVec3)>, at| {
            let (low, high) = ends.unwrap_or((at.0, at.0));
            Some((low.min(at.0), high.max(at.0)))
        });
        ends.map(|(low, high)| Vicinity {
            center: BlockPos((low + high).div_euclid(IVec3::splat(2))),
            // Half of an odd length is rounded down.
            reach: (high - low + 1) / 2 + margin,
        })
    }

    /// Tell whether an animal at this cell would find out the same about ways out of here.
    fn answers(&self, at: BlockPos) -> bool {
        self.is_home(at)
            && self.exit.is_none_or(|exit| {
                let away = (exit.0 - at.0).abs();
                away.cmpgt(Self::REACH).any()
                    || self.floor.len() >= Self::LARGEST
            })
    }

    /// Tell whether animals can get from here to a trap. Whoever has found a way out can go
    /// on farther than anybody has looked, but what is not in memory is no way out.
    pub(super) fn is_open_to(&self, trap: BlockPos) -> bool {
        self.leads_to(trap) || !self.closed && !self.cut
    }

    /// Tell whether animals in this yard have something to eat out of.
    fn has_trough(&self, stables: &StableBook) -> bool {
        self.stores
            .iter()
            .any(|&(_, block)| stables.is_manger(block))
    }

    /// Tell whether an animal at this cell gets to all the places that the first one does.
    fn is_home(&self, at: BlockPos) -> bool {
        self.home.as_ref().unwrap_or(&self.cells).contains(&at)
    }

    /// Tell whether somebody in here gets as far as this cell or right beside it.
    fn leads_to(&self, at: BlockPos) -> bool {
        let sides =
            [IVec3::ZERO, IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z];
        sides.into_iter().any(|side| {
            let beside = |dy| BlockPos(at.0 + side + IVec3::Y * dy);
            [-1, 0, 1]
                .map(beside)
                .iter()
                .any(|it| self.cells.contains(it))
        })
    }

    /// Count the cells that are good for something, up to a number.
    fn count(&self, most: usize, wanted: impl Fn(BlockPos) -> bool) -> usize {
        let cells = self.floor.iter().copied();
        cells.filter(|&at| wanted(at)).take(most).count()
    }
}

/// Somebody who walks over the land to find out where that leads.
#[derive(TypedBuilder)]
struct Explorer<'a> {
    ground: Ground<'a>,
    stables: &'a StableBook,
    /// Fresh water, open and frozen.
    lake: [BlockId; 2],
    tall: i32,
    /// Goes on when there is a way out, to see everything within reach.
    whole: bool,
}

impl Explorer<'_> {
    /// Spread out from some feet like an animal that explores its surroundings.
    fn walk(&self, from: BlockPos) -> Yard {
        let chunks = self.ground.chunks;
        let mut yard = Yard::builder()
            .floor(vec![from])
            .cells(HashSet::from([from]))
            .tall(self.tall)
            .seen(chunks.stamp(std::iter::empty()))
            .build();
        // Every step looks at the cells right around the feet.
        let margin = IVec3::new(1, self.tall.max(Ground::DEEPEST + 1), 1);
        let near = Vicinity {
            center: from,
            reach: Yard::REACH + margin,
        };
        // Hardly any land has a lake, and the palettes tell.
        let wet = near.layers().any(|pos| {
            let cells = chunks.0.get(&pos).map(|chunk| &chunk.cells);
            let mut palette =
                cells.into_iter().flat_map(|it| it.storage.palette());
            palette.any(|id| self.lake.contains(id))
        });
        // Where a step leads depends only on the cell beside, from wherever it comes.
        let mut tried = HashSet::new();
        let mut next = 0;
        let mut uneven = false;
        'walk: while let Some(&feet) = yard.floor.get(next) {
            next += 1;
            // Nests stand on the floor.
            self.note(feet, &mut yard);
            for side in [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z] {
                let at = BlockPos(feet.0 + side);
                if !tried.insert(at) {
                    continue;
                }
                self.note(at, &mut yard);
                yard.pond |= wet && !yard.pond && self.is_shore(at);
                let Some(next) = self.ground.next(at, self.tall, false) else {
                    yard.cut |= chunks.block(at).is_none();
                    yard.closed &= !yard.cut;
                    continue;
                };
                let away = (next.0 - from.0).abs();
                if away.cmpgt(Yard::REACH).any()
                    || yard.floor.len() >= Yard::LARGEST
                {
                    yard.closed = false;
                    yard.exit.get_or_insert(next);
                    if !self.whole {
                        break 'walk;
                    }
                } else {
                    // Even a single step can lack the headroom for the way back.
                    uneven |= next != at;
                    if yard.cells.insert(next) {
                        yard.floor.push(next);
                    }
                }
            }
        }
        if uneven {
            yard.home = Some(self.way_back(&yard, from));
        }
        let floor = yard.floor.iter().copied();
        if let Some(all) = Yard::bounds(floor, margin) {
            yard.seen = chunks.stamp(all.layers());
        }
        yard
    }

    /// Find the cells from which animals get back to where a walk began.
    fn way_back(&self, yard: &Yard, from: BlockPos) -> HashSet<BlockPos> {
        let mut home = HashSet::from([from]);
        let mut next = vec![from];
        while let Some(to) = next.pop() {
            let sides = [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z];
            for (side, y) in sides
                .into_iter()
                .flat_map(|side| (-1..=Ground::DEEPEST).map(move |y| (side, y)))
            {
                let at = BlockPos(to.0 + side + IVec3::Y * y);
                let step = BlockPos(to.0.with_y(at.0.y));
                if yard.cells.contains(&at)
                    && !home.contains(&at)
                    && self.ground.next(step, self.tall, false) == Some(to)
                {
                    home.insert(at);
                    next.push(at);
                }
            }
        }
        home
    }

    /// Remember a trough or a nest.
    fn note(&self, at: BlockPos, yard: &mut Yard) {
        let block = self.ground.chunks.block(at);
        if let Some(block) = block.filter(|&id| id != BlockId::AIR)
            && self.stables.at(block).next().is_some()
            && !yard.stores.contains(&(at, block))
        {
            yard.stores.push((at, block));
        }
    }

    /// Tell whether a step to this cell would lead into a lake or onto its ice. That is the
    /// same water in summer and in winter.
    fn is_shore(&self, at: BlockPos) -> bool {
        for down in 0..=Ground::DEEPEST + 1 {
            let at = BlockPos(at.0 - IVec3::Y * down);
            let block = self.ground.chunks.block(at);
            if block.is_some_and(|id| self.lake.contains(&id)) {
                return true;
            }
            if self.ground.tread(at) != Some(Tread::Open) {
                return false;
            }
        }
        false
    }
}

/// One of the animals that people keep, whose herd shares its ground with others.
struct Resident {
    pack: PackId,
    at: BlockPos,
    own: Neighbour,
}

/// All free animals in the care of people, by the column where each of them stands.
#[derive(Default)]
pub(super) struct Census {
    columns: HashMap<IVec2, Vec<Resident>>,
    /// In which columns the animals of a herd stand.
    herds: HashMap<PackId, HashSet<IVec2>>,
}

impl Census {
    /// Count the animals of a herd, unless they are dead or in a trap.
    fn add<'a>(
        &mut self,
        pack: PackId,
        def: &AnimalDef,
        animals: impl Iterator<Item = &'a Individual>,
    ) {
        for own in animals.filter(|own| own.plight == Plight::Free) {
            let joined = own.care.joined;
            let sire = (own.grown_at(def).max(joined), Sire::from(own));
            let (since, until) = own.illness();
            let neighbour = Neighbour::builder()
                .born(own.born.max(joined))
                .unborn(own.unborn())
                .sire((own.sex == Sex::Male).then_some(sire))
                .ill((since.max(joined), until));
            let at = Yard::cell(own.pos);
            let own = neighbour.build();
            let residents = self.columns.entry(at.column()).or_default();
            residents.push(Resident { pack, at, own });
            self.herds.entry(pack).or_default().insert(at.column());
        }
    }

    /// Forget the animals of a herd.
    fn remove(&mut self, pack: PackId) {
        for column in self.herds.remove(&pack).unwrap_or_default() {
            if let Some(residents) = self.columns.get_mut(&column) {
                residents.retain(|it| it.pack != pack);
            }
        }
    }

    /// List those who share a yard with one herd, as it sees them.
    fn around(&self, yard: &Yard, pack: PackId) -> Vec<Neighbour> {
        let columns: HashSet<_> =
            yard.floor.iter().map(|at| at.column()).collect();
        let near = columns.iter().filter_map(|at| self.columns.get(at));
        let others = near
            .flatten()
            .filter(|it| it.pack != pack && yard.cells.contains(&it.at));
        let seen = others.map(|it| Neighbour {
            // Nobody has young with another species.
            sire: it.own.sire.filter(|_| it.pack.species == pack.species),
            ..it.own
        });
        seen.collect()
    }
}

/// What the herds of one roll call work out only once for all of them.
#[derive(Default)]
pub(super) struct Roll {
    /// The land that somebody has surveyed. Yards with a way out are only good for this
    /// roll call, and all others until the terrain changes.
    yards: Vec<Arc<Yard>>,
    /// Empty unless the full hour of some herd has struck.
    census: Census,
    /// The troughs that have got their rain.
    rained: HashSet<BlockPos>,
    /// Animals that a trap caught while the herds were lent out.
    pub(super) caught: Vec<Stray>,
    /// Wild animals that somebody has fenced in.
    pub(super) fenced: Vec<Entity>,
}

impl Roll {
    /// Begin another roll call, and keep the yards that nobody has changed since the last.
    pub(super) fn begin(&mut self, chunks: &ChunkMap, census: Census) {
        self.yards
            .retain(|yard| yard.closed && yard.seen.is_current(chunks));
        self.census = census;
        self.rained.clear();
    }

    /// Find the largest yard that somebody has surveyed around some feet, and that whoever
    /// stands there can walk through as well. With a way out, another start sees other land.
    fn yard(&self, from: BlockPos, tall: i32) -> Option<Arc<Yard>> {
        let known = self.yards.iter();
        let here = known
            .filter(|it| {
                let same = it.floor.first() == Some(&from);
                it.tall == tall && (same || it.closed && it.is_home(from))
            })
            .max_by_key(|it| it.floor.len());
        here.map(Arc::clone)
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

impl Wildlife {
    /// Move an awake animal from its herd to the one that people keep in the column where it
    /// is now. Tell whether that worked, since the other herd can still be asleep.
    pub(super) fn rehome(
        &mut self,
        member: Entity,
        animal: &mut Animal,
        now: f64,
    ) -> bool {
        let at = BlockPos::from(animal.own.pos);
        let column = at.column();
        let new = PackId {
            column,
            species: animal.pack.species,
            wild: false,
        };
        if new == animal.pack {
            return true;
        }
        let packs = self.columns.get_mut(&column);
        let Some(packs) = packs.filter(|_| !self.sealed.contains(&column))
        else {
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
            packs.touch();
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

/// The animals of a herd by their places in it: those that look after themselves, and those
/// of each yard with a trough.
type Shares = (Vec<usize>, Vec<(Arc<Yard>, Vec<usize>)>);

impl Herds<'_, '_> {
    /// How long to wait for land that is not in memory before the next look.
    const RETRY: Duration = Duration::from_secs(10);
    /// Whoever is this near takes part in a birth.
    const WITNESS: f64 = 48.;

    /// Walk over the land around some feet, to its end or only up to the first way out.
    fn survey(&self, feet: BlockPos, tall: i32, whole: bool) -> Yard {
        let lake = &self.environment.simulation.model.blocks;
        let explorer = Explorer::builder()
            .ground(self.ground())
            .stables(&self.registry.0.stables)
            .lake([lake.water, lake.ice])
            .tall(tall)
            .whole(whole);
        explorer.build().walk(feet)
    }

    /// Survey all the land around some feet, unless somebody has done that already.
    pub(super) fn yard(&mut self, feet: DVec3, def: &AnimalDef) -> Arc<Yard> {
        let (from, tall) = (Yard::cell(feet), Yard::headroom(def));
        self.roll.yard(from, tall).unwrap_or_else(|| {
            let yard = Arc::new(self.survey(from, tall, true));
            self.roll.yards.push(Arc::clone(&yard));
            yard
        })
    }

    /// Find the troughs for food that any of some animals could reach.
    fn mangers(&self, animals: &[(usize, DVec3)]) -> Vec<BlockPos> {
        let cells = animals.iter().map(|&(_, feet)| Yard::cell(feet));
        let Some(near) = Yard::bounds(cells, Yard::TROUGHS) else {
            return Vec::new();
        };
        let stables = &self.registry.0.stables;
        let chunks = self.world.chunks();
        let found =
            chunks.find(near.center, near.reach, |id| stables.is_manger(id));
        found.into_iter().map(|(at, _)| at).collect()
    }

    /// Tell whether there can be a trough for food that somebody at this cell gets to.
    fn is_near(at: BlockPos, mangers: &[BlockPos]) -> bool {
        let mut away = mangers.iter().map(|it| (it.0 - at.0).abs());
        away.any(|away| away.cmple(Yard::TROUGHS).all())
    }

    /// Describe a yard in plain numbers, with room for so much more dung before it is foul.
    /// The stores are those of the yard, without the ones that hold nothing useful. Nobody
    /// asks for a roof unless it is cold.
    fn pen(
        &self,
        yard: &Yard,
        (soiled, clean): (&HashSet<BlockPos>, usize),
        others: Vec<Neighbour>,
        cold: bool,
    ) -> (Pen, Vec<(BlockPos, BlockId)>) {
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
            let Some(mut store) = stables.stock(block) else {
                continue;
            };
            // The rain of these hours falls once, however many herds drink of it.
            store.open &= !self.roll.rained.contains(&at)
                && !blocks.is_sheltered(at, layer);
            stores.push(store);
            places.push((at, block));
        }
        // Looking for a roof goes up to the sky, for each of the cells.
        let roof = if cold {
            yard.count(Pen::CROWDED, |at| blocks.is_sheltered(at, layer))
        } else {
            0
        };
        // More than that is no use to the largest herd.
        let meadow = Pen::CROWDED * Pen::PASTURE_EACH;
        let pasture = yard.count(meadow, |at| {
            self.earth(at).is_some_and(BlockDef::is_pasture)
        });
        // Nobody expects a clean corner where there is hardly room for one animal, and what
        // finds no free ground makes none foul either.
        let free = |at| chunks.can_soil(at, content) && !soiled.contains(&at);
        let clean = Some(clean).filter(|&clean| {
            yard.floor.len() >= Yard::CLEAN && yard.count(clean, free) == clean
        });
        let pen = Pen::builder()
            .stores(stores)
            .kept(true)
            .pond(yard.pond)
            .roof(roof)
            .pasture(pasture)
            .floor(yard.floor.len())
            .clean(clean)
            .others(others)
            .build();
        (pen, places)
    }

    /// List all free animals in the care of people in some columns, whether they are awake
    /// or not.
    pub(super) fn census<'a>(
        &self,
        columns: impl Iterator<Item = (IVec2, &'a Packs)>,
    ) -> Census {
        let mut census = Census::default();
        for (column, packs) in columns {
            for pack in packs.list.iter().filter(|it| !it.herd.is_wild()) {
                let def = pack.herd.def(&self.registry.0);
                let all = pack.everyone(self.animals.as_readonly());
                census.add(pack.id(column), def, all);
            }
        }
        census
    }

    /// Look up the weather that some hours ended with. Nobody can without the climate.
    fn spell(&self, home: BlockPos, now: f64, hours: f64) -> Option<Spell> {
        let time = GameTime { total_hours: now };
        let north = Latitude::at(home.0.z).northern;
        let winter = time.season(&self.clock.calendar(), north);
        let year = Wildlife::local_year(&self.clock, home, time);
        let weather = self.weather.at(home, time)?;
        let spell = Spell::builder()
            .now(now)
            .hours(hours)
            .winter(winter == Season::Winter)
            .temperature(weather.temperature)
            .rain(weather.is_rain())
            .season(Individual::season_weight(year));
        Some(spell.build())
    }

    /// Cut the hours that a herd has missed into steps, each with its weather. All of its
    /// animals have the one of their home.
    fn spells(&self, pack: &Pack, now: f64) -> Option<Vec<Spell>> {
        // Nobody can tell what happened more than a year ago.
        let year = self.clock.calendar().hours_per_year();
        let mut hour = pack.kept.max(now - year);
        let mut spells = Vec::new();
        while hour < now {
            // A step ends where somebody came to see the rest.
            let end = if hour < pack.woke {
                pack.woke.min(now)
            } else {
                now
            };
            let hours = (end - hour).min(Spell::LONGEST);
            hour += hours;
            spells.push(self.spell(pack.herd.home, hour, hours)?);
        }
        Some(spells)
    }

    /// Let the full hours since the last look pass for a herd that people keep, wherever each
    /// of its animals lives. Those of one yard share everything there.
    ///
    /// All herds do this when the hour strikes, so that those of one yard do it together.
    pub(super) fn keep(&mut self, column: IVec2, pack: &mut Pack) {
        let now = self.clock.time().total_hours.floor();
        let content = Arc::clone(&self.registry.0);
        let def = pack.herd.def(&content);
        if !pack.is_due(now, self.clock.elapsed) || def.husbandry.is_none() {
            return;
        }
        let animals = self.animals.as_readonly();
        let mut all: Vec<_> = pack.everyone(animals).copied().collect();
        let known = self
            .share_out(&all, def)
            .and_then(|shares| Some((shares, self.spells(pack, now)?)));
        let Some(((loose, yards), spells)) = known else {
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
        for i in loose {
            if let Some(own) = all.get_mut(i) {
                spells.iter().for_each(|spell| own.roam(def, spell));
            }
        }
        let id = pack.id(column);
        for (yard, group) in yards {
            let mut herd: Vec<_> =
                group.iter().filter_map(|&i| all.get(i).copied()).collect();
            let young =
                self.pass(&yard, &mut herd, (id, def), &spells, pack.woke);
            for (&i, own) in group.iter().zip(herd) {
                if let Some(old) = all.get_mut(i) {
                    *old = own;
                }
            }
            // They are numbers until the next roll call finds a place for them.
            all.extend(young);
        }
        // The herds that come after this one share the land with whoever is there now.
        self.roll.census.remove(id);
        self.roll.census.add(id, def, all.iter());
        let mut all = all.into_iter();
        for &member in &pack.members {
            if let Ok(mut animal) = self.animals.get_mut(member)
                && let Some(own) = all.next()
            {
                animal.own = own;
            }
        }
        pack.herd.animals = all.collect();
    }

    /// Let some hours pass for the animals of one herd in a yard with a trough, and return
    /// their young.
    fn pass(
        &mut self,
        yard: &Yard,
        herd: &mut Vec<Individual>,
        (id, def): (PackId, &AnimalDef),
        spells: &[Spell],
        woke: f64,
    ) -> Vec<Individual> {
        let heads = herd.len();
        let mut soiled = self.soiled(yard);
        let clean = self.clean(yard, &soiled);
        let others = self.roll.census.around(yard, id);
        let cold = spells.iter().any(Spell::is_cold);
        let (mut pen, places) = self.pen(yard, (&soiled, clean), others, cold);
        let before: Vec<_> = pen.stores.iter().map(|it| it.level).collect();
        let mut outcome = Outcome::default();
        for spell in spells {
            let mut step = pen.pass(herd, def, spell, &mut self.wildlife.rng);
            // Nobody finds an egg any more that has lain in the open for days.
            if spell.now <= woke {
                step.loose.clear();
            }
            outcome += step;
        }
        for ((&(at, from), store), before) in
            places.iter().zip(&pen.stores).zip(before)
        {
            self.roll.rained.insert(at);
            let by = store.level as i8 - before as i8;
            let stables = &self.registry.0.stables;
            let to = stables.shifted(from, store.kind, by);
            if let Some(to) = to.filter(|_| by != 0) {
                self.wildlife.chores.push(Chore::Shift { at, from, to });
            }
        }
        let young = herd.split_off(heads);
        self.soil(yard, &mut soiled, clean.min(outcome.dung as usize));
        self.drop_eggs(&outcome.loose, def);
        let lineage = young.iter().map(|own| own.generation).max();
        if let Some(lineage) = lineage {
            tracing::debug!("{} young {} were born", outcome.born, def.code);
            self.praise(yard, lineage);
        }
        young
    }

    /// Survey the yards in which the free animals of a herd live, and tell who is in which.
    /// Those without a trough come first, because where they walk makes no difference to
    /// them. Returns nothing while a part of that land is not in memory.
    fn share_out(
        &mut self,
        all: &[Individual],
        def: &AnimalDef,
    ) -> Option<Shares> {
        let content = Arc::clone(&self.registry.0);
        let free = all.iter().enumerate();
        let free = free.filter(|(_, own)| own.plight == Plight::Free);
        let free: Vec<_> = free.map(|(i, own)| (i, own.pos)).collect();
        let mangers = self.mangers(&free);
        let chunks = &self.world.chunks().0;
        let (mut rest, far): (Vec<_>, Vec<_>) =
            free.into_iter().partition(|&(_, feet)| {
                let center = Yard::cell(feet);
                let reach = Yard::TROUGHS;
                let near = Vicinity { center, reach };
                Self::is_near(center, &mangers)
                    || !near.layers().all(|pos| chunks.contains_key(&pos))
            });
        let mut loose: Vec<_> = far.into_iter().map(|(i, _)| i).collect();
        let mut yards = Vec::new();
        while let Some(&(first, feet)) = rest.first() {
            let yard = self.yard(feet, def);
            if yard.cut {
                return None;
            }
            let (group, others): (Vec<_>, Vec<_>) =
                rest.into_iter().partition(|&(i, pos)| {
                    i == first || yard.is_home(Yard::cell(pos))
                });
            rest = others;
            let group = group.into_iter().map(|(i, _)| i);
            if yard.has_trough(&content.stables) {
                yards.push((yard, group.collect()));
            } else {
                loose.extend(group);
            }
        }
        Some((loose, yards))
    }

    /// Find where other herds of this roll call leave something behind in a yard.
    fn soiled(&self, yard: &Yard) -> HashSet<BlockPos> {
        let chores = self.wildlife.chores.iter();
        let places = chores.filter_map(|chore| match *chore {
            Chore::Soil(at) if yard.cells.contains(&at) => Some(at),
            _ => None,
        });
        places.collect()
    }

    /// Count how much more dung fits on the ground of a yard before that is foul, beside what
    /// others leave there in this roll call.
    fn clean(&self, yard: &Yard, soiled: &HashSet<BlockPos>) -> usize {
        let dung = self.registry.0.stables.dung();
        let lies = |at: BlockPos| {
            dung.is_some() && self.world.chunks().block(at) == dung
        };
        let most = yard.floor.len() / Yard::CLEAN;
        most.saturating_sub(yard.count(most, lies))
            .saturating_sub(soiled.len())
    }

    /// Spread so many pieces of dung over a yard, as far as there is free ground.
    fn soil(
        &mut self,
        yard: &Yard,
        soiled: &mut HashSet<BlockPos>,
        dung: usize,
    ) {
        let content = Arc::clone(&self.registry.0);
        for _ in 0..dung {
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
    }

    /// Leave the eggs lying around that found no nest.
    fn drop_eggs(&mut self, eggs: &[DVec3], def: &AnimalDef) {
        let laying = def.husbandry.as_ref().and_then(|it| it.laying);
        let Some(laying) = laying else {
            return;
        };
        for &at in eggs {
            if let Some(egg) =
                ItemStack::fresh(laying.item, 1, &self.registry.0)
            {
                let drop = DropSpawn::builder()
                    .pos(at + DVec3::Y * 0.2)
                    .stack(egg)
                    .velocity(Vec3::ZERO);
                self.drops.write(drop.build());
            }
        }
    }

    /// Praise whoever is near a birth of this generation.
    fn praise(&mut self, yard: &Yard, lineage: u16) {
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
            if lineage >= Individual::LINEAGE {
                let feat = Feat::Lineage;
                self.deeds.write(Did { player, feat });
            }
        }
    }

    /// Take over the wild animals that somebody has fenced in together with a trough.
    /// Returns those that belong to people from now on.
    ///
    /// Animals on the same land share one answer, and nobody goes on looking once there is a
    /// way out.
    pub(super) fn fenced_in(&mut self, pack: &Pack) -> Vec<Entity> {
        let content = Arc::clone(&self.registry.0);
        let def = pack.herd.def(&content);
        let mut kept = Vec::new();
        if !pack.herd.is_wild() || def.husbandry.is_none() {
            return kept;
        }
        let members = pack.members.iter().enumerate();
        let mut rest: Vec<_> = members
            .filter_map(|(i, &member)| {
                let animal = self.animals.get(member).ok()?;
                animal.is_free().then_some((i, animal.own.pos))
            })
            .collect();
        let mangers = self.mangers(&rest);
        rest.retain(|&(_, feet)| Self::is_near(Yard::cell(feet), &mangers));
        let tall = Yard::headroom(def);
        while !rest.is_empty() {
            // From the middle of the herd, the ends of a large pen are the least far away.
            let sum: DVec3 = rest.iter().map(|&(_, feet)| feet).sum();
            let middle = sum / rest.len() as f64;
            let away = |feet: DVec3| feet.distance_squared(middle);
            let first = rest
                .iter()
                .copied()
                .min_by(|(_, a), (_, b)| away(*a).total_cmp(&away(*b)));
            let Some((first, feet)) = first else {
                break;
            };
            let from = Yard::cell(feet);
            let yard = self.roll.yard(from, tall).unwrap_or_else(|| {
                let yard = Arc::new(self.survey(from, tall, false));
                if yard.closed {
                    self.roll.yards.push(Arc::clone(&yard));
                }
                yard
            });
            let fenced = yard.closed && yard.has_trough(&content.stables);
            rest.retain(|&(i, feet)| {
                // Whoever has got into a pit does not get out the way that others see, and what
                // is out of reach for one can be the last corner of the pen for another.
                let same = i == first || yard.answers(Yard::cell(feet));
                if same && fenced {
                    kept.extend(pack.members.get(i));
                }
                !same
            });
        }
        kept
    }
}
