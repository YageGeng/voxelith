//! The houses of people who still live here, drawn in characters like the ruins, and how they
//! stand together.
use std::collections::BTreeMap;

use glam::{IVec2, Vec2Swizzles};
use serde::Deserialize;
use typed_builder::TypedBuilder;
use voxelith_core::{BlockId, CHUNK_SIZE, Face, Facing, WORLD_HEIGHT};

use super::{ConfigFile, WorldGenError};
use crate::trees::IRect;

/// One house, turned to one of the four sides, with every block as it stands there.
#[derive(Debug, Clone)]
pub(crate) struct Drawing {
    pub size: IVec2,
    /// Rows from north to south for each layer. A cell without anything stays as the land has
    /// made it, and air clears it.
    layers: Box<[Box<[Option<BlockId>]>]>,
    /// Halves beside each other, such as those of a bed: the layer, the place and the way to
    /// the other one.
    pub pairs: Box<[(usize, IVec2, IVec2)]>,
}

impl Drawing {
    /// Read one vertical line from the lowest layer upwards.
    pub(crate) fn line(
        &self,
        at: IVec2,
    ) -> impl Iterator<Item = Option<BlockId>> {
        let index = (at.y * self.size.x + at.x).cast_unsigned() as usize;
        let layers = self.layers.iter();
        layers.map(move |layer| layer.get(index).copied().flatten())
    }

    /// Count all layers, also those in the ground.
    pub(crate) fn height(&self) -> usize {
        self.layers.len()
    }

    /// Read one cell, which can lie outside.
    fn cell(&self, layer: usize, at: IVec2) -> Option<BlockId> {
        let inside = at.cmpge(IVec2::ZERO).all() && at.cmplt(self.size).all();
        let index = (at.y * self.size.x + at.x).cast_unsigned() as usize;
        let layer = self.layers.get(layer).filter(|_| inside)?;
        layer.get(index).copied().flatten()
    }
}

/// A house in all four directions, level from one wall to the other.
#[derive(Debug, Clone)]
pub(crate) struct House {
    pub code: String,
    /// How many of the layers lie in the ground, from the lowest one upwards.
    pub buried: usize,
    /// By the number of quarter turns.
    pub turned: [Drawing; 4],
}

/// The place of one house of a settlement.
#[derive(Debug, Clone, Copy, TypedBuilder)]
pub(crate) struct Lot {
    pub house: usize,
    /// The middle of the house, seen from the middle of the settlement.
    pub at: IVec2,
    /// How many quarters it is turned there.
    pub turn: u8,
    /// Without it nobody settles here.
    pub needed: bool,
}

/// One kind of settlement, with its own grid across the world.
#[derive(Debug, Clone, TypedBuilder)]
pub(crate) struct Settlement {
    pub code: String,
    /// Each square of this width has one of them at the most.
    pub spacing: i32,
    /// How many of the squares have one, if the land allows it.
    pub chance: f32,
    /// How many places of a square may be looked at.
    pub tries: u32,
    /// Traders tell the way to it.
    pub known: bool,
    /// No house reaches farther from the middle, whichever way it is turned.
    pub reach: i32,
    pub lots: Box<[Lot]>,
}

/// Everything about the settlements of a world.
#[derive(Debug, Clone)]
pub(crate) struct Settlements {
    /// Fills the gap between a house and lower ground.
    pub foundation: BlockId,
    pub houses: Box<[House]>,
    pub kinds: Box<[Settlement]>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SettlementsFile {
    foundation: String,
    legend: BTreeMap<char, PartRule>,
    houses: Vec<HouseRule>,
    kinds: Vec<KindRule>,
}

/// The meaning of one character. The direction is that of a house that is not turned.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PartRule {
    block: String,
    facing: Option<Side>,
}

/// The name of a direction in a file.
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Side {
    North,
    East,
    South,
    West,
}

impl From<Side> for Facing {
    /// Take over the direction.
    fn from(side: Side) -> Self {
        match side {
            Side::North => Self::North,
            Side::East => Self::East,
            Side::South => Self::South,
            Side::West => Self::West,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HouseRule {
    code: String,
    buried: usize,
    layers: Vec<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KindRule {
    code: String,
    spacing: i32,
    #[serde(deserialize_with = "ConfigFile::share")]
    chance: f32,
    tries: u32,
    #[serde(default)]
    known: bool,
    lots: Vec<LotRule>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LotRule {
    house: String,
    at: [i32; 2],
    #[serde(default)]
    turn: u8,
    #[serde(default)]
    optional: bool,
}

/// What stands in one cell before the house is turned.
type Piece = Option<(BlockId, Option<Facing>)>;

impl Settlement {
    /// More places than this would keep a new world waiting.
    const TRIES: u32 = 32;
    /// The longest side of a square in the grid, in blocks.
    const WIDEST: i32 = WORLD_HEIGHT * 32;
}

impl ConfigFile<'_> {
    /// Draw all houses and check how they stand together. A pack without the file has no
    /// settlements.
    pub(super) fn settlements(
        &self,
    ) -> Result<Option<Settlements>, WorldGenError> {
        if !self.file.exists() {
            return Ok(None);
        }
        let data: SettlementsFile = self.read()?;
        let foundation = self.cube(&data.foundation, "foundation")?;
        if data.legend.contains_key(&Self::OPEN)
            || data.legend.contains_key(&Self::CLEAR)
        {
            return Err(self.invalid(
                "legend must leave '.' to open cells and ' ' to cleared ones",
            ));
        }
        let mut houses: Vec<House> = Vec::with_capacity(data.houses.len());
        for (i, rule) in data.houses.iter().enumerate() {
            let path = format!("houses[{i}]");
            if houses.iter().any(|house| house.code == rule.code) {
                return Err(self.invalid(format!("{path}.code is not unique")));
            }
            houses.push(self.house(rule, &path, &data.legend)?);
        }
        let kinds = data.kinds.iter().enumerate();
        let kinds = kinds
            .map(|(i, rule)| self.kind(rule, &format!("kinds[{i}]"), &houses));
        let kinds = kinds.collect::<Result<_, _>>()?;
        Ok(Some(Settlements {
            foundation,
            houses: houses.into(),
            kinds,
        }))
    }

    /// Read one drawing and turn it to all four sides.
    fn house(
        &self,
        rule: &HouseRule,
        path: &str,
        legend: &BTreeMap<char, PartRule>,
    ) -> Result<House, WorldGenError> {
        let layers = &rule.layers;
        let size = self.even_layers(layers, path)?;
        if rule.buried == 0 || rule.buried >= layers.len() {
            return Err(self.invalid(format!(
                "{path}.buried must leave a floor and a layer above the ground"
            )));
        }
        let mut cells: Vec<Vec<Piece>> = Vec::with_capacity(layers.len());
        for (y, layer) in layers.iter().enumerate() {
            let keys = layer.iter().enumerate().flat_map(|(z, row)| {
                row.chars().enumerate().map(move |(x, key)| (x, z, key))
            });
            let pieces = keys.map(|(x, z, key)| {
                Ok(match key {
                    Self::OPEN => None,
                    Self::CLEAR => Some((BlockId::AIR, None)),
                    _ => {
                        let cell = format!("{path}.layers[{y}][{z}][{x}]");
                        let part = legend.get(&key).ok_or_else(|| {
                            self.invalid(format!(
                                "{cell}: the legend lacks {key:?}"
                            ))
                        })?;
                        let block = self.block(&part.block, &cell)?;
                        Some((block, part.facing.map(Facing::from)))
                    },
                })
            });
            cells.push(pieces.collect::<Result<_, WorldGenError>>()?);
        }
        Ok(House {
            code: rule.code.clone(),
            buried: rule.buried,
            turned: [0, 1, 2, 3].map(|turn| self.drawing(&cells, size, turn)),
        })
    }

    /// Turn a house clockwise by some quarters, and let its fences join.
    fn drawing(&self, cells: &[Vec<Piece>], size: IVec2, turn: u8) -> Drawing {
        let last = size - 1;
        let turned = if turn.is_multiple_of(2) {
            size
        } else {
            size.yx()
        };
        let from = |IVec2 { x, y }: IVec2| match turn {
            0 => IVec2::new(x, y),
            1 => IVec2::new(y, last.y - x),
            2 => last - IVec2::new(x, y),
            _ => IVec2::new(last.x - y, x),
        };
        let places = || {
            (0..turned.y)
                .flat_map(|y| (0..turned.x).map(move |x| IVec2::new(x, y)))
        };
        let plain = Drawing {
            size: turned,
            layers: cells
                .iter()
                .map(|layer| {
                    let line = places().map(|at| {
                        let at = from(at);
                        let index = (at.y * size.x + at.x).cast_unsigned();
                        let (block, facing) =
                            layer.get(index as usize).copied().flatten()?;
                        let look = facing.and_then(|facing| {
                            let index = (facing as usize + usize::from(turn))
                                % Facing::ALL.len();
                            let facing = *Facing::ALL.get(index)?;
                            self.registry.faced(block, facing)
                        });
                        Some(look.unwrap_or(block))
                    });
                    line.collect()
                })
                .collect(),
            pairs: Box::default(),
        };
        let layers = (0..plain.layers.len()).map(|y| {
            let line = places().map(|at| {
                let block = plain.cell(y, at)?;
                Some(self.registry.joined(block, |side| {
                    let step = side.normal();
                    let beside = at + IVec2::new(step.x, step.z);
                    let next = plain.cell(y, beside);
                    // A side without a house is as open as the land around it.
                    let level = !matches!(side, Face::Up | Face::Down);
                    level.then(|| next.unwrap_or(BlockId::AIR))
                }))
            });
            line.collect()
        });
        let layers: Box<[_]> = layers.collect();
        let pairs = (0..layers.len()).flat_map(|y| {
            places().filter_map({
                let plain = &plain;
                move |at| {
                    let def = self.registry.def(plain.cell(y, at)?)?;
                    let step = def.partner()?.side.normal();
                    let way = IVec2::new(step.x, step.z);
                    (way != IVec2::ZERO).then_some((y, at, way))
                }
            })
        });
        Drawing {
            size: turned,
            pairs: pairs.collect(),
            layers,
        }
    }

    /// Check one kind of settlement and find out how far it reaches.
    fn kind(
        &self,
        rule: &KindRule,
        path: &str,
        houses: &[House],
    ) -> Result<Settlement, WorldGenError> {
        let mut lots: Vec<Lot> = Vec::new();
        let mut taken: Vec<[IRect; 4]> = Vec::new();
        for (i, lot) in rule.lots.iter().enumerate() {
            let path = format!("{path}.lots[{i}]");
            let house = houses.iter().position(|it| it.code == lot.house);
            let Some(house) = house else {
                return Err(self.invalid(format!(
                    "{path}.house: there is no {}",
                    lot.house
                )));
            };
            if lot.turn > 3 {
                return Err(self.invalid(format!(
                    "{path}.turn: expected 0 to 3 quarters"
                )));
            }
            // Farther out no spacing would have room for it.
            let far = Settlement::WIDEST / 2;
            if lot.at.iter().any(|at| !(-far..=far).contains(at)) {
                return Err(self.invalid(format!(
                    "{path}.at: expected at most {far} cells from the middle"
                )));
            }
            let lot = Lot::builder()
                .house(house)
                .at(lot.at.into())
                .turn(lot.turn)
                .needed(!lot.optional)
                .build();
            // The middle of an even house is off by one when the settlement turns.
            let areas = [0, 1, 2, 3].map(|turn| lot.area(houses, turn));
            let free = taken.iter().all(|other| {
                areas.iter().zip(other).all(|(a, b)| !a.touches(*b))
            });
            if !free {
                return Err(
                    self.invalid(format!("{path} stands on another lot"))
                );
            }
            taken.push(areas);
            lots.push(lot);
        }
        if !lots.iter().any(|lot| lot.needed) {
            return Err(self.invalid(format!(
                "{path}.lots: at least one of them must not be optional"
            )));
        }
        let ends = taken.iter().flatten().flat_map(|it| [it.min, it.max]);
        let ends = ends.map(|at| at.abs().max_element());
        // One more keeps two settlements of neighbouring squares apart.
        let reach = ends.max().unwrap_or(0) + 1;
        if rule.spacing <= 2 * reach || rule.spacing > Settlement::WIDEST {
            return Err(self.invalid(format!(
                "{path}.spacing must exceed {} and stay below {}",
                2 * reach,
                Settlement::WIDEST
            )));
        }
        if !(1..=Settlement::TRIES).contains(&rule.tries) {
            return Err(self.invalid(format!(
                "{path}.tries: expected 1 to {}",
                Settlement::TRIES
            )));
        }
        Ok(Settlement::builder()
            .code(rule.code.clone())
            .spacing(rule.spacing)
            .chance(rule.chance)
            .tries(rule.tries)
            .known(rule.known)
            .reach(reach)
            .lots(lots.into())
            .build())
    }

    /// Require layers of one size that is not too large, and return it.
    pub(super) fn even_layers(
        &self,
        layers: &[Vec<String>],
        path: &str,
    ) -> Result<IVec2, WorldGenError> {
        let rows = layers.first().map_or(0, Vec::len);
        let width = layers.first().and_then(|layer| layer.first());
        let width = width.map_or(0, |row| row.chars().count());
        let sides = 1..=super::Plan::WIDEST as usize;
        let even = layers.iter().all(|layer| {
            layer.len() == rows
                && layer.iter().all(|row| row.chars().count() == width)
        });
        if !sides.contains(&rows) || !sides.contains(&width) || !even {
            return Err(self.invalid(format!(
                "{path}.layers must all have the same size of 1 to {CHUNK_SIZE} cells"
            )));
        }
        Ok(IVec2::new(width as i32, rows as i32))
    }
}

impl Lot {
    /// Tell which way the house looks in a settlement that is turned by so many quarters.
    pub(crate) fn turned(&self, turn: u8) -> u8 {
        (self.turn + turn) % 4
    }

    /// Tell which cells the house takes around the middle of such a settlement.
    pub(crate) fn area(&self, houses: &[House], turn: u8) -> IRect {
        let house = houses.get(self.house).expect("resolved house");
        let [drawing, ..] = &house.turned;
        let size = if self.turned(turn).is_multiple_of(2) {
            drawing.size
        } else {
            drawing.size.yx()
        };
        let at = (0..turn).fold(self.at, |at, _| IVec2::new(-at.y, at.x));
        let min = at - size / 2;
        IRect {
            min,
            max: min + size - 1,
        }
    }
}
