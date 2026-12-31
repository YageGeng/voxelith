//! What players wear against the cold and against blows.
use std::path::PathBuf;

use serde::Deserialize;
use typed_builder::TypedBuilder;

use super::Force;
use crate::content::Quotable;

/// Which part of the body a garment covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GarmentSlot {
    Upper,
    Lower,
    /// Soft armor right over the clothes, against blows instead of the cold.
    Lining,
    /// Scales and rings over that.
    Mail,
    /// Whatever is stiff, over everything else.
    Plate,
}

impl GarmentSlot {
    /// In the order of the slots in the inventory.
    pub const ALL: [Self; 5] = [
        Self::Upper,
        Self::Lower,
        Self::Lining,
        Self::Mail,
        Self::Plate,
    ];
    /// What keeps the body warm, and wears down by the hour.
    pub const CLOTHES: [Self; 2] = [Self::Upper, Self::Lower];
    /// The layers of armor from the inside outwards, which wear down by blows.
    pub const ARMOR: [Self; 3] = [Self::Lining, Self::Mail, Self::Plate];

    /// Tell which slot of the inventory it goes into.
    pub fn index(self) -> usize {
        self as usize
    }

    /// Name the text for this part.
    pub fn key(self) -> &'static str {
        match self {
            Self::Upper => "garment.upper",
            Self::Lower => "garment.lower",
            Self::Lining => "garment.lining",
            Self::Mail => "garment.mail",
            Self::Plate => "garment.plate",
        }
    }

    /// Count the layers of armor that there can be beneath this one.
    fn beneath(self) -> usize {
        let layers = Self::ARMOR.iter();
        layers.take_while(|it| it.index() < self.index()).count()
    }
}

/// How much of a blow gets through to the body.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Armor {
    /// This much is taken off first.
    pub flat: f32,
    /// And this share of the rest.
    pub share: f32,
    /// Blows of a higher level get through more easily.
    pub level: u8,
    /// This share of the speed is lost under its weight.
    #[serde(default)]
    pub slows: f32,
    /// And so much more food goes into carrying it.
    #[serde(default)]
    pub hunger: f32,
    /// It takes so many layers beneath it to keep off all that it can.
    #[serde(default)]
    pub needs: u8,
    /// Arrows stray by so many degrees more, because the arms are stiff in it.
    #[serde(default)]
    pub sways: f32,
}

impl Quotable for Armor {
    /// Tell how much of a blow always gets through, and what better teeth do to the share that
    /// armor stops, in percent for each level and for so many levels at most. Each missing layer
    /// takes a part of that share as well.
    fn rule(field: &str) -> Option<f64> {
        Some(match field {
            "least" => Self::LEAST.into(),
            "pierced" => Self::percent(Self::PIERCED),
            "deepest" => Self::DEEPEST.into(),
            "gap" => Self::percent(Self::GAP),
            _ => return None,
        })
    }
}

impl Armor {
    /// A blow always does so much harm, or all that it had if that is less.
    const LEAST: f32 = 0.5;
    /// Each level of a blow above that of the armor takes this part of the share away.
    const PIERCED: f32 = 0.25;
    /// But never more than for so many levels.
    const DEEPEST: u8 = 3;
    /// Each layer that is missing beneath it takes this part of the share away.
    const GAP: f32 = 0.25;
    /// All layers together never take more of the speed or of the food than this.
    pub(crate) const HEAVIEST: f32 = 0.9;
    /// More degrees than this would no longer be a shot.
    const STIFFEST: f32 = 45.;

    /// Tell what is left of it over so many other layers. Nothing is missing any more after
    /// that.
    pub fn over(mut self, layers: u8) -> Self {
        let missing = self.needs.saturating_sub(layers);
        self.share *= 1. - Self::GAP * f32::from(missing);
        self.needs = 0;
        self
    }

    /// Weaken a blow.
    pub fn soften(self, Force { damage, level }: Force) -> f32 {
        let above = level.saturating_sub(self.level).min(Self::DEEPEST);
        let share = self.share * (1. - Self::PIERCED * f32::from(above));
        let rest = (damage - self.flat).max(0.) * (1. - share);
        rest.max(Self::LEAST.min(damage))
    }

    /// Check that some of every hard blow gets through, and that all that it needs fits beneath
    /// it.
    fn is_valid(self, slot: GarmentSlot) -> bool {
        self.flat.is_finite()
            && self.flat >= 0.
            && [self.share, self.slows]
                .iter()
                .all(|it| (0. ..1.).contains(it))
            && (0. ..=1.).contains(&self.hunger)
            && (0. ..=Self::STIFFEST).contains(&self.sways)
            && usize::from(self.needs) <= slot.beneath()
    }
}

/// Clothes, which keep a player warm and wear down by the hour. Armour wears down by the
/// blows that hit it.
#[derive(Debug, Clone, TypedBuilder)]
pub struct Garment {
    pub slot: GarmentSlot,
    /// How many degrees it adds while it is in good shape.
    pub warmth: f32,
    /// The game hours on the body, or the blows, that a new one lasts.
    pub life: u16,
    /// Covers the skin of whoever wears it.
    pub texture: PathBuf,
    #[builder(default)]
    pub armor: Option<Armor>,
    /// Water runs right through it, so that it warms a wet body less.
    #[builder(default)]
    pub soaks: bool,
}

impl Quotable for Garment {
    /// Tell how clothes wear out, with every share in percent.
    fn rule(field: &str) -> Option<f64> {
        Some(match field {
            "thin" => Self::percent(Self::THIN),
            "mends" => Self::percent(1. / f32::from(Self::MENDS)),
            _ => return None,
        })
    }

    /// Tell what the garment does for the body, and for how long.
    fn quote(&self, field: &str) -> Option<String> {
        Some(match field {
            "warmth" if self.warmth > 0. => self.warmth.to_string(),
            "worn" => self.life.to_string(),
            "flat" => self.armor?.flat.to_string(),
            "share" => Self::percent(self.armor?.share).to_string(),
            "slows" => Self::percent(self.armor?.slows).to_string(),
            "hunger" => Self::percent(self.armor?.hunger).to_string(),
            "needs" => self.armor?.needs.to_string(),
            "sways" => self.armor?.sways.to_string(),
            _ => return None,
        })
    }
}

impl Garment {
    /// Below this share of its life a garment gets thin.
    const THIN: f32 = 0.5;
    /// What one portion of material mends, as a part of its whole life.
    const MENDS: u16 = 4;

    /// Tell how many degrees a worn garment still adds to a dry body.
    pub fn warmth(&self, left: u16) -> f32 {
        let share = f32::from(left) / f32::from(self.life);
        self.warmth * (share / Self::THIN).min(1.)
    }

    /// Tell how many it adds to a body that is this wet, from zero to one.
    pub(crate) fn warms(&self, left: u16, wetness: f32) -> f32 {
        let dry = if self.soaks { 1. - wetness } else { 1. };
        self.warmth(left) * dry.max(0.)
    }

    /// Patch a garment with one portion of material, unless it is as good as new.
    pub(crate) fn mended(&self, left: u16) -> Option<u16> {
        let patch = self.life.div_ceil(Self::MENDS);
        (left < self.life).then(|| left.saturating_add(patch).min(self.life))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct GarmentFile {
    pub(super) slot: GarmentSlot,
    #[serde(default)]
    pub(super) warmth: f32,
    /// How long clothes last, and nothing else.
    pub(super) hours: Option<u16>,
    /// How many blows armour takes, together with what it does to them.
    pub(super) blows: Option<u16>,
    pub(super) armor: Option<Armor>,
    #[serde(default)]
    pub(super) soaks: bool,
    pub(super) texture: String,
}

impl GarmentFile {
    /// Find how long it lasts, unless it mixes up what belongs to clothes and to armour.
    pub(super) fn life(&self) -> Option<u16> {
        let warms = self.warmth.is_finite() && self.warmth >= 0.;
        // Nothing soaks that does not warm either.
        let warms = warms && (!self.soaks || self.warmth > 0.);
        let life = match (self.slot, self.hours, self.blows, self.armor) {
            (
                GarmentSlot::Lining | GarmentSlot::Mail | GarmentSlot::Plate,
                None,
                life,
                Some(armor),
            ) => life.filter(|_| armor.is_valid(self.slot) && warms),
            (GarmentSlot::Upper | GarmentSlot::Lower, life, None, None) => {
                life.filter(|_| warms && self.warmth > 0.)
            },
            _ => None,
        };
        life.filter(|&life| life > 0)
    }
}
