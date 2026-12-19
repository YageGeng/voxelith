use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::{CELL_COUNT, ChunkStorage};
use crate::{BlockId, BlockRegistry};

#[derive(Debug, Error)]
pub enum CodecError {
    #[error("cannot decode saved chunk: {0}")]
    Decode(#[from] postcard::Error),
    #[error("unknown saved block code: {0}")]
    UnknownCode(String),
    #[error("corrupt chunk: {0}")]
    Corrupt(String),
}

/// Storage IDs refer to this file's code table, never to a particular run.
#[derive(Serialize, Deserialize)]
struct SavedChunk {
    palette: Vec<String>,
    storage: ChunkStorage,
}

impl ChunkStorage {
    /// Visit each stored ID exactly once without touching the packed cells.
    fn block_ids_mut(&mut self) -> &mut [BlockId] {
        match self {
            Self::Uniform(id) => std::slice::from_mut(id),
            Self::Paletted { palette, .. } => palette,
        }
    }

    /// Encode valid runtime storage using only the codes in this chunk.
    pub fn to_saved_bytes(&self, reg: &BlockRegistry) -> Vec<u8> {
        let mut storage = self.clone();
        let palette = storage
            .block_ids_mut()
            .iter_mut()
            .enumerate()
            .map(|(i, id)| {
                let def =
                    reg.def(*id).expect("runtime block must be registered");
                *id = BlockId(
                    u16::try_from(i).expect("palette fits in a block ID"),
                );
                def.code.clone()
            })
            .collect();
        postcard::to_allocvec(&SavedChunk { palette, storage })
            .expect("chunk serialization into a vector")
    }

    /// Check file-local indices before resolving them against the current registry.
    pub fn from_saved_bytes(
        bytes: &[u8],
        reg: &BlockRegistry,
    ) -> Result<Self, CodecError> {
        let SavedChunk {
            palette,
            mut storage,
        } = postcard::from_bytes(bytes)?;
        storage.validate(palette.len())?;
        let ids = palette
            .into_iter()
            .map(|code| reg.id(&code).ok_or(CodecError::UnknownCode(code)))
            .collect::<Result<Vec<_>, _>>()?;
        for id in storage.block_ids_mut() {
            *id = *ids.get(usize::from(id.0)).ok_or_else(|| {
                CodecError::Corrupt("invalid code index".into())
            })?;
        }
        Ok(storage)
    }

    /// Check untrusted storage against a save's code table or a session registry.
    pub fn validate(&self, palette_len: usize) -> Result<(), CodecError> {
        let ids = match self {
            Self::Uniform(id) => std::slice::from_ref(id),
            Self::Paletted {
                palette,
                bits,
                words,
            } => {
                // Validate widths before using them in shifts or step sizes.
                if !matches!(bits, 4 | 8 | 16) {
                    return Err(CodecError::Corrupt(format!(
                        "invalid bit width {bits}"
                    )));
                }
                let width = usize::from(*bits);
                if words.len() != CELL_COUNT * width / 64 {
                    return Err(CodecError::Corrupt(format!(
                        "{} words at {width} bits",
                        words.len()
                    )));
                }
                if palette.is_empty() || palette.len() > 1 << width {
                    return Err(CodecError::Corrupt(format!(
                        "{} palette entries at {width} bits",
                        palette.len()
                    )));
                }
                let mask = (1_u64 << width) - 1;
                for word in words {
                    for shift in (0..64).step_by(width) {
                        let index = (word >> shift) & mask;
                        if index as usize >= palette.len() {
                            return Err(CodecError::Corrupt(format!(
                                "invalid packed index {index}"
                            )));
                        }
                    }
                }
                palette.as_slice()
            },
        };
        if let Some(id) = ids.iter().find(|id| usize::from(id.0) >= palette_len)
        {
            return Err(CodecError::Corrupt(format!(
                "invalid block ID {}",
                id.0
            )));
        }
        Ok(())
    }
}
