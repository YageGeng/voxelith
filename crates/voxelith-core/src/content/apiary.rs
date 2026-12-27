//! Read the blocks that matter to bees.
use serde::Deserialize;

use super::{BlockRegistry, ContentError, pack::PackLoader};
use crate::{Apiary, BlockId};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ApiaryFile {
    empty: String,
    settled: String,
    full: String,
    wild: String,
    flowers: Vec<String>,
    decoy: Option<String>,
}

impl Apiary {
    /// Read the only file about bees of all packs, if there is one.
    pub(super) fn load(
        packs: &[PackLoader],
        blocks: &BlockRegistry,
    ) -> Result<Option<Self>, ContentError> {
        let mut found = None;
        for pack in packs {
            for file in pack.json_files("bees")? {
                let raw: ApiaryFile = file.read()?;
                let block = |key, name| file.block(key, name, blocks);
                let flowers = raw.flowers.iter().enumerate();
                let flowers = flowers
                    .map(|(i, it)| {
                        file.block(format!("flowers[{i}]"), it, blocks)
                    })
                    .collect::<Result<Box<[_]>, _>>()?;
                let decoy = raw.decoy.as_ref();
                let decoy = decoy.map(|it| block("decoy", it)).transpose()?;
                let apiary = Self::builder()
                    .empty(block("empty", &raw.empty)?)
                    .settled(block("settled", &raw.settled)?)
                    .full(block("full", &raw.full)?)
                    .wild(block("wild", &raw.wild)?)
                    .flowers(flowers)
                    .decoy(decoy)
                    .build();
                let forms =
                    [apiary.empty, apiary.settled, apiary.full, apiary.wild];
                let twice = |i: usize, it: &BlockId| {
                    forms.iter().skip(i + 1).any(|other| other == it)
                };
                if forms.iter().enumerate().any(|(i, it)| twice(i, it)) {
                    let reason = "expected four different blocks";
                    return Err(file.invalid(".", reason));
                }
                if found.replace(apiary).is_some() {
                    let reason = "another file is about bees already";
                    return Err(file.invalid(".", reason));
                }
            }
        }
        Ok(found)
    }

    /// Follow the blocks into the registry of a server. Without all forms there are no bees.
    pub(super) fn remapped(
        &self,
        resolve: impl Fn(BlockId) -> Option<BlockId>,
    ) -> Option<Self> {
        let flowers = self.flowers.iter().filter_map(|&id| resolve(id));
        let apiary = Self::builder()
            .empty(resolve(self.empty)?)
            .settled(resolve(self.settled)?)
            .full(resolve(self.full)?)
            .wild(resolve(self.wild)?)
            .flowers(flowers.collect())
            .decoy(self.decoy.and_then(&resolve));
        Some(apiary.build())
    }
}
