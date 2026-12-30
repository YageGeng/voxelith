//! What friendly hands do to animals: stroke, lift, lead, milk and shear them.
use std::{sync::Arc, time::Duration};

use bevy::{platform::collections::HashSet, prelude::*};
use voxelith_core::{
    AnimalDef, Call, DamageCause, Feat, Force, Individual, Inventory, ItemId,
    ItemStack,
};
use voxelith_protocol::{AnimalAct, Carrying, Noise, Pat, PlayerPose};

use super::{Animal, Arms, Beasts, Leash};
use crate::{
    DropSpawn, PlayerInventory, PlayerVitals,
    budget::{Request, Requests},
    edits::Reach,
    vitals::Assault,
    world::Terrain,
};

/// What comes of an attempt to milk or shear an animal.
pub(crate) enum Handout {
    /// Wool, or so many full vessels if there are as many empty ones.
    Gift(ItemStack),
    Kick(Assault),
}

impl Beasts<'_, '_> {
    /// Hooves are no weapons, so any armor helps against them.
    const KICK_LEVEL: u8 = 1;
    /// Nobody sees a kick that is over sooner than this.
    const KICK_TICKS: u32 = 12;

    /// Let players with empty hands reach out for the animals in front of them.
    pub(crate) fn receive(
        mut beasts: Beasts<'_, '_>,
        world: Terrain<'_>,
        mut players: Query<
            '_,
            '_,
            (
                &PlayerPose,
                &mut PlayerInventory,
                &PlayerVitals,
                Has<Carrying>,
            ),
        >,
        mut requests: Requests<'_, '_, Pat>,
    ) {
        // A second hand in this tick would lift the same animal again.
        let mut busy = HashSet::new();
        for Request {
            player, message, ..
        } in requests.read()
        {
            let Ok((pose, mut inventory, state, carries)) =
                players.get_mut(player)
            else {
                continue;
            };
            let bags = &inventory.inventory;
            let hands = Reach::free_hand(state, carries).and_then(|()| {
                let free = bags.is_empty_handed() && busy.insert(player);
                free.then_some(()).ok_or("no free hands")
            });
            let basket = bags.basket.is_some();
            let pose = pose.turned(message.yaw, message.pitch);
            let pose = pose.ok_or(Reach::BLIND);
            let done = hands.and(pose).and_then(|pose| {
                let sight = pose.ray(pose.look());
                match beasts.in_reach(&world, sight, false) {
                    Some(animal) if message.bell => {
                        let bell = beasts.unhang(animal, player)?;
                        let content = world.content();
                        if let Some(rest) = inventory.give(bell, content) {
                            let drop = DropSpawn::at_feet(&pose, rest);
                            let Beasts { reports, drops, .. } = &mut beasts;
                            reports.overflow(drops, player, drop);
                        }
                        Ok(None)
                    },
                    Some(animal) => beasts.pat(animal, player, basket),
                    // Somebody else can have led it away just now.
                    None => Ok(None),
                }
            });
            match done {
                Ok(Some(load)) => {
                    beasts.commands.entity(player).insert(load);
                },
                Ok(None) => {},
                Err(reason) => {
                    beasts.reports.refuse(player, "pat", None, reason);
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
        self.reports.did(who, Feat::Lead);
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
        animal.own.settle();
        self.wildlife.slipped.extend(leash.last.then_some(who));
        true
    }

    /// Lend a living animal that is not in a trap and that nobody else leads.
    fn own(
        &mut self,
        target: Entity,
        who: Entity,
    ) -> Result<Mut<'_, Animal>, &'static str> {
        let (_, animal) =
            self.animals.get_mut(target).map_err(|_gone| "no animal")?;
        if !animal.allows(who) {
            return Err("it belongs to somebody else or is not free");
        }
        Ok(animal)
    }

    /// Tell whether an animal hangs on a rope that this player with these things still holds.
    ///
    /// Animals notice a lost rope only when they move, which comes after all work of a tick.
    /// So whatever needs the rope asks here, both while it goes on and before it takes effect.
    fn leads(&self, who: Entity, bags: &Inventory, animal: &Animal) -> bool {
        animal.leash.as_ref().is_some_and(|it| {
            it.holder == who && !it.is_fought_off(self.clock.elapsed)
        }) && bags.holds_rope(&self.registry.0.items)
    }

    /// Hang a bell on an animal that belongs to people, which stays around this place from
    /// then on. One from the wild only belongs to whoever still leads it.
    pub(crate) fn hang(
        &mut self,
        target: Entity,
        (who, bags): (Entity, &Inventory),
        bell: ItemId,
    ) -> Result<(), &'static str> {
        let content = Arc::clone(&self.registry.0);
        let led = self.animals.get(target);
        let led = led.is_ok_and(|(_, it)| self.leads(who, bags, it));
        let mut animal = self.own(target, who)?;
        let def = content.animals.def(animal.pack.species);
        if def.and_then(AnimalDef::bell) != Some(bell) {
            return Err("this is no bell for it");
        }
        if animal.own.bell.is_some()
            || !Individual::is_owned(animal.own.generation, led)
        {
            return Err("it has one already or belongs to nobody");
        }
        let at = animal.own.pos;
        animal.own.bell = Some(at);
        tracing::debug!("{who} hung a bell on {target}");
        self.voices.noise(Noise::Bell, at);
        // Everybody sees it at once instead of with the next roll call.
        self.wildlife.arrived = true;
        Ok(())
    }

    /// Take the bell off an animal, and tell which one that was.
    pub(crate) fn unhang(
        &mut self,
        target: Entity,
        who: Entity,
    ) -> Result<ItemId, &'static str> {
        let content = Arc::clone(&self.registry.0);
        let mut animal = self.own(target, who)?;
        let def = content.animals.def(animal.pack.species);
        let bell = def.and_then(AnimalDef::bell).ok_or("it wears none")?;
        let at = animal.own.pos;
        animal.own.bell.take().ok_or("it wears none")?;
        tracing::debug!("{who} took the bell off {target}");
        self.voices.noise(Noise::Bell, at);
        self.wildlife.arrived = true;
        Ok(bell)
    }

    /// Milk an animal into this kind of vessel. It gives nothing but a kick if it does not
    /// want to.
    pub(crate) fn milk(
        &mut self,
        target: Entity,
        who: Entity,
        vessel: ItemId,
    ) -> Option<Handout> {
        let content = Arc::clone(&self.registry.0);
        let (_, animal) = self.animals.get(target).ok()?;
        let def = content.animals.def(animal.pack.species)?;
        let milk = def.husbandry.as_ref()?.milk;
        let milk = milk.filter(|milk| milk.vessel == vessel)?;
        let hour = self.clock.time().total_hours;
        if !animal.own.has_milk(def, hour) {
            return None;
        }
        if let Some(kick) = self.provoke(target, who, def) {
            return Some(Handout::Kick(kick));
        }
        let (_, mut animal) = self.animals.get_mut(target).ok()?;
        let at = animal.own.pos;
        let count = animal.own.milk(def, hour);
        tracing::debug!("{who} milked a {}: {count}", def.code);
        self.voices.noise(Noise::Milking, at);
        self.reports.did(who, Feat::Milk);
        ItemStack::fresh(milk.filled, count, &content).map(Handout::Gift)
    }

    /// Find out whether an animal kicks whoever wants something from it, which wild ones do
    /// more often.
    fn provoke(
        &mut self,
        target: Entity,
        who: Entity,
        def: &AnimalDef,
    ) -> Option<Assault> {
        let (_, mut animal) = self.animals.get_mut(target).ok()?;
        if self.wildlife.rng.f32() >= animal.own.kicks() {
            return None;
        }
        tracing::debug!("a {} kicked {who}", def.code);
        animal.stay(AnimalAct::Attack);
        animal.idle_ticks = Self::KICK_TICKS;
        let at = animal.own.pos;
        self.voices.call(def, Call::Alarm, at);
        let kick = Assault::builder()
            .force(Force {
                damage: def.husbandry.as_ref()?.kick,
                level: Self::KICK_LEVEL,
            })
            .cause(DamageCause::Kick)
            .from(at)
            .now(self.clock.elapsed);
        Some(kick.build())
    }

    /// Tell whether somebody with these things can shear an animal. One that only belongs to
    /// them by the rope does so for as long as the rope holds.
    pub(crate) fn can_shear(
        &self,
        target: Entity,
        who: Entity,
        bags: &Inventory,
    ) -> bool {
        let content = &self.registry.0;
        let Ok((_, animal)) = self.animals.get(target) else {
            return false;
        };
        let Some(def) = content.animals.def(animal.pack.species) else {
            return false;
        };
        let led = self.leads(who, bags, animal);
        let hour = self.clock.time().total_hours;
        animal.allows(who) && animal.own.can_shear(def, hour, led)
    }

    /// Take the wool off an animal with these things. It gives nothing but a kick if it does
    /// not want to.
    pub(crate) fn shear(
        &mut self,
        target: Entity,
        who: Entity,
        bags: &Inventory,
    ) -> Result<Handout, &'static str> {
        // No animal kicks for what it does not have.
        if !self.can_shear(target, who, bags) {
            return Err("it has no wool for this player");
        }
        let content = Arc::clone(&self.registry.0);
        let hour = self.clock.time().total_hours;
        let animal = self.own(target, who)?;
        let def = content.animals.def(animal.pack.species);
        let def = def.ok_or("no such animal")?;
        let kept = def.husbandry.as_ref().and_then(|it| it.wool);
        let wool = kept.ok_or("it has no wool")?;
        if let Some(kick) = self.provoke(target, who, def) {
            return Ok(Handout::Kick(kick));
        }
        let mut animal = self.own(target, who)?;
        let at = animal.own.pos;
        let count = animal.own.shear(def, hour);
        tracing::debug!("{who} sheared a {}: {count}", def.code);
        self.voices.noise(Noise::Shearing, at);
        // Everybody sees it at once instead of with the next roll call.
        self.wildlife.arrived = true;
        let wool = ItemStack::fresh(wool.item, count, &content);
        wool.map(Handout::Gift).ok_or("no such wool")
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
        // Whoever leads it wants to keep it.
        let mut animal = self.own(target, who)?;
        let pack = animal.pack;
        let species = pack.species;
        let def = content.animals.def(species).ok_or("no such animal")?;
        if !animal.own.pat(def, hour) {
            return Err("it does not want to be touched");
        }
        let own = animal.own;
        self.voices.call(def, Call::Idle, own.pos);
        let seconds = def.cub_seconds(&own, hour);
        let Some(seconds) = seconds.filter(|_| basket) else {
            return Ok(None);
        };
        let end = self.clock.elapsed + Duration::from_secs_f32(seconds);
        let load = Arms::hold(species, own, &content, (hour, end));
        let load = load.ok_or("nobody can carry it")?;
        let pack = pack.find(&mut self.wildlife.columns);
        if !pack.is_some_and(|pack| pack.dismiss(target)) {
            return Err("somebody else has it");
        }
        self.commands.entity(target).despawn();
        tracing::debug!("{who} lifted a young {}", def.code);
        Ok(Some(load))
    }
}
