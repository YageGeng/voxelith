//! Char firewood in piles that no air reaches, and tell what is left in the end.
//!
//! All piles that touch each other make one kiln. It needs no block of its own, only earth or
//! stone around it. Time counts in whole seconds, so that an absence of any length adds up to
//! the very same result as the single steps of somebody who stays there.
use std::{
    collections::{HashSet, VecDeque},
    ops::RangeInclusive,
    sync::Arc,
};

use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use crate::{
    AirSide, BlockId, BlockPos, BlockRegistry, CellState, Content, Face,
    FireContent, ItemId, ItemRegistry, ItemStack, Lighter, Space, Survey,
    content::Quotable,
};

/// Everything that a pack names for a kiln of firewood.
#[derive(Clone, Copy, Debug, PartialEq, Eq, TypedBuilder)]
pub struct Charring {
    /// The cold piles of one bundle up to four.
    pub piles: [BlockId; 4],
    pub lit: BlockId,
    pub firewood: ItemId,
    pub charcoal: ItemId,
}

/// Why air gets to a pile on one side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoverFlaw {
    /// Nothing is there, or only a space that is not closed itself.
    Air,
    /// The block there burns, or it is neither earth nor pottery nor stone.
    Unfit,
    /// The next pile does not burn yet.
    Unlit,
}

/// What surrounds all piles of one kiln.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cover {
    /// The first side that lets the air in, from the pile where the search began.
    pub flaw: Option<(AirSide, CoverFlaw)>,
    /// Something beside the piles is not loaded, so without a flaw nobody can tell.
    pub unknown: bool,
    /// The piles beside a closed space with air in it.
    pub hollow: HashSet<BlockPos>,
}

impl Quotable for Charring {
    /// Tell how much a pile takes and gives, and how long it has to smoulder.
    fn rule(field: &str) -> Option<f64> {
        Some(match field {
            "bundle" => Self::BUNDLE.into(),
            "full" => Self::FULL.into(),
            "most" => Self::MOST as f64,
            "ripe" => Smoulder::RIPE,
            "best" => Smoulder::BEST,
            "early" => Smoulder::BEST - Smoulder::GOOD,
            "late" => Smoulder::BEST + Smoulder::GOOD,
            "grace" => f64::from(Smoulder::GRACE) / 3600.,
            "rain" => f64::from(Smoulder::WET) / f64::from(Smoulder::DRY),
            "pile" => Smoulder::USUAL.into(),
            "crowd" => Smoulder::CROWD.into(),
            "crowded" => Smoulder::CROWDED.into(),
            "hollow" => Smoulder::HOLLOW.into(),
            "least" => Smoulder::LEAST.into(),
            _ => return None,
        })
    }
}

impl Charring {
    /// The firewood that a hand adds to a pile at once.
    pub const BUNDLE: u8 = 8;
    pub const FULL: u8 = Self::BUNDLE * 4;
    /// How many piles one flame lights.
    pub const MOST: usize = 32;
    /// How many piles anybody looks at together. Several fires can join their kilns.
    pub const JOINED: usize = 256;

    /// Count the firewood in a cold pile.
    pub fn logs(&self, block: BlockId) -> Option<u8> {
        let bundles = self.piles.iter().position(|&pile| pile == block)?;
        Some((bundles as u8 + 1) * Self::BUNDLE)
    }

    /// Tell a pile, cold or burning, from everything else.
    pub fn is_pile(&self, block: BlockId) -> bool {
        block == self.lit || self.piles.contains(&block)
    }

    /// Name what a cold pile becomes with another bundle. A full one has no room.
    pub fn grown(&self, block: BlockId) -> Option<BlockId> {
        let bundles = self.piles.iter().position(|&pile| pile == block)?;
        self.piles.get(bundles + 1).copied()
    }

    /// List the piles that touch each other, in the order of their distance from the first.
    pub fn joined(
        start: BlockPos,
        most: usize,
        belongs: impl Fn(BlockPos) -> bool,
    ) -> Vec<BlockPos> {
        let mut seen = HashSet::from([start]);
        let mut next = VecDeque::from([start]);
        let mut found = Vec::new();
        while found.len() < most
            && let Some(pos) = next.pop_front()
        {
            found.push(pos);
            for face in Face::ALL {
                let beside = BlockPos(pos.0 + face.normal());
                if belongs(beside) && seen.insert(beside) {
                    next.push_back(beside);
                }
            }
        }
        found
    }

    /// Look at everything around the piles of one kiln, on both ends by this same rule.
    ///
    /// A side is closed by another pile, by a firm block that does not burn, or by a space
    /// that is closed itself, which `survey` finds out.
    pub fn cover(
        &self,
        piles: &[BlockPos],
        blocks: &BlockRegistry,
        cell: impl Fn(BlockPos) -> Option<CellState>,
        mut survey: impl FnMut(BlockPos) -> Arc<Survey>,
    ) -> Cover {
        let mut cover = Cover::default();
        let block = |pos: BlockPos| {
            // Nothing but air lies above and below the world.
            if pos.in_world() {
                cell(pos).map(|cell| cell.block)
            } else {
                Some(BlockId::AIR)
            }
        };
        for &pile in piles {
            let lit = block(pile) == Some(self.lit);
            for face in Face::ALL {
                let beside = BlockPos(pile.0 + face.normal());
                let Some(next) = block(beside) else {
                    cover.unknown = true;
                    continue;
                };
                let flaw = if next == self.lit {
                    None
                } else if self.is_pile(next) {
                    lit.then_some(CoverFlaw::Unlit)
                } else if let Some(def) = blocks.shut(next)
                    && def.seals(face.opposite())
                {
                    (!def.cellar_wall).then_some(CoverFlaw::Unfit)
                } else {
                    match survey(beside).space {
                        Space::Closed(_) => {
                            cover.hollow.insert(pile);
                            None
                        },
                        Space::Unknown => {
                            cover.unknown = true;
                            None
                        },
                        Space::Filled | Space::Drafty => Some(CoverFlaw::Air),
                    }
                };
                if let Some(flaw) = flaw
                    && cover.flaw.is_none()
                {
                    cover.flaw = Some(((pile, face), flaw));
                }
            }
        }
        cover
    }

    /// Find the block over the piles on which the rain falls, or nothing below open air.
    pub fn roof(
        pile: BlockPos,
        blocks: &BlockRegistry,
        cell: impl Fn(BlockPos) -> Option<CellState>,
    ) -> Option<BlockPos> {
        let above = (1..).map(|y| BlockPos(pile.0 + glam::IVec3::Y * y));
        above.take_while(|at| at.in_world()).find(|&at| {
            cell(at).is_none_or(|cell| blocks.stops_rain(cell.block))
        })
    }
}

/// One burning pile, with everything that decides what is left of it.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TypedBuilder,
)]
pub struct Smoulder {
    /// How much firewood somebody has set on fire.
    pub logs: u8,
    /// The whole second of world time up to which the rest holds. Zero waits for a clock.
    #[builder(default)]
    pub at: u64,
    /// How long it has smouldered, in tenths of a second. Rain on the roof slows this down.
    #[builder(default)]
    pub charred: u32,
    /// For how many seconds the air got to it.
    #[builder(default)]
    pub aired: u32,
    /// Whether the air gets to it since the last look.
    #[builder(default = true)]
    pub open: bool,
    /// Whether there was air in a closed space beside it at the last look.
    #[builder(default)]
    pub hollow: bool,
    /// Whether rain reaches the roof.
    #[builder(default)]
    pub wet: bool,
    /// How many piles were in the same kiln while it was closed.
    #[builder(default = 1)]
    pub piles: u8,
}

/// How far a pile has come, by which players see and hear it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CharStage {
    /// The air feeds the flames.
    Open,
    /// It is closed, but most of the wood is still wood.
    Raw,
    /// Somebody who opens it now gets charcoal.
    Ripe,
    /// The best time is over.
    Late,
}

impl Smoulder {
    /// The hours after which there is any charcoal.
    pub const RIPE: f64 = 12.;
    /// The hours after which there is most of it.
    pub const BEST: f64 = 18.;
    /// Within so many hours of that, at least four fifths are left.
    const GOOD: f64 = 4.5;
    const GOOD_SHARE: f64 = 0.8;
    /// However late somebody comes, this share does not turn into ash.
    const LAST_SHARE: f64 = 0.5;
    /// The seconds in the open that cost nothing.
    pub const GRACE: u32 = 1800;
    /// The share that every hour in the open takes after that.
    const LOSS: f64 = 0.1;
    /// How much each second counts under a dry roof and under a wet one.
    const DRY: u32 = 10;
    const WET: u32 = 7;
    /// Nothing gets any worse after so many tenths of a second.
    const SPENT: u32 = 48 * 3600 * Self::DRY;
    /// The pieces in a full pile that stands alone, among many, or beside empty space.
    const USUAL: u16 = 6;
    const CROWDED: u16 = 7;
    const HOLLOW: u16 = 5;
    /// A kiln of so many piles counts as a large one.
    const CROWD: u8 = 4;
    /// Whoever gets charcoal at all gets so much out of a full pile.
    const LEAST: u16 = 4;
    /// What comes out of a full pile at the worst and at the best.
    pub(crate) const FULL_YIELD: RangeInclusive<u16> =
        Self::LEAST..=Self::CROWDED;

    /// Tell how many hours of quiet smouldering lie behind it.
    pub fn hours(&self) -> f64 {
        f64::from(self.charred) / f64::from(3600 * Self::DRY)
    }

    /// Tell how far it has come.
    pub fn stage(&self) -> CharStage {
        let hours = self.hours();
        if self.open {
            CharStage::Open
        } else if hours < Self::RIPE {
            CharStage::Raw
        } else if hours <= Self::BEST + Self::GOOD {
            CharStage::Ripe
        } else {
            CharStage::Late
        }
    }

    /// Let the time pass up to a second, in which the last look still holds.
    ///
    /// The air has got to it for the last `aired` seconds of that. `rain` tells whether it
    /// rains there in a whole hour.
    pub fn pass(
        &mut self,
        until: u64,
        aired: u64,
        mut rain: impl FnMut(u64) -> bool,
    ) {
        let gap = until.saturating_sub(self.at);
        let aired = aired.min(gap);
        let more = u32::try_from(aired).unwrap_or(u32::MAX);
        self.aired = self.aired.saturating_add(more);
        let mut from = self.at;
        self.at += gap;
        let end = self.at - aired;
        while from < end && self.charred < Self::SPENT {
            let hour = from / 3600;
            let to = end.min((hour + 1).saturating_mul(3600));
            let rate = if self.wet && rain(hour) {
                Self::WET
            } else {
                Self::DRY
            };
            // Nobody looks beyond the next whole hour at once.
            let more = (to - from) as u32 * rate;
            self.charred = (self.charred + more).min(Self::SPENT);
            from = to;
        }
    }

    /// Catch up with a pile of the same kiln that somebody could watch for longer.
    ///
    /// The air gets to all of them or to none, so whatever the other one has more of it came
    /// in while this one was not loaded.
    pub fn follow(&mut self, other: &Self, rain: impl FnMut(u64) -> bool) {
        if other.at > self.at {
            let aired = other.aired.saturating_sub(self.aired);
            self.pass(other.at, aired.into(), rain);
            self.open = other.open;
        }
    }

    /// Tell what somebody finds who opens it now: the charcoal, and the wood that is none yet.
    ///
    /// Small piles are rounded down on their own, so that nobody gains by splitting one up.
    #[expect(
        clippy::cast_sign_loss,
        reason = "every share is clamped to a nonnegative range"
    )]
    pub fn yields(&self) -> [u16; 2] {
        let hours = self.hours();
        let late = f64::from(self.aired.saturating_sub(Self::GRACE)) / 3600.;
        let kept = (1. - late * Self::LOSS).max(0.);
        if hours < Self::RIPE {
            let raw = 1. - hours / (2. * Self::RIPE);
            return [0, (f64::from(self.logs) * raw * kept) as u16];
        }
        let full = if self.hollow {
            Self::HOLLOW
        } else if self.piles >= Self::CROWD {
            Self::CROWDED
        } else {
            Self::USUAL
        };
        let off = (hours - Self::BEST).abs() / Self::GOOD;
        let share = 1. - off * (1. - Self::GOOD_SHARE);
        let share = share.max(Self::LAST_SHARE);
        let pieces = (f64::from(full) * share * kept).round() as u16;
        let pieces = pieces.clamp(Self::LEAST, full);
        [pieces * u16::from(self.logs) / u16::from(Charring::FULL), 0]
    }

    /// Hand over what is left when the pile comes apart.
    pub(crate) fn remains(
        &self,
        charring: &Charring,
    ) -> impl Iterator<Item = ItemStack> + use<> {
        let items = [charring.charcoal, charring.firewood];
        let left = items.into_iter().zip(self.yields());
        left.filter(|(_, count)| *count > 0).map(|(item, count)| {
            ItemStack::builder().item(item).count(count).build()
        })
    }

    /// Drop the digits that no player sees, so that a replica changes only now and then.
    ///
    /// Nobody needs the clock either, which moves on when nothing else does. Where the rest
    /// would promise something else than what comes out, all digits stay.
    pub fn rounded(self) -> Self {
        /// A tenth of an hour, in seconds.
        const STEP: u32 = 360;
        const CHARRED: u32 = STEP * Smoulder::DRY;
        let exact = Self { at: 0, ..self };
        let rounded = Self {
            charred: self.charred / CHARRED * CHARRED,
            aired: self.aired / STEP * STEP,
            ..exact
        };
        let news = |it: &Self| (it.stage(), it.yields());
        if news(&rounded) == news(&exact) {
            rounded
        } else {
            exact
        }
    }

    /// Refuse what no pile can hold, before a save is trusted.
    pub(crate) fn is_valid(&self) -> bool {
        self.logs > 0
            && self.logs <= Charring::FULL
            && self.logs.is_multiple_of(Charring::BUNDLE)
            && self.charred <= Self::SPENT
    }
}

impl Content {
    /// Tell which block a stack puts into the world, and how much of the stack that takes.
    ///
    /// A pile begins with a whole bundle, and nobody puts a vessel with metal down.
    pub fn lays(&self, stack: &ItemStack) -> Option<(BlockId, u16)> {
        let block = self.items.def(stack.item)?.placed()?;
        let charring = self.fire.as_ref().and_then(|fire| fire.charring);
        let cost = charring
            .filter(|it| it.firewood == stack.item)
            .map_or(1, |_| Charring::BUNDLE.into());
        (stack.load.is_none() && stack.count >= cost).then_some((block, cost))
    }
}

/// What a click does to a cold pile.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PileAction {
    /// Lay another bundle on, which makes it this block.
    Add(BlockId),
    /// The right wood, but not a whole bundle of it.
    TooFew,
    Light(Lighter),
}

impl Charring {
    /// Decide what the stack in a hand does to a pile, by the same rule on both ends.
    ///
    /// A full or a burning pile has no use for more wood, which goes down beside it instead.
    pub fn choose(
        &self,
        block: BlockId,
        held: Option<&ItemStack>,
        fires: &FireContent,
        items: &ItemRegistry,
    ) -> Option<PileAction> {
        let stack = held.filter(|stack| stack.count > 0)?;
        self.logs(block)?;
        if stack.item == self.firewood {
            let grown = self.grown(block)?;
            return Some(if stack.count < Self::BUNDLE.into() {
                PileAction::TooFew
            } else {
                PileAction::Add(grown)
            });
        }
        fires.lighter(stack, items).map(PileAction::Light)
    }
}
