//! Read the blocks that hold small animals, and the covers of pits.
use serde::Deserialize;
use typed_builder::TypedBuilder;

use super::{
    BlockRegistry, ContentError,
    pack::{PackFile, PackLoader},
};
use crate::BlockId;

/// A basket that falls shut over whatever takes the bait.
#[derive(Debug, Clone, Copy, PartialEq, TypedBuilder)]
pub struct Trap {
    pub empty: BlockId,
    pub baited: BlockId,
    pub shut: BlockId,
    /// How many game hours it holds an animal.
    pub hours: f64,
    /// Whether an animal that gets out leaves nothing of it.
    pub breaks: bool,
}

/// Every trap of all packs. Packs can do without any.
#[derive(Debug, Clone, Default)]
pub struct TrapBook {
    traps: Vec<Trap>,
    covers: Vec<BlockId>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TrapFile {
    empty: Option<String>,
    baited: Option<String>,
    shut: Option<String>,
    hours: Option<f64>,
    #[serde(default)]
    breaks: bool,
    /// Lies over a pit and gives way under a heavy animal. It stands alone in its file.
    cover: Option<String>,
}

impl TrapFile {
    /// Link either the three forms of a trap or the cover of a pit.
    fn add_to(
        self,
        book: &mut TrapBook,
        file: &PackFile<'_>,
        blocks: &BlockRegistry,
    ) -> Result<(), ContentError> {
        let block = |key: &str, name: &str| file.block(key, name, blocks);
        match self {
            Self {
                empty: None,
                baited: None,
                shut: None,
                hours: None,
                breaks: false,
                cover: Some(cover),
            } => book.covers.push(block("cover", &cover)?),
            Self {
                empty: Some(empty),
                baited: Some(baited),
                shut: Some(shut),
                hours: Some(hours),
                breaks,
                cover: None,
            } if hours.is_finite() && hours > 0. => {
                let empty = block("empty", &empty)?;
                let baited = block("baited", &baited)?;
                let shut = block("shut", &shut)?;
                if empty == baited || baited == shut || shut == empty {
                    let reason = "expected three different forms";
                    return Err(file.invalid(".", reason));
                }
                book.traps.push(
                    Trap::builder()
                        .empty(empty)
                        .baited(baited)
                        .shut(shut)
                        .hours(hours)
                        .breaks(breaks)
                        .build(),
                );
            },
            _ => {
                return Err(file.invalid(
                    ".",
                    "expected three forms with positive hours, or only a cover",
                ));
            },
        }
        Ok(())
    }
}

impl TrapBook {
    /// Read the traps of all packs, whose blocks have IDs.
    pub(super) fn load(
        packs: &[PackLoader],
        blocks: &BlockRegistry,
    ) -> Result<Self, ContentError> {
        let mut book = Self::default();
        for pack in packs {
            for file in pack.json_files("traps")? {
                let raw: TrapFile = file.read()?;
                raw.add_to(&mut book, &file, blocks)?;
            }
        }
        Ok(book)
    }

    /// Follow the blocks into the registry of a server, and leave out what it lacks.
    pub(super) fn remapped(
        &self,
        resolve: impl Fn(BlockId) -> Option<BlockId>,
    ) -> Self {
        let traps = self.traps.iter().filter_map(|trap| {
            Some(Trap {
                empty: resolve(trap.empty)?,
                baited: resolve(trap.baited)?,
                shut: resolve(trap.shut)?,
                ..*trap
            })
        });
        Self {
            traps: traps.collect(),
            covers: self.covers.iter().filter_map(|&id| resolve(id)).collect(),
        }
    }

    /// Find the trap that has this block as one of its forms.
    pub fn of(&self, block: BlockId) -> Option<&Trap> {
        self.traps
            .iter()
            .find(|it| [it.empty, it.baited, it.shut].contains(&block))
    }

    /// Tell whether a heavy step breaks this block.
    pub fn is_cover(&self, block: BlockId) -> bool {
        self.covers.contains(&block)
    }
}
