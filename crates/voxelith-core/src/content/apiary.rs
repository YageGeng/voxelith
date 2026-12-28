//! Read the blocks that matter to bees.
use glam::IVec3;
use serde::Deserialize;

use super::{
    ContentError,
    blocks::BlockLinks,
    def::Remap,
    pack::{Known, PackBook, PackFile},
};
use crate::Apiary;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ApiaryFile {
    empty: String,
    settled: String,
    full: String,
    wild: String,
    /// The tag of every block that bees fly to.
    flower_tag: String,
    decoy: Option<String>,
    // On the level, and up and down.
    reach: [u8; 2],
    decoy_reach: u8,
    swarm_days: f64,
    honey_days: f64,
    sting: f32,
}

impl ApiaryFile {
    /// Bees that fly farther would look at more land than anybody has in memory.
    const FARTHEST: u8 = 16;

    /// Refuse numbers with which the bees never get anything done.
    fn check(&self, file: &PackFile<'_>) -> Result<(), ContentError> {
        let near = |it: u8| (1..=Self::FARTHEST).contains(&it);
        let days = |it: f64| (0.1..=1000.).contains(&it);
        file.check([
            (
                self.reach.into_iter().all(near) && near(self.decoy_reach),
                "reach",
                "expected 1 to 16 blocks, also for decoy_reach",
            ),
            (
                days(self.swarm_days) && days(self.honey_days),
                "swarm_days",
                "expected 0.1 to 1000 days, also for honey_days",
            ),
            (
                (0. ..=100.).contains(&self.sting),
                "sting",
                "expected 0 to 100",
            ),
        ])
    }
}

impl PackBook for Option<Apiary> {
    const DIRECTORY: &'static str = "bees";

    /// Read the only file about bees that all packs may have together.
    fn read(
        &mut self,
        file: &PackFile<'_>,
        known: Known<'_>,
    ) -> Result<(), ContentError> {
        let raw: ApiaryFile = file.read()?;
        raw.check(file)?;
        let block = |key, name| file.block(key, name, known.blocks);
        let decoy = raw.decoy.as_ref().map(|it| block("decoy", it));
        let forms = [
            block("empty", &raw.empty)?,
            block("settled", &raw.settled)?,
            block("full", &raw.full)?,
            block("wild", &raw.wild)?,
        ];
        let flowers = BlockLinks::tagged(known.links, &raw.flower_tag);
        let mut others = forms.iter().enumerate();
        file.check([
            (
                others
                    .all(|(i, it)| !forms.iter().skip(i + 1).any(|o| o == it)),
                ".",
                "expected four different blocks",
            ),
            (
                !flowers.is_empty(),
                "flower_tag",
                "expected at least one block",
            ),
            (self.is_none(), ".", "another file is about bees already"),
        ])?;
        let [empty, settled, full, wild] = forms;
        let [level, up] = raw.reach.map(i32::from);
        *self = Some(
            Apiary::builder()
                .empty(empty)
                .settled(settled)
                .full(full)
                .wild(wild)
                .flowers(flowers)
                .decoy(decoy.transpose()?)
                .reach(IVec3::new(level, up, level))
                .decoy_reach(IVec3::splat(raw.decoy_reach.into()))
                .swarm_days(raw.swarm_days)
                .honey_days(raw.honey_days)
                .sting(raw.sting)
                .build(),
        );
        Ok(())
    }

    /// Without all forms of a hive there are no bees.
    fn remapped(&self, ids: &Remap<'_>) -> Self {
        let mut apiary = self.clone()?;
        let Apiary {
            empty,
            settled,
            full,
            wild,
            flowers,
            decoy,
            reach: _,
            decoy_reach: _,
            swarm_days: _,
            honey_days: _,
            sting: _,
        } = &mut apiary;
        for form in [empty, settled, full, wild] {
            *form = (ids.block)(*form)?;
        }
        *flowers = flowers.iter().filter_map(|&id| (ids.block)(id)).collect();
        *decoy = decoy.and_then(ids.block);
        Some(apiary)
    }
}
