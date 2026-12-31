//! How farmland dries and how a crop grows on it, hour by hour.
//!
//! The hourly pass and the catch-up of a loaded chunk both call [`Farm::advance`] once for
//! every whole hour. An absence therefore leaves exactly the same field as a long stay.
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use crate::{BlockId, Crop, HOURS_PER_DAY, Room, content::Quotable};

/// How much farmland gives, from the thinnest soil to the richest.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Fertility {
    Poor,
    Low,
    Medium,
    High,
}

impl Quotable for Fertility {
    /// Tell how well crops do on this soil.
    fn quote(&self, field: &str) -> Option<String> {
        Some(match field {
            "speed" => Self::percent(self.speed()).to_string(),
            "output" => Self::percent(self.output()).to_string(),
            "nutrients" => self.nutrients().to_string(),
            _ => return None,
        })
    }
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

/// What a crop takes out of the soil, by the order of all arrays of nutrients.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nutrient {
    Nitrogen,
    Phosphorus,
    Potassium,
}

impl Nutrient {
    /// In the order of the discriminants, which is also the order on the screen.
    pub const ALL: [Self; 3] =
        [Self::Nitrogen, Self::Phosphorus, Self::Potassium];

    /// Find a nutrient by the name that content packs use.
    pub(crate) fn named(name: &str) -> Option<Self> {
        match name {
            "nitrogen" => Some(Self::Nitrogen),
            "phosphorus" => Some(Self::Phosphorus),
            "potassium" => Some(Self::Potassium),
            _ => None,
        }
    }

    /// Read the amount of this nutrient out of an array in the order of [`Self::ALL`].
    pub fn of<T>(self, levels: &[T; 3]) -> &T {
        let [nitrogen, phosphorus, potassium] = levels;
        match self {
            Self::Nitrogen => nitrogen,
            Self::Phosphorus => phosphorus,
            Self::Potassium => potassium,
        }
    }

    /// Point to the text that names the nutrient.
    pub fn key(self) -> &'static str {
        match self {
            Self::Nitrogen => "nutrient.nitrogen",
            Self::Phosphorus => "nutrient.phosphorus",
            Self::Potassium => "nutrient.potassium",
        }
    }
}

/// What a handful of something does for one cell of farmland.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Fertilizer {
    /// Goes over into the soil within some days, by the order of [`Nutrient`].
    pub feed: [f32; 3],
    /// Raises the most potassium that the soil holds, for good.
    pub ash: f32,
}

/// Why soil takes no more of a fertilizer for now, or ever.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glut {
    /// The last ones have not gone over into the soil yet.
    Feed,
    /// Its limit cannot rise any further.
    Ash,
}

impl Quotable for Fertilizer {
    /// Tell what it adds to the soil.
    fn quote(&self, field: &str) -> Option<String> {
        if field == "potash" {
            return Some(self.ash.to_string());
        }
        let amount = Nutrient::named(field)?.of(&self.feed);
        Some(amount.to_string())
    }
}

impl Fertilizer {
    /// Tell whether this much is too much on top of what still lies on the soil and the
    /// ash that it has taken. Server and clients decide by the same rule.
    pub fn glut(&self, feed: [f32; 3], ash: f32) -> Option<Glut> {
        let mut feeds = feed.into_iter().zip(self.feed);
        if feeds.any(|(old, more)| more > 0. && old + more > Farm::FEED_MAX) {
            Some(Glut::Feed)
        } else if self.ash > 0. && ash + self.ash > Farm::ASH_MAX {
            Some(Glut::Ash)
        } else {
            None
        }
    }

    /// Check that untouched farmland takes it and gains something.
    pub(crate) fn is_useful(&self) -> bool {
        let feed = self.feed.iter();
        feed.clone().all(|it| (0.0..=Farm::FEED_MAX).contains(it))
            && (0.0..=Farm::ASH_MAX).contains(&self.ash)
            && (self.ash > 0. || feed.sum::<f32>() > 0.)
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
    /// How many degrees warmer it is here than outside, see [`Room::greenhouse`].
    #[builder(default)]
    pub glass: f32,
    /// The share of the current stage that has passed.
    #[builder(default)]
    pub growth: f32,
    /// Hours of killing frost or heat that the crop has stood so far.
    #[builder(default)]
    pub damage: f32,
    /// The last whole hour that these values include.
    pub settled: u32,
    /// How much is left of each [`Nutrient`], up to the limit of the soil.
    pub nutrients: [f32; 3],
    /// What lies on the soil and goes over into it bit by bit.
    #[builder(default)]
    pub feed: [f32; 3],
    /// What wood ash has added to the most potassium that the soil holds.
    #[builder(default)]
    pub ash: f32,
    #[builder(default)]
    pub stall: Option<FarmStall>,
}

impl Quotable for Farm {
    /// Tell a rule of farmland, with every share in percent.
    fn rule(field: &str) -> Option<f64> {
        let beside = |cells| FarmWater::Fresh(cells).moisture();
        let share = match field {
            "reach" => return Some(Self::WATER_REACH.into()),
            "stages" => return Some(Crop::STAGES as f64),
            "almost" => return Some(Crop::STAGES as f64 - 1.),
            "soaks" => return Some(Self::SOAKED.into()),
            "dries" => {
                let hours = (1. - Self::THIRSTY) / Self::DRYING;
                return Some((f64::from(hours) / HOURS_PER_DAY).round());
            },
            "killing" => return Some(Self::KILLING.into()),
            "lethal" => return Some(Self::LETHAL.into()),
            "hungry" => return Some(Self::HUNGRY.into()),
            "warm" => return Some(Self::WARM.into()),
            "mild" => return Some(Self::MILD.into()),
            "ash" => return Some(Self::ASH_MAX.into()),
            // Nutrients are shares of a hundred already.
            "renewal" => Self::RENEWAL * HOURS_PER_DAY as f32 / 100.,
            "starved" => Self::STARVED,
            "near" => beside(1),
            "middle" => beside(2),
            "far" => beside(3),
            "drying" => Self::DRYING,
            "thirsty" => Self::THIRSTY,
            "parched" => Self::PARCHED,
            "slowed" => Self::SLOWED,
            "shaded" => Self::SHADED,
            _ => return None,
        };
        Some(Self::percent(share))
    }
}

impl Farm {
    /// How far water reaches through the soil, in cells at the same height.
    pub const WATER_REACH: u8 = 3;
    /// A pot of water soaks a square with sides of so many cells.
    pub const SOAKED: u8 = 3;
    /// The moisture that soaked soil loses in one hour.
    pub const DRYING: f32 = 0.015;
    /// Below this moisture a crop grows at the other share of its speed.
    pub const THIRSTY: f32 = 0.3;
    const SLOWED: f32 = 0.5;
    /// Below this moisture a crop does not grow.
    pub const PARCHED: f32 = 0.1;
    /// How far outside its window the temperature starts to kill a crop, in degrees.
    pub const KILLING: f32 = 10.;
    /// The hours of damage that kill a crop.
    pub const LETHAL: f32 = 48.;
    /// Below this level a nutrient slows down every crop that takes it.
    pub const HUNGRY: f32 = 20.;
    /// The speed of a crop without anything left of what it takes.
    pub const STARVED: f32 = 0.1;
    /// What each nutrient gains in one warm hour without a crop: 1.8 in a day.
    pub const RENEWAL: f32 = 0.075;
    /// A crop leaves this share of the renewal to the nutrients that it does not take.
    const SHADED: f32 = 0.5;
    /// From here on the soil recovers at its full speed, and not at all at 0 °C.
    pub const WARM: f32 = 10.;
    /// Glass never makes it any warmer than this, so nothing withers behind it.
    pub const MILD: f32 = 20.;
    /// What goes over from the fertilizer into the soil in one hour, about 20 in four days.
    pub const RELEASE: f32 = 0.2;
    /// The most fertilizer of one kind that can lie on a cell.
    const FEED_MAX: f32 = 40.;
    /// The most that wood ash can add to the soil.
    pub const ASH_MAX: f32 = 20.;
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
            && (0.0..=Room::GREENHOUSE).contains(&self.glass)
            && (0.0..=Self::LETHAL).contains(&self.damage)
            && self.nutrients.iter().all(|it| (0.0..=100.).contains(it))
            && self
                .feed
                .iter()
                .all(|it| (0.0..=Self::FEED_MAX).contains(it))
            && (0.0..=Self::ASH_MAX).contains(&self.ash)
            && match self.water {
                FarmWater::Fresh(distance) => {
                    (1..=Self::WATER_REACH).contains(&distance)
                },
                FarmWater::Dry | FarmWater::Salt => true,
            }
    }

    /// Tell how warm it is here at some temperature outside.
    pub fn warmed(&self, outside: f32) -> f32 {
        outside.max((outside + self.glass).min(Self::MILD))
    }

    /// Start over with a new seed at this temperature outside. The soil keeps its water.
    pub fn sow(&mut self, crop: &Crop, temperature: f32) {
        self.growth = 0.;
        self.damage = 0.;
        self.stall = self.judge(Some(crop), self.warmed(temperature));
    }

    /// Soak the soil with a pot of water.
    pub fn soak(&mut self, crop: Option<&Crop>, temperature: f32) {
        self.moisture = 1.;
        self.stall = self.judge(crop, self.warmed(temperature));
    }

    /// Tell the most of each nutrient that this cell holds.
    pub fn limits(&self, fertility: Fertility) -> [f32; 3] {
        let most = fertility.nutrients();
        [most, most, most + self.ash]
    }

    /// Lose the nutrients that this soil has no room for.
    pub(crate) fn within(mut self, fertility: Fertility) -> Self {
        let limits = self.limits(fertility);
        for (level, limit) in self.nutrients.iter_mut().zip(limits) {
            *level = level.min(limit);
        }
        self
    }

    /// Spread a handful of fertilizer, unless it is too much.
    pub fn feed(&mut self, fertilizer: &Fertilizer) -> bool {
        let fits = fertilizer.glut(self.feed, self.ash).is_none();
        if fits {
            for (feed, more) in self.feed.iter_mut().zip(fertilizer.feed) {
                *feed += more;
            }
            self.ash += fertilizer.ash;
        }
        fits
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
    /// soil dry and recover.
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
        let temperature = self.warmed(weather.temperature);
        let weather = FarmWeather {
            temperature,
            ..weather
        };
        self.stall = self.judge(plant.map(|(crop, _)| crop), temperature);
        let Some((crop, stage)) = plant else {
            self.renew(fertility, None, temperature);
            return None;
        };
        let (next, grown) = self.grow(fertility, (crop, stage), weather);
        self.renew(fertility, Some((crop, grown)), temperature);
        next
    }

    /// Let a crop grow or suffer for one hour. Return the block that it has become, and
    /// the share of a stage that it has grown.
    fn grow(
        &mut self,
        fertility: Fertility,
        (crop, stage): (&Crop, u8),
        weather: FarmWeather,
    ) -> (Option<BlockId>, f32) {
        let temperature = weather.temperature;
        if crop.is_deadly(temperature) {
            self.damage += 1.;
        }
        if self.water == FarmWater::Salt || self.damage >= Self::LETHAL {
            return (Some(crop.dead), 0.);
        }
        if self.stall.is_some() || weather.buried {
            return (None, 0.);
        }
        // The last stage has no next one, so a ripe crop just waits.
        let Some(&next) = crop.stages.get(usize::from(stage) + 1) else {
            return (None, 0.);
        };
        let thirst = if self.moisture < Self::THIRSTY {
            Self::SLOWED
        } else {
            1.
        };
        let grown = crop.hourly()
            * fertility.speed()
            * thirst
            * self.nourishment(crop)
            * crop.warmth(temperature);
        self.growth += grown;
        if self.growth < 1. - Self::ROUNDING {
            return (None, grown);
        }
        let rest = (self.growth - 1.).max(0.);
        if crop.is_ripe(next) {
            // Nothing grows any further, so nothing more is used up either.
            self.growth = 0.;
            return (Some(next), grown - rest);
        }
        self.growth = rest;
        (Some(next), grown)
    }

    /// Hundreds of hourly shares can add up to a little less or more than they should.
    pub const SLACK: f32 = 0.01;

    /// Tell the whole points of a level, as the rules and the players see it.
    pub fn points(level: f32) -> f32 {
        (level + Self::SLACK).floor()
    }

    /// Name the nutrient that holds this crop back the most, if there is one.
    pub fn lacks(crop: &Crop, nutrients: [f32; 3]) -> Option<(Nutrient, f32)> {
        let taken = Nutrient::ALL.into_iter().zip(nutrients);
        taken
            .zip(crop.needs)
            .filter(|((_, level), need)| {
                *need > 0. && Self::points(*level) < Self::HUNGRY
            })
            .map(|(it, _)| it)
            .min_by(|(_, a), (_, b)| a.total_cmp(b))
    }

    /// Slow a crop down that finds too little of what it takes. It never dies of that.
    fn nourishment(&self, crop: &Crop) -> f32 {
        Self::lacks(crop, self.nutrients).map_or(1., |(_, level)| {
            Self::STARVED + (1. - Self::STARVED) * level / Self::HUNGRY
        })
    }

    /// Take what a crop has used in one hour, and give back what the soil and the
    /// fertilizer yield.
    ///
    /// The crop comes with the share of a stage that it has just grown.
    fn renew(
        &mut self,
        fertility: Fertility,
        crop: Option<(&Crop, f32)>,
        temperature: f32,
    ) {
        let limits = self.limits(fertility);
        let renewal = Self::RENEWAL * (temperature / Self::WARM).clamp(0., 1.);
        let (needs, grown) =
            crop.map_or(([0.; 3], 0.), |(crop, grown)| (crop.needs, grown));
        // A better soil feeds a larger harvest.
        let used = grown / (Crop::STAGES - 1) as f32 * fertility.output();
        let levels = self.nutrients.iter_mut().zip(&mut self.feed);
        for (((level, feed), limit), need) in levels.zip(limits).zip(needs) {
            let rest = match crop {
                None => 1.,
                Some(_) if need > 0. => 0.,
                Some(_) => Self::SHADED,
            };
            let after =
                (*level - need * used + renewal * rest).clamp(0., limit);
            let released = feed.min(Self::RELEASE).min(limit - after);
            *feed -= released;
            *level = after + released;
        }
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
        /// Let one crop after the other grow in mild weather, and tell how long each took.
        fn seasons(&mut self, crops: &[[f32; 3]]) -> Vec<u32> {
            let mild = FarmWeather::MILD;
            let soil = Fertility::Medium;
            let grow = |&needs: &[f32; 3]| {
                let mut crop = Self::crop();
                crop.needs = needs;
                self.sow(&crop, mild.temperature);
                let mut block = crop.stages[0];
                let start = self.settled;
                while !crop.is_ripe(block) {
                    let plant = Some((&crop, block));
                    if let Some(next) = self.advance(soil, plant, mild) {
                        block = next;
                    }
                    assert_ne!(block, crop.dead);
                }
                self.settled - start
            };
            crops.iter().map(grow).collect()
        }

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

    /// Saltpeter brings a field without nitrogen nearly back to its full speed.
    #[test]
    fn saltpeter_wakes_a_tired_field() {
        let content = crate::Content::load(
            crate::BlockRegistry::BUNDLED_CONTENT.as_ref(),
        )
        .unwrap();
        let saltpeter = content.items.id("base:saltpeter").unwrap();
        let saltpeter = content.items.def(saltpeter).unwrap();
        let fertilizer = saltpeter.fertilizer.unwrap();
        let hours = |feeds: u32| {
            let water = FarmWater::Fresh(1);
            let mut farm = Farm::tilled(Fertility::Medium, water, 0);
            farm.nutrients = [5., 60., 60.];
            for _ in 0..feeds {
                assert!(farm.feed(&fertilizer));
            }
            farm.seasons(&[[25., 0., 0.]])[0]
        };
        let [none, once, twice] = [0, 1, 2].map(hours);
        println!("takes {none}, {once} and {twice} hours");
        assert!(once * 3 < none * 2, "{once} of {none}");
        assert!(twice <= once);
    }

    /// Glass warms a field in the cold, up to a mild day and no further.
    #[test]
    fn glass_helps_only_against_the_cold() {
        let mut farm = Farm::tilled(Fertility::Medium, FarmWater::Fresh(1), 0);
        farm.glass = 10.;
        for (outside, inside) in
            [(-12., -2.), (0., 10.), (12., 20.), (20., 20.), (31., 31.)]
        {
            assert_eq!(farm.warmed(outside).to_bits(), f32::to_bits(inside));
        }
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

    /// One harvest costs what the crop file says. Hunger slows a crop down without
    /// killing it, and beans bring the soil back.
    #[test]
    fn crops_use_up_and_restore_the_soil() {
        const GRAIN: [f32; 3] = [25., 0., 0.];
        const BEANS: [f32; 3] = [-15., 0., 0.];
        let field = || Farm::tilled(Fertility::Medium, FarmWater::Fresh(1), 0);
        let mut farm = field();
        assert_eq!(farm.seasons(&[GRAIN]), [240]);
        assert!((farm.nutrients[0] - 40.).abs() < 0.001, "{farm:?}");
        // What the crop leaves alone was full and stays so.
        assert_eq!(farm.nutrients[1..], [65., 65.]);
        // Two harvests hardly notice. The later ones take longer and longer.
        let hours = farm.seasons(&[GRAIN; 3]);
        assert!((240..250).contains(&hours[0]), "{hours:?}");
        assert!(2 * hours[0] < hours[1] && hours[1] < hours[2], "{hours:?}");
        assert!(farm.nutrients[0] < 1.);
        // Beans in between keep the pace.
        let turns = [GRAIN, BEANS, GRAIN, BEANS, GRAIN];
        let mut farm = field();
        assert_eq!(farm.seasons(&turns), [240; 5]);
        assert!(farm.nutrients[0] > 30., "{farm:?}");
        // Thin soil needs more hours, whose rounding must not add up to a point.
        let soil = Fertility::Low;
        let mut farm = Farm::tilled(soil, FarmWater::Fresh(1), 0);
        let mut crop = Farm::crop();
        (crop.needs, crop.days) = (GRAIN, 18.);
        for left in [35., 20.] {
            farm.sow(&crop, 20.);
            let mut block = crop.stages[0];
            while !crop.is_ripe(block) {
                let plant = Some((&crop, block));
                let next = farm.advance(soil, plant, FarmWeather::MILD);
                block = next.unwrap_or(block);
            }
            assert_eq!(Farm::points(farm.nutrients[0]), left);
        }
        assert_eq!(Farm::lacks(&crop, farm.nutrients), None);
        // The same holds in the middle of a growth, and no more than for the rounding.
        assert_eq!(Farm::lacks(&crop, [19.999_9, 50., 50.]), None);
        assert!(Farm::lacks(&crop, [19.9, 50., 50.]).is_some());
        // The last hour takes only what the crop still needs, however fast it grows.
        let mut crop = Farm::crop();
        crop.needs = [0., 0., 20.];
        crop.days = 11.;
        let soil = Fertility::High;
        let mut farm = Farm::tilled(soil, FarmWater::Fresh(1), 0);
        let mut block = crop.stages[0];
        while !crop.is_ripe(block) {
            let plant = Some((&crop, block));
            let next = farm.advance(soil, plant, FarmWeather::MILD);
            block = next.unwrap_or(block);
        }
        assert!((farm.nutrients[2] - 55.).abs() < 0.001, "{farm:?}");
        assert_eq!(farm.growth, 0.);
    }

    /// Fallow land recovers, but not in the cold, below a crop only by half, and never
    /// beyond its limit.
    #[test]
    fn soil_recovers() {
        let mut crop = Farm::crop();
        crop.needs = [25., 0., 0.];
        // A ripe plant takes nothing more.
        let ripe = Some((&crop, crop.stages[5]));
        let dead = Some((&crop, crop.dead));
        for (plant, temperature, gained) in [
            (None, 15., [1.8, 1.8]),
            (None, 5., [0.9, 0.9]),
            (None, -3., [0., 0.]),
            (ripe, 15., [0., 0.9]),
            (dead, 15., [1.8, 1.8]),
        ] {
            let mut farm =
                Farm::tilled(Fertility::Medium, FarmWater::Fresh(1), 0);
            farm.nutrients = [10.; 3];
            for _ in 0..24 {
                let weather = FarmWeather {
                    temperature,
                    ..FarmWeather::MILD
                };
                farm.advance(Fertility::Medium, plant, weather);
            }
            for (level, gained) in farm.nutrients.iter().zip(gained) {
                assert!(
                    (level - 10. - gained).abs() < 1e-3,
                    "{temperature}: {farm:?}"
                );
            }
        }
        let mut farm = Farm::tilled(Fertility::Low, FarmWater::Dry, 0);
        farm.advance(Fertility::Low, None, FarmWeather::MILD);
        assert_eq!(farm.nutrients, [50.; 3]);
    }

    /// Compost needs days, waits at the limit of the soil, and does not pile up. Ash
    /// raises only the limit of potassium.
    #[test]
    fn fertilizer_goes_over_slowly() {
        let compost = Fertilizer {
            feed: [20., 20., 0.],
            ash: 0.,
        };
        let pass = |farm: &mut Farm, hours| {
            for _ in 0..hours {
                let frost = FarmWeather {
                    temperature: 0.,
                    ..FarmWeather::MILD
                };
                farm.advance(Fertility::Medium, None, frost);
            }
        };
        let mut farm = Farm::tilled(Fertility::Medium, FarmWater::Dry, 0);
        farm.nutrients = [30., 60., 30.];
        assert!(farm.feed(&compost));
        assert_eq!(farm.nutrients, [30., 60., 30.]);
        pass(&mut farm, 24);
        assert!((farm.nutrients[0] - 34.8).abs() < 1e-3, "{farm:?}");
        pass(&mut farm, 24 * 4);
        assert!((farm.nutrients[0] - 50.).abs() < 1e-3, "{farm:?}");
        // The rest of the phosphorus stays on the full soil.
        assert_eq!(farm.nutrients[1], 65.);
        assert!((farm.feed[1] - 15.).abs() < 1e-3, "{farm:?}");
        assert!(farm.feed(&compost));
        let full = farm;
        assert!(!farm.feed(&compost), "35 of phosphorus wait already");
        assert_eq!(farm, full);

        let ash = Fertilizer {
            feed: [0.; 3],
            ash: 5.,
        };
        for _ in 0..4 {
            assert!(farm.feed(&ash));
        }
        assert!(!farm.feed(&ash));
        assert_eq!(farm.limits(Fertility::High), [80., 80., 100.]);
        assert!(farm.is_valid());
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
