use std::sync::Arc;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::packed::RawPalette;
use super::{Chunk, ChunkStorage, EnvOffset, LocalIndex, SavedItem};
use crate::{BlockDef, ChestSlots, Content, FireState, Rack, SavedStack};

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

/// Borrow the ordered plant entries while preserving the format-10 sequence length.
struct SavedPlants<I>(I);

impl<'a, I> Serialize for SavedPlants<I>
where
    I: Clone + ExactSizeIterator<Item = (LocalIndex, &'a str)>,
{
    /// Clone only the map cursor so Postcard can stream codes without a temporary Vec.
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.clone())
    }
}

impl Chunk {
    /// Format 11 adds the player's off-hand and leaves format-10 chunk bytes intact.
    pub const SAVE_FORMAT: u32 = 11;
    /// Format 8 lacks both tables and format 9 lacks only the buried plants.
    pub const OLDEST_FORMAT: u32 = 8;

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
        let storage = match self.storage.as_ref() {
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
        // Resolve even plants absent from the palette as the serializer visits them.
        let buried = SavedPlants(
            self.buried
                .iter()
                .map(|(&index, &plant)| (index, code(plant))),
        );
        postcard::to_allocvec(&(
            storage,
            self.env_offsets.as_ref(),
            items,
            &self.harvested,
            fires,
            self.saved_time,
            chests,
            buried,
        ))
        .expect("chunk serialization into a vector")
    }

    /// Resolve every code once and validate packed indices against that same palette.
    pub fn from_saved_bytes(
        bytes: &[u8],
        content: &Content,
    ) -> Result<Self, CodecError> {
        let ((saved, env_offsets, items, harvested, fires, saved_time), rest) =
            postcard::take_from_bytes::<(
                SavedStorage<&str, Vec<u64>>,
                Vec<(LocalIndex, EnvOffset)>,
                Vec<SavedItem<SavedStack>>,
                Vec<(LocalIndex, u16)>,
                Vec<(LocalIndex, FireState<SavedStack>)>,
                f64,
            )>(bytes)?;
        // Format 8 ends at the timestamp. Retain the tail after format-9 chests.
        let (chests, rest) = if rest.is_empty() {
            (Vec::new(), rest)
        } else {
            postcard::take_from_bytes::<
                Vec<(LocalIndex, [Option<SavedStack>; ChestSlots::LEN])>,
            >(rest)?
        };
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
        let mut chunk = Self::from(storage);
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
        // Resolve all format-10 codes and reject duplicates before filtering, so
        // pack changes cannot hide unknown codes or repeated cell indices.
        if !rest.is_empty() {
            // This is the last table, so an understated count must not hide data.
            let (plants, tail) =
                postcard::take_from_bytes::<Vec<(LocalIndex, &str)>>(rest)?;
            if !tail.is_empty() {
                return Err(CodecError::Corrupt(
                    "trailing bytes after buried plants".into(),
                ));
            }
            let buried = Arc::make_mut(&mut chunk.buried);
            for (index, code) in plants {
                if buried.insert(index, resolve(code)?).is_some() {
                    return Err(CodecError::Corrupt(
                        "duplicate buried cell".into(),
                    ));
                }
            }
            // A new pack can keep a code but change which blocks snow may bury.
            let saved_count = buried.len();
            buried.retain(|_, id| {
                content.blocks.def(*id).is_some_and(BlockDef::buriable)
            });
            let dropped = saved_count - buried.len();
            if dropped > 0 {
                tracing::warn!(
                    "dropped {dropped} non-buriable blocks from the saved chunk's buried plant table"
                );
            }
        }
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
