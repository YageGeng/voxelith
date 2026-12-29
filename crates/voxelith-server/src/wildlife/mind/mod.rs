//! What animals notice, and what they do about it.
mod errand;
mod mood;

pub(super) use errand::Errand;
pub(super) use mood::{Hunt, Mood, Threat};

use std::{sync::Arc, time::Duration};

use bevy::{
    ecs::system::SystemParam,
    math::{DVec2, DVec3},
    platform::collections::HashSet,
    prelude::*,
};
use typed_builder::TypedBuilder;
use voxelith_core::{
    AnimalDef, BlockPos, Call, Content, DamageCause, Force, Habit, Night,
    Plight, Predator,
};
use voxelith_protocol::{AnimalAct, AnimalPose, Noise, PlayerPose};

use super::{
    Animal, Chore, Chores, Hunter, Land, Leash, Pace, Pack, Stray, Voices,
    Wildlife, body::Ground,
};
use crate::{
    PlayerInventory, PlayerVitals, ServerPlugin, WorldClock, fire::Fires,
    movement::Gait, views::Locale, vitals::Assault, world::Terrain,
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
            &'static Gait,
        ),
    >,
    world: Terrain<'w>,
    clock: Res<'w, WorldClock>,
    fires: Res<'w, Fires>,
    voices: Voices<'w, 's>,
}

/// What animals have caused that takes more than their own mind to carry out.
#[derive(Default)]
struct Aftermath {
    /// Who was bitten in this tick.
    bites: Vec<(Entity, Assault)>,
    /// Animals that somebody has led out of the column of their herd.
    led: Vec<Entity>,
    /// Those that have walked into a trap.
    caught: Vec<Stray>,
}

/// The surroundings of one thought. Everything here is the same for all animals of a tick.
#[derive(TypedBuilder)]
struct Thought<'a, 'w, 's> {
    content: &'a Content,
    world: &'a Terrain<'w>,
    ground: Ground<'a>,
    fires: &'a Fires,
    hunters: &'a [Hunter],
    clock: &'a WorldClock,
    now: Duration,
    hour: f64,
    night: bool,
    /// Wolves only howl in the first night of a world.
    truce: bool,
    chores: &'a mut Chores,
    /// Where no trap can keep anybody, see [`Wildlife`].
    sealed: &'a HashSet<IVec2>,
    rng: &'a mut fastrand::Rng,
    voices: &'a mut Voices<'w, 's>,
    bites: &'a mut Vec<(Entity, Assault)>,
    /// Whose last rope has lost an animal in this tick.
    slipped: &'a mut Vec<Entity>,
}

impl Minds<'_, '_> {
    /// Herds that are up to something think about it as a whole every so many ticks.
    const REVIEW: u32 = 5;

    /// Let every awake animal think and move, each at the pace of its distance.
    pub(crate) fn live(mut minds: Minds<'_, '_>, mut tick: Local<'_, u32>) {
        *tick = tick.wrapping_add(1);
        let content = Arc::clone(minds.world.shared());
        let aftermath = minds.pass(*tick, &content);
        minds.settle(aftermath, &content);
    }

    /// Think and move for one tick, and collect what comes of it.
    fn pass(&mut self, tick: u32, content: &Content) -> Aftermath {
        let Wildlife {
            columns,
            sealed,
            hunters,
            chores,
            treads,
            rng,
            truce,
            slipped,
            ..
        } = &mut *self.wildlife;
        let time = self.clock.time();
        let world = &self.world;
        let ground = Ground {
            chunks: world.chunks(),
            treads,
        };
        let mut aftermath = Aftermath::default();
        let mut thought = Thought::builder()
            .content(content)
            .world(world)
            .ground(ground)
            .fires(&self.fires)
            .hunters(hunters)
            .clock(&self.clock)
            .now(self.clock.elapsed)
            .hour(time.total_hours)
            .night(Night::contains(time.hour()))
            .truce(*truce)
            .chores(chores)
            .sealed(sealed)
            .rng(rng)
            .voices(&mut self.voices)
            .bites(&mut aftermath.bites)
            .slipped(slipped)
            .build();
        if tick.is_multiple_of(Self::REVIEW) {
            let animals = self.animals.as_readonly();
            let packs = columns.values_mut().flat_map(|it| &mut it.list);
            for pack in packs.filter(|pack| pack.awake) {
                let def = pack.herd.def(content);
                let members = std::mem::take(&mut pack.members);
                let there =
                    animals.iter_many(&members).flatten().map(|(_, it, ..)| it);
                thought.review(pack, def, there);
                pack.members = members;
            }
        }
        for (entity, mut animal, mut pose, mut act, locale) in &mut self.animals
        {
            let animal = &mut *animal;
            let Some(def) = content.animals.def(animal.pack.species) else {
                continue;
            };
            if let Some(ticks) = animal.idle_ticks.checked_sub(1) {
                animal.idle_ticks = ticks;
            } else {
                if let Some(pack) = animal.pack.find(columns) {
                    let free = animal.is_free();
                    thought.think(animal, pack, def);
                    if free
                        && animal.own.trap().is_some()
                        && pack.dismiss(entity)
                    {
                        // It belongs to the trap now, and is lost to the wild like one
                        // that was shot.
                        pack.herd.lose_one();
                        aftermath.caught.push(Stray {
                            species: animal.pack.species,
                            own: animal.own,
                            from: None,
                        });
                        self.commands.entity(entity).despawn();
                        continue;
                    }
                }
                // One on a rope has to turn at every cell of the trail, however fast it runs.
                animal.idle_ticks = match animal.leash {
                    Some(_) => 0,
                    None => animal.pace.think - 1,
                };
                // It lives wherever somebody leads it, or its herd would fall asleep.
                let column = BlockPos::from(animal.own.pos).column();
                if animal.leash.is_some() && animal.pack.column != column {
                    aftermath.led.push(entity);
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
                let new = Locale::of(animal.own.pos);
                if *locale != new {
                    self.commands.entity(entity).insert(new);
                }
            }
        }
        aftermath
    }

    /// Carry out what the animals have caused.
    fn settle(&mut self, aftermath: Aftermath, content: &Content) {
        for (quarry, blow) in aftermath.bites {
            if let Ok((pose, mut inventory, mut state, gait)) =
                self.players.get_mut(quarry)
            {
                let body = (pose, gait.is_low());
                state.take(&blow, body, &mut inventory, content);
            }
        }
        for holder in std::mem::take(&mut self.wildlife.slipped) {
            if let Ok((_, mut inventory, ..)) = self.players.get_mut(holder) {
                inventory.break_rope(content);
            }
        }
        let hour = self.clock.time().total_hours;
        for entity in aftermath.led {
            if let Ok((_, mut animal, ..)) = self.animals.get_mut(entity) {
                self.wildlife.rehome(entity, &mut animal, hour);
            }
        }
        for stray in aftermath.caught {
            let land = Land {
                content,
                clock: &self.clock,
            };
            self.wildlife.lock_up(stray, land);
        }
    }
}

/// The flames around an animal that is afraid of them.
#[derive(Default)]
struct Flames {
    /// How far away it stays.
    glow: f64,
    places: Vec<DVec3>,
}

impl Flames {
    /// Measure how far away the next one is.
    fn distance(&self, at: DVec3) -> f64 {
        let all = self.places.iter().map(|it| it.distance(at));
        all.fold(f64::INFINITY, f64::min)
    }

    /// Tell which way leads out of the light of the nearest one, if that is too near.
    fn way_out(&self, at: DVec3) -> Option<DVec2> {
        let nearest = self
            .places
            .iter()
            .min_by(|a, b| a.distance(at).total_cmp(&b.distance(at)))?;
        let away = (at - *nearest).xz();
        (nearest.distance(at) < self.glow).then_some(away)
    }
}

/// How bodies behave while they bite.
impl Hunt {
    /// Two wolves never bite at the same moment.
    const TURN: Duration = Duration::from_millis(750);
    /// Whoever has just bitten steps back this far.
    const RECOIL: f64 = 4.;
    /// Whoever is farther than this outside of the circle runs back to it.
    const LAG: f64 = 6.;
    /// The reach of the teeth, on the level and up.
    const REACH: f64 = 1.7;
    const REACH_UP: f64 = 1.3;
}

impl Thought<'_, '_, '_> {
    /// How much faster than a walk an animal trots, on a rope or around its prey.
    const TROT: f64 = 1.6;
    /// Flames this much beyond the reach of their light still count on the way.
    const FORESIGHT: f64 = 6.;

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
        if self.is_held(animal, pack, def) {
            return;
        }
        if self.follow(animal, pack, def) {
            animal.errand = None;
        } else {
            self.feel(animal, pack, def);
            self.act(animal, pack, def);
        }
        self.ring(animal);
        animal.body.stuck = false;
    }

    /// Let the bell on its neck be heard while an animal walks.
    fn ring(&mut self, animal: &mut Animal) {
        /// The seconds between two sounds of one bell.
        const PAUSE: [f32; 2] = [1.2, 2.4];
        if animal.own.bell.is_none()
            || animal.body.wish == DVec2::ZERO
            || self.now < animal.rings
        {
            return;
        }
        let [least, most] = PAUSE;
        let pause = least + (most - least) * self.rng.f32();
        animal.rings = self.now + Duration::from_secs_f32(pause);
        self.voices.noise(Noise::Bell, animal.own.pos);
    }

    /// Keep an animal where it is because it is dead or in a trap. One whose time in there
    /// is over gets out instead.
    fn is_held(
        &mut self,
        animal: &mut Animal,
        pack: &Pack,
        def: &AnimalDef,
    ) -> bool {
        let (trap, until) = match animal.own.plight {
            Plight::Free => return false,
            Plight::Dead { .. } => {
                animal.stay(AnimalAct::Dead);
                return true;
            },
            Plight::Trapped { trap, until } => (trap, until),
        };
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
            return true;
        }
        if holds {
            self.chores.push(Chore::Open(trap));
        }
        tracing::debug!("a {} got out of {trap:?}", def.code);
        let season = Wildlife::season(self.clock, pack.herd.home);
        animal.own.get_out(def, self.hour, season);
        false
    }

    /// Do what the mood of the herd asks for.
    fn act(&mut self, animal: &mut Animal, pack: &mut Pack, def: &AnimalDef) {
        if pack.dormant && matches!(pack.mood, Mood::Calm) {
            animal.errand = None;
            animal.stay(AnimalAct::Rest);
            return;
        }
        match pack.mood {
            // Not even the others in the pen scare whoever has just come off a rope.
            _ if self.now < animal.eased => self.potter(animal, pack, def),
            Mood::Calm => self.potter(animal, pack, def),
            // Kept animals can be far apart, and not all of them are as shy as their mothers.
            Mood::Alert { threat, .. } | Mood::Flee { threat, .. }
                if !animal.pack.wild && !animal.minds(def, threat.at) =>
            {
                self.potter(animal, pack, def);
            },
            Mood::Alert { threat, .. } | Mood::Warn { threat, .. } => {
                animal.errand = None;
                animal.face(threat.at);
                animal.stay(AnimalAct::Alert);
            },
            Mood::Flee { threat, .. } => {
                animal.errand = None;
                let away = animal.own.pos.xz() - threat.at.xz();
                // They spread a little, so a herd does not run as one block. One that comes
                // right out of the arms of somebody runs where it looks.
                let bend = DVec2::from_angle(self.rng.f64() - 0.5);
                let way = away.normalize_or(animal.sight()).rotate(bend);
                let speed = animal.run(def);
                let flames = self.flames(animal, def);
                self.steer(animal, way, speed, def, &flames);
                animal.act = AnimalAct::Flee;
            },
            Mood::Hunt(ref mut hunt) => {
                animal.errand = None;
                self.hunt(animal, hunt, &mut pack.turn, def);
            },
        }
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
            animal.own.settle();
            if free {
                self.voices.call(def, Call::Alarm, animal.own.pos);
                let at = animal.own.pos;
                pack.scare(Threat { who, at }, self.now);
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
        // Only at its best an animal keeps up with a walk.
        let speed = if away > Leash::TIGHT {
            f64::from(def.speed.run)
        } else {
            f64::from(def.speed.walk) * Self::TROT
        };
        // Where a player came through, an animal does as well.
        let way = next - animal.own.pos.xz();
        animal.body.wish = way.normalize_or_zero() * speed;
        animal.face(DVec3::new(next.x, 0., next.y));
        animal.act = AnimalAct::Idle;
        true
    }

    /// Go after the quarry: circle it first, and then take turns to bite.
    fn hunt(
        &mut self,
        animal: &mut Animal,
        hunt: &mut Hunt,
        turn: &mut Duration,
        def: &AnimalDef,
    ) {
        let mut hunters = self.hunters.iter();
        let found = hunters.find(|it| it.who == hunt.quarry);
        let Some((&Hunter { at: quarry, .. }, predator)) =
            found.zip(def.predator)
        else {
            return;
        };
        let at = animal.own.pos;
        let way = quarry.xz() - at.xz();
        let ahead = way.normalize_or(animal.sight());
        animal.act = AnimalAct::Stalk;
        let flames = self.flames(animal, def);
        if flames.way_out(at).is_some() {
            // Somebody has lit a fire. Nobody bites in its light.
            let speed = animal.run(def);
            self.steer(animal, -ahead, speed, def, &flames);
            return;
        }
        if self.now < animal.bite_ready || self.now < hunt.strikes {
            self.circle(animal, quarry, &predator, def, &flames);
            return;
        }
        let near = way.length() <= Hunt::REACH
            && (quarry.y - at.y).abs() <= Hunt::REACH_UP;
        if near && self.now >= *turn && self.sees(animal, def, quarry) {
            tracing::debug!("a {} bit {}", def.code, hunt.quarry);
            let assault = Assault::builder()
                .force(Force {
                    damage: predator.damage,
                    level: predator.level,
                })
                .cause(DamageCause::Bite(Arc::clone(&def.code)))
                .from(at)
                .now(self.now);
            self.bites.push((hunt.quarry, assault.build()));
            animal.bite_ready = self.now + predator.pause();
            // It outlasts this quarry, which the bite can kill.
            *turn = self.now + Hunt::TURN;
            hunt.bitten = self.now;
            animal.face(quarry);
            animal.stay(AnimalAct::Attack);
            return;
        }
        if near {
            animal.face(quarry);
            animal.body.wish = DVec2::ZERO;
            return;
        }
        let speed = animal.run(def);
        if !self.steer(animal, ahead, speed, def, &flames) {
            // Something keeps the pack away, such as a fire. It waits and watches.
            animal.face(quarry);
        }
    }

    /// Walk around the quarry, or step back from it after a bite.
    fn circle(
        &mut self,
        animal: &mut Animal,
        quarry: DVec3,
        predator: &Predator,
        def: &AnimalDef,
        flames: &Flames,
    ) {
        let at = animal.own.pos;
        let way = quarry.xz() - at.xz();
        let ahead = way.normalize_or(animal.sight());
        let recoils = self.now < animal.bite_ready;
        let ring = match predator.habit {
            Habit::Prowl(prowl) if !recoils => prowl.ring,
            _ => Hunt::RECOIL,
        };
        // Half of a pack goes around in the other direction.
        let side = if animal.own.born.to_bits() % 2 == 0 {
            ahead.perp()
        } else {
            -ahead.perp()
        };
        let pull = ((way.length() - ring) / 4.).clamp(-1., 1.);
        let speed = if way.length() > ring + Hunt::LAG || recoils {
            animal.run(def)
        } else {
            f64::from(def.speed.walk) * Self::TROT
        };
        let way = (side + ahead * pull).normalize_or(ahead);
        if !self.steer(animal, way, speed, def, flames) {
            animal.face(quarry);
        }
        if self.rng.u8(..16) == 0 {
            self.voices.call(def, Call::Growl, at);
        }
    }

    /// Look for the flames that matter to an animal, once for each of its thoughts.
    fn flames(&self, animal: &Animal, def: &AnimalDef) -> Flames {
        let Some(glow) = def.shuns_fire else {
            return Flames::default();
        };
        let places = self.fires.near(animal.own.pos, glow + Self::FORESIGHT);
        Flames {
            glow,
            places: places.collect(),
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
        flames: &Flames,
    ) -> bool {
        const TURNS: [f64; 8] = [0., 1., -1., 2., -2., 3., -3., 4.];
        let at = animal.own.pos;
        let here = flames.distance(at);
        // Somebody may have lit a fire right here.
        let out = flames.way_out(at);
        let way = out.map_or(way, |out| out.normalize_or(way));
        let tall = Ground::headroom(def, animal.grown);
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
                let there = flames.distance(pos);
                there >= flames.glow || there > here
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
