//! What a calm animal does by itself: graze, stroll, sit on a nest, and look for food.
use std::time::Duration;

use bevy::{
    math::{DVec2, DVec3},
    prelude::*,
};
use voxelith_core::{AnimalDef, BlockPos, Call, Hull, Individual, StoreKind};
use voxelith_protocol::AnimalAct;

use super::Thought;
use crate::{
    ServerPlugin,
    wildlife::{Animal, Chore, Pace, Pack},
};

/// What a calm animal is doing by itself.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Errand {
    /// Where it walks to. Without a place it stays.
    to: Option<DVec3>,
    until: Duration,
    /// What it wants to eat there.
    food: Option<BlockPos>,
}

impl Errand {
    /// An animal that is not there after this time gives up.
    const LONGEST: Duration = Duration::from_secs(15);

    /// Stay on the spot for some seconds.
    fn linger(now: Duration, seconds: f32) -> Self {
        Self {
            to: None,
            until: now + Duration::from_secs_f32(seconds),
            food: None,
        }
    }

    /// Walk to a place, and maybe eat something there.
    fn walk(now: Duration, to: DVec3, food: Option<BlockPos>) -> Self {
        Self {
            to: Some(to),
            until: now + Self::LONGEST,
            food,
        }
    }
}

impl Thought<'_, '_, '_> {
    /// Nobody goes farther away from home than this of its own accord.
    const HOME_RANGE: f64 = 32.;
    /// The time between two looks for food. Not everything that smells can be reached.
    const DIGESTION: Duration = Duration::from_secs(15);
    /// How far small animals smell bait and crops.
    const NOSE: IVec3 = IVec3::new(8, 2, 8);
    /// Nobody sits down on a nest that is farther up or down than this.
    const HOP: f64 = 1.;
    /// So near to a place counts as being there.
    const THERE: f64 = 0.8;
    /// How far the mouth of an animal reaches from the middle of its body.
    const MUZZLE: f64 = 1.7;
    /// The average seconds between two quiet sounds of one animal.
    const CHATTER: f32 = 25.;
    /// The seconds that a meal at a trough takes, and a turn on the nest.
    const MEAL: f32 = 6.;
    const BROODING: f32 = 20.;

    /// Spend a quiet moment: graze, stand around, stroll or look for something to eat.
    pub(super) fn potter(
        &mut self,
        animal: &mut Animal,
        pack: &Pack,
        def: &AnimalDef,
    ) {
        let seconds =
            animal.pace.think as f32 * ServerPlugin::TICK.as_secs_f32();
        if self.rng.f32() < seconds / Self::CHATTER {
            self.voices.call(def, Call::Idle, animal.own.pos);
        }
        // A bell keeps an animal around the place where somebody has left it.
        let (home, range) = animal.own.bell.map_or_else(
            || (pack.herd.home.0.as_dvec3(), Self::HOME_RANGE),
            |post| (post, Individual::BELL_RANGE),
        );
        let errand = match animal.errand {
            Some(errand) if self.now < errand.until => errand,
            _ => {
                let mut errand = self.choose(animal, (home, range), def);
                // Not even something to eat leads one with a bell any farther.
                let strays = |to: DVec3| to.xz().distance(home.xz()) > range;
                if animal.own.bell.is_some() && errand.to.is_some_and(strays) {
                    errand = Errand::walk(self.now, home, None);
                }
                animal.errand = Some(errand);
                errand
            },
        };
        let Some(to) = errand.to else {
            let act = match animal.act {
                quiet @ (AnimalAct::Graze | AnimalAct::Rest) => quiet,
                _ => AnimalAct::Idle,
            };
            animal.stay(act);
            return;
        };
        let way = to.xz() - animal.own.pos.xz();
        let trough = errand.food.filter(|&food| self.is_trough(food));
        // Nobody can stand inside of a trough.
        let near = if trough.is_some() {
            Self::MUZZLE
        } else {
            Self::THERE
        };
        if way.length() < near {
            animal.errand = None;
            animal.stay(AnimalAct::Idle);
            if trough.is_some() {
                // What it really eats goes by the hour, not by the bite.
                animal.face(to);
                animal.act = AnimalAct::Graze;
                animal.errand = Some(Errand::linger(self.now, Self::MEAL));
            } else if let Some(food) = errand.food {
                self.eat(animal, food, def);
            }
            return;
        }
        animal.act = AnimalAct::Idle;
        let speed = f64::from(def.speed.walk);
        let flames = self.flames(animal, def);
        if !self.steer(animal, way.normalize(), speed, def, &flames) {
            animal.errand = None;
        }
    }

    /// Tell whether animals eat or drink out of this block.
    fn is_trough(&self, at: BlockPos) -> bool {
        let block = self.ground.chunks.block(at);
        block.is_some_and(|id| self.content.stables.is_trough(id))
    }

    /// Find something for an animal that people keep: a hen sits on her nest, and all of
    /// them like to stand at a full trough.
    fn settle_down(
        &mut self,
        animal: &mut Animal,
        def: &AnimalDef,
    ) -> Option<Errand> {
        let rules = def.husbandry.as_ref()?;
        if animal.pack.wild {
            return None;
        }
        let at = animal.own.pos;
        let cell = BlockPos::from(at);
        let broods = rules.laying.is_some() && animal.own.pregnancy.is_some();
        if !broods && self.rng.u8(..5) != 0 {
            return None;
        }
        let stables = &self.content.stables;
        let wanted = |id| {
            let kinds = stables.at(id);
            let mut kinds = kinds.filter(|&(kind, level)| match kind {
                StoreKind::Eggs => broods,
                StoreKind::Dung => false,
                _ => !broods && level > 0,
            });
            kinds.any(|(kind, _)| {
                matches!(kind, StoreKind::Eggs | StoreKind::Water)
                    || rules.feeds.contains(&kind)
            })
        };
        let found = self.ground.chunks.find(cell, Self::NOSE, wanted);
        let nearest = found
            .into_iter()
            .min_by_key(|&(pos, _)| pos.0.distance_squared(cell.0));
        let (pos, block) = nearest?;
        let to = pos.footing();
        // There can be another floor in between.
        let beside =
            at.xz().distance(to.xz()) < 0.9 && (at.y - to.y).abs() < Self::HOP;
        if broods && beside {
            // She sits on whatever is below her, such as the eggs of others, and has to be
            // at rest there.
            let size = def.body(animal.grown);
            let body = Hull::standing(to, size).bounds();
            let mut boxes = Vec::new();
            self.content.blocks.collision_boxes(block, pos, &mut boxes);
            let below = boxes.iter().filter(|it| {
                body.min.xz().cmplt(it.max.xz()).all()
                    && body.max.xz().cmpgt(it.min.xz()).all()
            });
            let top = below.map(|it| it.max.y).fold(to.y, f64::max);
            animal.own.pos = to.with_y(top);
            animal.act = AnimalAct::Rest;
            return Some(Errand::linger(self.now, Self::BROODING));
        }
        Some(Errand::walk(self.now, to, (!broods).then_some(pos)))
    }

    /// Choose what to do next.
    fn choose(
        &mut self,
        animal: &mut Animal,
        (home, range): (DVec3, f64),
        def: &AnimalDef,
    ) -> Errand {
        let at = animal.own.pos;
        if at.xz().distance(home.xz()) > range {
            return Errand::walk(self.now, home, None);
        }
        if let Some(errand) = self.settle_down(animal, def) {
            return errand;
        }
        if let Some(food) = self.smell(animal, def) {
            return Errand::walk(self.now, food.footing(), Some(food));
        }
        let (act, seconds) = match self.rng.u8(..20) {
            0..6 => {
                let angle = self.rng.f64() * std::f64::consts::TAU;
                let far = 3. + 5. * self.rng.f64();
                let way = DVec2::from_angle(angle) * far;
                let to = at + DVec3::new(way.x, 0., way.y);
                return Errand::walk(self.now, to, None);
            },
            6..12 => (AnimalAct::Idle, 2. + 4. * self.rng.f32()),
            _ if def.carnivore => (AnimalAct::Idle, 4. + 6. * self.rng.f32()),
            _ => (AnimalAct::Graze, 4. + 6. * self.rng.f32()),
        };
        animal.act = act;
        Errand::linger(self.now, seconds)
    }

    /// Look for bait and crops from time to time. Nobody smells anything from far away,
    /// where nobody could tell anyway.
    fn smell(
        &mut self,
        animal: &mut Animal,
        def: &AnimalDef,
    ) -> Option<BlockPos> {
        let hungry = def.eats_bait || def.eats_crops;
        if !hungry || animal.pace == Pace::FAR || self.now < animal.sated {
            return None;
        }
        animal.sated = self.now + Self::DIGESTION;
        let content = self.content;
        let cell = BlockPos::from(animal.own.pos);
        let baited = |id| {
            let trap = content.traps.of(id);
            def.eats_bait && trap.is_some_and(|trap| trap.baited == id)
        };
        let crop = |id| {
            let crop = content.blocks.crop(id);
            def.eats_crops && crop.is_some_and(|it| it.stage(id) >= Some(1))
        };
        let wanted = |id| baited(id) || crop(id);
        let food = self.ground.chunks.find(cell, Self::NOSE, wanted);
        // Bait smells better than anything that grows.
        let nearest = food.into_iter().min_by_key(|&(pos, id)| {
            (!baited(id), pos.0.distance_squared(cell.0))
        });
        nearest.map(|(pos, _)| pos)
    }

    /// Take what it came for, which can be the bait of a trap.
    fn eat(&mut self, animal: &mut Animal, food: BlockPos, def: &AnimalDef) {
        // A fence can keep it away although the way was free up to there.
        if (food.0.as_dvec3().y - animal.own.pos.y).abs() > 1.2 {
            return;
        }
        let Some(block) = self.ground.chunks.block(food) else {
            return;
        };
        let shut = Chore::Shut(food);
        match self.content.traps.of(block) {
            Some(trap)
                if trap.baited == block
                    && !self.chores.contains(&shut)
                    && !self.sealed.contains(&food.column()) =>
            {
                tracing::debug!("a {} went into {food:?}", def.code);
                animal.own.get_caught(food, self.hour + trap.hours);
                animal.stay(AnimalAct::Held);
                self.chores.push(shut);
            },
            Some(_) => {},
            None => self.chores.push(Chore::Eat(food)),
        }
    }
}
