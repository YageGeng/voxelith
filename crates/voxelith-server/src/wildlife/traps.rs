//! Traps and pits: what animals do to the terrain, and how players get them out of there.
use std::time::Duration;

use bevy::{ecs::system::SystemParam, math::DVec3, prelude::*};
use voxelith_core::{
    BlockId, BlockPos, CellState, Individual, ItemStack, Plight,
};
use voxelith_protocol::Noise;

use super::{Animal, Arms, Chore, Hunter, Voices, Wildlife};
use crate::{
    DropSpawn, WorldClock,
    environment::Environment,
    terrain::{CellFilled, TerrainWriter},
    world::Registry,
};

impl Animal {
    /// Tell where an animal sits in a trap.
    pub(super) fn caught_at(trap: BlockPos) -> DVec3 {
        trap.0.as_dvec3() + DVec3::new(0.5, 1. / 16., 0.5)
    }
}

/// Make the changes that the animals have caused in this tick.
#[derive(SystemParam)]
pub(crate) struct Traps<'w, 's> {
    wildlife: ResMut<'w, Wildlife>,
    animals: Query<'w, 's, &'static mut Animal>,
    terrain: TerrainWriter<'w, 's>,
    environment: ResMut<'w, Environment>,
    clock: Res<'w, WorldClock>,
    voices: Voices<'w, 's>,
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
            let column = at.chunk().0.xz();
            let Some(packs) = wildlife.columns.get_mut(&column) else {
                continue;
            };
            let caught = |own: &Individual| matches!(own.plight, Plight::Trapped { trap, .. } if trap == at);
            for pack in &mut packs.list {
                let def = pack.herd.def(&terrain.registry.0);
                let season = Wildlife::season(clock, pack.herd.home);
                let waiting = pack.herd.animals.iter_mut();
                for own in waiting.filter(|own| caught(own)) {
                    tracing::debug!("an animal got out of {at:?}");
                    own.get_out(def, now, season);
                    packs.dirty = true;
                }
                for &member in &pack.members {
                    if let Ok(mut animal) = animals.get_mut(member)
                        && caught(&animal.own)
                    {
                        tracing::debug!("an animal got out of {at:?}");
                        animal.own.plight = Plight::Free;
                        animal.own.care.joined = now;
                        // It runs in this very tick.
                        animal.rest = 0;
                    }
                }
            }
        }
    }

    /// Check every change against the terrain as it is now, since a player may have been
    /// faster. Afterwards an animal is in a trap exactly if that is shut.
    pub(crate) fn settle(mut traps: Traps<'_, '_>) {
        let mut chores = std::mem::take(&mut traps.wildlife.chores);
        let content = std::sync::Arc::clone(&traps.terrain.registry.0);
        // Players are heavy enough for the cover of a pit, too.
        let under = |it: &Hunter| {
            let foot = it.at - DVec3::Y * 0.01;
            BlockPos(foot.floor().as_ivec3())
        };
        let hunters = traps.wildlife.hunters.iter();
        chores.extend(
            hunters
                .filter(|it| it.minded)
                .map(under)
                .filter(|&at| {
                    let block = traps.terrain.block(at);
                    block.is_some_and(|id| content.traps.is_cover(id))
                })
                .map(Chore::Collapse),
        );
        for chore in chores {
            let (Chore::Shut(at)
            | Chore::Open(at)
            | Chore::Eat(at)
            | Chore::Collapse(at)
            | Chore::Soil(at)
            | Chore::Shift { at, .. }) = chore;
            let Some(cell) = traps.terrain.cell(at) else {
                continue;
            };
            let block = cell.block;
            let trap = content.traps.of(block);
            let next = match chore {
                Chore::Shut(_) => {
                    trap.filter(|trap| trap.shut != block).map(|trap| trap.shut)
                },
                Chore::Open(_) => {
                    trap.filter(|trap| trap.shut == block).map(|trap| {
                        if trap.breaks {
                            BlockId::AIR
                        } else {
                            trap.empty
                        }
                    })
                },
                Chore::Eat(_) => {
                    let crop = content.blocks.crop(cell.occupant());
                    crop.filter(|crop| crop.stage(block).is_some()).map(
                        |crop| {
                            let seed = ItemStack::fresh(crop.seed, 1, &content);
                            if let Some(seed) = seed {
                                let drop = DropSpawn::at_block(at, seed);
                                traps.terrain.drops.writer.write(drop);
                            }
                            BlockId::AIR
                        },
                    )
                },
                Chore::Collapse(_) => {
                    content.traps.is_cover(block).then_some(BlockId::AIR)
                },
                // Somebody can have filled or emptied it in this very tick.
                Chore::Shift { from, to, .. } => (block == from).then_some(to),
                Chore::Soil(_) => content.stables.dung().filter(|&dung| {
                    cell == BlockId::AIR.into()
                        && traps.terrain.is_attached(at, dung) == Some(true)
                }),
            };
            let Some(next) = next else {
                // Somebody has taken the trap away while an animal was on its way in.
                if matches!(chore, Chore::Shut(_)) && trap.is_none() {
                    traps.terrain.opened.0.push(at);
                }
                continue;
            };
            tracing::debug!("an animal or a player caused {chore:?}");
            let cells = [(at, CellState::from(next))];
            traps.terrain.commit(&mut traps.environment, &cells);
            if matches!(chore, Chore::Shut(_)) {
                traps.terrain.filled.write(CellFilled(at));
                let center = Animal::caught_at(at);
                traps.voices.noise(Noise::TrapShut, center);
            }
        }
        Self::release(traps);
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
pub(crate) struct Catch<'w, 's> {
    commands: Commands<'w, 's>,
    wildlife: ResMut<'w, Wildlife>,
    animals: Query<'w, 's, &'static Animal>,
    registry: Res<'w, Registry>,
    clock: Res<'w, WorldClock>,
}

impl Catch<'_, '_> {
    /// Lift the animal out of a shut trap. The caller has checked the hands and the reach,
    /// and opens the trap.
    pub(crate) fn lift(&mut self, holder: Entity, trap: BlockPos) -> Hands {
        let hour = self.clock.time().total_hours;
        let held = |own: &Individual| match own.plight {
            Plight::Trapped { trap: at, until } if at == trap => Some(until),
            _ => None,
        };
        // Whoever is in a trap belongs to its column, whether awake or not.
        let column = trap.chunk().0.xz();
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
        packs.dirty = true;
        self.commands.entity(holder).insert(load);
        tracing::debug!("{holder} lifted an animal out of {trap:?}");
        Hands::Full
    }
}
