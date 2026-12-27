//! Wake the herds around the players, send the others to sleep, and let time pass for both.
use std::{sync::Arc, time::Duration};

use bevy::{
    ecs::system::SystemParam, math::DVec3, platform::collections::HashSet,
    prelude::*,
};
use bevy_replicon::prelude::*;
use voxelith_climate::{Latitude, Season};
use voxelith_core::{
    AnimalDef, AnimalId, BlockPos, Call, GameMode, HeldSlot, Herd, Individual,
    Night, Plight, Spell, ToolKind,
};
use voxelith_protocol::{
    AnimalCare, AnimalLook, AnimalPose, AnimalTraits, LedBy, PlayerName,
    PlayerPose,
};

use super::{
    Animal, Body, Chore, Hunter, Land, Locale, Mood, Pack, PackId, Packs,
    Vantage, Voices, Wildlife, body::Ground,
};
use crate::{
    ColumnLoader, DropSpawn, PlayerInventory, PlayerVitals, WorldClock,
    WorldRules, deeds::Did, environment::Environment, fire::Fires,
    movement::Movement, session::Session, world::Registry,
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
    pub(super) world: Movement<'w>,
    pub(super) loader: Res<'w, ColumnLoader>,
    pub(super) environment: Res<'w, Environment>,
    pub(super) clock: Res<'w, WorldClock>,
    pub(super) fires: Res<'w, Fires>,
    pub(super) registry: Res<'w, Registry>,
    voices: Voices<'w, 's>,
    pub(super) drops: MessageWriter<'w, DropSpawn>,
    pub(super) deeds: MessageWriter<'w, Did>,
}

/// The players as [`Herds::watch`] measures them.
type Watched<'a> = (
    Entity,
    &'a PlayerPose,
    &'a PlayerInventory,
    &'a PlayerVitals,
);

impl Hunter {
    pub(super) const STILL: f32 = 0.6;
    const SNEAKS: f32 = 0.35;
    const WALKS: f32 = 1.;
    const RUNS: f32 = 1.6;
    /// Slower than this counts as standing, in blocks per second.
    const REST_SPEED: f64 = 0.3;

    /// Tell whether wild or caught animals are afraid of this one. Those that were caught
    /// once stay calm around whoever holds a rope, so that bringing in the next one does not
    /// chase them out through the open gate.
    pub(super) fn scares(&self, wild: bool) -> bool {
        self.minded && (wild || !self.rope)
    }

    /// Tell whether somebody crouches, and not only says so.
    pub(super) fn is_low(&self) -> bool {
        self.bearing <= Self::SNEAKS
    }

    /// Tell how much somebody at this speed stands out. Nobody who walks sneaks, whatever the
    /// client says, but a frame that comes late gives nobody away.
    fn bearing(speed: f64, sneaks: bool) -> f32 {
        if sneaks
            && speed
                < f64::midpoint(PlayerPose::SNEAK_SPEED, PlayerPose::WALK_SPEED)
        {
            Self::SNEAKS
        } else if speed <= Self::REST_SPEED {
            Self::STILL
        } else if speed
            <= f64::midpoint(PlayerPose::WALK_SPEED, PlayerPose::SPRINT_SPEED)
        {
            Self::WALKS
        } else {
            Self::RUNS
        }
    }
}

impl Herds<'_, '_> {
    /// Herds this many columns away from a player wake up, and others fall asleep.
    const WAKE: u32 = 5;
    pub(super) const SLEEP: u32 = 6;
    /// So many animals are awake at most, whatever the number of the players.
    const CROWD: usize = 256;
    /// Whoever comes back after so many hours finds newcomers even at night.
    const HALF_A_DAY: f64 = 10.;
    /// Herds are counted once per second.
    const ROLL_CALL: Duration = Duration::from_secs(1);
    /// Speeds are measured over this time, since moves come in bursts.
    const GAIT: Duration = Duration::from_millis(250);
    /// How far around its home a herd spreads, in blocks.
    const SPREAD: i32 = 12;
    /// Nobody sees an animal appear, and no fire attracts one.
    const HIDDEN: f64 = 24.;
    const FIRELESS: f64 = 16.;
    /// After this many hours alone an animal is back at its home.
    pub(super) const HOMESICK: f64 = 1.;
    /// The seconds between two howls of a pack.
    const HOWLS: std::ops::Range<u64> = 40..120;

    /// Measure the players once for all animals, and note where the clients look from.
    pub(crate) fn watch(
        mut commands: Commands<'_, '_>,
        mut wildlife: ResMut<'_, Wildlife>,
        (clock, rules, registry): (
            Res<'_, WorldClock>,
            Res<'_, WorldRules>,
            Res<'_, Registry>,
        ),
        sessions: Query<'_, '_, (Entity, &Session, Option<&Vantage>)>,
        players: Query<'_, '_, Watched<'_>>,
        mut last: Local<'_, Duration>,
    ) {
        let begin = rules.calendar.new_world_in(rules.start_season);
        let hour = clock.time().total_hours;
        wildlife.truce = hour < begin.total_hours + 24.;
        for (client, session, old) in &sessions {
            let Ok((_, pose, ..)) = players.get(session.player) else {
                continue;
            };
            let at = BlockPos(pose.position.floor().as_ivec3());
            let vantage = Vantage(at.chunk().0.xz());
            if old != Some(&vantage) {
                commands.entity(client).insert(vantage);
            }
        }
        let passed = clock.elapsed.saturating_sub(*last);
        let due = passed >= Self::GAIT;
        let old = std::mem::take(&mut wildlife.hunters);
        wildlife.hunters.extend(players.iter().map(
            |(who, pose, inventory, state)| {
                let at = pose.position;
                let before = old.iter().find(|it| it.who == who);
                // Every step counts, so nobody hides a run by going in circles.
                let path = before
                    .map_or(0., |it| it.path + it.at.xz().distance(at.xz()));
                let (bearing, moving, path) = if due {
                    let speed = path / passed.as_secs_f64();
                    let moving = speed > Hunter::REST_SPEED;
                    (Hunter::bearing(speed, pose.sneaking), moving, 0.)
                } else {
                    before.map_or((Hunter::STILL, false, path), |it| {
                        (it.bearing, it.moving, path)
                    })
                };
                let held = &inventory.inventory;
                let rope = [held.main_hand(), HeldSlot::Offhand]
                    .into_iter()
                    .filter_map(|hand| held.held(hand))
                    .any(|stack| {
                        let tool = stack.usable_tool(&registry.0.items);
                        tool == Some(ToolKind::Rope)
                    });
                Hunter::builder()
                    .rope(rope && state.vitals.dead.is_none())
                    .who(who)
                    .at(at)
                    .bearing(bearing)
                    .moving(moving)
                    .path(path)
                    .minded(
                        state.vitals.dead.is_none()
                            && inventory.mode == GameMode::Survival,
                    )
                    .build()
            },
        ));
        if due {
            *last = clock.elapsed;
        }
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
            herds.call_roll(due);
        }
    }

    /// Wake up the herds near the players, let the others sleep, and tend those awake. The
    /// hives only have their turn when a whole second has passed.
    fn call_roll(&mut self, due: bool) {
        // The packs are lent out, so that everything else stays within reach.
        let mut columns = std::mem::take(&mut self.wildlife.columns);
        let now = self.clock.time().total_hours;
        // Whoever shares a pen with an ill herd has to know when that one got well.
        let is_ill = |pack: &Pack| {
            let members = pack.members.iter();
            let mut awake = members.filter_map(|&it| self.animals.get(it).ok());
            pack.herd.animals.iter().any(Individual::is_ill)
                || awake.any(|animal| animal.own.is_ill())
        };
        let mut ill = HashSet::new();
        for (&column, packs) in &mut columns {
            if packs.list.iter().any(is_ill) {
                packs.list.sort_by_cached_key(|pack| !is_ill(pack));
                ill.insert(column);
            }
        }
        let hunters = &self.wildlife.hunters;
        let mut near: Vec<_> = columns
            .iter()
            .filter(|(_, packs)| !packs.list.is_empty())
            .filter_map(|(&column, _)| {
                let away = hunters.iter().map(|it| {
                    let at = BlockPos(it.at.floor().as_ivec3());
                    at.chunk().0.xz().chebyshev_distance(column)
                });
                Some((away.min()?, column))
            })
            .collect();
        near.sort_unstable_by_key(|(away, column)| {
            (!ill.contains(column), *away, column.to_array())
        });
        // Strays and carcasses count like everybody else.
        let packs = columns.values().flat_map(|packs| &packs.list);
        let mut crowd: usize = packs.map(|pack| pack.members.len()).sum();
        let mut kept = Vec::new();
        self.wildlife.rained.clear();
        let kept_due = near.iter().any(|(away, column)| {
            let packs = columns.get(column).into_iter();
            packs.flat_map(|packs| &packs.list).any(|pack| {
                pack.is_due(now, self.clock.elapsed)
                    && (pack.awake || *away <= Self::WAKE)
            })
        });
        self.wildlife.census = if kept_due {
            self.census(&columns)
        } else {
            Vec::new()
        };
        for (away, column) in near {
            let Some(packs) = columns.get_mut(&column) else {
                continue;
            };
            for pack in &mut packs.list {
                // Falling asleep is news for the disk as well.
                packs.dirty |= pack.awake;
                let def = pack.herd.def(&self.registry.0);
                let season = Wildlife::season(&self.clock, pack.herd.home);
                let chores = &mut self.wildlife.chores;
                packs.dirty |= pack.let_out(def, now, season, chores);
                crowd -= pack.members.len();
                if pack.awake && away > Self::SLEEP {
                    pack.stow(self.animals.as_readonly(), &mut self.commands);
                } else if pack.awake {
                    if pack.herd.is_wild() && now - pack.kept >= Spell::SHORTEST
                    {
                        pack.kept = now;
                        kept.extend(self.fenced_in(pack));
                    }
                    self.keep(column, pack);
                    self.tend(column, pack, Self::CROWD.saturating_sub(crowd));
                } else if away <= Self::WAKE
                    && self.world.resident(pack.herd.home.0.as_dvec3())
                    // Only the land around tells what traps it has met meanwhile.
                    && !self.loader.is_loading_around(column)
                {
                    let budget = Self::CROWD.saturating_sub(crowd);
                    let heads = pack.heads(now);
                    // A herd wakes up as a whole, or one that is too large in parts.
                    if heads <= budget || heads > Self::CROWD && budget > 0 {
                        self.wake(column, pack, budget);
                    }
                }
                // Waking up is news too. The herd can be gone from here before it sleeps.
                packs.dirty |= pack.awake;
                crowd += pack.members.len();
                self.howl(pack);
            }
            // Nothing is left of a herd without a place of its own.
            packs.list.retain(|pack| {
                pack.herd.is_wild()
                    || !pack.members.is_empty()
                    || !pack.herd.animals.is_empty()
            });
        }
        if due {
            self.tend_hives(&mut columns);
        }
        self.wildlife.columns = columns;
        for member in kept {
            if let Ok(mut animal) = self.animals.get_mut(member) {
                self.wildlife.rehome(member, &mut animal, now);
            }
        }
        for stray in std::mem::take(&mut self.wildlife.caught) {
            let at = stray.own.pos;
            let land = Land {
                content: &self.registry.0,
                chunks: self.world.chunks(),
                clock: &self.clock,
            };
            if !self.wildlife.adopt(stray, land) {
                tracing::error!(
                    "a trap at {at} is in no column, its prey is lost"
                );
            }
        }
    }

    /// Look at the terrain with the feet of an animal.
    pub(super) fn ground(&self) -> Ground<'_> {
        Ground {
            chunks: self.world.chunks(),
            treads: &self.wildlife.treads,
        }
    }

    /// Find a place for an animal near its home that nobody has in sight.
    fn place(&mut self, home: BlockPos) -> Option<DVec3> {
        const TRIES: usize = 6;
        (0..TRIES).find_map(|_| {
            let mut draw =
                || self.wildlife.rng.i32(-Self::SPREAD..=Self::SPREAD);
            let (dx, dz) = (draw(), draw());
            let (x, z) = (home.0.x + dx, home.0.z + dz);
            let feet = self.ground().landing(x, z, home.0.y + 1)?;
            let at = feet.0.as_dvec3() + DVec3::new(0.5, 0., 0.5);
            // Nobody grazes on a roof or on a field. Those are the work of players.
            let blocks = &self.registry.0.blocks;
            let below = BlockPos(feet.0 - IVec3::Y);
            let below = blocks.def(self.world.cell(below)?.block)?;
            let natural = below.mining.tool == Some(ToolKind::Shovel)
                && below.fertility().is_none();
            let layer = |chunk| Some(&self.world.chunks().0.get(&chunk)?.cells);
            let roofed = blocks.is_sheltered(feet, layer);
            let seen = self
                .wildlife
                .hunters
                .iter()
                .any(|it| it.at.distance(at) < Self::HIDDEN);
            (natural
                && !roofed
                && !seen
                && !self.fires.is_near(at, Self::FIRELESS))
            .then_some(at)
        })
    }

    /// Catch up with everything since anybody was here, and turn the animals into entities.
    fn wake(&mut self, column: IVec2, pack: &mut Pack, budget: usize) {
        let content = Arc::clone(&self.registry.0);
        let def = pack.herd.def(&content);
        let season = Wildlife::season(&self.clock, pack.herd.home);
        let now = self.clock.time().total_hours;
        let alone = (now - pack.herd.hour).max(0.);
        // A herd that nobody has ever met is complete at any hour.
        let untouched = pack.herd.animals.is_empty()
            && pack.herd.stock >= f64::from(pack.herd.room);
        let land = Land {
            content: &content,
            chunks: self.world.chunks(),
            clock: &self.clock,
        };
        // Everybody has been alone for another time, which is over after this.
        let caught = self.wildlife.try_luck(pack, land);
        pack.woke = now.floor();
        self.keep(column, pack);
        pack.herd.pass(def, now, season);
        if let Some(stray) = caught {
            pack.herd.lose_one();
            self.wildlife.caught.push(stray);
        }
        if untouched
            || alone >= Self::HALF_A_DAY
            || !Night::contains(self.clock.time().hour())
        {
            self.settle(pack, def, season);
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
        let id = pack.id(column);
        while pack.members.len() < budget
            && let Some(own) = pack.herd.animals.pop()
        {
            pack.members.push(self.spawn(id, own, def));
        }
        tracing::debug!(
            "{} {} woke up around {:?} after {alone:.1} hours",
            pack.members.len(),
            def.code,
            pack.herd.home
        );
    }

    /// Turn one animal into an entity.
    fn spawn(
        &mut self,
        pack: PackId,
        own: Individual,
        def: &AnimalDef,
    ) -> Entity {
        let grown = own.is_grown(def, self.clock.time().total_hours);
        let hour = self.clock.time().total_hours;
        let animal = Animal::builder()
            .own(own)
            .body(Body::builder().face(own.yaw).build())
            .pack(pack)
            .grown(grown)
            .act(own.plight.into())
            // It can have bitten somebody right before it fell asleep or left the memory.
            .bites(
                self.clock.elapsed
                    + def.bite.map_or(Duration::ZERO, |it| {
                        Duration::from_secs_f32(it.seconds)
                    }),
            )
            // Not all of them think in the same tick.
            .rest(self.wildlife.rng.u32(0..20))
            .build();
        let bundle = (
            Replicated,
            animal.look(def),
            AnimalTraits::from(&own),
            AnimalPose {
                position: own.pos,
                yaw: own.yaw,
            },
            animal.act,
            Locale(BlockPos(own.pos.floor().as_ivec3()).chunk().0.xz()),
        );
        let care = animal.care(def, hour);
        let mut entity = self.commands.spawn((bundle, animal));
        if let Some(care) = care {
            entity.insert(care);
        }
        entity.id()
    }

    /// Let as many newcomers settle as the land has room for, all of them asleep.
    fn settle(&mut self, pack: &mut Pack, def: &AnimalDef, season: f32) {
        let now = self.clock.time().total_hours;
        let living = pack.herd.animals.iter().filter(|it| it.is_alive());
        for _ in 0..pack.herd.newcomers(living.count()) {
            if let Some(at) = self.place(pack.herd.home) {
                let rng = &mut self.wildlife.rng;
                let own = Individual::wild(def, at, now, season, rng);
                pack.herd.animals.push(own);
            }
        }
    }

    /// Tell whether animals of this kind sleep at this time of the year.
    fn is_dormant(&self, home: BlockPos, def: &AnimalDef) -> bool {
        let north = Latitude::at(home.0.z).northern;
        let season = self.clock.time().season(&self.clock.calendar(), north);
        def.territory.is_some_and(|it| it.sleeps) && season == Season::Winter
    }

    /// Let time pass for a herd that is awake. Its animals in numbers become entities while
    /// there is budget, and newcomers join it by day.
    fn tend(&mut self, column: IVec2, pack: &mut Pack, budget: usize) {
        let content = Arc::clone(&self.registry.0);
        let def = pack.herd.def(&content);
        let season = Wildlife::season(&self.clock, pack.herd.home);
        let time = self.clock.time();
        pack.dormant = self.is_dormant(pack.herd.home, def);
        pack.cubs = false;
        pack.herd.pass(def, time.total_hours, season);
        let mut living = 0;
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
                if animal.grown != grown {
                    look.grown = grown;
                }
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
        let id = pack.id(column);
        while pack.members.len() < budget
            && let Some(own) = pack.herd.animals.pop()
        {
            living += usize::from(own.is_alive());
            pack.members.push(self.spawn(id, own, def));
        }
        if pack.members.len() < budget
            && pack.herd.newcomers(living) > 0
            && !Night::contains(time.hour())
            && let Some(at) = self.place(pack.herd.home)
        {
            let rng = &mut self.wildlife.rng;
            let hour = time.total_hours;
            let own = Individual::wild(def, at, hour, season, rng);
            tracing::debug!("a {} joined its herd at {at}", def.code);
            pack.members.push(self.spawn(id, own, def));
        }
    }

    /// Let a pack howl at night from where it really is, whether awake or not.
    fn howl(&mut self, pack: &mut Pack) {
        let now = self.clock.elapsed;
        if !Night::contains(self.clock.time().hour()) || now < pack.howls {
            return;
        }
        let content = Arc::clone(&self.registry.0);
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
    pub(super) fn id(&self, column: IVec2) -> PackId {
        PackId {
            column,
            species: self.herd.species,
            wild: self.herd.is_wild(),
        }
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
        chores: &mut Vec<Chore>,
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

    /// Turn the entities of a herd back into numbers.
    pub(super) fn stow(
        &mut self,
        animals: Query<'_, '_, &Animal>,
        commands: &mut Commands<'_, '_>,
    ) {
        for member in self.members.drain(..) {
            if let Ok(animal) = animals.get(member) {
                self.herd.animals.push(animal.own);
            }
            commands.entity(member).try_despawn();
        }
        self.awake = false;
        self.mood = Mood::Calm;
        tracing::debug!("the herd at {:?} fell asleep", self.herd.home);
    }
}

impl Packs {
    /// Find the wild herd of a species, or the one that players have put together.
    pub(super) fn find(
        &mut self,
        species: AnimalId,
        wild: bool,
    ) -> Option<&mut Pack> {
        self.list.iter_mut().find(|pack| {
            pack.herd.species == species && pack.herd.is_wild() == wild
        })
    }

    /// Find the herd that takes over an animal that was put down or caught here, or start
    /// it. That never is a wild herd, whose land has no part in the animal.
    pub(super) fn host(
        &mut self,
        species: AnimalId,
        home: BlockPos,
        hour: f64,
    ) -> &mut Pack {
        self.dirty = true;
        let found =
            |pack: &Pack| pack.herd.species == species && !pack.herd.is_wild();
        let place = self.list.iter().position(found).unwrap_or_else(|| {
            let herd = Herd::builder()
                .species(species)
                .home(home)
                .room(0)
                .stock(0.)
                .hour(hour);
            self.list.push(herd.build().into());
            self.list.len() - 1
        });
        self.list.get_mut(place).expect("found or pushed")
    }
}
