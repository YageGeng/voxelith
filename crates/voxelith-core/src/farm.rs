//! How farmland dries and how a crop grows on it, hour by hour.
//!
//! The hourly pass and the catch-up of a loaded chunk both call [`Farm::advance`] once for
//! every whole hour. An absence therefore leaves exactly the same field as a long stay.
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use crate::{BlockId, Crop};

/// How much farmland gives, from the thinnest soil to the richest.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Fertility {
    Poor,
    Low,
    Medium,
    High,
}

impl Fertility {
    /// The most of each nutrient that this soil holds.
    pub const fn nutrients(self) -> f32 {
        match self {
            Self::Poor => 25.,
            Self::Low => 50.,
            Self::Medium => 65.,
            Self::High => 80.,
        }
    }

    /// Multiplies the speed of every crop.
    pub const fn speed(self) -> f32 {
        match self {
            Self::Poor => 0.5,
            Self::Low => 0.7,
            Self::Medium => 1.,
            Self::High => 1.15,
        }
    }

    /// Multiplies everything that a crop gives, except for its seeds.
    pub const fn output(self) -> f32 {
        match self {
            Self::Poor => 0.4,
            Self::Low => 0.6,
            Self::Medium => 1.,
            Self::High => 1.25,
        }
    }
}

/// The water beside farmland, which decides how wet the soil stays by itself.
#[derive(
    Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq,
)]
pub enum FarmWater {
    #[default]
    Dry,
    /// Fresh water this many cells away, at most [`Farm::WATER_REACH`].
    Fresh(u8),
    /// Salt water in reach spoils the soil, whatever else there is.
    Salt,
}

impl FarmWater {
    /// Tell how wet the soil stays without rain or a pot of water.
    pub fn moisture(self) -> f32 {
        match self {
            Self::Dry | Self::Salt => 0.,
            Self::Fresh(distance) => 1. - f32::from(distance) * 0.25,
        }
    }
}

/// Why the crop on some farmland does not grow at all. The first match counts.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum FarmStall {
    Salt,
    Cold,
    Hot,
    Dry,
}

/// What the sky did to one field in one whole hour.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FarmWeather {
    pub temperature: f32,
    /// Rain that reaches the soil, so not below a roof.
    pub rain: bool,
    /// The snow lies over the crop.
    pub buried: bool,
}

/// One cell of farmland. The block tells the fertility, and the one above it the stage.
#[derive(
    Serialize, Deserialize, Clone, Copy, Debug, PartialEq, TypedBuilder,
)]
pub struct Farm {
    /// From dry to soaked, 0 to 1.
    pub moisture: f32,
    pub water: FarmWater,
    /// The share of the current stage that has passed.
    #[builder(default)]
    pub growth: f32,
    /// Hours of killing frost or heat that the crop has stood so far.
    #[builder(default)]
    pub damage: f32,
    /// The last whole hour that these values include.
    pub settled: u32,
    /// Three nutrients at the limit of the soil. Nothing uses them up yet.
    pub nutrients: [f32; 3],
    #[builder(default)]
    pub stall: Option<FarmStall>,
}

impl Farm {
    /// How far water reaches through the soil, in cells at the same height.
    pub const WATER_REACH: u8 = 3;
    /// The moisture that soaked soil loses in one hour.
    pub const DRYING: f32 = 0.015;
    /// Below this moisture a crop grows at half the speed.
    pub const THIRSTY: f32 = 0.3;
    /// Below this moisture a crop does not grow.
    pub const PARCHED: f32 = 0.1;
    /// How far outside its window the temperature starts to kill a crop, in degrees.
    pub const KILLING: f32 = 10.;
    /// The hours of damage that kill a crop.
    pub const LETHAL: f32 = 48.;
    /// The sum of many hourly shares can end just below a whole stage.
    const ROUNDING: f32 = 1e-4;

    /// Break new ground in this hour, as wet as the water around it makes it.
    pub fn tilled(fertility: Fertility, water: FarmWater, hour: u32) -> Self {
        let farm = Self::builder()
            .moisture(water.moisture())
            .water(water)
            .settled(hour)
            .nutrients([fertility.nutrients(); 3])
            .build();
        Self {
            // No crop, so the temperature does not matter yet.
            stall: farm.judge(None, 0.),
            ..farm
        }
    }

    /// Check that the values can come from [`Self::advance`], before a save is trusted.
    pub(crate) fn is_valid(&self) -> bool {
        let share = |value: f32| (0.0..=1.0).contains(&value);
        share(self.moisture)
            && share(self.growth)
            && (0.0..=Self::LETHAL).contains(&self.damage)
            && self.nutrients.iter().all(|it| it.is_finite() && *it >= 0.)
            && match self.water {
                FarmWater::Fresh(distance) => {
                    (1..=Self::WATER_REACH).contains(&distance)
                },
                FarmWater::Dry | FarmWater::Salt => true,
            }
    }

    /// Start over with a new seed at this temperature. The soil keeps its water.
    pub fn sow(&mut self, crop: &Crop, temperature: f32) {
        self.growth = 0.;
        self.damage = 0.;
        self.stall = self.judge(Some(crop), temperature);
    }

    /// Soak the soil with a pot of water.
    pub fn soak(&mut self, crop: Option<&Crop>, temperature: f32) {
        self.moisture = 1.;
        self.stall = self.judge(crop, temperature);
    }

    /// Name the first thing that keeps a crop from growing, or what already awaits one.
    fn judge(
        &self,
        crop: Option<&Crop>,
        temperature: f32,
    ) -> Option<FarmStall> {
        let window = crop.map(|crop| crop.temperature);
        if self.water == FarmWater::Salt {
            Some(FarmStall::Salt)
        } else if window.is_some_and(|[low, _]| temperature < low) {
            Some(FarmStall::Cold)
        } else if window.is_some_and(|[_, high]| temperature > high) {
            Some(FarmStall::Hot)
        } else if self.moisture < Self::PARCHED {
            Some(FarmStall::Dry)
        } else {
            None
        }
    }

    /// Let one hour pass, and return the block that the crop has become.
    ///
    /// `plant` is what stands on the soil now. Anything but a living crop only lets the
    /// soil dry.
    pub fn advance(
        &mut self,
        fertility: Fertility,
        plant: Option<(&Crop, BlockId)>,
        weather: FarmWeather,
    ) -> Option<BlockId> {
        self.settled += 1;
        let base = self.water.moisture();
        self.moisture = if weather.rain && self.water != FarmWater::Salt {
            1.
        } else {
            (self.moisture - Self::DRYING).max(base)
        };
        let plant =
            plant.and_then(|(crop, block)| Some((crop, crop.stage(block)?)));
        let temperature = weather.temperature;
        self.stall = self.judge(plant.map(|(crop, _)| crop), temperature);
        let (crop, stage) = plant?;
        if crop.is_deadly(temperature) {
            self.damage += 1.;
        }
        if self.water == FarmWater::Salt || self.damage >= Self::LETHAL {
            return Some(crop.dead);
        }
        if self.stall.is_some() || weather.buried {
            return None;
        }
        // The last stage has no next one, so a ripe crop just waits.
        let next = *crop.stages.get(usize::from(stage) + 1)?;
        let thirst = if self.moisture < Self::THIRSTY {
            0.5
        } else {
            1.
        };
        self.growth += crop.hourly()
            * fertility.speed()
            * thirst
            * crop.warmth(temperature);
        if self.growth < 1. - Self::ROUNDING {
            return None;
        }
        self.growth = (self.growth - 1.).max(0.);
        Some(next)
    }

    /// Tell what share of its full harvest the crop on this soil still gives.
    pub fn output(&self, fertility: Fertility) -> f32 {
        fertility.output() * (1. - self.damage / Self::LETHAL).max(0.)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ItemId;

    impl Farm {
        /// Plant a crop that ripens in ten ideal days.
        fn crop() -> Crop {
            Crop::builder()
                .code("base:test".into())
                .days(10.)
                .temperature([0., 30.])
                .stages([1, 2, 3, 4, 5, 6].map(BlockId))
                .dead(BlockId(7))
                .seed(ItemId(1))
                .build()
        }

        /// Count the hours until the crop is ripe in the same weather all the time.
        fn ripe_after(
            mut self,
            fertility: Fertility,
            weather: FarmWeather,
        ) -> Option<u32> {
            let crop = Self::crop();
            let mut block = crop.stages[0];
            for hour in 1..=2592 {
                let plant = Some((&crop, block));
                if let Some(next) = self.advance(fertility, plant, weather) {
                    block = next;
                }
                if block == crop.stages[5] {
                    return Some(hour);
                }
            }
            None
        }
    }

    impl FarmWeather {
        const MILD: Self = Self {
            temperature: 15.,
            rain: false,
            buried: false,
        };
    }

    /// Every step of the fertility and of the moisture shows in the time to harvest.
    #[test]
    fn fertility_and_moisture_set_the_pace() {
        let field = |fertility, distance| {
            Farm::tilled(fertility, FarmWater::Fresh(distance), 0)
        };
        let hours = |fertility, distance| {
            field(fertility, distance).ripe_after(fertility, FarmWeather::MILD)
        };
        let of = |fertility| hours(fertility, 1).unwrap();
        // Ten days divided by the speed, without an extra hour for the last bit of a sum.
        for (fertility, expected) in [
            (Fertility::Poor, 480),
            (Fertility::Low, 343),
            (Fertility::Medium, 240),
            (Fertility::High, 209),
        ] {
            assert_eq!(of(fertility), expected, "{fertility:?}");
        }
        // Three cells from the water the soil is thirsty.
        assert_eq!(hours(Fertility::Medium, 3), Some(480));
        // Dry soil lets nothing grow, and says so.
        let mut dry = Farm::tilled(Fertility::Medium, FarmWater::Dry, 0);
        assert_eq!(dry.stall, Some(FarmStall::Dry));
        assert_eq!(dry.ripe_after(Fertility::Medium, FarmWeather::MILD), None);
        // One pot of water lasts for two days above the lower limit and then fades.
        dry.soak(Some(&Farm::crop()), 15.);
        assert_eq!(dry.stall, None);
        for _ in 0..46 {
            dry.advance(Fertility::Medium, None, FarmWeather::MILD);
        }
        assert!((0.3..0.32).contains(&dry.moisture), "{}", dry.moisture);
    }

    /// The window has soft edges, and nothing grows beyond them or below the snow.
    #[test]
    fn temperature_window() {
        let crop = Farm::crop();
        for (temperature, expected) in [
            (-0.1, 0.),
            (0., 0.5),
            (2.5, 0.75),
            (5., 1.),
            (25., 1.),
            (30., 0.5),
            (30.1, 0.),
        ] {
            let warmth = crop.warmth(temperature);
            assert!((warmth - expected).abs() < 1e-6, "{temperature}");
        }
        let mut farm = Farm::tilled(Fertility::High, FarmWater::Fresh(1), 0);
        let plant = Some((&crop, crop.stages[0]));
        let mild = FarmWeather::MILD;
        for (weather, stall) in [
            (
                FarmWeather {
                    temperature: -1.,
                    ..mild
                },
                Some(FarmStall::Cold),
            ),
            (
                FarmWeather {
                    temperature: 31.,
                    ..mild
                },
                Some(FarmStall::Hot),
            ),
            (
                FarmWeather {
                    buried: true,
                    ..mild
                },
                None,
            ),
        ] {
            assert_eq!(farm.advance(Fertility::High, plant, weather), None);
            assert_eq!(farm.stall, stall);
            assert_eq!((farm.growth, farm.damage), (0., 0.));
        }
        assert_eq!(farm.settled, 3);
    }

    /// Two days of killing frost end even a ripe crop. Salt water needs one hour.
    #[test]
    fn frost_and_salt_kill() {
        let crop = Farm::crop();
        let frost = FarmWeather {
            temperature: -10.1,
            ..FarmWeather::MILD
        };
        for stage in [crop.stages[0], crop.stages[5]] {
            let mut farm = Farm::tilled(Fertility::High, FarmWater::Dry, 0);
            let plant = Some((&crop, stage));
            for hour in 1..48 {
                let next = farm.advance(Fertility::High, plant, frost);
                assert_eq!(next, None, "{hour}");
            }
            assert!((farm.output(Fertility::Medium) - 1. / 48.).abs() < 1e-6);
            let next = farm.advance(Fertility::High, plant, frost);
            assert_eq!(next, Some(crop.dead));
        }
        let mut farm = Farm::tilled(Fertility::High, FarmWater::Salt, 0);
        assert_eq!(farm.stall, Some(FarmStall::Salt));
        let rain = FarmWeather {
            rain: true,
            ..FarmWeather::MILD
        };
        let plant = Some((&crop, crop.stages[2]));
        let next = farm.advance(Fertility::High, plant, rain);
        assert_eq!(next, Some(crop.dead));
        assert_eq!(farm.moisture, 0.);
    }
}
