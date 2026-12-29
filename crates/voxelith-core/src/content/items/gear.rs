//! What players hold to work, to fight and to fish.
use std::time::Duration;

use serde::Deserialize;
use typed_builder::TypedBuilder;

use super::{Angling, ItemId, ItemRegistry, TagId};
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
    // Stabs faster than a spear, but nobody throws it.
    Sword,
    // More boards and firewood out of a log than an axe gets.
    Saw,
    // Breaks metal up into bits.
    Chisel,
    // Cuts like a knife, a square of plants at a time.
    Sickle,
    // Takes the wool off animals.
    Shears,
    // Tells what is in the rock, and breaks it like a pickaxe.
    Prospector,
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
    /// Name the key of its name in the language files, whatever it is made of.
    pub fn key(self) -> &'static str {
        match self {
            Self::Pickaxe => "handbook.pickaxe",
            Self::Axe => "handbook.axe",
            Self::Shovel => "handbook.shovel",
            Self::Knife => "handbook.knife",
            Self::Firestarter => "handbook.firestarter",
            Self::Hoe => "handbook.hoe",
            Self::Hammer => "handbook.hammer",
            Self::Spear => "handbook.spear",
            Self::Bow => "handbook.bow",
            Self::Rope => "handbook.rope",
            Self::Shield => "handbook.shield",
            Self::Rod => "handbook.rod",
            Self::Sword => "handbook.sword",
            Self::Saw => "handbook.saw",
            Self::Chisel => "handbook.chisel",
            Self::Sickle => "handbook.sickle",
            Self::Shears => "handbook.shears",
            Self::Prospector => "handbook.prospector",
        }
    }

    /// Tell whether a block may ask for this kind of tool to be mined.
    pub(in crate::content) fn mines(self) -> bool {
        matches!(self, Self::Pickaxe | Self::Axe | Self::Shovel | Self::Knife)
    }

    /// Tell whether this kind does the work of another one on a block. A sickle cuts
    /// whatever a knife does, and a prospecting pick breaks what a pickaxe does.
    pub fn serves_as(self, wanted: Self) -> bool {
        self == wanted
            || matches!(
                (self, wanted),
                (Self::Sickle, Self::Knife) | (Self::Prospector, Self::Pickaxe)
            )
    }
}

/// Anything that wears down in the hand.
#[derive(Debug, Clone, TypedBuilder)]
pub struct ToolDef {
    pub gear: Gear,
    pub tier: u8,
    pub speed: f32,
    pub durability: u16,
    /// How many cells one use reaches: a hoe in a row, and a sickle in a square of this edge.
    #[builder(default = 1)]
    pub sweep: u8,
}

impl Quotable for ToolDef {
    /// Tell how long the tool lasts, and what only its kind can do.
    fn quote(&self, field: &str) -> Option<String> {
        Some(match (field, &self.gear) {
            ("uses", _) => self.durability.to_string(),
            ("stab", Gear::Spear(weapon)) => weapon.stab.to_string(),
            ("throw", Gear::Spear(weapon)) => weapon.thrown.to_string(),
            ("stab", Gear::Sword(sword)) => sword.stab.to_string(),
            ("reach", Gear::Sword(sword)) => sword.reach.to_string(),
            ("pause", Gear::Sword(sword)) => sword.seconds.to_string(),
            ("sweep", _) => self.sweep.to_string(),
            ("speed", _) => self.speed.to_string(),
            ("damage", Gear::Bow { bow, .. }) => bow.damage[1].to_string(),
            ("draw", Gear::Bow { bow, .. }) => {
                bow.draw.as_secs_f32().to_string()
            },
            ("lowered", Gear::Shield(shield)) => shield.lowered.to_string(),
            ("raised", Gear::Shield(shield)) => shield.raised.to_string(),
            (field, Gear::Rod(rod)) => return rod.quote(field),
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
    Saw,
    Chisel,
    Sickle,
    Shears,
    Prospector,
    Spear(WeaponDef),
    Sword(SwordDef),
    Bow {
        bow: BowDef,
        /// What it looks like while it is drawn, from slack to full.
        drawn: Box<[ItemModel]>,
    },
    Shield(Shield),
    Rod(Box<Angling>),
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
            Self::Saw => ToolKind::Saw,
            Self::Chisel => ToolKind::Chisel,
            Self::Sickle => ToolKind::Sickle,
            Self::Shears => ToolKind::Shears,
            Self::Prospector => ToolKind::Prospector,
            Self::Spear(_) => ToolKind::Spear,
            Self::Sword(_) => ToolKind::Sword,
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
            Self::Rod(rod) => rod.remap(product)?,
            Self::Pickaxe
            | Self::Axe
            | Self::Shovel
            | Self::Knife
            | Self::Firestarter
            | Self::Hoe
            | Self::Hammer
            | Self::Rope
            | Self::Saw
            | Self::Chisel
            | Self::Sickle
            | Self::Shears
            | Self::Prospector
            | Self::Spear(_)
            | Self::Sword(_)
            | Self::Bow { .. }
            | Self::Shield(_) => {},
        }
        Ok(())
    }

    /// Tell how this gear stabs, if it is a weapon for the hand. Both ends of a session time
    /// and measure their stabs by it.
    pub fn thrust(&self) -> Option<Thrust> {
        Some(match self {
            Self::Spear(weapon) => Thrust {
                force: Force {
                    damage: weapon.stab,
                    level: weapon.level,
                },
                reach: WeaponDef::REACH,
                interval: WeaponDef::STAB_INTERVAL,
            },
            Self::Sword(sword) => Thrust {
                force: Force {
                    damage: sword.stab,
                    level: sword.level,
                },
                reach: sword.reach,
                interval: Duration::from_secs_f32(sword.seconds),
            },
            _ => return None,
        })
    }

    /// Lend the models of a bow that is drawn. No other gear changes its look.
    pub fn drawn(&self) -> &[ItemModel] {
        match self {
            Self::Bow { drawn, .. } => drawn,
            _ => &[],
        }
    }

    /// Lend the model of what flies off a rod at the end of its line.
    pub fn float(&self) -> Option<&ItemModel> {
        match self {
            Self::Rod(rod) => Some(&rod.float),
            _ => None,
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
    /// Only hoes and sickles can reach more than one cell.
    pub(super) sweep: Option<u8>,
}

impl ToolFile {
    /// The widest row that a tool can have.
    const WIDEST: u8 = 5;

    /// Check that there is a cell in the middle, and that this kind works on several at all.
    pub(super) fn sweeps(&self) -> bool {
        self.sweep.is_none_or(|sweep| {
            matches!(self.kind, ToolKind::Hoe | ToolKind::Sickle)
                && sweep % 2 == 1
                && sweep <= Self::WIDEST
        })
    }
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

/// How hard a blow is, whoever or whatever it comes from.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Force {
    pub damage: f32,
    /// Tells how well it gets through armor, see [`super::Armor::soften`].
    pub level: u8,
}

/// How much health a weapon takes, in the hand and in flight.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WeaponDef {
    pub stab: f32,
    #[serde(rename = "throw")]
    pub thrown: f32,
    pub level: u8,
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

/// One stab with a weapon in the hand.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Thrust {
    pub force: Force,
    /// How far it goes from the eye, in blocks.
    pub reach: f64,
    /// The shortest time until the next one.
    pub interval: Duration,
}

/// A weapon that never leaves the hand.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SwordDef {
    pub stab: f32,
    pub reach: f64,
    /// The time between two stabs.
    pub seconds: f32,
    pub level: u8,
}

impl SwordDef {
    /// Check that it hurts, reaches somebody and rests in between. No weapon reaches beyond
    /// a spear, because the server lets no hand go farther.
    pub(super) fn is_valid(self) -> bool {
        self.stab.is_finite()
            && self.stab > 0.
            && 0. < self.reach
            && self.reach <= WeaponDef::REACH
            && (0.1..=10.).contains(&self.seconds)
    }
}

/// How a bow shoots, from the shortest draw to the full one.
#[derive(Debug, Clone, Copy, PartialEq, TypedBuilder)]
pub struct BowDef {
    /// Whatever carries this tag flies from its string.
    pub arrows: TagId,
    pub damage: [f32; 2],
    pub level: u8,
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
    pub force: Force,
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
            force: Force {
                damage: at(self.damage),
                level: self.level,
            },
            speed: at(self.speed),
            spread: at(self.spread),
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct BowFile {
    pub(super) arrows: String,
    pub(super) damage: [f32; 2],
    pub(super) level: u8,
    pub(super) speed: [f32; 2],
    pub(super) spread: [f32; 2],
    pub(super) seconds: f32,
    #[serde(default)]
    pub(super) drawn: Vec<LookFile>,
}

/// How a bow looks at one stage of its draw, or the float of a rod.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LookFile {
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
