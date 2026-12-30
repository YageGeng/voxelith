//! Read what players can grow, on farmland and in the wild.
use std::sync::Arc;

use glam::IVec3;
use serde::Deserialize;
use typed_builder::TypedBuilder;

use super::{
    BlockDef, BlockRegistry, BlockSupport, ContentError, ItemId, ItemRegistry,
    Quotable,
    def::Remap,
    pack::{PackFile, PackLoader},
};
use crate::{
    BlockId, BlockPos, CellState, Farm, HOURS_PER_DAY, ItemDef, Nutrient,
};

/// One kind of crop, known to all of its living blocks.
#[derive(Clone, Debug, PartialEq, TypedBuilder)]
pub struct Crop {
    pub code: String,
    /// How long it takes from the seed to the harvest if everything is right.
    pub days: f32,
    /// The coldest and the warmest hour in which it still grows.
    pub temperature: [f32; 2],
    /// From the seedling to the ripe plant.
    pub stages: [BlockId; Crop::STAGES],
    pub dead: BlockId,
    /// What players sow. The soil never changes how much of it comes back.
    pub seed: ItemId,
    /// What one full harvest takes from medium soil, by the order of [`crate::Nutrient`].
    /// A crop that takes less than nothing leaves the soil better than before.
    #[builder(default)]
    pub needs: [f32; 3],
    #[builder(default)]
    pub wild: Option<WildCrop>,
}

/// The same plant without a farmer, ripe and young by turns.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WildCrop {
    /// The form that worlds are generated with.
    pub ripe: BlockId,
    pub young: BlockId,
    /// How long it is ripe, and how long it is young after that.
    pub days: [f32; 2],
}

impl Quotable for Crop {
    /// Tell when a crop grows, and what it takes from the soil or gives back to it.
    fn quote(&self, field: &str) -> Option<String> {
        let [coldest, warmest] = self.temperature;
        Some(match field {
            "days" => self.days.to_string(),
            "coldest" => coldest.to_string(),
            "warmest" => warmest.to_string(),
            "lasts" => self.wild?.days[0].to_string(),
            "back" => self.wild?.days[1].to_string(),
            _ => {
                let amount = Nutrient::named(field)?.of(&self.needs);
                amount.abs().to_string()
            },
        })
    }
}

impl Crop {
    pub const STAGES: usize = 6;
    pub(super) const DIRECTORY: &str = "crops";
    /// Within this distance from the edge of its window a crop grows more slowly.
    const EDGE: f32 = 5.;
    /// Any crop has to take at least this many days, so that a stage takes longer than one
    /// hour even on the best soil.
    const MIN_DAYS: f32 = 0.24;

    /// Tell how far a crop on farmland has come, counted from zero.
    ///
    /// The wild and the dead forms have no stage.
    pub fn stage(&self, block: BlockId) -> Option<u8> {
        let stage = self.stages.iter().position(|&id| id == block)?;
        u8::try_from(stage).ok()
    }

    /// Recognize a crop on farmland that is ready for the harvest.
    pub fn is_ripe(&self, block: BlockId) -> bool {
        self.stages.last() == Some(&block)
    }

    /// Tell what share of one stage passes in an ideal hour.
    pub(crate) fn hourly(&self) -> f32 {
        // The ripe plant is the end of the last of five steps.
        (Self::STAGES - 1) as f32 / (self.days * HOURS_PER_DAY as f32)
    }

    /// Slow the growth down toward both ends of the window, and stop it beyond them.
    pub(crate) fn warmth(&self, temperature: f32) -> f32 {
        let [low, high] = self.temperature;
        let inside = (temperature - low).min(high - temperature);
        if inside < 0. {
            0.
        } else {
            0.5 + 0.5 * (inside / Self::EDGE).min(1.)
        }
    }

    /// Tell whether an hour at this temperature harms the plant.
    pub(crate) fn is_deadly(&self, temperature: f32) -> bool {
        let [low, high] = self.temperature;
        temperature < low - Farm::KILLING || temperature > high + Farm::KILLING
    }

    /// Translate every block and the seed. Without one of them nothing can grow.
    pub(super) fn remapped(&self, ids: &Remap<'_>) -> Option<Self> {
        let mut crop = self.clone();
        let Self {
            stages,
            dead,
            seed,
            wild,
            code: _,
            days: _,
            temperature: _,
            needs: _,
        } = &mut crop;
        for stage in stages {
            *stage = (ids.block)(*stage)?;
        }
        *dead = (ids.block)(*dead)?;
        *seed = (ids.item)(*seed)?;
        *wild = wild.and_then(|wild| {
            Some(WildCrop {
                ripe: (ids.block)(wild.ripe)?,
                young: (ids.block)(wild.young)?,
                days: wild.days,
            })
        });
        Some(crop)
    }
}

impl WildCrop {
    /// Tell what a wild plant looks like now.
    ///
    /// Neighbours take turns by where they stand. One that somebody picked starts over as
    /// a young plant.
    pub fn form(
        &self,
        pos: BlockPos,
        now: f64,
        picked: Option<u32>,
    ) -> BlockId {
        let [ripe, young] =
            self.days.map(|days| f64::from(days) * HOURS_PER_DAY);
        let cycle = ripe + young;
        let age = match picked {
            Some(hour) => now - f64::from(hour) + ripe,
            None => now + pos.fraction(0) * cycle,
        };
        if age.rem_euclid(cycle) < ripe {
            self.ripe
        } else {
            self.young
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CropFile {
    code: String,
    days: f32,
    temperature: [f32; 2],
    stages: [String; Crop::STAGES],
    // Nearly all crops leave the same stalks.
    #[serde(default = "CropFile::default_dead")]
    dead: String,
    seed: String,
    #[serde(default)]
    needs: NeedsFile,
    wild: Option<WildFile>,
}

/// Whatever a file leaves out does not change.
#[derive(Clone, Copy, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct NeedsFile {
    nitrogen: f32,
    phosphorus: f32,
    potassium: f32,
}

impl From<NeedsFile> for [f32; 3] {
    /// Take the order of [`crate::Nutrient`].
    fn from(needs: NeedsFile) -> Self {
        [needs.nitrogen, needs.phosphorus, needs.potassium]
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WildFile {
    ripe: String,
    young: String,
    // Three fifths of the wild plants are ripe, unless a file says something else.
    #[serde(default = "WildFile::default_days")]
    days: [f32; 2],
}

impl CropFile {
    /// Leave the dead crop of the base pack behind.
    fn default_dead() -> String {
        "base:crop-dead".into()
    }
}

impl WildFile {
    /// Take turns within half a month.
    fn default_days() -> [f32; 2] {
        [9., 6.]
    }
}

/// Resolve one file against the blocks and items of all packs.
struct CropLoader<'a> {
    file: &'a PackFile<'a>,
    blocks: &'a BlockRegistry,
    items: &'a ItemRegistry,
}

impl CropLoader<'_> {
    /// Resolve every name, and check that players can sow and nobody else can.
    fn load(&self) -> Result<Crop, ContentError> {
        let raw: CropFile = self.file.read()?;
        self.check(&raw)?;
        let mut stages = [BlockId::AIR; Crop::STAGES];
        for (index, (stage, name)) in
            stages.iter_mut().zip(&raw.stages).enumerate()
        {
            *stage = self.grown(format!("stages[{index}]"), name)?;
        }
        let seed = self.file.item("seed", &raw.seed, self.items)?;
        let placed = self.items.def(seed).and_then(ItemDef::placed);
        if placed != stages.first().copied() {
            return Err(self
                .file
                .invalid("seed", "expected an item that places stages[0]"));
        }
        let wild = raw.wild.as_ref().map(|wild| {
            Ok(WildCrop {
                ripe: self.plant("wild.ripe", &wild.ripe)?,
                young: self.plant("wild.young", &wild.young)?,
                days: wild.days,
            })
        });
        Ok(Crop::builder()
            .code(self.file.define("code", &raw.code)?)
            .days(raw.days)
            .temperature(raw.temperature)
            .stages(stages)
            .dead(self.plant("dead", &raw.dead)?)
            .seed(seed)
            .needs(raw.needs.into())
            .wild(wild.transpose()?)
            .build())
    }

    /// Check every value that needs no other file.
    fn check(&self, raw: &CropFile) -> Result<(), ContentError> {
        let lasts = |days: f32| days.is_finite() && days > 0.;
        let days = format!(
            "expected a finite number of at least {:.2}, so that a stage takes longer than an hour on the best soil",
            Crop::MIN_DAYS
        );
        let [low, high] = raw.temperature;
        let wild = raw.wild.as_ref();
        self.file.check([
            (
                raw.days.is_finite() && raw.days >= Crop::MIN_DAYS,
                "days",
                days.as_str(),
            ),
            (
                // The comparison also rejects values that are not numbers.
                low.is_finite() && high.is_finite() && low <= high,
                "temperature",
                "expected two finite temperatures, the lower one first",
            ),
            (
                <[f32; 3]>::from(raw.needs)
                    .iter()
                    .all(|need| (-100. ..=100.).contains(need)),
                "needs",
                "expected finite numbers from -100 to 100",
            ),
            (
                wild.is_none_or(|wild| wild.days.into_iter().all(lasts)),
                "wild.days",
                "expected two positive finite numbers",
            ),
        ])
    }

    /// Find a plant that no item is named after, because only its seed goes into a bag.
    fn plant(
        &self,
        key: impl Into<String>,
        name: &str,
    ) -> Result<BlockId, ContentError> {
        let key = key.into();
        let id = self.file.block(key.as_str(), name, self.blocks)?;
        let def = self.blocks.def(id).expect("resolved block");
        if def.shape.is_plant() && def.no_item {
            Ok(id)
        } else {
            Err(self.file.invalid(key, "expected a plant without an item"))
        }
    }

    /// Find one stage, which stands on nothing but farmland.
    fn grown(&self, key: String, name: &str) -> Result<BlockId, ContentError> {
        let id = self.plant(key.as_str(), name)?;
        let def = self.blocks.def(id).expect("resolved block");
        let fertile = |&ground: &BlockId| {
            let ground = self.blocks.def(ground);
            ground.is_some_and(|def| def.fertility().is_some())
        };
        let rooted = matches!(
            &def.support,
            Some(BlockSupport::BelowAny(ground)) if ground.iter().all(fertile)
        );
        if rooted && !def.replaceable {
            Ok(id)
        } else {
            let reason = "expected a plant that needs farmland below it and gives way to nothing";
            Err(self.file.invalid(key, reason))
        }
    }
}

impl BlockRegistry {
    /// Find the crop of a living plant, on farmland as well as in the wild.
    pub fn crop(&self, id: BlockId) -> Option<&Crop> {
        self.def(id)?.crop()
    }

    /// Find the farmland that a pot of water reaches by way of this cell: the soil itself,
    /// or the one below its own living crop.
    ///
    /// Whatever else stands on the soil has nothing to do with it.
    pub fn watered(
        &self,
        pos: BlockPos,
        cell: impl Fn(BlockPos) -> Option<CellState>,
    ) -> Option<BlockPos> {
        let fertile = |pos| {
            let soil = self.target(cell(pos)?);
            self.def(soil)?.fertility().map(|_| pos)
        };
        fertile(pos).or_else(|| {
            let plant = self.target(cell(pos)?);
            self.crop(plant)?.stage(plant)?;
            fertile(BlockPos(pos.0 - IVec3::Y))
        })
    }

    /// Recognize what a seed places on farmland.
    pub fn sows(&self, id: BlockId) -> bool {
        self.crop(id).is_some_and(|crop| crop.stage(id) == Some(0))
    }

    /// Tell every living plant of a crop what it belongs to, once the seeds have IDs.
    pub(super) fn link_crops(
        &mut self,
        packs: &[PackLoader],
        items: &ItemRegistry,
    ) -> Result<(), ContentError> {
        // Several crops can leave the same dead plant, which is no form of any crop.
        let mut dead = Vec::new();
        for file in PackLoader::files(packs, Crop::DIRECTORY)? {
            let loader = CropLoader {
                file: &file,
                blocks: self,
                items,
            };
            let crop = Arc::new(loader.load()?);
            dead.push(crop.dead);
            let wild = crop.wild.iter().flat_map(|it| [it.ripe, it.young]);
            let forms = crop.stages.into_iter().chain(wild);
            let taken = |blocks: &Self, id: BlockId| {
                let code = &blocks.def(id).expect("resolved block").code;
                file.invalid(".", format!("{code} stands for something else"))
            };
            if self.crop(crop.dead).is_some() {
                return Err(taken(self, crop.dead));
            }
            for id in forms {
                if self.crop(id).is_some() || dead.contains(&id) {
                    return Err(taken(self, id));
                }
                let plant = self.def_mut(id).plant_mut();
                plant.crop = Some(Arc::clone(&crop));
            }
        }
        Ok(())
    }
}

impl BlockDef {
    /// Find the crop of a living plant.
    pub fn crop(&self) -> Option<&Crop> {
        self.plant.as_ref()?.crop.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A plant follows its own calendar, and a picked one is back after six days.
    #[test]
    fn wild_plants_take_turns() {
        let wild = WildCrop {
            ripe: BlockId(1),
            young: BlockId(2),
            days: [9., 6.],
        };
        let ripe = |pos, hour, picked| {
            wild.form(pos, f64::from(hour), picked) == wild.ripe
        };
        let mut together = 0;
        for x in 0..1000 {
            let pos = BlockPos(glam::IVec3::new(x, 70, -x * 3));
            let hours = (0..360).filter(|&hour| ripe(pos, hour, None)).count();
            assert!((215..=217).contains(&hours), "{hours}");
            assert_eq!(ripe(pos, 5, None), ripe(pos, 365, None));
            together += usize::from(ripe(pos, 100, None));
            for (hour, expected) in
                [(100, false), (243, false), (244, true), (459, true)]
            {
                assert_eq!(ripe(pos, hour, Some(100)), expected, "{hour}");
            }
            assert!(!ripe(pos, 460, Some(100)));
        }
        // Three fifths of a meadow are ripe at any time.
        assert!((550..650).contains(&together), "{together}");
    }
}
