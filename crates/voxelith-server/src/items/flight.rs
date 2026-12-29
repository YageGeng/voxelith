//! Thrown weapons and arrows, from the hand to whatever they hit.
use bevy::{ecs::system::SystemParam, math::DVec3, prelude::*};
use typed_builder::TypedBuilder;
use voxelith_core::{BlockPos, CellState, Force, ItemStack, Ray};
use voxelith_protocol::{ItemPosition, Noise};

use super::ItemBody;
use crate::{
    WorldClock,
    combat::{Combat, Fighters},
    luck::Luck,
    wildlife::Beasts,
    world::Terrain,
};

/// A weapon that somebody threw. It sticks to the first surface instead of sliding.
#[derive(TypedBuilder)]
pub(super) struct Flight {
    /// Nobody knows after a reload, which only a weapon at rest survives as one.
    #[builder(default)]
    pub(super) thrower: Option<Entity>,
    pub(super) force: Force,
    /// Came from a bow, and can break in whatever it hits.
    #[builder(default)]
    pub(super) arrow: bool,
    /// Nobody gets hurt any more once it has hit anything.
    pub(super) spent: bool,
}

impl ItemBody {
    /// Tell whether this is a thrown weapon that has come to rest.
    pub(super) fn is_stuck(&self) -> bool {
        self.flight.is_some() && self.velocity == Vec3::ZERO
    }

    /// Recognize a weapon that breaks as soon as it lands.
    pub(super) fn is_worn_out(stack: &ItemStack) -> bool {
        stack.durability == Some(0)
    }

    /// Bound everything that a stuck weapon touches on any side.
    fn grasp(pos: DVec3) -> [DVec3; 2] {
        let reach = Self::HALF + Self::CLEARANCE;
        [pos - reach, pos + reach]
    }

    /// List the cells around a stuck weapon that can hold it.
    pub(super) fn holders(pos: DVec3) -> impl Iterator<Item = BlockPos> {
        let [from, to] = Self::grasp(pos).map(|end| end.floor().as_ivec3());
        (from.y..=to.y).flat_map(move |y| {
            (from.z..=to.z).flat_map(move |z| {
                (from.x..=to.x).map(move |x| BlockPos(IVec3::new(x, y, z)))
            })
        })
    }

    /// Find a block that a stuck weapon touches on any side.
    fn touched(
        world: &Terrain<'_>,
        pos: DVec3,
    ) -> Option<(BlockPos, CellState)> {
        let [min, max] = Self::grasp(pos);
        let mut boxes = Vec::new();
        Self::holders(pos)
            .find(|&at| {
                boxes.clear();
                world.collision_boxes(at, &mut boxes);
                boxes.iter().any(|part| {
                    min.cmplt(part.max).all() && max.cmpgt(part.min).all()
                })
            })
            .and_then(|at| Some((at, world.cell(at)?)))
    }

    /// Carry a thrown weapon through one server step and stop it at the first surface.
    fn fly(&mut self, world: &Terrain<'_>, mut pos: DVec3, dt: f32) -> DVec3 {
        // Another block may have taken the place of the one that held it.
        if self.velocity == Vec3::ZERO {
            self.resting = Self::touched(world, pos);
            // The block that holds it can arrive later than the weapon itself.
            if self.resting.is_some()
                || Self::holders(pos).any(|at| world.is_missing(at))
            {
                return pos;
            }
        }
        // A sweep moves along one axis after another, so only short ones follow the path
        // around the corner of a block.
        let path = self.velocity.length() * dt;
        #[expect(clippy::cast_sign_loss, reason = "at least one step")]
        let steps = (path / ItemPosition::HALF as f32).ceil().max(1.) as u16;
        let dt = dt / f32::from(steps);
        for _ in 0..steps {
            let (next, blocked) = self.advance(world, pos, dt);
            pos = next;
            if blocked.any() {
                self.velocity = Vec3::ZERO;
                self.resting = Self::touched(world, pos);
                break;
            }
        }
        pos
    }
}

/// Everybody whom a thrown weapon can hit, or who hears that it broke.
#[derive(SystemParam)]
pub(super) struct Targets<'w, 's> {
    clock: Res<'w, WorldClock>,
    players: Fighters<'w, 's>,
    beasts: Beasts<'w, 's>,
    rng: Local<'s, Luck>,
}

impl Targets<'_, '_> {
    /// How many arrows out of three survive a hit.
    const SURVIVORS: u8 = 2;

    /// Move a thrown weapon until it hits somebody or sticks, and tell where it points.
    pub(super) fn carry(
        &mut self,
        world: &Terrain<'_>,
        body: &mut ItemBody,
        from: DVec3,
        dt: f32,
    ) -> (DVec3, Option<Vec3>) {
        let before = body.velocity;
        let mut next = body.fly(world, from, dt);
        // It sticks the way it came, and points down once it falls again.
        let way = before.try_normalize().or(body.velocity.try_normalize());
        if let Some(Flight {
            thrower,
            force,
            arrow,
            spent,
        }) = &mut body.flight
            && !*spent
            && let Some(thrower) = *thrower
        {
            let stop = self.hit(world, thrower, *force, [from, next]);
            *spent = stop.is_some() || body.resting.is_some();
            if *arrow && *spent {
                self.beasts.noise(Noise::ArrowHit, stop.unwrap_or(next));
            }
            if let Some(stop) = stop {
                body.broken = *arrow && self.rng.u8(..3) >= Self::SURVIVORS;
                next = stop;
                body.velocity = Vec3::ZERO;
                body.resting = None;
            }
        }
        (next, way)
    }

    /// Tell the thrower that the weapon broke where it landed.
    pub(super) fn lose(&mut self, body: &ItemBody, stack: ItemStack) {
        let thrower = body.flight.as_ref().and_then(|flight| flight.thrower);
        tracing::debug!("{stack:?} broke after a throw by {thrower:?}");
        if let Some(thrower) = thrower
            && let Ok((_, _, mut inventory, ..)) = self.players.get_mut(thrower)
        {
            inventory.broke(stack.item);
        }
    }

    /// Hit the first player or animal between two points and tell where the weapon stops.
    fn hit(
        &mut self,
        world: &Terrain<'_>,
        thrower: Entity,
        force: Force,
        [from, to]: [DVec3; 2],
    ) -> Option<DVec3> {
        let path = to - from;
        let line = Ray {
            origin: from,
            dir: path.try_normalize()?,
            max_dist: path.length(),
        };
        let person = Combat::target(thrower, &line, &self.players);
        let (distance, target) = [person, self.beasts.target(&line)]
            .into_iter()
            .flatten()
            .min_by(|(a, _), (b, _)| a.total_cmp(b))?;
        if let Ok((_, pose, mut inventory, mut state, _, gait)) =
            self.players.get_mut(target)
        {
            let now = self.clock.elapsed;
            let body = (pose, gait.is_low());
            // What counts for a shield is the flight, not where it touches the body.
            let behind = pose.position - line.dir;
            let blow = (force, behind);
            let hurt = state.strike(blow, now, body, &mut inventory, world);
            tracing::debug!(
                "a weapon thrown by {thrower} hit {target}, hurting: {hurt}"
            );
        } else {
            self.beasts.strike(target, thrower, force.damage);
        }
        Some(from + line.dir * distance)
    }
}
