//! Find the animals that a line of sight meets.
use bevy::{ecs::system::SystemParam, prelude::*};
use typed_builder::TypedBuilder;
use voxelith_core::{AnimalBook, AnimalDef, AnimalId, BlockPos, Ray, Sex};
use voxelith_protocol::{
    AnimalAct, AnimalCare, AnimalLook, AnimalPose, AnimalTraits, LedBy,
};

use crate::vitals::LocalVitals;

/// Every animal around, where the server last had it, for weapons, knives and names.
#[derive(SystemParam)]
pub(crate) struct Quarry<'w, 's> {
    animals: Query<'w, 's, Quarried<'static>>,
    player: Res<'w, LocalVitals>,
}

/// Everything that the server tells about one animal.
type Quarried<'a> = (
    Entity,
    &'a AnimalLook,
    &'a AnimalPose,
    &'a AnimalAct,
    Option<&'a AnimalCare>,
    Option<&'a AnimalTraits>,
    Option<&'a LedBy>,
);

/// An animal on a line of sight.
#[derive(Clone, Copy, Debug, PartialEq, Eq, TypedBuilder)]
pub(crate) struct Sighted {
    pub(crate) entity: Entity,
    pub(crate) species: AnimalId,
    pub(crate) grown: bool,
    pub(crate) dead: bool,
    /// The trap that it sits in.
    #[builder(default)]
    pub(crate) cage: Option<BlockPos>,
    pub(crate) sex: Sex,
    /// It hangs on the rope of somebody else, who alone may touch it.
    #[builder(default)]
    pub(crate) taken: bool,
    /// How it fares, if it can live with people.
    #[builder(default)]
    pub(crate) care: Option<AnimalCare>,
    /// What it is good for by birth.
    #[builder(default)]
    pub(crate) traits: Option<AnimalTraits>,
}

impl Quarry<'_, '_> {
    /// Find the nearest animal on a line that does something wanted, with its distance.
    ///
    /// This only gives hints. The server decides what really gets hit.
    pub(crate) fn nearest(
        &self,
        animals: &AnimalBook,
        sight: &Ray,
        wanted: impl Fn(AnimalAct) -> bool,
    ) -> Option<(f64, Sighted)> {
        let reach = (sight.max_dist + AnimalDef::RADIUS).powi(2);
        self.animals
            .iter()
            .filter(|(_, _, pose, act, ..)| {
                wanted(**act)
                    && pose.position.distance_squared(sight.origin) <= reach
            })
            .filter_map(|(entity, look, pose, act, care, traits, led)| {
                let species = animals.id(&look.species)?;
                let dead = *act == AnimalAct::Dead;
                let def = animals.def(species)?;
                let bounds = def.bounds(pose.position, look.grown, dead);
                // It sits on the floor of its trap.
                let cage = (*act == AnimalAct::Held)
                    .then(|| BlockPos::from(pose.position));
                let sighted = Sighted::builder()
                    .entity(entity)
                    .species(species)
                    .grown(look.grown)
                    .dead(dead)
                    .cage(cage)
                    .sex(look.sex)
                    .taken(led.is_some_and(|it| !self.player.is(&it.0)))
                    .care(care.copied())
                    .traits(traits.copied())
                    .build();
                Some((sight.distance(&bounds)?, sighted))
            })
            .min_by(|(a, _), (b, _)| a.total_cmp(b))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ClientContent, tests::Harness};
    use bevy::math::DVec3;

    /// Lines of sight find living and dead animals, but nothing inside a trap.
    #[test]
    fn sight_meets_the_nearest_animal() {
        use bevy::ecs::system::RunSystemOnce;
        let mut session = Harness::zoo();
        for (east, act) in [
            (3., AnimalAct::Held),
            (5., AnimalAct::Dead),
            (7., AnimalAct::Idle),
        ] {
            session.rabbit(east, act);
        }
        let origin = Harness::pose().position + DVec3::Y * 0.1;
        for (dir, max_dist, expected) in [
            (DVec3::X, 9., Some(true)),
            (DVec3::X, 4., None),
            (DVec3::Z, 9., None),
        ] {
            let sight = Ray {
                origin,
                dir,
                max_dist,
            };
            let world = session.0.world_mut();
            let look =
                move |quarry: Quarry<'_, '_>,
                      content: Res<'_, ClientContent>| {
                    quarry
                        .nearest(&content.0.animals, &sight, |act| {
                            act != AnimalAct::Held
                        })
                        .map(|(_, it)| it.dead)
                };
            assert_eq!(world.run_system_once(look).unwrap(), expected);
        }
    }
}
