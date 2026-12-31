//! Fire whatever stands in a walled chamber of bricks, all of it at once: bricks, tiles, pots,
//! lime, glass and cement.
//!
//! Players walk in through the door and set the raw pieces down as blocks. The hearth in the
//! middle of the floor remembers the fire. What stands around it only counts in the moment in
//! which a firing is over.
use glam::{IVec2, IVec3, Vec3Swizzles};
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use crate::{
    BlockId, BlockPos, BlockRegistry, Coal, Content, FireContent, FireEvents,
    GuideWriter, ItemStack, Lighter, MasonryFlaw, Wall, content::Quotable,
    masonry::Masonry,
};

/// Everything that a pack names for such a kiln.
#[derive(Clone, Copy, Debug, PartialEq, TypedBuilder)]
pub struct DomeDef {
    /// The hearth without a fire and with one.
    pub cold: BlockId,
    pub lit: BlockId,
    /// The lower half of the door, shut and open, as it looks to the north.
    pub door: BlockId,
    pub ajar: BlockId,
    pub walls: [Option<Wall>; Wall::GRADES],
    /// How long one firing takes.
    pub hours: f32,
    /// The most fuel in the hearth, in hours.
    pub fuel_hours: f32,
    /// How many times as long as in a forge a piece of coal lasts here.
    pub draft: f32,
}

/// The fire in the hearth. Whatever it bakes stands around it as blocks.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, TypedBuilder,
)]
pub struct Dome {
    #[builder(default)]
    pub fuel_hours: f32,
    /// How hot the coolest coal of this firing burns, in degrees Celsius.
    #[builder(default)]
    pub heat: u16,
    /// How many hours the present firing has had so far. Fine enough to add up the short steps
    /// of the fire without a loss.
    #[builder(default)]
    pub baked: f64,
    /// Whether the walls were whole and the door was shut at the last look.
    #[builder(default)]
    pub whole: bool,
    /// Whether there was anything at the last look that this heat is enough for.
    #[builder(default)]
    pub loaded: bool,
    /// The heat of a firing that is over, until somebody has turned the pieces into what comes
    /// of them and has looked after the walls.
    #[builder(default)]
    pub fired: Option<u16>,
}

/// What stands in the chamber, for a fire of some heat.
#[derive(Clone, Copy, Debug, PartialEq, Eq, TypedBuilder)]
#[builder(field_defaults(default))]
pub struct Chamber {
    /// How many raw pieces it bakes.
    pub ready: u16,
    /// How many of them need more heat, and how much the most modest one asks for.
    pub cool: u16,
    pub needs: Option<u16>,
    /// Some of it is not loaded.
    pub hidden: bool,
}

/// What a click on the hearth depends on, for the server and for the clients.
#[derive(Clone, Copy, Debug, TypedBuilder)]
pub struct DomeView<'a> {
    pub lit: bool,
    pub inside: &'a Dome,
    pub chamber: Chamber,
    #[builder(default)]
    pub flaw: Option<MasonryFlaw>,
}

/// What one click does at the hearth.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DomeAction {
    Light(Lighter),
    /// Lay so many pieces of coal into it.
    AddFuel(u16, Coal),
}

/// Why a click that means the hearth does nothing there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DomeStop {
    Flaw(MasonryFlaw),
    /// Nothing raw stands in the chamber.
    Empty,
    /// Everything in there needs at least so many degrees.
    Cool(u16),
    /// There is no fuel in the hearth.
    Fuel,
    /// No more fuel fits.
    Stoked,
    /// This burns, but it is no coal.
    Wood,
    /// The last firing has to be settled first, which waits for
    /// terrain or for somebody in the way.
    Waiting,
}

impl DomeStop {
    /// Name the text that explains it.
    pub fn key(self) -> &'static str {
        match self {
            // The other furnace has bricks of its own.
            Self::Flaw(MasonryFlaw::Wall(_)) => "dome.wall",
            Self::Flaw(flaw) => flaw.key(),
            Self::Empty => "dome.empty",
            Self::Cool(_) => "dome.cool",
            Self::Fuel => "dome.fuel",
            Self::Stoked => "forge.stoked",
            Self::Wood => "dome.wood",
            Self::Waiting => "dome.done",
        }
    }
}

impl Quotable for DomeDef {
    /// Tell how long a firing takes, how much fits in, and how much the walls suffer.
    fn quote(&self, field: &str) -> Option<String> {
        let breaks = |grade: usize| {
            let wall = self.walls.get(grade)?.as_ref()?;
            Some(GuideWriter::chance(wall.breaks))
        };
        Some(match field {
            "hours" => self.hours.to_string(),
            "fuel" => self.fuel_hours.to_string(),
            "draft" => self.draft.to_string(),
            "walls" => (Self::masonry().len() - 2).to_string(),
            "room" => Self::chamber_cells().count().to_string(),
            // Only stacks stand on stacks. Everything else needs the floor or the hearth.
            "flat" => Self::chamber_cells()
                .filter(|at| at.y == 0 || at.xz() == IVec2::ZERO)
                .count()
                .to_string(),
            "breaks1" => breaks(0)?,
            "breaks2" => breaks(1)?,
            "breaks3" => breaks(2)?,
            "breaks4" => breaks(3)?,
            _ => return None,
        })
    }
}

impl DomeDef {
    /// How far the round wall is from the hearth.
    const RADIUS: i32 = 2;
    /// How many cells high the chamber is. The roof lies on top of it.
    const HEIGHT: i32 = 2;

    /// List all cells of a layer around the middle, out to some distance.
    fn layer(y: i32, reach: i32) -> impl Iterator<Item = IVec3> {
        let row = -reach..=reach;
        row.clone()
            .flat_map(move |z| row.clone().map(move |x| IVec3::new(x, y, z)))
    }

    /// List the cells of the walls and of the roof, with those of a door on every side. The
    /// corners stay open, which makes it round.
    fn masonry() -> Vec<IVec3> {
        let edge = |at: &IVec3| {
            let [x, z] = [at.x, at.z].map(|it| it.abs() == Self::RADIUS);
            x != z
        };
        let ring = (0..Self::HEIGHT)
            .flat_map(|y| Self::layer(y, Self::RADIUS))
            .filter(edge);
        ring.chain(Self::layer(Self::HEIGHT, Self::RADIUS - 1))
            .collect()
    }

    /// List the cells in which something can stand.
    fn chamber_cells() -> impl Iterator<Item = IVec3> {
        let floors = 0..Self::HEIGHT;
        floors
            .flat_map(|y| Self::layer(y, Self::RADIUS - 1))
            .filter(|&at| at != IVec3::ZERO)
    }

    /// Tell whether a block is the hearth, with a fire or without.
    pub fn is_hearth(&self, block: BlockId) -> bool {
        [self.cold, self.lit].contains(&block)
    }

    /// Tell whether a change from or to this kind of block can make a kiln whole or break it.
    pub fn matters(&self, kind: BlockId) -> bool {
        [self.cold, self.lit, self.door, self.ajar].contains(&kind)
            || Wall::of(&self.walls, kind).is_some()
    }

    /// Tell whether a kiln needs a block somewhere.
    pub fn is_part(&self, block: BlockId) -> bool {
        [self.cold, self.door].contains(&block)
            || Wall::of(&self.walls, block).is_some()
    }

    /// List every place of a hearth whose kiln has something to do with this cell.
    pub fn hearths_around(part: BlockPos) -> impl Iterator<Item = BlockPos> {
        let steps = Self::masonry().into_iter().chain(Self::chamber_cells());
        steps
            .chain([IVec3::ZERO])
            .map(move |step| BlockPos(part.0 - step))
    }

    /// List the places of all walls and of the door around a hearth.
    pub fn walls_around(hearth: BlockPos) -> impl Iterator<Item = BlockPos> {
        let cells = Self::masonry().into_iter();
        cells.map(move |at| BlockPos(hearth.0 + at))
    }

    /// List the places around a hearth in which something can stand.
    pub fn chamber_around(hearth: BlockPos) -> impl Iterator<Item = BlockPos> {
        Self::chamber_cells().map(move |at| BlockPos(hearth.0 + at))
    }

    /// Look for the first thing that is wrong with the kiln around a hearth, see
    /// [`Masonry::flaw`].
    pub fn flaw(
        &self,
        hearth: BlockPos,
        blocks: &BlockRegistry,
        block: impl Fn(BlockPos) -> Option<BlockId>,
    ) -> Option<Result<(), MasonryFlaw>> {
        let cells = Self::masonry();
        let masonry = Masonry::builder()
            .cells(&cells)
            .reach(Self::RADIUS)
            .doors([self.door, self.ajar])
            .blocks(blocks)
            .build();
        let stands = |block| Wall::of(&self.walls, block).is_some();
        let at = |step| Masonry::cell(hearth, step, &block);
        masonry.flaw(false, at, stands)
    }

    /// Count what stands in the chamber around a hearth, for a fire of some heat.
    pub fn chamber(
        hearth: BlockPos,
        heat: u16,
        blocks: &BlockRegistry,
        block: impl Fn(BlockPos) -> Option<BlockId>,
    ) -> Chamber {
        let mut chamber = Chamber::builder().build();
        for at in Self::chamber_around(hearth) {
            let Some(block) = block(at) else {
                chamber.hidden = true;
                continue;
            };
            let raw = blocks.def(block).and_then(|def| def.fires());
            match raw {
                Some((_, needs)) if needs <= heat => chamber.ready += 1,
                Some((_, needs)) => {
                    chamber.cool += 1;
                    let least = chamber.needs.unwrap_or(needs);
                    chamber.needs = Some(least.min(needs));
                },
                None => {},
            }
        }
        chamber
    }

    /// Tell how long one piece of coal burns in the hearth.
    pub fn lasts(&self, coal: Coal) -> f32 {
        coal.hours * self.draft
    }
}

impl Dome {
    /// Forgive the rounding of many short steps.
    const SLACK: f64 = 1e-5;

    /// Tell how many hours the present firing still takes.
    pub fn left(&self, def: &DomeDef) -> f64 {
        (f64::from(def.hours) - self.baked).max(0.)
    }

    /// Lay some coal into the hearth. The coolest piece sets the heat of the whole firing, but
    /// a better fire after a dead one begins a new one.
    pub fn stoke(&mut self, def: &DomeDef, coal: Coal, count: u16) {
        let burns = coal.embers.burns;
        if self.fuel_hours <= 0. && (burns > self.heat || self.baked <= 0.) {
            self.heat = burns;
            self.baked = 0.;
        }
        self.heat = self.heat.min(burns);
        self.fuel_hours += def.lasts(coal) * f32::from(count);
    }

    /// Note what somebody has just seen around the hearth. Whatever nobody sees stays as it was.
    /// Tells whether that is any news.
    pub fn look(
        &mut self,
        flaw: Option<Result<(), MasonryFlaw>>,
        chamber: Chamber,
    ) -> bool {
        let before = *self;
        if let Some(found) = flaw {
            self.whole = found.is_ok();
        }
        if !chamber.hidden || chamber.ready > 0 {
            self.loaded = chamber.ready > 0;
        }
        *self != before
    }

    /// Burn the coal for some hours, and bake for as long as that lasts. No heat stays between
    /// broken walls, and none counts before the last firing is settled.
    pub(crate) fn burn(&mut self, hours: f32, content: &Content) -> FireEvents {
        let spent = FireEvents::spend(&mut self.fuel_hours, hours);
        let went_out = self.fuel_hours <= 0.;
        let def = content.fire.and_then(|fire| fire.dome);
        let bakes = self.whole && self.loaded && self.fired.is_none();
        let mut cooked = false;
        if let Some(def) = def.filter(|_| bakes) {
            self.baked += spent;
            cooked = self.baked + Self::SLACK >= f64::from(def.hours);
            if cooked {
                self.fired = Some(self.heat);
                self.baked = 0.;
                self.loaded = false;
            }
        }
        FireEvents { went_out, cooked }
    }

    /// Drop whatever no player sees, so that a replica of it changes only once in a minute.
    pub fn rounded(self) -> Self {
        Self {
            fuel_hours: 0.,
            baked: (self.baked * 60.).floor() / 60.,
            ..self
        }
    }

    /// Keep the clock of an older replica as long as nothing else has changed, so that it waits
    /// for the next minute of the fuel. A firing that begins anew is something else.
    pub fn steadied(self, old: &Self) -> Self {
        let mut same = self;
        same.baked = old.baked;
        let goes_on = self.baked >= old.baked && same == *old;
        if goes_on { same } else { self }
    }

    /// Refuse numbers that no kiln reaches, before a save is trusted.
    pub(crate) fn is_valid(&self) -> bool {
        let time = |hours: f64| hours.is_finite() && hours >= 0.;
        time(self.fuel_hours.into()) && time(self.baked)
    }
}

impl FireContent {
    /// Decide what a click does at the hearth, by the same rule on both ends. Without an answer
    /// the hand is there for something else.
    pub fn work_dome(
        &self,
        view: DomeView<'_>,
        held: Option<&ItemStack>,
        content: &Content,
    ) -> Option<Result<DomeAction, DomeStop>> {
        let def = self.dome.as_ref()?;
        let DomeView {
            lit,
            inside,
            chamber,
            flaw,
        } = view;
        let held = held.filter(|it| it.count > 0)?;
        let item = content.items.def(held.item)?;
        if !lit && let Some(lighter) = self.lighter(held, &content.items) {
            let flaw = flaw.filter(|&it| it != MasonryFlaw::Ajar);
            return Some(match (flaw, chamber.needs) {
                _ if inside.fired.is_some() => Err(DomeStop::Waiting),
                (Some(flaw), _) => Err(DomeStop::Flaw(flaw)),
                _ if inside.fuel_hours <= 0. => Err(DomeStop::Fuel),
                _ if chamber.ready > 0 => Ok(DomeAction::Light(lighter)),
                (_, Some(needs)) => Err(DomeStop::Cool(needs)),
                _ => Err(DomeStop::Empty),
            });
        }
        let Some(coal) = item.coal else {
            // Whoever brings wood mistakes it for a fire pit.
            return item.fuel_hours.map(|_| Err(DomeStop::Wood));
        };
        let free = (def.fuel_hours - inside.fuel_hours).max(0.);
        #[expect(clippy::cast_sign_loss, reason = "there is no negative room")]
        let room = (free / def.lasts(coal)) as u16;
        let count = held.count.min(room);
        Some(if count == 0 {
            Err(DomeStop::Stoked)
        } else {
            Ok(DomeAction::AddFuel(count, coal))
        })
    }
}
