//! Read what comes out of each mould.
use std::{collections::BTreeMap, sync::Arc};

use serde::Deserialize;

use super::{
    ContentError, ItemRegistry, Metal, MetalBook, PatternBook,
    def::Remap,
    index::Index,
    pack::{Known, PackFile, PackLoader},
};
use crate::{BlockId, Casting, ItemId, ItemStack, Pattern, VoxelLayer};

/// Every mould of all packs. Packs can do without any.
#[derive(Debug, Clone, Default)]
pub struct CastBook {
    castings: Vec<Casting>,
    /// Finds the only entry of a mould by its block.
    index: Index,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CastFile {
    mould: String,
    /// The finished piece of each metal, by the code of the ingot.
    outputs: BTreeMap<String, String>,
    units: u16,
    uses: u16,
}

impl CastFile {
    /// The most metal that one mould takes, which is a hundred ingots.
    const MOST: u16 = 100 * Metal::INGOT;
}

impl CastBook {
    pub(super) const DIRECTORY: &'static str = "casting";

    /// Read every mould once the metals and the shapes of clay are known.
    pub(super) fn load(
        packs: &[PackLoader],
        known: Known<'_>,
        patterns: &PatternBook,
        metals: &MetalBook,
    ) -> Result<Self, ContentError> {
        let mut book = Self::default();
        for file in &PackLoader::files(packs, Self::DIRECTORY)? {
            let raw: CastFile = file.read()?;
            let mould = file.block("mould", &raw.mould, known.blocks)?;
            let def = known.blocks.def(mould);
            let own = def.and_then(|def| known.items.id(&def.code));
            // The hollow follows from the clay that the mould is fired from.
            let fires = |pattern: &&Pattern| {
                let raw = known.items.def(pattern.output)?.placed()?;
                let into = known.blocks.def(raw)?.craft.as_ref()?.fires_into;
                (into == Some(mould)).then_some(())
            };
            let clay = patterns.all().find(|it| fires(it).is_some());
            let hollow = clay.map(Pattern::hollow).unwrap_or_default();
            file.check([
                (
                    book.get(mould).is_none(),
                    "mould",
                    "another file already tells what comes out of this block",
                ),
                (
                    own.is_some(),
                    "mould",
                    "expected a block that players can carry away",
                ),
                (
                    !hollow.iter().all(VoxelLayer::is_empty),
                    "mould",
                    "no clay leaves a hollow in this mould",
                ),
                (
                    !raw.outputs.is_empty(),
                    "outputs",
                    "expected a finished piece for some metal",
                ),
                (
                    (1..=CastFile::MOST).contains(&raw.units),
                    "units",
                    "expected 1 to 10000 units of metal",
                ),
                (raw.uses > 0, "uses", "expected at least one use"),
            ])?;
            let outputs = raw.outputs.iter().map(|(metal, output)| {
                let key = format!("outputs.{metal}");
                let metal = file.item(key.clone(), metal, known.items)?;
                let output = file.product(&key, output, known.items)?;
                file.check_cast((metal, output), raw.units, &key, metals)?;
                Ok((metal, output))
            });
            let outputs =
                outputs.collect::<Result<Box<[_]>, ContentError>>()?;
            file.check_unique("outputs", outputs.iter().map(|it| it.0))?;
            book.push(
                Casting::builder()
                    .mould(mould)
                    .outputs(outputs)
                    .units(raw.units)
                    .uses(raw.uses)
                    .hollow(hollow)
                    .build(),
            );
        }
        Ok(book)
    }

    /// Add a mould under its block.
    fn push(&mut self, casting: Casting) {
        self.index.add(casting.mould.0, self.castings.len());
        self.castings.push(casting);
    }

    /// Leave out moulds and pieces that a server does not know.
    pub(super) fn remapped(&self, ids: &Remap<'_>) -> Self {
        let mut book = Self::default();
        let known = self.castings.iter().filter_map(|casting| {
            let Casting {
                mould,
                outputs,
                units,
                uses,
                hollow,
            } = casting;
            let outputs = outputs.iter().filter_map(|&(metal, output)| {
                Some(((ids.item)(metal)?, (ids.item)(output)?))
            });
            Some(
                Casting::builder()
                    .mould((ids.block)(*mould)?)
                    .outputs(outputs.collect())
                    .units(*units)
                    .uses(*uses)
                    .hollow(Arc::clone(hollow))
                    .build(),
            )
        });
        known.for_each(|casting| book.push(casting));
        book
    }

    /// List every mould.
    pub fn all(&self) -> &[Casting] {
        &self.castings
    }

    /// Find out what comes of a mould.
    pub fn get(&self, mould: BlockId) -> Option<&Casting> {
        self.castings.get(*self.index.places(mould.0).first()?)
    }

    /// Find the mould in a hand.
    pub fn held(
        &self,
        stack: &ItemStack,
        items: &ItemRegistry,
    ) -> Option<&Casting> {
        self.get(items.def(stack.item)?.block?)
    }
}

impl PackFile<'_> {
    /// Refuse a finished piece of something that is no metal, or with more metal in it than
    /// the mould takes.
    fn check_cast(
        &self,
        (metal, output): (ItemId, ItemId),
        units: u16,
        key: &str,
        metals: &MetalBook,
    ) -> Result<(), ContentError> {
        let Some(metal) = metals.get(metal) else {
            return Err(self.invalid(key, "expected the ingot of a metal"));
        };
        let melts = metals.smelting(output);
        let piece = metals.of_piece(output);
        self.check([
            (
                units.is_multiple_of(metal.bit()),
                "units",
                "expected whole bits of every metal",
            ),
            // Nobody would have to hammer it, however little metal it took.
            (
                piece.is_none_or(|it| it.billet != Some(output)),
                key,
                "makes something that only a hammer can begin",
            ),
            (
                melts.is_none_or(|(of, _)| of.ingot == metal.ingot),
                key,
                "turns one metal into another",
            ),
            (
                metals.get(output).is_none() || units == Metal::INGOT,
                key,
                "makes an ingot out of anything but 100 units",
            ),
            (
                melts.is_none_or(|(_, it)| it <= units),
                key,
                "makes something with more metal than it takes",
            ),
        ])
    }
}

impl Pattern {
    /// Tell which voxels of a finished piece hold something that is poured in from above.
    ///
    /// Those are the gaps that the piece itself surrounds in their layer.
    pub(super) fn hollow(&self) -> Arc<[VoxelLayer]> {
        let edge: VoxelLayer = (0..VoxelLayer::SIZE)
            .flat_map(|at| {
                let far = VoxelLayer::SIZE - 1;
                [(at, 0), (at, far), (0, at), (far, at)]
            })
            .collect();
        let gaps = self.layers.iter().map(|&layer| {
            let open = VoxelLayer::FULL - layer;
            // A piece that reaches the edge leaves nothing open there.
            let rim = open - (VoxelLayer::FULL - edge);
            open - open.attached(&rim)
        });
        gaps.collect()
    }
}
