//! What the game tells the motions about a traveller, as plain numbers with names.
use serde::Deserialize;

use super::super::Side;

/// One number that motions can wait for or follow.
///
/// A new kind of action needs one more name here and somebody who sets it, and then only files.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(in crate::avatar) enum Signal {
    /// Blocks per second on the way, and upwards. Under water the way counts in all directions.
    Speed,
    Rise,
    /// Flags, which are either zero or one.
    Grounded,
    Flying,
    Sneaking,
    /// Lies flat in the water.
    Swimming,
    Wet,
    Climbing,
    /// Seconds in the air, and seconds since the feet came down again.
    Airborne,
    Landed,
    // Everything from here on belongs to one hand.
    /// Holds something and does nothing else.
    Hold,
    /// The way through a stroke, a bite, the draw of a bow and the aim of a throw.
    Swing,
    Bite,
    Bow,
    Throw,
    /// Holds an animal, or a shield before the body.
    Carry,
    Guard,
    /// The way through a cast and through pulling in, and a line that waits in the water.
    Cast,
    Reel,
    Angling,
    /// Swirls a pan.
    Pan,
}

impl Signal {
    const COUNT: usize = Self::Pan as usize + 1;
    /// What a hand does or does not, without anything in between.
    const HAND_FLAGS: [Self; 5] = [
        Self::Hold,
        Self::Carry,
        Self::Guard,
        Self::Angling,
        Self::Pan,
    ];

    /// Tell whether each hand has its own.
    pub(super) fn of_hand(self) -> bool {
        self as usize >= Self::Hold as usize
    }
}

/// All signals of one moment, as each side sees them. A way that nobody goes is no number,
/// which no motion waits for.
#[derive(Clone, Debug)]
pub(in crate::avatar) struct Signals([[f32; Signal::COUNT]; 2]);

impl Default for Signals {
    /// Start with hands that do nothing. Actions that have a way to go are nowhere on it.
    fn default() -> Self {
        let mut signals = Self([[f32::NAN; Signal::COUNT]; 2]);
        for flag in Signal::HAND_FLAGS {
            signals.set(flag, 0_u8);
        }
        signals
    }
}

impl Signals {
    /// Tell both sides something about the whole body.
    pub(in crate::avatar) fn set(
        &mut self,
        signal: Signal,
        value: impl Into<f32>,
    ) {
        let value = value.into();
        for side in Side::ALL {
            self.set_hand(side, signal, value);
        }
    }

    /// Tell something about one hand.
    pub(in crate::avatar) fn set_hand(
        &mut self,
        side: Side,
        signal: Signal,
        value: f32,
    ) {
        if let Some(slot) =
            side.select(self.0.each_mut()).get_mut(signal as usize)
        {
            *slot = value;
        }
    }

    /// Read a signal as this side sees it.
    pub(super) fn get(&self, side: Side, signal: Signal) -> f32 {
        let own = side.select(self.0.each_ref());
        own.get(signal as usize).copied().unwrap_or(f32::NAN)
    }
}
