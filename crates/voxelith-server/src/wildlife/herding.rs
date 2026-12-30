//! Wake the herds around the players, send the others to sleep, and let time pass for both.
use std::{sync::Arc, time::Duration};

use bevy::{
    ecs::system::SystemParam, math::DVec3, platform::collections::HashMap,
    prelude::*,
};
use bevy_replicon::prelude::*;
use voxelith_climate::{Latitude, Season};
use voxelith_core::{
    AnimalDef, BlockDef, BlockPos, Call, ColumnPos, GameMode, Individual,
    Night, Plight, Spell,
};
use voxelith_protocol::{
    AnimalCare, AnimalLook, AnimalPose, AnimalTraits, LedBy, PlayerName,
    PlayerPose,
};

use super::{
    Animal, Body, Chore, Chores, Hunter, Land, Mood, Pack, PackId, Packs,
    Stray, Voices, Wildlife, body::Ground, pens::Roll,
};
use crate::{
    ColumnLoader, DropSpawn, PlayerInventory, PlayerVitals, WorldClock,
    WorldRules, WorldSave,
    deeds::Did,
    environment::Environment,
    fire::Fires,
    movement::Gait,
    views::Locale,
    weather::Weather,
    world::{Registry, Terrain},
};

/// Everything that decides who is awake.
#[derive(SystemParam)]
pub(crate) struct Herds<'w, 's> {
    commands: Commands<'w, 's>,
    pub(super) wildlife: ResMut<'w, Wildlife>,
    pub(super) animals: Query<'w, 's, &'static mut Animal>,
    looks: Query<
        'w,
        's,
        (
            &'static mut AnimalLook,
            Option<&'static mut AnimalCare>,
            Option<&'static LedBy>,
        ),
    >,
    names: Query<'w, 's, &'static PlayerName>,
    pub(super) world: Terrain<'w>,
    loader: Res<'w, ColumnLoader>,
    save: Res<'w, WorldSave>,
    pub(super) environment: Res<'w, Environment>,
    pub(super) weather: Weather<'w>,
    pub(super) clock: Res<'w, WorldClock>,
    fires: Res<'w, Fires>,
    voices: Voices<'w, 's>,
    pub(super) drops: MessageWriter<'w, DropSpawn>,
    pub(super) deeds: MessageWriter<'w, Did>,
    /// What the herds of one roll call share, and the yards from one to the next.
    pub(super) roll: Local<'s, Roll>,
}

/// The players as [`Herds::watch`] measures them.
type Watched<'a> = (
    Entity,
    &'a PlayerPose,
    &'a PlayerInventory,
    &'a PlayerVitals,
    &'a Gait,
);

impl Hunter {
    const STILL: f32 = 0.6;
    const SNEAKS: f32 = AnimalDef::SNEAKS;
    const WALKS: f32 = 1.;
    const RUNS: f32 = 1.6;

    /// Tell whether wild or caught animals are afraid of this one. Those that were caught
    /// once stay calm around whoever holds a rope, so that bringing in the next one does not
    /// chase them out through the open gate.
    pub(super) fn scares(&self, wild: bool) -> bool {
        self.minded && (wild || !self.rope)
    }

    /// Tell how much somebody who moves like this stands out.
    fn bearing(gait: &Gait) -> f32 {
        if gait.is_low() {
            Self::SNEAKS
        } else if gait.is_running() {
            Self::RUNS
        } else if gait.is_moving() {
            Self::WALKS
        } else {
            Self::STILL
        }
    }
}

impl Herds<'_, '_> {
    /// Herds this many columns away from a player wake up, and others fall asleep.
    const WAKE: u32 = 5;
    pub(super) const SLEEP: u32 = Locale::REACH;
    /// So many animals are awake at most, whatever the number of the players.
    const CROWD: usize = 256;
    /// Whoever comes back after so many hours finds newcomers even at night.
    const HALF_A_DAY: f64 = 10.;
    /// Herds are counted once per second.
    const ROLL_CALL: Duration = Duration::from_secs(1);
    /// How far around its home a herd spreads, in blocks.
    const SPREAD: i32 = 12;
    /// Nobody sees an animal appear, and no fire attracts one.
    const HIDDEN: f64 = 24.;
    const FIRELESS: f64 = 16.;
    /// After this many hours alone an animal is back at its home.
    const HOMESICK: f64 = 1.;
    /// The chance that one baited trap catches something in an hour that nobody sees.
    const LUCK: f64 = 0.04;
    /// How far around its home a herd finds traps while nobody sees it.
    const PROWL: IVec3 = IVec3::new(24, 8, 24);
    /// The seconds between two howls of a pack.
    const HOWLS: std::ops::Range<u64> = 40..120;

    /// Look at the players once for all animals.
    pub(crate) fn watch(
        mut wildlife: ResMut<'_, Wildlife>,
        (clock, rules, registry): (
            Res<'_, WorldClock>,
            Res<'_, WorldRules>,
            Res<'_, Registry>,
        ),
        players: Query<'_, '_, Watched<'_>>,
    ) {
        let begin = rules.calendar.new_world_in(rules.start_season);
        let hour = clock.time().total_hours;
        wildlife.truce = hour < begin.total_hours + 24.;
        wildlife.hunters.clear();
        wildlife.hunters.extend(players.iter().map(
            |(who, pose, inventory, state, gait)| {
                let rope = inventory.inventory.holds_rope(&registry.0.items);
                Hunter::builder()
                    .rope(rope && state.vitals.dead.is_none())
                    .who(who)
                    .at(pose.position)
                    .bearing(Hunter::bearing(gait))
                    .minded(
                        state.vitals.dead.is_none()
                            && inventory.mode == GameMode::Survival,
                    )
                    .build()
            },
        ));
    }

    /// Call the roll of all herds once per second, and at once when an animal was put down.
    pub(crate) fn follow(
        mut herds: Herds<'_, '_>,
        mut last: Local<'_, Duration>,
    ) {
        let now = herds.clock.elapsed;
        let arrived = std::mem::take(&mut herds.wildlife.arrived);
        let due = now.saturating_sub(*last) >= Self::ROLL_CALL;
        if due {
            *last = now;
        }
        if due || arrived {
            herds.call_roll();
        }
    }

    /// Wake up the herds near the players, let the others sleep, and tend those awake.
    fn call_roll(&mut self) {
        // The packs are lent out, so that everything else stays within reach.
        let mut columns = std::mem::take(&mut self.wildlife.columns);
        let turns = self.line_up(&mut columns);
        // Strays and carcasses count like everybody else.
        let packs = columns.values().flat_map(|packs| &packs.list);
        let mut crowd: usize = packs.map(|pack| pack.members.len()).sum();
        for (_, away, column) in turns {
            let Some(packs) = columns.get_mut(&ColumnPos(IVec2::from(column)))
            else {
                continue;
            };
            let mut news = false;
            for pack in &mut packs.list {
                crowd -= pack.members.len();
                // Falling asleep is news for the disk, and so is waking up. The herd can be
                // gone from here before it sleeps.
                news |= pack.awake;
                let budget = Self::CROWD.saturating_sub(crowd);
                news |= self.visit(
                    ColumnPos(IVec2::from(column)),
                    pack,
                    away,
                    budget,
                );
                news |= pack.awake;
                crowd += pack.members.len();
            }
            if news {
                packs.touch();
            }
            // Nothing is left of a herd without a place of its own.
            packs.list.retain(|pack| {
                pack.herd.is_wild()
                    || !pack.members.is_empty()
                    || !pack.herd.animals.is_empty()
            });
        }
        self.wildlife.columns = columns;
        self.hand_over();
    }

    /// Put all columns with herds in the order of their turns: first those with somebody ill,
    /// because whoever shares a pen with them has to know when they got well, and then the
    /// nearest. Without any player all of them are far away.
    fn line_up(
        &mut self,
        columns: &mut HashMap<ColumnPos, Packs>,
    ) -> Vec<(bool, u32, [i32; 2])> {
        let now = self.clock.time().total_hours;
        let animals = self.animals.as_readonly();
        let mut turns = Vec::new();
        let mut any_due = false;
        for (&column, packs) in &mut *columns {
            if packs.list.is_empty() {
                continue;
            }
            let hunters = self.wildlife.hunters.iter().map(|it| {
                let at = BlockPos::from(it.at);
                at.column().chebyshev_distance(column)
            });
            let away = hunters.min().unwrap_or(u32::MAX);
            let is_due = |pack: &Pack| {
                pack.is_due(now, self.clock.elapsed)
                    && (pack.awake || away <= Self::WAKE)
            };
            let is_ill = |pack: &Pack| {
                is_due(pack) && pack.everyone(animals).any(Individual::is_ill)
            };
            let ill = packs.list.iter().any(is_ill);
            if ill {
                packs.list.sort_by_cached_key(|pack| !is_ill(pack));
            }
            any_due |= packs.list.iter().any(is_due);
            turns.push((!ill, away, column.to_array()));
        }
        turns.sort_unstable();
        // Nobody else counts his neighbours. Those can belong to a herd that lives far away,
        // so none of them is left out.
        let all = turns
            .iter()
            .filter(|_| any_due)
            .map(|&(.., column)| ColumnPos(IVec2::from(column)));
        let all =
            all.filter_map(|column| Some((column, columns.get(&column)?)));
        let census = self.census(all);
        self.roll.begin(self.world.chunks(), census);
        turns
    }

    /// Give a herd its turn: it falls asleep, wakes up, or lives on beside the players. Tell
    /// whether the disk has to hear of it even if it sleeps before and after.
    fn visit(
        &mut self,
        column: ColumnPos,
        pack: &mut Pack,
        away: u32,
        budget: usize,
    ) -> bool {
        let now = self.clock.time().total_hours;
        let def = pack.herd.def(self.world.content());
        let season = Wildlife::season(&self.clock, pack.herd.home);
        let chores = &mut self.wildlife.chores;
        let news = pack.let_out(def, now, season, chores);
        if pack.awake && away > Self::SLEEP {
            pack.stow(self.animals.as_readonly(), &mut self.commands);
        } else if pack.awake {
            if pack.herd.is_wild() && now - pack.kept >= Spell::SHORTEST {
                pack.kept = now;
                let fenced = self.fenced_in(pack);
                self.roll.fenced.extend(fenced);
            }
            self.keep(column, pack);
            self.tend(column, pack, budget);
        } else if away <= Self::WAKE
            && self.world.resident(pack.herd.home.0.as_dvec3())
            // Only the land around tells what traps it has met meanwhile.
            && !self.loader.is_loading_around(column)
        {
            let heads = pack.heads(now);
            // A herd wakes up as a whole, or one that is too large in parts.
            if heads <= budget || heads > Self::CROWD && budget > 0 {
                self.wake(column, pack, budget);
            }
        }
        self.howl(pack);
        news
    }

    /// Give the animals of this roll call that have changed hands to their new herds: those
    /// behind a fence, and those in a trap.
    fn hand_over(&mut self) {
        let now = self.clock.time().total_hours;
        for member in std::mem::take(&mut self.roll.fenced) {
            if let Ok(mut animal) = self.animals.get_mut(member) {
                self.wildlife.rehome(member, &mut animal, now);
            }
        }
        for stray in std::mem::take(&mut self.roll.caught) {
            let land = Land {
                content: self.world.content(),
                clock: &self.clock,
            };
            self.wildlife.lock_up(stray, land);
        }
    }

    /// Look at the terrain with the feet of an animal.
    pub(super) fn ground(&self) -> Ground<'_> {
        Ground {
            chunks: self.world.chunks(),
            treads: &self.wildlife.treads,
        }
    }

    /// Name the ground below some feet. Seasonal snow only covers it.
    pub(super) fn earth(&self, feet: BlockPos) -> Option<&BlockDef> {
        let season = &self.environment.simulation.model.blocks;
        let mut below = (1..).map(|down| BlockPos(feet.0 - IVec3::Y * down));
        let ground = below.find_map(|at| {
            let block = self.world.chunks().block(at);
            let covered = block.is_some_and(|id| season.is_snow_layer(id));
            (!covered).then_some(block)
        })?;
        self.world.content().blocks.def(ground?)
    }

    /// Tell whether most of the land around a home feeds nobody, like a desert. Some places
    /// all over it stand for the rest, whatever grows or stands on them.
    fn is_barren(&self, home: BlockPos) -> bool {
        const STEP: usize = 6;
        let content = self.world.content();
        let chunks = self.world.chunks();
        let season = &self.environment.simulation.model.blocks;
        let (mut lean, mut rich) = (0, 0);
        let steps = || (-Self::SPREAD..=Self::SPREAD).step_by(STEP);
        for (dx, dz) in steps().flat_map(|dx| steps().map(move |dz| (dx, dz))) {
            let column = (-8..=8).rev().map(|dy| {
                let at = BlockPos(home.0 + IVec3::new(dx, dy, dz));
                chunks
                    .block(at)
                    .and_then(|id| content.blocks.def(id))
                    .map(|def| (at, def))
            });
            let mut fed = false;
            let mut land = true;
            for cell in column {
                let Some((at, def)) = cell else {
                    land = false;
                    break;
                };
                // Nobody eats in the water, and nobody expects to.
                if def.fluid || chunks.block(at) == Some(season.ice) {
                    land = false;
                    break;
                }
                if def.is_wild_ground() {
                    fed = def.is_pasture();
                    break;
                }
            }
            rich += u32::from(land && fed);
            lean += u32::from(land && !fed);
        }
        lean > rich
    }

    /// Tell how fat the animals of a herd are at this time of the year. Those that eat what
    /// grows never get fat where hardly anything does.
    fn season(&self, pack: &mut Pack, def: &AnimalDef) -> f32 {
        let home = pack.herd.home;
        let season = Wildlife::season(&self.clock, home);
        if !pack.herd.is_wild() || def.carnivore {
            return season;
        }
        let hour = self.clock.time().total_hours.floor();
        let known = pack.barren.filter(|&(seen, _)| seen >= hour);
        let (_, barren) = *pack
            .barren
            .insert(known.unwrap_or_else(|| (hour, self.is_barren(home))));
        if barren {
            Individual::HUNGRY_WEIGHT
        } else {
            season
        }
    }

    /// Find a place for an animal near its home that nobody has in sight.
    fn place(&mut self, home: BlockPos) -> Option<DVec3> {
        const TRIES: usize = 6;
        /// Most of the land around a home in a cave is rock.
        const DEEP_TRIES: usize = 30;
        // Planning a cave takes longer than a tick, so only its columns in use tell about it.
        // Nobody finds a place around a home whose own column is not there.
        let native = |at: BlockPos| self.loader.native(at.column());
        let deep = native(home)?.is_cave(BlockPos(home.0 + IVec3::Y));
        let tries = if deep { DEEP_TRIES } else { TRIES };
        (0..tries).find_map(|_| {
            let mut draw =
                || self.wildlife.rng.i32(-Self::SPREAD..=Self::SPREAD);
            let (dx, dz) = (draw(), draw());
            let (x, z) = (home.0.x + dx, home.0.z + dz);
            let feet = self.ground().landing(x, z, home.0.y + 1)?;
            let at = feet.0.as_dvec3() + DVec3::new(0.5, 0., 0.5);
            // Nobody grazes on a roof or on a field, or lives in a cellar. Those are the work
            // of players. The floor of a cave is where it has always been, and of rock.
            let blocks = &self.world.content().blocks;
            let layer = |chunk| Some(&self.world.chunks().0.get(&chunk)?.cells);
            let suits = if deep {
                let floor = BlockPos(feet.0 - IVec3::Y);
                let cave = self.loader.native(feet.column())?;
                let rock = self.world.chunks().block(floor);
                cave.is_cave(feet)
                    && !cave.is_cave(floor)
                    && rock.is_some_and(|it| self.save.generator.is_rock(it))
            } else {
                self.earth(feet)?.is_wild_ground()
                    && !blocks.is_sheltered(feet, layer)
            };
            let seen = self
                .wildlife
                .hunters
                .iter()
                .any(|it| it.at.distance(at) < Self::HIDDEN);
            (suits && !seen && !self.fires.is_near(at, Self::FIRELESS))
                .then_some(at)
        })
    }

    /// Let the baited traps around a herd fall shut in the hours that nobody has seen, and
    /// tell how many animals they took.
    ///
    /// The herd has a single chance for every hour, however many traps there are, and each trap
    /// catches one animal at most. Whoever is fenced in only gets into those that it can walk
    /// to.
    fn try_luck(&mut self, pack: &mut Pack, def: &AnimalDef) -> usize {
        if !def.eats_bait {
            return 0;
        }
        let content = Arc::clone(self.world.shared());
        let traps = &content.traps;
        let now = self.clock.time().total_hours;
        let chunks = self.world.chunks();
        let mut baits = chunks.find(pack.herd.home, Self::PROWL, |id| {
            traps.of(id).is_some_and(|trap| trap.baited == id)
        });
        baits.retain(|&(at, _)| {
            !self.wildlife.chores.contains(&Chore::Shut(at))
                && !self.wildlife.sealed.contains(&at.column())
        });
        if baits.is_empty() {
            return 0;
        }
        let all = pack.herd.animals.iter().enumerate();
        let mut free: Vec<_> = all
            .filter(|(_, own)| {
                own.plight == Plight::Free && now - own.hour > Self::HOMESICK
            })
            .map(|(place, own)| (place, own.hour, own.pos))
            .collect();
        // Whoever has been at large for longest has met the most traps.
        free.sort_by(|(_, a, _), (_, b, _)| a.total_cmp(b));
        let mut last = f64::NEG_INFINITY;
        let mut caught = Vec::new();
        for (place, since, feet) in free {
            if baits.is_empty() {
                break;
            }
            let yard = self.yard(feet, def);
            let open = |&(at, _): &_| yard.is_open_to(at);
            let Some(bait) = baits.iter().position(open) else {
                continue;
            };
            let hours = self.wildlife.rng.first_hour(Self::LUCK);
            last = since.max(last) + hours;
            if last > now {
                break;
            }
            let (at, block) = baits.swap_remove(bait);
            if let Some(trap) = traps.of(block) {
                caught.push((place, at, trap.hours));
            }
        }
        let count = caught.len();
        // From the end, so that the other places stay the same.
        caught.sort_unstable_by_key(|&(place, ..)| std::cmp::Reverse(place));
        for (place, at, hours) in caught {
            let mut own = pack.herd.animals.swap_remove(place);
            // Nobody knows when it happened, but it is still in there.
            let left = hours * (1. - 0.5 * self.wildlife.rng.f64());
            own.get_caught(at, now + left);
            tracing::debug!("a {} was caught at {at:?}", def.code);
            self.wildlife.chores.push(Chore::Shut(at));
            self.roll.caught.push(Stray {
                species: pack.herd.species,
                own,
                from: None,
            });
        }
        count
    }

    /// Catch up with everything since anybody was here, and turn the animals into entities.
    fn wake(&mut self, column: ColumnPos, pack: &mut Pack, budget: usize) {
        let content = Arc::clone(self.world.shared());
        let def = pack.herd.def(&content);
        let season = self.season(pack, def);
        let now = self.clock.time().total_hours;
        let alone = (now - pack.herd.hour).max(0.);
        // A herd that nobody has ever met is complete at any hour.
        let untouched = pack.herd.animals.is_empty()
            && pack.herd.stock >= f64::from(pack.herd.room);
        // Everybody has been alone for another time, which is over after this.
        let caught = self.try_luck(pack, def);
        pack.woke = now.floor();
        self.keep(column, pack);
        pack.herd.pass(def, now, season);
        for _ in 0..caught {
            pack.herd.lose_one();
        }
        if untouched
            || alone >= Self::HALF_A_DAY
            || !Night::contains(self.clock.time().hour())
        {
            // As many settle as the land has room for, all of them asleep.
            let living = pack.herd.animals.iter().filter(|it| it.is_alive());
            for _ in 0..pack.herd.newcomers(living.count()) {
                let new = self.newcomer(pack.herd.home, def, season);
                pack.herd.animals.extend(new);
            }
        }
        // Whoever was put down somewhere stays there.
        if alone > Self::HOMESICK && pack.herd.is_wild() {
            for i in 0..pack.herd.animals.len() {
                let place = self.place(pack.herd.home);
                if let (Some(own), Some(at)) =
                    (pack.herd.animals.get_mut(i), place)
                    && matches!(own.plight, Plight::Free)
                {
                    own.pos = at;
                }
            }
        }
        pack.awake = true;
        // Somebody can be standing right beside it when it comes into sight.
        pack.dormant = self.is_dormant(pack.herd.home, def);
        pack.weak = pack
            .herd
            .animals
            .iter()
            .any(|own| Animal::is_hurt(own, def));
        self.fill(column, pack, def, budget);
        tracing::debug!(
            "{} {} woke up around {:?} after {alone:.1} hours",
            pack.members.len(),
            def.code,
            pack.herd.home
        );
    }

    /// Turn as many of the waiting animals of a herd into entities as there is budget for.
    fn fill(
        &mut self,
        column: ColumnPos,
        pack: &mut Pack,
        def: &AnimalDef,
        budget: usize,
    ) {
        let id = pack.id(column);
        while pack.members.len() < budget
            && let Some(own) = pack.herd.animals.pop()
        {
            pack.members.push(self.spawn(id, own, def));
        }
    }

    /// Draw a wild animal that has found its way to this land, if it finds a place there.
    fn newcomer(
        &mut self,
        home: BlockPos,
        def: &AnimalDef,
        season: f32,
    ) -> Option<Individual> {
        let at = self.place(home)?;
        let now = self.clock.time().total_hours;
        let rng = &mut self.wildlife.rng;
        Some(Individual::wild(def, at, now, season, rng))
    }

    /// Turn one animal into an entity.
    fn spawn(
        &mut self,
        pack: PackId,
        own: Individual,
        def: &AnimalDef,
    ) -> Entity {
        let hour = self.clock.time().total_hours;
        let look = AnimalLook::new(def, &own, hour);
        let animal = Animal::builder()
            .own(own)
            .body(Body::builder().face(own.yaw).build())
            .pack(pack)
            .grown(look.grown)
            .act(own.plight.into())
            // It can have bitten somebody right before it fell asleep or left the memory.
            .bite_ready(
                self.clock.elapsed
                    + def.predator.map_or(Duration::ZERO, |it| it.pause()),
            )
            // Not all of them think in the same tick.
            .idle_ticks(self.wildlife.rng.u32(0..20))
            .build();
        let bundle = (
            Replicated,
            look,
            AnimalTraits::from(&own),
            AnimalPose {
                position: own.pos,
                yaw: own.yaw,
            },
            animal.act,
            Locale::of(own.pos),
        );
        let care = animal.care(def, hour);
        let mut entity = self.commands.spawn((bundle, animal));
        if let Some(care) = care {
            entity.insert(care);
        }
        entity.id()
    }

    /// Tell whether animals of this kind sleep at this time of the year.
    fn is_dormant(&self, home: BlockPos, def: &AnimalDef) -> bool {
        let north = Latitude::at(home.0.z).hemisphere;
        let season = self.clock.time().season(&self.clock.calendar(), north);
        def.territory().is_some_and(|it| it.sleeps) && season == Season::Winter
    }

    /// Let time pass for a herd that is awake. Its animals in numbers become entities while
    /// there is budget, and newcomers join it by day.
    fn tend(&mut self, column: ColumnPos, pack: &mut Pack, budget: usize) {
        let content = Arc::clone(self.world.shared());
        let def = pack.herd.def(&content);
        let season = self.season(pack, def);
        let time = self.clock.time();
        pack.dormant = self.is_dormant(pack.herd.home, def);
        pack.cubs = false;
        pack.herd.pass(def, time.total_hours, season);
        let waiting = pack.herd.animals.iter().filter(|it| it.is_alive());
        let mut living = waiting.count();
        pack.weak = pack
            .herd
            .animals
            .iter()
            .any(|own| Animal::is_hurt(own, def));
        pack.members.retain(|&member| {
            let Ok(mut animal) = self.animals.get_mut(member) else {
                return false;
            };
            if pack.herd.follows_season(def) {
                animal.own.pass(def, time.total_hours, season);
            }
            living += usize::from(animal.own.is_alive());
            pack.weak |= animal.is_weak(def);
            let grown = animal.own.is_grown(def, time.total_hours);
            pack.cubs |= !grown && animal.own.is_alive();
            let look = self.looks.get_mut(member);
            if let Ok((mut look, care, led)) = look {
                let fresh = AnimalLook::new(def, &animal.own, time.total_hours);
                look.set_if_neq(fresh);
                let now = animal.care(def, time.total_hours);
                if let Some((mut care, now)) = care.zip(now) {
                    care.set_if_neq(now);
                }
                let holder = animal.leash.as_ref().map(|it| it.holder);
                let holder = holder.and_then(|it| self.names.get(it).ok());
                if led.map(|it| &it.0) != holder.map(|it| &it.0) {
                    let mut entity = self.commands.entity(member);
                    match holder {
                        Some(name) => entity.insert(LedBy(name.0.clone())),
                        None => entity.remove::<LedBy>(),
                    };
                }
            }
            animal.grown = grown;
            let gone = animal.own.is_gone(time.total_hours);
            if gone {
                self.commands.entity(member).try_despawn();
            }
            !gone
        });
        self.fill(column, pack, def, budget);
        if pack.members.len() < budget
            && pack.herd.newcomers(living) > 0
            && !Night::contains(time.hour())
            && let Some(own) = self.newcomer(pack.herd.home, def, season)
        {
            tracing::debug!("a {} joined its herd at {}", def.code, own.pos);
            pack.members.push(self.spawn(pack.id(column), own, def));
        }
    }

    /// Let a pack howl at night from where it really is, whether awake or not.
    fn howl(&mut self, pack: &mut Pack) {
        let now = self.clock.elapsed;
        if !Night::contains(self.clock.time().hour()) || now < pack.howls {
            return;
        }
        let content = Arc::clone(self.world.shared());
        let def = pack.herd.def(&content);
        if !def.sounds.contains_key(&Call::Howl) {
            return;
        }
        let first = pack.howls == Duration::ZERO;
        let wait = Duration::from_secs(self.wildlife.rng.u64(Self::HOWLS));
        pack.howls = now + wait;
        // Not every pack starts at the same moment.
        if first {
            return;
        }
        let living = |&member: &Entity| {
            let animal = self.animals.get(member).ok()?;
            animal.own.is_alive().then_some(animal.own.pos)
        };
        let at = if pack.awake {
            pack.members.iter().find_map(living)
        } else {
            (pack.herd.stock.round() >= 1.)
                .then(|| pack.herd.home.0.as_dvec3() + DVec3::Y)
        };
        if let Some(at) = at {
            tracing::debug!("a pack howls at {at}");
            self.voices.call(def, Call::Howl, at);
        }
    }
}

impl Pack {
    /// Name this herd for its animals.
    pub(super) fn id(&self, column: ColumnPos) -> PackId {
        PackId {
            column,
            species: self.herd.species,
            wild: self.herd.is_wild(),
        }
    }

    /// List all animals of this herd that are not dead and gone or somewhere else: first the
    /// entities, and then those that only wait to become some.
    ///
    /// Nobody but [`Self::frozen`] puts these two together as well. An entity owns its animal, because everything
    /// that happens to one animal changes only its own component, and a second copy in the
    /// herd would have to follow each of its steps.
    pub(super) fn everyone<'a>(
        &'a self,
        animals: Query<'a, 'a, &'static Animal>,
    ) -> impl Iterator<Item = &'a Individual> {
        let members = self.members.iter();
        let awake = members.filter_map(move |&it| {
            let animal = animals.get_inner(it).ok()?;
            Some(&animal.own)
        });
        awake.chain(&self.herd.animals)
    }

    /// Tell whether a full hour has passed for animals in the care of people that nobody has
    /// worked out yet, as far as anybody can.
    pub(super) fn is_due(&self, now: f64, elapsed: Duration) -> bool {
        !self.herd.is_wild()
            && now.floor() > self.kept
            && elapsed >= self.blocked
    }

    /// Count the animals that a sleeping herd wakes up with, at the most.
    fn heads(&self, now: f64) -> usize {
        let there = self.herd.animals.iter().filter(|it| !it.is_gone(now));
        let all = there.count();
        let living = self.herd.animals.iter().filter(|it| it.is_alive());
        let living = living.count();
        living.max(self.herd.room.into()) + (all - living)
    }

    /// Free those who only wait to be entities as soon as their time in a trap is up. The
    /// others think of it themselves. Tell whether that changed anything.
    pub(super) fn let_out(
        &mut self,
        def: &AnimalDef,
        now: f64,
        season: f32,
        chores: &mut Chores,
    ) -> bool {
        let mut any = false;
        for own in &mut self.herd.animals {
            if let Plight::Trapped { trap, until } = own.plight
                && now >= until
            {
                tracing::debug!("an animal got out of {trap:?} alone");
                own.get_out(def, now, season);
                chores.push(Chore::Open(trap));
                any = true;
            }
        }
        any
    }

    /// Take an animal out of the herd, and tell whether it was still in there. Of all who
    /// ask in one tick only the first gets it.
    pub(super) fn dismiss(&mut self, member: Entity) -> bool {
        let place = self.members.iter().position(|&it| it == member);
        place.map(|at| self.members.swap_remove(at)).is_some()
    }

    /// Copy all of them for the time when nobody is here, in which no rope lasts.
    pub(super) fn frozen(
        &self,
        animals: Query<'_, '_, &'static Animal>,
    ) -> Vec<Individual> {
        let members = self.members.iter();
        let awake = members.filter_map(|&it| animals.get(it).ok());
        awake
            .map(Animal::left)
            .chain(self.herd.animals.iter().copied())
            .collect()
    }

    /// Turn the entities of a herd back into numbers.
    pub(super) fn stow(
        &mut self,
        animals: Query<'_, '_, &Animal>,
        commands: &mut Commands<'_, '_>,
    ) {
        for member in self.members.drain(..) {
            if let Ok(animal) = animals.get(member) {
                self.herd.animals.push(animal.left());
            }
            commands.entity(member).try_despawn();
        }
        self.awake = false;
        self.mood = Mood::Calm;
        tracing::debug!("the herd at {:?} fell asleep", self.herd.home);
    }
}
