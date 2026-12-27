//! How far a card of a plant may move, in the few bits that a vertex has left for it.
use voxelith_core::WindMode;

/// The motion of one plant from its root to its tip.
///
/// The shader turns the byte of [`Self::at`] into a movement. Its lowest three bits count
/// steps of the way, and the next two tell bending plants from leaves and from those that
/// follow the current.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Sway {
    mode: WindMode,
    /// The way of the tip in blocks for every block above the root.
    slope: f32,
    /// The longest way in blocks, which no corner may exceed. The enlarged cards of a
    /// distant plant can stand out above its tip.
    most: f32,
}

impl Sway {
    /// The bits that hold the steps, of which a corner has at most this many.
    pub(super) const STEPS: u8 = 7;
    /// Trembles on the spot, instead of bending from the root.
    pub(super) const LEAVES: u8 = 1 << 3;
    /// Follows the current instead of the wind.
    pub(super) const CURRENT: u8 = 2 << 3;
    /// Stands still.
    pub(super) const STILL: Self = Self {
        mode: WindMode::None,
        slope: 0.,
        most: 0.,
    };

    /// Bend a plant of this height in blocks.
    ///
    /// It bends in a straight line, so that blossoms stay on their stems. A plant smaller
    /// than others of its mode is as stiff as their lower parts.
    pub(super) fn new(mode: WindMode, height: f32) -> Self {
        // The way of the tip in the strongest wind, and the usual height of such a plant.
        let (most, usual) = match mode {
            WindMode::Weak => (0.04, 0.5),
            WindMode::Normal => (0.1, 0.8),
            WindMode::Tall => (0.16, 1.5),
            WindMode::None | WindMode::Leaves | WindMode::Aquatic => (0., 1.),
        };
        Self {
            mode,
            slope: most / height.max(usual),
            most,
        }
    }

    /// The way in blocks that the shader gives to a number of steps in the strongest wind.
    ///
    /// The steps are finer near the ground, where most plants end.
    fn reach(steps: u8) -> f32 {
        0.02 * f32::from(steps) + 0.01 * f32::from(steps.saturating_sub(5))
    }

    /// Encode the motion of a corner at a height in blocks above the root.
    #[expect(
        clippy::cast_sign_loss,
        reason = "the steps are clamped to three bits"
    )]
    pub(super) fn at(self, height: f32) -> u8 {
        match self.mode {
            WindMode::None => 0,
            WindMode::Leaves => Self::LEAVES | Self::STEPS,
            WindMode::Aquatic => {
                let steps = (2. * height).round().clamp(0., 7.) as u8;
                Self::CURRENT | steps
            },
            WindMode::Weak | WindMode::Normal | WindMode::Tall => {
                let way = (self.slope * height).min(self.most);
                // Half a step more rounds to the nearest one.
                (1..=Self::STEPS)
                    .take_while(|&steps| {
                        way >= (Self::reach(steps - 1) + Self::reach(steps))
                            / 2.
                    })
                    .last()
                    .unwrap_or_default()
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every mode reaches the way of its design at the tip, never more, and none at the root.
    #[test]
    fn tips_stay_within_the_way_of_their_mode() {
        for (mode, heights, most) in [
            (WindMode::Weak, [0.3, 0.5, 0.9], 0.04),
            (WindMode::Normal, [0.4, 0.8, 1.1], 0.1),
            (WindMode::Tall, [0.9, 1.6, 2.1], 0.16),
        ] {
            let tips = heights.map(|height| {
                let sway = Sway::new(mode, height);
                assert_eq!(sway.at(0.), 0, "{mode:?}");
                let ways: Vec<_> = (0..=20)
                    .map(|n| {
                        let up = height * n as f32 / 20.;
                        let way = Sway::reach(sway.at(up));
                        // Whatever hangs on a stem stays there, up to half a pixel.
                        let stem = sway.slope * up;
                        assert!((way - stem).abs() <= 0.0151, "{mode:?}");
                        way
                    })
                    .collect();
                assert!(ways.is_sorted(), "{mode:?}");
                ways.last().copied().unwrap()
            });
            assert!(tips.is_sorted() && tips[0] < most, "{mode:?} {tips:?}");
            assert!((tips[2] - most).abs() < 1e-6, "{mode:?} {tips:?}");
        }
    }

    /// A tilted card of a distant plant grows beyond the tip, but bends no farther.
    #[test]
    fn nothing_moves_farther_than_the_tip() {
        for mode in [WindMode::Weak, WindMode::Normal, WindMode::Tall] {
            let sway = Sway::new(mode, 2.);
            assert_eq!(sway.at(2.), sway.at(3.), "{mode:?}");
        }
    }

    /// The shader repeats the bits and the steps, because it cannot import them.
    #[test]
    fn shader_reads_the_same_bits() {
        let source = include_str!("../../voxelith-client/src/render/wind.wesl");
        let [leaves, current] = [Sway::LEAVES, Sway::CURRENT].map(|b| b >> 3);
        for line in [
            format!("const leaves = {leaves}u;"),
            format!("const current = {current}u;"),
            "0.02 * count + 0.01 * max(count - 5.0, 0.0)".to_owned(),
        ] {
            assert!(source.contains(&line), "{line}");
        }
    }

    /// Leaves move as a whole, a stem follows the current, and the rest stands still.
    #[test]
    fn modes_fill_different_bits() {
        let at = |mode, height| Sway::new(mode, 1.).at(height);
        assert_eq!(at(WindMode::Leaves, 0.), at(WindMode::Leaves, 0.7));
        assert_eq!(at(WindMode::Leaves, 0.), 0b01_111);
        assert_eq!(at(WindMode::Aquatic, 1.), 0b10_010);
        assert_eq!(at(WindMode::Aquatic, 9.), 0b10_111);
        assert_eq!(at(WindMode::None, 1.), 0);
        assert_eq!(Sway::STILL.at(1.), 0);
    }
}
