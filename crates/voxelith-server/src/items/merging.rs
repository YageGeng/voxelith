//! Drops that lie side by side become one stack.
use bevy::{math::DVec3, platform::collections::HashMap, prelude::*};
use voxelith_core::{Dye, Hot, ItemId, ItemStack, Load, Meal, Pot, Quality};

use super::ItemSimulation;

/// A drop that may merge, as it was at the beginning of this round.
pub(crate) struct Loose {
    pub(super) entity: Entity,
    pub(super) at: DVec3,
    pub(super) stack: ItemStack,
}

/// Everything that two stacks need to have in common. This tells apart the same as
/// [`ItemStack::compatible`], but a map can look it up.
type Kind = (ItemId, Option<u16>, Option<Served>, Made);

/// How well something is made, how often it was repaired, how hot it is, what metal is in it and
/// what color it has.
type Made = (Quality, u8, Option<Hot>, Option<Load<ItemId>>, Option<Dye>);

/// The ingredients of a meal, its portions and its age.
type Served = ([Option<ItemId>; Pot::SLOTS], u8, Option<u32>);

impl Loose {
    /// Drops farther apart than this stay two.
    const RADIUS: f64 = 1.;

    /// Tell what this can merge with.
    fn kind(&self) -> Kind {
        let ItemStack {
            item,
            durability,
            spoil,
            meal,
            quality,
            hot,
            load,
            mends,
            tint,
            count: _,
        } = self.stack;
        let served =
            meal.map(|Meal { items, portions }| (items, portions, spoil));
        (item, durability, served, (quality, mends, hot, load, tint))
    }

    /// Sort the centres along the axis on which they lie farthest apart, and name it.
    ///
    /// A fallen column of scaffolds has all of its parts at the same X and Z.
    fn line_up(drops: &mut [Self]) -> usize {
        let places = drops.iter().map(|it| it.at);
        let low = places.clone().fold(DVec3::INFINITY, DVec3::min);
        let high = places.fold(DVec3::NEG_INFINITY, DVec3::max);
        let axis = (high - low).max_position();
        drops.sort_unstable_by(|a, b| a.at[axis].total_cmp(&b.at[axis]));
        axis
    }
}

impl ItemSimulation<'_, '_> {
    /// Merge drops of the same kind that lie close together. Each one takes from those after
    /// it on the line, also from full ones.
    ///
    /// Hundreds of full stacks can lie in one place, so nobody compares them with each other.
    pub(super) fn merge(&mut self, active: &mut Vec<Loose>) {
        let axis = Loose::line_up(active);
        let mut kinds: HashMap<Kind, Vec<Loose>> = HashMap::default();
        for drop in active.drain(..) {
            kinds.entry(drop.kind()).or_default().push(drop);
        }
        for ((item, ..), mut drops) in kinds {
            let Some(def) = self.world.content().items.def(item) else {
                continue;
            };
            let limit = def.max_stack;
            let mut rest = drops.as_mut_slice();
            while let Some((target, tail)) = rest.split_first_mut() {
                for donor in &mut *tail {
                    if target.stack.count == 0
                        || target.stack.count >= limit
                        || donor.at[axis] - target.at[axis] > Loose::RADIUS
                    {
                        break;
                    }
                    if donor.stack.count > 0
                        && target.at.distance_squared(donor.at)
                            <= Loose::RADIUS.powi(2)
                    {
                        self.pour(target, donor, limit);
                    }
                }
                rest = tail;
            }
        }
    }

    /// Move as much as fits from one drop to another one of its kind. Only these two hear of a
    /// change, so nothing else has to be sent again.
    fn pour(&mut self, target: &mut Loose, donor: &mut Loose, limit: u16) {
        let moved = target.stack.merge_from(donor.stack, limit);
        if moved == 0 {
            return;
        }
        donor.stack.count -= moved;
        let [(_, _, mut item, mut body, _), (_, _, mut other, source, _)] =
            self.items
                .get_many_mut([target.entity, donor.entity])
                .expect("distinct live drops");
        item.stack = target.stack;
        other.stack = donor.stack;
        // Preserve both pickup waits before adopting the youngest age.
        let wait = body
            .pickup_delay
            .saturating_sub(body.age)
            .max(source.pickup_delay.saturating_sub(source.age));
        body.age = body.age.min(source.age);
        body.pickup_delay = body.age + wait;
        // It still is in the query until the next system.
        if donor.stack.count == 0 {
            self.commands.entity(donor.entity).despawn();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whichever way the drops lie in a row, a merge compares only direct neighbors.
    #[test]
    fn merging_follows_the_longest_axis() {
        for (axis, way) in DVec3::AXES.into_iter().enumerate() {
            // The other axes only add some noise below the merge radius.
            let mut drops: Vec<_> = (0..383)
                .map(|i| {
                    let noise = DVec3::splat(f64::from(i % 7) / 10.);
                    let stack = ItemStack::builder().item(ItemId(1)).count(1);
                    Loose {
                        entity: Entity::PLACEHOLDER,
                        at: noise + way * f64::from(i * 5 % 383) * 2.,
                        stack: stack.build(),
                    }
                })
                .collect();
            assert_eq!(Loose::line_up(&mut drops), axis);
            let steps = drops.array_windows().map(|[a, b]| b.at - a.at);
            for step in steps {
                assert!(step[axis] > Loose::RADIUS, "{step}");
            }
        }
    }
}
