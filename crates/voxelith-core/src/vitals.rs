//! Survival rules driven by validated movement and elapsed online time.
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use crate::GameMode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DamageCause {
    Fall,
    Drowning,
    Starvation,
    // Burns use an independent damage window.
    Fire,
    /// Stabbed by somebody, or hit by a spear in flight.
    Spear,
}

impl DamageCause {
    // Contiguous discriminants index one independent cooldown per cause.
    const COUNT: usize = Self::Spear as usize + 1;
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

#[derive(
    Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TypedBuilder,
)]
pub struct Vitals {
    pub health: f32,
    pub satiety: f32,
    pub air: f32,
    #[builder(default)]
    pub dead: Option<DamageCause>,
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
    last_hit: [Option<f64>; DamageCause::COUNT],
}

impl Vitals {
    pub const MAX_HEALTH: f32 = 15.;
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

    /// Start a new player with all meters full.
    pub fn fresh() -> Self {
        Self::builder()
            .health(Self::MAX_HEALTH)
            .satiety(Self::MAX_SATIETY)
            .air(Self::MAX_AIR)
            .build()
    }

    /// Reset death, cooldowns and hazard timers, starting with half satiety.
    pub fn respawned() -> Self {
        let mut player = Self::fresh();
        player.satiety = Self::MAX_SATIETY / 2.;
        player
    }

    /// Advance online survival and return one cause for every successful hit.
    pub fn tick(&mut self, input: &VitalsInput) -> Vec<DamageCause> {
        let mut hits = Vec::new();
        if self.dead.is_some() || input.dt <= 0. {
            return hits;
        }

        // Charge only restored health, in addition to ordinary online drain.
        let heal = if self.satiety >= Self::REGEN_MIN_SATIETY
            && self.health < Self::MAX_HEALTH
        {
            (Self::REGEN_PER_SECOND * input.dt)
                .min(Self::MAX_HEALTH - self.health)
                .min(self.satiety / Self::SATIETY_PER_HEALTH)
        } else {
            0.
        };
        self.health += heal;
        let dt = f64::from(input.dt);
        let rate = if input.sprinting {
            Self::SPRINT_DRAIN
        } else {
            Self::BASE_DRAIN
        };
        self.hunger.drain(
            &mut self.satiety,
            rate,
            dt,
            f64::from(heal) * f64::from(Self::SATIETY_PER_HEALTH),
        );
        if input.asleep {
            self.hunger.elapsed = 0.;
        }
        if input.eye_underwater {
            self.breath.drain(
                &mut self.air,
                Self::AIR_DRAIN_PER_SECOND,
                dt,
                0.,
            );
        } else {
            self.air = (self.air + Self::AIR_REFILL_PER_SECOND * input.dt)
                .min(Self::MAX_AIR);
            self.breath = Depletion::default();
        }

        // Resolve overdue hits oldest first. Distinct timestamps keep a long
        // tick from merging hits or assigning death to a later hazard.
        while self.dead.is_none() {
            let hunger = self.hunger.elapsed - Self::STARVATION_INTERVAL;
            let breath = self.breath.elapsed - Self::DROWNING_INTERVAL;
            let (cause, amount, overdue) = if hunger >= 0. && hunger >= breath {
                self.hunger.elapsed = hunger;
                (DamageCause::Starvation, Self::STARVATION_DAMAGE, hunger)
            } else if breath >= 0. {
                self.breath.elapsed = breath;
                (DamageCause::Drowning, Self::DROWNING_DAMAGE, breath)
            } else {
                break;
            };
            if self.damage(amount, cause, input.now - overdue) {
                hits.push(cause);
            }
        }
        hits
    }

    /// Apply a positive hit unless dead or protected from this cause.
    pub fn damage(
        &mut self,
        amount: f32,
        cause: DamageCause,
        now: f64,
    ) -> bool {
        if self.dead.is_some() || amount <= 0. {
            return false;
        }
        let last = self
            .last_hit
            .get_mut(cause as usize)
            .expect("one cooldown per cause");
        if last.is_some_and(|time| now - time < Self::HIT_COOLDOWN) {
            return false;
        }
        *last = Some(now);
        self.health = (self.health - amount).max(0.);
        if self.health <= 0. {
            self.dead = Some(cause);
        }
        true
    }

    /// Only living players can eat, and only creative players can eat when full.
    pub fn can_eat(&self, mode: GameMode) -> bool {
        self.dead.is_none()
            && (mode == GameMode::Creative || self.satiety < Self::MAX_SATIETY)
    }

    /// Apply the freshness-adjusted food value and interrupt starvation.
    pub fn eat(&mut self, satiety: f32) {
        if self.dead.is_none() && satiety > 0. {
            self.satiety = (self.satiety + satiety).min(Self::MAX_SATIETY);
            self.hunger = Depletion::default();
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
        for (mut vitals, survival) in
            [(Vitals::fresh(), false), (Vitals::respawned(), true)]
        {
            assert_eq!(vitals.can_eat(GameMode::Survival), survival);
            assert!(vitals.can_eat(GameMode::Creative));
            vitals.damage(Vitals::MAX_HEALTH, DamageCause::Fall, 0.);
            assert!(!vitals.can_eat(GameMode::Survival));
            assert!(!vitals.can_eat(GameMode::Creative));
        }
    }
}
