//! Read what comes out of each mould.
use std::{collections::BTreeMap, sync::Arc};

use serde::Deserialize;

use super::{
    ContentError, ItemRegistry, Metal, MetalBook, PatternBook,
    def::Remap,
    pack::{Known, PackBook, PackFile},
};
use crate::{BlockId, Casting, ItemStack, Pattern, VoxelLayer};

/// Every mould of all packs. Packs can do without any.
#[derive(Debug, Clone, Default)]
pub struct CastBook(Vec<Casting>);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CastFile {
    mould: String,
    /// The finished piece of each metal, by the code of the ingot.
    outputs: BTreeMap<String, String>,
    units: u16,
    uses: u16,
}

impl PackBook for CastBook {
    const DIRECTORY: &'static str = "casting";

    /// Add one mould. Its hollow is still open, because it follows from the clay.
    fn read(
        &mut self,
        file: &PackFile<'_>,
        known: Known<'_>,
    ) -> Result<(), ContentError> {
        let raw: CastFile = file.read()?;
        let mould = file.block("mould", &raw.mould, known.blocks)?;
        let outputs = raw.outputs.iter().map(|(metal, output)| {
            let key = format!("outputs.{metal}");
            let metal = file.item(key.clone(), metal, known.items)?;
            Ok((metal, file.product(&key, output, known.items)?))
        });
        let outputs = outputs.collect::<Result<Box<[_]>, ContentError>>()?;
        file.check_unique("outputs", outputs.iter().map(|it| it.0))?;
        let def = known.blocks.def(mould);
        let own = def.and_then(|def| known.items.id(&def.code));
        file.check([
            (
                self.get(mould).is_none(),
                "mould",
                "another file already tells what comes out of this block",
            ),
            (
                own.is_some(),
                "mould",
                "expected a block that players can carry away",
            ),
            (
                !outputs.is_empty(),
                "outputs",
                "expected a finished piece for some metal",
            ),
            (raw.units > 0, "units", "expected some metal"),
            (raw.uses > 0, "uses", "expected at least one use"),
        ])?;
        self.0.push(
            Casting::builder()
                .mould(mould)
                .outputs(outputs)
                .units(raw.units)
                .uses(raw.uses)
                .hollow(Arc::default())
                .build(),
        );
        Ok(())
    }

    /// Leave out moulds and pieces that a server does not know.
    fn remapped(&self, ids: &Remap<'_>) -> Self {
        let known = self.0.iter().filter_map(|casting| {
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
        Self(known.collect())
    }
}

impl CastBook {
    /// Find the hollow of every mould in the clay that it is fired from, and refuse a piece of
    /// something that is no metal.
    pub(super) fn link(
        &mut self,
        known: Known<'_>,
        patterns: &PatternBook,
        metals: &MetalBook,
    ) -> Result<(), ContentError> {
        for casting in &mut self.0 {
            let fires = |pattern: &&Pattern| {
                let raw = known.items.def(pattern.output)?.placed()?;
                let into = known.blocks.def(raw)?.craft.as_ref()?.fires_into;
                (into == Some(casting.mould)).then_some(())
            };
            let clay = patterns.all().find(|it| fires(it).is_some());
            let hollow = clay.map(Pattern::hollow).unwrap_or_default();
            let code = known.blocks.def(casting.mould).map(|def| &def.code);
            if hollow.iter().all(VoxelLayer::is_empty) {
                return Err(ContentError::InvalidRegistry(format!(
                    "no clay leaves a hollow in the mould {code:?}"
                )));
            }
            for &(metal, output) in &casting.outputs {
                let flaw = match metals.get(metal) {
                    None => "takes something that never melts",
                    Some(metal) if casting.units % metal.bit() != 0 => {
                        "does not take whole bits"
                    },
                    // Nobody would have to hammer it, however little metal it took.
                    Some(_)
                        if metals
                            .all()
                            .iter()
                            .any(|it| it.billet == Some(output)) =>
                    {
                        "makes something that only a hammer can begin"
                    },
                    Some(metal)
                        if metals
                            .smelting(output)
                            .is_some_and(|(of, _)| of.ingot != metal.ingot) =>
                    {
                        "turns one metal into another"
                    },
                    Some(_)
                        if metals.get(output).is_some()
                            && casting.units != Metal::INGOT =>
                    {
                        "makes an ingot out of anything but 100 units"
                    },
                    Some(_)
                        if metals
                            .smelting(output)
                            .is_some_and(|it| it.1 > casting.units) =>
                    {
                        "makes something with more metal than it takes"
                    },
                    Some(_) => continue,
                };
                return Err(ContentError::InvalidRegistry(format!(
                    "the mould {code:?} {flaw}"
                )));
            }
            casting.hollow = hollow;
        }
        Ok(())
    }

    /// List every mould.
    pub fn all(&self) -> &[Casting] {
        &self.0
    }

    /// Find out what comes of a mould.
    pub fn get(&self, mould: BlockId) -> Option<&Casting> {
        self.0.iter().find(|casting| casting.mould == mould)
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
