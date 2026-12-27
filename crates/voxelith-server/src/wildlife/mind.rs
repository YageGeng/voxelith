//! What animals notice, and what they do about it.
use std::{sync::Arc, time::Duration};

use bevy::{
    ecs::system::SystemParam,
    math::{DVec2, DVec3},
    prelude::*,
};
use typed_builder::TypedBuilder;
use voxelith_core::{
    AnimalDef, BlockPos, Call, Content, Night, Plight, Ray, StoreKind,
    Territory,
};
use voxelith_protocol::{AnimalAct, AnimalPose, PlayerPose};

use super::{
    Animal, Chore, Errand, Hunt, Hunter, Land, Leash, Locale, Mood, Pace, Pack,
    Stray, Threat, Voices, Wildlife, body::Ground,
};
use crate::{
    PlayerInventory, PlayerVitals, ServerPlugin, WorldClock, fire::Fires,
    movement::Movement, vitals::Assault, world::Registry,
};

/// Everything that awake animals see and change.
#[derive(SystemParam)]
pub(crate) struct Minds<'w, 's> {
    commands: Commands<'w, 's>,
    wildlife: ResMut<'w, Wildlife>,
    animals: Query<
        'w,
        's,
        (
            Entity,
            &'static mut Animal,
            &'static mut AnimalPose,
            &'static mut AnimalAct,
            &'static Locale,
        ),
    >,
    players: Query<
        'w,
        's,
        (
            &'static PlayerPose,
            &'static mut PlayerInventory,
            &'static mut PlayerVitals,
        ),
    >,
    world: Movement<'w>,
    clock: Res<'w, WorldClock>,
    fires: Res<'w, Fires>,
    registry: Res<'w, Registry>,
    voices: Voices<'w, 's>,
}

/// The surroundings of one thought. Everything here is the same for all animals of a tick.
#[derive(TypedBuilder)]
struct Thought<'a, 'w, 's> {
    content: &'a Content,
    world: &'a Movement<'w>,
    ground: Ground<'a>,
    fires: &'a Fires,
    hunters: &'a [Hunter],
    now: Duration,
    hour: f64,
    night: bool,
    /// Wolves only howl in the first night of a world.
    truce: bool,
    chores: &'a mut Vec<Chore>,
    rng: &'a mut fastrand::Rng,
    voices: &'a mut Voices<'w, 's>,
    /// Who was bitten in this tick.
    bites: Vec<(Entity, Assault)>,
    /// Whose last rope has lost an animal in this tick.
    slipped: &'a mut Vec<Entity>,
}

impl Mood {
    /// A herd stands and looks for so long before it runs.
    const STARING: Duration = Duration::from_secs(2);
    /// A herd goes on running for so long after it has got away.
    pub(super) const CALMING: Duration = Duration::from_secs(2);
}

impl Hunt {
    /// A pack circles its prey for so long, so that anybody can see it coming.
    const STALKING: Duration = Duration::from_secs(6);
    /// The distance of the circle, in blocks.
    const RING: f64 = 10.;
    /// Two wolves never bite at the same moment.
    pub(super) const TURN: Duration = Duration::from_millis(750);
    /// Whoever has just bitten steps back this far.
    const RECOIL: f64 = 4.;
    /// A pack without a bite for so long gives up, and rests for some hours.
    const PATIENCE: Duration = Duration::from_secs(40);
    const REST: f64 = 1.;
    /// How far a pack looks for prey, and how far it follows.
    const RANGE: f64 = 40.;
    const LIMIT: f64 = 64.;
    /// Nobody with company this near is prey.
    const COMPANY: f64 = 12.;
    /// The reach of the teeth, on the level and up.
    const REACH: f64 = 1.7;
    const REACH_UP: f64 = 1.3;

    /// Start with a growl and a circle.
    fn stalk(prey: Entity, now: Duration) -> Self {
        Self::strike_at(prey, now + Self::STALKING, None)
    }

    /// Bite from some moment on, and go back to this place if there is one.
    fn strike_at(prey: Entity, strikes: Duration, post: Option<DVec3>) -> Self {
        Self::builder()
            .prey(prey)
            .strikes(strikes)
            .bitten(strikes)
            .post(post)
            .build()
    }

    /// Drive somebody away from a place, without any circles.
    fn defend(prey: Entity, post: DVec3, now: Duration) -> Self {
        Self::strike_at(prey, now, Some(post))
    }

    /// Go for somebody at once. A pack that is already at it only stops circling, so nobody
    /// makes it bite faster by hitting back, and only another one makes it stay longer.
    ///
    /// Whoever has a place to defend does not leave it for that either.
    pub(super) fn revenge(
        mood: Mood,
        prey: Entity,
        now: Duration,
        post: Option<DVec3>,
    ) -> Self {
        match mood {
            Mood::Hunt(hunt) => Self::builder()
                .prey(prey)
                .strikes(hunt.strikes.min(now))
                .bitten(if hunt.prey == prey {
                    hunt.bitten.min(now)
                } else {
                    now
                })
                .post(hunt.post.or(post))
                .build(),
            _ => Self::strike_at(prey, now, post),
        }
    }
}

impl Minds<'_, '_> {
    /// Let every awake animal think and move, each at the pace of its distance.
    pub(crate) fn live(mut minds: Minds<'_, '_>, mut tick: Local<'_, u32>) {
        *tick = tick.wrapping_add(1);
        let Minds {
            commands,
            wildlife,
            animals,
            players,
            world,
            clock,
            fires,
            registry,
            voices,
        } = &mut minds;
        let content = Arc::clone(&registry.0);
        let time = clock.time();
        let Wildlife {
            columns,
            hunters,
            chores,
            treads,
            rng,
            truce,
            slipped,
            ..
        } = &mut **wildlife;
        let ground = Ground {
            chunks: world.chunks(),
            treads,
        };
        let mut thought = Thought::builder()
            .content(&content)
            .world(world)
            .ground(ground)
            .fires(fires)
            .hunters(hunters)
            .now(clock.elapsed)
            .hour(time.total_hours)
            .night(Night::contains(time.hour()))
            .truce(*truce)
            .chores(chores)
            .rng(rng)
            .voices(voices)
            .bites(Vec::new())
            .slipped(slipped)
            .build();
        let mut caught = Vec::new();
        let mut led = Vec::new();
        for (entity, mut animal, mut pose, mut act, locale) in &mut *animals {
            let animal = &mut *animal;
            let Some(def) = content.animals.def(animal.pack.species) else {
                continue;
            };
            if let Some(rest) = animal.rest.checked_sub(1) {
                animal.rest = rest;
            } else {
                if let Some(pack) = animal.pack.find(columns) {
                    let free = animal.is_free();
                    thought.think(animal, pack, def);
                    let trapped =
                        matches!(animal.own.plight, Plight::Trapped { .. });
                    if free && trapped && pack.dismiss(entity) {
                        // It belongs to the trap now, and is lost to the wild like one
                        // that was shot.
                        pack.herd.lose_one();
                        caught.push(Stray {
                            species: animal.pack.species,
                            own: animal.own,
                            from: None,
                        });
                        commands.entity(entity).despawn();
                        continue;
                    }
                }
                // One on a rope has to turn at every cell of the trail, however fast it runs.
                animal.rest = match animal.leash {
                    Some(_) => 0,
                    None => animal.pace.think - 1,
                };
                // It lives wherever somebody leads it, or its herd would fall asleep.
                let cell = BlockPos(animal.own.pos.floor().as_ivec3());
                if animal.leash.is_some()
                    && animal.pack.column != cell.chunk().0.xz()
                {
                    led.push(entity);
                }
            }
            let turn = tick.wrapping_add(entity.index_u32());
            let pace = animal.pace;
            if turn.is_multiple_of(pace.walk) {
                let dt =
                    ServerPlugin::TICK.as_secs_f64() * f64::from(pace.walk);
                if let Some(cover) = animal.go(world, ground, def, dt) {
                    thought.chores.push(Chore::Collapse(cover));
                }
            }
            act.set_if_neq(animal.act);
            if turn.is_multiple_of(pace.send) {
                pose.set_if_neq(AnimalPose {
                    position: animal.own.pos,
                    yaw: animal.own.yaw,
                });
                let at = BlockPos(animal.own.pos.floor().as_ivec3());
                let new = Locale(at.chunk().0.xz());
                if *locale != new {
                    commands.entity(entity).insert(new);
                }
            }
        }
        for (prey, blow) in thought.bites {
            if let Ok((pose, mut inventory, mut state)) = players.get_mut(prey)
            {
                let low = wildlife.is_low(prey);
                state.take(&blow, (pose, low), &mut inventory, &content);
            }
        }
        for holder in std::mem::take(&mut wildlife.slipped) {
            if let Ok((_, mut inventory, _)) = players.get_mut(holder) {
                inventory.break_rope(&content);
            }
        }
        for entity in led {
            if let Ok((_, mut animal, ..)) = animals.get_mut(entity) {
                wildlife.rehome(entity, &mut animal, time.total_hours);
            }
        }
        for stray in caught {
            let at = stray.own.pos;
            let land = Land {
                content: &content,
                chunks: world.chunks(),
                clock,
            };
            if !wildlife.adopt(stray, land) {
                tracing::error!(
                    "a trap at {at} is in no column, its prey is lost"
                );
            }
        }
    }
}

impl Animal {
    /// How fast an animal turns around, in radians per second.
    const TURNING: f32 = 9.;

    /// Turn and move for some time, and return the cover of a pit that gave way under it.
    fn go(
        &mut self,
        world: &Movement<'_>,
        ground: Ground<'_>,
        def: &AnimalDef,
        dt: f64,
    ) -> Option<BlockPos> {
        #[expect(clippy::float_cmp, reason = "a turn ends exactly there")]
        let turned = self.own.yaw == self.body.face;
        if self.body.settled && turned {
            return None;
        }
        if self.own.is_alive() {
            let turn = Self::TURNING * dt as f32;
            let off = self.body.face - self.own.yaw;
            let off = (off + std::f32::consts::PI)
                .rem_euclid(std::f32::consts::TAU)
                - std::f32::consts::PI;
            self.own.yaw = if off.abs() <= turn {
                self.body.face
            } else {
                self.own.yaw + turn.copysign(off)
            };
        } else {
            self.body.face = self.own.yaw;
        }
        // Nothing moves an animal in a trap or on its nest.
        if matches!(self.own.plight, Plight::Trapped { .. })
            || self.act == AnimalAct::Rest
        {
            return None;
        }
        let size = def.body(self.grown);
        let from = self.own.pos;
        self.own.pos = self.body.advance(world, ground, from, size, dt);
        if !def.is_heavy() {
            return None;
        }
        // The long steps of a far animal must not jump over a pit.
        let traps = &world.content().traps;
        let cover = [from.midpoint(self.own.pos), self.own.pos]
            .into_iter()
            .map(|feet| BlockPos((feet - DVec3::Y * 0.05).floor().as_ivec3()))
            .find(|&at| {
                let block = world.chunks().block(at);
                block.is_some_and(|id| traps.is_cover(id))
            })?;
        // It slips into the middle, or its sides would rest on the edges of a narrow pit.
        self.body.wish = DVec2::ZERO;
        self.own.pos.x = f64::from(cover.0.x) + 0.5;
        self.own.pos.z = f64::from(cover.0.z) + 0.5;
        Some(cover)
    }

    /// Stand still.
    pub(super) fn stay(&mut self, act: AnimalAct) {
        self.body.wish = DVec2::ZERO;
        self.act = act;
    }

    /// Look at a place.
    fn face(&mut self, at: DVec3) {
        let way = at.xz() - self.own.pos.xz();
        if way.length_squared() > 1e-6 {
            self.body.face = (-way.x).atan2(-way.y) as f32;
        }
    }

    /// Tell where it looks, on the level.
    fn sight(&self) -> DVec2 {
        let yaw = f64::from(self.own.yaw);
        DVec2::new(-yaw.sin(), -yaw.cos())
    }

    /// Tell the speed of an animal that runs as fast as it can.
    fn run(&self, def: &AnimalDef) -> f64 {
        let limp = if self.is_weak(def) { Self::LIMP } else { 1. };
        f64::from(def.speed.run * limp)
    }
}

impl From<&Hunter> for Threat {
    /// Remember where a player is now.
    fn from(hunter: &Hunter) -> Self {
        Self {
            who: hunter.who,
            at: hunter.at,
        }
    }
}

impl Threat {
    /// Follow somebody. Whoever has died or left frightens nobody any more.
    /// Nor does whoever takes a rope into the hand frighten those caught before.
    fn refresh(&mut self, hunters: &[Hunter], wild: bool) -> bool {
        let mut hunters = hunters.iter();
        let found = hunters.find(|it| it.who == self.who && it.scares(wild));
        if let Some(hunter) = found {
            self.at = hunter.at;
        }
        found.is_some()
    }
}

impl Thought<'_, '_, '_> {
    /// Nobody goes farther away from home than this of its own accord.
    const LEASH: f64 = 32.;
    /// Behind an animal means this much away from where it looks, as a cosine.
    const BEHIND: f64 = -0.5;
    /// What is left of the sight by a wall, from behind and in the dark.
    const HALF: f64 = 0.5;
    const DARK: f64 = 0.7;
    /// A herd that has noticed somebody feels safe beyond this many times its sight.
    const SAFE: f64 = 1.5;
    /// Whoever turns up nearer than this part of the sight scares a herd at once.
    const SCARE: f64 = 0.3;
    /// How far wolves stay away from any flame, in blocks.
    const GLOW: f64 = 8.;
    /// How near they let anybody come in the first night.
    const TRUCE: f64 = 20.;
    /// The time between two looks for food. Not everything that smells can be reached.
    const DIGESTION: Duration = Duration::from_secs(15);
    /// How far small animals smell bait and crops.
    const NOSE: IVec3 = IVec3::new(8, 2, 8);
    /// Nobody sits down on a nest that is farther up or down than this.
    const HOP: f64 = 1.;
    /// How far the mouth of an animal reaches from the middle of its body.
    const MUZZLE: f64 = 1.7;
    /// The average seconds between two quiet sounds of one animal.
    const CHATTER: f32 = 25.;

    /// Look around once, and decide what to do until the next time.
    fn think(&mut self, animal: &mut Animal, pack: &mut Pack, def: &AnimalDef) {
        // Whatever it stood on may be gone.
        animal.body.settled = false;
        let nearest = self
            .hunters
            .iter()
            .map(|it| it.at.distance(animal.own.pos))
            .fold(f64::INFINITY, f64::min);
        animal.pace = Pace::at(nearest);
        match animal.own.plight {
            Plight::Dead { .. } => {
                animal.stay(AnimalAct::Dead);
                return;
            },
            Plight::Trapped { trap, until } => {
                let block = self.ground.chunks.block(trap);
                // A trap in another column can be out of memory for a while.
                let holds = block.is_none_or(|id| {
                    let trap = self.content.traps.of(id);
                    trap.is_some_and(|trap| trap.shut == id)
                });
                // It falls shut at the end of the tick in which the animal went in.
                let closing = self.chores.contains(&Chore::Shut(trap));
                if (holds || closing) && self.hour < until {
                    animal.stay(AnimalAct::Held);
                    return;
                }
                if holds {
                    self.chores.push(Chore::Open(trap));
                }
                tracing::debug!("a {} got out of {trap:?}", def.code);
                animal.own.plight = Plight::Free;
                animal.own.care.joined = self.hour;
            },
            Plight::Free => {},
        }
        if self.follow(animal, pack, def) {
            animal.errand = None;
            animal.body.stuck = false;
            return;
        }
        self.feel(animal, pack, def);
        if pack.dormant && matches!(pack.mood, Mood::Calm) {
            animal.errand = None;
            animal.stay(AnimalAct::Rest);
            return;
        }
        // Kept animals can be far apart, and not all of them are as shy as their mothers.
        let apart = match pack.mood {
            Mood::Alert { threat, .. } | Mood::Flee { threat, .. } => {
                let wary = f64::from(1. - animal.own.trust());
                let far = f64::from(def.sight) * Self::SAFE * wary;
                !animal.pack.wild && threat.at.distance(animal.own.pos) > far
            },
            Mood::Calm | Mood::Warn { .. } | Mood::Hunt(_) => false,
        };
        match pack.mood {
            // Not even the others in the pen scare whoever has just come off a rope.
            _ if apart || self.now < animal.eased => {
                self.potter(animal, pack, def);
            },
            Mood::Calm => self.potter(animal, pack, def),
            Mood::Alert { threat, .. } | Mood::Warn { threat, .. } => {
                animal.errand = None;
                animal.face(threat.at);
                animal.stay(AnimalAct::Alert);
            },
            Mood::Flee { threat, .. } => {
                animal.errand = None;
                let away = animal.own.pos.xz() - threat.at.xz();
                // They spread a little, so a herd does not run as one block.
                let bend = DVec2::from_angle(self.rng.f64() - 0.5);
                let way = away.normalize_or(DVec2::X).rotate(bend);
                let speed = animal.run(def);
                self.steer(animal, way, speed, def);
                animal.act = AnimalAct::Flee;
            },
            Mood::Hunt(ref mut hunt) => {
                animal.errand = None;
                self.hunt(animal, hunt, &mut pack.turn, def);
            },
        }
        animal.body.stuck = false;
    }

    /// Go along with whoever holds the rope, and tell whether there is one.
    fn follow(
        &mut self,
        animal: &mut Animal,
        pack: &mut Pack,
        def: &AnimalDef,
    ) -> bool {
        let Some(leash) = &mut animal.leash else {
            return false;
        };
        let holder = self.hunters.iter().find(|it| it.who == leash.holder);
        let holder = holder.filter(|it| it.rope).copied();
        let away = holder.map(|it| it.at.distance(animal.own.pos));
        let away = away.filter(|&away| away <= Leash::LENGTH);
        let free = leash.until.is_some_and(|until| self.now >= until);
        let (Some(holder), Some(away), false) = (holder, away, free) else {
            tracing::debug!("a {} slipped off its rope", def.code);
            let who = leash.holder;
            if leash.last {
                self.slipped.push(who);
            }
            animal.leash = None;
            if free {
                self.voices.call(def, Call::Alarm, animal.own.pos);
                pack.mood = Mood::Flee {
                    threat: Threat {
                        who,
                        at: animal.own.pos,
                    },
                    until: self.now + Mood::CALMING,
                };
            } else {
                animal.eased = self.now + Leash::EASE;
            }
            return false;
        };
        let next = leash.lead(holder.at.xz(), animal.own.pos.xz());
        if away <= Leash::SLACK {
            animal.face(holder.at);
            animal.stay(AnimalAct::Idle);
            return true;
        }
        let speed = if away > Leash::TIGHT {
            f64::from(def.speed.run) * 0.8
        } else {
            f64::from(def.speed.walk) * 1.6
        };
        // Where a player came through, an animal does as well.
        let way = next - animal.own.pos.xz();
        animal.body.wish = way.normalize_or(DVec2::X) * speed;
        animal.face(DVec3::new(next.x, 0., next.y));
        animal.act = AnimalAct::Idle;
        true
    }

    /// Change the mood of the herd by what this member notices.
    fn feel(&mut self, animal: &Animal, pack: &mut Pack, def: &AnimalDef) {
        let now = self.now;
        // Whoever trusts people lets them come closer, and does not run as far.
        let wary = f64::from(1. - animal.own.trust());
        let safe = f64::from(def.sight) * Self::SAFE * wary;
        let at = animal.own.pos;
        match &mut pack.mood {
            Mood::Calm
                if let Some(land) = def.territory
                    && !self.truce
                    && !pack.weak =>
            {
                if self.hour >= pack.rests
                    && let Some(threat) = self.intruder(animal, pack, def)
                {
                    let near = threat.at.distance(at) < land.charges;
                    tracing::debug!("a {} minds {}", def.code, threat.who);
                    pack.mood = if near {
                        Mood::Hunt(Hunt::defend(threat.who, at, now))
                    } else {
                        let wait = Duration::from_secs_f32(land.seconds);
                        let until = now + wait;
                        let post = at;
                        Mood::Warn {
                            threat,
                            until,
                            post,
                        }
                    };
                    self.voices.call(def, Call::Growl, at);
                }
            },
            Mood::Warn {
                threat,
                until,
                post,
            } => {
                let there = threat.refresh(self.hunters, animal.pack.wild);
                let land = def.territory;
                let away = threat.at.distance(*post);
                let reach = land.map_or(0., |land| land.reach(pack.cubs));
                if !there || away > reach {
                    pack.mood = Mood::Calm;
                } else if now >= *until
                    || land.is_some_and(|land| away < land.charges)
                {
                    let hunt = Hunt::defend(threat.who, *post, now);
                    self.voices.call(def, Call::Growl, at);
                    pack.mood = Mood::Hunt(hunt);
                }
            },
            Mood::Calm => {
                let hunts = def.bite.is_some()
                    && !pack.weak
                    && self.night
                    && !self.truce
                    && self.hour >= pack.rests;
                if hunts {
                    if let Some(prey) = self.prey(at) {
                        tracing::debug!("{} go for {prey}", def.code);
                        pack.mood = Mood::Hunt(Hunt::stalk(prey, now));
                        self.voices.call(def, Call::Growl, at);
                    }
                } else if self.now >= animal.eased
                    && let Some(threat) = self.notice(animal, def)
                {
                    let scare = f64::from(def.sight) * Self::SCARE * wary;
                    pack.mood = if threat.at.distance(at) < scare {
                        let until = now + Mood::CALMING;
                        Mood::Flee { threat, until }
                    } else {
                        let until = now + Mood::STARING;
                        Mood::Alert { threat, until }
                    };
                    self.voices.call(def, Call::Alarm, at);
                }
            },
            Mood::Alert { threat, until } => {
                let there = threat.refresh(self.hunters, animal.pack.wild);
                if now >= *until {
                    pack.mood = if there && threat.at.distance(at) < safe {
                        Mood::Flee {
                            threat: *threat,
                            until: now + Mood::CALMING,
                        }
                    } else {
                        Mood::Calm
                    };
                }
            },
            Mood::Flee { threat, until } => {
                let there = threat.refresh(self.hunters, animal.pack.wild);
                if there && threat.at.distance(at) < safe {
                    *until = now + Mood::CALMING;
                } else if now >= *until {
                    pack.mood = Mood::Calm;
                }
            },
            Mood::Hunt(hunt) => {
                let prey = self
                    .hunters
                    .iter()
                    .find(|it| it.who == hunt.prey && it.minded);
                let lost = prey.is_none_or(|it| {
                    // Whoever only defends a place goes back to it.
                    let (from, limit) = match hunt.post.zip(def.territory) {
                        Some((post, land)) => (post, land.follows),
                        None => (at, Hunt::LIMIT),
                    };
                    it.at.distance(from) > limit
                });
                if lost || now >= hunt.bitten + Hunt::PATIENCE {
                    tracing::debug!("{} gave up on {}", def.code, hunt.prey);
                    pack.rests = self.hour + Hunt::REST;
                    pack.mood = Mood::Calm;
                }
            },
        }
    }

    /// Find somebody on the land of an animal that shares it with nobody. One that sleeps
    /// only wakes when somebody almost steps on it.
    fn intruder(
        &self,
        animal: &Animal,
        pack: &Pack,
        def: &AnimalDef,
    ) -> Option<Threat> {
        let land = def.territory?;
        let asleep = pack.dormant || animal.act == AnimalAct::Rest;
        let reach = if asleep {
            Territory::WAKES
        } else {
            land.reach(pack.cubs)
        };
        self.hunters
            .iter()
            .filter(|it| it.minded)
            .map(|it| (it.at.distance(animal.own.pos), it))
            .filter(|&(away, _)| away < reach)
            .filter(|(_, it)| asleep || self.notices(animal, def, it))
            .min_by(|(a, _), (b, _)| a.total_cmp(b))
            .map(|(_, hunter)| Threat::from(hunter))
    }

    /// Find somebody who is alone.
    fn prey(&self, at: DVec3) -> Option<Entity> {
        self.hunters
            .iter()
            .filter(|it| it.minded)
            .filter(|it| {
                !self.hunters.iter().any(|other| {
                    other.who != it.who
                        && other.minded
                        && other.at.distance(it.at) < Hunt::COMPANY
                })
            })
            .map(|it| (it.at.distance(at), it.who))
            .filter(|&(away, _)| away < Hunt::RANGE)
            .min_by(|(a, _), (b, _)| a.total_cmp(b))
            .map(|(_, who)| who)
    }

    /// Notice the first player who stands out enough at that distance.
    fn notice(&self, animal: &Animal, def: &AnimalDef) -> Option<Threat> {
        let mut hunters = self.hunters.iter();
        let found = hunters.find(|it| self.notices(animal, def, it));
        found.map(Threat::from)
    }

    /// Tell whether this player stands out enough at that distance.
    fn notices(
        &self,
        animal: &Animal,
        def: &AnimalDef,
        hunter: &Hunter,
    ) -> bool {
        if !hunter.scares(animal.pack.wild) {
            return false;
        }
        let dark = self.night && def.bite.is_none();
        let light = if dark { Self::DARK } else { 1. };
        let light = light * f64::from(1. - animal.own.trust());
        let way = hunter.at - animal.own.pos;
        let away = way.length();
        if self.truce && def.bite.is_some() && away < Self::TRUCE {
            return true;
        }
        let mut range = f64::from(def.sight * hunter.bearing) * light;
        if away > range {
            return false;
        }
        let ahead = way.xz().normalize_or_zero();
        if animal.sight().dot(ahead) < Self::BEHIND {
            range *= Self::HALF;
        }
        // Only a wall can still hide somebody at this distance.
        away <= range * Self::HALF
            || away <= range && self.sees(animal, def, hunter.at)
    }

    /// Tell whether nothing solid is between the eyes of an animal and a body.
    fn sees(&self, animal: &Animal, def: &AnimalDef, feet: DVec3) -> bool {
        let [_, height] = def.body(animal.grown);
        let origin = animal.own.pos + DVec3::Y * height * 0.9;
        let way = feet + DVec3::Y - origin;
        let line = Ray {
            origin,
            dir: way,
            max_dist: way.length(),
        };
        line.cast(|pos, out| {
            self.world.collision_boxes(pos, out);
            pos
        })
        .is_none()
    }

    /// Spend a quiet moment: graze, stand around, stroll or look for something to eat.
    fn potter(&mut self, animal: &mut Animal, pack: &Pack, def: &AnimalDef) {
        let seconds =
            animal.pace.think as f32 * ServerPlugin::TICK.as_secs_f32();
        if self.rng.f32() < seconds / Self::CHATTER {
            self.voices.call(def, Call::Idle, animal.own.pos);
        }
        let home = pack.herd.home.0.as_dvec3();
        let errand = match animal.errand {
            Some(errand) if self.now < errand.until => errand,
            _ => {
                let errand = self.choose(animal, home, def);
                animal.errand = Some(errand);
                errand
            },
        };
        let Some(to) = errand.to else {
            // Hunters have nothing to do with grass.
            let act = match animal.act {
                quiet @ (AnimalAct::Graze | AnimalAct::Rest) => quiet,
                _ => AnimalAct::Idle,
            };
            animal.stay(act);
            return;
        };
        let way = to.xz() - animal.own.pos.xz();
        let trough = errand.food.filter(|&food| self.is_trough(food));
        // Nobody can stand inside of a trough.
        let near = if trough.is_some() { Self::MUZZLE } else { 0.8 };
        if way.length() < near {
            animal.errand = None;
            animal.stay(AnimalAct::Idle);
            if trough.is_some() {
                // What it really eats goes by the hour, not by the bite.
                animal.face(to);
                animal.act = AnimalAct::Graze;
                animal.errand = Some(self.linger(6.));
            } else if let Some(food) = errand.food {
                self.eat(animal, food, def);
            }
            return;
        }
        animal.act = AnimalAct::Idle;
        let speed = f64::from(def.speed.walk);
        if !self.steer(animal, way.normalize(), speed, def) {
            animal.errand = None;
        }
    }

    /// Stay on the spot for some seconds.
    fn linger(&self, seconds: f32) -> Errand {
        Errand {
            to: None,
            until: self.now + Duration::from_secs_f32(seconds),
            food: None,
        }
    }

    /// Tell whether animals eat or drink out of this block.
    fn is_trough(&self, at: BlockPos) -> bool {
        let block = self.ground.chunks.block(at);
        block.is_some_and(|id| self.content.stables.is_trough(id))
    }

    /// Find something for an animal that people keep: a hen sits on her nest, and all of
    /// them like to stand at a full trough.
    fn settle_down(
        &mut self,
        animal: &mut Animal,
        def: &AnimalDef,
    ) -> Option<Errand> {
        let rules = def.husbandry.as_ref()?;
        if animal.pack.wild {
            return None;
        }
        let at = animal.own.pos;
        let cell = BlockPos(at.floor().as_ivec3());
        let broods = rules.laying.is_some() && animal.own.pregnancy.is_some();
        if !broods && self.rng.u8(..5) != 0 {
            return None;
        }
        let stables = &self.content.stables;
        let wanted = |id| {
            let kinds = stables.at(id);
            let mut kinds = kinds.filter(|&(kind, level)| match kind {
                StoreKind::Eggs => broods,
                StoreKind::Dung => false,
                _ => !broods && level > 0,
            });
            kinds.any(|(kind, _)| {
                matches!(kind, StoreKind::Eggs | StoreKind::Water)
                    || rules.feeds.contains(&kind)
            })
        };
        let found = self.ground.chunks.find(cell, Self::NOSE, wanted);
        let nearest = found
            .into_iter()
            .min_by_key(|&(pos, _)| pos.0.distance_squared(cell.0));
        let (pos, block) = nearest?;
        let to = pos.0.as_dvec3() + DVec3::new(0.5, 0., 0.5);
        // There can be another floor in between.
        let beside =
            at.xz().distance(to.xz()) < 0.9 && (at.y - to.y).abs() < Self::HOP;
        if broods && beside {
            // She sits above the eggs that others still lay below her.
            let mut boxes = Vec::new();
            self.content.blocks.collision_boxes(block, pos, &mut boxes);
            let top = boxes.iter().map(|it| it.max.y).fold(to.y, f64::max);
            animal.own.pos = to.with_y(top);
            animal.act = AnimalAct::Rest;
            return Some(self.linger(20.));
        }
        Some(Errand {
            to: Some(to),
            until: self.now + Duration::from_secs(15),
            food: (!broods).then_some(pos),
        })
    }

    /// Choose what to do next.
    fn choose(
        &mut self,
        animal: &mut Animal,
        home: DVec3,
        def: &AnimalDef,
    ) -> Errand {
        let at = animal.own.pos;
        let until = self.now + Duration::from_secs(15);
        let walk = |to: DVec3, food| Errand {
            to: Some(to),
            until,
            food,
        };
        if at.xz().distance(home.xz()) > Self::LEASH {
            return walk(home, None);
        }
        if let Some(errand) = self.settle_down(animal, def) {
            return errand;
        }
        // Nobody smells anything from far away, where nobody could tell anyway.
        let hungry = def.carried_seconds.is_some() || def.eats_crops;
        if hungry && animal.pace != Pace::FAR && self.now >= animal.sated {
            animal.sated = self.now + Self::DIGESTION;
            let content = self.content;
            let cell = BlockPos(at.floor().as_ivec3());
            let baited = |id| {
                let trap = content.traps.of(id);
                def.carried_seconds.is_some()
                    && trap.is_some_and(|trap| trap.baited == id)
            };
            let crop = |id| {
                let crop = content.blocks.crop(id);
                def.eats_crops && crop.is_some_and(|it| it.stage(id) >= Some(1))
            };
            let food = self
                .ground
                .chunks
                .find(cell, Self::NOSE, |id| baited(id) || crop(id));
            let nearest = food
                .into_iter()
                // Bait smells better than anything that grows.
                .min_by_key(|&(pos, id)| {
                    (!baited(id), pos.0.distance_squared(cell.0))
                });
            if let Some((pos, _)) = nearest {
                let to = pos.0.as_dvec3() + DVec3::new(0.5, 0., 0.5);
                return walk(to, Some(pos));
            }
        }
        match self.rng.u8(..20) {
            0..6 => {
                let angle = self.rng.f64() * std::f64::consts::TAU;
                let far = 3. + 5. * self.rng.f64();
                let way = DVec2::from_angle(angle) * far;
                walk(at + DVec3::new(way.x, 0., way.y), None)
            },
            6..12 => {
                animal.act = AnimalAct::Idle;
                {
                    let seconds = 2. + 4. * self.rng.f32();
                    self.linger(seconds)
                }
            },
            _ => {
                animal.act = if def.bite.is_some() {
                    AnimalAct::Idle
                } else {
                    AnimalAct::Graze
                };
                {
                    let seconds = 4. + 6. * self.rng.f32();
                    self.linger(seconds)
                }
            },
        }
    }

    /// Take what it came for, which can be the bait of a trap.
    fn eat(&mut self, animal: &mut Animal, food: BlockPos, def: &AnimalDef) {
        // A fence can keep it away although the way was free up to there.
        if (food.0.as_dvec3().y - animal.own.pos.y).abs() > 1.2 {
            return;
        }
        let Some(block) = self.ground.chunks.block(food) else {
            return;
        };
        let shut = Chore::Shut(food);
        match self.content.traps.of(block) {
            Some(trap)
                if trap.baited == block && !self.chores.contains(&shut) =>
            {
                tracing::debug!("a {} went into {food:?}", def.code);
                animal.own.pos = Animal::caught_at(food);
                animal.own.plight = Plight::Trapped {
                    trap: food,
                    until: self.hour + trap.hours,
                };
                animal.stay(AnimalAct::Held);
                self.chores.push(shut);
            },
            Some(_) => {},
            None => self.chores.push(Chore::Eat(food)),
        }
    }

    /// Circle the prey first, and then take turns to bite.
    fn hunt(
        &mut self,
        animal: &mut Animal,
        hunt: &mut Hunt,
        turn: &mut Duration,
        def: &AnimalDef,
    ) {
        let Some((prey, bite)) = self
            .hunters
            .iter()
            .find(|it| it.who == hunt.prey)
            .zip(def.bite)
        else {
            return;
        };
        let at = animal.own.pos;
        let way = prey.at.xz() - at.xz();
        let away = way.length();
        let ahead = way.normalize_or(DVec2::X);
        animal.act = AnimalAct::Stalk;
        if self.fires.is_near(at, Self::GLOW) {
            // Somebody has lit a fire. Nobody bites in its light.
            let speed = animal.run(def);
            self.steer(animal, -ahead, speed, def);
            return;
        }
        let recoils = self.now < animal.bites;
        if self.now < hunt.strikes || recoils {
            let ring = if recoils { Hunt::RECOIL } else { Hunt::RING };
            // Half of a pack goes around in the other direction.
            let side = if animal.own.born.to_bits() % 2 == 0 {
                ahead.perp()
            } else {
                -ahead.perp()
            };
            let pull = ((away - ring) / 4.).clamp(-1., 1.);
            let way = (side + ahead * pull).normalize_or(ahead);
            let speed = if away > ring + 6. || recoils {
                animal.run(def)
            } else {
                f64::from(def.speed.walk) * 1.6
            };
            if !self.steer(animal, way, speed, def) {
                animal.face(prey.at);
            }
            if self.rng.u8(..16) == 0 {
                self.voices.call(def, Call::Growl, at);
            }
            return;
        }
        let near =
            away <= Hunt::REACH && (prey.at.y - at.y).abs() <= Hunt::REACH_UP;
        if near && self.now >= *turn && self.sees(animal, def, prey.at) {
            tracing::debug!("a {} bit {}", def.code, hunt.prey);
            let assault = Assault::builder()
                .damage(bite.damage)
                .cause(bite.cause)
                .from(at)
                .now(self.now);
            self.bites.push((hunt.prey, assault.build()));
            animal.bites = self.now + Duration::from_secs_f32(bite.seconds);
            // It outlasts this prey, which the bite can kill.
            *turn = self.now + Hunt::TURN;
            hunt.bitten = self.now;
            animal.face(prey.at);
            animal.stay(AnimalAct::Attack);
            return;
        }
        if near {
            animal.face(prey.at);
            animal.body.wish = DVec2::ZERO;
            return;
        }
        let speed = animal.run(def);
        if !self.steer(animal, ahead, speed, def) {
            // Something keeps the pack away, such as a fire. It waits and watches.
            animal.face(prey.at);
        }
    }

    /// Take the free way that leads most nearly into a direction, and tell whether there
    /// is any.
    fn steer(
        &mut self,
        animal: &mut Animal,
        way: DVec2,
        speed: f64,
        def: &AnimalDef,
    ) -> bool {
        const TURNS: [f64; 8] = [0., 1., -1., 2., -2., 3., -3., 4.];
        let at = animal.own.pos;
        let flames = if def.bite.is_some() {
            self.fires.near(at, Self::GLOW + 6.).collect()
        } else {
            Vec::new()
        };
        let glow = |pos: DVec3| {
            flames
                .iter()
                .map(|it| it.distance(pos))
                .fold(f64::INFINITY, f64::min)
        };
        let here = glow(at);
        let mut way = way;
        if here < Self::GLOW
            && let Some(flame) = flames
                .iter()
                .min_by(|a, b| a.distance(at).total_cmp(&b.distance(at)))
        {
            // Somebody has lit a fire right here.
            way = (at - *flame).xz().normalize_or(way);
        }
        let [_, height] = def.body(animal.grown);
        let tall = height.ceil().max(1.) as i32;
        let blind =
            f64::from(animal.pace.think) * ServerPlugin::TICK.as_secs_f64();
        let ahead = (speed * blind).clamp(1., 4.);
        // Whoever has just run into something takes another way.
        let skipped = usize::from(animal.body.stuck);
        let side = if self.rng.bool() { 1. } else { -1. };
        let found = TURNS.into_iter().skip(skipped).find_map(|turn| {
            let angle = turn * side * std::f64::consts::FRAC_PI_4;
            let way = way.rotate(DVec2::from_angle(angle));
            let allowed = |pos: DVec3| {
                let there = glow(pos);
                there >= Self::GLOW || there > here
            };
            self.ground
                .is_free(at, way, ahead, tall, allowed)
                .then_some(way)
        });
        animal.body.wish = found.map_or(DVec2::ZERO, |way| way * speed);
        if let Some(way) = found {
            animal.face(at + DVec3::new(way.x, 0., way.y));
        }
        found.is_some()
    }
}
