//! Traps and pits: what animals do to the terrain, and how players get them out of there.
use std::time::Duration;

use bevy::{ecs::system::SystemParam, prelude::*};
use voxelith_core::{BlockPos, Individual, Plight};

use super::{Animal, Arms, Voices, Wildlife};
use crate::{
    ColumnLoader, WorldClock, environment::Environment, terrain::TerrainWriter,
    world::Registry,
};

/// Make the changes that the animals have caused in this tick.
#[derive(SystemParam)]
pub(crate) struct Traps<'w, 's> {
    pub(super) wildlife: ResMut<'w, Wildlife>,
    animals: Query<'w, 's, &'static mut Animal>,
    pub(super) terrain: TerrainWriter<'w, 's>,
    pub(super) environment: ResMut<'w, Environment>,
    clock: Res<'w, WorldClock>,
    // Every column has brought along whose land it is.
    pub(super) loader: Res<'w, ColumnLoader>,
    pub(super) voices: Voices<'w, 's>,
}

impl Traps<'_, '_> {
    /// Free the animals of traps that somebody has opened or taken away. Those that wait to
    /// be entities would never notice it.
    pub(crate) fn release(mut traps: Traps<'_, '_>) {
        let Traps {
            wildlife,
            animals,
            terrain,
            clock,
            ..
        } = &mut traps;
        let now = clock.time().total_hours;
        for at in terrain.opened.0.drain(..) {
            let column = at.column();
            let Some(packs) = wildlife.columns.get_mut(&column) else {
                continue;
            };
            let caught = |own: &Individual| own.trap() == Some(at);
            let mut news = false;
            for pack in &mut packs.list {
                let def = pack.herd.def(&terrain.registry.0);
                let season = Wildlife::season(clock, pack.herd.home);
                let waiting = pack.herd.animals.iter_mut();
                for own in waiting.filter(|own| caught(own)) {
                    tracing::debug!("an animal got out of {at:?}");
                    own.get_out(def, now, season);
                    news = true;
                }
                for &member in &pack.members {
                    if let Ok(mut animal) = animals.get_mut(member)
                        && caught(&animal.own)
                    {
                        tracing::debug!("an animal got out of {at:?}");
                        animal.own.get_out(def, now, season);
                        // It runs in this very tick.
                        animal.idle_ticks = 0;
                    }
                }
            }
            if news {
                packs.touch();
            }
        }
    }
}

/// What a click on a shut trap leads to.
pub(crate) enum Hands {
    /// The animal is in the arms now.
    Full,
    /// Nobody is in there, so the trap only has to be opened.
    Empty,
    /// The animal stays where it is.
    Refused(&'static str),
}

/// Take an animal out of a trap.
#[derive(SystemParam)]
pub(crate) struct Lifting<'w, 's> {
    commands: Commands<'w, 's>,
    wildlife: ResMut<'w, Wildlife>,
    animals: Query<'w, 's, &'static Animal>,
    registry: Res<'w, Registry>,
    clock: Res<'w, WorldClock>,
}

impl Lifting<'_, '_> {
    /// Lift the animal out of a shut trap. The caller has checked the hands and the reach,
    /// and opens the trap.
    pub(crate) fn lift(&mut self, holder: Entity, trap: BlockPos) -> Hands {
        let hour = self.clock.time().total_hours;
        let held = |own: &Individual| match own.plight {
            Plight::Trapped { trap: at, until } if at == trap => Some(until),
            _ => None,
        };
        // Whoever is in a trap belongs to its column, whether awake or not.
        let column = trap.column();
        let Some(packs) = self.wildlife.columns.get_mut(&column) else {
            return Hands::Refused("nobody knows who is in there");
        };
        let caught = packs.list.iter_mut().find_map(|pack| {
            let asleep = pack.herd.animals.iter().enumerate();
            let asleep = asleep.map(|(i, own)| (Err(i), *own));
            let awake = pack.members.iter().filter_map(|&member| {
                Some((Ok(member), self.animals.get(member).ok()?.own))
            });
            let mut all = asleep.chain(awake);
            let (place, own) = all.find(|(_, own)| held(own).is_some())?;
            drop(all);
            Some((pack, place, own))
        });
        let Some((pack, place, own)) = caught else {
            return Hands::Empty;
        };
        if held(&own).is_none_or(|until| hour >= until) {
            return Hands::Refused("the animal is getting out by itself");
        }
        let content = &self.registry.0;
        let species = pack.herd.species;
        let def = content.animals.def(species);
        let Some(seconds) = def.and_then(|def| def.carried_seconds) else {
            return Hands::Refused("nobody can carry such an animal");
        };
        let end = self.clock.elapsed + Duration::from_secs_f32(seconds);
        let Some(load) = Arms::hold(species, own, content, (hour, end)) else {
            return Hands::Refused("nobody knows such an animal");
        };
        match place {
            Ok(member) => {
                pack.dismiss(member);
                self.commands.entity(member).despawn();
            },
            Err(place) => {
                pack.herd.animals.swap_remove(place);
            },
        }
        packs.touch();
        self.commands.entity(holder).insert(load);
        tracing::debug!("{holder} lifted an animal out of {trap:?}");
        Hands::Full
    }
}
