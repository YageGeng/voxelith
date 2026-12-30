//! The plans of ruins, drawn in characters layer by layer, and what they are made of.
use std::collections::BTreeMap;

use glam::IVec2;
use serde::Deserialize;
use typed_builder::TypedBuilder;
use voxelith_core::{BlockId, CHUNK_SIZE, Facing};

use super::{ConfigFile, WorldGenError};

/// What a plan puts into one cell. The rest stays as the land has made it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Part {
    /// The rock of the place, as it is.
    Rock,
    /// Old bricks of the same rock.
    Bricks,
    /// Either of the two, cell by cell.
    Masonry,
    /// Fresh water in a hole of the ground.
    Water,
    /// Nothing at all, for a cellar in the ground.
    Hollow,
    /// One of the vessels that suit the climate.
    Vessel,
    /// Any other block, with one look for each [`Facing`].
    Block([BlockId; 4]),
}

impl Part {
    /// Tell whether this is part of a wall, which carries whatever stands on it.
    pub(crate) fn is_wall(self) -> bool {
        matches!(self, Self::Rock | Self::Bricks | Self::Masonry)
    }
}

/// One kind of vessel, for each theme of what it holds.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Vessel {
    pub block: BlockId,
    pub weight: f32,
    /// The warmest annual mean in which it occurs.
    pub max_temp: f32,
}

/// The drawing of one building, which a ruin turns to any of the four sides.
#[derive(Debug, Clone, TypedBuilder)]
pub(crate) struct Plan {
    pub code: String,
    pub weight: f32,
    pub size: IVec2,
    /// How many of the layers replace the ground, from the lowest one upwards.
    pub buried: usize,
    /// Rows from north to south for each layer.
    layers: Box<[Box<[Option<Part>]>]>,
}

impl Plan {
    /// A larger plan would reach beyond the columns whose terrain a column reads anyway.
    pub(crate) const WIDEST: i32 = CHUNK_SIZE;

    /// Count all layers, also those in the ground.
    pub(crate) fn height(&self) -> usize {
        self.layers.len()
    }

    /// Tell whether there is a cellar, which needs dry and rather level ground.
    pub(crate) fn has_cellar(&self) -> bool {
        self.layers
            .iter()
            .flatten()
            .any(|it| *it == Some(Part::Hollow))
    }

    /// Read one vertical line from the lowest layer upwards.
    pub(crate) fn line(&self, at: IVec2) -> impl Iterator<Item = Option<Part>> {
        let index = (at.y * self.size.x + at.x).cast_unsigned() as usize;
        let layers = self.layers.iter();
        layers.map(move |layer| layer.get(index).copied().flatten())
    }

    /// Find the highest part of a vertical line, with the number of its layer.
    pub(crate) fn top(&self, at: IVec2) -> Option<(usize, Part)> {
        let line = self.line(at).enumerate();
        line.filter_map(|(layer, part)| Some((layer, part?))).last()
    }
}

/// Everything about the ruins of a world.
#[derive(Debug, Clone, TypedBuilder)]
pub(crate) struct Ruins {
    /// Each square of this width has one place where a ruin may stand.
    pub spacing: i32,
    /// How many of these places have one, if the land allows it.
    pub chance: f32,
    /// The share of bricks in masonry.
    pub bricks: f32,
    /// How likely the top of a wall has lost a block, and then another one.
    pub decay: f32,
    /// Every rock with the bricks that people made of it.
    pub rocks: Box<[(BlockId, BlockId)]>,
    pub vessels: Box<[Vessel]>,
    pub plans: Box<[Plan]>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RuinsFile {
    spacing: i32,
    #[serde(deserialize_with = "ConfigFile::share")]
    chance: f32,
    #[serde(deserialize_with = "ConfigFile::share")]
    bricks: f32,
    #[serde(deserialize_with = "ConfigFile::share")]
    decay: f32,
    rocks: BTreeMap<String, String>,
    vessels: Vec<VesselRule>,
    legend: BTreeMap<char, PartRule>,
    plans: Vec<PlanRule>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VesselRule {
    block: String,
    weight: f32,
    max_temp: Option<f32>,
}

/// The meaning of one character.
#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum PartRule {
    Rock,
    Bricks,
    Masonry,
    Water,
    Hollow,
    Vessel,
    Block(String),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PlanRule {
    code: String,
    weight: f32,
    #[serde(default)]
    buried: usize,
    layers: Vec<Vec<String>>,
}

impl ConfigFile<'_> {
    /// The character that leaves a cell as it is.
    pub(super) const OPEN: char = '.';
    /// The character that leaves nothing in a cell.
    pub(super) const CLEAR: char = ' ';

    /// Resolve the materials and draw all plans. A pack without the file has no ruins.
    pub(super) fn ruins(&self) -> Result<Option<Ruins>, WorldGenError> {
        if !self.file.exists() {
            return Ok(None);
        }
        let data: RuinsFile = self.read()?;
        if data.legend.contains_key(&Self::OPEN) {
            return Err(self.invalid("legend must leave '.' to open cells"));
        }
        let rocks = data
            .rocks
            .iter()
            .map(|(rock, bricks)| {
                let path = format!("rocks[{rock}]");
                Ok((self.cube(rock, &path)?, self.cube(bricks, &path)?))
            })
            .collect::<Result<Box<[_]>, WorldGenError>>()?;
        let Some(&(rock, _)) = rocks.first() else {
            return Err(self.invalid("rocks must not be empty"));
        };
        let vessels = data.vessels.iter().enumerate().map(|(i, rule)| {
            let path = format!("vessels[{i}]");
            self.positive(rule.weight, &path)?;
            let max_temp = rule.max_temp.unwrap_or(f32::INFINITY);
            if max_temp.is_nan() {
                return Err(
                    self.invalid(format!("{path}.max_temp is no number"))
                );
            }
            Ok(Vessel {
                block: self.standing(
                    &rule.block,
                    &format!("{path}.block"),
                    rock,
                )?,
                weight: rule.weight,
                max_temp,
            })
        });
        let vessels = vessels.collect::<Result<Box<[_]>, WorldGenError>>()?;
        // Otherwise a plan would have an empty cell where it promises a vessel.
        if !vessels.iter().any(|it| it.max_temp == f32::INFINITY) {
            return Err(self.invalid("vessels must have one for every climate"));
        }
        let mut plans: Vec<Plan> = Vec::with_capacity(data.plans.len());
        for (i, rule) in data.plans.iter().enumerate() {
            let path = format!("plans[{i}]");
            if rule.code.trim().is_empty()
                || plans.iter().any(|plan| plan.code == rule.code)
            {
                return Err(self.invalid(format!(
                    "{path}.code must be unique and not empty"
                )));
            }
            plans.push(self.plan(rule, &path, &data.legend, rock)?);
        }
        let widest = plans.iter().map(|plan| plan.size.max_element()).max();
        let Some(widest) = widest else {
            return Err(self.invalid("plans must not be empty"));
        };
        if data.spacing < widest {
            return Err(self.invalid(format!(
                "spacing must be at least {widest}, the size of the largest plan"
            )));
        }
        Ok(Some(
            Ruins::builder()
                .spacing(data.spacing)
                .chance(data.chance)
                .bricks(data.bricks)
                .decay(data.decay)
                .rocks(rocks)
                .vessels(vessels)
                .plans(plans.into())
                .build(),
        ))
    }

    /// Require a weight that a draw can use.
    fn positive(&self, weight: f32, path: &str) -> Result<(), WorldGenError> {
        if weight.is_finite() && weight > 0. {
            Ok(())
        } else {
            Err(self
                .invalid(format!("{path}.weight must be positive and finite")))
        }
    }

    /// Resolve a block that can carry a wall or replace the ground.
    pub(super) fn cube(
        &self,
        code: &str,
        path: &str,
    ) -> Result<BlockId, WorldGenError> {
        let id = self.block(code, path)?;
        let def = self.registry.def(id).expect("resolved block");
        if def.solid && !def.fluid && def.shape.is_full() {
            Ok(id)
        } else {
            Err(self.invalid(format!("{path}: {code} is no full solid block")))
        }
    }

    /// Resolve a block that stays where it is on top of a rock.
    pub(super) fn standing(
        &self,
        code: &str,
        path: &str,
        rock: BlockId,
    ) -> Result<BlockId, WorldGenError> {
        let id = self.block(code, path)?;
        let def = self.registry.def(id).expect("resolved block");
        let stands = self.registry.is_attached(id, rock.into(), None)
            && id != BlockId::AIR
            && !def.fluid
            && def.partner().is_none();
        if stands {
            Ok(id)
        } else {
            Err(self.invalid(format!("{path}: {code} cannot stand on a rock")))
        }
    }

    /// Check the shape of one drawing and put a part into every cell of it.
    fn plan(
        &self,
        rule: &PlanRule,
        path: &str,
        legend: &BTreeMap<char, PartRule>,
        rock: BlockId,
    ) -> Result<Plan, WorldGenError> {
        self.positive(rule.weight, path)?;
        let size = self.even_layers(&rule.layers, path)?;
        let area = (size.x * size.y).cast_unsigned() as usize;
        if rule.buried >= rule.layers.len() {
            return Err(self.invalid(format!(
                "{path}.buried must leave a layer above the ground"
            )));
        }
        let mut layers: Vec<Box<[Option<Part>]>> = Vec::new();
        for (height, layer) in rule.layers.iter().enumerate() {
            let mut cells = Vec::with_capacity(area);
            for (z, row) in layer.iter().enumerate() {
                for (x, key) in row.chars().enumerate() {
                    if key == Self::OPEN {
                        cells.push(None);
                        continue;
                    }
                    let cell = format!("{path}.layers[{height}][{z}][{x}]");
                    let Some(part) = legend.get(&key) else {
                        return Err(self.invalid(format!(
                            "{cell}: the legend lacks {key:?}"
                        )));
                    };
                    let below = height.checked_sub(1);
                    let below = below.and_then(|it| layers.get(it));
                    let below = below.and_then(|it| *it.get(cells.len())?);
                    let walled = below.is_some_and(Part::is_wall);
                    // Things in a cellar stand on its floor.
                    let stands = walled
                        && matches!(
                            part,
                            PartRule::Vessel | PartRule::Block(_)
                        );
                    let part = if height < rule.buried && !stands {
                        self.buried(part, &cell)?
                    } else {
                        // The first layer above the ground rests on it, the others on walls.
                        // Every line follows its own ground, so no arch would hold.
                        let open = [Part::Water, Part::Hollow].map(Some);
                        let ground =
                            height == rule.buried && !open.contains(&below);
                        self.raised(part, &cell, ground || walled, rock)?
                    };
                    cells.push(Some(part));
                }
            }
            layers.push(cells.into());
        }
        Ok(Plan::builder()
            .code(rule.code.clone())
            .weight(rule.weight)
            .size(size)
            .buried(rule.buried)
            .layers(layers.into())
            .build())
    }

    /// Resolve what takes the place of the ground, which has to be as solid.
    fn buried(
        &self,
        rule: &PartRule,
        path: &str,
    ) -> Result<Part, WorldGenError> {
        Ok(match rule {
            PartRule::Rock => Part::Rock,
            PartRule::Bricks => Part::Bricks,
            PartRule::Masonry => Part::Masonry,
            PartRule::Water => Part::Water,
            PartRule::Hollow => Part::Hollow,
            PartRule::Vessel => {
                return Err(self.invalid(format!(
                    "{path}: a vessel has to stand above the ground or on the floor of a cellar"
                )));
            },
            PartRule::Block(code) => Part::Block([self.cube(code, path)?; 4]),
        })
    }

    /// Resolve what stands above the ground. Anything but a wall needs something below it.
    fn raised(
        &self,
        rule: &PartRule,
        path: &str,
        rests: bool,
        rock: BlockId,
    ) -> Result<Part, WorldGenError> {
        let part = match rule {
            PartRule::Rock => Part::Rock,
            PartRule::Bricks => Part::Bricks,
            PartRule::Masonry => Part::Masonry,
            PartRule::Water | PartRule::Hollow => {
                return Err(self.invalid(format!(
                    "{path}: water and hollows have to lie in the ground"
                )));
            },
            PartRule::Vessel => Part::Vessel,
            PartRule::Block(code) => {
                let block = self.standing(code, path, rock)?;
                let look = |facing| self.registry.faced(block, facing);
                Part::Block(Facing::ALL.map(|it| look(it).unwrap_or(block)))
            },
        };
        if rests {
            Ok(part)
        } else {
            Err(self
                .invalid(format!("{path} needs a wall or the ground below")))
        }
    }
}
