use std::{borrow::Cow, collections::BTreeMap, sync::Arc};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use typed_builder::TypedBuilder;

use super::packed::RawPalette;
use super::{
    CellState, Chunk, ChunkCells, ChunkStorage, EnvOffset, LocalIndex,
    SavedItem,
};
use crate::{
    Blank, BlockDef, BlockId, BlockRegistry, Brine, ChestSlots, Content, Farm,
    FireContent, FireState, Furniture, Hearth, PitTop, Pot, SavedStack,
    SignText, VoxelLayer,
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

/// A table of a saved chunk. Pairs keep repeated cells visible, which a map would hide.
type SavedCells<T> = Vec<(LocalIndex, T)>;

/// The layout of a file. Runtime IDs stay in memory, so only codes reach the disk.
///
/// Every table is present even when it is empty, so that a truncated file cannot
/// pass for one without edits.
#[derive(Serialize, Deserialize, TypedBuilder)]
struct SavedChunk<'a> {
    #[serde(borrow)]
    storage: SavedStorage<'a>,
    env_offsets: SavedCells<EnvOffset>,
    items: Vec<SavedItem<SavedStack>>,
    tended: SavedCells<u32>,
    fires: SavedCells<FireState<SavedStack>>,
    saved_time: f64,
    chests: SavedCells<[Option<SavedStack>; ChestSlots::LEN]>,
    cellars: SavedCells<f32>,
    inner: SavedInner<'a>,
    // The finished piece names the pattern of a blank. Layer and voxels tell the progress.
    blanks: SavedCells<(&'a str, u8, VoxelLayer)>,
    // Reading a text checks it, so an invalid one makes the whole file corrupt.
    signs: SavedCells<Cow<'a, SignText>>,
    farms: SavedCells<Farm>,
}

impl SavedChunk<'_> {
    /// Collect a table and refuse a second entry for the same cell.
    fn unique<T>(
        table: &str,
        cells: impl IntoIterator<Item = (LocalIndex, T)>,
    ) -> Result<BTreeMap<LocalIndex, T>, CodecError> {
        let mut unique = BTreeMap::new();
        for (index, value) in cells {
            if unique.insert(index, value).is_some() {
                return Err(CodecError::Corrupt(format!(
                    "duplicate {table} cell"
                )));
            }
        }
        Ok(unique)
    }
}

/// Store stable codes directly alongside the original words, without an identity palette.
#[derive(Serialize, Deserialize)]
enum SavedStorage<'a> {
    Uniform(&'a str),
    Paletted {
        #[serde(borrow)]
        palette: Vec<&'a str>,
        bits: u8,
        words: Cow<'a, [u64]>,
    },
}

impl SavedStorage<'_> {
    /// Resolve every code once and validate the packed indices against the palette.
    fn restore(
        self,
        resolve: impl Fn(&str) -> Result<BlockId, CodecError>,
    ) -> Result<ChunkStorage, CodecError> {
        Ok(match self {
            Self::Uniform(code) => ChunkStorage::Uniform(resolve(code)?),
            Self::Paletted {
                palette,
                bits,
                words,
            } => {
                let palette = palette
                    .into_iter()
                    .map(resolve)
                    .collect::<Result<_, _>>()?;
                let raw = RawPalette {
                    palette,
                    bits,
                    words: words.into_owned(),
                };
                ChunkStorage::Paletted(raw.try_into()?)
            },
        })
    }
}

/// The inner blocks of a chunk. A lake repeats a few codes in thousands of cells.
#[derive(Serialize, Deserialize)]
struct SavedInner<'a> {
    #[serde(borrow)]
    codes: Vec<&'a str>,
    // The second value counts from the start of `codes`.
    cells: SavedCells<u16>,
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
        let cells = SavedChunk::unique("inner", self.cells)?;
        let mut inner = cells
            .into_iter()
            .map(|(index, slot)| Some((index, *codes.get(usize::from(slot))?)))
            .collect::<Option<BTreeMap<_, _>>>()
            .ok_or_else(|| CodecError::Corrupt("unknown inner block".into()))?;
        // A new pack can keep a code but change what snow, water, kilns and pots may
        // hold.
        let saved_count = inner.len();
        inner.retain(|&index, &mut id| {
            let block = chunk.get(index);
            let inner = Some(id);
            let kept = blocks.encloses(CellState { block, inner });
            // A chest that lost its place in the water pushes the water out
            // instead, so that nothing inside it is lost. Raw pottery does the same to
            // a kiln that can no longer fire it.
            let pottery = [block, id]
                .into_iter()
                .filter_map(|id| blocks.def(id))
                .filter_map(|def| def.craft.as_ref())
                .any(|craft| craft.kiln || craft.fires_into.is_some());
            if !kept && (pottery || chunk.chests.contains_key(&index)) {
                Arc::make_mut(&mut chunk.cells.storage).set(index, id);
                chunk.fires.remove(&index);
            }
            kept
        });
        let lost = saved_count - inner.len();
        if lost > 0 {
            tracing::warn!(
                "{lost} blocks of a saved chunk no longer fit into the snow, water, kiln or pot around them"
            );
        }
        chunk.cells.inner = Arc::new(inner);
        Ok(())
    }
}

impl Chunk {
    /// Every file in a world uses this layout, so the header lets the server
    /// accept or reject the entire world before loading individual chunks.
    pub const SAVE_FORMAT: u32 = 22;

    /// Freeze the chunk against the registries that issued its IDs.
    pub fn to_saved_bytes(&self, content: &Content) -> Vec<u8> {
        let code = |id| {
            let def = content.blocks.def(id);
            def.expect("runtime block must be registered").code.as_str()
        };
        let stack = |stack| SavedStack::from((stack, content));
        let storage = match self.cells.storage.as_ref() {
            ChunkStorage::Uniform(id) => SavedStorage::Uniform(code(*id)),
            ChunkStorage::Paletted(data) => SavedStorage::Paletted {
                palette: data.palette.iter().copied().map(code).collect(),
                bits: data.bits,
                words: data.words.as_slice().into(),
            },
        };
        let blanks = self.blanks.iter().map(|(&index, blank)| {
            let def = content.items.def(blank.output);
            let output = def.expect("registered output").code.as_str();
            (index, (output, blank.layer, blank.voxels))
        });
        let saved = SavedChunk::builder()
            .storage(storage)
            .env_offsets(
                self.env_offsets.iter().map(|(&i, &o)| (i, o)).collect(),
            )
            .items(
                self.items
                    .iter()
                    .filter_map(|item| item.map_stack(|s| Some(stack(s))))
                    .collect(),
            )
            .tended(self.tended.iter().map(|(&i, &time)| (i, time)).collect())
            .fires(
                self.fires
                    .iter()
                    .map(|(&i, fire)| (i, fire.map_stack(|s| Some(stack(s)))))
                    .collect(),
            )
            .saved_time(self.saved_time)
            .chests(
                self.chests
                    .iter()
                    .map(|(&i, chest)| (i, chest.0.map(|slot| slot.map(stack))))
                    .collect(),
            )
            .cellars(self.cellars.iter().map(|(&i, &cap)| (i, cap)).collect())
            .inner(SavedInner::new(&self.cells.inner, code))
            .blanks(blanks.collect())
            .signs(
                self.signs
                    .iter()
                    .map(|(&i, text)| (i, Cow::Borrowed(text)))
                    .collect(),
            )
            .farms(self.farms.iter().map(|(&i, &farm)| (i, farm)).collect())
            .build();
        postcard::to_allocvec(&saved)
            .expect("chunk serialization into a vector")
    }

    /// Resolve every code against the current registries and validate each table.
    pub fn from_saved_bytes(
        bytes: &[u8],
        content: &Content,
    ) -> Result<Self, CodecError> {
        let (saved, rest) = postcard::take_from_bytes::<SavedChunk<'_>>(bytes)?;
        if !rest.is_empty() {
            return Err(CodecError::Corrupt(
                "trailing bytes after the farms".into(),
            ));
        }
        let resolve = |code: &str| {
            content
                .blocks
                .id(code)
                .ok_or_else(|| CodecError::UnknownCode(code.into()))
        };
        let mut chunk =
            Self::from(ChunkCells::from(saved.storage.restore(resolve)?));
        // Keep the original time until publication, even for delayed worker results.
        if !saved.saved_time.is_finite() {
            return Err(CodecError::Corrupt("invalid save time".into()));
        }
        chunk.saved_time = saved.saved_time;
        // A pack without a fire pit has nothing to compare with.
        let blocks = FireContent::try_from(content).ok();
        for (index, fire) in SavedChunk::unique("fire", saved.fires)? {
            let fire = fire.resolve(content)?;
            let block = chunk.cell(index).block;
            if blocks.is_some_and(|blocks| !blocks.fits(block, &fire)) {
                let what = format!("a fire at {index:?} that no block has");
                return Err(CodecError::Corrupt(what));
            }
            chunk.fires.insert(index, fire);
        }
        for (index, slots) in SavedChunk::unique("chest", saved.chests)? {
            if slots.iter().flatten().any(|stack| stack.count == 0) {
                return Err(CodecError::Corrupt("empty chest stack".into()));
            }
            // An item missing from the pack leaves the rest of the chest intact.
            let slots = slots.map(|slot| slot?.resolve(content));
            chunk.chests.insert(index, ChestSlots(slots));
        }
        chunk.cellars = SavedChunk::unique("cellar", saved.cellars)?;
        if !chunk.cellars.values().all(|cap| (0. ..=1.).contains(cap)) {
            return Err(CodecError::Corrupt("invalid cellar".into()));
        }
        chunk
            .cellars
            .retain(|index, _| chunk.chests.contains_key(index));
        // Chests come first, because one of them can lose its place in the water.
        saved.inner.restore(&mut chunk, &content.blocks, resolve)?;
        chunk.restore_blanks(saved.blanks, content)?;
        for (index, text) in SavedChunk::unique("sign", saved.signs)? {
            // The text belongs to the sign itself, also in water that has frozen since.
            let block = chunk.cell(index).occupant();
            let used = content.blocks.def(block).and_then(BlockDef::furniture);
            if used == Some(Furniture::Sign) {
                chunk.signs.insert(index, text.into_owned());
            } else {
                tracing::warn!(
                    "dropped the text at {index:?}: its block is no longer a sign"
                );
            }
        }
        chunk.restore_farms(saved.farms, content)?;
        let offsets = SavedChunk::unique("offset", saved.env_offsets)?;
        // Reject non-finite potentials before worker access.
        let valid = |potential: f32| potential.is_finite() && potential >= 0.;
        if !offsets.values().all(|&EnvOffset { snow, ice, year }| {
            year != 0 && valid(snow) && valid(ice)
        }) {
            return Err(CodecError::Corrupt(
                "invalid environment offset".into(),
            ));
        }
        chunk.env_offsets = Arc::new(offsets);
        chunk.tended = SavedChunk::unique("harvest", saved.tended)?;
        // Never publish corrupt positions or timers to the physics loop.
        if saved.items.iter().any(|item| {
            !item.pos.is_finite()
                || !item.age.is_finite()
                || item.age < 0.
                || item.stack.count == 0
        }) {
            return Err(CodecError::Corrupt("invalid dropped item".into()));
        }
        // A removed item must not prevent loading terrain or the remaining drops.
        chunk.items = saved
            .items
            .into_iter()
            .filter_map(|item| item.map_stack(|stack| stack.resolve(content)))
            .collect();
        Ok(chunk)
    }

    /// Go on with every field that is still one, and refuse values that no field can have.
    fn restore_farms(
        &mut self,
        saved: SavedCells<Farm>,
        content: &Content,
    ) -> Result<(), CodecError> {
        for (index, farm) in SavedChunk::unique("farm", saved)? {
            if !farm.is_valid() {
                return Err(CodecError::Corrupt("invalid farm state".into()));
            }
            let block = content.blocks.def(self.cell(index).occupant());
            if let Some(fertility) = block.and_then(BlockDef::fertility) {
                // A changed pack can make the soil poorer.
                self.farms.insert(index, farm.within(fertility));
            } else {
                tracing::warn!(
                    "dropped the field at {index:?}: its block is no longer farmland"
                );
            }
        }
        Ok(())
    }

    /// Take up the work on blanks again. One that nobody can finish any more starts anew.
    fn restore_blanks(
        &mut self,
        saved: SavedCells<(&str, u8, VoxelLayer)>,
        content: &Content,
    ) -> Result<(), CodecError> {
        for (index, work) in SavedChunk::unique("blank", saved)? {
            let (code, layer, voxels) = work;
            let blank = content
                .items
                .id(code)
                .map(|output| Blank {
                    output,
                    layer,
                    voxels,
                })
                .filter(|blank| {
                    let block = self.get(index);
                    let pattern = content.patterns.get(block, blank.output);
                    pattern.is_some_and(|pattern| pattern.fits(blank))
                });
            if let Some(blank) = blank {
                self.blanks.insert(index, blank);
            } else {
                tracing::warn!(
                    "restored an untouched blank at {index:?}: the work on layer {layer} of {code} no longer fits its pattern"
                );
            }
        }
        Ok(())
    }
}

impl FireState<SavedStack> {
    /// Reject invalid timers and discard only a stack whose item disappeared.
    fn resolve(self, content: &Content) -> Result<FireState, CodecError> {
        let valid = match &self {
            Self::Torch { hours_left } => {
                *hours_left > 0. && *hours_left <= FireState::TORCH_HOURS
            },
            Self::Pit {
                fuel_hours, ash, ..
            }
            | Self::Oven {
                fuel_hours, ash, ..
            } => {
                (0. ..=FireState::MAX_FUEL_HOURS).contains(fuel_hours)
                    && (0. ..=FireState::ASH_MAX).contains(ash)
            },
            // Every pack sets its own duration, so there is no fixed limit.
            Self::Kiln { hours_left, logs } => {
                hours_left.is_finite()
                    && *hours_left > 0.
                    && logs.as_ref().is_none_or(|logs| logs.count > 0)
            },
        };
        let heated = match &self {
            Self::Oven { heat, .. } => {
                (0. ..=Hearth::Oven.preheat_hours()).contains(heat)
            },
            _ => true,
        };
        if !(valid && heated) {
            return Err(CodecError::Corrupt("invalid fire state".into()));
        }
        if let Self::Pit { top: Some(top), .. }
        | Self::Oven { top: Some(top), .. } = &self
        {
            let kind = self.hearth().expect("a fire with food");
            let portions =
                |stack: &SavedStack| (1..=Pot::PORTIONS).contains(&stack.count);
            let valid = match top {
                // A full interval would already have been cooked.
                PitTop::Rack(rack) => {
                    let done = f64::from(kind.cook_hours());
                    (0. ..done).contains(&rack.cooked_hours)
                        && (1..=kind.batch()).contains(&rack.stack.count)
                },
                PitTop::Pot(_) if kind == Hearth::Oven => false,
                PitTop::Pot(Pot::Raw {
                    slots,
                    cooked_hours,
                }) => {
                    let longest = f64::from(Pot::hours(Pot::PORTIONS));
                    (0. ..longest).contains(cooked_hours)
                        && slots.iter().flatten().all(portions)
                },
                PitTop::Pot(Pot::Meal(meal)) => portions(meal),
                PitTop::Pot(Pot::Empty) => true,
                PitTop::Pot(Pot::Brine { cooked_hours }) => {
                    (0. ..f64::from(Brine::HOURS)).contains(cooked_hours)
                },
                // What it is stays open, because the rest of a pot can age as well.
                PitTop::Pot(Pot::Dry(rest)) => {
                    (1..=Pot::DRY_MAX).contains(&rest.count)
                },
            };
            if !valid {
                let what = "invalid rack or pot over a fire";
                return Err(CodecError::Corrupt(what.into()));
            }
        }
        let mut fire = self.map_stack(|stack| stack.resolve(content));
        // A changed pack can turn a meal into something else.
        fire.settle_pot(content);
        Ok(fire)
    }
}
