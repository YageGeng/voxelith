use std::{borrow::Cow, collections::BTreeMap, ops::RangeInclusive, sync::Arc};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use typed_builder::TypedBuilder;

use super::packed::{PalettedStorage, RawPalette};
use super::{
    CellNote, CellState, Chunk, ChunkCells, ChunkStorage, EnvOffset,
    LocalIndex, SavedItem,
};
use crate::{
    Barrel, Blank, BlockDef, BlockId, BlockRegistry, Cast, ChestSlots, Content,
    Farm, FireState, Furniture, Hearth, Hot, PitTop, Pot, SavedStack, SignText,
    Strap, Strung, VoxelLayer, WORLD_HEIGHT,
};

#[derive(Debug, Error)]
pub enum CodecError {
    #[error("cannot decode saved chunk: {0}")]
    Decode(#[from] postcard::Error),
    #[error("unknown saved block code: {0}")]
    UnknownCode(String),
    #[error("corrupt chunk: {0}")]
    Corrupt(String),
    #[error("damaged file: its checksum does not match")]
    Checksum,
}

/// A value on the disk, followed by the checksum of its bytes.
///
/// A flipped bit often still decodes, into other blocks or into more of an item.
pub(crate) struct Checksummed<T>(pub(crate) T);

impl<T: Serialize> Checksummed<T> {
    /// Serialize the value and seal it.
    pub(crate) fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = postcard::to_stdvec(&self.0)
            .expect("saved values serialize into a vector");
        bytes.extend(crc32fast::hash(&bytes).to_le_bytes());
        bytes
    }
}

impl<'a, T: Deserialize<'a>> Checksummed<T> {
    /// Check the whole file before anything in it counts.
    pub(crate) fn from_bytes(bytes: &'a [u8]) -> Result<Self, CodecError> {
        let (body, sum) =
            bytes.split_last_chunk().ok_or(CodecError::Checksum)?;
        if crc32fast::hash(body) != u32::from_le_bytes(*sum) {
            return Err(CodecError::Checksum);
        }
        let (value, rest) = postcard::take_from_bytes(body)?;
        if !rest.is_empty() {
            return Err(CodecError::Corrupt("trailing bytes".into()));
        }
        Ok(Self(value))
    }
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
    // With the codes of the ingots in place of the metals.
    casts: SavedCells<Cast<String>>,
    barrels: SavedCells<Barrel<SavedStack>>,
    straps: SavedCells<Strung<SavedStack>>,
    inner: SavedInner<'a>,
    // The finished piece names the pattern of a blank. Layer and voxels tell the progress.
    blanks: SavedCells<(&'a str, u8, VoxelLayer)>,
    anvils: SavedCells<SavedStack>,
    ropes: SavedCells<u16>,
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
    /// Validate the packed indices against the palette, and resolve every code in use once.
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
                let used = PalettedStorage::usage(palette.len(), bits, &words)?;
                let ids = palette.into_iter().zip(&used);
                let palette = ids
                    // A block that is no longer here may be gone from the pack as well.
                    .map(|(code, &used)| {
                        if used {
                            resolve(code)
                        } else {
                            Ok(BlockId::AIR)
                        }
                    })
                    .collect::<Result<_, _>>()?;
                let words = words.into_owned();
                if used.contains(&false) {
                    let padded = ChunkStorage::Paletted(PalettedStorage {
                        palette,
                        bits,
                        words,
                    });
                    padded.compacted().into_owned()
                } else {
                    let raw = RawPalette {
                        palette,
                        bits,
                        words,
                    };
                    ChunkStorage::Paletted(PalettedStorage::distinct(raw)?)
                }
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
    ///
    /// Version 42 has walled kilns, fields below glass, and armor in three layers.
    pub const SAVE_FORMAT: u32 = 42;

    /// Every hour that a world can reach. Beyond that they get too coarse to count them one
    /// by one, and nobody could replay the time since a much earlier one.
    pub const HOURS: RangeInclusive<f64> = 0. ..=1e12;

    /// Freeze the chunk against the registries that issued its IDs.
    pub fn to_saved_bytes(&self, content: &Content) -> Vec<u8> {
        let code = |id| {
            let def = content.blocks.def(id);
            def.expect("runtime block must be registered").code.as_str()
        };
        let stack = |stack| SavedStack::from((stack, content));
        let storage = self.cells.storage.compacted();
        let storage = match storage.as_ref() {
            ChunkStorage::Uniform(id) => SavedStorage::Uniform(code(*id)),
            ChunkStorage::Paletted(data) => SavedStorage::Paletted {
                palette: data.palette.iter().copied().map(code).collect(),
                bits: data.bits,
                words: data.words.as_slice().into(),
            },
        };
        // Saves keep a table for each kind of note, each with its own checks.
        let (mut blanks, mut anvils, mut casts) =
            (Vec::new(), Vec::new(), Vec::new());
        let (mut ropes, mut signs, mut barrels) =
            (Vec::new(), Vec::new(), Vec::new());
        let mut straps = Vec::new();
        for (&index, note) in &self.notes {
            match note {
                CellNote::Blank(blank) => {
                    let def = content.items.def(blank.output);
                    let output = def.expect("registered output").code.as_str();
                    blanks.push((index, (output, blank.layer, blank.voxels)));
                },
                CellNote::Anvil(it) => anvils.push((index, stack(*it))),
                CellNote::Cast(cast) => {
                    let code = |id| Some(content.items.def(id)?.code.clone());
                    casts.push((index, cast.map(code)));
                },
                CellNote::Rope(left) => ropes.push((index, *left)),
                CellNote::Sign(text) => {
                    signs.push((index, Cow::Borrowed(text)))
                },
                CellNote::Barrel(barrel) => {
                    let saved = barrel.map_stack(|it| Some(stack(it)));
                    barrels.push((index, saved));
                },
                &CellNote::Strap(Strung { way, stack: it }) => {
                    let stack = stack(it);
                    straps.push((index, Strung { way, stack }));
                },
            }
        }
        let saved = SavedChunk::builder()
            .storage(storage)
            .env_offsets(
                self.env_offsets.iter().map(|(&i, &o)| (i, o)).collect(),
            )
            .items(SavedItem::freeze(&self.items, content))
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
            .blanks(blanks)
            .anvils(anvils)
            .ropes(ropes)
            .signs(signs)
            .farms(self.farms.iter().map(|(&i, &farm)| (i, farm)).collect())
            .casts(casts)
            .barrels(barrels)
            .straps(straps)
            .build();
        Checksummed(saved).to_bytes()
    }

    /// Resolve every code against the current registries and validate each table.
    pub fn from_saved_bytes(
        bytes: &[u8],
        content: &Content,
    ) -> Result<Self, CodecError> {
        let Checksummed(saved) =
            Checksummed::<SavedChunk<'_>>::from_bytes(bytes)?;
        let resolve = |code: &str| {
            content
                .blocks
                .id(code)
                .ok_or_else(|| CodecError::UnknownCode(code.into()))
        };
        let mut chunk =
            Self::from(ChunkCells::from(saved.storage.restore(resolve)?));
        // Keep the original time until publication, even for delayed worker results.
        if !Self::HOURS.contains(&saved.saved_time) {
            return Err(CodecError::Corrupt("invalid save time".into()));
        }
        chunk.saved_time = saved.saved_time;
        for (index, fire) in SavedChunk::unique("fire", saved.fires)? {
            let fire = fire.resolve(content)?;
            let block = chunk.cell(index).block;
            // A pack without a fire pit has nothing to compare with.
            if content.fire.is_some_and(|fires| !fires.fits(block, &fire)) {
                let what = format!("a fire at {index:?} that no block has");
                return Err(CodecError::Corrupt(what));
            }
            chunk.fires.insert(index, fire);
        }
        for (index, slots) in SavedChunk::unique("chest", saved.chests)? {
            if !slots.iter().flatten().all(SavedStack::is_valid) {
                return Err(CodecError::Corrupt("invalid chest stack".into()));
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
        chunk.restore_anvils(saved.anvils, content)?;
        chunk.restore_casts(saved.casts, content)?;
        chunk.restore_ropes(saved.ropes, content)?;
        chunk.restore_barrels(saved.barrels, content)?;
        chunk.restore_straps(saved.straps, content)?;
        for (index, text) in SavedChunk::unique("sign", saved.signs)? {
            // The text belongs to the sign itself, also in water that has frozen since.
            let block = chunk.cell(index).occupant();
            let used = content.blocks.def(block).and_then(BlockDef::furniture);
            if used == Some(Furniture::Sign) {
                let note = CellNote::Sign(text.into_owned());
                chunk.notes.insert(index, note);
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
        chunk.items = SavedItem::restore(saved.items, content)?;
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

    /// Remember how worn every part of a rope is that still hangs there. How much a new one
    /// can take is up to the item that comes down.
    fn restore_ropes(
        &mut self,
        saved: SavedCells<u16>,
        content: &Content,
    ) -> Result<(), CodecError> {
        for (index, left) in SavedChunk::unique("rope", saved)? {
            if left == 0 {
                return Err(CodecError::Corrupt("invalid rope".into()));
            }
            let block = content.blocks.def(self.cell(index).occupant());
            if block.is_some_and(BlockDef::is_rope) {
                self.notes.insert(index, CellNote::Rope(left));
            } else {
                tracing::warn!(
                    "forgot how worn the rope at {index:?} was: its block is no longer one"
                );
            }
        }
        Ok(())
    }

    /// Fill the moulds again. A changed pack can leave less room or fewer uses.
    fn restore_casts(
        &mut self,
        saved: SavedCells<Cast<String>>,
        content: &Content,
    ) -> Result<(), CodecError> {
        for (index, cast) in SavedChunk::unique("mould", saved)? {
            if cast.uses == 0
                || cast.melt.as_ref().is_some_and(|it| it.units == 0)
            {
                return Err(CodecError::Corrupt("invalid mould".into()));
            }
            let Some(casting) =
                content.castings.get(self.cell(index).occupant())
            else {
                tracing::warn!(
                    "dropped the metal at {index:?}: its block is no longer a mould"
                );
                continue;
            };
            let filled = cast.melt.is_some();
            let mut cast = cast.map(|code| {
                let item = content.items.id(&code);
                item.filter(|&item| content.metals.get(item).is_some())
            });
            cast.uses = cast.uses.min(casting.uses);
            if let Some(melt) = &mut cast.melt {
                melt.units = melt.units.min(casting.units);
                // Metal without any heat is as cold as it gets.
                let cold = Hot::new(Hot::COLD, self.saved_time);
                cast.hot = cast.hot.or(Some(cold));
            } else if filled {
                tracing::warn!("the mould at {index:?} lost an unknown metal");
            }
            if cast != casting.fresh() {
                self.notes.insert(index, CellNote::Cast(cast));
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
                self.notes.insert(index, CellNote::Blank(blank));
            } else {
                tracing::warn!(
                    "restored an untouched blank at {index:?}: the work on layer {layer} of {code} no longer fits its pattern"
                );
            }
        }
        Ok(())
    }

    /// Fill the barrels again. What a changed pack no longer calls a liquid is gone, while
    /// goods stay until somebody takes them or breaks the block.
    fn restore_barrels(
        &mut self,
        saved: SavedCells<Barrel<SavedStack>>,
        content: &Content,
    ) -> Result<(), CodecError> {
        for (index, barrel) in SavedChunk::unique("barrel", saved)? {
            let liters = barrel.liquid.as_ref().map_or(1, |it| it.count);
            if !barrel.is_valid()
                || !barrel.stacks().all(SavedStack::is_valid)
                || liters > Barrel::MOST
            {
                return Err(CodecError::Corrupt("invalid barrel".into()));
            }
            let mut barrel = barrel.map_stack(|it| it.resolve(content));
            let liquid = barrel.liquid;
            barrel.liquid =
                liquid.filter(|it| content.items.is_liquid(it.item));
            if !barrel.is_empty() {
                self.notes.insert(index, CellNote::Barrel(barrel));
            }
        }
        Ok(())
    }

    /// Hang the straps up again. One that a changed pack knows nothing about any more is gone.
    fn restore_straps(
        &mut self,
        saved: SavedCells<Strung<SavedStack>>,
        content: &Content,
    ) -> Result<(), CodecError> {
        for (index, strung) in SavedChunk::unique("strap", saved)? {
            if !strung.stack.is_valid() || !Strap::is_way(strung.way) {
                return Err(CodecError::Corrupt("invalid strap".into()));
            }
            let part = content.power.part(self.cell(index).occupant());
            let count = strung.stack.count;
            let sound = part.is_some_and(|it| strung.is_sound(it, count));
            let Strung { way, stack } = strung;
            let stack = stack
                .resolve(content)
                .filter(|it| content.straps.kind(it.item).is_some());
            if let Some(stack) = stack.filter(|_| sound) {
                let note = CellNote::Strap(Strung { way, stack });
                self.notes.insert(index, note);
            } else {
                tracing::warn!("dropped the strap at {index:?}");
            }
        }
        Ok(())
    }

    /// Lay the metal back on every anvil. What a changed pack no longer calls metal, or an
    /// anvil, stays in its cell until somebody takes it or breaks the block.
    fn restore_anvils(
        &mut self,
        saved: SavedCells<SavedStack>,
        content: &Content,
    ) -> Result<(), CodecError> {
        for (index, stack) in SavedChunk::unique("anvil", saved)? {
            if !stack.is_valid() || stack.count != 1 {
                let what = "invalid metal on an anvil";
                return Err(CodecError::Corrupt(what.into()));
            }
            if let Some(stack) = stack.resolve(content) {
                self.notes.insert(index, CellNote::Anvil(stack));
            }
        }
        Ok(())
    }
}

impl SavedItem {
    /// Write down drops with their codes.
    fn freeze(items: &[Self], content: &Content) -> Vec<SavedItem<SavedStack>> {
        let stack = |stack| Some(SavedStack::from((stack, content)));
        items.iter().filter_map(|it| it.map_stack(stack)).collect()
    }

    /// Never publish corrupt positions, stacks or timers to the physics loop.
    fn restore(
        saved: Vec<SavedItem<SavedStack>>,
        content: &Content,
    ) -> Result<Vec<Self>, CodecError> {
        let valid = |item: &SavedItem<SavedStack>| {
            item.pos.is_finite()
                && (0. ..=f64::from(WORLD_HEIGHT)).contains(&item.pos.y)
                && item.age.is_finite()
                && item.age >= 0.
                && item.stack.is_valid()
        };
        if !saved.iter().all(valid) {
            return Err(CodecError::Corrupt("invalid dropped item".into()));
        }
        // A removed item must not prevent loading terrain or the remaining drops.
        let items = saved.into_iter();
        let items = items
            .filter_map(|item| item.map_stack(|stack| stack.resolve(content)));
        Ok(items.collect())
    }

    /// Freeze drops that lie outside of all layers in memory, for a file of their own.
    pub fn to_saved_bytes(items: &[Self], content: &Content) -> Vec<u8> {
        Checksummed(Self::freeze(items, content)).to_bytes()
    }

    /// Read back what [`Self::to_saved_bytes`] has written.
    pub fn from_saved_bytes(
        bytes: &[u8],
        content: &Content,
    ) -> Result<Vec<Self>, CodecError> {
        let Checksummed(saved) = Checksummed::from_bytes(bytes)?;
        Self::restore(saved, content)
    }
}

impl FireState<SavedStack> {
    /// Reject invalid timers and discard only a stack whose item disappeared.
    fn resolve(self, content: &Content) -> Result<FireState, CodecError> {
        // Every pack sets its own limits and times, so what is above them only has to burn or
        // cook to its end.
        let time = |hours: f64| hours.is_finite() && hours >= 0.;
        let valid = match &self {
            Self::Torch { hours_left } => {
                hours_left.is_finite() && *hours_left > 0.
            },
            Self::Pit(coals) => coals.is_valid(),
            Self::Oven { coals, heat } => {
                coals.is_valid() && time((*heat).into())
            },
            Self::Kiln { hours_left, logs } => {
                hours_left.is_finite()
                    && *hours_left > 0.
                    && logs.as_ref().is_none_or(SavedStack::is_valid)
            },
            Self::Pile(pile) => pile.is_valid(),
            Self::Forge(forge) => {
                forge.is_valid()
                    && forge.work.as_ref().is_none_or(SavedStack::is_valid)
            },
            Self::Bloomery(bloomery) => {
                bloomery.is_valid()
                    && bloomery.stacks().all(SavedStack::is_valid)
            },
            Self::Retort(retort) => {
                retort.is_valid() && retort.stacks().all(SavedStack::is_valid)
            },
            Self::Dome(dome) => dome.is_valid(),
        };
        if !valid {
            return Err(CodecError::Corrupt("invalid fire state".into()));
        }
        if let Some(top) = self.coals().and_then(|coals| coals.top.as_ref()) {
            let kind = self.hearth().expect("a fire with food");
            let portions = |stack: &SavedStack| {
                stack.is_valid() && stack.count <= Pot::PORTIONS
            };
            let valid = match top {
                PitTop::Rack(rack) => {
                    time(rack.cooked_hours) && rack.stack.is_valid()
                },
                PitTop::Pot(_) if kind != Hearth::Pit => false,
                PitTop::Pot(Pot::Raw {
                    slots,
                    cooked_hours,
                }) => {
                    cooked_hours.is_none_or(time)
                        && slots.iter().flatten().all(portions)
                },
                PitTop::Pot(Pot::Meal(meal)) => portions(meal),
                PitTop::Pot(Pot::Empty) => true,
                PitTop::Pot(Pot::Brine { cooked_hours }) => time(*cooked_hours),
                // What it is stays open, because the rest of a pot can age as well.
                PitTop::Pot(Pot::Dry(rest)) => {
                    rest.is_valid() && rest.count <= Pot::DRY_MAX
                },
            };
            if !valid {
                let what = "invalid rack or pot over a fire";
                return Err(CodecError::Corrupt(what.into()));
            }
        }
        let mut fire = self.map_stack(|stack| stack.resolve(content));
        // Neither two crucibles nor two pieces in work find room in the coals. How many ingots
        // do is up to the forge, however few of them make a stack.
        if let FireState::Forge(forge) = &mut fire
            && let Some(work) = &mut forge.work
            && work.count > 1
            && content.coals_hold(work, work.count) == Some(1)
        {
            tracing::warn!("kept 1 of {work:?} in a forge");
            work.count = 1;
        }
        if let FireState::Retort(retort) = &mut fire
            && let Some(def) = content.fire.and_then(|it| it.retort)
        {
            *retort = retort.unsealed_if_strange(&def, content);
        }
        // A changed pack can turn a meal into something else, or cook what it did not. It can
        // also have no use for ash any more.
        fire.settle_pot(content);
        if content.fire.is_some_and(|it| it.ash.item.is_none()) {
            fire.clear_ash();
        }
        Ok(fire)
    }
}
