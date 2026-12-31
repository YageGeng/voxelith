//! Reject the first field of a block file that contradicts another one.
use super::{
    Block, CraftFile, PartnerSide, PlantFile, RegrowthFile, StateFile,
    SupportFile, SupportSide,
};
use crate::{
    Bar, Barrel, BlockShape, Container, ContentError, Conveyor, Duct, Facing,
    Furniture, Metal, RenderLayer, ShapeBox, ToolKind, VoxelLayer, WaterUse,
    Work,
    content::{pack::PackFile, variants::Template},
    shape::ShapeFile,
};

impl Block {
    /// Reject the first field that contradicts another one.
    pub(super) fn check(
        &self,
        code: &str,
        file: &PackFile<'_>,
    ) -> Result<(), ContentError> {
        if let Some(plant) = &self.plant {
            plant.check(file)?;
        }
        if let Some(container) = &self.container {
            Container::from(container).check(file)?;
        }
        if let Some(state) = &self.state {
            state.check(file)?;
        }
        if let Some(craft) = &self.craft {
            craft.check(file)?;
        }
        self.check_flat(file)?;
        // Every group can blame the others, so their order decides who gets named.
        self.check_craft(file)?;
        self.check_looks(code, file)?;
        self.check_cell(file)
    }

    /// Check the fields that every block has.
    fn check_flat(&self, file: &PackFile<'_>) -> Result<(), ContentError> {
        let shape = self.shape.as_ref().map(|file| &file.shape);
        let becomes = self.becomes.as_ref();
        file.check([
            // Undeclared variants and escaped markers survive the text substitution.
            (
                ![Self::VARIANT, Self::ROCK]
                    .iter()
                    .any(|it| self.code.contains(it)),
                "code",
                "unexpanded {variant} or {rock}: declare variants or rocks and write the placeholder literally",
            ),
            // The box of a plant is only for picking.
            (
                !(self.solid && shape.is_some_and(BlockShape::is_plant)),
                "solid",
                "a plant cannot be solid",
            ),
            (
                !(self.climbable && self.solid),
                "climbable",
                "nobody can get into a solid block",
            ),
            (
                !matches!(
                    self.support,
                    Some(SupportFile::Side(
                        SupportSide::Wall | SupportSide::Hang
                    ))
                ) || self.state.as_ref().is_some_and(|state| state.facing),
                "support",
                "only a block with a facing has a wall behind it",
            ),
            (
                (0.0..=1.0).contains(&self.insulation),
                "insulation",
                "expected 0 to 1",
            ),
            (
                self.pace.is_none_or(|it| {
                    self.solid && (0.5..=2.).contains(&it)
                }),
                "pace",
                "expected 0.5 to 2 for solid ground",
            ),
            // Ignition tools and weapons must never become valid mining tools.
            (
                self.tool.is_none_or(ToolKind::mines),
                "tool",
                "this kind of tool cannot mine blocks",
            ),
            // A required tier must identify the tool that unlocks this block.
            (
                self.tier == 0 || self.tool.is_some(),
                "tier",
                "a positive tier requires a tool",
            ),
            (
                self.hardness.is_finite(),
                "hardness",
                "expected finite seconds",
            ),
            (
                self.fog.is_none() || self.fluid,
                "fog",
                "only a fluid can surround the eyes",
            ),
            (
                becomes.is_none_or(RegrowthFile::lasts),
                "becomes.days",
                RegrowthFile::DAYS,
            ),
            (
                becomes.is_none_or(|it| it.withers_into.is_none()),
                "becomes.withers_into",
                "only a cutting depends on the climate",
            ),
            // A cell remembers only one time.
            (
                becomes.is_none()
                    || self.plant.is_none()
                        && !shape.is_some_and(BlockShape::is_plant),
                "becomes",
                "a plant regrows instead",
            ),
        ])
    }

    /// Tell whether players shape the block out of a lump.
    fn is_blank(&self) -> bool {
        self.craft
            .as_ref()
            .is_some_and(|craft| craft.work.is_some())
    }

    /// Tell how high the soil of the block is.
    fn soil(&self) -> Option<u8> {
        self.craft.as_ref()?.soil
    }

    /// Tell whether metal has room on the block, right in the middle of its top.
    fn has_working_face(&self) -> bool {
        self.declared().is_some_and(|shape| {
            let BlockShape::Boxes(_) = shape else {
                return false;
            };
            let boxes = shape.boxes();
            let top = boxes.iter().map(|part| part.max[1]).max();
            // The highest layer of metal still belongs to the cell.
            let room = VoxelLayer::SIZE - Bar::HEIGHT as u8;
            top.is_some_and(|top| {
                top <= room
                    && Bar::columns().all(|at| {
                        let [x, y, z] = Bar::voxel(top, at, 1).min;
                        boxes.iter().any(|&ShapeBox { min, max }| {
                            max[1] == y
                                && (min[0]..max[0]).contains(&x)
                                && (min[2]..max[2]).contains(&z)
                        })
                    })
            })
        })
    }

    /// Tell what the file says about the shape. An omitted one is a cube, but for a blank
    /// of stone.
    fn declared(&self) -> Option<&BlockShape> {
        self.shape.as_ref().map(|file| &file.shape)
    }

    /// Check what players make of the block, or on it, against its shape and its looks.
    fn check_craft(&self, file: &PackFile<'_>) -> Result<(), ContentError> {
        let craft = self.craft.as_ref();
        let work = craft.and_then(|craft| craft.work);
        let state = self.state.as_ref();
        let (blank, shape) = (self.is_blank(), self.declared());
        file.check([
            (
                work != Some(Work::Knapping) || shape.is_none(),
                "shape",
                "a stone blank is always a flat plate",
            ),
            // They show the lump until a player chooses what to make of it.
            (
                work != Some(Work::Clay)
                    || shape.is_some_and(|shape| {
                        matches!(shape, BlockShape::Boxes(_))
                            && !shape.is_full()
                            && shape.collision_boxes().next().is_some()
                    }),
                "shape",
                "a clay blank needs boxes to aim at that do not fill its cell",
            ),
            // The client draws the voxels of a blank itself, in the world and opaque.
            (
                !blank || self.no_item,
                "no_item",
                "a blank cannot be an item",
            ),
            (
                !blank || self.render == RenderLayer::Opaque && !self.fluid,
                "render",
                "a blank is always opaque",
            ),
            // The client draws the metal on top, which lies the same way on every anvil.
            (
                craft.and_then(|craft| craft.anvil).is_none()
                    || self.solid
                        && !self.fluid
                        && !blank
                        && self.container.is_none()
                        && self.has_working_face()
                        && state.is_none_or(|it| {
                            !it.facing && it.furniture.is_none()
                        }),
                "craft.anvil",
                "expected solid boxes with a flat top of 16 by 8 pixels in the middle, no higher than 13",
            ),
            // Crops stand on this block and take from it.
            (
                craft.and_then(|craft| craft.fertility).is_none()
                    || self.solid
                        && !self.fluid
                        && !self.hangs()
                        && !blank
                        && self.soil().is_none()
                        && self.container.is_none()
                        && state.and_then(|it| it.furniture).is_none(),
                "craft.fertility",
                "only solid ground can be farmland",
            ),
            (
                craft.and_then(|craft| craft.barrel).is_none_or(|liters| {
                    (1..=Barrel::MOST).contains(&liters)
                        && self.solid
                        && !self.fluid
                        && self.water == WaterUse::Displaces
                        && craft.is_some_and(|craft| craft.duct.is_none())
                        && self.container.is_none()
                        // Another look is another block, and nothing stays in there.
                        && state.is_none_or(|it| {
                            it.toggles.is_none() && it.connects.is_none()
                        })
                }),
                "craft.barrel",
                "expected 1 to 50 liters in a solid block that is nothing else, always looks the same, and keeps water out",
            ),
            (
                craft.and_then(|craft| craft.bellows).is_none_or(|bellows| {
                    bellows.is_valid() && state.is_some_and(|it| it.facing)
                }),
                "craft.bellows",
                "expected minutes that add up, and a side that points at the forge",
            ),
            // A tap runs out of the barrel that it faces.
            (
                craft.and_then(|craft| craft.duct).is_none_or(|duct| {
                    let tap = matches!(duct, Duct::Tap | Duct::OpenTap);
                    tap == state.is_some_and(|it| it.facing)
                        && !self.fluid
                        && self.water == WaterUse::Displaces
                }),
                "craft.duct",
                "expected a facing for a tap, and for nothing else, and no water around it",
            ),
            // A hopper stores what it passes on, and a chute only points the way.
            (
                craft.and_then(|craft| craft.conveys).is_none_or(|part| {
                    let hopper = part == Conveyor::Hopper;
                    let facing = state.is_some_and(|it| it.facing);
                    let holds = self.container.as_ref();
                    let plain = holds.is_none_or(|it| {
                        it.sections.is_none() && !Container::from(it).carried
                    });
                    hopper == holds.is_some()
                        && plain
                        && hopper != facing
                        && !self.fluid
                        && self.water == WaterUse::Displaces
                        && craft.is_some_and(|craft| craft.duct.is_none())
                }),
                "craft.conveys",
                "expected a plain container for a hopper, a facing without one for a chute, and no liquid",
            ),
        ])
    }

    /// Check the directions, arms and tops of the block against its shape and its models.
    fn check_looks(
        &self,
        code: &str,
        file: &PackFile<'_>,
    ) -> Result<(), ContentError> {
        let tips = self.plant.as_ref().map_or(0, |plant| plant.tips.len());
        let state = self.state.as_ref();
        let arms = state.and_then(|state| state.arms.as_ref());
        let ends = state.and_then(|state| state.ends.as_ref());
        let sides = arms.or(ends);
        let shape = self.declared();
        file.check([
            (
                tips == 0 || self.stacks(code),
                "plant.tips",
                "only a plant that supports itself has a top",
            ),
            (
                tips == 0 || tips == self.models.len(),
                "plant.tips",
                "expected one top for each model",
            ),
            // Nothing else about a block follows its direction.
            (
                !state.is_some_and(|state| state.facing)
                    || shape.is_none_or(|shape| {
                        matches!(shape, BlockShape::Cube | BlockShape::Boxes(_))
                    }) && sides.is_none()
                        && !self.random_rotation
                        && self.overlay.is_none()
                        && self.particles.is_empty()
                        && !self.fluid
                        && self.soil().is_none()
                        && !self.is_blank(),
                "state.facing",
                "only plain boxes and models can turn",
            ),
            (
                sides.is_none() || {
                    let boxes = |shape: &BlockShape| match shape {
                        BlockShape::Boxes(_) => Some(shape.boxes().len()),
                        _ => None,
                    };
                    let count = |side: Option<&ShapeFile>| {
                        side.map_or(Some(0), |side| boxes(&side.shape))
                    };
                    // A side has either an arm or an end.
                    let most = count(arms).zip(count(ends));
                    state.is_some_and(|state| state.connects.is_some())
                        && shape.and_then(boxes).zip(most).is_some_and(
                            |(post, (arm, end))| {
                                post + Facing::ALL.len() * arm.max(end)
                                    <= BlockShape::MAX_BOXES
                            },
                        )
                },
                if arms.is_some() { "state.arms" } else { "state.ends" },
                "expected boxes for a block with connects, at most 16 with all four sides",
            ),
        ])
    }

    /// Check what else has room in the cell of the block: items, soil, a plant or water.
    fn check_cell(&self, file: &PackFile<'_>) -> Result<(), ContentError> {
        let shape = self.declared();
        let plant = shape.is_some_and(BlockShape::is_plant);
        let full = shape.is_none_or(BlockShape::is_full);
        let partner = self.state.as_ref().and_then(|it| it.partner.as_ref());
        file.check([
            (
                !self.no_item
                    || !self
                        .container
                        .as_ref()
                        .is_some_and(|it| Container::from(it).carried),
                "no_item",
                "a player can only carry an item",
            ),
            // Thaw and snowfall replace these blocks without looking for contents.
            (
                !self.buries || self.container.is_none(),
                "container",
                "snow and ice come and go, so they cannot store items",
            ),
            // The plant takes the second place in the cell, which water needs as well.
            (
                self.soil().is_none()
                    || !plant
                        && !self.fluid
                        && self.water == WaterUse::Displaces
                        && self.container.is_none()
                        && !self.buries,
                "craft.soil",
                CraftFile::SOIL,
            ),
            // Nothing else fits on the soil, stays there or can be put there.
            (
                !self.potted()
                    || plant
                        && !self.models.is_empty()
                        && partner.is_none()
                        && !self.no_item
                        && !self.hangs()
                        && self.water != WaterUse::Needs
                        && self.light_emission.0 == 0,
                "tags",
                "only the item of a low, dark land plant can be potted",
            ),
            // A full block leaves no room for water, plants hang only in the air, and
            // neither light nor the drawing of blanks sees what stands in the water.
            (
                self.water == WaterUse::Displaces
                    || !full
                        && !self.fluid
                        && !self.hangs()
                        && self.light_emission.0 == 0
                        && !self.is_blank(),
                "water",
                "the block cannot share its cell with water",
            ),
        ])
    }
}

impl RegrowthFile {
    /// Why the days of a change are wrong, whatever changes.
    const DAYS: &str =
        "expected two positive finite numbers, the smaller one first";

    /// Check that the change takes some time and comes to an end.
    fn lasts(&self) -> bool {
        let [min, max] = self.days;
        0. < min && min <= max && max.is_finite()
    }
}

impl PlantFile {
    /// Reject impossible values.
    ///
    /// The fruit is checked along with its references in [`BerryFile::resolve`](crate::content::berries::BerryFile::resolve).
    fn check(&self, file: &PackFile<'_>) -> Result<(), ContentError> {
        let growth = self.regrows.as_ref();
        file.check([(
            growth.is_none_or(RegrowthFile::lasts),
            "plant.regrows.days",
            RegrowthFile::DAYS,
        )])
    }
}

impl StateFile {
    /// Reject the first field that contradicts another one.
    fn check(&self, file: &PackFile<'_>) -> Result<(), ContentError> {
        let ahead = self
            .partner
            .as_ref()
            .is_some_and(|half| half.at == PartnerSide::Front);
        let upright = self.partner.is_some() && !ahead;
        file.check([
            (
                !ahead || self.facing,
                "state.partner.at",
                "only a block with a facing has a front",
            ),
            (
                self.furniture != Some(Furniture::Bed) || ahead,
                "state.furniture",
                "a bed needs its head in front of it",
            ),
            (
                self.bedding == 0.
                    || self.furniture == Some(Furniture::Bed)
                        && (0. ..=30.).contains(&self.bedding),
                "state.bedding",
                "expected up to 30 degrees on the foot of a bed",
            ),
            (
                self.furniture != Some(Furniture::Sign) || self.facing,
                "state.furniture",
                "only a block with a facing has a front to write on",
            ),
            (
                self.furniture != Some(Furniture::Trader)
                    || self.facing && upright,
                "state.furniture",
                "a trader needs a facing and an upper half",
            ),
        ])
    }
}

impl CraftFile {
    /// Why a block cannot have soil, whatever else it has instead.
    const SOIL: &str = "expected a height in 1..=15 inside an ordinary block";

    /// Reject the first field that contradicts another one.
    fn check(&self, file: &PackFile<'_>) -> Result<(), ContentError> {
        file.check([
            (
                self.soil.is_none_or(|height| {
                    (1..16).contains(&height)
                        && self.work.is_none()
                        && self.fires_into.is_none()
                }),
                "craft.soil",
                Self::SOIL,
            ),
            (
                self.fires_at == 0
                    || self.fires_into.is_some()
                        && Metal::DEGREES.contains(&self.fires_at),
                "craft.fires_at",
                "expected 100 to 3000 degrees for something that fires",
            ),
        ])
    }
}
