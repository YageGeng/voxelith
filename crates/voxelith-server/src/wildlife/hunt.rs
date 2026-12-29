//! What weapons and knives do to animals.
use std::sync::Arc;

use bevy::{ecs::system::SystemParam, math::DVec3, prelude::*};
use voxelith_core::{
    AnimalBook, AnimalDef, BlockPos, Call, Feat, Individual, ItemStack, Plight,
    Ray, WeaponDef,
};
use voxelith_protocol::Noise;

use super::{Animal, Chore, Hunt, Mood, Threat, Voices, Wildlife, body::Body};
use crate::{
    DropSpawn, WorldClock,
    reports::Reports,
    world::{Registry, Terrain},
};

/// Everything that a weapon can hit besides players.
#[derive(SystemParam)]
pub(crate) struct Beasts<'w, 's> {
    pub(super) commands: Commands<'w, 's>,
    pub(super) wildlife: ResMut<'w, Wildlife>,
    pub(super) animals: Query<'w, 's, (Entity, &'static mut Animal)>,
    pub(super) registry: Res<'w, Registry>,
    pub(super) clock: Res<'w, WorldClock>,
    /// The only way to tell about anything in a system that also reaches for animals.
    pub(crate) reports: Reports<'w>,
    /// Likewise the only way for things to the ground.
    pub(crate) drops: MessageWriter<'w, DropSpawn>,
    pub(super) voices: Voices<'w, 's>,
}

impl Animal {
    /// Find the first of some animals on a line, alive or dead.
    pub(super) fn first<'a>(
        animals: impl Iterator<Item = (Entity, &'a Self)>,
        book: &AnimalBook,
        line: &Ray,
        alive: bool,
    ) -> Option<(f64, Entity)> {
        // No body is larger than this, so most animals need no closer look.
        let reach = line.max_dist + AnimalDef::RADIUS;
        animals
            .filter(|(_, animal)| animal.own.is_alive() == alive)
            .filter(|(_, animal)| {
                let away = animal.own.pos.distance_squared(line.origin);
                away <= reach * reach
            })
            .filter_map(|(entity, animal)| {
                let def = book.def(animal.pack.species)?;
                let body = def.bounds(animal.own.pos, animal.grown, !alive);
                Some((line.distance(&body)?, entity))
            })
            .min_by(|(a, _), (b, _)| a.total_cmp(b))
    }
}

impl Beasts<'_, '_> {
    /// The first hit on an animal that suspects nothing counts this many times.
    const AMBUSH: f32 = 2.;

    /// Find the first animal on a line, alive or dead.
    fn first(&self, line: &Ray, alive: bool) -> Option<(f64, Entity)> {
        let animals = self.animals.iter();
        Animal::first(animals, &self.registry.0.animals, line, alive)
    }

    /// Find the first living animal on a line.
    pub(crate) fn target(&self, line: &Ray) -> Option<(f64, Entity)> {
        self.first(line, true)
    }

    /// Find the animal right in front of a player, dead or alive, unless a wall is before
    /// it.
    pub(crate) fn in_reach(
        &self,
        world: &Terrain<'_>,
        sight: Ray,
        dead: bool,
    ) -> Option<Entity> {
        let sight = Ray {
            max_dist: WeaponDef::REACH,
            ..sight
        };
        let (max_dist, animal) = self.first(&sight, !dead)?;
        let wall = world.wall(&Ray { max_dist, ..sight });
        wall.is_none().then_some(animal)
    }

    /// Tell which trap an animal sits in, whose walls stop no weapon.
    pub(crate) fn cage(&self, target: Entity) -> Option<BlockPos> {
        self.animals.get(target).ok()?.1.own.trap()
    }

    /// Hit an animal, and let its whole herd know about it.
    pub(crate) fn strike(&mut self, target: Entity, who: Entity, damage: f32) {
        let Ok((_, mut animal)) = self.animals.get_mut(target) else {
            return;
        };
        if !animal.own.is_alive() {
            tracing::debug!("{who} hit {target}, which is dead already");
            return;
        }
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
        let docile = animal.own.generation >= Individual::DOCILE;
        let unaware =
            matches!(pack.mood, Mood::Calm) && animal.is_free() && !docile;
        let damage = if docile {
            // It holds still for whoever has raised it.
            animal.own.health
        } else if unaware {
            damage * Self::AMBUSH
        } else {
            damage
        };
        animal.own.health = (animal.own.health - damage).max(0.);
        // It answers with its next thought, as soon as its turn comes.
        animal.idle_ticks = 0;
        let dead = animal.own.health <= 0.;
        pack.weak |= animal.is_weak(def);
        let now = self.clock.elapsed;
        let flees = !def.fights_back || truce;
        pack.mood = if flees || dead || pack.weak {
            Mood::flee(threat, now)
        } else {
            let post = def.territory().map(|_| at);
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
            if let Some(trap) = animal.own.trap() {
                self.wildlife.chores.push(Chore::Open(trap));
            }
            // The bell does not wait for a knife, and it falls in the same tick, so that no
            // save has both or neither.
            let bell = animal.own.bell.take().and_then(|_| def.bell());
            let bell = bell.and_then(|it| ItemStack::fresh(it, 1, &content));
            if let Some(bell) = bell {
                self.drops.write(
                    DropSpawn::builder()
                        .pos(at + DVec3::Y * 0.3)
                        .stack(bell)
                        .velocity(Vec3::ZERO)
                        .build(),
                );
            }
            let since = self.clock.time().total_hours;
            animal.own.plight = Plight::Dead { since };
            animal.body = Body::default();
        }
        let call = if dead { Call::Death } else { Call::Hurt };
        self.voices.call(def, call, at);
        // Whatever lives with people is no prey.
        if unaware && animal.pack.wild {
            self.reports.did(who, Feat::Ambush);
        }
    }

    /// Cut a carcass up, and return what is in it and where it lay.
    pub(crate) fn butcher(
        &mut self,
        carcass: Entity,
        who: Entity,
    ) -> Option<(DVec3, Vec<ItemStack>)> {
        let (_, animal) = self.animals.get(carcass).ok()?;
        if animal.own.is_alive() {
            tracing::warn!("{who} cannot cut up {carcass}, which is alive");
            return None;
        }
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
        self.reports.did(who, Feat::Butcher);
        Some((at, yields))
    }

    /// Let something else be heard where it happens.
    pub(crate) fn noise(&mut self, noise: Noise, at: DVec3) {
        self.voices.noise(noise, at);
    }
}
