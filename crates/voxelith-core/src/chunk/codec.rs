use std::sync::Arc;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::packed::RawPalette;
use super::{Chunk, ChunkStorage, EnvOffset, LocalIndex, SavedItem};
use crate::{Content, SavedStack};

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

impl Chunk {
    /// Version five rejects worlds predating player inventories.
    pub const SAVE_FORMAT: u32 = 5;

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
            .map(|item| SavedItem {
                pos: item.pos,
                stack: SavedStack::from((item.stack, content)),
                age: item.age,
            })
            .collect();
        postcard::to_allocvec(&(storage, self.env_offsets.as_ref(), items))
            .expect("chunk serialization into a vector")
    }

    /// Resolve every code once and validate packed indices against that same palette.
    pub fn from_saved_bytes(
        bytes: &[u8],
        content: &Content,
    ) -> Result<Self, CodecError> {
        let (saved, env_offsets, items) = postcard::from_bytes::<(
            SavedStorage<&str, Vec<u64>>,
            Vec<(LocalIndex, EnvOffset)>,
            Vec<SavedItem<SavedStack>>,
        )>(bytes)?;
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
                Some(SavedItem {
                    pos: item.pos,
                    stack: item.stack.resolve(content)?,
                    age: item.age,
                })
            })
            .collect();
        Ok(chunk)
    }
}
