//! Judge how good a place is for a windmill.
use glam::Vec3;
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use crate::{BlockPos, SEA_LEVEL};

/// How good a place is for a windmill, which players see at its hub.
#[derive(
    Clone, Copy, Debug, PartialEq, Serialize, Deserialize, TypedBuilder,
)]
pub struct WindSite {
    /// The height of the hub.
    pub height: i32,
    /// The share of the views around that nothing blocks.
    pub open: f32,
    /// The share of the open sea around.
    pub coast: f32,
    /// How many other mills take the wind away.
    pub crowd: u8,
    /// Something above keeps all wind out.
    pub roofed: bool,
}

/// What costs a mill the most of its wind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SiteFlaw {
    Roofed,
    Low,
    Hidden,
    Crowded,
}

impl SiteFlaw {
    /// Name the text that explains it.
    pub fn key(self) -> &'static str {
        match self {
            Self::Roofed => "wind.roofed",
            Self::Low => "wind.low",
            Self::Hidden => "wind.hidden",
            Self::Crowded => "wind.crowded",
        }
    }
}

impl WindSite {
    /// The wind over open land near the sea in fair weather, in meters per second.
    pub const FAIR: f32 = 8.;
    /// How far around a hill or a wood still takes some of the wind.
    pub const VIEW: i32 = 32;
    /// How the directions rise, in blocks per block: level, over a tree and over a hill.
    const RISES: [f32; 3] = [0., 0.2, 0.45];
    /// The share of the wind that gets over obstacles all around.
    const LEE: f32 = 0.35;
    /// The part of the wind at the height of the sea, what the way up adds to it, and the
    /// blocks over which it does so.
    const HEIGHT: (f32, f32, f32) = (0.7, 0.5, 80.);
    /// No mountain has more than this.
    const PEAK: f32 = 1.3;
    /// What the open sea adds.
    const SEA: f32 = 0.35;
    /// What each other mill costs, and how many of them count.
    const WAKE: (f32, u8) = (0.25, 2);

    /// Look around from a hub in eight directions, each at several angles. What is close
    /// hides more than what is far away.
    pub fn view(hub: BlockPos, blocks: impl Fn(BlockPos) -> bool) -> f32 {
        const WAYS: [(f32, f32); 8] = [
            (1., 0.),
            (0.71, 0.71),
            (0., 1.),
            (-0.71, 0.71),
            (-1., 0.),
            (-0.71, -0.71),
            (0., -1.),
            (0.71, -0.71),
        ];
        let views = WAYS
            .into_iter()
            .flat_map(|way| Self::RISES.map(|rise| (way, rise)));
        let mut sum = 0.;
        for ((x, z), rise) in views {
            // The tower of the mill itself stands right behind the hub.
            let hit = (3..=Self::VIEW).step_by(2).find(|&far| {
                // Only the way is short enough for these numbers.
                let way = Vec3::new(x, rise, z) * far as f32 + 0.5;
                blocks(BlockPos(hub.0 + way.floor().as_ivec3()))
            });
            sum += hit.map_or(1., |far| far as f32 / Self::VIEW as f32 * 0.5);
        }
        sum / (WAYS.len() * Self::RISES.len()) as f32
    }

    /// Tell what the height does.
    fn lift(&self) -> f32 {
        let (sea, more, way) = Self::HEIGHT;
        let up = (self.height - SEA_LEVEL) as f32;
        (sea + more * up / way).clamp(0.4, Self::PEAK)
    }

    /// Tell what the land around leaves.
    fn shelter(&self) -> f32 {
        Self::LEE + (1. - Self::LEE) * self.open
    }

    /// Tell what other mills leave.
    fn wake(&self) -> f32 {
        let (each, most) = Self::WAKE;
        1. - each * f32::from(self.crowd.min(most))
    }

    /// Tell which part of the fair wind arrives here.
    pub fn factor(&self) -> f32 {
        if self.roofed {
            return 0.;
        }
        let sea = 1. + Self::SEA * self.coast;
        self.lift() * self.shelter() * self.wake() * sea
    }

    /// Name what costs the most here, unless the place is good.
    pub fn flaw(&self) -> Option<SiteFlaw> {
        if self.roofed {
            return Some(SiteFlaw::Roofed);
        }
        let costs = [
            (self.shelter(), SiteFlaw::Hidden),
            (self.lift(), SiteFlaw::Low),
            (self.wake(), SiteFlaw::Crowded),
        ];
        let worst = costs.into_iter().min_by(|a, b| a.0.total_cmp(&b.0));
        worst.filter(|it| it.0 < 0.85).map(|(_, flaw)| flaw)
    }
}
