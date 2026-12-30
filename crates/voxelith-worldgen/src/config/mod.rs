//! Strict pack schemas and resolution of block names to runtime IDs.
mod aquatic;
mod beds;
mod caves;
// Ruins and houses are drawings with different things in them.
mod drawing;
mod landforms;
mod layers;
mod ores;
mod ruins;
mod settlements;
mod spawn;
mod strata;
mod trees;
mod vegetation;

use std::fs;
use std::path::{Path, PathBuf};

// The beds of lakes and the plants of all waters share the limits of their depth.
pub(crate) use aquatic::{Aquatic, Depth};
pub(crate) use beds::{Bed, BedPatch, Reef, Rocks, SeaBed};
pub(crate) use caves::{Caves, Dripstone};
pub(crate) use landforms::{ClimateRange, Landform};
use layers::Grounds;
pub(crate) use layers::{
    BlockLayers, Deposit, LayerBlock, LayerGate, MineralOutcrop, Shells,
};
pub use ores::OreId;
pub(crate) use ores::{Formation, Host, LodePlace, LodeShape, Ore, Ores};
pub(crate) use ruins::{Part, Plan, Ruins};
use serde::{
    Deserialize, Deserializer,
    de::{DeserializeOwned, Error},
};
pub(crate) use settlements::{House, Lot, Settlement, Settlements};
pub(crate) use spawn::SpawnRules;
pub(crate) use strata::{GenDirection, RockGroup, RockStrata, Stratum};
use thiserror::Error;
// A species now controls its entire form, including roots and hanging blocks.
pub(crate) use trees::{Growth, TreeSpecies, Trees};
use typed_builder::TypedBuilder;
// The final pass seeds each community with its own flower fields.
pub(crate) use vegetation::{
    Community, Curve, Flower, Plant, Vegetation, Weight,
};
use voxelith_core::{BlockId, BlockRegistry, WORLD_HEIGHT};

use crate::seed::{PatchSize, WorldSeed};

#[derive(Debug, Error)]
pub enum WorldGenError {
    #[error("{}: {source}", file.display())]
    Io {
        file: PathBuf,
        source: std::io::Error,
    },
    #[error("{} at {path}: {source}", file.display())]
    Json {
        file: PathBuf,
        path: String,
        source: serde_json::Error,
    },
    // Preserve the original code separately from its nested field for callers.
    #[error("{} at {path}: unknown block {code}", file.display())]
    UnknownBlock {
        file: PathBuf,
        path: String,
        code: String,
    },
    #[error("{}: {reason}", file.display())]
    Invalid { file: PathBuf, reason: String },
    #[error("multiple packs provide worldgen: {0:?}")]
    MultiplePacks(Vec<String>),
    #[error("no pack provides worldgen under {}", .0.display())]
    Missing(PathBuf),
}

#[derive(Debug, Clone, TypedBuilder)]
#[builder(builder_method(vis = "pub(crate)"), builder_type(vis = "pub(crate)"))]
pub struct WorldGenConfig {
    pub(crate) land_cover: f32,
    pub(crate) landforms: Vec<Landform>,
    pub(crate) strata: RockStrata,
    pub(crate) layers: BlockLayers,
    pub(crate) deposits: Vec<Deposit>,
    pub(crate) lakebed: Bed,
    pub(crate) seabed: SeaBed,
    pub(crate) spawn: SpawnRules,
    pub(crate) trees: Trees,
    // Packs without ores or old buildings do without their files.
    #[builder(default)]
    pub(crate) ores: Option<Ores>,
    #[builder(default)]
    pub(crate) ruins: Option<Ruins>,
    #[builder(default)]
    pub(crate) settlements: Option<Settlements>,
    #[builder(default)]
    pub(crate) caves: Option<Caves>,
    // The final placement pass uses the same resolved IDs as trees and scatter.
    pub(crate) vegetation: Vegetation,
}

impl WorldGenConfig {
    /// The only files that anybody reads.
    const FILES: [&str; 9] = [
        "blocklayers.json",
        "caves.json",
        "landforms.json",
        "ores.json",
        "rockstrata.json",
        "ruins.json",
        "settlements.json",
        "trees.json",
        "vegetation.json",
    ];

    /// Expose the log, the branch and the leaves of every species for map previews.
    pub fn tree_blocks(&self) -> impl Iterator<Item = [BlockId; 3]> + '_ {
        self.trees
            .species
            .iter()
            .map(|tree| [tree.log, tree.branch, tree.leaves])
    }

    /// Require exactly one direct child pack to supply all world generation files.
    pub fn load(
        content_root: &Path,
        registry: &BlockRegistry,
    ) -> Result<Self, WorldGenError> {
        let io = |source| WorldGenError::Io {
            file: content_root.to_owned(),
            source,
        };
        let mut providers = Vec::new();
        for entry in fs::read_dir(content_root).map_err(io)? {
            let pack = entry.map_err(io)?;
            if pack.path().join("worldgen").is_dir() {
                providers.push(pack.file_name());
            }
        }
        let root = match providers.as_slice() {
            [] => return Err(WorldGenError::Missing(content_root.to_owned())),
            [pack] => content_root.join(pack).join("worldgen"),
            _ => {
                // Directory iteration order differs across filesystems.
                providers.sort_unstable();
                let names = providers
                    .iter()
                    .map(|name| name.to_string_lossy().into_owned())
                    .collect();
                return Err(WorldGenError::MultiplePacks(names));
            },
        };
        Self::check_files(&root)?;
        let file = |name: &str| ConfigFile {
            file: root.join(name),
            registry,
        };
        let (cover, forms) = file("landforms.json").landforms()?;
        // Packs without a default tree whitelist retain their own grass soils.
        let Grounds {
            layers,
            deposits,
            lakebed,
            seabed,
            spawn,
        } = file("blocklayers.json").layers(&forms)?;
        let mut trees = file("trees.json").trees()?;
        if trees.ground.is_empty() {
            trees.ground = layers.grass.values().copied().collect();
        }
        Ok(Self::builder()
            .land_cover(cover)
            .strata(file("rockstrata.json").strata()?)
            // Resolve gate codes against the same order used by density blending.
            .layers(layers)
            .deposits(deposits)
            .lakebed(lakebed)
            .seabed(seabed)
            .spawn(spawn)
            .landforms(forms)
            .trees(trees)
            .ores(file("ores.json").optional(ConfigFile::ores)?)
            .ruins(file("ruins.json").optional(ConfigFile::ruins)?)
            .settlements(
                file("settlements.json").optional(ConfigFile::settlements)?,
            )
            .caves(file("caves.json").optional(ConfigFile::caves)?)
            .vegetation(file("vegetation.json").vegetation()?)
            .build())
    }

    /// Refuse whatever nobody would ever read, such as a file with a misspelled name.
    fn check_files(root: &Path) -> Result<(), WorldGenError> {
        let io = |source| WorldGenError::Io {
            file: root.to_owned(),
            source,
        };
        for entry in fs::read_dir(root).map_err(io)? {
            let name = entry.map_err(io)?.file_name();
            let name = name.to_string_lossy();
            // Editors and version control keep their own things there.
            if !name.starts_with('.') && !Self::FILES.contains(&&*name) {
                return Err(WorldGenError::Invalid {
                    file: root.join(&*name),
                    reason: format!("expected one of {:?}", Self::FILES),
                });
            }
        }
        Ok(())
    }
}

/// Preserve the same source path across parsing, validation and registry lookups.
struct ConfigFile<'a> {
    file: PathBuf,
    registry: &'a BlockRegistry,
}

impl ConfigFile<'_> {
    /// The longest side of a square in any grid of a pack, in blocks. The corners of longer
    /// ones could lie beyond all numbers, and a small chance makes things rare as well.
    const SPACING: i32 = WORLD_HEIGHT * 32;

    /// Read a file that a pack may do without.
    fn optional<T>(
        self,
        read: impl FnOnce(&Self) -> Result<T, WorldGenError>,
    ) -> Result<Option<T>, WorldGenError> {
        self.file.exists().then(|| read(&self)).transpose()
    }

    /// Attach the nested key path to errors and reject trailing documents.
    fn read<T: DeserializeOwned>(&self) -> Result<T, WorldGenError> {
        let bytes =
            fs::read(&self.file).map_err(|source| WorldGenError::Io {
                file: self.file.clone(),
                source,
            })?;
        let mut json = serde_json::Deserializer::from_slice(&bytes);
        let value =
            serde_path_to_error::deserialize(&mut json).map_err(|e| {
                WorldGenError::Json {
                    file: self.file.clone(),
                    path: e.path().to_string(),
                    source: e.into_inner(),
                }
            })?;
        json.end().map_err(|source| WorldGenError::Json {
            file: self.file.clone(),
            path: ".".into(),
            source,
        })?;
        Ok(value)
    }

    /// Resolve all pack references through one lookup and retain their field paths.
    fn block(&self, code: &str, path: &str) -> Result<BlockId, WorldGenError> {
        self.registry
            .id(code)
            .ok_or_else(|| WorldGenError::UnknownBlock {
                file: self.file.clone(),
                path: path.to_owned(),
                code: code.to_owned(),
            })
    }

    /// Resolve a list of blocks and name the entry that is wrong.
    fn blocks(
        &self,
        codes: &[String],
        path: &str,
    ) -> Result<Box<[BlockId]>, WorldGenError> {
        codes
            .iter()
            .enumerate()
            .map(|(i, code)| self.block(code, &format!("{path}[{i}]")))
            .collect()
    }

    /// Check that each entry of a list still has noise channels of its own.
    fn fits(&self, path: &str, entries: usize) -> Result<(), WorldGenError> {
        self.within(path, entries, WorldSeed::LIST as usize)
    }

    /// Refuse a list with more entries than there is any use for.
    fn within(
        &self,
        path: &str,
        entries: usize,
        most: usize,
    ) -> Result<(), WorldGenError> {
        if entries > most {
            return Err(self.invalid(format!(
                "{path} has {entries} entries, expected at most {most}"
            )));
        }
        Ok(())
    }

    /// Check the side of the squares in a grid, which have to be at least this wide.
    fn spacing(
        &self,
        path: &str,
        spacing: i32,
        least: i32,
    ) -> Result<(), WorldGenError> {
        if (least..=Self::SPACING).contains(&spacing) {
            return Ok(());
        }
        Err(self.invalid(format!(
            "{path} must be at least {least} and at most {}",
            Self::SPACING
        )))
    }

    /// Require a name that none of the earlier entries of the same list has.
    fn unique<'n>(
        &self,
        path: &str,
        code: &str,
        mut earlier: impl Iterator<Item = &'n str>,
    ) -> Result<(), WorldGenError> {
        if code.trim().is_empty() || earlier.any(|it| it == code) {
            return Err(self
                .invalid(format!("{path}.code must be unique and not empty")));
        }
        Ok(())
    }

    /// Check the size and the cover of the patches of one rule.
    fn patch(
        &self,
        path: &str,
        size: (f64, f64),
    ) -> Result<PatchSize, WorldGenError> {
        PatchSize::try_from(size)
            .map_err(|reason| self.invalid(format!("{path}.{reason}")))
    }

    /// Read a chance or a share of the whole while Serde still knows its path.
    fn share<'de, D: Deserializer<'de>, T>(de: D) -> Result<T, D::Error>
    where
        T: Deserialize<'de> + Copy + Into<f64>,
    {
        let share = T::deserialize(de)?;
        if (0.0..=1.0).contains(&share.into()) {
            Ok(share)
        } else {
            Err(D::Error::custom("expected a share in 0..=1"))
        }
    }

    /// Attach this file to an invariant violation detected after deserialization.
    fn invalid(&self, reason: impl Into<String>) -> WorldGenError {
        WorldGenError::Invalid {
            file: self.file.clone(),
            reason: reason.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use voxelith_core::{Content, Face};

    impl Community {
        /// Walk every palette when checking resolved references in fixtures.
        pub(crate) fn entries(&self) -> impl Iterator<Item = &Plant> {
            let understory = self.understory.iter().flat_map(|f| &f.blocks);
            let plants = self.plants.iter().map(|(plant, _)| plant);
            plants
                .chain(understory.map(|(plant, _)| plant))
                .chain(self.flowers.iter().map(|flower| &flower.plant))
        }
    }

    // Keep schema assertions private so production callers cannot bypass validation.
    struct Fixture {
        root: PathBuf,
        registry: BlockRegistry,
    }

    impl Fixture {
        /// Load each fixture's own pack metadata, blocks and textures.
        fn open(name: &str) -> Self {
            let root = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/config/fixtures")
                .join(name);
            // Validate fixture packs before testing worldgen references.
            let registry =
                Content::load(&root).expect("load fixture blocks").blocks;
            Self { root, registry }
        }
    }
    /// Resolve every kind of reference without depending on the shipped block pack.
    #[test]
    fn loads_valid_worldgen() {
        let fixture = Fixture::open("valid");
        // The fixture still uses lakeland for its two wetland layer gates.
        assert_eq!(
            fixture.check_references(5, 7, 9, 3),
            (fixture.registry.len() - 1, [0, 0, 0])
        );
    }

    /// Check shipped worldgen references independently of unrelated building blocks.
    #[test]
    fn loads_base_worldgen() {
        let root = PathBuf::from(BlockRegistry::BUNDLED_CONTENT);
        let registry = crate::tests::Bundled::pack().blocks.clone();
        // Count the cactus and all plants on land and in water, with their uppers.
        assert_eq!(
            Fixture { root, registry }.check_references(7, 8, 9, 10),
            (315, [64, 7, 3])
        );
    }

    impl Fixture {
        /// Share the exhaustive ID walk between the fixture and the real pack.
        fn check_references(
            &self,
            bed_count: usize,
            landform_count: usize,
            layer_count: usize,
            species_count: usize,
        ) -> (usize, [usize; 3]) {
            let reg = &self.registry;
            let config = WorldGenConfig::load(&self.root, reg)
                .expect("valid worldgen pack");
            assert_eq!(config.landforms.len(), landform_count);
            assert_eq!(config.strata.beds.len(), bed_count);
            assert_eq!(config.trees.species.len(), species_count);
            assert!((config.land_cover - 0.6).abs() < f32::EPSILON);
            let layers = config.layers;
            assert_eq!(layers.layers.len(), layer_count);
            let mut ids = HashSet::from([
                config.strata.base_rock,
                layers.beach,
                config.lakebed.block,
                config.seabed.block,
                layers.ice,
                layers.lake_ice,
                layers.fresh_water,
                layers.salt_water,
            ]);
            ids.extend(config.lakebed.patches.iter().map(|p| p.block));
            ids.extend(config.deposits.iter().flat_map(|d| [d.top, d.block]));
            let rocks = config.seabed.rocks.into_iter();
            ids.extend(rocks.flat_map(|rocks| [rocks.block, rocks.rim]));
            if let Some(Reef { rim, rock, .. }) = config.seabed.reef {
                ids.extend([rim, rock.block]);
                ids.extend(rock.patches.iter().map(|patch| patch.block));
            }
            // A pack may use a distinct material only on shallow ocean floors.
            ids.extend(layers.shallows.map(|rule| rule.block));
            ids.extend(layers.outcrops.iter().map(|rule| rule.block));
            if let Some(scatter) = layers.scatter {
                ids.extend([scatter.stones, scatter.sticks]);
                ids.extend(scatter.ground);
                let shells = scatter.shells.into_iter();
                ids.extend(
                    shells
                        .flat_map(|rule| [rule.blocks, rule.ground])
                        .flatten(),
                );
            }
            // Include the optional plant palette in the reference walk.
            if let Some(forage) = layers.forage {
                ids.insert(forage.bolete);
                ids.extend(forage.berries.iter().map(|berry| berry.green));
                ids.extend(forage.ground);
            }
            if let Some(camp) = config.spawn.camp {
                ids.extend(camp.clay.into_iter().chain(camp.reeds));
            }
            // Count seasonal blocks alongside the permanent surface palette.
            ids.extend(layers.snow_layers);
            ids.extend(config.strata.beds.iter().map(|s| s.block));
            for layer in layers.layers {
                match layer.block {
                    LayerBlock::Single(id) => {
                        ids.insert(id);
                    },
                    LayerBlock::ByFertility(choices) => {
                        assert!(
                            choices
                                .array_windows()
                                .all(|[(a, _), (b, _)]| a > b)
                        );
                        ids.extend(choices.into_iter().map(|(_, id)| id));
                    },
                }
            }
            // Ores name the blocks of every grade in every rock.
            for ore in config.ores.iter().flat_map(|ores| &ores.kinds) {
                ids.extend(ore.stones);
                for host in &ore.hosts {
                    ids.insert(host.rock);
                    ids.extend(host.blocks.iter().flatten());
                }
            }
            if let Some(caves) = &config.caves {
                ids.extend(caves.crust.iter().map(|crust| crust.block));
                if let Some(it) = &caves.dripstone {
                    ids.extend(it.rocks.iter().map(|(rock, _)| rock));
                    ids.extend(it.stalactite.iter().chain(&it.stalagmite));
                }
            }
            for (soil, grass) in layers.grass {
                ids.extend([soil, grass]);
            }
            // Hanging plants and restricted beds may be exclusive to trees.
            ids.extend(config.trees.ground);
            for tree in config.trees.species {
                ids.extend([tree.log, tree.branch, tree.leaves]);
                ids.extend(tree.ground);
                ids.extend(tree.strands.map(|strands| strands.block));
            }
            // Walk the resolved palettes, including implicit upper halves that
            // are absent from vegetation.json and per-entry short forms.
            // The same plant may occur in several communities and in the water.
            let mut roots = HashSet::new();
            let mut uppers = HashSet::new();
            let mut fallbacks = HashSet::new();
            let Vegetation {
                communities,
                aquatic,
                ..
            } = &config.vegetation;
            ids.extend(communities.iter().flat_map(|c| &c.ground));
            ids.extend(aquatic.iter().map(|(fluid, _)| fluid));
            // Check every placement, including any configured single-cell fallback.
            let water = aquatic.iter().flat_map(|(_, list)| list);
            for plant in communities
                .iter()
                .flat_map(Community::entries)
                .chain(water.map(|entry| &entry.plant))
            {
                assert_eq!(
                    reg.def(plant.block).unwrap().half(Face::Up),
                    plant.upper
                );
                roots.insert(plant.block);
                uppers.extend(plant.upper);
                fallbacks.extend(plant.fallback);
            }
            ids.extend(roots.iter().chain(&uppers).chain(&fallbacks));
            assert!(
                ids.iter()
                    .all(|&id| id != BlockId::AIR && reg.def(id).is_some())
            );
            (ids.len(), [roots.len(), uppers.len(), fallbacks.len()])
        }
    }

    /// Omitted climate fields leave the full domain available and tiers are sorted on load.
    #[test]
    fn defaults_and_fertility_order() {
        let fixture = Fixture::open("defaults");
        let config =
            WorldGenConfig::load(&fixture.root, &fixture.registry).unwrap();
        assert!((config.land_cover - 0.6).abs() < f32::EPSILON);
        let climate = config.landforms[0].climate;
        assert!(
            climate.min_temp.is_infinite()
                && climate.min_temp.is_sign_negative()
        );
        assert!(
            climate.max_temp.is_infinite()
                && climate.max_temp.is_sign_positive()
        );
        assert!(climate.min_rain.abs() < f32::EPSILON);
        assert!((climate.max_rain - 1.0).abs() < f32::EPSILON);
        let layer = &config.layers.layers[0];
        // Old packs do not restrict forest or landforms, or override the seabed.
        assert!(
            layer.gate.min_forest.is_infinite()
                && layer.gate.min_forest.is_sign_negative()
        );
        assert!(layer.gate.landforms.is_empty());
        assert!(config.layers.shallows.is_none());
        assert_eq!((layer.gate.min_y, layer.gate.max_y), (i32::MIN, i32::MAX));
        let LayerBlock::ByFertility(choices) = &layer.block else {
            panic!("expected fertility tiers");
        };
        assert_eq!(choices.len(), 3);
        assert!(choices.array_windows().all(|[(a, _), (b, _)]| a > b));
    }
}
