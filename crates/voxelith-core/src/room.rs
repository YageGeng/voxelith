//! Tell rooms from places where the wind gets in, and remember the answers.
//!
//! This is the only rule about closed spaces. Whether rain reaches a cell is another
//! question, which [`BlockRegistry::is_sheltered`] answers.
//!
//! Doors count as shut, even while they stand open. Nobody loses a cellar or a warm room by
//! forgetting one, see [`BlockRegistry::shut`].
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use glam::{IVec2, IVec3, Vec3Swizzles};
use typed_builder::TypedBuilder;

use crate::{
    BlockDef, BlockId, BlockPos, BlockRegistry, CHUNK_LAYERS, CHUNK_SIZE,
    ChunkCells, ChunkPos, ChunkStorage, ColumnPos, Face, FoodDef, LocalIndex,
    Span, WORLD_HEIGHT, content::Quotable,
};

/// One side of a cell with air.
pub type AirSide = (BlockPos, Face);

/// What keeps a closed space from being a cellar, and where.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellarFlaw {
    /// The sky shines in through a window here.
    Sunlight(AirSide),
    /// The block behind this side is neither earth nor pottery nor stone.
    Wall(AirSide),
}

/// A space that no air gets out of. It can be too large to be warm, but not for a cellar.
#[derive(Clone, Debug, PartialEq, TypedBuilder)]
pub struct Room {
    pub span: Span,
    /// How many cells the air fills. Those with furniture count as well.
    pub cells: usize,
    /// Every side where the sky shines in through a window.
    pub sunlit: Box<[AirSide]>,
    /// The share of the ceiling through which the sky shines, from zero to one.
    #[builder(default)]
    pub glazed: f32,
    /// The mean insulation of all sides that hold the air, from zero to one.
    pub insulation: f32,
    /// The first side with a wall that no cellar can have. Doors are no walls.
    #[builder(default)]
    pub unfit: Option<AirSide>,
    /// How many doors lead out. Both halves of one count once.
    #[builder(default)]
    pub doors: usize,
}

impl Quotable for Room {
    /// Tell how large a room may be.
    fn rule(field: &str) -> Option<f64> {
        Some(match field {
            "limit" => Self::LIMIT.into(),
            "glass" => Self::GREENHOUSE.into(),
            _ => return None,
        })
    }
}

impl Quotable for CellarFlaw {
    /// Tell what a cellar without any flaw is good for.
    fn rule(field: &str) -> Option<f64> {
        Some(match field {
            "limit" => Room::CELLAR.into(),
            "spoilage" => Room::CELLAR_SPOILAGE.into(),
            "door" => Self::hundredths(Room::DRAFTY_DOOR),
            "worst" => Room::WORST_CELLAR.into(),
            "slowest" => Self::hundredths(FoodDef::SLOWEST),
            _ => return None,
        })
    }
}

impl Room {
    /// The most cells along any axis of a room that holds its warmth.
    pub const LIMIT: i32 = 14;
    /// How many degrees warmer it gets below a ceiling of nothing but glass.
    pub const GREENHOUSE: f32 = 10.;
    /// The most cells along any axis of a cellar.
    pub const CELLAR: i32 = 32;
    /// How fast food spoils in a cellar at most, compared with a box at 20 °C.
    pub const CELLAR_SPOILAGE: f32 = 0.25;
    /// What every door after the first one adds to that, and where it ends.
    pub const DRAFTY_DOOR: f32 = 0.05;
    pub const WORST_CELLAR: f32 = 0.5;

    /// Tell a room that people can warm up from a hall, which is only good for a cellar.
    pub fn is_warm(&self) -> bool {
        self.span.size().max_element() <= Self::LIMIT
    }

    /// Tell how many degrees warmer plants have it in here than outside, which takes a small
    /// room and glass above it.
    pub fn greenhouse(&self) -> f32 {
        if self.is_warm() {
            Self::GREENHOUSE * self.glazed
        } else {
            0.
        }
    }

    /// Name the first thing that keeps this space from being a cellar.
    pub fn flaw(&self) -> Option<CellarFlaw> {
        let sunlight = self.sunlit.first().copied().map(CellarFlaw::Sunlight);
        sunlight.or_else(|| self.unfit.map(CellarFlaw::Wall))
    }

    /// Tell how fast food spoils in here at most, which only a cellar limits.
    pub fn cellar(&self) -> Option<f32> {
        let extra = self.doors.saturating_sub(1) as f32;
        let rate = Self::CELLAR_SPOILAGE + Self::DRAFTY_DOOR * extra;
        self.flaw()
            .is_none()
            .then_some(rate.min(Self::WORST_CELLAR))
    }
}

/// What surrounds the air of a cell.
#[derive(Clone, Debug, PartialEq)]
pub enum Space {
    /// The cell holds no air, because it is full of a solid block, water or ice.
    Filled,
    /// The air reaches terrain that is not loaded, and is not known to leak elsewhere.
    Unknown,
    /// The air spreads further than any cellar does. A [`Draft`] tells where it gets out.
    Drafty,
    Closed(Room),
}

impl Space {
    /// Read the limit that a cellar around this space sets, if it is one.
    pub fn cellar(&self) -> Option<f32> {
        match self {
            Self::Closed(room) => room.cellar(),
            _ => None,
        }
    }

    /// Tell how many degrees glass adds in here, unless part of the space is not loaded.
    pub fn greenhouse(&self) -> Option<f32> {
        match self {
            Self::Closed(room) => Some(room.greenhouse()),
            Self::Unknown => None,
            Self::Filled | Self::Drafty => Some(0.),
        }
    }
}

/// Some of the cells in a box, one bit for each.
#[derive(Debug)]
struct AirCells {
    corner: IVec3,
    size: IVec3,
    bits: Box<[u64]>,
}

impl From<Span> for AirCells {
    /// Start with no cell of the box.
    fn from(span: Span) -> Self {
        let size = span.size();
        let words = size.element_product().cast_unsigned().div_ceil(64);
        Self {
            corner: span.min,
            size,
            bits: vec![0; words as usize].into(),
        }
    }
}

impl AirCells {
    /// Keep only a box around these cells, because most spaces are small.
    fn of(start: IVec3, cells: impl Iterator<Item = IVec3> + Clone) -> Self {
        let mut span = Span::from(start);
        cells.clone().for_each(|cell| span.include(cell));
        let mut air = Self::from(span);
        air.insert(start);
        cells.for_each(|cell| {
            air.insert(cell);
        });
        air
    }

    /// Take up every cell that a flood can reach. A cellar extends up to its limit in either
    /// direction, and the flood one cell beyond.
    fn around(start: IVec3) -> Self {
        let mut air = Self::from(Span {
            min: start - Room::CELLAR,
            max: start + Room::CELLAR,
        });
        air.insert(start);
        air
    }

    /// Locate the word and the bit of a cell inside the box.
    fn slot(&self, cell: IVec3) -> Option<(usize, u64)> {
        let at = cell - self.corner;
        let inside = at.cmpge(IVec3::ZERO) & at.cmplt(self.size);
        inside.all().then(|| {
            let IVec3 { x, z, .. } = self.size;
            let index = at.dot(IVec3::new(1, x * z, x));
            let index = index.cast_unsigned() as usize;
            (index / 64, 1 << (index % 64))
        })
    }

    /// Look up one cell.
    fn contains(&self, cell: IVec3) -> bool {
        self.slot(cell).is_some_and(|(word, bit)| {
            self.bits.get(word).is_some_and(|word| word & bit != 0)
        })
    }

    /// Add a cell and tell whether it is new.
    fn insert(&mut self, cell: IVec3) -> bool {
        let slot = self.slot(cell);
        let Some((word, bit)) =
            slot.and_then(|(word, bit)| Some((self.bits.get_mut(word)?, bit)))
        else {
            return false;
        };
        let new = *word & bit == 0;
        *word |= bit;
        new
    }
}

/// Every cell that an answer depends on.
#[derive(Debug)]
struct Reach {
    /// Encloses the space and its walls.
    body: Span,
    /// The air of a finished flood. Only these cells and the ones right beside them matter
    /// then, and nothing deep inside a wall or a pillar.
    air: Option<AirCells>,
    /// The heights between which each vertical line was searched for the sky. They stay
    /// apart, or one window would tie the space to everything above its roof.
    skies: HashMap<IVec2, Span>,
}

impl From<IVec3> for Reach {
    /// Start with a single cell.
    fn from(cell: IVec3) -> Self {
        Self {
            body: cell.into(),
            air: None,
            skies: HashMap::new(),
        }
    }
}

impl Reach {
    /// Add the part of a vertical line between two of its cells.
    fn include_sky(&mut self, bottom: IVec3, top: IVec3) {
        let sky = self.skies.entry(bottom.xz()).or_insert(bottom.into());
        sky.include(bottom);
        sky.include(top);
    }

    /// Check whether the answer depends on this cell.
    fn contains(&self, cell: IVec3) -> bool {
        let at = Span::from(cell);
        let touches = |air: &AirCells| {
            let mut sides = Face::ALL.iter().map(|face| cell + face.normal());
            air.contains(cell) || sides.any(|side| air.contains(side))
        };
        self.body.overlaps(&at) && self.air.as_ref().is_none_or(touches)
            || self
                .skies
                .get(&cell.xz())
                .is_some_and(|sky| sky.overlaps(&at))
    }

    /// Check whether the answer depends on any cell of a box.
    fn overlaps(&self, span: &Span) -> bool {
        self.body.overlaps(span)
            || self.skies.values().any(|sky| sky.overlaps(span))
    }

    /// List the chunk columns with cells that matter.
    fn columns(&self) -> impl Iterator<Item = ColumnPos> + use<> {
        let mut all = self.body;
        for sky in self.skies.values() {
            all.include(sky.min);
        }
        all.columns()
    }
}

/// One finished flood, with everything needed to tell when it is out of date.
#[derive(Debug)]
pub struct Survey {
    pub space: Space,
    reach: Reach,
}

impl Survey {
    /// Follow the air from one cell. A layer that is not loaded returns `None`.
    pub fn new<'a>(
        start: BlockPos,
        blocks: &'a BlockRegistry,
        layer: impl Fn(ChunkPos) -> Option<&'a ChunkCells>,
    ) -> Self {
        let mut surveyor = Surveyor::builder()
            .blocks(blocks)
            .layer(layer)
            .reach(start.0.into())
            .build();
        let (space, trail) = match surveyor.read(start.0) {
            None => (Space::Unknown, Vec::new()),
            Some(def) if Face::ALL.iter().all(|&face| def.seals(face)) => {
                (Space::Filled, Vec::new())
            },
            Some(def) => surveyor.flood(Step::new(start, def)),
        };
        let mut reach = surveyor.reach;
        let cells = trail.iter().map(|step| step.cell);
        reach.air = Some(AirCells::of(start.0, cells));
        tracing::trace!("surveyed the space at {start:?}: {space:?}");
        Self { space, reach }
    }

    /// Check whether a cell shares the air of this space.
    pub fn contains(&self, pos: BlockPos) -> bool {
        let air = self.reach.air.as_ref();
        air.is_some_and(|air| air.contains(pos.0))
    }
}

/// A hint for people: the side by which the air leaves a drafty space, with the gap behind
/// it. The way there leads straight up if it can.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leak {
    /// The last cell squeezed between two opposite walls on the way from the start to the
    /// first cell beyond the limit, such as a hole or an open gate. The sky is open behind it.
    Gap(AirSide),
    /// Without any gap, the top of the first cell under the open sky, or the side where the
    /// air passes the limit just before it.
    Sky(AirSide),
    /// The last narrow passage, or the side where the air passes the limit if there is none.
    /// This space may well be closed, but it is too large for a cellar.
    Limit(AirSide),
}

impl Leak {
    /// Name the side, whatever the reason.
    pub fn side(self) -> AirSide {
        match self {
            Self::Gap(side) | Self::Sky(side) | Self::Limit(side) => side,
        }
    }
}

/// The way out of a drafty space, as seen from one of its cells.
#[derive(Debug)]
pub struct Draft {
    pub leak: Leak,
    start: BlockPos,
    reach: Reach,
}

impl Draft {
    /// Follow the air out of the space around a cell, or return nothing if it is not drafty.
    pub fn new<'a>(
        start: BlockPos,
        blocks: &'a BlockRegistry,
        layer: impl Fn(ChunkPos) -> Option<&'a ChunkCells>,
    ) -> Option<Self> {
        let mut surveyor = Surveyor::builder()
            .blocks(blocks)
            .layer(layer)
            .reach(start.0.into())
            .build();
        let def = surveyor.read(start.0)?;
        let (leak, trail) = surveyor.leak(Step::new(start, def))?;
        let mut reach = surveyor.reach;
        let cells = trail.iter().map(|step| step.cell);
        reach.air = Some(AirCells::of(start.0, cells));
        tracing::trace!("the air at {start:?} leaks at {leak:?}");
        Some(Self { leak, start, reach })
    }
}

/// One side of a cell, as the air inside meets it.
enum Side<'a> {
    /// The way is free into this block.
    Open(&'a BlockDef),
    /// This block closes the side, from within the cell or from behind it.
    Shut(&'a BlockDef),
    Unloaded,
}

/// A cell that the air has reached.
struct Step<'a> {
    cell: IVec3,
    def: &'a BlockDef,
    /// The index of the cell before it, and the side by which the air left that one.
    from: Option<(usize, Face)>,
}

impl<'a> Step<'a> {
    /// Begin a flood.
    fn new(start: BlockPos, def: &'a BlockDef) -> Self {
        Self {
            cell: start.0,
            def,
            from: None,
        }
    }
}

/// What a flood has found, and every cell in the order in which the air has reached it.
type Flood<'a> = (Space, Vec<Step<'a>>);

/// Reads the world for one flood and notes which part of it matters.
#[derive(TypedBuilder)]
struct Surveyor<'a, F> {
    blocks: &'a BlockRegistry,
    layer: F,
    // Neighbouring cells nearly always lie in the same layer.
    #[builder(default)]
    last: Option<(ChunkPos, Option<&'a ChunkCells>)>,
    reach: Reach,
    #[builder(default)]
    unknown: bool,
}

impl<'a, F: Fn(ChunkPos) -> Option<&'a ChunkCells>> Surveyor<'a, F> {
    /// How many cells to look at for the open sky behind a hole.
    const OUTLOOK: usize = 256;

    /// Read a cell of the space or its walls.
    fn read(&mut self, cell: IVec3) -> Option<&'a BlockDef> {
        self.reach.body.include(cell);
        self.look(cell)
    }

    /// Look up the block of a cell, whose place in the reach is up to the caller. There is
    /// nothing but air above and below the world.
    fn look(&mut self, cell: IVec3) -> Option<&'a BlockDef> {
        let pos = BlockPos(cell);
        if !pos.in_world() {
            return self.blocks.def(BlockId::AIR);
        }
        let chunk = pos.chunk();
        let cells = match self.last {
            Some((last, cells)) if last == chunk => cells,
            _ => {
                let cells = (self.layer)(chunk);
                self.last = Some((chunk, cells));
                cells
            },
        };
        let def = cells.and_then(|c| self.blocks.shut(c.get(pos.local())));
        self.unknown |= def.is_none();
        def
    }

    /// Check whether the air of a cell gets out on one side.
    fn side(&mut self, cell: IVec3, def: &'a BlockDef, face: Face) -> Side<'a> {
        if def.seals(face) {
            return Side::Shut(def);
        }
        match self.read(cell + face.normal()) {
            None => Side::Unloaded,
            Some(next) if next.seals(face.opposite()) => Side::Shut(next),
            Some(next) => Side::Open(next),
        }
    }

    /// Spread from an airy cell until everything is closed or the space gets too large.
    ///
    /// Beyond the size of a room any way up to the sky ends the search. Nothing outdoors
    /// needs to be followed as far as the walls of the largest cellar.
    ///
    /// The way goes on beside unloaded terrain, so that the kind of the space does not
    /// depend on the cell where the flood starts.
    fn flood(&mut self, start: Step<'a>) -> Flood<'a> {
        let mut air = AirCells::around(start.cell);
        let mut span = Span::from(start.cell);
        let mut trail = vec![start];
        let mut sunlit = Vec::new();
        // Doubles add up these few digits exactly, whatever the order.
        let (mut walls, mut warmth) = (0_u32, 0_f64);
        let mut ceiling = 0_u32;
        let mut unfit: Option<AirSide> = None;
        let mut doors = Vec::new();
        let order = |&(pos, face): &AirSide| (pos.0.to_array(), face as u8);
        let mut index = 0;
        while let Some(&Step { cell, def, .. }) = trail.get(index) {
            for face in Face::ALL {
                let next = cell + face.normal();
                match self.side(cell, def, face) {
                    Side::Unloaded => {},
                    Side::Open(def) => {
                        if !air.insert(next) {
                            continue;
                        }
                        let from = Some((index, face));
                        trail.push(Step {
                            cell: next,
                            def,
                            from,
                        });
                        let before = span.size().max_element();
                        span.include(next);
                        let size = span.size().max_element();
                        if size == before || size <= Room::LIMIT {
                            continue;
                        }
                        // The air above the world has no end, so this way passes any limit.
                        let airy = |def: &BlockDef, face| !def.seals(face);
                        if size > Room::CELLAR || self.rises(next, airy) {
                            return (Space::Drafty, trail);
                        }
                    },
                    Side::Shut(wall) => {
                        walls += 1;
                        ceiling += u32::from(face == Face::Up);
                        warmth += f64::from(wall.insulation);
                        // A pane stands in the cell itself, and a block of glass beside it.
                        let own = def.seals(face);
                        let outside =
                            if own { next } else { next + face.normal() };
                        if wall.passes_light(face.opposite())
                            && wall.passes_light(face)
                            && self.shines_into(outside, face)
                        {
                            sunlit.push((BlockPos(cell), face));
                        }
                        // Nobody walks through the gate of a channel.
                        if wall.toggles().is_some() && !wall.is_ditch() {
                            let mut foot = if own { cell } else { next };
                            foot.y -=
                                i32::from(wall.half(Face::Down).is_some());
                            if !doors.contains(&foot) {
                                doors.push(foot);
                            }
                        } else if !wall.cellar_wall {
                            let side = (BlockPos(cell), face);
                            if unfit.is_none_or(|it| order(&side) < order(&it))
                            {
                                unfit = Some(side);
                            }
                        }
                    },
                }
            }
            index += 1;
        }
        let space = if self.unknown {
            Space::Unknown
        } else {
            // Every start finds the windows in another order.
            sunlit.sort_unstable_by_key(order);
            let panes = sunlit.iter().filter(|(_, face)| *face == Face::Up);
            let glazed = panes.count() as f32 / ceiling.max(1) as f32;
            Space::Closed(
                Room::builder()
                    .glazed(glazed)
                    .span(span)
                    .cells(trail.len())
                    .sunlit(sunlit.into())
                    .insulation((warmth / f64::from(walls)) as f32)
                    .unfit(unfit)
                    .doors(doors.len())
                    .build(),
            )
        };
        (space, trail)
    }

    /// Check whether daylight falls through a window from the cell on its outer side.
    fn shines_into(&mut self, outside: IVec3, face: Face) -> bool {
        // The search comes first, because it notes all cells that it looks at.
        self.sees_sky(outside)
            && self.look(outside).is_some_and(|def| {
                def.is_snow_cover() || def.passes_light(face.opposite())
            })
    }

    /// Check for daylight, which comes in from above and only has to get through the blocks.
    /// Snow comes and goes, and must not decide what a room is.
    fn sees_sky(&mut self, cell: IVec3) -> bool {
        self.rises(cell, |def, face| {
            def.is_snow_cover() || def.passes_light(face)
        })
    }

    /// Search upwards from a cell for the first block with a side that lets nothing pass.
    fn rises(
        &mut self,
        cell: IVec3,
        passes: impl Fn(&BlockDef, Face) -> bool,
    ) -> bool {
        let mut at = cell;
        let open = loop {
            if at.y >= WORLD_HEIGHT {
                break true;
            }
            if !self.look(at).is_some_and(|def| {
                passes(def, Face::Up) && (at == cell || passes(def, Face::Down))
            }) {
                break false;
            }
            // Pass a layer of nothing but air in one step. Later edits there still matter.
            if let Some((chunk, Some(cells))) = self.last
                && chunk == BlockPos(at).chunk()
                && matches!(*cells.storage, ChunkStorage::Uniform(BlockId::AIR))
            {
                at.y |= CHUNK_SIZE - 1;
            }
            at.y += 1;
        };
        self.reach.include_sky(cell, at);
        open
    }

    /// Follow the air from a cell to the leak of its space. See [`Leak`] for the choice,
    /// which depends on all cells that come with it.
    fn leak(&mut self, start: Step<'a>) -> Option<(Leak, Vec<Step<'a>>)> {
        // Straight up is a way out nearly everywhere outdoors, and spares the flood there.
        let mut trail = vec![start];
        while trail.len() <= Room::CELLAR as usize
            && let Some(&Step { cell, def, .. }) = trail.last()
            && let Side::Open(def) = self.side(cell, def, Face::Up)
        {
            let from = Some((trail.len() - 1, Face::Up));
            let cell = cell + IVec3::Y;
            trail.push(Step { cell, def, from });
        }
        // A hole in the ceiling would change the way, so the cells up to it count as well.
        let mut above = Vec::new();
        if trail.len() <= Room::CELLAR as usize {
            let start = trail.swap_remove(0);
            above = std::mem::take(&mut trail);
            let (space, flood) = self.flood(start);
            if space != Space::Drafty {
                return None;
            }
            trail = flood;
        }
        let (leak, mut seen) = self.way_out(&trail);
        trail.append(&mut above);
        trail.append(&mut seen);
        Some((leak, trail))
    }

    /// Tell whether the open sky is near these places, even if there is a roof over a
    /// hole. Return everything that was looked at as well.
    fn emerges(&mut self, mut cells: Vec<Step<'a>>) -> (bool, Vec<Step<'a>>) {
        let airy = |def: &BlockDef, face| !def.seals(face);
        let mut known: HashSet<_> = cells.iter().map(|it| it.cell).collect();
        let mut index = 0;
        while let Some(&Step { cell, def, .. }) = cells.get(index) {
            if self.rises(cell, airy) {
                return (true, cells);
            }
            index += 1;
            for face in Face::ALL {
                let next = cell + face.normal();
                if cells.len() < Self::OUTLOOK
                    && let Side::Open(def) = self.side(cell, def, face)
                    && known.insert(next)
                {
                    cells.push(Step::new(BlockPos(next), def));
                }
            }
        }
        (false, cells)
    }

    /// Choose the leak on a trail that ends beyond the limit, and list the cells beside the
    /// trail that decided about it.
    fn way_out(&mut self, trail: &[Step<'a>]) -> (Leak, Vec<Step<'a>>) {
        // From the cell beyond the limit back to the start, and then the other way round.
        let mut way: Vec<_> =
            std::iter::successors(trail.last(), |step| trail.get(step.from?.0))
                .collect();
        way.reverse();
        // The side by which the air has come into a cell.
        let entry = |step: &Step<'a>| {
            let (index, face) = step.from?;
            Some((BlockPos(trail.get(index)?.cell), face))
        };
        let mut squeezed = |step: &Step<'a>| {
            // The order of the faces keeps opposite ones together.
            Face::ALL.as_chunks::<2>().0.iter().any(|pair| {
                pair.iter().all(|&face| {
                    let side = self.side(step.cell, step.def, face);
                    matches!(side, Side::Shut(_))
                })
            })
        };
        if let Some(gap) = way.iter().rposition(|step| squeezed(step)) {
            // From within the gap the way out is the next step.
            let side = way.get(gap).and_then(|step| entry(step));
            let side =
                side.or_else(|| way.get(gap + 1).and_then(|next| entry(next)));
            // Without a way up to the sky behind it, this may be a passage inside of a hall.
            // The end comes first, because it is most likely outside.
            let behind = way.iter().skip(gap).rev();
            let behind = behind
                .map(|step| Step::new(BlockPos(step.cell), step.def))
                .collect();
            let (outside, seen) = self.emerges(behind);
            let kind = if outside { Leak::Gap } else { Leak::Limit };
            let leak = side.map(kind).expect("a way has two cells at least");
            return (leak, seen);
        }
        // Air has to get out here. Light alone comes in through a closed glass roof, too.
        let airy = |def: &BlockDef, face| !def.seals(face);
        if let Some(step) = way.iter().find(|step| self.rises(step.cell, airy))
        {
            return (Leak::Sky((BlockPos(step.cell), Face::Up)), Vec::new());
        }
        // The limit may lie within a wide doorway as well.
        let end = trail.last().expect("a flood starts with a step");
        let (outside, seen) =
            self.emerges(vec![Step::new(BlockPos(end.cell), end.def)]);
        let kind = if outside { Leak::Sky } else { Leak::Limit };
        let leak = entry(end).map(kind);
        let leak = leak.expect("a flood passes the limit after its first step");
        (leak, seen)
    }
}

/// Remember every space that somebody asked for, until a block changes in its reach.
///
/// Nothing happens without a question: a change only drops the answers that it may touch.
/// The owner reports all changes of the terrain that [`Self::survey`] reads.
#[derive(Debug, TypedBuilder)]
#[builder(field_defaults(default))]
pub struct Rooms {
    /// Each answer is listed under all columns in its reach, which are nine at most.
    /// The oldest comes first. Closed spaces stay until something changes there, because
    /// no two of them share a cell.
    columns: HashMap<ColumnPos, Vec<Arc<Survey>>>,
    /// The last answer for a cell without a layer, above the world or not loaded yet. No
    /// unload would ever release it from a list.
    adrift: Option<Arc<Survey>>,
    /// The ways out from single cells of drafty spaces, the oldest first.
    drafts: Vec<Draft>,
    /// How many spaces had to be searched so far, for whoever has to share its time.
    searches: usize,
}

impl Default for Rooms {
    /// Start without any answer.
    fn default() -> Self {
        Self::builder().build()
    }
}

impl Rooms {
    /// How many answers one column keeps besides the closed spaces, at up to four kilobytes
    /// for the cells of each.
    const PER_COLUMN: usize = 32;
    /// How many ways out to keep, which are enough for a stroll through a house.
    const DRAFTS: usize = 64;

    /// Describe the space around a cell, by the same answer for all cells that share its air.
    pub fn survey<'a>(
        &mut self,
        pos: BlockPos,
        blocks: &'a BlockRegistry,
        layer: impl Fn(ChunkPos) -> Option<&'a ChunkCells>,
    ) -> Arc<Survey> {
        let known = self.columns.get(&pos.column());
        let mut known = known.into_iter().flatten().chain(&self.adrift);
        if let Some(survey) = known.find(|survey| survey.contains(pos)) {
            return Arc::clone(survey);
        }
        self.searches += 1;
        let survey = Arc::new(Survey::new(pos, blocks, &layer));
        if layer(pos.chunk()).is_some() {
            self.remember(&survey);
        } else {
            self.adrift = Some(Arc::clone(&survey));
        }
        survey
    }

    /// Tell how many spaces had to be searched so far.
    pub fn searches(&self) -> usize {
        self.searches
    }

    /// Describe the space around a cell, with the way out of a drafty one from this very cell.
    pub fn inspect<'a>(
        &mut self,
        pos: BlockPos,
        blocks: &'a BlockRegistry,
        layer: impl Fn(ChunkPos) -> Option<&'a ChunkCells>,
    ) -> (Arc<Survey>, Option<Leak>) {
        let survey = self.survey(pos, blocks, &layer);
        if survey.space != Space::Drafty {
            return (survey, None);
        }
        if let Some(known) = self.drafts.iter().find(|it| it.start == pos) {
            return (survey, Some(known.leak));
        }
        let Some(draft) = Draft::new(pos, blocks, layer) else {
            return (survey, None);
        };
        let leak = draft.leak;
        if self.drafts.len() >= Self::DRAFTS {
            self.drafts.remove(0);
        }
        self.drafts.push(draft);
        (survey, Some(leak))
    }

    /// Drop the answers that these edits of one layer may change.
    ///
    /// Only answers near the box around a batch look at each of its cells, so its size
    /// hardly multiplies with the number of rooms.
    pub fn edit(
        &mut self,
        chunk: ChunkPos,
        cells: impl IntoIterator<Item = LocalIndex, IntoIter: Clone>,
    ) {
        let column = chunk.column();
        if !self.columns.contains_key(&column)
            && self.adrift.is_none()
            && self.drafts.is_empty()
        {
            return;
        }
        let cells = cells.into_iter().map(|index| chunk.block(index).0);
        let edited = cells.clone().map(Span::from).reduce(|mut all, cell| {
            all.include(cell.min);
            all
        });
        if let Some(edited) = edited {
            self.invalidate(column, |reach| {
                reach.overlaps(&edited)
                    && cells.clone().any(|cell| reach.contains(cell))
            });
        }
    }

    /// Drop the answers that depend on a layer which arrives or is replaced as a whole.
    pub fn load(&mut self, chunk: ChunkPos) {
        let layer = Span::from(chunk);
        self.invalidate(chunk.column(), |reach| reach.overlaps(&layer));
    }

    /// Drop the answers that depend on a column which leaves.
    pub fn unload(&mut self, column: ColumnPos) {
        let mut span = Span::from(ChunkPos(column.0.extend(0).xzy()));
        span.include(span.max.with_y(CHUNK_LAYERS * CHUNK_SIZE - 1));
        self.invalidate(column, |reach| reach.overlaps(&span));
    }

    /// Drop everything that a change in this column touches.
    fn invalidate(
        &mut self,
        column: ColumnPos,
        touches: impl Fn(&Reach) -> bool,
    ) {
        self.adrift.take_if(|survey| touches(&survey.reach));
        self.drafts.retain(|draft| !touches(&draft.reach));
        let Some(known) = self.columns.get(&column) else {
            return;
        };
        let stale: Vec<_> = known
            .iter()
            .filter(|survey| touches(&survey.reach))
            .map(Arc::clone)
            .collect();
        for survey in stale {
            self.forget(&survey);
        }
    }

    /// List an answer under its columns, in place of the oldest ones where it gets crowded.
    ///
    /// Everybody outdoors asks for another cell, but the rooms are asked for again and again.
    fn remember(&mut self, survey: &Arc<Survey>) {
        for column in survey.reach.columns() {
            let known = self.columns.entry(column).or_default();
            let mut open = known
                .iter()
                .filter(|it| !matches!(it.space, Space::Closed(_)));
            if let Some(oldest) = open.next().map(Arc::clone)
                && open.count() + 1 >= Self::PER_COLUMN
            {
                self.forget(&oldest);
            }
            let known = self.columns.entry(column).or_default();
            known.push(Arc::clone(survey));
        }
    }

    /// Strike an answer from all of its lists.
    fn forget(&mut self, survey: &Arc<Survey>) {
        for column in survey.reach.columns() {
            if let Some(known) = self.columns.get_mut(&column) {
                known.retain(|other| !Arc::ptr_eq(other, survey));
                if known.is_empty() {
                    self.columns.remove(&column);
                }
            }
        }
    }
}
