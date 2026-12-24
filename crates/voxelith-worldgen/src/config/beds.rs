//! What lies below water: the beds of lakes, the common floor of the sea, the rocks of
//! cold water and the reefs of warm water.
use serde::Deserialize;
use typed_builder::TypedBuilder;
use voxelith_core::BlockId;

use super::{ConfigFile, Depth, WorldGenError};
use crate::seed::PatchSize;

/// A ground with patches of other materials at some depths.
#[derive(Debug, Clone)]
pub(crate) struct Bed<N = PatchSize> {
    pub block: BlockId,
    pub thickness: u8,
    /// The first patch that covers a bed replaces the common block.
    pub patches: Box<[BedPatch<N>]>,
}

/// One material that replaces the common bed within its patches.
#[derive(Debug, Clone)]
pub(crate) struct BedPatch<N = PatchSize> {
    pub block: BlockId,
    pub depth: Depth,
    pub noise: N,
}

/// The floor of the sea, with rocks or reefs on top of the common bed.
#[derive(Debug, Clone, TypedBuilder)]
pub(crate) struct SeaBed<N = PatchSize> {
    pub block: BlockId,
    pub thickness: u8,
    // Packs without a word about either have an even bed.
    #[builder(default)]
    pub rocks: Option<Rocks<N>>,
    #[builder(default)]
    pub reef: Option<Reef<N>>,
}

/// Rocks that rise in patches, where seaweed finds a hold.
#[derive(Debug, Clone, TypedBuilder)]
pub(crate) struct Rocks<N = PatchSize> {
    pub block: BlockId,
    /// Covers the edge of a patch, between the rock and the common bed.
    pub rim: BlockId,
    /// The highest rise above the common bed in blocks.
    pub height: u8,
    pub patch: N,
    /// Cuts the rise into steps and gullies.
    pub detail: N,
}

/// Coral rock that grows from the floor to just below the surface of a warm sea, in
/// place of the other rocks.
#[derive(Debug, Clone, TypedBuilder)]
pub(crate) struct Reef<N = PatchSize> {
    /// The annual mean where the first reefs lie flat on the floor.
    pub min_temp: f32,
    /// The highest rise above the common bed in blocks.
    pub height: u8,
    /// How many cells of water stay free above the rock.
    pub crest: u8,
    /// Covers the grooves and a ring around the rock.
    pub rim: BlockId,
    /// The rock itself, which changes its colour in patches. Its layers, like those of
    /// the rim, replace the common bed below the old floor.
    pub rock: Bed<N>,
    pub patch: N,
    /// Cuts the top into steps.
    pub detail: N,
    /// Grooves wind along the borders of these patches.
    pub grooves: N,
}

impl Reef {
    /// So deep a reef reaches into the common bed.
    const ROOT: u8 = 3;
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct BedRule {
    block: String,
    thickness: u8,
    #[serde(default)]
    patches: Vec<BedPatchRule>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BedPatchRule {
    block: String,
    depth: Depth,
    patch: f64,
    cover: f64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SeaBedRule {
    block: String,
    thickness: u8,
    rocks: Option<RocksRule>,
    reef: Option<ReefRule>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RocksRule {
    block: String,
    rim: String,
    patch: f64,
    cover: f64,
    height: u8,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReefRule {
    min_temp: f32,
    patch: f64,
    cover: f64,
    height: u8,
    crest: u8,
    rim: String,
    block: String,
    #[serde(default)]
    patches: Vec<BedPatchRule>,
}

impl ConfigFile<'_> {
    /// Resolve the common bed and the size of every patch in priority order.
    pub(super) fn bed(
        &self,
        path: &str,
        rule: BedRule,
    ) -> Result<Bed, WorldGenError> {
        let patches = rule
            .patches
            .into_iter()
            .enumerate()
            .map(|(i, patch)| {
                let path = format!("{path}.patches[{i}]");
                Ok(BedPatch {
                    block: self
                        .block(&patch.block, &format!("{path}.block"))?,
                    depth: patch.depth,
                    noise: self.patch(&path, (patch.patch, patch.cover))?,
                })
            })
            .collect::<Result<_, WorldGenError>>()?;
        Ok(Bed {
            block: self.block(&rule.block, &format!("{path}.block"))?,
            thickness: self
                .positive(&format!("{path}.thickness"), rule.thickness)?,
            patches,
        })
    }

    /// Resolve the common floor of the sea with its rocks and reefs.
    pub(super) fn seabed(
        &self,
        rule: SeaBedRule,
    ) -> Result<SeaBed, WorldGenError> {
        Ok(SeaBed::builder()
            .block(self.block(&rule.block, "oceanbed.block")?)
            .thickness(self.positive("oceanbed.thickness", rule.thickness)?)
            .rocks(rule.rocks.map(|rule| self.rocks(rule)).transpose()?)
            .reef(rule.reef.map(|rule| self.reef(rule)).transpose()?)
            .build())
    }

    /// Resolve the rocks with the size of their patches.
    fn rocks(&self, rule: RocksRule) -> Result<Rocks, WorldGenError> {
        Ok(Rocks::builder()
            .block(self.block(&rule.block, "oceanbed.rocks.block")?)
            .rim(self.block(&rule.rim, "oceanbed.rocks.rim")?)
            .height(self.positive("oceanbed.rocks.height", rule.height)?)
            .patch(self.patch("oceanbed.rocks", (rule.patch, rule.cover))?)
            .detail(SeaBed::STEPS)
            .build())
    }

    /// Resolve the reefs, which must neither reach the air nor vanish in the floor.
    fn reef(&self, rule: ReefRule) -> Result<Reef, WorldGenError> {
        if !rule.min_temp.is_finite() {
            return Err(self.invalid("oceanbed.reef.min_temp must be finite"));
        }
        let rock = BedRule {
            block: rule.block,
            thickness: Reef::ROOT,
            patches: rule.patches,
        };
        Ok(Reef::builder()
            .min_temp(rule.min_temp)
            .height(self.positive("oceanbed.reef.height", rule.height)?)
            .crest(self.positive("oceanbed.reef.crest", rule.crest)?)
            .rim(self.block(&rule.rim, "oceanbed.reef.rim")?)
            .rock(self.bed("oceanbed.reef", rock)?)
            .patch(self.patch("oceanbed.reef", (rule.patch, rule.cover))?)
            .detail(SeaBed::STEPS)
            .grooves(Reef::GROOVES)
            .build())
    }
}
