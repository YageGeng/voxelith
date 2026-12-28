//! Read the blocks that hold small animals, and the covers of pits.
use serde::Deserialize;
use typed_builder::TypedBuilder;

use super::{
    BlockRegistry, ContentError, Quotable,
    def::Remap,
    pack::{Known, PackBook, PackFile},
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
        // Whoever finds a trap has to know which one it is.
        let block = |key: &str, name: &str| {
            let id = file.block(key, name, blocks)?;
            let free = book.of(id).is_none() && !book.is_cover(id);
            file.check([(free, key, "another trap has this block")])?;
            Ok::<_, ContentError>(id)
        };
        match self {
            Self {
                empty: None,
                baited: None,
                shut: None,
                hours: None,
                breaks: false,
                cover: Some(cover),
            } => {
                let cover = block("cover", &cover)?;
                book.covers.push(cover);
            },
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

impl PackBook for TrapBook {
    const DIRECTORY: &'static str = "traps";

    /// Add one trap or one cover.
    fn read(
        &mut self,
        file: &PackFile<'_>,
        known: Known<'_>,
    ) -> Result<(), ContentError> {
        let raw: TrapFile = file.read()?;
        raw.add_to(self, file, known.blocks)
    }

    /// Leave out a trap without one of its forms.
    fn remapped(&self, ids: &Remap<'_>) -> Self {
        let Self { traps, covers } = self;
        let covers = covers.iter().filter_map(|&id| (ids.block)(id));
        Self {
            traps: traps.iter().filter_map(|it| it.remapped(ids)).collect(),
            covers: covers.collect(),
        }
    }
}

impl Quotable for Trap {
    /// Tell for how many hours the trap holds an animal.
    fn quote(&self, field: &str) -> Option<String> {
        (field == "holds").then(|| self.hours.to_string())
    }
}

impl Trap {
    /// Translate all forms.
    fn remapped(mut self, ids: &Remap<'_>) -> Option<Self> {
        let Self {
            empty,
            baited,
            shut,
            hours: _,
            breaks: _,
        } = &mut self;
        for form in [empty, baited, shut] {
            *form = (ids.block)(*form)?;
        }
        Some(self)
    }
}

impl TrapBook {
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
