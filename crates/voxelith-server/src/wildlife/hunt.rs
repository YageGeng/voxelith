//! What weapons and knives do to animals.
use std::sync::Arc;

use bevy::{ecs::system::SystemParam, math::DVec3, prelude::*};
use voxelith_core::{AnimalDef, BlockPos, Call, Feat, ItemStack, Plight, Ray};
use voxelith_protocol::Noise;

use super::{Animal, Chore, Hunt, Mood, Threat, Voices, Wildlife, body::Body};
use crate::{WorldClock, deeds::Did, world::Registry};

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

    /// Find the first carcass on a line.
    pub(crate) fn carcass(&self, line: &Ray) -> Option<(f64, Entity)> {
        self.first(line, false)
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
        let damage = damage * if unaware { Self::AMBUSH } else { 1. };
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
            Mood::Hunt(Hunt::revenge(pack.mood, who, now))
        };
        tracing::debug!(
            "{who} hit a {} for {damage}, unaware: {unaware}, dead: {dead}",
            def.code
        );
        if dead {
            pack.herd.lose_one();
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

    /// Let something else be heard where it happens.
    pub(crate) fn noise(&mut self, noise: Noise, at: DVec3) {
        self.voices.noise(noise, at);
    }
}
