//! Chance that comes from the world instead of the machine.
use bevy::prelude::*;
use fastrand::Rng;
use voxelith_climate::GameTime;

use crate::WorldRules;

/// A source of chance that everything random in a session goes back to.
///
/// The resource belongs to the session. As a `Local` it is a branch of that one for a single
/// system, so what one system rolls never changes the luck of another.
#[derive(Resource, Deref, DerefMut)]
pub(crate) struct Luck(Rng);

impl Luck {
    /// Start with the world and the moment in which it opens. The same save goes on in the
    /// same way, and a session that begins at another moment has another luck.
    pub(crate) fn new(rules: &WorldRules, time: GameTime) -> Self {
        let mut seed = Rng::with_seed(rules.seed.cast_unsigned());
        Self(Rng::with_seed(seed.u64(..) ^ time.total_hours.to_bits()))
    }
}

impl Luck {
    /// Draw which of the coming hours is the first in which something happens that has this
    /// chance in every single one of them.
    pub(crate) fn first_hour(&mut self, chance: f64) -> f64 {
        let missed = 1. - self.f64();
        (missed.ln() / (1. - chance).ln()).ceil().max(1.)
    }
}

impl FromWorld for Luck {
    /// Branch off from the luck of the session.
    fn from_world(world: &mut World) -> Self {
        Self(world.resource_mut::<Self>().fork())
    }
}

#[cfg(test)]
mod tests {
    use bevy::prelude::*;
    use voxelith_climate::GameTime;

    use super::Luck;
    use crate::WorldRules;

    /// Every hour has the same chance, and nothing happens twice in one.
    #[test]
    fn hours_are_whole_and_alike() {
        let rules = WorldRules::builder().name("dice".into()).seed(7);
        let time = GameTime { total_hours: 9. };
        let mut luck = Luck::new(&rules.build(), time);
        let drawn: Vec<_> = std::iter::repeat_with(|| luck.first_hour(0.25))
            .take(9999)
            .collect();
        assert!(drawn.iter().all(|it| *it >= 1. && it.fract() == 0.));
        let later = |hour: i32| {
            drawn.iter().filter(|&&it| it > f64::from(hour)).count() as f64
        };
        for hour in 0..4 {
            let share = 1. - later(hour + 1) / later(hour);
            assert!((share - 0.25).abs() < 0.03, "{hour}: {share}");
        }
    }

    /// The same save rolls the same again, while each system, hour and world has its own luck.
    #[test]
    fn luck_depends_on_the_save_alone() {
        let roll = |seed, total_hours| {
            let rules = WorldRules::builder().name("dice".into()).seed(seed);
            let mut world = World::new();
            let time = GameTime { total_hours };
            world.insert_resource(Luck::new(&rules.build(), time));
            [(); 2].map(|()| Luck::from_world(&mut world).u64(..))
        };
        let rolled = roll(7, 9.);
        assert_eq!(rolled, roll(7, 9.));
        assert_ne!(rolled[0], rolled[1]);
        assert_ne!(rolled, roll(8, 9.));
        assert_ne!(rolled, roll(7, 9.5));
    }
}
