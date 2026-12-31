//! What ores there are, which rocks hold them, and how their lodes come about.
use std::collections::{BTreeMap, HashSet};

use glam::{IVec3, Vec2, Vec3Swizzles};
use serde::Deserialize;
use typed_builder::TypedBuilder;
use voxelith_core::{BlockId, OreSign, Reading};

use super::{ConfigFile, WorldGenError};
use crate::seed::PatchSize;

/// One of the ores of a pack, by its place in the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct OreId(pub(crate) u16);

/// How much metal one block of an ore holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Grade {
    Poor,
    Medium,
    Rich,
    Bountiful,
}

impl Grade {
    /// All grades from the worst to the best, with their names in the codes of blocks.
    const ALL: [(Self, &str); 4] = [
        (Self::Poor, "poor"),
        (Self::Medium, "medium"),
        (Self::Rich, "rich"),
        (Self::Bountiful, "bountiful"),
    ];
}

/// A rock that can hold an ore.
#[derive(Debug, Clone)]
pub(crate) struct Host {
    pub rock: BlockId,
    /// The block of each grade up to the best one that this rock has, without and with
    /// crystals. An ore without grades has a single entry.
    pub blocks: Box<[[BlockId; 2]]>,
}

/// Where a lode lies. The ranges count blocks downwards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LodePlace {
    /// In the topmost rock, however the land rises and falls.
    Outcrop,
    /// So deep below the ground.
    Shallow([i32; 2]),
    /// So deep below the sea level.
    SeaLevel([i32; 2]),
    /// Anywhere between the ground and the floor of the world, but only so deep below the
    /// ground.
    Any([i32; 2]),
}

/// The form of a lode, whose size lies between the two numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LodeShape {
    /// A lens that gets thinner towards its rim, with its radius.
    Disc([i32; 2]),
    /// A wall one block wide, with its length.
    Vein([i32; 2]),
}

impl LodeShape {
    /// No lode reaches beyond the columns next to the one with its middle.
    const WIDEST: i32 = 16;

    /// List all sizes that a lode of this form can have.
    fn sizes(self) -> std::ops::RangeInclusive<i32> {
        let (Self::Disc([least, most]) | Self::Vein([least, most])) = self;
        least..=most
    }

    /// Find how far a lode of this form can reach from its middle.
    pub(crate) fn reach(self) -> i32 {
        match self {
            Self::Disc([_, most]) => most,
            Self::Vein([_, most]) => most / 2,
        }
    }

    /// List the cells of a lode with this radius or length, which still points to the east.
    pub(crate) fn form(self, size: i32, height: i32) -> Vec<IVec3> {
        let layers = -(height / 2)..height - height / 2;
        match self {
            Self::Disc(_) => {
                let radius = size;
                let rim = Vec2::new(radius as f32 + 0.5, height as f32 / 2.);
                let middle = (height - 1) as f32 / 2. - (height / 2) as f32;
                let inside = |p: &IVec3| {
                    let flat = p.xz().as_vec2().length();
                    let rise = p.y as f32 - middle;
                    (Vec2::new(flat, rise) / rim).length_squared() < 1.
                };
                let cells = layers.flat_map(|y| {
                    (-radius..=radius).flat_map(move |z| {
                        let row = -radius..=radius;
                        row.map(move |x| IVec3::new(x, y, z))
                    })
                });
                cells.filter(inside).collect()
            },
            Self::Vein(_) => {
                let steps = -(size / 2)..size - size / 2;
                steps
                    .flat_map(|x| {
                        layers.clone().map(move |y| IVec3::new(x, y, 0))
                    })
                    .collect()
            },
        }
    }

    /// Count the cells above each other in every column of such a form, always in the same
    /// order from west to east.
    fn columns(self, size: i32, height: i32) -> Vec<i32> {
        let width = (2 * size + 1).cast_unsigned() as usize;
        let mut counts = vec![0; width * width];
        for cell in self.form(size, height) {
            let [x, z] = (cell.xz() + size).as_usizevec2().to_array();
            if let Some(count) = counts.get_mut(x * width + z) {
                *count += 1;
            }
        }
        counts
    }
}

/// One of the ways in which an ore forms lodes of its own.
#[derive(Debug, Clone, TypedBuilder)]
pub(crate) struct Formation {
    pub place: LodePlace,
    pub shape: LodeShape,
    pub height: [i32; 2],
    /// How much of the shape consists of ore.
    pub fill: f32,
    /// Each square of this width has one place where a lode may lie.
    pub spacing: i32,
    /// How many of these places have one, where the ore is densest.
    pub chance: f32,
}

impl Formation {
    /// Tell how likely a column of blocks meets one of these lodes where the ore is densest
    /// and all rock can hold it. The lodes in the topmost rock do not follow the density.
    pub(crate) fn strike(&self) -> f64 {
        if self.place == LodePlace::Outcrop {
            return 0.;
        }
        let sizes = self.shape.sizes();
        let forms = sizes.flat_map(|size| {
            let [least, most] = self.height;
            (least..=most).map(move |height| self.shape.columns(size, height))
        });
        // Every size and every height is as likely as any other one.
        let (mut covered, mut count) = (0., 0.);
        let gap = 1. - f64::from(self.fill);
        for columns in forms {
            // The order of a sum changes its last digits, and every start of a world has to
            // read the same.
            let hits = columns.into_iter().filter(|&cells| cells > 0);
            covered += hits.map(|cells| 1. - gap.powi(cells)).sum::<f64>();
            count += 1.;
        }
        let square = f64::from(self.spacing).powi(2);
        f64::from(self.chance) * covered / count / square
    }
}

/// How an ore gets into the lodes of another one.
#[derive(Debug, Clone, TypedBuilder)]
pub(crate) struct Inclusion {
    /// The other ore.
    pub parent: OreId,
    /// How deep below the ground the middle of the other lode lies.
    pub depth: [i32; 2],
    /// How many of these lodes hold this ore, where it is densest.
    pub chance: f32,
    pub fill: f32,
}

/// One ore, with the size of its fields or with the fields themselves.
#[derive(Debug, Clone, TypedBuilder)]
pub(crate) struct Ore<F = PatchSize> {
    pub code: String,
    pub hosts: Box<[Host]>,
    /// How often each grade occurs, from the worst to the best.
    pub grades: Box<[f32]>,
    /// How much better the grades get towards the deepest place, from zero to one.
    pub deepening: f32,
    pub field: F,
    /// What lies on the ground above a lode.
    #[builder(default)]
    pub stones: Option<BlockId>,
    /// What the rock right below a lode becomes.
    #[builder(default)]
    pub floor: Option<BlockId>,
    pub formations: Box<[Formation]>,
    #[builder(default)]
    pub inclusion: Option<Inclusion>,
    /// How likely one column of blocks meets a lode of its own where the ore is densest,
    /// or zero if nobody can prospect for it.
    pub strike: f64,
}

/// All ores of a pack, in the order in which they take their place.
#[derive(Debug, Clone)]
pub(crate) struct Ores<F = PatchSize> {
    /// The share of blocks with crystals.
    pub crystals: f32,
    pub kinds: Box<[Ore<F>]>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OresFile {
    #[serde(deserialize_with = "ConfigFile::share")]
    crystals: f32,
    ores: Vec<OreRule>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OreRule {
    code: String,
    // The codes of all blocks begin with this one.
    block: String,
    hosts: HostsRule,
    #[serde(default)]
    grades: Vec<f32>,
    #[serde(default, deserialize_with = "ConfigFile::share")]
    deepening: f32,
    patch: f64,
    cover: f64,
    stones: Option<String>,
    floor: Option<String>,
    #[serde(default)]
    lodes: Vec<FormationRule>,
    child: Option<InclusionRule>,
    // Prospectors overlook this one.
    #[serde(default)]
    silent: bool,
    // Never grows any crystals, so it has no blocks with them.
    #[serde(default)]
    massive: bool,
}

#[derive(Deserialize)]
#[serde(
    untagged,
    expecting = "a list of rocks, or a map from each rock to its best grade"
)]
enum HostsRule {
    Plain(Vec<String>),
    Graded(BTreeMap<String, Grade>),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FormationRule {
    place: LodePlace,
    shape: LodeShape,
    height: [i32; 2],
    #[serde(deserialize_with = "ConfigFile::share")]
    fill: f32,
    spacing: i32,
    #[serde(deserialize_with = "ConfigFile::share")]
    chance: f32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InclusionRule {
    of: String,
    depth: [i32; 2],
    #[serde(deserialize_with = "ConfigFile::share")]
    chance: f32,
    #[serde(deserialize_with = "ConfigFile::share")]
    fill: f32,
}

impl ConfigFile<'_> {
    /// Resolve all ores.
    pub(super) fn ores(&self) -> Result<Ores, WorldGenError> {
        let data: OresFile = self.read()?;
        // Whatever a world holds, a player can read and keep.
        self.within("ores", data.ores.len(), Reading::MOST)?;
        let mut kinds: Vec<Ore> = Vec::with_capacity(data.ores.len());
        for (i, rule) in data.ores.iter().enumerate() {
            let path = format!("ores[{i}]");
            if rule.code.trim().is_empty()
                || rule.code.len() > OreSign::LONGEST
                || kinds.iter().any(|ore| ore.code == rule.code)
            {
                return Err(self.invalid(format!(
                    "{path}.code must be unique, not empty and at most {} \
                     bytes long",
                    OreSign::LONGEST
                )));
            }
            let ore = self.ore(rule, &path, &kinds)?;
            kinds.push(ore);
        }
        Ok(Ores {
            crystals: data.crystals,
            kinds: kinds.into(),
        })
    }

    /// Resolve one ore, which may only refer to those before it.
    fn ore(
        &self,
        rule: &OreRule,
        path: &str,
        earlier: &[Ore],
    ) -> Result<Ore, WorldGenError> {
        /// Every column looks for the lodes of all of them.
        const FORMATIONS: usize = 16;
        let hosts = self.hosts(rule, path)?;
        self.within(&format!("{path}.lodes"), rule.lodes.len(), FORMATIONS)?;
        let formations = rule.lodes.iter().enumerate().map(|(i, lode)| {
            self.formation(lode, &format!("{path}.lodes[{i}]"))
        });
        let formations = formations.collect::<Result<Box<[_]>, _>>()?;
        let strikes = formations.iter().filter(|_| !rule.silent);
        let strike = strikes.map(Formation::strike).sum();
        let measured = |lode: &Formation| match lode.place {
            // How deep the ground is there decides how many of these come about.
            LodePlace::Any(_) => rule.silent,
            _ => true,
        };
        if !formations.iter().all(measured) {
            return Err(self.invalid(format!(
                "{path}.silent must be true for lodes at any depth"
            )));
        }
        // Lodes that lie on top of each other would count twice.
        if strike > 0.5 {
            return Err(self.invalid(format!(
                "{path}.lodes must leave half of the land free"
            )));
        }
        let child = rule.child.as_ref();
        let inclusion =
            child.map(|it| self.inclusion(it, path, &hosts, earlier));
        let inclusion = inclusion.transpose()?;
        if formations.is_empty() && inclusion.is_none() {
            return Err(self.invalid(format!(
                "{path} needs lodes or a child of another ore"
            )));
        }
        let rock = hosts.first().expect("checked hosts").rock;
        let stones = rule
            .stones
            .as_ref()
            .map(|code| self.standing(code, &format!("{path}.stones"), rock));
        let floor = rule.floor.as_ref();
        let floor = floor.map(|it| self.cube(it, &format!("{path}.floor")));
        // Without grades there is only one to choose.
        let grades = if rule.grades.is_empty() {
            [1.].into()
        } else {
            rule.grades.clone().into_boxed_slice()
        };
        Ok(Ore::builder()
            .code(rule.code.clone())
            .hosts(hosts)
            .grades(grades)
            .deepening(rule.deepening)
            .field(self.patch(path, (rule.patch, rule.cover))?)
            .stones(stones.transpose()?)
            .floor(floor.transpose()?)
            .formations(formations)
            .inclusion(inclusion)
            .strike(strike)
            .build())
    }

    /// Look up the blocks of an ore in each of its rocks.
    fn hosts(
        &self,
        rule: &OreRule,
        path: &str,
    ) -> Result<Box<[Host]>, WorldGenError> {
        let known = |weight: &f32| weight.is_finite() && *weight >= 0.;
        let (rocks, weights): (Vec<_>, _) = match &rule.hosts {
            HostsRule::Plain(rocks) => {
                (rocks.iter().map(|rock| (rock, None)).collect(), 0)
            },
            HostsRule::Graded(rocks) => {
                let rocks = rocks.iter().map(|(rock, best)| (rock, Some(best)));
                (rocks.collect(), Grade::ALL.len())
            },
        };
        let mut seen = HashSet::new();
        if let Some((code, _)) = rocks.iter().find(|it| !seen.insert(it.0)) {
            return Err(self
                .invalid(format!("{path}.hosts must name {code} only once")));
        }
        let grades = &rule.grades;
        if grades.len() != weights
            || !grades.iter().all(known)
            || weights > 0 && grades.iter().sum::<f32>() <= 0.
        {
            return Err(self.invalid(format!(
                "{path}.grades must hold {weights} weights for these hosts"
            )));
        }
        if rocks.is_empty() {
            return Err(self.invalid(format!("{path}.hosts must not be empty")));
        }
        let resolve = |(code, best): (&String, Option<&Grade>)| {
            let path = format!("{path}.hosts[{code}]");
            let rock = self.cube(code, &path)?;
            let blocks: Vec<[String; 2]> = match best {
                None => {
                    let crystal = if rule.massive { "" } else { "-crystal" };
                    vec![["", crystal].map(|it| rule.block.clone() + it)]
                },
                Some(best) => {
                    let name = code.split_once(':').map_or("", |it| it.1);
                    let end = Grade::ALL.iter().position(|(it, _)| it == best);
                    let grades = Grade::ALL.iter().take(end.unwrap_or(0) + 1);
                    let block = |(_, grade): &(_, &str)| {
                        ["", "crystal-"].map(|crystal| {
                            format!("{}-{grade}-{crystal}{name}", rule.block)
                        })
                    };
                    grades.map(block).collect()
                },
            };
            let blocks = blocks.iter().map(|[plain, crystal]| {
                Ok([self.cube(plain, &path)?, self.cube(crystal, &path)?])
            });
            Ok(Host {
                rock,
                blocks: blocks.collect::<Result<_, WorldGenError>>()?,
            })
        };
        rocks.into_iter().map(resolve).collect()
    }

    /// Require two numbers in order, neither of them outside of the limits.
    fn span(
        &self,
        path: &str,
        [min, max]: [i32; 2],
        limits: std::ops::RangeInclusive<i32>,
    ) -> Result<(), WorldGenError> {
        if min <= max && limits.contains(&min) && limits.contains(&max) {
            Ok(())
        } else {
            Err(self
                .invalid(format!("{path} must be ordered within {limits:?}")))
        }
    }

    /// Check the form and the place of the lodes that one rule describes.
    fn formation(
        &self,
        rule: &FormationRule,
        path: &str,
    ) -> Result<Formation, WorldGenError> {
        const DEEPEST: i32 = voxelith_core::WORLD_HEIGHT;
        match rule.place {
            LodePlace::Outcrop => {},
            LodePlace::Shallow(depth)
            | LodePlace::SeaLevel(depth)
            | LodePlace::Any(depth) => {
                self.span(&format!("{path}.place"), depth, 0..=DEEPEST)?;
            },
        }
        let (size, most) = match rule.shape {
            LodeShape::Disc(radius) => (radius, LodeShape::WIDEST),
            LodeShape::Vein(length) => (length, 2 * LodeShape::WIDEST),
        };
        self.span(&format!("{path}.shape"), size, 1..=most)?;
        self.span(
            &format!("{path}.height"),
            rule.height,
            1..=LodeShape::WIDEST,
        )?;
        self.spacing(&format!("{path}.spacing"), rule.spacing, 1)?;
        Ok(Formation::builder()
            .place(rule.place)
            .shape(rule.shape)
            .height(rule.height)
            .fill(rule.fill)
            .spacing(rule.spacing)
            .chance(rule.chance)
            .build())
    }

    /// Find the ore whose lodes hold another one, which has to accept its blocks as a rock.
    fn inclusion(
        &self,
        rule: &InclusionRule,
        path: &str,
        hosts: &[Host],
        earlier: &[Ore],
    ) -> Result<Inclusion, WorldGenError> {
        let path = format!("{path}.child");
        self.span(
            &format!("{path}.depth"),
            rule.depth,
            0..=voxelith_core::WORLD_HEIGHT,
        )?;
        let parent = earlier.iter().position(|ore| {
            ore.code == rule.of
                && ore.hosts.iter().flat_map(|it| &it.blocks).any(|block| {
                    hosts.iter().any(|host| block.contains(&host.rock))
                })
        });
        let Some(parent) = parent else {
            return Err(self.invalid(format!(
                "{path}.of must name an earlier ore whose block is one of the \
                 hosts"
            )));
        };
        Ok(Inclusion::builder()
            .parent(OreId(parent as u16))
            .depth(rule.depth)
            .chance(rule.chance)
            .fill(rule.fill)
            .build())
    }
}
