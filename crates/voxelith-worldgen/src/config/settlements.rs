//! The houses of people who still live here, drawn in characters like the ruins, and how they
//! stand together.
use std::collections::BTreeMap;

use glam::IVec2;
use serde::Deserialize;
use typed_builder::TypedBuilder;
use voxelith_core::{BlockId, Face, Facing};

use super::{ConfigFile, WorldGenError, drawing::Drawing};
use crate::{
    area::{IRect, Turn},
    seed::WorldSeed,
};

/// One house, turned to one of the four sides, with every block as it stands there. Air clears
/// a cell.
#[derive(Debug, Clone)]
pub(crate) struct TurnedHouse {
    pub drawing: Drawing<BlockId>,
    /// Halves beside each other, such as those of a bed: the layer, the place and the way to
    /// the other one.
    pub pairs: Box<[(usize, IVec2, IVec2)]>,
}

/// A house in all four directions, level from one wall to the other.
#[derive(Debug, Clone)]
pub(crate) struct House {
    pub code: String,
    /// How many of the layers lie in the ground, from the lowest one upwards.
    pub buried: usize,
    /// One for each [`Turn`].
    turned: [TurnedHouse; 4],
}

impl House {
    /// Look at it from another side.
    pub(crate) fn turned(&self, turn: Turn) -> &TurnedHouse {
        let house = self.turned.get(turn.index());
        house.expect("one of four turns")
    }

    /// Count all layers, also those in the ground.
    pub(crate) fn height(&self) -> usize {
        let [house, ..] = &self.turned;
        house.drawing.height()
    }
}

/// The place of one house of a settlement.
#[derive(Debug, Clone, Copy, TypedBuilder)]
pub(crate) struct Lot {
    pub house: usize,
    /// The middle of the house, seen from the middle of the settlement.
    pub at: IVec2,
    /// How it is turned there.
    pub turn: Turn,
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
    pub(crate) const TRIES: u32 = 32;
    /// Every kind draws from channels of its own, and there are no more.
    const KINDS: usize =
        (WorldSeed::LIST / WorldSeed::SETTLEMENT_KIND) as usize;
    /// Everybody who comes near a settlement looks at all of its houses.
    const LOTS: usize = 64;
}

impl Settlements {
    /// A pack keeps all four sides of every house.
    const HOUSES: usize = 64;
}

impl ConfigFile<'_> {
    /// Draw all houses and check how they stand together.
    pub(super) fn settlements(&self) -> Result<Settlements, WorldGenError> {
        let data: SettlementsFile = self.read()?;
        self.within("houses", data.houses.len(), Settlements::HOUSES)?;
        self.within("kinds", data.kinds.len(), Settlement::KINDS)?;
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
            let earlier = houses.iter().map(|house| &*house.code);
            self.unique(&path, &rule.code, earlier)?;
            houses.push(self.house(rule, &path, &data.legend)?);
        }
        let mut kinds: Vec<Settlement> = Vec::with_capacity(data.kinds.len());
        for (i, rule) in data.kinds.iter().enumerate() {
            let path = format!("kinds[{i}]");
            let earlier = kinds.iter().map(|kind| &*kind.code);
            self.unique(&path, &rule.code, earlier)?;
            kinds.push(self.kind(rule, &path, &houses)?);
        }
        Ok(Settlements {
            foundation,
            houses: houses.into(),
            kinds: kinds.into(),
        })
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
            turned: Turn::ALL.map(|turn| self.turned(&cells, size, turn)),
        })
    }

    /// Turn a house, and let its fences join.
    fn turned(
        &self,
        cells: &[Vec<Piece>],
        size: IVec2,
        turn: Turn,
    ) -> TurnedHouse {
        let turned = turn.size(size);
        let places = || {
            (0..turned.y)
                .flat_map(|y| (0..turned.x).map(move |x| IVec2::new(x, y)))
        };
        let plain = cells.iter().map(|layer| {
            let line = places().map(|at| {
                let at = turn.source(size, at);
                let index = (at.y * size.x + at.x).cast_unsigned();
                let (block, facing) =
                    layer.get(index as usize).copied().flatten()?;
                let look = facing
                    .and_then(|it| self.registry.faced(block, turn.facing(it)));
                Some(look.unwrap_or(block))
            });
            line.collect()
        });
        let plain = Drawing::new(turned, plain.collect());
        let layers = (0..plain.height()).map(|y| {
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
        let drawing = Drawing::new(turned, layers.collect());
        let pairs = (0..plain.height()).flat_map(|y| {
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
        TurnedHouse {
            drawing,
            pairs: pairs.collect(),
        }
    }

    /// Check one kind of settlement and find out how far it reaches.
    fn kind(
        &self,
        rule: &KindRule,
        path: &str,
        houses: &[House],
    ) -> Result<Settlement, WorldGenError> {
        self.within(
            &format!("{path}.lots"),
            rule.lots.len(),
            Settlement::LOTS,
        )?;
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
            let far = Self::SPACING / 2;
            if lot.at.iter().any(|at| !(-far..=far).contains(at)) {
                return Err(self.invalid(format!(
                    "{path}.at: expected at most {far} cells from the middle"
                )));
            }
            let lot = Lot::builder()
                .house(house)
                .at(lot.at.into())
                .turn(Turn::new(lot.turn.into()))
                .needed(!lot.optional)
                .build();
            // The middle of an even house is off by one when the settlement turns.
            let areas = Turn::ALL.map(|turn| lot.area(houses, turn));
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
        self.spacing(&format!("{path}.spacing"), rule.spacing, 2 * reach + 1)?;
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
}

impl Lot {
    /// Tell which way the house looks in a settlement that is turned itself.
    pub(crate) fn turned(&self, turn: Turn) -> Turn {
        self.turn.then(turn)
    }

    /// Tell which cells the house takes around the middle of such a settlement.
    pub(crate) fn area(&self, houses: &[House], turn: Turn) -> IRect {
        let house = houses.get(self.house).expect("resolved house");
        let size = house.turned(self.turned(turn)).drawing.size;
        let min = turn.around(self.at) - size / 2;
        IRect {
            min,
            max: min + size - 1,
        }
    }
}
