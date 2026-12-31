//! Read which blocks are shafts, gears, windmills and machines.
use std::{collections::HashMap, ops::Range, sync::Arc};

use serde::Deserialize;
use typed_builder::TypedBuilder;

use super::{
    BlockDef, BlockModel, BlockRegistry, Container, ContentError, ItemId,
    Metal, Process, ProcessBook, Quotable,
    card::ModelLimits,
    def::Remap,
    index::{Book, Entry},
    pack::{Known, PackFile, PackLoader},
    recipes::{InputFile, OutputFile, RecipeLoader},
};
use crate::{
    BlockId, Face, Ingredient, Labor, Machine, PartKind, PowerNetwork,
    PowerPart, Race, Task, WaterSite, WaterWheel, WindSite, Windmill,
};

/// One block of a file, whichever way it lies, with whatever turns inside of it.
#[derive(Debug, Clone, TypedBuilder)]
pub struct Powered {
    block: BlockId,
    /// The file names this look of the block, and the handbook only shows this one. The other
    /// looks can come before it.
    first: bool,
    part: PowerPart,
    #[builder(default)]
    model: Option<Arc<BlockModel>>,
    /// The hammer of a machine, which the shaft lifts and lets go.
    #[builder(default)]
    arm: Option<Arc<BlockModel>>,
    /// What a crank moves up and down inside.
    #[builder(default)]
    slide: Option<Slide>,
    /// The water that falls onto a wheel, right from the end of its channel.
    #[builder(default)]
    stream: Option<Arc<BlockModel>>,
    /// What the block turns into when somebody or something changes it.
    #[builder(default)]
    next: Option<BlockId>,
    /// What is left when it breaks, instead of the block itself.
    #[builder(default)]
    scrap: Vec<(ItemId, u16)>,
    /// What becomes of it when nobody looks after it.
    #[builder(default)]
    wears: Option<Decay>,
    /// What it looks like as good as new, if it is worn, dirty or below snow.
    #[builder(default)]
    mends: Option<BlockId>,
    /// What it looks like with snow on it.
    #[builder(default)]
    snows: Option<BlockId>,
}

/// How a part gets worse all by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decay {
    /// The days since somebody has built it or looked after it.
    pub days: u32,
    pub into: BlockId,
}

/// Something that a crank moves up and down, once in every turn of its shaft.
#[derive(Debug, Clone)]
pub struct Slide {
    pub model: Arc<BlockModel>,
    /// How far it goes from the middle, in blocks.
    pub reach: f32,
    /// Whether another one stands across from it, which goes down while this one goes up.
    pub pair: bool,
}

/// Everything that turns, by its block. Packs can do without any.
pub type PowerBook = Book<Powered>;

impl Entry for Powered {
    /// Finds the only entry of a block.
    fn keys(&self) -> impl Iterator<Item = u16> {
        std::iter::once(self.block.0)
    }

    /// Leave out what a server does not know, and machines without a station.
    fn remapped(&self, ids: &Remap<'_>) -> Option<Self> {
        let Self {
            block,
            first,
            part,
            model,
            arm,
            slide,
            stream,
            next,
            scrap,
            wears,
            mends,
            snows,
        } = self;
        let mut part = *part;
        if let PartKind::Machine(Machine {
            task: Task::Batches { station, .. },
            ..
        }) = &mut part.kind
        {
            *station = (ids.block)(*station)?;
        }
        Some(
            Self::builder()
                .block((ids.block)(*block)?)
                .first(*first)
                .part(part)
                .model(model.clone())
                .arm(arm.clone())
                .slide(slide.clone())
                .stream(stream.clone())
                // Without its other look a part stays as it is.
                .next(next.and_then(|it| (ids.block)(it)))
                .scrap(
                    scrap
                        .iter()
                        .filter_map(|&(it, count)| {
                            Some(((ids.item)(it)?, count))
                        })
                        .collect(),
                )
                .wears(wears.and_then(|it| {
                    let into = (ids.block)(it.into)?;
                    Some(Decay { into, ..it })
                }))
                .mends(mends.and_then(|it| (ids.block)(it)))
                .snows(snows.and_then(|it| (ids.block)(it)))
                .build(),
        )
    }
}

/// Where the shaft leaves a block, seen from the way in which it faces.
#[derive(Deserialize, Clone, Copy, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Shaft {
    /// In front, or above if the block faces no way.
    #[default]
    Front,
    Up,
    /// On both sides.
    Side,
}

/// The kinds of parts under their names in the files.
#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
enum PartName {
    Axle,
    Bearing,
    Bevel,
    LargeGear,
    Pinion,
    Clutch,
    ClutchOpen,
    Brake,
    BrakeSet,
    StormBrake,
    StormBrakeSet,
    Gearbox,
    Freewheel,
    FreewheelLoose,
    Flywheel,
    Pulley,
    Windmill,
    WaterWheel,
    Machine,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PowerFile {
    /// All looks of the same part. Each of them counts in every direction.
    blocks: Vec<String>,
    part: PartName,
    #[serde(default)]
    shaft: Shaft,
    #[serde(default)]
    loss: f32,
    limit: Option<f32>,
    /// What turns inside. It shows a shaft from the north to the south.
    model: Option<String>,
    /// What goes up and down in front of the block. It shows the block looking north.
    arm: Option<String>,
    /// What goes up and down inside the block, which looks north.
    slide: Option<SlideFile>,
    /// The water that falls onto a wheel. It shows it falling to the north.
    stream: Option<String>,
    /// The next gear, the other place of the cams, or what the part turns into by itself.
    next: Option<String>,
    /// How many times as fast the front of a gearbox turns.
    ratio: Option<f32>,
    /// How many times the weight of everything else a flywheel has.
    mass: Option<f32>,
    /// What is left of a gear without its teeth.
    #[serde(default)]
    scrap: Vec<OutputFile>,
    windmill: Option<WindmillFile>,
    water_wheel: Option<WheelFile>,
    /// What becomes of the part after some days.
    wears: Option<WearFile>,
    /// What the part looks like with snow on it.
    snows: Option<String>,
    machine: Option<MachineFile>,
}

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct SlideFile {
    model: String,
    /// How far it goes from the middle, in pixels.
    reach: f32,
    #[serde(default)]
    pair: bool,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(deny_unknown_fields)]
struct WindmillFile {
    sails: u8,
    sail_kw: f32,
    rated_wind: f32,
    rated_rpm: f32,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(deny_unknown_fields)]
struct WheelFile {
    over_kw: f32,
    under_kw: f32,
    rated_rpm: f32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WearFile {
    days: u32,
    into: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MachineFile {
    labor: Labor,
    kw: f32,
    rated_rpm: f32,
    least_rpm: f32,
    /// The block at which hands do the same, or the machine itself.
    station: Option<String>,
    pace: Option<f32>,
    /// What it has in place of the tool in the other hand of whoever works there.
    tool: Option<InputFile>,
    /// What a hammer has instead.
    tier: Option<u8>,
    cams: Option<f32>,
    /// By which share of a stroke its cams sit ahead.
    #[serde(default)]
    phase: f32,
    /// Whether water comes out of a pump.
    #[serde(default)]
    pours: bool,
}

impl WindmillFile {
    /// Refuse numbers that make no mill.
    fn load(self, file: &PackFile<'_>) -> Result<Windmill, ContentError> {
        let Self {
            sails,
            sail_kw,
            rated_wind,
            rated_rpm,
        } = self;
        file.check([
            (
                (0.01..=100.).contains(&sail_kw),
                "windmill.sail_kw",
                "expected 0.01 to 100",
            ),
            (
                (1. ..=50.).contains(&rated_wind),
                "windmill.rated_wind",
                "expected 1 to 50",
            ),
            (
                (1. ..=1000.).contains(&rated_rpm),
                "windmill.rated_rpm",
                "expected 1 to 1000",
            ),
        ])?;
        let mill = Windmill::builder().sails(sails).sail_kw(sail_kw);
        Ok(mill.rated_wind(rated_wind).rated_rpm(rated_rpm).build())
    }
}

impl WheelFile {
    /// Refuse numbers that make no wheel.
    fn load(self, file: &PackFile<'_>) -> Result<WaterWheel, ContentError> {
        let Self {
            over_kw,
            under_kw,
            rated_rpm,
        } = self;
        file.check([
            (
                [over_kw, under_kw]
                    .iter()
                    .all(|it| (0.01..=100.).contains(it)),
                "water_wheel",
                "expected 0.01 to 100 kW both ways",
            ),
            (
                (1. ..=1000.).contains(&rated_rpm),
                "water_wheel.rated_rpm",
                "expected 1 to 1000",
            ),
        ])?;
        let wheel = WaterWheel::builder().over_kw(over_kw).under_kw(under_kw);
        Ok(wheel.rated_rpm(rated_rpm).build())
    }
}

impl MachineFile {
    /// Refuse numbers that make no machine.
    fn load(
        &self,
        file: &PackFile<'_>,
        Known { blocks, items, .. }: Known<'_>,
    ) -> Result<Machine, ContentError> {
        file.check([
            (
                (0.01..=100.).contains(&self.kw),
                "machine.kw",
                "expected 0.01 to 100",
            ),
            (
                (1. ..=10_000.).contains(&self.rated_rpm),
                "machine.rated_rpm",
                "expected 1 to 10000",
            ),
            (
                self.least_rpm > 0. && self.least_rpm <= self.rated_rpm,
                "machine.least_rpm",
                "expected a speed above zero up to the rated one",
            ),
            (
                self.pace.is_none_or(|it| (0.01..=100.).contains(&it)),
                "machine.pace",
                "expected 0.01 to 100",
            ),
            (self.tier != Some(0), "machine.tier", "expected 1 or more"),
            (
                self.cams.is_none_or(|it| (0.1..=20.).contains(&it)),
                "machine.cams",
                "expected 0.1 to 20",
            ),
            (
                (0. ..1.).contains(&self.phase)
                    && (self.phase == 0. || self.cams.is_some()),
                "machine.phase",
                "expected a share below one, and only with cams",
            ),
            (
                self.tool.is_none() || self.station.is_some(),
                "machine.tool",
                "expected this only for the work at a station",
            ),
            (
                !self.pours || self.labor == Labor::Lift,
                "machine.pours",
                "expected this only for a pump",
            ),
        ])?;
        let station = self.station.as_ref();
        let station = station
            .map(|it| file.block("machine.station", it, blocks))
            .transpose()?;
        let loader = RecipeLoader { file, items };
        let tool = self.tool.as_ref();
        let tool = tool.map(|it| loader.input(it.clone(), "machine.tool"));
        let tool = tool.transpose()?.map(|it| it.item);
        file.check([(
            tool.is_none_or(|it| matches!(it, Ingredient::Tool(..)))
                && (tool.is_none() || self.labor != Labor::Hammer),
            "machine.tool",
            "expected a kind of tool, and none for a hammer",
        )])?;
        let own =
            matches!(self.labor, Labor::Hammer | Labor::Blow | Labor::Lift);
        let task = match (station, self.pace, self.tier, self.cams) {
            (None, None, None, None) if self.labor == Labor::Blow => Task::Blow,
            (None, None, None, None) if self.labor == Labor::Lift => {
                Task::Lift { pours: self.pours }
            },
            (Some(station), Some(pace), None, None) if !own => Task::Batches {
                station,
                pace,
                tool,
            },
            (None, None, Some(tier), Some(cams))
                if self.labor == Labor::Hammer =>
            {
                let phase = self.phase;
                Task::Beats { tier, cams, phase }
            },
            _ => {
                let reason = "expected a tier and cams for a hammer, nothing \
                              more for bellows and pumps, and a station and \
                              a pace for anything else";
                return Err(file.invalid("machine", reason));
            },
        };
        Ok(Machine::builder()
            .labor(self.labor)
            .kw(self.kw)
            .rated_rpm(self.rated_rpm)
            .least_rpm(self.least_rpm)
            .task(task)
            .build())
    }
}

impl Machine {
    /// Require some work that the machine can do by itself, with room for all of it in the row
    /// of the container where it belongs.
    fn check(
        &self,
        file: &PackFile<'_>,
        layout: Container,
        Known { items, .. }: Known<'_>,
        processing: &ProcessBook,
    ) -> Result<(), ContentError> {
        const KEY: &str = "machine.station";
        let half = usize::from(layout.slots) / 2;
        let mut idle = true;
        let station = self.station().into_iter();
        let work = station.flat_map(|it| processing.at(it));
        let work = work.filter(|it| self.does(it));
        for process in work {
            idle = false;
            let input = process.input.map(|input| input.item);
            for (id, def) in items.iter() {
                if !input.is_some_and(|input| input.matches(id, def)) {
                    continue;
                }
                // The same things of one batch share their slots, as in [`Bench::carry_out`].
                let mut made = HashMap::<_, usize>::new();
                for (it, count) in process.made_of(Some(id), items) {
                    *made.entry(it).or_default() += usize::from(count);
                }
                // Liquids run into a barrel below.
                let made = made.into_iter().filter(|it| !items.is_liquid(it.0));
                let made = made.filter_map(|(it, count)| {
                    let def = items.def(it)?;
                    Some((def, count.div_ceil(def.max_stack.into())))
                });
                let made: Vec<_> = made.collect();
                let slots: usize = made.iter().map(|it| it.1).sum();
                if slots > half {
                    let reason = format!(
                        "one batch of {} needs {slots} slots, but the container has {half}",
                        def.code
                    );
                    return Err(file.invalid(KEY, reason));
                }
                let mut made = made.into_iter().map(|(it, _)| it);
                let lost = made.find(|it| !layout.takes(half, it));
                let stray = Some(def).filter(|it| !layout.takes(0, it));
                if let Some(it) = lost.or(stray) {
                    let reason =
                        format!("the container has no row for {}", it.code);
                    return Err(file.invalid(KEY, reason));
                }
            }
        }
        file.check([(
            !idle,
            KEY,
            "expected a block with some work that needs no other hand",
        )])
    }
}

impl PowerFile {
    /// Combine the name of the part with the numbers that belong to it.
    fn kind(
        &self,
        file: &PackFile<'_>,
        known: Known<'_>,
    ) -> Result<PartKind, ContentError> {
        file.check([
            (
                self.windmill.is_some() == (self.part == PartName::Windmill),
                "windmill",
                "expected the numbers of a windmill for one, and only there",
            ),
            (
                self.water_wheel.is_some()
                    == (self.part == PartName::WaterWheel),
                "water_wheel",
                "expected the numbers of a water wheel for one, and only there",
            ),
            (
                self.machine.is_some() == (self.part == PartName::Machine),
                "machine",
                "expected the numbers of a machine for one, and only there",
            ),
            (
                self.ratio.is_some() == (self.part == PartName::Gearbox)
                    && self.ratio.is_none_or(|it| (0.05..=20.).contains(&it)),
                "ratio",
                "expected 0.05 to 20 for a gearbox, and only there",
            ),
            (
                self.mass.is_some() == (self.part == PartName::Flywheel)
                    && self.mass.is_none_or(|it| (0.1..=10.).contains(&it)),
                "mass",
                "expected 0.1 to 10 for a flywheel, and only there",
            ),
        ])?;
        let mill = self.windmill.map(|it| it.load(file)).transpose()?;
        let machine = self.machine.as_ref().map(|it| it.load(file, known));
        if let Some(wheel) = self.water_wheel {
            return Ok(PartKind::Wheel(wheel.load(file)?));
        }
        Ok(match (self.part, mill, machine.transpose()?) {
            (_, Some(mill), _) => PartKind::Rotor(mill),
            (_, _, Some(machine)) => PartKind::Machine(machine),
            (PartName::Bearing, ..) => PartKind::Bearing,
            (PartName::Bevel, ..) => PartKind::Bevel,
            (PartName::LargeGear, ..) => PartKind::LargeGear,
            (PartName::Pinion, ..) => PartKind::Pinion,
            (PartName::Clutch, ..) => PartKind::Clutch { open: false },
            (PartName::ClutchOpen, ..) => PartKind::Clutch { open: true },
            (PartName::Brake, ..) => PartKind::Brake { set: false },
            (PartName::BrakeSet, ..) => PartKind::Brake { set: true },
            (PartName::StormBrake, ..) => PartKind::Governor { set: false },
            (PartName::StormBrakeSet, ..) => PartKind::Governor { set: true },
            (PartName::Freewheel, ..) => PartKind::Freewheel { loose: false },
            (PartName::FreewheelLoose, ..) => {
                PartKind::Freewheel { loose: true }
            },
            (PartName::Pulley, ..) => PartKind::Pulley,
            (PartName::Gearbox, ..) => PartKind::Gearbox {
                ratio: self.ratio.unwrap_or(1.),
            },
            (PartName::Flywheel, ..) => PartKind::Flywheel {
                mass: self.mass.unwrap_or_default(),
            },
            // The checks above leave only this one.
            (
                PartName::Axle
                | PartName::Windmill
                | PartName::WaterWheel
                | PartName::Machine,
                ..,
            ) => PartKind::Axle,
        })
    }

    /// Turn the part along with its block.
    fn part(&self, kind: PartKind, def: &BlockDef) -> PowerPart {
        let ahead = def.facing().map(Face::from);
        let front = match (self.shaft, ahead) {
            (Shaft::Up, _) | (_, None) => Face::Up,
            (Shaft::Front, Some(ahead)) => ahead,
            (Shaft::Side, Some(ahead)) => match ahead {
                Face::North | Face::South => Face::East,
                _ => Face::South,
            },
        };
        let ends = matches!(
            kind,
            PartKind::Rotor(_)
                | PartKind::Clutch { open: true }
                | PartKind::Freewheel { loose: true }
        );
        // A pump goes on above and below, and anything else stands on the ground.
        let pump = matches!(kind, PartKind::Machine(it) if it.lifts());
        let ends = ends || self.shaft == Shaft::Up && !pump;
        PowerPart::builder()
            .kind(kind)
            .front(front)
            .through(!ends)
            .loss(self.loss)
            .limit(self.limit)
            .build()
    }
}

impl PowerBook {
    pub(super) const DIRECTORY: &'static str = "power";

    /// Read every part once it is known what hands do at each station.
    pub(super) fn load(
        packs: &[PackLoader],
        known: Known<'_>,
        processing: &ProcessBook,
    ) -> Result<Self, ContentError> {
        let mut book = Self::default();
        let files = PackLoader::files(packs, Self::DIRECTORY)?;
        let mut firsts = Vec::with_capacity(files.len());
        for file in &files {
            firsts.push(book.entries.len());
            book.read(file, known, processing)?;
        }
        // The other look of a part can be in a later file.
        for (file, &first) in files.iter().zip(&firsts) {
            book.check_next(file, first, known.blocks)?;
        }
        let ends = firsts.iter().skip(1).copied();
        let ends: Vec<_> = ends.chain([book.entries.len()]).collect();
        for ((file, &first), &end) in files.iter().zip(&firsts).zip(&ends) {
            book.check_care(file, first..end, known, processing)?;
        }
        for ((file, first), end) in files.iter().zip(firsts).zip(ends) {
            book.check_sails(file, first..end, known, processing)?;
        }
        Ok(book)
    }

    /// Require that empty hands take the sails of a windmill off four by four, because storms do
    /// the same.
    fn check_sails(
        &self,
        file: &PackFile<'_>,
        range: Range<usize>,
        Known { blocks, items, .. }: Known<'_>,
        processing: &ProcessBook,
    ) -> Result<(), ContentError> {
        let own = self.entries.get(range).unwrap_or_default();
        for it in own.iter().filter(|it| it.mends.is_none()) {
            let PartKind::Rotor(mill) = it.part.kind else {
                continue;
            };
            let bare = processing.find(it.block, None, items);
            let bare = bare.and_then(|way| way.next(it.block, blocks));
            let bare = bare.and_then(|bare| self.part(bare));
            let fits = bare.is_some_and(|bare| {
                matches!(bare.kind, PartKind::Rotor(_))
                    && bare.front == it.part.front
                    && mill.sails.checked_sub(4) == Some(bare.kind.sails())
            });
            file.check([(
                mill.sails == 0 || fits,
                "windmill.sails",
                "expected some processing that takes four sails off with empty hands",
            )])?;
        }
        Ok(())
    }

    /// Require that whatever wears or gets below snow is still the same thing, and that hands
    /// bring it back. Remember how it was before that.
    fn check_care(
        &mut self,
        file: &PackFile<'_>,
        range: Range<usize>,
        Known { blocks, .. }: Known<'_>,
        processing: &ProcessBook,
    ) -> Result<(), ContentError> {
        let drops = |id| blocks.def(id).map(|def| &def.mining.drops);
        let own = self.entries.get(range).unwrap_or_default();
        let own = own.iter().map(|it| (it.block, it.part, it.wears, it.snows));
        for (block, part, wears, snows) in own.collect::<Vec<_>>() {
            let worn = wears.map(|it| it.into);
            file.check([(
                snows.is_none()
                    || worn != snows && matches!(part.kind, PartKind::Rotor(_)),
                "snows",
                "expected this only for a windmill, and another look than a worn one",
            )])?;
            for (key, into) in [("wears.into", worn), ("snows", snows)] {
                let Some(into) = into else { continue };
                let ways = processing.at(into);
                // Hands alone sweep snow and mud off, and everything else takes some material.
                let bare = match part.kind {
                    PartKind::Rotor(_) => key == "snows",
                    PartKind::Wheel(_) => true,
                    _ => false,
                };
                let ways =
                    ways.filter(|it| it.next(into, blocks) == Some(block));
                let ways: Vec<_> = ways.map(|it| it.input.is_none()).collect();
                let back =
                    !ways.is_empty() && ways.iter().all(|it| *it == bare);
                let mut others = self.entries.iter_mut();
                let other = others.find(|it| it.block == into);
                let other = other.filter(|it| {
                    it.block != block
                        && it.part.is_same_piece(&part)
                        && it.part.limit == part.limit
                        && it.part.kind.sails() == part.kind.sails()
                        && drops(into) == drops(block)
                        && it.mends.is_none_or(|it| it == block)
                        // Nothing gets any better by itself.
                        && it.wears.is_none()
                        && it.snows.is_none()
                });
                let Some(other) = other else {
                    let reason = "expected another look of the same part, and of no other one";
                    return Err(file.invalid(key, reason));
                };
                other.mends = Some(block);
                let reason = "expected some processing that turns it back";
                file.check([(back, key, reason)])?;
            }
        }
        Ok(())
    }

    /// Require that whatever changes stays the same piece with the same drops, and comes back
    /// to where it began.
    fn check_next(
        &self,
        file: &PackFile<'_>,
        first: usize,
        blocks: &BlockRegistry,
    ) -> Result<(), ContentError> {
        let drops =
            |it: &Powered| blocks.def(it.block).map(|it| &it.mining.drops);
        /// More gears than this are a mistake.
        const MOST: usize = 8;
        let Some(entry) = self.entries.get(first) else {
            return Ok(());
        };
        let stuck = entry.next.is_none() && entry.part.kind.is_automatic();
        let mut at = entry;
        let mut changes = true;
        for _ in 0..MOST {
            let Some(next) = at.next else { break };
            let Some(other) = self.entry(next) else {
                changes = false;
                break;
            };
            changes &= at.part.turns_into(&other.part);
            changes &= drops(at) == drops(other);
            at = other;
            if at.block == entry.block {
                break;
            }
        }
        file.check([(
            changes && at.block == entry.block && !stuck,
            "next",
            "expected other states of the same gearbox, hammer, pump, freewheel or storm brake, one after the other in a circle",
        )])
    }

    /// Add every look of one part.
    fn read(
        &mut self,
        file: &PackFile<'_>,
        known: Known<'_>,
        processing: &ProcessBook,
    ) -> Result<(), ContentError> {
        let raw: PowerFile = file.read()?;
        let blocks = known.blocks;
        let kind = raw.kind(file, known)?;
        file.check([
            (
                !raw.blocks.is_empty(),
                "blocks",
                "expected at least one block",
            ),
            (
                (0. ..0.5).contains(&raw.loss),
                "loss",
                "expected a share below one half",
            ),
            (
                raw.limit.is_none_or(|it| it.is_finite() && it > 0.),
                "limit",
                "expected a torque above zero",
            ),
            (
                raw.wears
                    .as_ref()
                    .is_none_or(|it| (1..=1000).contains(&it.days)),
                "wears.days",
                "expected 1 to 1000 days",
            ),
        ])?;
        let slide = raw.slide.as_ref();
        let [model, arm, slid, stream] = [
            ("model", raw.model.as_ref()),
            ("arm", raw.arm.as_ref()),
            ("slide.model", slide.map(|it| &it.model)),
            ("stream", raw.stream.as_ref()),
        ]
        .map(|(key, name)| {
            name.map(|name| {
                let file = file.model(key, name)?;
                BlockModel::load(&file, ModelLimits::MOVING).map(Arc::new)
            })
            .transpose()
        });
        let (model, arm, stream) = (model?, arm?, stream?);
        let slide = slid?.zip(slide).map(|(model, it)| Slide {
            model,
            reach: it.reach / 16.,
            pair: it.pair,
        });
        file.check([(
            raw.slide
                .as_ref()
                .is_none_or(|it| (0.1..=16.).contains(&it.reach)),
            "slide.reach",
            "expected 0.1 to 16 pixels",
        )])?;
        file.check([(
            stream.is_none() || raw.water_wheel.is_some(),
            "stream",
            "expected this only for a water wheel",
        )])?;
        let mut scrap = Vec::with_capacity(raw.scrap.len());
        for (index, output) in raw.scrap.iter().enumerate() {
            let key = format!("scrap[{index}]");
            let recipes = RecipeLoader {
                file,
                items: known.items,
            };
            scrap.push(recipes.output(output, &key)?);
        }
        for (index, name) in raw.blocks.iter().enumerate() {
            let key = format!("blocks[{index}]");
            let id = file.block(key.clone(), name, blocks)?;
            let state = blocks.def(id).and_then(|def| def.state.as_ref());
            let looks = state.map(|state| state.looks.to_vec());
            let looks = looks.filter(|looks| !looks.is_empty());
            let looks = looks.unwrap_or_else(|| vec![id]);
            let count = looks.len();
            // Every look of a block turns into the one of the other that faces the same way.
            let other = |key: &str, name: Option<&String>| {
                let id = name.map(|it| file.block(key, it, blocks));
                let looks = id.transpose()?.map(|id| {
                    let state =
                        blocks.def(id).and_then(|def| def.state.as_ref());
                    let looks = state.map(|state| state.looks.to_vec());
                    let looks = looks.filter(|looks| !looks.is_empty());
                    looks.unwrap_or_else(|| vec![id])
                });
                let fits = looks.as_ref().is_none_or(|it| {
                    it.len() == count && raw.blocks.len() == 1
                });
                let reason = "expected a single block that faces as many ways as this one";
                file.check([(fits, key, reason)])?;
                Ok::<_, ContentError>(looks.unwrap_or_default())
            };
            let next = other("next", raw.next.as_ref())?;
            let worn = raw.wears.as_ref().map(|it| &it.into);
            let worn = other("wears.into", worn)?;
            let snowy = other("snows", raw.snows.as_ref())?;
            for (look, block) in looks.into_iter().enumerate() {
                let Some(def) = blocks.def(block) else {
                    continue;
                };
                file.check([
                    (
                        self.part(block).is_none(),
                        &key,
                        "another file already tells how this block turns",
                    ),
                    (
                        raw.shaft != Shaft::Side || def.facing().is_some(),
                        &key,
                        "only a block with a facing has sides",
                    ),
                    (
                        def.facing().is_some()
                            || !matches!(
                                kind,
                                PartKind::Machine(Machine {
                                    task: Task::Blow,
                                    ..
                                })
                            ),
                        &key,
                        "expected a facing for bellows, which blow ahead",
                    ),
                    (
                        !matches!(kind, PartKind::Wheel(_))
                            || raw.shaft != Shaft::Up && def.facing().is_some(),
                        &key,
                        "expected a level shaft for a water wheel",
                    ),
                    (
                        !matches!(kind, PartKind::Machine(it) if it.lifts())
                            || raw.part(kind, def).front == Face::Up,
                        &key,
                        "expected an upright shaft for a pump",
                    ),
                ])?;
                let beats = matches!(
                    kind,
                    PartKind::Machine(Machine {
                        task: Task::Beats { .. },
                        ..
                    })
                );
                file.check([(
                    raw.arm.is_some() == beats
                        && (!beats || def.facing().is_some()),
                    "arm",
                    "expected the hammer of a machine with cams and a facing",
                )])?;
                file.check([(
                    !matches!(kind, PartKind::Machine(it) if it.lifts())
                        || def.container.is_none(),
                    &key,
                    "expected no container for a pump, which changes by itself",
                )])?;
                if let PartKind::Machine(machine) = &kind
                    && machine.station().is_some()
                {
                    let sorted =
                        def.container.filter(|it| it.sections.is_some());
                    let layout = sorted.ok_or_else(|| {
                        let reason = "expected a container with two sections for a machine";
                        file.invalid(&key, reason)
                    })?;
                    machine.check(file, layout, known, processing)?;
                }
                self.push(
                    Powered::builder()
                        .block(block)
                        .first(block == id)
                        .part(raw.part(kind, def))
                        .model(model.clone())
                        .arm(arm.clone())
                        .slide(slide.clone())
                        .stream(stream.clone())
                        .next(next.get(look).copied())
                        .wears(raw.wears.as_ref().and_then(|it| {
                            let into = *worn.get(look)?;
                            Some(Decay {
                                days: it.days,
                                into,
                            })
                        }))
                        .snows(snowy.get(look).copied())
                        .scrap(scrap.clone())
                        .build(),
                );
            }
        }
        Ok(())
    }

    /// Look up a block.
    fn entry(&self, block: BlockId) -> Option<&Powered> {
        self.first_about(block.0)
    }
    /// Tell how a block takes part in a network, if it does.
    pub fn part(&self, block: BlockId) -> Option<&PowerPart> {
        self.entry(block).map(|it| &it.part)
    }

    /// Lend what turns inside a block.
    pub fn model(&self, block: BlockId) -> Option<&Arc<BlockModel>> {
        self.entry(block)?.model.as_ref()
    }

    /// Lend the hammer in front of a block.
    pub fn arm(&self, block: BlockId) -> Option<&Arc<BlockModel>> {
        self.entry(block)?.arm.as_ref()
    }

    /// Lend what a crank moves inside a block.
    pub fn slide(&self, block: BlockId) -> Option<&Slide> {
        self.entry(block)?.slide.as_ref()
    }

    /// Lend the water that falls onto a wheel.
    pub fn stream(&self, block: BlockId) -> Option<&Arc<BlockModel>> {
        self.entry(block)?.stream.as_ref()
    }

    /// Name what a part turns into when it changes, whoever does that.
    pub fn next(&self, block: BlockId) -> Option<BlockId> {
        self.entry(block)?.next
    }

    /// Name what a part turns into when somebody changes its gear or its cams.
    pub fn shifted(&self, block: BlockId) -> Option<BlockId> {
        let entry = self.entry(block)?;
        entry.next.filter(|_| !entry.part.kind.is_automatic())
    }

    /// Tell what becomes of a part that nobody looks after.
    pub fn wears(&self, block: BlockId) -> Option<Decay> {
        self.entry(block)?.wears
    }

    /// Name the same part as good as new, if this one is worn, dirty or below snow.
    pub fn mended(&self, block: BlockId) -> Option<BlockId> {
        self.entry(block)?.mends
    }

    /// Name the same part with snow on it.
    pub fn snowy(&self, block: BlockId) -> Option<BlockId> {
        self.entry(block)?.snows
    }

    /// Tell whether there is snow on this part.
    pub fn is_snowy(&self, block: BlockId) -> bool {
        let bare = self.mended(block);
        bare.is_some_and(|bare| self.snowy(bare) == Some(block))
    }

    /// List what is left of a part that breaks, or nothing if it stays whole.
    pub fn scrap(&self, block: BlockId) -> &[(ItemId, u16)] {
        self.entry(block).map_or(&[], |it| &it.scrap)
    }

    /// List all blocks with something that moves, once for each model.
    pub fn models(&self) -> impl Iterator<Item = (BlockId, &Arc<BlockModel>)> {
        let entries = self.all().iter();
        entries.flat_map(|it| {
            let slide = it.slide.as_ref().map(|it| &it.model);
            let models = it.model.iter().chain(&it.arm).chain(slide);
            let models = models.chain(&it.stream);
            models.map(|model| (it.block, model))
        })
    }

    /// Tell what a machine does, whichever way it stands.
    pub fn machine(&self, block: BlockId) -> Option<&Machine> {
        match &self.part(block)?.kind {
            PartKind::Machine(machine) => Some(machine),
            _ => None,
        }
    }

    /// List the hammers that beat blooms of a metal, each of them only once.
    pub(super) fn hammers_for(
        &self,
        metal: &Metal,
    ) -> impl Iterator<Item = BlockId> {
        let entries = self.all().iter().filter(|it| it.first);
        entries.filter_map(|it| match it.part.kind {
            PartKind::Machine(Machine {
                task: Task::Beats { tier, .. },
                ..
            }) => metal.yields_to(tier).then_some(it.block),
            _ => None,
        })
    }

    /// List the machines that do some work of hands by themselves, each of them only once.
    pub fn machines_for(
        &self,
        process: &Process,
    ) -> impl Iterator<Item = (BlockId, &Machine)> {
        let entries = self.all().iter().filter(|it| it.first);
        entries.filter_map(move |it| match &it.part.kind {
            PartKind::Machine(machine) => {
                machine.does(process).then_some((it.block, machine))
            },
            _ => None,
        })
    }
}

impl Quotable for PowerPart {
    /// Tell how gears and bare shafts work.
    fn rule(field: &str) -> Option<f64> {
        Some(match field {
            "ratio" => Self::RATIO.into(),
            "span" => Self::SPAN.into(),
            "storm" => Windmill::STORM.into(),
            "lift" => Machine::LIFT.into(),
            "pool" => Machine::POOL as f64,
            "cell" => Machine::CELL.into(),
            "lull" => Machine::LULL.into(),
            "snowed" => Windmill::SNOWED,
            "greased" => Self::GREASED as f64,
            "thaw" => Self::percent(WaterSite::SEASONS[0]),
            "drought" => Self::percent(WaterSite::SEASONS[1]),
            "lake" => Race::LAKE as f64,
            "apart" => Windmill::APART,
            "view" => WindSite::VIEW.into(),
            "shift" => Self::SHIFT.into(),
            "calm" => Windmill::CALM.into(),
            "jerk" => Self::percent(PowerNetwork::JERK),
            _ => return None,
        })
    }

    /// Tell the numbers of this very part.
    fn quote(&self, field: &str) -> Option<String> {
        match (field, self.kind) {
            ("limit", _) => self.limit.map(|it| it.to_string()),
            ("loss", _) => Some(Self::percent(self.loss).to_string()),
            ("over", PartKind::Wheel(wheel)) => Some(wheel.over_kw.to_string()),
            ("under", PartKind::Wheel(wheel)) => {
                Some(wheel.under_kw.to_string())
            },
            // Players know a gear by the larger number.
            ("ratio", PartKind::Gearbox { ratio }) => {
                let round = (ratio.max(1. / ratio) * 10.).round() / 10.;
                Some(round.to_string())
            },
            ("gear", _) => self.gear(),
            ("sails", PartKind::Rotor(mill)) => Some(mill.sails.to_string()),
            ("power", PartKind::Rotor(mill)) => {
                Some((mill.sail_kw * f32::from(mill.sails)).to_string())
            },
            (_, PartKind::Machine(machine)) => machine.quote(field),
            _ => None,
        }
    }
}
