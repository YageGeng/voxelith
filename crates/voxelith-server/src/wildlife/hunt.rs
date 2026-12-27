//! What weapons and knives do to animals.
use std::{sync::Arc, time::Duration};

use bevy::{
    ecs::system::SystemParam, math::DVec3, platform::collections::HashSet,
    prelude::*,
};
use bevy_replicon::prelude::*;
use voxelith_core::{
    AnimalDef, BlockPos, Call, DamageCause, Feat, HeldSlot, Individual, ItemId,
    ItemStack, Plight, Ray, ShapeBox, WeaponDef,
};
use voxelith_protocol::{AnimalAct, Carrying, Noise, Pat, PlayerPose};

use super::{
    Animal, Arms, Chore, Hunt, Leash, Mood, Threat, Voices, Wildlife,
    body::Body,
};
use crate::{
    PlayerInventory, PlayerVitals, WorldClock, deeds::Did, movement::Movement,
    session::Session, vitals::Assault, world::Registry,
};

/// What comes of an attempt to milk an animal.
pub(crate) enum Milking {
    /// So many full vessels, if there are as many empty ones.
    Milk(ItemStack),
    Kick(Assault),
}

/// Everything that a weapon can hit besides players.
#[derive(SystemParam)]
pub(crate) struct Prey<'w, 's> {
    commands: Commands<'w, 's>,
    wildlife: ResMut<'w, Wildlife>,
    animals: Query<'w, 's, (Entity, &'static mut Animal)>,
    registry: Res<'w, Registry>,
    clock: Res<'w, WorldClock>,
    deeds: MessageWriter<'w, Did>,
    pub(crate) voices: Voices<'w, 's>,
}

impl Prey<'_, '_> {
    /// The first hit on an animal that suspects nothing counts this many times.
    const AMBUSH: f32 = 2.;

    const KICK_TICKS: u32 = 12;

    /// Find the first animal on a line, alive or dead.
    fn first(&self, line: &Ray, alive: bool) -> Option<(f64, Entity)> {
        // No body is larger than this, so most animals need no closer look.
        let reach = line.max_dist + AnimalDef::RADIUS;
        self.animals
            .iter()
            .filter(|(_, animal)| animal.own.is_alive() == alive)
            .filter(|(_, animal)| {
                let away = animal.own.pos.distance_squared(line.origin);
                away <= reach * reach
            })
            .filter_map(|(entity, animal)| {
                let def = self.registry.0.animals.def(animal.pack.species)?;
                let body = def.bounds(animal.own.pos, animal.grown, !alive);
                Some((line.distance(&body)?, entity))
            })
            .min_by(|(a, _), (b, _)| a.total_cmp(b))
    }

    /// Find the first living animal on a line.
    pub(crate) fn target(&self, line: &Ray) -> Option<(f64, Entity)> {
        self.first(line, true)
    }

    /// Find the animal right in front of a player, dead or alive, unless a wall is before
    /// it.
    pub(crate) fn in_reach(
        &self,
        world: &Movement<'_>,
        sight: Ray,
        dead: bool,
    ) -> Option<Entity> {
        let sight = Ray {
            max_dist: WeaponDef::REACH,
            ..sight
        };
        let (max_dist, animal) = self.first(&sight, !dead)?;
        let wall = Ray { max_dist, ..sight }.cast(|pos, out| {
            if world.cell(pos).is_some() {
                world.collision_boxes(pos, out);
            } else {
                // Nobody can tell what is there.
                out.push(ShapeBox::FULL.to_aabb(pos));
            }
            pos
        });
        wall.is_none().then_some(animal)
    }

    /// Let players with empty hands reach out for the animals in front of them.
    pub(crate) fn receive(
        mut prey: Prey<'_, '_>,
        world: Movement<'_>,
        sessions: Query<'_, '_, &Session>,
        players: Query<
            '_,
            '_,
            (&PlayerPose, &PlayerInventory, &PlayerVitals),
            Without<Carrying>,
        >,
        mut requests: MessageReader<'_, '_, FromClient<Pat>>,
    ) {
        // A second hand in this tick would lift the same animal again.
        let mut busy = HashSet::new();
        for request in requests.read() {
            let ClientId::Client(client) = request.client_id else {
                continue;
            };
            let Ok(&Session { player, .. }) = sessions.get(client) else {
                continue;
            };
            let Ok((pose, inventory, state)) = players.get(player) else {
                continue;
            };
            let Pat { yaw, pitch } = request.message;
            let mut pose = *pose;
            (pose.yaw, pose.pitch) = (yaw, pitch);
            let bags = &inventory.inventory;
            let empty = [bags.main_hand(), HeldSlot::Offhand]
                .into_iter()
                .all(|hand| bags.held(hand).is_none());
            if !pose.is_finite()
                || !empty
                || state.vitals.dead.is_some()
                || !busy.insert(player)
            {
                tracing::debug!("rejected pat of {player}: no free hands");
                continue;
            }
            let sight = pose.ray(pose.look());
            let Some(animal) = prey.in_reach(&world, sight, false) else {
                continue;
            };
            match prey.pat(animal, player, bags.basket.is_some()) {
                Ok(Some(load)) => {
                    prey.commands.entity(player).insert(load);
                },
                Ok(None) => {},
                Err(reason) => {
                    tracing::debug!("rejected pat of {player}: {reason}");
                },
            }
        }
    }

    /// Tell which trap an animal sits in, whose walls stop no weapon.
    pub(crate) fn cage(&self, target: Entity) -> Option<BlockPos> {
        match self.animals.get(target).ok()?.1.own.plight {
            Plight::Trapped { trap, .. } => Some(trap),
            _ => None,
        }
    }

    /// Hit an animal, and let its whole herd know about it.
    pub(crate) fn strike(&mut self, target: Entity, who: Entity, damage: f32) {
        let Ok((_, mut animal)) = self.animals.get_mut(target) else {
            return;
        };
        let content = Arc::clone(&self.registry.0);
        let Some(def) = content.animals.def(animal.pack.species) else {
            return;
        };
        let at = animal.own.pos;
        let hunters = &self.wildlife.hunters;
        let from = hunters.iter().find(|it| it.who == who);
        let threat = Threat {
            who,
            at: from.map_or(at, |it| it.at),
        };
        let truce = self.wildlife.truce;
        let Some(pack) = animal.pack.find(&mut self.wildlife.columns) else {
            return;
        };
        let unaware = matches!(pack.mood, Mood::Calm) && animal.is_free();
        let damage = if animal.own.generation >= Individual::DOCILE {
            // It holds still for whoever has raised it.
            animal.own.health
        } else if unaware {
            damage * Self::AMBUSH
        } else {
            damage
        };
        animal.own.health = (animal.own.health - damage).max(0.);
        // It answers in this very tick.
        animal.rest = 0;
        let dead = animal.own.health <= 0.;
        pack.weak |= animal.is_weak(def);
        let now = self.clock.elapsed;
        let flees = def.bite.is_none() || truce;
        pack.mood = if flees || dead || pack.weak {
            let until = now + Mood::CALMING;
            Mood::Flee { threat, until }
        } else {
            let post = def.territory.is_some().then_some(at);
            Mood::Hunt(Hunt::revenge(pack.mood, who, now, post))
        };
        tracing::debug!(
            "{who} hit a {} for {damage}, unaware: {unaware}, dead: {dead}",
            def.code
        );
        if dead {
            pack.herd.lose_one();
            if let Some(leash) = animal.leash.take_if(|it| it.last) {
                self.wildlife.slipped.push(leash.holder);
            }
            animal.leash = None;
            if let Plight::Trapped { trap, .. } = animal.own.plight {
                self.wildlife.chores.push(Chore::Open(trap));
            }
            let since = self.clock.time().total_hours;
            animal.own.plight = Plight::Dead { since };
            animal.body = Body::default();
        }
        let call = if dead { Call::Death } else { Call::Hurt };
        self.voices.call(def, call, at);
        if unaware {
            self.deeds.write(Did {
                player: who,
                feat: Feat::Ambush,
            });
        }
    }

    /// Cut a carcass up, and return what is in it and where it lay.
    pub(crate) fn butcher(
        &mut self,
        carcass: Entity,
        who: Entity,
    ) -> Option<(DVec3, Vec<ItemStack>)> {
        let (_, animal) = self.animals.get(carcass).ok()?;
        let content = Arc::clone(&self.registry.0);
        let def: &AnimalDef = content.animals.def(animal.pack.species)?;
        let yields: Vec<_> = def
            .yields
            .iter()
            .filter_map(|it| {
                let count = it.amount(&animal.own, animal.grown);
                (count > 0)
                    .then(|| ItemStack::fresh(it.item, count, &content))?
            })
            .collect();
        let (at, id) = (animal.own.pos, animal.pack);
        // Somebody else can have finished in this very tick.
        if !id.find(&mut self.wildlife.columns)?.dismiss(carcass) {
            return None;
        }
        self.commands.entity(carcass).despawn();
        tracing::debug!("{who} cut up a {}: {yields:?}", def.code);
        self.deeds.write(Did {
            player: who,
            feat: Feat::Butcher,
        });
        Some((at, yields))
    }

    /// Tie an animal to the rope of a player, and tell whether that worked. One from the
    /// wild belongs to people from then on.
    pub(crate) fn tether(
        &mut self,
        target: Entity,
        who: Entity,
        last: bool,
    ) -> bool {
        // The last use of a rope is good for one animal.
        let busy = |it: &Leash| it.last && it.holder == who;
        let mut animals = self.animals.iter();
        if last && animals.any(|(_, it)| it.leash.as_ref().is_some_and(busy)) {
            return false;
        }
        let Ok((_, mut animal)) = self.animals.get_mut(target) else {
            return false;
        };
        let def = self.registry.0.animals.def(animal.pack.species);
        if !animal.is_free() || !def.is_some_and(AnimalDef::is_led) {
            return false;
        }
        // Nobody takes an animal off the rope of somebody else.
        if animal.leash.as_ref().is_some_and(|it| it.holder != who) {
            return false;
        }
        let hour = self.clock.time().total_hours;
        if !self.wildlife.rehome(target, &mut animal, hour) {
            return false;
        }
        let calm = animal.own.generation >= Individual::LED;
        let fight = self.clock.elapsed + Leash::FIGHT;
        let leash = Leash::builder()
            .holder(who)
            .until((!calm).then_some(fight))
            .last(last);
        animal.leash = Some(leash.build());
        animal.rest = 0;
        tracing::debug!("{who} leads {target}");
        self.deeds.write(Did {
            player: who,
            feat: Feat::Lead,
        });
        true
    }

    /// Let go of an animal that hangs on the rope of this player, and tell whether it did.
    pub(crate) fn untie(&mut self, target: Entity, who: Entity) -> bool {
        let Ok((_, mut animal)) = self.animals.get_mut(target) else {
            return false;
        };
        let Some(leash) = animal.leash.take_if(|it| it.holder == who) else {
            return false;
        };
        animal.eased = self.clock.elapsed + Leash::EASE;
        self.wildlife.slipped.extend(leash.last.then_some(who));
        true
    }

    /// Milk an animal into this kind of vessel. It gives nothing but a kick if it does not
    /// want to.
    pub(crate) fn milk(
        &mut self,
        target: Entity,
        who: Entity,
        vessel: ItemId,
    ) -> Option<Milking> {
        let content = Arc::clone(&self.registry.0);
        let (_, mut animal) = self.animals.get_mut(target).ok()?;
        let def = content.animals.def(animal.pack.species)?;
        let rules = def.husbandry.as_ref()?;
        let milk = rules.milk.filter(|milk| milk.vessel == vessel)?;
        let hour = self.clock.time().total_hours;
        if !animal.own.has_milk(def, hour) {
            return None;
        }
        let at = animal.own.pos;
        if self.wildlife.rng.f32() < animal.own.kicks() {
            tracing::debug!("a {} kicked {who}", def.code);
            // Long enough for everybody to see it.
            animal.stay(AnimalAct::Attack);
            animal.rest = Self::KICK_TICKS;
            self.voices.call(def, Call::Alarm, at);
            let kick = Assault::builder()
                .damage(rules.kick)
                .cause(DamageCause::Kick)
                .from(at)
                .now(self.clock.elapsed);
            return Some(Milking::Kick(kick.build()));
        }
        let count = animal.own.milk(def, hour);
        tracing::debug!("{who} milked a {}: {count}", def.code);
        self.voices.noise(Noise::Milking, at);
        self.deeds.write(Did {
            player: who,
            feat: Feat::Milk,
        });
        ItemStack::fresh(milk.filled, count, &content).map(Milking::Milk)
    }

    /// Stroke an animal that is at least half used to people, which makes it tamer once a
    /// day, or lift a small one into the basket of whoever has bred it for long.
    pub(crate) fn pat(
        &mut self,
        target: Entity,
        who: Entity,
        basket: bool,
    ) -> Result<Option<(Arms, Carrying)>, &'static str> {
        let content = Arc::clone(&self.registry.0);
        let hour = self.clock.time().total_hours;
        let Ok((_, mut animal)) = self.animals.get_mut(target) else {
            return Err("no animal");
        };
        let species = animal.pack.species;
        let def = content.animals.def(species).ok_or("no such animal")?;
        // Whoever leads it wants to keep it.
        let taken = animal.leash.as_ref().is_some_and(|it| it.holder != who);
        if taken || !animal.is_free() || !animal.own.pat(def, hour) {
            return Err("it does not want to be touched");
        }
        self.voices.call(def, Call::Idle, animal.own.pos);
        let seconds = def.cub_seconds(&animal.own, hour);
        let Some(seconds) = seconds.filter(|_| basket) else {
            return Ok(None);
        };
        let end = self.clock.elapsed + Duration::from_secs_f32(seconds);
        let own = animal.own;
        let load = Arms::hold(species, own, &content, (hour, end));
        let load = load.ok_or("nobody can carry it")?;
        let pack = animal.pack.find(&mut self.wildlife.columns);
        if !pack.is_some_and(|pack| pack.dismiss(target)) {
            return Err("somebody else has it");
        }
        self.commands.entity(target).despawn();
        tracing::debug!("{who} lifted a young {}", def.code);
        Ok(Some(load))
    }

    /// Tell whether this player crouches and really moves that slowly.
    pub(crate) fn is_low(&self, player: Entity) -> bool {
        self.wildlife.is_low(player)
    }

    /// Let something else be heard where it happens.
    pub(crate) fn noise(&mut self, noise: Noise, at: DVec3) {
        self.voices.noise(noise, at);
    }
}
