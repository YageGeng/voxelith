//! Survival rules driven by validated movement and elapsed online time.
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use crate::{FoodCategory, GameMode, content::Quotable};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DamageCause {
    Fall,
    Drowning,
    Starvation,
    // Burns use an independent damage window.
    Fire,
    /// Stabbed by somebody, or hit by a spear in flight.
    Spear,
    /// Too long in the cold.
    Cold,
    /// Bitten by an animal of the species with this code.
    Bite(Arc<str>),
    /// Ate raw meat.
    Poison,
    /// Kicked by an animal that did not want to be milked or shorn.
    Kick,
    /// Took honey from bees that were awake.
    Bees,
}

impl DamageCause {
    /// Tell whether it knocks a body about. Hunger, cold and a bad stomach only wear it down.
    pub fn is_blow(&self) -> bool {
        match self {
            Self::Fall
            | Self::Drowning
            | Self::Fire
            | Self::Spear
            | Self::Bite(_)
            | Self::Kick
            | Self::Bees => true,
            Self::Starvation | Self::Cold | Self::Poison => false,
        }
    }
}

/// What the surroundings and the clothes do to the warmth of a body.
#[derive(Debug, Clone, Copy, Default, PartialEq, TypedBuilder)]
pub struct Exposure {
    /// The temperature of the air in Celsius.
    pub air: f32,
    /// The degrees that the clothes add, and a blanket on whoever lies under one.
    #[builder(default)]
    pub clothes: f32,
    /// How much of the heat of a fire arrives, from zero to one.
    #[builder(default)]
    pub fire: f32,
    /// How much wetter the body gets in an hour. Without any it dries.
    #[builder(default)]
    pub soaking: f32,
}

impl Quotable for Exposure {
    /// Tell how the cold gets to a player, and what helps.
    fn rule(field: &str) -> Option<f64> {
        Some(match field {
            "grace" => Vitals::CHILL_GRACE_HOURS,
            "room" => Self::ROOM_MIN.into(),
            "fire" => Self::FIRE_WARMTH.into(),
            "reach" => Self::FIRE_REACH,
            "wet" => Self::WET_CHILL.into(),
            _ => return None,
        })
    }
}

impl Exposure {
    /// It never gets colder than this in a closed room.
    pub const ROOM_MIN: f32 = 5.;
    /// Any number of fires warm a player by this at most.
    pub const FIRE_WARMTH: f32 = 15.;
    /// Next to a fire in the open there is all of its heat, and beyond this none.
    pub const FIRE_REACH: f64 = 6.;
    const FIRE_FULL: f64 = 1.5;
    /// The heaviest rain soaks a body in half an hour, standing water in three minutes.
    pub const RAIN_SOAKING: f32 = 2.;
    pub const WATER_SOAKING: f32 = 20.;
    /// A soaked body takes an hour to dry, and a quarter of that next to a fire.
    const DRYING: f32 = 1.;
    const FIRE_DRYING: f32 = 3.;
    /// Wet clothes take this much.
    pub const WET_CHILL: f32 = 10.;

    /// Tell how much of the heat of a fire arrives this far away in the open.
    pub fn fire_at(distance: f64) -> f32 {
        let span = Self::FIRE_REACH - Self::FIRE_FULL;
        ((Self::FIRE_REACH - distance) / span).clamp(0., 1.) as f32
    }

    /// Tell how warm a body feels that is this wet.
    pub fn felt(&self, wetness: f32) -> f32 {
        self.air + self.clothes - Self::WET_CHILL * wetness
            + Self::FIRE_WARMTH * self.fire
    }

    /// Follow the wetness of a body for some hours.
    fn soak(&self, wetness: f32, hours: f32) -> f32 {
        let change = if self.soaking > 0. {
            self.soaking
        } else {
            -(Self::DRYING + Self::FIRE_DRYING * self.fire)
        };
        (wetness + change * hours).clamp(0., 1.)
    }
}

// Tick inputs are transient and never cross a save or network boundary.
#[derive(Debug, Clone, Copy, TypedBuilder)]
pub struct VitalsInput {
    pub dt: f32,
    #[builder(default)]
    pub sprinting: bool,
    #[builder(default)]
    pub eye_underwater: bool,
    /// Nobody starves in bed, although the meter goes on falling.
    #[builder(default)]
    pub asleep: bool,
    /// The game time that passes in this tick, which nothing but the food goes by.
    #[builder(default)]
    pub hours: f64,
    /// How much more food goes into carrying heavy armor, as a part of the usual.
    #[builder(default)]
    pub burden: f32,
    /// Nobody gets cold without it.
    #[builder(default)]
    pub exposure: Option<Exposure>,
    /// Monotonic time in seconds at the end of this tick.
    pub now: f64,
}

/// Carry rounding and time at zero only during the current session.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
struct Depletion {
    rounding: f64,
    elapsed: f64,
}

impl Depletion {
    /// Count only the part of the tick after the meter reached zero.
    fn drain(&mut self, level: &mut f32, rate: f64, dt: f64, cost: f64) {
        // Carry the rounding error so repeated 50 ms steps do not drift.
        let remaining = f64::from(*level) + self.rounding - cost - rate * dt;
        *level = remaining.max(0.) as f32;
        self.rounding = remaining.max(0.) - f64::from(*level);
        if remaining <= 0. {
            self.elapsed += -remaining / rate;
        } else {
            self.elapsed = 0.;
        }
    }
}

/// What one piece of food gives, in satiety by the groups of [`FoodCategory`].
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Nourishment {
    pub satiety: [f32; FoodCategory::ALL.len()],
    /// Fills the stomach like the rest, but belongs to no group.
    pub plain: f32,
    /// A meal fills the player for a while.
    pub meal: bool,
}

impl Nourishment {
    /// Tell how much a group rises when all of it fits into the stomach.
    pub fn gain(&self, category: FoodCategory) -> f64 {
        let satiety = self.satiety.get(category as usize);
        f64::from(*satiety.expect("one level per group"))
            * Nutrition::PER_SATIETY
    }

    /// Add up the satiety of all groups.
    pub fn total(&self) -> f32 {
        self.satiety.iter().sum::<f32>() + self.plain
    }
}

/// How well a player has eaten lately, from 0 to 100 in each group of [`FoodCategory`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Nutrition(pub [f64; FoodCategory::ALL.len()]);

impl Quotable for Nutrition {
    /// Tell what eating well does.
    fn rule(field: &str) -> Option<f64> {
        Some(match field {
            "gain" => Self::PER_SATIETY * 100.,
            "full" => Self::MAX,
            "groups" => FoodCategory::ALL.len() as f64,
            "balanced" => Self::BALANCED as f64,
            "lost" => Self::LOST_PER_DAY,
            "goal" => Self::GOAL,
            "health" => Vitals::NUTRITION_HEALTH.into(),
            "most" => Vitals::MOST_HEALTH.into(),
            _ => return None,
        })
    }
}

impl Nutrition {
    pub const MAX: f64 = 100.;
    /// From here on a group makes the player healthier.
    pub const GOAL: f64 = 80.;
    /// So many groups at their goal make a balanced diet.
    pub const BALANCED: usize = 3;
    pub const PER_SATIETY: f64 = 0.4;
    pub const LOST_PER_DAY: f64 = 5.;

    /// Read one group.
    pub fn get(&self, category: FoodCategory) -> f64 {
        let level = self.0.get(category as usize);
        *level.expect("one level per group")
    }

    /// Count the groups that are at their goal.
    pub fn reached(&self) -> usize {
        self.0.iter().filter(|&&level| level >= Self::GOAL).count()
    }

    /// Drop the fractions, which no player sees.
    pub fn floor(self) -> Self {
        Self(self.0.map(f64::floor))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypedBuilder)]
pub struct Vitals {
    pub health: f32,
    pub satiety: f32,
    pub air: f32,
    #[builder(default)]
    pub dead: Option<DamageCause>,
    #[builder(default)]
    pub nutrition: Nutrition,
    /// The hours for which the last meal still keeps the player full.
    #[builder(default)]
    pub sated_hours: f64,
    /// How wet the body is, from zero to one.
    #[builder(default)]
    pub wetness: f32,
    /// How warm it feels, in Celsius. Nobody knows before the first look around.
    #[builder(default)]
    pub felt: Option<f32>,
    /// The hours since it began to feel colder than zero.
    #[builder(default)]
    pub chill_hours: f64,
    /// The hours for which raw food still upsets the stomach.
    #[builder(default)]
    pub sick_hours: f64,
    /// The seconds of frost since the last hit. Whoever leaves and comes back must not get
    /// around the next one.
    #[builder(default, setter(skip))]
    frost: f64,
    // Save and replicate only the visible meters and lethal cause.
    #[serde(skip)]
    #[builder(default, setter(skip))]
    hunger: Depletion,
    #[serde(skip)]
    #[builder(default, setter(skip))]
    breath: Depletion,
    // Absolute hit times belong to one server clock and cannot survive a restart.
    #[serde(skip)]
    #[builder(default, setter(skip))]
    last_hit: Vec<(DamageCause, f64)>,
}

impl Quotable for Vitals {
    /// Tell what a player begins with, and how long a meal lasts.
    fn rule(field: &str) -> Option<f64> {
        Some(match field {
            "health" => Self::BASE_HEALTH.into(),
            "satiety" => Self::MAX_SATIETY.into(),
            "sated" => Self::minutes(Self::SATED_HOURS),
            "sick.damage" => Self::SICK_DAMAGE.into(),
            "sick.minutes" => Self::minutes(Self::SICK_INTERVAL),
            _ => return None,
        })
    }
}

impl Vitals {
    /// The health of a player who eats too little of everything.
    pub const BASE_HEALTH: f32 = 15.;
    /// What every well-fed group adds to it.
    pub const NUTRITION_HEALTH: f32 = 2.5;
    /// The health of a player who has plenty of everything.
    pub const MOST_HEALTH: f32 = Self::BASE_HEALTH
        + Self::NUTRITION_HEALTH * FoodCategory::ALL.len() as f32;
    /// How long a meal keeps satiety and nutrition where they are.
    pub const SATED_HOURS: f64 = 0.5;
    pub const MAX_SATIETY: f32 = 1500.;
    pub const MAX_AIR: f32 = 20.;

    const REGEN_MIN_SATIETY: f32 = 300.;
    const REGEN_PER_SECOND: f32 = 0.1;
    const SATIETY_PER_HEALTH: f32 = 30.;
    const SPRINT_DRAIN: f64 = 0.75;
    /// Satiety lost in a second by walking around, or in bed.
    pub const BASE_DRAIN: f64 = 0.5;
    const STARVATION_INTERVAL: f64 = 5.;
    const DROWNING_INTERVAL: f64 = 1.;
    const STARVATION_DAMAGE: f32 = 0.5;
    /// Damage per successful contact with a burning pit.
    pub const FIRE_DAMAGE: f32 = 1.;
    const DROWNING_DAMAGE: f32 = 1.;
    const HIT_COOLDOWN: f64 = 0.5;
    const AIR_REFILL_PER_SECOND: f32 = 5.;
    const AIR_DRAIN_PER_SECOND: f64 = 1.;

    /// How long a body can stand the cold before it takes harm.
    pub const CHILL_GRACE_HOURS: f64 = 3.;
    /// Beyond the grace it does not matter how long.
    const MOST_CHILL_HOURS: f64 = Self::CHILL_GRACE_HOURS * 2.;
    /// No meal makes anybody sick for longer than this.
    pub const MAX_SICK_HOURS: f64 = 4.;
    /// A sick body takes harm whenever it has got through this much of it.
    pub const SICK_INTERVAL: f64 = 0.5;
    const SICK_DAMAGE: f32 = 1.;
    /// How much faster a sick body gets hungry.
    const SICK_HUNGER: f64 = 2.;
    const COLD_INTERVAL: f64 = 10.;
    const COLD_DAMAGE: f32 = 0.5;
    const FROZEN_SPEED: f64 = 0.75;

    /// Tell whether the cold does harm, which also slows a player down.
    pub fn is_frozen(&self) -> bool {
        self.chill_hours >= Self::CHILL_GRACE_HOURS
    }

    /// Tell how fast a player still is, as a part of the usual speed.
    pub fn pace(&self) -> f64 {
        if self.is_frozen() {
            Self::FROZEN_SPEED
        } else {
            1.
        }
    }

    /// Start a new player with all meters full.
    pub fn fresh() -> Self {
        Self::builder()
            .health(Self::BASE_HEALTH)
            .satiety(Self::MAX_SATIETY)
            .air(Self::MAX_AIR)
            .build()
    }

    /// Refuse a damaged save before anybody lives on with it.
    ///
    /// Every meter moves within these limits. Far beyond them, taking one overdue hit after
    /// the other would never come to an end.
    pub fn is_valid(&self) -> bool {
        let within = |value: f64, most: f64| (0. ..=most).contains(&value);
        within(self.health.into(), Self::MOST_HEALTH.into())
            && self.dead.is_some() == (self.health <= 0.)
            && within(self.satiety.into(), Self::MAX_SATIETY.into())
            && within(self.air.into(), Self::MAX_AIR.into())
            && self.nutrition.0.iter().all(|&it| within(it, Nutrition::MAX))
            && within(self.sated_hours, Self::SATED_HOURS)
            && within(self.wetness.into(), 1.)
            && self.felt.is_none_or(f32::is_finite)
            && within(self.chill_hours, Self::MOST_CHILL_HOURS)
            && within(self.sick_hours, Self::MAX_SICK_HOURS)
            // Whoever dies of something else keeps the seconds of that last tick.
            && within(self.frost, Self::COLD_INTERVAL * 2.)
    }

    /// Reset death, cooldowns and hazard timers, starting with half satiety. Only the
    /// nutrition stays, and with it the limit of the health.
    pub fn respawned(&self) -> Self {
        Self {
            health: self.max_health(),
            satiety: Self::MAX_SATIETY / 2.,
            nutrition: self.nutrition,
            ..Self::fresh()
        }
    }

    /// Work out how much health this player can have.
    pub fn max_health(&self) -> f32 {
        let fed = self.nutrition.reached() as f32;
        Self::BASE_HEALTH + Self::NUTRITION_HEALTH * fed
    }

    /// Forget the weather, which does not matter to a creative player.
    pub fn thaw(&mut self) {
        self.wetness = 0.;
        self.felt = None;
        self.chill_hours = 0.;
        self.frost = 0.;
    }

    /// Follow the warmth of the body. Any moment of warmth ends the danger at once.
    fn chill(&mut self, exposure: &Exposure, dt: f64, hours: f64) {
        self.wetness = exposure.soak(self.wetness, hours as f32);
        let felt = exposure.felt(self.wetness);
        self.felt = Some(felt);
        if felt >= 0. {
            self.chill_hours = 0.;
            self.frost = 0.;
            return;
        }
        if self.is_frozen() {
            self.frost += dt;
        }
        let hours = self.chill_hours + hours;
        self.chill_hours = hours.min(Self::MOST_CHILL_HOURS);
    }

    /// Advance online survival and return one cause for every successful hit.
    pub fn tick(&mut self, input: &VitalsInput) -> Vec<DamageCause> {
        let mut hits = Vec::new();
        if self.dead.is_some() || input.dt <= 0. {
            return hits;
        }
        let hungry = self.digest(input.hours);
        let max_health = self.max_health();
        self.health = self.health.min(max_health);
        if let Some(exposure) = &input.exposure {
            self.chill(exposure, f64::from(input.dt), input.hours);
        }
        let healed = self.heal(max_health, input.dt);
        self.starve(input, hungry, healed);
        self.breathe(input);
        if self.settle_stomach(input) {
            hits.push(DamageCause::Poison);
        }
        self.take_overdue(input.now, &mut hits);
        hits
    }

    /// Live off the last meal for some hours, and return the share of them in which it is
    /// used up. After a meal nothing goes down for a while, not even for healing.
    fn digest(&mut self, hours: f64) -> f64 {
        let sated = self.sated_hours.min(hours);
        let hungry = if hours > 0. {
            1. - sated / hours
        } else {
            f64::from(u8::from(self.sated_hours <= 0.))
        };
        self.sated_hours -= sated;
        let lost = Nutrition::LOST_PER_DAY / 24. * hours * hungry;
        for level in &mut self.nutrition.0 {
            *level = (*level - lost).max(0.);
        }
        hungry
    }

    /// Restore health out of a full stomach, and return how much. Nobody heals while the cold
    /// does harm.
    fn heal(&mut self, max_health: f32, dt: f32) -> f32 {
        if self.satiety < Self::REGEN_MIN_SATIETY
            || self.health >= max_health
            || self.is_frozen()
            || self.sick_hours > 0.
        {
            return 0.;
        }
        let heal = (Self::REGEN_PER_SECOND * dt)
            .min(max_health - self.health)
            .min(self.satiety / Self::SATIETY_PER_HEALTH);
        self.health += heal;
        heal
    }

    /// Get hungrier. Only restored health costs anything in addition to the ordinary drain.
    fn starve(&mut self, input: &VitalsInput, hungry: f64, healed: f32) {
        let rate = if input.sprinting {
            Self::SPRINT_DRAIN
        } else {
            Self::BASE_DRAIN
        };
        let rate = if self.sick_hours > 0. {
            rate * Self::SICK_HUNGER
        } else {
            rate
        };
        self.hunger.drain(
            &mut self.satiety,
            rate * (1. + f64::from(input.burden)),
            f64::from(input.dt) * hungry,
            f64::from(healed) * f64::from(Self::SATIETY_PER_HEALTH) * hungry,
        );
        if input.asleep {
            self.hunger.elapsed = 0.;
        }
    }

    /// Use up the air under water, or catch breath.
    fn breathe(&mut self, input: &VitalsInput) {
        if input.eye_underwater {
            self.breath.drain(
                &mut self.air,
                Self::AIR_DRAIN_PER_SECOND,
                input.dt.into(),
                0.,
            );
        } else {
            self.air = (self.air + Self::AIR_REFILL_PER_SECOND * input.dt)
                .min(Self::MAX_AIR);
            self.breath = Depletion::default();
        }
    }

    /// Get over raw food bit by bit, and tell whether that has just hurt.
    ///
    /// One tick never spans two intervals, since a tick is only seconds long.
    fn settle_stomach(&mut self, input: &VitalsInput) -> bool {
        let steps = |hours: f64| (hours / Self::SICK_INTERVAL).ceil();
        let before = steps(self.sick_hours);
        self.sick_hours = (self.sick_hours - input.hours).max(0.);
        steps(self.sick_hours) < before
            && self.damage(Self::SICK_DAMAGE, &DamageCause::Poison, input.now)
    }

    /// Resolve overdue hits oldest first. Distinct timestamps keep a long tick from merging
    /// hits or assigning death to a later hazard.
    fn take_overdue(&mut self, now: f64, hits: &mut Vec<DamageCause>) {
        while self.dead.is_none() {
            let hunger = self.hunger.elapsed - Self::STARVATION_INTERVAL;
            let breath = self.breath.elapsed - Self::DROWNING_INTERVAL;
            let frost = self.frost - Self::COLD_INTERVAL;
            let (cause, amount, overdue) =
                if frost >= 0. && frost >= hunger && frost >= breath {
                    self.frost = frost;
                    (DamageCause::Cold, Self::COLD_DAMAGE, frost)
                } else if hunger >= 0. && hunger >= breath {
                    self.hunger.elapsed = hunger;
                    (DamageCause::Starvation, Self::STARVATION_DAMAGE, hunger)
                } else if breath >= 0. {
                    self.breath.elapsed = breath;
                    (DamageCause::Drowning, Self::DROWNING_DAMAGE, breath)
                } else {
                    break;
                };
            if self.damage(amount, &cause, now - overdue) {
                hits.push(cause);
            }
        }
    }

    /// Tell whether a hit of this kind would count. Shields and armour only wear down then.
    pub fn is_exposed(&self, cause: &DamageCause, now: f64) -> bool {
        let last = self.last_hit.iter().find(|(it, _)| it == cause);
        self.dead.is_none()
            // The seconds of a tick are no exact fractions, and a blow must not be lost for
            // that. A sword strikes exactly as often as this.
            && last.is_none_or(|(_, time)| {
                now - time >= Self::HIT_COOLDOWN - 1e-6
            })
    }

    /// Apply a positive hit unless dead or protected from this cause.
    pub fn damage(
        &mut self,
        amount: f32,
        cause: &DamageCause,
        now: f64,
    ) -> bool {
        if amount <= 0. || !self.is_exposed(cause, now) {
            return false;
        }
        self.deflect(cause, now);
        self.health = (self.health - amount).max(0.);
        if self.health <= 0. {
            self.dead = Some(cause.clone());
        }
        true
    }

    /// Take a hit of which nothing got through. The next one of its kind has to wait all the
    /// same, or two at once would wear a shield down twice.
    pub fn deflect(&mut self, cause: &DamageCause, now: f64) {
        match self.last_hit.iter_mut().find(|(it, _)| it == cause) {
            Some((_, last)) => *last = now,
            None => self.last_hit.push((cause.clone(), now)),
        }
    }

    /// Upset the stomach for some more hours.
    pub fn sicken(&mut self, hours: f64) {
        self.sick_hours = (self.sick_hours + hours).min(Self::MAX_SICK_HOURS);
    }

    /// Only living players can eat, and only creative players can eat when full.
    pub fn can_eat(&self, mode: GameMode) -> bool {
        self.dead.is_none()
            && (mode == GameMode::Creative || self.satiety < Self::MAX_SATIETY)
    }

    /// Take in a piece of food and interrupt starvation.
    ///
    /// Only the satiety that still fits nourishes the player.
    pub fn eat(&mut self, food: &Nourishment) {
        let total = food.total();
        if self.dead.is_some() || total <= 0. {
            return;
        }
        let gained = total.min(Self::MAX_SATIETY - self.satiety).max(0.);
        let share = f64::from(gained / total) * Nutrition::PER_SATIETY;
        for (level, satiety) in self.nutrition.0.iter_mut().zip(food.satiety) {
            let next = *level + f64::from(satiety) * share;
            *level = next.min(Nutrition::MAX);
        }
        self.satiety = (self.satiety + total).min(Self::MAX_SATIETY);
        self.hunger = Depletion::default();
        if food.meal {
            self.sated_hours = Self::SATED_HOURS;
        }
    }
}

/// Track a fall only while the current movement session is active.
#[derive(Debug, Default, Clone, Copy)]
pub struct FallTracker {
    peak: Option<f64>,
}

impl FallTracker {
    const SAFE_HEIGHT: f64 = 3.5;

    /// Consume the airborne peak once on dry landing, cancelling it in fluid.
    pub fn update(
        &mut self,
        feet_y: f64,
        grounded: bool,
        in_fluid: bool,
    ) -> Option<f32> {
        if in_fluid {
            self.peak = None;
        } else if grounded {
            return self.peak.take().map(|peak| {
                (peak - feet_y - Self::SAFE_HEIGHT).max(0.) as f32
            });
        } else {
            self.peak = Some(self.peak.unwrap_or(feet_y).max(feet_y));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Creative mode bypasses fullness, but death prevents eating in either mode.
    #[test]
    fn eating_requires_life_and_room_in_survival() {
        for (mut vitals, survival) in [
            (Vitals::fresh(), false),
            (Vitals::fresh().respawned(), true),
        ] {
            assert_eq!(vitals.can_eat(GameMode::Survival), survival);
            assert!(vitals.can_eat(GameMode::Creative));
            vitals.damage(Vitals::BASE_HEALTH, &DamageCause::Fall, 0.);
            assert!(!vitals.can_eat(GameMode::Survival));
            assert!(!vitals.can_eat(GameMode::Creative));
        }
    }
}
