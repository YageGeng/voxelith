//! How many caves there are, how they begin and end, and what grows in them.
use std::{collections::BTreeMap, ops::RangeInclusive};

use serde::Deserialize;
use typed_builder::TypedBuilder;
use voxelith_core::BlockId;

use super::{ConfigFile, WorldGenError};

/// Everything about the caves of a world.
#[derive(Debug, Clone, TypedBuilder)]
pub(crate) struct Caves {
    /// Each square of so many columns has room for one system.
    pub spacing: i32,
    /// How many of the squares have one, if the land allows it.
    pub chance: f32,
    /// The share of systems that begin with a fall instead of a slope.
    pub shafts: f32,
    pub halls: RangeInclusive<u8>,
    /// No cave lies deeper below the ground than this.
    pub depth: i32,
    /// The share of systems with ground water.
    pub water: f32,
    /// The share of systems with a slope that some hunter lives in, if its climate suits any.
    pub dens: f32,
    #[builder(default)]
    pub dripstone: Option<Dripstone>,
    #[builder(default)]
    pub crust: Option<Crust>,
}

/// What hangs from the ceilings and stands on the floors.
#[derive(Debug, Clone)]
pub(crate) struct Dripstone {
    /// How much of the ceiling has some, for each rock that has any at all.
    pub rocks: Box<[(BlockId, f32)]>,
    /// Both from the thick end at the rock to the tip.
    pub stalactite: [BlockId; 3],
    pub stalagmite: [BlockId; 3],
}

impl Dripstone {
    /// Tell how much dripstone there is below or on top of a rock.
    pub(crate) fn share(&self, rock: BlockId) -> f32 {
        let mut rocks = self.rocks.iter();
        rocks
            .find(|(id, _)| *id == rock)
            .map_or(0., |&(_, share)| share)
    }
}

/// A thin layer on dry floors.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Crust {
    pub block: BlockId,
    /// How much of the ground at the foot of a wall it covers.
    pub chance: f32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CavesFile {
    spacing: i32,
    #[serde(deserialize_with = "ConfigFile::share")]
    chance: f32,
    #[serde(deserialize_with = "ConfigFile::share")]
    shafts: f32,
    halls: [u8; 2],
    depth: i32,
    #[serde(deserialize_with = "ConfigFile::share")]
    water: f32,
    #[serde(deserialize_with = "ConfigFile::share")]
    dens: f32,
    dripstone: Option<DripstoneRule>,
    crust: Option<CrustRule>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DripstoneRule {
    rocks: BTreeMap<String, f32>,
    stalactite: [String; 3],
    stalagmite: [String; 3],
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CrustRule {
    block: String,
    #[serde(deserialize_with = "ConfigFile::share")]
    chance: f32,
}

impl Caves {
    /// A smaller square has no room for the longest passages, and a larger one would keep
    /// more land in memory than the caches hold.
    const SPACING: RangeInclusive<i32> = 8..=32;
    /// A system has to get below the roots before it opens into a hall.
    const DEPTH: RangeInclusive<i32> = 32..=128;
    const HALLS: u8 = 8;
}

impl ConfigFile<'_> {
    /// Check the numbers and resolve the blocks. A pack without the file has no caves.
    pub(super) fn caves(&self) -> Result<Option<Caves>, WorldGenError> {
        if !self.file.exists() {
            return Ok(None);
        }
        let data: CavesFile = self.read()?;
        for (name, value, range) in [
            ("spacing", data.spacing, Caves::SPACING),
            ("depth", data.depth, Caves::DEPTH),
        ] {
            if !range.contains(&value) {
                return Err(
                    self.invalid(format!("{name} must be in {range:?}"))
                );
            }
        }
        let [least, most] = data.halls;
        if least < 1 || least > most || most > Caves::HALLS {
            return Err(self.invalid(format!(
                "halls must be a range within 1 to {}",
                Caves::HALLS
            )));
        }
        let dripstone = data.dripstone.map(|rule| self.dripstone(&rule));
        let crust = data.crust.map(|rule| self.crust(&rule));
        Ok(Some(
            Caves::builder()
                .spacing(data.spacing)
                .chance(data.chance)
                .shafts(data.shafts)
                .halls(least..=most)
                .depth(data.depth)
                .water(data.water)
                .dens(data.dens)
                .dripstone(dripstone.transpose()?)
                .crust(crust.transpose()?)
                .build(),
        ))
    }

    /// Resolve dripstone, all of which has to hold wherever the generator puts it.
    fn dripstone(
        &self,
        rule: &DripstoneRule,
    ) -> Result<Dripstone, WorldGenError> {
        let rocks = rule
            .rocks
            .iter()
            .map(|(code, &share)| {
                let path = format!("dripstone.rocks[{code}]");
                if !(0.0..=1.0).contains(&share) {
                    return Err(self.invalid(format!(
                        "{path}: expected a share in 0..=1"
                    )));
                }
                Ok((self.cube(code, &path)?, share))
            })
            .collect::<Result<Box<[_]>, _>>()?;
        let pieces = |codes: &[String; 3], path: &str| {
            let ids = self.blocks(codes, path)?;
            Ok::<_, WorldGenError>(
                <[BlockId; 3]>::try_from(&*ids).expect("three codes"),
            )
        };
        let stalactite = pieces(&rule.stalactite, "dripstone.stalactite")?;
        let stalagmite = pieces(&rule.stalagmite, "dripstone.stalagmite")?;
        for (i, (hanging, standing)) in
            (0..).zip(stalactite.into_iter().zip(stalagmite))
        {
            // Short ones begin with a thinner piece, and long ones repeat the first.
            let mut carriers: Vec<_> = rocks.iter().map(|it| it.0).collect();
            carriers.extend(stalactite.iter().take(i.max(1)));
            if !carriers.iter().all(|&it| {
                self.registry.is_attached(
                    hanging,
                    BlockId::AIR.into(),
                    Some(it),
                )
            }) {
                return Err(self.invalid(format!(
                    "dripstone.stalactite[{i}] must hang from the rocks and thicker pieces"
                )));
            }
            carriers.truncate(rocks.len());
            carriers.extend(stalagmite.iter().take(i.max(1)));
            if !carriers
                .iter()
                .all(|&it| self.registry.is_attached(standing, it.into(), None))
            {
                return Err(self.invalid(format!(
                    "dripstone.stalagmite[{i}] must stand on the rocks and thicker pieces"
                )));
            }
        }
        Ok(Dripstone {
            rocks,
            stalactite,
            stalagmite,
        })
    }

    /// Resolve the crust, which lies on any rock.
    fn crust(&self, rule: &CrustRule) -> Result<Crust, WorldGenError> {
        let block = self.block(&rule.block, "crust.block")?;
        let def = self.registry.def(block).expect("resolved block");
        // It must not depend on what it lies on, nor get in the way of anybody.
        let lies = def.support.is_some() && !def.solid && !def.fluid;
        let anywhere =
            self.registry.iter().filter(|(_, def)| def.supports()).all(
                |(id, _)| self.registry.is_attached(block, id.into(), None),
            );
        if !lies || !anywhere {
            return Err(self.invalid(format!(
                "crust.block: {} cannot lie on a floor",
                rule.block
            )));
        }
        Ok(Crust {
            block,
            chance: rule.chance,
        })
    }
}
