//! How much of something a world has, as whoever creates it decides.
use serde::{Deserialize, Serialize};

/// How much washing sand yields, or how many lodes of ore there are.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum Abundance {
    Scarce,
    #[default]
    Standard,
    Rich,
}

impl Abundance {
    /// Multiply the chance of whatever the rule is about.
    pub fn factor(self) -> f32 {
        match self {
            Self::Scarce => 0.5,
            Self::Standard => 1.,
            Self::Rich => 2.,
        }
    }
}
