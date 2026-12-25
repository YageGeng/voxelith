//! The hours of darkness, in which beds work and a roof counts.

/// The night as the players know it, in hours of the day.
pub struct Night;

impl Night {
    /// From this hour on people lie down.
    pub const EVENING: f64 = 19.;
    /// The last hour at which it is still worth lying down.
    pub const LAST_CALL: f64 = 5.;
    /// Everybody gets up at this hour.
    pub const MORNING: f64 = 6.;

    /// Check whether an hour of the day belongs to the time for beds.
    pub fn contains(hour: f64) -> bool {
        !(Self::LAST_CALL..Self::EVENING).contains(&hour)
    }
}
