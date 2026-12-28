//! What players hold to work, to fight and to fish.
use std::time::Duration;

use serde::Deserialize;
use typed_builder::TypedBuilder;

use super::{ItemId, ItemRegistry, TagId};
use crate::{
    ItemModel, ItemStack,
    content::Quotable,
    content::{ContentError, model::Textures},
    shape::ShapeFile,
};

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum ToolKind {
    Pickaxe,
    Axe,
    Shovel,
    Knife,
    // Ignition consumes wear separately from mining.
    Firestarter,
    // These two change the blocks that name them, and the last one is a weapon.
    Hoe,
    Hammer,
    Spear,
    // Draws arrows out of the bag of its owner.
    Bow,
    // Catches an animal, which follows whoever holds the other end.
    Rope,
    // Wears down by the blows that it stops.
    Shield,
    // Brings up fish, each of which wears it down.
    Rod,
}

impl ToolKind {
    /// Tell whether a block may ask for this kind of tool to be mined.
    pub(in crate::content) fn mines(self) -> bool {
        matches!(self, Self::Pickaxe | Self::Axe | Self::Shovel | Self::Knife)
    }
}

/// Anything that wears down in the hand.
#[derive(Debug, Clone, TypedBuilder)]
pub struct ToolDef {
    pub gear: Gear,
    pub tier: u8,
    pub speed: f32,
    pub durability: u16,
}

impl Quotable for ToolDef {
    /// Tell how long the tool lasts, and what only its kind can do.
    fn quote(&self, field: &str) -> Option<String> {
        Some(match (field, &self.gear) {
            ("uses", _) => self.durability.to_string(),
            ("stab", Gear::Spear(weapon)) => weapon.stab.to_string(),
            ("throw", Gear::Spear(weapon)) => weapon.thrown.to_string(),
            ("damage", Gear::Bow { bow, .. }) => bow.damage[1].to_string(),
            ("draw", Gear::Bow { bow, .. }) => {
                bow.draw.as_secs_f32().to_string()
            },
            ("lowered", Gear::Shield(shield)) => shield.lowered.to_string(),
            ("raised", Gear::Shield(shield)) => shield.raised.to_string(),
            _ => return None,
        })
    }
}

impl ToolDef {
    /// Name the kind of this tool, whatever else it is good for.
    pub fn kind(&self) -> ToolKind {
        self.gear.kind()
    }
}

/// The kind of a tool, with everything that only this kind has.
#[derive(Debug, Clone)]
pub enum Gear {
    Pickaxe,
    Axe,
    Shovel,
    Knife,
    Firestarter,
    Hoe,
    Hammer,
    Rope,
    Spear(WeaponDef),
    Bow {
        bow: BowDef,
        /// What it looks like while it is drawn, from slack to full.
        drawn: Box<[ItemModel]>,
    },
    Shield(Shield),
    Rod(Angling),
}

impl Gear {
    /// Name the kind for whatever only asks for one, such as a block or a recipe.
    pub fn kind(&self) -> ToolKind {
        match self {
            Self::Pickaxe => ToolKind::Pickaxe,
            Self::Axe => ToolKind::Axe,
            Self::Shovel => ToolKind::Shovel,
            Self::Knife => ToolKind::Knife,
            Self::Firestarter => ToolKind::Firestarter,
            Self::Hoe => ToolKind::Hoe,
            Self::Hammer => ToolKind::Hammer,
            Self::Rope => ToolKind::Rope,
            Self::Spear(_) => ToolKind::Spear,
            Self::Bow { .. } => ToolKind::Bow,
            Self::Shield(_) => ToolKind::Shield,
            Self::Rod(_) => ToolKind::Rod,
        }
    }

    /// Translate what a rod brings up. The arrows of a bow are a tag, which keeps its ID.
    pub(super) fn remap(
        &mut self,
        product: impl Fn(ItemId) -> Result<ItemId, ContentError>,
    ) -> Result<(), ContentError> {
        match self {
            Self::Rod(Angling { catch, seconds: _ }) => {
                *catch = product(*catch)?;
            },
            Self::Pickaxe
            | Self::Axe
            | Self::Shovel
            | Self::Knife
            | Self::Firestarter
            | Self::Hoe
            | Self::Hammer
            | Self::Rope
            | Self::Spear(_)
            | Self::Bow { .. }
            | Self::Shield(_) => {},
        }
        Ok(())
    }

    /// Lend the models of a bow that is drawn. No other gear changes its look.
    pub fn drawn(&self) -> &[ItemModel] {
        match self {
            Self::Bow { drawn, .. } => drawn,
            _ => &[],
        }
    }
}

/// The part of an item file that every tool has.
#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ToolFile {
    pub(super) kind: ToolKind,
    pub(super) tier: u8,
    pub(super) speed: f32,
    pub(super) durability: u16,
}

/// How much of a blow from the front a shield stops.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Shield {
    /// While it only hangs from the arm.
    pub lowered: f32,
    /// While its owner crouches behind it.
    pub raised: f32,
}

impl Shield {
    /// It covers this much to either side of the view, as a cosine.
    pub const ARC: f64 = 0.5;

    /// Check that crouching is worth it.
    pub(super) fn is_valid(self) -> bool {
        0. <= self.lowered
            && self.lowered <= self.raised
            && self.raised.is_finite()
    }
}

/// How much health a weapon takes, in the hand and in flight.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WeaponDef {
    pub stab: f32,
    #[serde(rename = "throw")]
    pub thrown: f32,
}

impl Quotable for WeaponDef {
    /// Tell how players use any weapon.
    fn rule(field: &str) -> Option<f64> {
        Some(match field {
            "aim" => Self::AIM_DURATION.as_secs_f64(),
            "stab" => Self::REACH,
            _ => return None,
        })
    }
}

impl WeaponDef {
    /// How far a stab reaches from the eye, in blocks.
    pub const REACH: f64 = 3.5;
    /// The shortest time between two stabs of one player.
    pub const STAB_INTERVAL: Duration = Duration::from_millis(800);
    /// How long a player aims before the weapon leaves the hand.
    pub const AIM_DURATION: Duration = Duration::from_millis(600);
    /// How fast a weapon leaves the hand, in blocks per second.
    pub const THROW_SPEED: f32 = 22.;

    /// Check that both ways to use the weapon hurt.
    pub(super) fn hurts(self) -> bool {
        [self.stab, self.thrown]
            .iter()
            .all(|damage| damage.is_finite() && *damage > 0.)
    }
}

/// How a bow shoots, from the shortest draw to the full one.
#[derive(Debug, Clone, Copy, PartialEq, TypedBuilder)]
pub struct BowDef {
    /// Whatever carries this tag flies from its string.
    pub arrows: TagId,
    pub damage: [f32; 2],
    /// Blocks per second.
    pub speed: [f32; 2],
    /// The largest angle in degrees between the sight and the arrow.
    pub spread: [f32; 2],
    /// The time of a full draw. Holding on any longer changes nothing.
    pub draw: Duration,
}

/// What one arrow does that has been drawn for some time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shot {
    pub damage: f32,
    pub speed: f32,
    pub spread: f32,
}

impl Quotable for BowDef {
    /// Tell how players shoot with any bow.
    fn rule(field: &str) -> Option<f64> {
        (field == "shortest").then(|| Self::SHORTEST.as_secs_f64())
    }
}

impl BowDef {
    /// A shorter pull only lets the string go slack again.
    pub const SHORTEST: Duration = Duration::from_millis(300);
    /// Nobody aims well on the move.
    pub const MOVING_SPREAD: f32 = 2.;

    /// Tell whether something can fly from the string.
    pub fn fits(&self, stack: &ItemStack, items: &ItemRegistry) -> bool {
        let def = items.def(stack.item);
        def.is_some_and(|def| def.tags.contains(&self.arrows))
    }

    /// Tell how far a bow is drawn, from zero to one.
    pub fn power(&self, held: Duration) -> f32 {
        let span = self.draw.saturating_sub(Self::SHORTEST).as_secs_f32();
        let drawn = held.saturating_sub(Self::SHORTEST).as_secs_f32();
        (drawn / span.max(f32::EPSILON)).min(1.)
    }

    /// Let go of the string, which does nothing after a short pull.
    pub fn release(&self, held: Duration) -> Option<Shot> {
        let power = self.power(held);
        let at = |[weak, full]: [f32; 2]| weak + (full - weak) * power;
        (held >= Self::SHORTEST).then(|| Shot {
            damage: at(self.damage),
            speed: at(self.speed),
            spread: at(self.spread),
        })
    }
}

/// What hangs on the line of a fishing rod in the end.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Angling {
    pub catch: ItemId,
    /// How long a bite takes on average where the water is full of fish.
    pub seconds: f32,
}

impl Quotable for Angling {
    /// Tell how players fish with any rod.
    fn rule(field: &str) -> Option<f64> {
        Some(match field {
            "reach" => Self::REACH,
            "bite" => Self::BITE.as_secs_f64(),
            _ => return None,
        })
    }
}

impl Angling {
    /// How far the float flies.
    pub const REACH: f64 = 8.;
    /// Whoever walks farther away than this tears the line out of the water.
    pub const LENGTH: f64 = 12.;
    /// The fish lets go again after this time.
    pub const BITE: Duration = Duration::from_millis(1500);
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AnglingFile {
    pub(super) catch: String,
    pub(super) seconds: f32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct BowFile {
    pub(super) arrows: String,
    pub(super) damage: [f32; 2],
    pub(super) speed: [f32; 2],
    pub(super) spread: [f32; 2],
    pub(super) seconds: f32,
    #[serde(default)]
    pub(super) drawn: Vec<DrawnFile>,
}

/// How a bow looks at one stage of its draw.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DrawnFile {
    #[serde(deserialize_with = "ShapeFile::deserialize_model")]
    pub(super) model: Option<ShapeFile>,
    // The string is thinner than any box.
    pub(super) cards: Option<String>,
    pub(super) textures: Textures,
}

impl BowFile {
    /// Check that a longer draw only makes the shot better.
    pub(super) fn is_valid(&self) -> bool {
        let rises = |[weak, full]: [f32; 2]| {
            weak > 0. && weak <= full && full.is_finite()
        };
        let [wide, narrow] = self.spread;
        rises(self.damage)
            && rises(self.speed)
            && 0. <= narrow
            && narrow <= wide
            && wide <= 45.
            && self.seconds > BowDef::SHORTEST.as_secs_f32()
            && self.seconds <= 10.
    }
}
