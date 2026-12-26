//! Look for a place near the spawn where a player can settle down.
use std::{fmt, ops::BitOr, sync::Arc};

use glam::IVec2;

use super::survey::{Floor, Promise, Supplies, Survey};
use crate::Generator;

/// The set of things that a camp has within a short walk.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Camp(u8);

impl Camp {
    pub(super) const WATER: Self = Self(1);
    pub(super) const CLAY: Self = Self(1 << 1);
    pub(super) const REEDS: Self = Self(1 << 2);
    pub(super) const FOOD: Self = Self(1 << 3);
    pub(super) const TREES: Self = Self(1 << 4);
    const NAMES: [(Self, &'static str); 5] = [
        (Self::WATER, "water"),
        (Self::CLAY, "clay"),
        (Self::REEDS, "reeds"),
        (Self::FOOD, "food"),
        (Self::TREES, "trees"),
    ];
    /// So many of the five make a good camp.
    pub(super) const ENOUGH: u32 = 4;
    /// How far from the camp each of them may be.
    const RADIUS: i32 = 32;
    /// How far from the spawn the camp may be.
    const REACH: i32 = 150;
    /// The distance between two places that the search compares.
    const STEP: i32 = 8;

    /// Keep these things only if the condition holds.
    pub(super) fn when(self, holds: bool) -> Self {
        if holds { self } else { Self::default() }
    }

    /// Tell whether all of these things are in the set.
    pub(super) fn has(self, other: Self) -> bool {
        self | other == self
    }

    /// Count the things in the set.
    pub(super) fn met(self) -> u32 {
        self.0.count_ones()
    }

    /// Tell how much a camp in a world with these rules can be expected to have.
    pub(super) fn goal(world: &Generator, food: bool) -> u32 {
        let rules = world.rules();
        let goods = rules.layers.camp.as_ref();
        let clay = goods.is_some_and(|goods| {
            rules.has_ground(|id| goods.clay.contains(&id))
        });
        let reeds = goods.is_some_and(|goods| rules.has_water(&goods.reeds));
        let all = Self::WATER
            | Self::CLAY.when(clay)
            | Self::REEDS.when(reeds)
            | Self::FOOD.when(food)
            | Self::TREES.when(rules.trees.may_grow());
        all.met().min(Self::ENOUGH)
    }

    /// List the places around a spawn that could be a camp, the nearest first.
    pub(super) fn places() -> Arc<[IVec2]> {
        let side = Self::REACH / Self::STEP;
        let mut places: Vec<_> = (-side..=side)
            .flat_map(|z| (-side..=side).map(move |x| IVec2::new(x, z)))
            .map(|cell| cell * Self::STEP)
            .filter(|p| p.length_squared() <= Self::REACH * Self::REACH)
            .collect();
        places.sort_by_key(|p| p.length_squared());
        places.into()
    }
}

impl BitOr for Camp {
    type Output = Self;

    /// Join the things of two places.
    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl fmt::Debug for Camp {
    /// Name everything in the set, so logs also tell what is missing.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names = Self::NAMES.into_iter();
        let names = names.filter(|(it, _)| self.has(*it));
        f.debug_set().entries(names.map(|(_, name)| name)).finish()
    }
}

impl Survey<'_> {
    /// Give the most things that the bare terrain leaves to any camp near a spawn, up to
    /// as many as somebody looks for.
    pub(super) fn best_hope(&mut self, spawn: IVec2) -> u32 {
        let near = Self::around(spawn, Camp::REACH + Camp::RADIUS);
        Self::study(self.world, &mut self.promises, near, Promise::of);
        let places = Arc::clone(&self.places);
        let mut best = 0;
        for offset in places.iter() {
            best = best.max(self.hope(spawn + offset));
            if best >= self.camp_goal {
                break;
            }
        }
        best
    }

    /// Give the most things that the scouted terrain around a place could offer.
    fn hope(&mut self, place: IVec2) -> u32 {
        let promises = &self.promises;
        *self.hopes.entry(place).or_insert_with(|| {
            Self::around(place, Camp::RADIUS)
                .filter_map(|column| promises.get(&column))
                .fold(Camp::default(), |all, near| all | near.camp)
                .met()
        })
    }

    /// Find the nearest camp to a scouted spawn with at least so many of the five things.
    pub(super) fn nearest_camp(
        &mut self,
        spawn: IVec2,
        goal: u32,
    ) -> Option<(IVec2, Camp)> {
        let places = Arc::clone(&self.places);
        places.iter().find_map(|offset| {
            let place = spawn + offset;
            // Finished land costs far more than the hope for it.
            if self.hope(place) < goal {
                return None;
            }
            let known = self.camps.get(&place).copied();
            let camp = known.unwrap_or_else(|| {
                let camp = self.camp(place);
                self.camps.insert(place, camp);
                camp
            });
            Some((place, camp.filter(|camp| camp.met() >= goal)?))
        })
    }

    /// See what the finished land around a place offers, if anybody can stand there.
    fn camp(&mut self, place: IVec2) -> Option<Camp> {
        let near = Self::around(place, Camp::RADIUS);
        Self::study(self.world, &mut self.supplies, near, Supplies::of);
        if !matches!(self.floor(place), Floor::Dry(_)) {
            return None;
        }
        let near = Self::around(place, Camp::RADIUS)
            .filter_map(|column| self.supplies.get(&column))
            .flat_map(Supplies::goods)
            .filter(|(_, spots)| {
                spots.iter().any(|&p| Self::is_near(place, p, Camp::RADIUS))
            });
        Some(near.fold(Camp::default(), |all, (it, _)| all | it))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Bundled;
    use std::collections::HashSet;
    use voxelith_core::WorldBorder;

    /// Nobody looks for what a pack does not have, but four of five are enough.
    #[test]
    fn camps_expect_what_exists() {
        type Change = fn(&mut crate::WorldGenConfig);
        let cases: [(&str, u32, Change); 5] = [
            ("everything", 4, |_| {}),
            ("no reeds", 4, |config| {
                config.vegetation.aquatic = Box::default();
            }),
            ("neither reeds nor clay", 3, |config| {
                config.layers.camp = None;
            }),
            ("no soil for clay and forage", 3, |config| {
                config.deposits.clear();
                config.layers.forage = None;
            }),
            ("water alone", 1, |config| {
                config.layers.camp = None;
                config.layers.forage = None;
                config.trees.species.clear();
            }),
        ];
        for (name, goal, change) in cases {
            let mut config = Bundled::load().config;
            change(&mut config);
            let world = Generator::new(0, WorldBorder::DEFAULT_RADIUS, config);
            assert_eq!(Survey::new(&world).camp_goal, goal, "{name}");
        }
    }

    /// The places cover the whole circle and start with the spawn itself.
    #[test]
    fn places_grow_outwards() {
        let places = Camp::places();
        assert_eq!(places.first(), Some(&IVec2::ZERO));
        assert!(places.is_sorted_by_key(|p| p.length_squared()));
        let edge = IVec2::X * 144;
        assert!(places.contains(&edge) && places.contains(&-edge));
        assert!(!places.contains(&(IVec2::X * 152)));
    }

    /// The first of all places with the most of everything wins, however the search
    /// saves itself the trouble to look at the others.
    #[test]
    fn the_search_agrees_with_a_full_comparison() {
        let config = Bundled::load().config;
        let mut kinds = HashSet::new();
        let mut strips = 0;
        // The last world has temperate land only between the candidates of the grid.
        for (seed, border) in (0..12).map(|seed| (seed, 80)).chain([(292, 143)])
        {
            let world = Generator::new(seed, border, config.clone());
            let mut survey = Survey::new(&world);
            let spawn = world.choose_spawn(&mut survey);
            // Compare every candidate without any goal or bound.
            let mut survey = Survey::new(&world);
            let mut best = None;
            let grid = (0..=border / Generator::SPAWN_STEP)
                .flat_map(Generator::spawn_sites);
            let mut cells: Vec<_> = (-border..border)
                .flat_map(|z| (-border..border).map(move |x| IVec2::new(x, z)))
                .collect();
            cells.sort_by_key(|p| (p.length_squared(), p.to_array()));
            for (strip, places) in [(0, grid.collect()), (1, cells)] {
                if best.is_some() {
                    break;
                }
                survey.judge(&places);
                for p in places {
                    let Some(site) = survey.sites[&p].filter(|it| it.temperate)
                    else {
                        continue;
                    };
                    let Some(found) = survey.provisions(site.ground) else {
                        continue;
                    };
                    let camps = Camp::places();
                    let camps =
                        camps.iter().filter_map(|it| survey.camp(p + it));
                    let camp = camps.map(Camp::met).max().unwrap_or(0);
                    let rank = (found.met(), camp.min(survey.camp_goal));
                    if best.is_none_or(|(most, _)| rank > most) {
                        best = Some((rank, site.ground));
                    }
                }
                strips += strip * u32::from(best.is_some());
            }
            // Worlds without such a place are the business of other tests.
            if let Some((rank, ground)) = best {
                assert_eq!(spawn.unwrap().ground, ground, "{seed}: {rank:?}");
                kinds.insert(rank);
            }
        }
        assert!(kinds.len() > 2, "too much alike: {kinds:?}");
        assert!(strips > 0, "no world with a mere strip of temperate land");
    }

    /// A hope that the first look skipped is still found by the second one.
    #[test]
    fn the_nearest_camp_is_the_first_of_all_places() {
        let config = Bundled::load().config;
        let world = Generator::new(3, WorldBorder::DEFAULT_RADIUS, config);
        let mut survey = Survey::new(&world);
        let spawn = world.choose_spawn(&mut survey).unwrap();
        let center = IVec2::new(spawn.ground.x, spawn.ground.z);
        let (place, camp) = spawn.camp.unwrap();
        let offset = place - center;
        assert!(camp.met() >= Camp::ENOUGH, "{camp:?}");
        // Every place before it has less, judged without any shortcut.
        for nearer in Camp::places().iter().take_while(|&&p| p != offset) {
            let found = survey.camp(center + nearer);
            assert!(found.is_none_or(|it| it.met() < Camp::ENOUGH));
        }
    }
}
