//! What a hand does with its own item: eat it, wash it, throw it or shoot with it.
use std::time::Duration;

use bevy::prelude::*;
use voxelith_core::{
    BlockPos, BowDef, Content, Feat, GameMode, Gear, HeldSlot, ItemDef, ItemId,
    ItemStack, Panful, UseAction,
};
use voxelith_protocol::Noise;

use super::{Endings, Handler, HeldUse, Progress};
use crate::{
    DropSpawn, PlayerInventory, PlayerVitals,
    luck::Luck,
    playlog::News,
    reports::Reports,
    wildlife::Voices,
    world::{Registry, Terrain},
};

impl PlayerInventory {
    /// Take one piece of food or one portion out of this hand, and return it together with
    /// a vessel that finds no room.
    fn bite(
        &mut self,
        slot: HeldSlot,
        content: &Content,
    ) -> Option<(ItemStack, Option<ItemStack>)> {
        let stack = *self.inventory.held(slot)?;
        // Creative players keep the food, so nothing can be left of it.
        let pays = self.mode == GameMode::Survival;
        let over = match stack.leftover(content).filter(|_| pays) {
            // The rest of a crock stays in the hand.
            Some(rest) if rest.meal.is_some() => self
                .exchange(slot, rest, content)
                .expect("the food is in the hand"),
            // The bowl may fall back into the hand that has let go of it.
            rest => {
                self.spend(slot, 1);
                rest.and_then(|bowl| self.inventory.insert(bowl, content))
            },
        };
        self.queue_snapshot();
        Some((stack, over))
    }
}

impl PlayerInventory {
    /// Tell whether the pan in the hand has something in it, and fill an empty one first.
    fn load_pan(&mut self, hold: &mut HeldUse, content: &Content) -> bool {
        // Another item in the hand is no business of this hold.
        if !hold.still_held(&self.inventory) {
            return false;
        }
        let UseAction::Pan { pan, .. } = &mut hold.action else {
            return false;
        };
        let def = content.items.def(pan.item);
        if def.is_some_and(|def| def.panful.is_some()) {
            return true;
        }
        let pays = self.mode == GameMode::Survival;
        let Some(full) = self.inventory.fill_pan(hold.slot, pays, content)
        else {
            return false;
        };
        *pan = full;
        self.queue_snapshot();
        true
    }

    /// Wash one stretch of what is in the pan, and list what comes to light in a world that is
    /// so many times as rich as usual. Creative players never get to the end of it.
    fn wash_pan(
        &mut self,
        hold: &mut HeldUse,
        (content, riches): (&Content, f32),
        rng: &mut fastrand::Rng,
    ) -> Vec<ItemId> {
        let UseAction::Pan { pan, .. } = &mut hold.action else {
            return Vec::new();
        };
        let load = content.items.def(pan.item);
        let load = load.and_then(|def| def.panful.as_ref());
        let wash = |load: &Panful| load.wash(riches, rng).collect();
        let finds = load.map(wash).unwrap_or_default();
        if self.mode == GameMode::Survival
            && let Some(rest) = self.inventory.rinse_pan(hold.slot, content)
        {
            *pan = rest;
            self.queue_snapshot();
        }
        finds
    }
}

impl PlayerVitals {
    /// Take in one piece of food, and tell how much it has filled the stomach. A full one
    /// wastes the rest, and some food makes sick.
    fn digest(
        &mut self,
        stack: &ItemStack,
        content: &Content,
        rng: &mut fastrand::Rng,
    ) -> Option<f32> {
        let gain = stack.nourishment(content)?;
        let before = self.vitals.satiety;
        self.vitals.eat(&gain);
        let food = content.items.def(stack.item).and_then(ItemDef::edible);
        if let Some(sickness) = food.and_then(|food| food.plain()?.sickness)
            && rng.f32() < sickness.chance
        {
            tracing::debug!("got sick from {stack:?}");
            self.vitals.sicken(sickness.hours);
        }
        Some(self.vitals.satiety - before)
    }
}

impl HeldUse {
    /// The water begins to splash this long after the beginning of a stretch.
    const SPLASH: Duration = Duration::from_millis(200);

    /// Check the live stack each tick and use its freshness at completion.
    pub(crate) fn eat(
        mut endings: Endings<'_, '_>,
        time: Res<'_, Time<Fixed>>,
        registry: Res<'_, Registry>,
        mut players: Query<'_, '_, Handler<'_>>,
        mut rng: Local<'_, Luck>,
        (mut reports, mut drops): (Reports<'_>, MessageWriter<'_, DropSpawn>),
    ) {
        let content = &registry.0;
        for (id, pose, mut action, mut player, mut state, _) in &mut players {
            // Ignition reads vitals through Edits, so only this system borrows them mutably.
            let UseAction::Eat(item) = action.action else {
                continue;
            };
            let food = content.items.def(item).and_then(ItemDef::edible);
            let hungry = food.is_some() && state.vitals.can_eat(player.mode);
            let progress = action.progress(&player.inventory, hungry, &time);
            if progress == Progress::Waiting {
                continue;
            }
            if progress == Progress::Done
                && let Some((eaten, over)) = player.bite(action.slot, content)
            {
                if player.mode == GameMode::Survival
                    && let Some(gain) = state.digest(&eaten, content, &mut rng)
                {
                    reports.note(id, News::Satiety(gain.into()));
                }
                if food.is_some_and(|food| food.is_meal()) {
                    tracing::debug!("{id} ate the meal {eaten:?}");
                    reports.did(id, Feat::Meal);
                }
                if let Some(over) = over {
                    let drop = DropSpawn::at_feet(pose, over);
                    reports.overflow(&mut drops, id, drop);
                }
                if state.vitals.can_eat(player.mode)
                    && action.still_held(&player.inventory)
                {
                    action.go_on();
                    continue;
                }
            }
            endings.end(id);
        }
    }

    /// Let go of a weapon along the present sight once its owner has aimed long enough.
    pub(crate) fn throw(
        mut endings: Endings<'_, '_>,
        (time, world): (Res<'_, Time<Fixed>>, Terrain<'_>),
        mut players: Query<'_, '_, Handler<'_>>,
        (mut reports, mut drops): (Reports<'_>, MessageWriter<'_, DropSpawn>),
    ) {
        for (id, pose, mut action, mut player, state, _) in &mut players {
            if !matches!(action.action, UseAction::Throw(_)) {
                continue;
            }
            let alive = state.vitals.dead.is_none();
            let progress = action.progress(&player.inventory, alive, &time);
            if progress == Progress::Waiting {
                continue;
            }
            if progress == Progress::Done {
                let eye = BlockPos::from(pose.eye());
                if world.cell(eye).is_none() {
                    let reason = "chunk not loaded";
                    reports.refuse(id, "throw", Some(eye), reason);
                } else if let Some(stack) =
                    player.launch(action.slot, world.content())
                {
                    tracing::debug!("{id} threw {stack:?} from {eye:?}");
                    drops.write(DropSpawn::launched(pose, stack, id));
                }
            }
            endings.end(id);
        }
    }

    /// Keep the string drawn, and shoot along the present sight once it is let go.
    pub(crate) fn shoot(
        mut endings: Endings<'_, '_>,
        (time, world): (Res<'_, Time<Fixed>>, Terrain<'_>),
        mut voices: Voices<'_, '_>,
        mut players: Query<'_, '_, Handler<'_>>,
        (mut reports, mut drops): (Reports<'_>, MessageWriter<'_, DropSpawn>),
        mut rng: Local<'_, Luck>,
    ) {
        for (id, pose, mut action, mut player, state, gait) in &mut players {
            let UseAction::Draw(bow) = action.action else {
                continue;
            };
            let held = action.still_held(&player.inventory)
                && state.vitals.dead.is_none();
            if held && !action.released {
                action.elapsed += time.delta();
                continue;
            }
            endings.end(id);
            let content = world.content();
            let Some(Gear::Bow { bow, .. }) =
                bow.usable_gear(&content.items).filter(|_| held)
            else {
                continue;
            };
            let Some(shot) = bow.release(action.elapsed) else {
                continue;
            };
            let eye = BlockPos::from(pose.eye());
            if world.cell(eye).is_none() {
                let reason = "chunk not loaded";
                reports.refuse(id, "shoot", Some(eye), reason);
                continue;
            }
            let arrow = player.inventory.take_arrow(bow, &content.items);
            let Some(arrow) = arrow else { continue };
            player.wear(action.slot, content);
            player.queue_snapshot();
            let moving = if gait.is_moving() {
                BowDef::MOVING_SPREAD
            } else {
                1.
            };
            // Tilt the arrow by any angle up to the spread, in any direction.
            let off = (shot.spread * moving).to_radians() * rng.f32();
            let look = pose.look().as_vec3();
            let tilt = look.any_orthonormal_vector();
            let roll = rng.f32() * std::f32::consts::TAU;
            let tilt = Quat::from_axis_angle(look, roll) * tilt;
            let way = Quat::from_axis_angle(tilt, off) * look;
            tracing::debug!("{id} shot {arrow:?} from {eye:?}: {shot:?}");
            voices.noise(Noise::BowShot, pose.eye());
            drops.write(DropSpawn::shot(pose, arrow, id, (shot, way)));
        }
    }

    /// Wash one stretch after the other in shallow water, and one load after the other, for as
    /// long as the bags have something for the pan.
    pub(crate) fn pan(
        (mut endings, mut voices): (Endings<'_, '_>, Voices<'_, '_>),
        (time, world): (Res<'_, Time<Fixed>>, Terrain<'_>),
        mut players: Query<'_, '_, Handler<'_>>,
        (mut reports, mut drops): (Reports<'_>, MessageWriter<'_, DropSpawn>),
        mut rng: Local<'_, Luck>,
    ) {
        let content = world.content();
        for (id, pose, mut hold, mut player, mut state, _) in &mut players {
            if !matches!(hold.action, UseAction::Pan { .. }) {
                continue;
            }
            let steady = !hold.moved
                && pose.stands_in_water(
                    |at| world.is_fluid(at),
                    |at, out| world.collision_boxes(at, out),
                );
            let ready = state.vitals.dead.is_none()
                && steady
                && player.load_pan(&mut hold, content);
            match hold.progress(&player.inventory, ready, &time) {
                Progress::Waiting => {
                    // Nobody makes any noise by clicks alone.
                    if hold.elapsed == Self::SPLASH {
                        voices.noise(Noise::Panning, pose.position);
                    }
                    continue;
                },
                Progress::Done => {
                    if player.mode == GameMode::Survival
                        && let UseAction::Pan { pan, .. } = hold.action
                        && let Some((_, pan)) = content.items.pan(pan.item)
                    {
                        state.toil(pan.satiety);
                    }
                    let ground = (content, world.riches());
                    for item in player.wash_pan(&mut hold, ground, &mut rng) {
                        tracing::debug!("{id} washed out {item:?}");
                        if let Some(rest) = player.give(item, content) {
                            let drop = DropSpawn::at_feet(pose, rest);
                            reports.overflow(&mut drops, id, drop);
                        }
                    }
                    reports.did(id, Feat::Pan);
                    if player.load_pan(&mut hold, content) {
                        hold.go_on();
                        continue;
                    }
                },
                Progress::Broken => {
                    let reason = if steady {
                        "nothing to wash"
                    } else {
                        "no firm stand in shallow water"
                    };
                    let place = BlockPos::from(pose.position);
                    reports.refuse(id, "pan", Some(place), reason);
                },
            }
            endings.stop(id, &hold, false);
        }
    }
}
