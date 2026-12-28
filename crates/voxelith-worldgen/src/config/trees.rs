use serde::Deserialize;
use typed_builder::TypedBuilder;
use voxelith_core::{BlockId, BlockSupport};

use super::{ClimateRange, ConfigFile, WorldGenError};

/// How a species grows, in blocks, degrees and fractions of the trunk.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Growth {
    /// Shortest and tallest trunk.
    pub height: (u8, u8),
    /// Four logs per level instead of one.
    #[serde(default)]
    pub thick: bool,
    /// Largest sideways drift of the trunk per block of height.
    #[serde(default, deserialize_with = "ConfigFile::share")]
    pub lean: f32,
    /// Tallest buttress against the foot of the trunk.
    #[serde(default)]
    pub flare: u8,
    /// Radius of the leaves around the top of the trunk.
    #[serde(default)]
    pub tip: f32,
    /// Single leaves stacked above the trunk, as on a conifer.
    #[serde(default)]
    pub spire: u8,
    pub limbs: Limbs,
    pub pads: Pads,
    pub stilts: Option<Stilts>,
}

/// The branches of a tree, from the lowest whorl to the highest.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Limbs {
    /// Height of the lowest whorl as a fraction of the trunk.
    #[serde(deserialize_with = "ConfigFile::share")]
    pub from: f32,
    /// Blocks between two whorls.
    pub every: f32,
    /// Fewest and most limbs per whorl.
    pub count: (u8, u8),
    /// Angle above the horizon at the lowest and the highest whorl.
    pub pitch: (f32, f32),
    /// Change of that angle per block along a limb.
    #[serde(default)]
    pub bend: f32,
    /// Length at the bottom, in the middle and at the top of the crown.
    pub length: [f32; 3],
    /// Fraction of a limb that is made of wood.
    #[serde(deserialize_with = "ConfigFile::share")]
    pub wood: f32,
}

/// Flattened clumps of leaves along the outer part of each limb.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Pads {
    pub radius: (f32, f32),
    /// Height of a pad relative to its width.
    pub flat: f32,
    /// Fraction of a limb that stays without leaves.
    #[serde(deserialize_with = "ConfigFile::share")]
    pub bare: f32,
    /// Blocks between two pads.
    pub every: f32,
}

/// Arched roots that carry the trunk above shallow water.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Stilts {
    pub count: (u8, u8),
    /// Where they leave the trunk, in blocks above its foot.
    pub height: u8,
}

impl Growth {
    /// The longest limb and the widest clump of leaves, in blocks.
    const LONGEST: f32 = 24.;
    /// The tallest trunk. Leaves above the top of the world would be lost anyway.
    const TALLEST: u8 = 96;
    /// The most limbs of one whorl and the most stilts of one trunk.
    const CROWDED: u8 = 16;
    /// The least distance between two whorls. A smaller one would vanish in the rounding of
    /// the height, and the crown would never end.
    const CLOSEST: f32 = 0.25;
    /// No tree may take a larger volume than this, nor look at more cells while it grows.
    /// The largest shipped tree stays below a tenth of it.
    pub(crate) const CELLS: f64 = (1 << 20) as f64;

    /// Name the first field that would produce an empty, an endless or a huge tree.
    pub(crate) fn validate(&self) -> Result<(), &'static str> {
        let ordered = |(low, high): (u8, u8), most: u8| {
            0 < low && low <= high && high <= most
        };
        let positive = |value: f32| value.is_finite() && value > 0.;
        // Bound every length so one pack cannot make each column scan the world.
        let length = |value: f32| (0.0..=Self::LONGEST).contains(&value);
        let angle = |value: f32| (-180.0..=180.0).contains(&value);
        let Self { limbs, pads, .. } = self;
        let shortest = self.height.0;
        let checks = [
            (
                ordered(self.height, Self::TALLEST),
                "height must be positive, ordered and at most 96",
            ),
            (length(self.tip), "tip must be in 0..=24"),
            // The scratch volume of a tree ends right above its crown.
            (
                self.flare <= shortest,
                "flare must not be higher than the shortest trunk",
            ),
            (
                limbs.every.is_finite() && limbs.every >= Self::CLOSEST,
                "limbs.every must be at least 0.25",
            ),
            (
                ordered(limbs.count, Self::CROWDED),
                "limbs.count must be positive, ordered and at most 16",
            ),
            (
                [limbs.pitch.0, limbs.pitch.1, limbs.bend]
                    .into_iter()
                    .all(angle),
                "limbs.pitch and limbs.bend must be in -180..=180",
            ),
            (
                limbs.length.into_iter().all(length),
                "limbs.length must be in 0..=24",
            ),
            (
                positive(pads.radius.0)
                    && pads.radius.0 <= pads.radius.1
                    && length(pads.radius.1),
                "pads.radius must be positive, ordered and at most 24",
            ),
            (
                positive(pads.flat) && pads.flat <= 4.,
                "pads.flat must be positive and at most 4",
            ),
            (positive(pads.every), "pads.every must be positive"),
            (
                self.stilts.as_ref().is_none_or(|stilts| {
                    ordered(stilts.count, Self::CROWDED)
                        && (1..=shortest).contains(&stilts.height)
                }),
                "stilts must have an ordered count of at most 16, and leave the shortest trunk",
            ),
        ];
        if let Some((_, reason)) = checks.into_iter().find(|(valid, _)| !valid)
        {
            return Err(reason);
        }
        // Values that are harmless alone can still multiply.
        if self.volume() > Self::CELLS || self.work() > Self::CELLS {
            return Err(
                "height, limbs and pads together make too large a tree",
            );
        }
        Ok(())
    }
}

/// Hanging plants below the lowest leaves, with their pack code or resolved ID.
#[derive(Debug, Copy, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Strands<B = BlockId> {
    pub block: B,
    #[serde(deserialize_with = "ConfigFile::share")]
    pub chance: f32,
    pub length: (u8, u8),
}

/// Nests of wild bees below the lowest leaves of some trees.
#[derive(Debug, Copy, Clone, PartialEq, Deserialize, TypedBuilder)]
#[serde(deny_unknown_fields)]
pub(crate) struct Nests<B = BlockId> {
    pub block: B,
    /// How many of the trees have one, where the climate allows it.
    #[serde(deserialize_with = "ConfigFile::share")]
    pub chance: f32,
    pub min_temp: f32,
    #[serde(deserialize_with = "ConfigFile::share")]
    pub min_rain: f32,
}

#[derive(Debug, Clone, TypedBuilder)]
pub(crate) struct Trees {
    pub spacing: i32,
    // Species without a local whitelist inherit the pack's tree substrates.
    pub ground: Box<[BlockId]>,
    pub species: Vec<TreeSpecies>,
    #[builder(default)]
    pub nests: Option<Nests>,
}

#[derive(Debug, Clone, TypedBuilder)]
pub(crate) struct TreeSpecies {
    pub log: BlockId,
    /// Bark on every side for limbs, buttresses and stilts.
    pub branch: BlockId,
    pub leaves: BlockId,
    pub weight: f32,
    pub climate: ClimateRange,
    pub min_forest: f32,
    #[builder(default)]
    pub base_chance: f32,
    #[builder(default)]
    pub ground: Box<[BlockId]>,
    #[builder(default)]
    pub water_depth: u8,
    pub growth: Growth,
    #[builder(default)]
    pub strands: Option<Strands>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TreesFile {
    spacing: i32,
    #[serde(default)]
    ground: Vec<String>,
    species: Vec<SpeciesRule>,
    nests: Option<Nests<String>>,
}

// Keep flat species gates strict, including optional limits on tropical trees.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SpeciesRule {
    code: String,
    log: String,
    branch: String,
    leaves: String,
    weight: f32,
    min_temp: f32,
    max_temp: Option<f32>,
    #[serde(default)]
    min_rain: f32,
    max_rain: Option<f32>,
    #[serde(default, deserialize_with = "ConfigFile::share")]
    min_forest: f32,
    #[serde(default, deserialize_with = "ConfigFile::share")]
    base_chance: f32,
    #[serde(default)]
    ground: Vec<String>,
    #[serde(default)]
    water_depth: u8,
    growth: Growth,
    strands: Option<Strands<String>>,
}

impl ConfigFile<'_> {
    /// Resolve the pack in file order so a weighted draw has a stable species index.
    pub(super) fn trees(&self) -> Result<Trees, WorldGenError> {
        let data: TreesFile = self.read()?;
        if data.spacing <= 0 {
            return Err(self.invalid("spacing must be positive"));
        }
        let species = data
            .species
            .into_iter()
            .enumerate()
            .map(|(i, tree)| tree.resolve(self, i))
            .collect::<Result<Vec<_>, _>>()?;
        let nests = data.nests.map(|it| it.resolve(self, &species));
        Ok(Trees::builder()
            .nests(nests.transpose()?)
            .spacing(data.spacing)
            .ground(self.blocks(&data.ground, "ground")?)
            .species(species)
            .build())
    }
}

impl SpeciesRule {
    /// Validate every inclusive draw before the height and shape samplers use it.
    fn resolve(
        self,
        file: &ConfigFile<'_>,
        i: usize,
    ) -> Result<TreeSpecies, WorldGenError> {
        let path = format!("species[{i}]");
        let invalid = |reason: &str| file.invalid(format!("{path}.{reason}"));
        let climate = ClimateRange::builder()
            .min_temp(self.min_temp)
            .max_temp(self.max_temp.unwrap_or(f32::INFINITY))
            .min_rain(self.min_rain)
            // Rainfall is normalized. Omitted limits accept the full range.
            .max_rain(self.max_rain.unwrap_or(1.))
            .build();
        if self.code.trim().is_empty() {
            return Err(invalid("code must not be empty"));
        }
        if !self.weight.is_finite() || self.weight <= 0.0 {
            return Err(invalid("weight must be positive and finite"));
        }
        if !climate.is_valid() {
            // Keep field-specific diagnostics for a rejected explicit upper limit.
            if (0.0..=1.0).contains(&self.min_rain)
                && !(self.min_rain..=1.0).contains(&climate.max_rain)
            {
                return Err(invalid("max_rain must be in min_rain..=1"));
            }
            return Err(invalid(
                "min_temp/max_temp must be ordered and min_rain in 0..=1",
            ));
        }
        self.growth
            .validate()
            .map_err(|reason| invalid(&format!("growth.{reason}")))?;
        let block = |code: &str, field: &str| {
            file.block(code, &format!("{path}.{field}"))
        };
        let leaves = block(&self.leaves, "leaves")?;
        let strands = self
            .strands
            .map(|strands| strands.resolve(file, &path, leaves))
            .transpose()?;
        Ok(TreeSpecies::builder()
            .log(block(&self.log, "log")?)
            .branch(block(&self.branch, "branch")?)
            .leaves(leaves)
            .weight(self.weight)
            .climate(climate)
            .min_forest(self.min_forest)
            .base_chance(self.base_chance)
            .ground(file.blocks(&self.ground, &format!("{path}.ground"))?)
            .water_depth(self.water_depth)
            .growth(self.growth)
            .strands(strands)
            .build())
    }
}

impl Nests<String> {
    /// Check that the nest can hang from every kind of tree.
    fn resolve(
        self,
        file: &ConfigFile<'_>,
        species: &[TreeSpecies],
    ) -> Result<Nests, WorldGenError> {
        if !self.min_temp.is_finite() {
            return Err(file.invalid("nests.min_temp must be finite"));
        }
        let block = file.block(&self.block, "nests.block")?;
        let hangs = |tree: &TreeSpecies| {
            let air = BlockId::AIR.into();
            file.registry.is_attached(block, air, Some(tree.leaves))
        };
        if !species.iter().all(hangs) {
            return Err(
                file.invalid("nests.block must hang from all the leaves")
            );
        }
        Ok(Nests::builder()
            .block(block)
            .chance(self.chance)
            .min_temp(self.min_temp)
            .min_rain(self.min_rain)
            .build())
    }
}

impl Strands<String> {
    /// Resolve anchors now so the server's support check accepts every generated chain.
    fn resolve(
        self,
        file: &ConfigFile<'_>,
        species: &str,
        leaves: BlockId,
    ) -> Result<Strands, WorldGenError> {
        let path = format!("{species}.strands");
        if self.length.0 == 0 || self.length.0 > self.length.1 {
            return Err(file.invalid(format!(
                "{path}.length must be positive and ordered"
            )));
        }
        let block = file.block(&self.block, &format!("{path}.block"))?;
        let def = file.registry.def(block).expect("registered strand");
        if !matches!(def.support, Some(BlockSupport::Above))
            || !file.registry.is_attached(
                block,
                BlockId::AIR.into(),
                Some(leaves),
            )
        {
            return Err(file.invalid(format!(
                "{path}.block must hang from the configured leaves"
            )));
        }
        Ok(Strands {
            block,
            chance: self.chance,
            length: self.length,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    /// Reject invalid draw ranges and identify bad materials before generating columns.
    #[test]
    fn tree_rule_errors_identify_nested_fields() {
        let registry = crate::tests::Bundled::pack().blocks.clone();
        let dir = std::env::temp_dir()
            .join(format!("voxelith-tree-rules-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let file = ConfigFile {
            file: dir.join("trees.json"),
            registry: &registry,
        };
        let good = json!({
            "spacing":7, "ground":["base:podzol"],
            "species":[{
                "code":"test", "log":"base:log-jungle", "branch":"base:branch-jungle",
                "leaves":"base:leaves-jungle", "weight":1, "min_temp":20, "min_rain":0.6,
                "growth":{
                    "height":[14,22], "tip":2,
                    "limbs":{"from":0.5,"every":2,"count":[1,2],"pitch":[10,40],
                             "length":[4,5,3],"wood":0.8},
                    "pads":{"radius":[2,3],"flat":0.6,"bare":0.5,"every":2}
                },
                "strands":{"block":"base:vine","chance":0.3,"length":[2,6]}
            }]
        });
        fs::write(&file.file, good.to_string()).unwrap();
        file.trees().unwrap();
        for (field, value, expected) in [
            ("max_rain", json!(0.5), "max_rain"),
            ("max_rain", json!(1.1), "max_rain"),
            ("base_chance", json!(-0.1), "base_chance"),
            ("base_chance", json!(1.1), "base_chance"),
            ("ground", json!(["base:mud", "base:missing"]), "ground[1]"),
            ("branch", json!("base:missing"), "branch"),
            ("leaves", json!("base:missing"), "leaves"),
            ("growth.height", json!([3, 2]), "growth.height"),
            ("growth.height", json!([0, 2]), "growth.height"),
            ("growth.lean", json!(2), "growth.lean"),
            ("growth.tip", json!(-1), "growth.tip"),
            ("growth.stilts", json!({"count":[2,1],"height":3}), "stilts"),
            ("growth.limbs.from", json!(1.5), "growth.limbs.from"),
            // A whorl without a distance to the next one would never end, and neither
            // would one so small that the height stays the same after rounding.
            ("growth.limbs.every", json!(0), "growth.limbs.every"),
            ("growth.limbs.every", json!(1e-8), "growth.limbs.every"),
            ("growth.height", json!([9, 97]), "growth.height"),
            ("growth.flare", json!(15), "growth.flare"),
            ("growth.tip", json!(24.1), "growth.tip"),
            ("growth.limbs.count", json!([1, 17]), "growth.limbs.count"),
            ("growth.limbs.pitch", json!([10, 181]), "growth.limbs.pitch"),
            ("growth.limbs.bend", json!(-181), "limbs.bend"),
            ("growth.pads.radius", json!([2, 24.1]), "growth.pads.radius"),
            ("growth.pads.flat", json!(4.1), "growth.pads.flat"),
            ("growth.pads.flat", json!(1e30), "growth.pads.flat"),
            (
                "growth.stilts",
                json!({"count":[1,17],"height":3}),
                "stilts",
            ),
            // Roots would leave a trunk that ends below them.
            (
                "growth.stilts",
                json!({"count":[1,2],"height":15}),
                "stilts",
            ),
            // Each of these values is fine for a smaller tree.
            (
                "growth",
                json!({
                    "height":[96,96],
                    "limbs":{"from":0,"every":0.25,"count":[16,16],
                             "pitch":[0,0],"length":[8,8,8],"wood":1},
                    "pads":{"radius":[4,4],"flat":1,"bare":0,"every":0.5}
                }),
                "too large a tree",
            ),
            (
                "growth",
                json!({
                    "height":[96,96], "lean":1,
                    "limbs":{"from":1,"every":2,"count":[1,1],
                             "pitch":[0,0],"length":[24,24,24],"wood":1},
                    "pads":{"radius":[1,1],"flat":1,"bare":0,"every":2}
                }),
                "too large a tree",
            ),
            ("growth.limbs.count", json!([0, 1]), "growth.limbs.count"),
            (
                "growth.limbs.length",
                json!([4, 99, 3]),
                "growth.limbs.length",
            ),
            ("growth.limbs.wood", json!(-0.5), "growth.limbs.wood"),
            ("growth.pads.radius", json!([3, 2]), "growth.pads.radius"),
            ("growth.pads.flat", json!(0), "growth.pads.flat"),
            ("growth.pads.bare", json!(1.1), "growth.pads.bare"),
            ("growth.pads.every", json!(0), "growth.pads.every"),
            ("strands.block", json!("base:missing"), "strands.block"),
            // Only plants that hang from above can form a strand.
            ("strands.block", json!("base:mud"), "strands.block"),
            ("strands.chance", json!(1.1), "strands.chance"),
            ("strands.length", json!([2, 1]), "strands.length"),
        ] {
            let mut invalid = good.clone();
            // Indexing also inserts optional fields, which the valid species lacks.
            let slot = &mut invalid["species"][0];
            *field.split('.').fold(slot, |slot, key| &mut slot[key]) = value;
            fs::write(&file.file, invalid.to_string()).unwrap();
            let message = file.trees().unwrap_err().to_string();
            assert!(
                message.contains("species[0]") && message.contains(expected),
                "{message}"
            );
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
