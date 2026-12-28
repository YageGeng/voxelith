//! Drops and rings where something breaks the surface of the water.
use std::f32::consts::{FRAC_PI_2, TAU};

use bevy::{math::DVec3, prelude::*};
use voxelith_core::BlockShape;

use super::line::Tackle;
use crate::cord::Cords;

/// Everything that is still in the air or on the surface. Nobody else needs to know of it.
#[derive(Default)]
pub(super) struct Spray {
    drops: Vec<Drop>,
    /// Where the rings spread, and how many seconds ago they began.
    rings: Vec<(DVec3, f32)>,
}

/// One drop on its way up and down again.
struct Drop {
    at: DVec3,
    /// Blocks per second.
    speed: Vec3,
    /// The height at which it falls back into the water.
    surface: f64,
}

impl Spray {
    const FOAM: Vec3 = Vec3::new(0.78, 0.86, 0.9);
    const GRAVITY: f32 = 11.;
    /// A drop looks like a streak as long as its way in this time.
    const STREAK: f32 = 0.03;
    /// Rings live so long, and grow to this radius.
    const RING_SECONDS: f32 = 0.9;
    const RING: f32 = 0.7;

    /// Throw up some drops, the more the harder it splashes, and start a ring.
    pub(super) fn splash(&mut self, at: DVec3, force: f32) {
        self.rings.push((at, 0.));
        #[expect(clippy::cast_sign_loss, reason = "no force is negative")]
        let count = (force * 22.) as usize;
        self.drops.extend((0..count).map(|_| {
            let way = Vec2::from_angle(fastrand::f32() * TAU);
            let out = way * (0.3 + fastrand::f32() * 1.1) * force;
            let up = (1.4 + fastrand::f32() * 2.) * force.sqrt();
            Drop {
                at: at + (way * 0.08).extend(0.02).xzy().as_dvec3(),
                speed: out.extend(up).xzy(),
                surface: at.y,
            }
        }));
    }

    /// Start a ring above a fish that turns right below the surface. Nobody notices one that
    /// swims any deeper than the upper half of its cell.
    pub(super) fn ripple(&mut self, fish: DVec3) {
        if fish.y.rem_euclid(1.) > 0.5 {
            let surface = fish.y.floor() + f64::from(BlockShape::FLUID_SURFACE);
            self.rings.push((fish.with_y(surface), 0.));
        }
    }

    /// Let all drops fall and all rings spread.
    pub(super) fn advance(&mut self, seconds: f32) {
        for drop in &mut self.drops {
            drop.speed.y -= Self::GRAVITY * seconds;
            drop.at += (drop.speed * seconds).as_dvec3();
        }
        self.drops.retain(|drop| drop.at.y > drop.surface);
        for (_, age) in &mut self.rings {
            *age += seconds;
        }
        self.rings.retain(|(_, age)| *age < Self::RING_SECONDS);
    }

    /// Draw them in the light of the place above the water.
    pub(super) fn draw(
        &self,
        gizmos: &mut Gizmos<'_, '_, Tackle>,
        cords: &Cords<'_, '_>,
    ) {
        for drop in &self.drops {
            let color = cords.shade(Self::FOAM, drop.at + DVec3::Y * 0.5);
            let at = cords.relative(drop.at);
            gizmos.line(at, at - drop.speed * Self::STREAK, color);
        }
        for &(at, age) in &self.rings {
            let share = age / Self::RING_SECONDS;
            let color = cords.shade(Self::FOAM, at + DVec3::Y * 0.5);
            let flat = Quat::from_rotation_x(FRAC_PI_2);
            let place = cords.relative(at) + Vec3::Y * 0.02;
            gizmos.circle(
                Isometry3d::new(place, flat),
                Self::RING * (0.15 + 0.85 * share),
                color.with_alpha(0.6 * (1. - share)),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only a fish right below the surface leaves a ring, and that ring lies on the water.
    #[test]
    fn turning_fish_leave_rings() {
        let mut spray = Spray::default();
        spray.ripple(DVec3::new(3.5, 60.65, -4.5));
        spray.ripple(DVec3::new(3.5, 60.3, -4.5));
        let heights: Vec<_> = spray.rings.iter().map(|(at, _)| at.y).collect();
        let surface = 60. + f64::from(BlockShape::FLUID_SURFACE);
        assert_eq!(heights, [surface]);
    }

    /// All of it comes down again soon, and nothing is ever below the surface.
    #[test]
    fn drops_fall_back() {
        let mut spray = Spray::default();
        let at = DVec3::new(3., 60.875, -4.);
        spray.splash(at, 1.);
        assert_eq!((spray.drops.len(), spray.rings.len()), (22, 1));
        let mut highest = 0_f64;
        for _ in 0..60 {
            spray.advance(1. / 60.);
            for drop in &spray.drops {
                assert!(drop.at.y > at.y);
                highest = highest.max(drop.at.y - at.y);
            }
        }
        assert!((0.1..0.7).contains(&highest), "{highest}");
        assert!(spray.drops.is_empty() && spray.rings.is_empty());
    }
}
