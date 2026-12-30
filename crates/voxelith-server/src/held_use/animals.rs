//! Work on the animal in sight, dead or alive.
use bevy::{
    ecs::{query::QueryItem, system::SystemParam},
    math::DVec3,
    prelude::*,
};
use voxelith_core::{GameMode, HeldSlot, ItemId, UseAction};
use voxelith_protocol::PlayerPose;

use super::{Endings, Handler, HeldUse, Progress};
use crate::{
    DropSpawn, PlayerInventory,
    wildlife::{Beasts, Handout},
    world::Terrain,
};

/// Everything that work on an animal needs besides the player who does it.
#[derive(SystemParam)]
pub(crate) struct Handling<'w, 's> {
    world: Terrain<'w>,
    beasts: Beasts<'w, 's>,
}

impl Handling<'_, '_> {
    /// Cut a carcass up, which leaves everything beside it.
    fn butcher(
        &mut self,
        (id, slot): (Entity, HeldSlot),
        carcass: Entity,
        player: &mut PlayerInventory,
    ) {
        let Some((at, yields)) = self.beasts.butcher(carcass, id) else {
            return;
        };
        player.wear(slot, self.world.content());
        for stack in yields {
            self.beasts.drops.write(
                DropSpawn::builder()
                    .pos(at + DVec3::Y * 0.3)
                    .stack(stack)
                    .velocity(Vec3::Y)
                    .build(),
            );
        }
    }

    /// Tie an animal to the rope in the hand. The same rope lets go of the one that hangs
    /// on it.
    fn tether(
        &mut self,
        (id, slot): (Entity, HeldSlot),
        animal: Entity,
        (pose, player): (&PlayerPose, &mut PlayerInventory),
    ) {
        // The last use lasts until the animal comes off.
        let rope = player.inventory.held(slot);
        let left = rope.and_then(|it| it.durability);
        let last = left == Some(1) && player.mode == GameMode::Survival;
        if !self.beasts.untie(animal, id)
            && self.beasts.tether(animal, id, last)
            && !last
            && let Some(rest) = player.wear_one(slot, self.world.content())
        {
            self.beasts.drops.write(DropSpawn::at_feet(pose, rest));
        }
    }

    /// Hang the bell in the hand on an animal, and tell whether it wears that now.
    fn hang(
        &mut self,
        (id, slot): (Entity, HeldSlot),
        animal: Entity,
        bell: ItemId,
        player: &mut PlayerInventory,
    ) -> bool {
        let hung = self.beasts.hang(animal, (id, &player.inventory), bell);
        match hung {
            Ok(()) => {
                player.spend(slot, 1);
            },
            Err(reason) => self.beasts.reports.refuse(id, "bell", None, reason),
        }
        hung.is_ok()
    }

    /// Milk an animal into the vessel in the hand, or get a kick. Tell whether it gave
    /// something.
    fn milk(
        &mut self,
        animal: Entity,
        vessel: ItemId,
        handler: &mut QueryItem<'_, '_, Handler<'static>>,
    ) -> bool {
        let (id, pose, hold, player, state, gait) = handler;
        let (id, pose) = (*id, *pose);
        let content = self.world.content();
        match self.beasts.milk(animal, id, vessel) {
            Some(Handout::Gift(milk)) => {
                tracing::debug!("{id} got {milk:?} from {animal}");
                if let Some(rest) = player.fill(hold.slot, milk, content) {
                    let drop = DropSpawn::at_feet(pose, rest);
                    let Beasts { reports, drops, .. } = &mut self.beasts;
                    reports.overflow(drops, id, drop);
                }
                return true;
            },
            Some(Handout::Kick(assault)) => {
                let body = (pose, gait.is_low());
                state.take(&assault, body, player, content);
            },
            None => {},
        }
        false
    }

    /// Shear an animal with the shears in the hand, or get a kick. Tell whether it gave
    /// something.
    fn shear(
        &mut self,
        animal: Entity,
        handler: &mut QueryItem<'_, '_, Handler<'static>>,
    ) -> bool {
        let (id, pose, hold, player, state, gait) = handler;
        let (id, pose) = (*id, *pose);
        let content = self.world.content();
        match self.beasts.shear(animal, id, &player.inventory) {
            Ok(Handout::Gift(wool)) => {
                player.wear(hold.slot, content);
                if let Some(rest) = player.inventory.insert(wool, content) {
                    let drop = DropSpawn::at_feet(pose, rest);
                    let Beasts { reports, drops, .. } = &mut self.beasts;
                    reports.overflow(drops, id, drop);
                }
                player.queue_snapshot();
                return true;
            },
            Ok(Handout::Kick(assault)) => {
                let body = (pose, gait.is_low());
                state.take(&assault, body, player, content);
            },
            Err(reason) => {
                self.beasts.reports.refuse(id, "shear", None, reason);
            },
        }
        false
    }
}

impl HeldUse {
    /// Work on the animal in sight, dead or alive, and hand over what comes of it.
    pub(crate) fn handle(
        mut endings: Endings<'_, '_>,
        time: Res<'_, Time<Fixed>>,
        mut handling: Handling<'_, '_>,
        mut players: Query<'_, '_, Handler<'_>>,
    ) {
        for mut handler in &mut players {
            let (id, pose, hold, player, state, _) = &mut handler;
            let (id, action, slot) = (*id, hold.action, hold.slot);
            if !action.needs_animal() {
                continue;
            }
            let sight = pose.ray(pose.look());
            let dead = matches!(action, UseAction::Butcher(_));
            let animal = handling.beasts.in_reach(&handling.world, sight, dead);
            if animal.is_some() && hold.animal != animal {
                hold.animal = animal;
                hold.go_on();
            }
            // Nobody gets ahead by holding on while there is nothing to take yet.
            let willing = !matches!(action, UseAction::Shear(_))
                || animal.is_none_or(|it| {
                    let bags = &player.inventory;
                    handling.beasts.can_shear(it, id, bags)
                });
            let allowed =
                animal.is_some() && willing && state.vitals.dead.is_none();
            let progress = hold.progress(&player.inventory, allowed, &time);
            if progress == Progress::Waiting {
                continue;
            }
            // Neither a kick nor a refusal shows in what the client knows of the animal, nor
            // that a restless one has got out of sight here.
            let mut fair = progress == Progress::Done;
            if progress == Progress::Done
                && let Some(animal) = animal
            {
                match action {
                    UseAction::Butcher(_) => {
                        handling.butcher((id, slot), animal, player);
                    },
                    UseAction::Tether(_) => {
                        handling.tether((id, slot), animal, (pose, player));
                    },
                    UseAction::Milk(vessel) => {
                        fair = handling.milk(animal, vessel, &mut handler);
                    },
                    UseAction::Shear(_) => {
                        fair = handling.shear(animal, &mut handler);
                    },
                    UseAction::Hang(bell) => {
                        fair = handling.hang((id, slot), animal, bell, player);
                    },
                    _ => {},
                }
            }
            if fair {
                endings.end(id);
            } else {
                endings.stop(id, &handler.2, false);
            }
        }
    }
}
