use std::{collections::BTreeMap, sync::Arc};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::packed::RawPalette;
use super::{
    CellState, Chunk, ChunkCells, ChunkStorage, EnvOffset, LocalIndex,
    SavedItem,
};
use crate::{
    Blank, BlockId, BlockRegistry, ChestSlots, Content, FireState, Rack,
    SavedStack, VoxelLayer,
};

#[derive(Debug, Error)]
pub enum CodecError {
    #[error("cannot decode saved chunk: {0}")]
    Decode(#[from] postcard::Error),
    #[error("unknown saved block code: {0}")]
    UnknownCode(String),
    #[error("corrupt chunk: {0}")]
    Corrupt(String),
}

/// Store stable codes directly alongside the original words, without an identity palette.
#[derive(Serialize, Deserialize)]
enum SavedStorage<C, W> {
    Uniform(C),
    Paletted { palette: Vec<C>, bits: u8, words: W },
}

/// The inner blocks of a chunk. A lake repeats a few codes in thousands of cells.
#[derive(Serialize, Deserialize)]
struct SavedInner<'a> {
    #[serde(borrow)]
    codes: Vec<&'a str>,
    // The second value counts from the start of `codes`.
    cells: Vec<(LocalIndex, u16)>,
}

impl<'a> SavedInner<'a> {
    /// Number the codes in the order of their first cells.
    fn new(
        inner: &BTreeMap<LocalIndex, BlockId>,
        code: impl Fn(BlockId) -> &'a str,
    ) -> Self {
        let mut ids = Vec::new();
        let cells = inner
            .iter()
            .map(|(&index, &id)| {
                let slot = ids.iter().position(|&known| known == id);
                let slot = slot.unwrap_or_else(|| {
                    ids.push(id);
                    ids.len() - 1
                });
                (index, slot as u16)
            })
            .collect();
        Self {
            codes: ids.into_iter().map(code).collect(),
            cells,
        }
    }

    /// Put everything back into its cell, except what the cell can no longer hold.
    fn restore(
        self,
        chunk: &mut Chunk,
        blocks: &BlockRegistry,
        resolve: impl Fn(&str) -> Result<BlockId, CodecError>,
    ) -> Result<(), CodecError> {
        // Validate every entry before filtering so pack changes cannot hide duplicates.
        let codes: Vec<_> = self
            .codes
            .into_iter()
            .map(resolve)
            .collect::<Result<_, _>>()?;
        let mut inner = BTreeMap::new();
        for (index, slot) in self.cells {
            let Some(&id) = codes.get(usize::from(slot)) else {
                return Err(CodecError::Corrupt("unknown inner block".into()));
            };
            if inner.insert(index, id).is_some() {
                return Err(CodecError::Corrupt("duplicate inner cell".into()));
            }
        }
        // A new pack can keep a code but change what snow and water may hold.
        let saved_count = inner.len();
        inner.retain(|&index, &mut id| {
            let kept = blocks.encloses(CellState {
                block: chunk.get(index),
                inner: Some(id),
            });
            // A chest that lost its place in the water pushes the water out
            // instead, so that nothing inside it is lost.
            if !kept && chunk.chests.contains_key(&index) {
                Arc::make_mut(&mut chunk.cells.storage).set(index, id);
            }
            kept
        });
        let dropped = saved_count - inner.len();
        if dropped > 0 {
            tracing::warn!(
                "dropped {dropped} blocks that a saved chunk can no longer hold inside snow or water"
            );
        }
        chunk.cells.inner = Arc::new(inner);
        Ok(())
    }
}

impl Chunk {
    /// Every file in a world uses this layout, so the header lets the server
    /// accept or reject the entire world before loading individual chunks.
    pub const SAVE_FORMAT: u32 = 15;

    /// Borrow both registry strings and packed words for the duration of encoding.
    pub fn to_saved_bytes(&self, content: &Content) -> Vec<u8> {
        let code = |id| {
            content
                .blocks
                .def(id)
                .expect("runtime block must be registered")
                .code
                .as_str()
        };
        let storage = match self.cells.storage.as_ref() {
            ChunkStorage::Uniform(id) => SavedStorage::Uniform(code(*id)),
            ChunkStorage::Paletted(data) => SavedStorage::Paletted {
                palette: data.palette.iter().copied().map(code).collect(),
                bits: data.bits,
                words: data.words.as_slice(),
            },
        };
        // Postcard maps encode the same count and key-value pairs as a pair sequence.
        // Runtime IDs stay in the in-memory snapshot; only codes reach disk.
        let items: Vec<_> = self
            .items
            .iter()
            .map(|item| {
                SavedItem::builder()
                .pos(item.pos)
                .stack(SavedStack::from((item.stack, content)))
                .age(item.age)
                // Store the lifetime class independently of the item code.
                .keep_separate(item.keep_separate)
                .build()
            })
            .collect();
        // Racks follow the same stable item-code policy as ground drops.
        let fires: Vec<_> = self
            .fires
            .iter()
            .map(|(&index, &fire)| {
                // Only the item identity changes representation on disk.
                let saved =
                    fire.map_stack(|stack| SavedStack::from((stack, content)));
                (index, saved)
            })
            .collect();
        let chests: Vec<_> = self
            .chests
            .iter()
            .map(|(&index, chest)| {
                let slots = chest.0.map(|slot| {
                    slot.map(|stack| SavedStack::from((stack, content)))
                });
                (index, slots)
            })
            .collect();
        let inner = SavedInner::new(&self.cells.inner, code);
        // The finished piece names the pattern on disk too.
        let blanks: Vec<_> = self
            .blanks
            .iter()
            .map(|(&index, blank)| {
                let def = content.items.def(blank.output);
                let output = def.expect("registered output").code.as_str();
                (index, output, blank.voxels)
            })
            .collect();
        postcard::to_allocvec(&(
            storage,
            self.env_offsets.as_ref(),
            items,
            &self.harvested,
            fires,
            self.saved_time,
            chests,
            inner,
            blanks,
        ))
        .expect("chunk serialization into a vector")
    }

    /// Resolve every code once and validate packed indices against that same palette.
    pub fn from_saved_bytes(
        bytes: &[u8],
        content: &Content,
    ) -> Result<Self, CodecError> {
        // Require every table, even when empty, so truncation cannot hide an edit.
        let (record, rest) = postcard::take_from_bytes::<(
            SavedStorage<&str, Vec<u64>>,
            Vec<(LocalIndex, EnvOffset)>,
            Vec<SavedItem<SavedStack>>,
            Vec<(LocalIndex, u16)>,
            Vec<(LocalIndex, FireState<SavedStack>)>,
            f64,
            Vec<(LocalIndex, [Option<SavedStack>; ChestSlots::LEN])>,
            SavedInner<'_>,
            Vec<(LocalIndex, &str, VoxelLayer)>,
        )>(bytes)?;
        if !rest.is_empty() {
            return Err(CodecError::Corrupt(
                "trailing bytes after the blanks".into(),
            ));
        }
        let (
            saved,
            env_offsets,
            items,
            harvested,
            fires,
            saved_time,
            chests,
            inner,
            blanks,
        ) = record;
        let resolve = |code: &str| {
            content
                .blocks
                .id(code)
                .ok_or_else(|| CodecError::UnknownCode(code.into()))
        };
        let storage = match saved {
            SavedStorage::Uniform(code) => {
                ChunkStorage::Uniform(resolve(code)?)
            },
            SavedStorage::Paletted {
                palette,
                bits,
                words,
            } => ChunkStorage::Paletted(
                RawPalette {
                    palette: palette
                        .into_iter()
                        .map(resolve)
                        .collect::<Result<_, _>>()?,
                    bits,
                    words,
                }
                .try_into()?,
            ),
        };
        let mut chunk = Self::from(ChunkCells::from(storage));
        // Keep the original time until publication, even for delayed worker results.
        if !saved_time.is_finite() {
            return Err(CodecError::Corrupt("invalid save time".into()));
        }
        chunk.saved_time = saved_time;
        // Decode pairs before insertion so repeated keys cannot hide corrupt fires.
        for (index, saved) in fires {
            let fire = saved.resolve(content)?;
            if chunk.fires.insert(index, fire).is_some() {
                return Err(CodecError::Corrupt("duplicate fire cell".into()));
            }
        }
        for (index, slots) in chests {
            if slots.iter().flatten().any(|stack| stack.count == 0) {
                return Err(CodecError::Corrupt("empty chest stack".into()));
            }
            // An item missing from the pack leaves the rest of the chest intact.
            let slots = ChestSlots(
                slots.map(|slot| slot.and_then(|s| s.resolve(content))),
            );
            if chunk.chests.insert(index, slots).is_some() {
                return Err(CodecError::Corrupt("duplicate chest cell".into()));
            }
        }
        // Chests come first, because one of them can lose its place in the water.
        inner.restore(&mut chunk, &content.blocks, resolve)?;
        chunk.restore_blanks(blanks, content)?;
        // Reject invalid indices and non-finite potentials before worker access.
        let offsets = Arc::make_mut(&mut chunk.env_offsets);
        for (index, offset) in env_offsets {
            let EnvOffset { snow, ice, year } = offset;
            if year == 0
                || !snow.is_finite()
                || snow < 0.
                || !ice.is_finite()
                || ice < 0.
                || offsets.insert(index, offset).is_some()
            {
                return Err(CodecError::Corrupt(
                    "invalid environment offset".into(),
                ));
            }
        }
        // Decode pairs first so duplicate harvest records cannot silently win.
        for (index, year) in harvested {
            if chunk.harvested.insert(index, year).is_some() {
                return Err(CodecError::Corrupt(
                    "duplicate harvest cell".into(),
                ));
            }
        }
        // Never publish corrupt positions or timers to the physics loop.
        if items.iter().any(|item| {
            !item.pos.is_finite()
                || !item.age.is_finite()
                || item.age < 0.
                || item.stack.count == 0
        }) {
            return Err(CodecError::Corrupt("invalid dropped item".into()));
        }
        // A removed item must not prevent loading terrain or the remaining drops.
        chunk.items = items
            .into_iter()
            .filter_map(|item| {
                Some(
                    SavedItem::builder()
                    .pos(item.pos)
                    .stack(item.stack.resolve(content)?)
                    .age(item.age)
                    // A restored death drop must still be excluded from merges.
                    .keep_separate(item.keep_separate)
                    .build(),
                )
            })
            .collect();
        Ok(chunk)
    }

    /// Take up the work on blanks again. One that nobody can finish any more turns whole.
    fn restore_blanks(
        &mut self,
        saved: Vec<(LocalIndex, &str, VoxelLayer)>,
        content: &Content,
    ) -> Result<(), CodecError> {
        for (index, code, voxels) in saved {
            let blank = content
                .items
                .id(code)
                .filter(|&output| {
                    let pattern = content.patterns.get(self.get(index), output);
                    pattern.is_some_and(|pattern| pattern.fits(&voxels))
                })
                .map(|output| Blank { output, voxels });
            let Some(blank) = blank else {
                tracing::warn!(
                    "restored a whole blank at {index:?}: the work on {code} no longer fits its pattern"
                );
                continue;
            };
            if self.blanks.insert(index, blank).is_some() {
                return Err(CodecError::Corrupt("duplicate blank cell".into()));
            }
        }
        Ok(())
    }
}

impl FireState<SavedStack> {
    /// Reject invalid timers and discard only the rack if its item disappeared.
    fn resolve(self, content: &Content) -> Result<FireState, CodecError> {
        match self {
            Self::Torch { hours_left }
                if hours_left > 0. && hours_left <= FireState::TORCH_HOURS =>
            {
                Ok(FireState::Torch { hours_left })
            },
            Self::Pit { fuel_hours, rack }
                if (0. ..=FireState::MAX_FUEL_HOURS).contains(&fuel_hours) =>
            {
                if rack.as_ref().is_some_and(|rack| {
                    // A full interval would already have been cooked.
                    !(0. ..FireState::COOK_HOURS).contains(&rack.cooked_hours)
                        || !(1..=FireState::RACK_MAX)
                            .contains(&rack.stack.count)
                }) {
                    return Err(CodecError::Corrupt(
                        "invalid fire rack".into(),
                    ));
                }
                Ok(FireState::Pit {
                    fuel_hours,
                    rack: rack.and_then(|rack| {
                        Some(Rack {
                            stack: rack.stack.resolve(content)?,
                            cooked_hours: rack.cooked_hours,
                        })
                    }),
                })
            },
            _ => Err(CodecError::Corrupt("invalid fire duration".into())),
        }
    }
}
