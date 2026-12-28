//! What friendly hands do to animals: stroke, lift, lead and milk them.
use std::{sync::Arc, time::Duration};

use bevy::{platform::collections::HashSet, prelude::*};
use bevy_replicon::prelude::*;
use voxelith_core::{
    AnimalDef, Call, DamageCause, Feat, Individual, ItemId, ItemStack,
};
use voxelith_protocol::{AnimalAct, Carrying, Noise, Pat, PlayerPose};

use super::{Arms, Beasts, Leash};
use crate::{
    PlayerInventory, PlayerVitals, deeds::Did, movement::Movement,
    session::Session, vitals::Assault,
};

/// What comes of an attempt to milk an animal.
pub(crate) enum Milking {
    /// So many full vessels, if there are as many empty ones.
    Milk(ItemStack),
    Kick(Assault),
}

impl Beasts<'_, '_> {
    /// Nobody sees a kick that is over sooner than this.
    const KICK_TICKS: u32 = 12;

    /// Let players with empty hands reach out for the animals in front of them.
    pub(crate) fn receive(
        mut beasts: Beasts<'_, '_>,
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
            if !pose.is_finite()
                || !bags.is_empty_handed()
                || state.vitals.dead.is_some()
                || !busy.insert(player)
            {
                tracing::debug!("rejected pat of {player}: no free hands");
                continue;
            }
            let sight = pose.ray(pose.look());
            let Some(animal) = beasts.in_reach(&world, sight, false) else {
                continue;
            };
            match beasts.pat(animal, player, bags.basket.is_some()) {
                Ok(Some(load)) => {
                    beasts.commands.entity(player).insert(load);
                },
                Ok(None) => {},
                Err(reason) => {
                    tracing::debug!("rejected pat of {player}: {reason}");
                },
            }
        }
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
        animal.idle_ticks = 0;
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
            animal.stay(AnimalAct::Attack);
            animal.idle_ticks = Self::KICK_TICKS;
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
}
