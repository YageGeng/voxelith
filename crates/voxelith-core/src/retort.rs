//! Bake things for days in a closed casket between walls of refractory bricks: iron with carbon,
//! which becomes blister steel, and coal, which becomes coke.
//!
//! The whole furnace fills three by three by three cells. Everything that it remembers belongs
//! to the grate in the middle of its ground, below the casket.
use glam::IVec3;
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use crate::{
    BlockDef, BlockId, BlockPos, BlockRegistry, Coal, Content, Facing,
    FireContent, FireEvents, GuideWriter, Hot, Ingredient, ItemId, ItemStack,
    Lighter, content::Quotable,
};

/// Everything that a pack names for such a furnace.
#[derive(Clone, Copy, Debug, PartialEq, TypedBuilder)]
pub struct RetortDef {
    /// The grate without a fire and with one.
    pub cold: BlockId,
    pub lit: BlockId,
    /// Stands on the grate.
    pub casket: BlockId,
    /// The lower half of the door, shut and open, as it looks to the north.
    pub door: BlockId,
    pub ajar: BlockId,
    pub walls: [Option<Wall>; RetortDef::GRADES],
    /// What the heat leaves of a wall that breaks.
    pub cracked: BlockId,
    /// Closes the casket.
    pub seal: ItemId,
    /// What turns iron into steel.
    pub carbon: Ingredient,
    pub charges: [Option<Charge>; RetortDef::CHARGES],
    /// The most pieces of one kind in the casket.
    pub batch: u16,
    /// The most fuel on the grate, in hours.
    pub fuel_hours: f32,
    /// How many times as long as in a forge a piece of coal lasts here.
    pub draft: f32,
    /// Coal has to burn at least so hot in a crucible, in degrees Celsius.
    pub needs: u16,
    /// How hot metal in the casket is.
    pub degrees: u16,
}

/// One grade of refractory bricks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wall {
    pub block: BlockId,
    /// How likely each block breaks in one long firing.
    pub breaks: f32,
}

/// Something to bake, always in whole batches.
#[derive(Clone, Copy, Debug, PartialEq, TypedBuilder)]
pub struct Charge {
    pub input: (ItemId, u16),
    /// The pieces of carbon for each batch.
    #[builder(default)]
    pub carbon: u16,
    pub output: (ItemId, u16),
    pub hours: f32,
    /// How hard it is on the walls, next to the longest firing.
    pub wear: f32,
    /// Whether what comes of it keeps its heat, as metal does.
    #[builder(default)]
    pub glows: bool,
}

/// The fire and the casket over it.
#[derive(
    Clone, Copy, Debug, PartialEq, Serialize, Deserialize, TypedBuilder,
)]
pub struct Retort<S = ItemStack> {
    #[builder(default)]
    pub fuel_hours: f32,
    /// What bakes in the casket, or what has come of it.
    #[builder(default)]
    pub goods: Option<S>,
    #[builder(default)]
    pub carbon: Option<S>,
    /// Whether clay closes the casket.
    #[builder(default)]
    pub sealed: bool,
    /// How many hours it has been in the heat. Fine enough to add up the short steps of the
    /// fire without a loss.
    #[builder(default)]
    pub baked: f64,
    /// Whether the walls were whole and the door was shut at the last look.
    #[builder(default)]
    pub whole: bool,
    /// How hard firings were on the walls that nobody has looked at since.
    #[builder(default)]
    pub worn: f32,
    /// The hour up to which it has burnt, from which on metal cools down.
    #[builder(default)]
    pub at: f64,
}

/// What is wrong with the furnace around a grate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetortFlaw {
    /// No casket stands on the grate.
    Casket,
    /// No side has a door.
    Door,
    /// The door is open.
    Ajar,
    /// There are no refractory bricks here, so many cells from the grate.
    Wall(IVec3),
    /// A part of it is too far away to tell more than that.
    Unknown,
}

/// Which part of the furnace a click is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetortSpot {
    Grate,
    Casket,
}

/// What a click on a furnace depends on, for the server and for the clients.
#[derive(Clone, Copy, Debug, TypedBuilder)]
pub struct RetortView<'a> {
    pub spot: RetortSpot,
    pub lit: bool,
    pub inside: &'a Retort,
    /// See [`Retort::degrees`].
    pub degrees: u16,
    /// Only counts for whoever wants to light it.
    #[builder(default)]
    pub flaw: Option<RetortFlaw>,
    /// The player crouches, and does not mind to lose the time so far.
    #[builder(default)]
    pub careful: bool,
}

/// What one click does at a furnace.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RetortAction {
    Light(Lighter),
    /// Lay so many pieces of coal on the grate.
    AddFuel(u16, Coal),
    /// Put so many pieces into the casket.
    AddGoods(u16),
    AddCarbon(u16),
    Seal,
    /// Take out what is done.
    Take,
    /// Take everything back that is not.
    Unload,
}

/// Why a click that means the furnace does nothing there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetortStop {
    Flaw(RetortFlaw),
    /// There is nothing in the casket.
    Empty,
    /// So many pieces of carbon are missing.
    Carbon(u16),
    /// Only a multiple of so many pieces comes out even.
    Uneven(u16),
    /// The casket is still open.
    Unsealed,
    /// The casket is closed.
    Sealed,
    /// It takes longer. Opening it now would waste the time.
    Baking,
    /// The last goods are still in there.
    Waiting,
    /// Something else is in the casket.
    Mixed,
    /// No more of the same fits.
    Full,
    /// No more fuel fits.
    Stoked,
    /// There is no fuel on the grate.
    Fuel,
    /// This fuel never gets hot enough.
    Cool,
    /// It is too hot to touch without tongs.
    Tongs,
}

impl RetortFlaw {
    /// Name the text that explains it.
    pub fn key(self) -> &'static str {
        match self {
            Self::Casket => "retort.casket",
            Self::Door => "retort.door",
            Self::Ajar => "retort.ajar",
            Self::Wall(_) => "retort.wall",
            Self::Unknown => "retort.unknown",
        }
    }
}

impl RetortStop {
    /// Name the text that explains it.
    pub fn key(self) -> &'static str {
        match self {
            Self::Flaw(flaw) => flaw.key(),
            Self::Empty => "retort.empty",
            Self::Carbon(_) => "retort.carbon",
            Self::Uneven(_) => "retort.uneven",
            Self::Unsealed => "retort.unsealed",
            Self::Sealed => "retort.sealed",
            Self::Baking => "retort.baking",
            Self::Waiting => "retort.waiting",
            Self::Mixed => "retort.mixed",
            Self::Full => "retort.full",
            Self::Stoked => "forge.stoked",
            Self::Fuel => "retort.fuel",
            Self::Cool => "retort.cool",
            Self::Tongs => "forge.tongs",
        }
    }
}

impl Quotable for RetortDef {
    /// Tell how much the furnace holds, how long its fuel lasts, and how many blocks it takes.
    fn quote(&self, field: &str) -> Option<String> {
        Some(match field {
            "batch" => self.batch.to_string(),
            "fuel" => self.fuel_hours.to_string(),
            "draft" => self.draft.to_string(),
            "needs" => self.needs.to_string(),
            "degrees" => self.degrees.to_string(),
            "walls" => Self::shell().count().to_string(),
            "days" => (self.longest() / 24.).to_string(),
            "short" => self.shortest().to_string(),
            "breaks1" => self.breaks(0)?,
            "breaks2" => self.breaks(1)?,
            "breaks3" => self.breaks(2)?,
            _ => return None,
        })
    }
}

impl RetortDef {
    pub const GRADES: usize = 4;
    pub const CHARGES: usize = 4;
    /// Where the casket stands, seen from the grate.
    const CASKET: IVec3 = IVec3::Y;
    /// How high the door is, which covers the grate and the casket.
    const DOOR: i32 = 2;

    /// List all cells around the grate and the casket but those of a door to the north, layer
    /// by layer.
    fn shell() -> impl Iterator<Item = IVec3> {
        Self::around().filter(|&at| !Self::is_door(at, IVec3::NEG_Z))
    }

    /// List all cells around the grate and the casket, layer by layer from the ground.
    fn around() -> impl Iterator<Item = IVec3> {
        let cells = (0..3).flat_map(|y| {
            (-1..=1).flat_map(move |z| (-1..=1).map(move |x| (x, y, z)))
        });
        cells
            .map(|(x, y, z)| IVec3::new(x, y, z))
            .filter(|&at| at != IVec3::ZERO && at != Self::CASKET)
    }

    /// List how long all charges take, in hours.
    fn times(&self) -> impl Iterator<Item = f32> {
        self.charges.iter().flatten().map(|it| it.hours)
    }

    /// Tell how many hours the charge takes that needs most of them.
    fn longest(&self) -> f32 {
        self.times().fold(0., f32::max)
    }

    /// Tell how many hours the quickest charge takes.
    fn shortest(&self) -> f32 {
        self.times().fold(f32::INFINITY, f32::min)
    }

    /// Write how often a grade of bricks breaks, in percent.
    fn breaks(&self, grade: usize) -> Option<String> {
        let wall = self.walls.get(grade)?.as_ref()?;
        Some(GuideWriter::chance(wall.breaks))
    }

    /// Tell whether a door on this side of the grate fills a cell.
    fn is_door(at: IVec3, side: IVec3) -> bool {
        at.with_y(0) == side && at.y < Self::DOOR
    }

    /// Tell how likely a block of the walls breaks in a long firing, if it is one.
    pub fn wall(&self, block: BlockId) -> Option<f32> {
        let mut walls = self.walls.iter().flatten();
        walls.find(|it| it.block == block).map(|it| it.breaks)
    }

    /// Tell whether a block is the grate, with a fire or without.
    pub fn is_grate(&self, block: BlockId) -> bool {
        [self.cold, self.lit].contains(&block)
    }

    /// Tell whether the furnace needs a block somewhere besides the casket.
    pub fn is_part(&self, block: BlockId) -> bool {
        [self.cold, self.door].contains(&block) || self.wall(block).is_some()
    }

    /// Tell whether a change from or to this kind of block can make a furnace whole or break it.
    pub fn matters(&self, kind: BlockId) -> bool {
        [self.cold, self.lit, self.casket, self.door, self.ajar].contains(&kind)
            || self.wall(kind).is_some()
    }

    /// List every place of a grate whose furnace can have a part in this cell.
    pub fn grates_around(part: BlockPos) -> impl Iterator<Item = BlockPos> {
        let own = [IVec3::ZERO, Self::CASKET];
        let steps = Self::around().chain(own);
        steps.map(move |step| BlockPos(part.0 - step))
    }

    /// List the places of all walls and of the door around a grate.
    pub fn walls_around(grate: BlockPos) -> impl Iterator<Item = BlockPos> {
        Self::around().map(move |at| BlockPos(grate.0 + at))
    }

    /// Look for the first thing that is wrong with the furnace around a grate, by the same rule
    /// on both ends. An open door comes last, because it takes nothing but a click.
    ///
    /// Without an answer a part of it is not loaded, and nothing is wrong with the others.
    pub fn flaw(
        &self,
        grate: BlockPos,
        blocks: &BlockRegistry,
        block: impl Fn(BlockPos) -> Option<BlockId>,
    ) -> Option<Result<(), RetortFlaw>> {
        let at = |step: IVec3| {
            let pos = BlockPos(grate.0 + step);
            // Nothing but air lies above the world.
            if pos.in_world() {
                block(pos)
            } else {
                Some(BlockId::AIR)
            }
        };
        let casket = at(Self::CASKET);
        if casket.is_some_and(|it| it != self.casket) {
            return Some(Err(RetortFlaw::Casket));
        }
        let mut hidden = casket.is_none();
        let sides = Facing::ALL.map(|it| crate::Face::from(it).normal());
        let door = sides.into_iter().find_map(|side| {
            let door = at(side)?;
            let kind = blocks.kind(door);
            let known = [self.door, self.ajar].contains(&kind);
            known.then_some((side, door, kind == self.ajar))
        });
        if let Some((side, door, _)) = door {
            let above = blocks.def(door).and_then(BlockDef::partner);
            match at(side + IVec3::Y) {
                Some(upper) if above.is_none_or(|it| it.block != upper) => {
                    return Some(Err(RetortFlaw::Door));
                },
                Some(_) => {},
                None => hidden = true,
            }
        }
        let uppers = [self.door, self.ajar].map(|it| {
            let half = blocks.def(it).and_then(BlockDef::partner);
            half.map(|it| blocks.kind(it.block))
        });
        // As long as nobody sees one, it can be on any side that shows nothing else.
        let is_hidden_door = |side: IVec3| {
            let above = at(side + IVec3::Y).map(|it| blocks.kind(it));
            at(side).is_none()
                && above.is_none_or(|it| uppers.contains(&Some(it)))
        };
        let mut open = door.is_some_and(|(.., ajar)| ajar);
        if door.is_none() {
            let doors = sides.into_iter().filter(|&it| is_hidden_door(it));
            let doors: Vec<_> = doors.map(|it| at(it + IVec3::Y)).collect();
            // Two upper halves are one too many.
            let mut halves = doors.iter().flatten();
            let half = halves.next().map(|&it| Some(blocks.kind(it)));
            if doors.is_empty() || halves.next().is_some() {
                return Some(Err(RetortFlaw::Door));
            }
            open = half.is_some_and(|it| it == uppers[1]);
            hidden = true;
        }
        let is_wall = |step: IVec3| match door {
            Some((side, ..)) => !Self::is_door(step, side),
            None => !sides
                .into_iter()
                .any(|side| Self::is_door(step, side) && is_hidden_door(side)),
        };
        for step in Self::around().filter(|&it| is_wall(it)) {
            match at(step) {
                Some(block) if self.wall(block).is_none() => {
                    return Some(Err(RetortFlaw::Wall(step)));
                },
                Some(_) => {},
                None => hidden = true,
            }
        }
        match (open, hidden) {
            // It lets the heat out, but nobody can tell whether that is all.
            (true, true) => Some(Err(RetortFlaw::Unknown)),
            (true, false) => Some(Err(RetortFlaw::Ajar)),
            (false, true) => None,
            (false, false) => Some(Ok(())),
        }
    }

    /// Find out what comes of these goods.
    pub fn charge(&self, goods: ItemId) -> Option<&Charge> {
        let mut charges = self.charges.iter().flatten();
        charges.find(|it| it.input.0 == goods)
    }

    /// Tell how long one piece of coal burns on the grate.
    pub fn lasts(&self, coal: Coal) -> f32 {
        coal.hours * self.draft
    }
}

impl Retort {
    /// Forgive the rounding of many short steps.
    const SLACK: f64 = 1e-5;

    /// Find out what the casket is ready for, whether it is closed or not, and how many batches
    /// that makes.
    pub fn ready(
        &self,
        def: &RetortDef,
        content: &Content,
    ) -> Result<(Charge, u16), RetortStop> {
        let goods = self.goods.ok_or(RetortStop::Empty)?;
        let charge = def.charge(goods.item).ok_or(RetortStop::Waiting)?;
        let (_, each) = charge.input;
        if goods.count % each != 0 {
            return Err(RetortStop::Uneven(each));
        }
        // Only an older pack can have let more in.
        if goods.count > def.batch {
            return Err(RetortStop::Full);
        }
        let batches = goods.count / each;
        let fits = |it: &ItemStack| def.carbon.accepts(*it, &content.items);
        if self.carbon.as_ref().is_some_and(|it| !fits(it)) {
            return Err(RetortStop::Mixed);
        }
        let carbon = self.carbon.map_or(0, |it| it.count);
        let short = (batches * charge.carbon).saturating_sub(carbon);
        if short > 0 {
            return Err(RetortStop::Carbon(short));
        }
        Ok((*charge, batches))
    }

    /// Lend what is done, as soon as it is.
    pub fn done(&self, def: &RetortDef) -> Option<&ItemStack> {
        let goods = self.goods.as_ref().filter(|_| self.sealed)?;
        def.charge(goods.item).is_none().then_some(goods)
    }

    /// Tell how many hours of heat are still missing.
    pub fn left(&self, def: &RetortDef, content: &Content) -> Option<f64> {
        let (charge, _) = self.ready(def, content).ok()?;
        Some((f64::from(charge.hours) - self.baked).max(0.))
    }

    /// Tell the heat of what is done. Only metal keeps any that matters.
    fn hot(&self, def: &RetortDef) -> Option<Hot> {
        let goods = self.done(def)?;
        let mut charges = def.charges.iter().flatten();
        let glows = charges.any(|it| it.output.0 == goods.item && it.glows);
        glows.then(|| Hot::new(def.degrees, self.at))
    }

    /// Tell how hot the finished goods are at this hour, as both ends see it. They cool down
    /// only without a fire.
    #[expect(clippy::cast_sign_loss, reason = "temperatures are nonnegative")]
    pub fn degrees(&self, def: &RetortDef, lit: bool, hours: f64) -> u16 {
        match self.hot(def) {
            Some(hot) if lit => hot.degrees,
            // What burns the hand must not look any colder.
            hot => Hot::of(hot, hours).ceil() as u16,
        }
    }

    /// Burn the coal for some hours, and bake for as long as that lasts. No heat stays between
    /// broken walls.
    pub(crate) fn burn(&mut self, hours: f32, content: &Content) -> FireEvents {
        let spent = FireEvents::spend(&mut self.fuel_hours, hours);
        self.at += spent;
        let went_out = self.fuel_hours <= 0.;
        let def = content.fire.and_then(|fire| fire.retort);
        let Some(def) = def.filter(|_| self.sealed && self.whole) else {
            return FireEvents {
                went_out,
                cooked: false,
            };
        };
        let Ok((charge, batches)) = self.ready(&def, content) else {
            return FireEvents {
                went_out,
                cooked: false,
            };
        };
        self.baked += spent;
        let cooked = self.baked + Self::SLACK >= f64::from(charge.hours);
        if cooked {
            let (item, count) = charge.output;
            self.goods = ItemStack::fresh(item, count * batches, content);
            ItemStack::take(&mut self.carbon, batches * charge.carbon);
            self.baked = 0.;
            self.worn += charge.wear;
        }
        FireEvents { went_out, cooked }
    }

    /// Take out what is done, with the heat that it has, and whatever carbon is left.
    pub fn take(
        &mut self,
        def: &RetortDef,
    ) -> impl Iterator<Item = ItemStack> + use<> {
        let hot = self.hot(def);
        let goods = self.goods.take().map(|goods| ItemStack { hot, ..goods });
        self.sealed = false;
        [goods, self.carbon.take()].into_iter().flatten()
    }

    /// Open the casket too early, and take everything back.
    pub fn unload(&mut self) -> impl Iterator<Item = ItemStack> + use<> {
        self.sealed = false;
        self.baked = 0.;
        [self.goods.take(), self.carbon.take()]
            .into_iter()
            .flatten()
    }

    /// Empty the casket because it is gone, whatever has become of the goods.
    pub fn spill(&mut self, def: &RetortDef) -> Vec<ItemStack> {
        if self.done(def).is_some() {
            self.take(def).collect()
        } else {
            self.unload().collect()
        }
    }

    /// Drop whatever no player sees, so that a replica of it changes only once in a minute.
    pub fn rounded(self, def: &RetortDef, lit: bool) -> Self {
        let whole = |hours: f64| (hours * 60.).floor() / 60.;
        Self {
            fuel_hours: 0.,
            baked: whole(self.baked),
            worn: 0.,
            // Only the heat of metal that is done depends on it, and that only without a fire.
            at: match self.hot(def) {
                Some(_) if !lit => self.at,
                _ => 0.,
            },
            ..self
        }
    }

    /// Keep the clock of an older replica as long as nothing else has changed, so that it waits
    /// for the next minute of the fuel.
    pub fn steadied(self, old: &Self) -> Self {
        let same = Self {
            baked: old.baked,
            ..self
        };
        if same == *old { same } else { self }
    }

    /// Open a casket whose goods or carbon this pack bakes no more, before a save is trusted.
    /// Everything inside stays there for whoever opens the door.
    pub(crate) fn unsealed_if_strange(
        self,
        def: &RetortDef,
        content: &Content,
    ) -> Self {
        let mut charges = def.charges.iter().flatten();
        let made =
            |it: ItemStack| charges.any(|charge| charge.output.0 == it.item);
        let known =
            self.ready(def, content).is_ok() || self.goods.is_some_and(made);
        if !self.sealed || known {
            return self;
        }
        tracing::warn!("opened a casket with something strange: {self:?}");
        Self {
            sealed: false,
            baked: 0.,
            ..self
        }
    }
}

impl<S> Retort<S> {
    /// Convert everything inside, of which some may be unknown. Without goods nothing is
    /// closed any more.
    pub(crate) fn map_stack<T>(
        self,
        mut convert: impl FnMut(S) -> Option<T>,
    ) -> Retort<T> {
        let Self {
            fuel_hours,
            goods,
            carbon,
            sealed,
            baked,
            whole,
            worn,
            at,
        } = self;
        let goods = goods.and_then(&mut convert);
        let sealed = sealed && goods.is_some();
        Retort::builder()
            .fuel_hours(fuel_hours)
            .goods(goods)
            .carbon(carbon.and_then(convert))
            .sealed(sealed)
            .baked(if sealed { baked } else { 0. })
            .whole(whole)
            .worn(worn)
            .at(at)
            .build()
    }

    /// Refuse numbers that no furnace reaches, before a save is trusted.
    pub(crate) fn is_valid(&self) -> bool {
        let time = |hours: f64| hours.is_finite() && hours >= 0.;
        time(self.fuel_hours.into())
            && time(self.baked)
            && time(self.worn.into())
            && crate::Chunk::HOURS.contains(&self.at)
            && (!self.sealed || self.goods.is_some())
            && (self.sealed || self.baked == 0.)
    }

    /// List everything inside.
    pub(crate) fn stacks(&self) -> impl Iterator<Item = &S> {
        self.goods.iter().chain(&self.carbon)
    }
}

impl FireContent {
    /// Decide what a click does at a furnace, by the same rule on both ends. Without an answer
    /// the hand is there for something else.
    pub fn work_retort(
        &self,
        view: RetortView<'_>,
        held: Option<&ItemStack>,
        tongs: bool,
        content: &Content,
    ) -> Option<Result<RetortAction, RetortStop>> {
        let def = self.retort.as_ref()?;
        match view.spot {
            RetortSpot::Grate => self.stoke(def, view, held?, content),
            RetortSpot::Casket => def.pack(view, held, tongs, content),
        }
    }

    /// Decide what a hand does at the grate.
    fn stoke(
        &self,
        def: &RetortDef,
        view: RetortView<'_>,
        held: &ItemStack,
        content: &Content,
    ) -> Option<Result<RetortAction, RetortStop>> {
        let RetortView {
            lit, inside, flaw, ..
        } = view;
        let item = content.items.def(held.item).filter(|_| held.count > 0)?;
        if !lit && let Some(lighter) = self.lighter(held, &content.items) {
            let flaw = flaw.filter(|&it| it != RetortFlaw::Ajar);
            return Some(match (inside.ready(def, content), flaw) {
                _ if inside.done(def).is_some() => Err(RetortStop::Waiting),
                (_, Some(flaw)) => Err(RetortStop::Flaw(flaw)),
                (Err(stop), _) => Err(stop),
                _ if !inside.sealed => Err(RetortStop::Unsealed),
                _ if inside.fuel_hours <= 0. => Err(RetortStop::Fuel),
                _ => Ok(RetortAction::Light(lighter)),
            });
        }
        let Some(coal) = item.coal.filter(|it| it.embers.burns >= def.needs)
        else {
            // Whoever brings wood mistakes it for a fire pit.
            let fuel = item.fuel_hours.is_some() || item.coal.is_some();
            return fuel.then_some(Err(RetortStop::Cool));
        };
        let free = (def.fuel_hours - inside.fuel_hours).max(0.);
        #[expect(clippy::cast_sign_loss, reason = "there is no negative room")]
        let room = (free / def.lasts(coal)) as u16;
        let count = held.count.min(room);
        Some(if count == 0 {
            Err(RetortStop::Stoked)
        } else {
            Ok(RetortAction::AddFuel(count, coal))
        })
    }
}

impl RetortDef {
    /// Decide what a hand does at the casket.
    fn pack(
        &self,
        view: RetortView<'_>,
        held: Option<&ItemStack>,
        tongs: bool,
        content: &Content,
    ) -> Option<Result<RetortAction, RetortStop>> {
        let RetortView {
            inside,
            degrees,
            careful,
            ..
        } = view;
        let done = inside.done(self).is_some();
        let Some(stack) = held.filter(|it| it.count > 0) else {
            return Some(if done {
                if f64::from(degrees) > Hot::TOUCH && !tongs {
                    Err(RetortStop::Tongs)
                } else {
                    Ok(RetortAction::Take)
                }
            } else if inside.sealed && inside.baked > 0. && !careful {
                Err(RetortStop::Baking)
            } else {
                inside.stacks().next()?;
                Ok(RetortAction::Unload)
            });
        };
        if stack.item == self.seal {
            return Some(if done {
                Err(RetortStop::Waiting)
            } else if inside.sealed {
                Err(RetortStop::Sealed)
            } else {
                inside.ready(self, content).map(|_| RetortAction::Seal)
            });
        }
        let carbon = self.carbon.accepts(*stack, &content.items);
        let charge = self.charge(stack.item);
        if charge.is_none() && !carbon {
            return None;
        }
        // The furnace heats everything anew, so nothing in there keeps a heat of its own.
        let cold = ItemStack {
            hot: None,
            ..*stack
        };
        // Coal bakes without any other coal beside it.
        let plain = |goods: &ItemStack| {
            self.charge(goods.item).is_some_and(|it| it.carbon == 0)
        };
        let (there, foreign) = match charge {
            Some(charge) => {
                (&inside.goods, charge.carbon == 0 && inside.carbon.is_some())
            },
            None => (&inside.carbon, inside.goods.as_ref().is_some_and(plain)),
        };
        let free = self.batch.saturating_sub(there.map_or(0, |it| it.count));
        let count = stack.count.min(free);
        Some(if done {
            Err(RetortStop::Waiting)
        } else if inside.sealed {
            Err(RetortStop::Sealed)
        } else if foreign || there.is_some_and(|it| !it.compatible(&cold)) {
            Err(RetortStop::Mixed)
        } else if count == 0 {
            Err(RetortStop::Full)
        } else if charge.is_some() {
            Ok(RetortAction::AddGoods(count))
        } else {
            Ok(RetortAction::AddCarbon(count))
        })
    }
}
