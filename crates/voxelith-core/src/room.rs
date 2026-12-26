//! Tell rooms from places where the wind gets in, and remember the answers.
//!
//! This is the only rule about closed spaces. Whether rain reaches a cell is another
//! question, which [`BlockRegistry::is_sheltered`] answers.
use std::{collections::HashMap, sync::Arc};

use glam::{IVec2, IVec3, Vec3Swizzles};
use typed_builder::TypedBuilder;

use crate::{
    BlockDef, BlockId, BlockPos, BlockRegistry, CHUNK_BITS, CHUNK_LAYERS,
    CHUNK_SIZE, ChunkCells, ChunkPos, ChunkStorage, Face, LocalIndex,
    WORLD_HEIGHT,
};

/// The cells between two corners, both of them included.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub min: IVec3,
    pub max: IVec3,
}

impl From<IVec3> for Span {
    /// Start with a single cell.
    fn from(cell: IVec3) -> Self {
        Self {
            min: cell,
            max: cell,
        }
    }
}

impl From<ChunkPos> for Span {
    /// Cover all cells of a chunk.
    fn from(chunk: ChunkPos) -> Self {
        let min = chunk.origin().0;
        let max = min + (CHUNK_SIZE - 1);
        Self { min, max }
    }
}

impl Span {
    /// Count the cells along each axis.
    pub fn size(&self) -> IVec3 {
        self.max - self.min + 1
    }

    /// Grow just enough to cover one more cell.
    fn include(&mut self, cell: IVec3) {
        self.min = self.min.min(cell);
        self.max = self.max.max(cell);
    }

    /// Check for common cells.
    fn overlaps(&self, other: &Self) -> bool {
        self.min.cmple(other.max).all() && other.min.cmple(self.max).all()
    }

    /// List the chunk columns that the span touches.
    fn columns(&self) -> impl Iterator<Item = IVec2> + use<> {
        let [min, max] = [self.min, self.max].map(|end| end.xz() >> CHUNK_BITS);
        (min.x..=max.x)
            .flat_map(move |x| (min.y..=max.y).map(move |z| IVec2::new(x, z)))
    }
}

/// One side of a cell with air.
pub type AirSide = (BlockPos, Face);

/// A space that no air gets out of.
#[derive(Clone, Debug, PartialEq, TypedBuilder)]
pub struct Room {
    pub span: Span,
    /// How many cells the air fills. Those with furniture count as well.
    pub cells: usize,
    /// Every side where the sky shines in through a window.
    pub sunlit: Box<[AirSide]>,
    /// The mean insulation of all sides that hold the air, from zero to one.
    pub insulation: f32,
}

impl Room {
    /// The most cells along any axis.
    pub const LIMIT: i32 = 14;
    /// The most cells along any axis of a cellar.
    pub const CELLAR: i32 = 7;

    /// Recognize a small room without any sunlight.
    pub fn is_cellar(&self) -> bool {
        self.sunlit.is_empty() && self.span.size().max_element() <= Self::CELLAR
    }
}

/// What surrounds the air of a cell.
#[derive(Clone, Debug, PartialEq)]
pub enum Space {
    /// The cell holds no air, because it is full of a solid block, water or ice.
    Filled,
    /// The air reaches terrain that is not loaded, and is not known to leak elsewhere.
    Unknown,
    /// The air spreads further than any room does. A [`Draft`] tells where it gets out.
    Drafty,
    Closed(Room),
}

/// The cells reached from a start, within a cube that no room can leave.
#[derive(Debug)]
struct AirCells {
    corner: IVec3,
    bits: Box<[u64; Self::WORDS]>,
}

impl AirCells {
    /// A room extends up to its limit in either direction, and the flood one cell beyond.
    const SIZE: i32 = 2 * Room::LIMIT + 1;
    const WORDS: usize = (Self::SIZE.pow(3) as usize).div_ceil(64);

    /// Start with nothing but the cell in the middle.
    fn around(start: IVec3) -> Self {
        let mut air = Self {
            corner: start - Room::LIMIT,
            bits: Box::new([0; Self::WORDS]),
        };
        air.insert(start);
        air
    }

    /// Locate the word and the bit of a cell inside the cube.
    fn slot(&self, cell: IVec3) -> Option<(usize, u64)> {
        let at = cell - self.corner;
        let inside = at.cmpge(IVec3::ZERO) & at.cmplt(IVec3::splat(Self::SIZE));
        inside.all().then(|| {
            let index = at.dot(IVec3::new(1, Self::SIZE.pow(2), Self::SIZE));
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
#[derive(Clone, Debug)]
struct Reach {
    /// Encloses the space and its walls.
    body: Span,
    /// The heights between which each vertical line was searched for the sky. They stay
    /// apart, or one window would tie the space to everything above its roof.
    skies: HashMap<IVec2, Span>,
}

impl From<IVec3> for Reach {
    /// Start with a single cell.
    fn from(cell: IVec3) -> Self {
        Self {
            body: cell.into(),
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
        let cell = Span::from(cell);
        self.body.overlaps(&cell)
            || self
                .skies
                .get(&cell.min.xz())
                .is_some_and(|sky| sky.overlaps(&cell))
    }

    /// Check whether the answer depends on any cell of a box.
    fn overlaps(&self, span: &Span) -> bool {
        self.body.overlaps(span)
            || self.skies.values().any(|sky| sky.overlaps(span))
    }

    /// List the chunk columns with cells that matter.
    fn columns(&self) -> impl Iterator<Item = IVec2> + use<> {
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
    air: AirCells,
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
        let mut air = AirCells::around(start.0);
        let space = match surveyor.read(start.0) {
            None => Space::Unknown,
            Some(def) if Face::ALL.iter().all(|&face| def.seals(face)) => {
                Space::Filled
            },
            Some(def) => surveyor.flood(Step::new(start, def), &mut air).0,
        };
        let reach = surveyor.reach;
        tracing::trace!("surveyed the space at {start:?}: {space:?}");
        Self { space, air, reach }
    }

    /// Check whether a cell shares the air of this space.
    pub fn contains(&self, pos: BlockPos) -> bool {
        self.air.contains(pos.0)
    }
}

/// The way out of a drafty space, as seen from one of its cells.
#[derive(Debug)]
pub struct Draft {
    /// A hint for people: the side by which the air leaves the space, with the gap behind it.
    ///
    /// The gap is the last cell squeezed between two opposite walls on the way from the
    /// start to the first cell beyond the limit, such as a hole or an open door. Without
    /// any, the leak is the top of the first cell under the open sky, and below the ground
    /// just the side where the air passes the limit. The way leads straight up if it can.
    pub leak: AirSide,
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
        let leak = surveyor.leak(Step::new(start, def))?;
        let reach = surveyor.reach;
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
        let def = cells.and_then(|c| self.blocks.def(c.get(pos.local())));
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
    /// Return all steps as well, the last of which is then the one beyond the limit.
    ///
    /// The way goes on beside unloaded terrain, so that the kind of the space does not
    /// depend on the cell where the flood starts.
    fn flood(
        &mut self,
        start: Step<'a>,
        air: &mut AirCells,
    ) -> (Space, Vec<Step<'a>>) {
        let mut span = Span::from(start.cell);
        let mut trail = vec![start];
        let mut sunlit = Vec::new();
        // Doubles add up these few digits exactly, whatever the order.
        let (mut walls, mut warmth) = (0_u32, 0_f64);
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
                        let cell = next;
                        trail.push(Step { cell, def, from });
                        span.include(next);
                        if span.size().max_element() > Room::LIMIT {
                            return (Space::Drafty, trail);
                        }
                    },
                    Side::Shut(wall) => {
                        walls += 1;
                        warmth += f64::from(wall.insulation);
                        // Only a whole transparent block closes a side and passes light,
                        // so it is always the one next to the cell.
                        if wall.passes_light(face.opposite())
                            && wall.passes_light(face)
                            && self.shines_into(next + face.normal(), face)
                        {
                            sunlit.push((BlockPos(cell), face));
                        }
                    },
                }
            }
            index += 1;
        }
        if self.unknown {
            return (Space::Unknown, trail);
        }
        // Every start finds the windows in another order.
        sunlit.sort_unstable_by_key(|(pos, face)| {
            (pos.0.to_array(), *face as u8)
        });
        let room = Room::builder()
            .span(span)
            .cells(trail.len())
            .sunlit(sunlit.into())
            .insulation((warmth / f64::from(walls)) as f32)
            .build();
        (Space::Closed(room), trail)
    }

    /// Check whether daylight falls through a window from the cell on its outer side.
    fn shines_into(&mut self, outside: IVec3, face: Face) -> bool {
        // The search comes first, because it notes all cells that it looks at.
        self.sees_sky(outside)
            && self
                .look(outside)
                .is_some_and(|def| def.passes_light(face.opposite()))
    }

    /// Search upwards from a cell for the first thing that keeps the light out.
    fn sees_sky(&mut self, cell: IVec3) -> bool {
        let mut at = cell;
        let open = loop {
            if at.y >= WORLD_HEIGHT {
                break true;
            }
            // The light comes in from above and only has to get through the blocks there.
            if !self.look(at).is_some_and(|def| {
                def.passes_light(Face::Up)
                    && (at == cell || def.passes_light(Face::Down))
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

    /// Follow the air from a cell to the leak of its space. See [`Draft::leak`] for the choice.
    fn leak(&mut self, start: Step<'a>) -> Option<AirSide> {
        // Straight up is a way out nearly everywhere outdoors, and spares the flood there.
        let mut trail = vec![start];
        while trail.len() <= Room::LIMIT as usize
            && let Some(&Step { cell, def, .. }) = trail.last()
            && let Side::Open(def) = self.side(cell, def, Face::Up)
        {
            let from = Some((trail.len() - 1, Face::Up));
            let cell = cell + IVec3::Y;
            trail.push(Step { cell, def, from });
        }
        if trail.len() <= Room::LIMIT as usize {
            let start = trail.swap_remove(0);
            let mut air = AirCells::around(start.cell);
            let (space, flooded) = self.flood(start, &mut air);
            if space != Space::Drafty {
                return None;
            }
            trail = flooded;
        }
        Some(self.way_out(&trail))
    }

    /// Choose the leak on a trail that ends beyond the limit.
    fn way_out(&mut self, trail: &[Step<'a>]) -> AirSide {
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
        let gap = way.iter().rfind(|step| {
            // The order of the faces keeps opposite ones together.
            Face::ALL.as_chunks::<2>().0.iter().any(|pair| {
                pair.iter().all(|&face| {
                    let side = self.side(step.cell, step.def, face);
                    matches!(side, Side::Shut(_))
                })
            })
        });
        // From within the gap the way out is the next step.
        gap.and_then(|step| {
            entry(step).or_else(|| way.get(1).and_then(|next| entry(next)))
        })
        .or_else(|| {
            let roofless = way.iter().find(|step| self.sees_sky(step.cell))?;
            Some((BlockPos(roofless.cell), Face::Up))
        })
        .or_else(|| entry(trail.last()?))
        .expect("a flood passes the limit after its first step")
    }
}

/// Remember every space that somebody asked for, until a block changes in its reach.
///
/// Nothing happens without a question: a change only drops the answers that it may touch.
/// The owner reports all changes of the terrain that [`Self::survey`] reads.
#[derive(Debug, Default)]
pub struct Rooms {
    /// Each answer is listed under all columns in its reach, which are four at most.
    /// The oldest comes first.
    columns: HashMap<IVec2, Vec<Arc<Survey>>>,
    /// The last answer for a cell without a layer, above the world or not loaded yet. No
    /// unload would ever release it from a list.
    adrift: Option<Arc<Survey>>,
    /// The ways out from single cells of drafty spaces, the oldest first.
    drafts: Vec<Draft>,
}

impl Rooms {
    /// How many answers one column keeps, at about three kilobytes each.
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
        let known = self.columns.get(&pos.chunk().0.xz());
        let mut known = known.into_iter().flatten().chain(&self.adrift);
        if let Some(survey) = known.find(|survey| survey.contains(pos)) {
            return Arc::clone(survey);
        }
        let survey = Arc::new(Survey::new(pos, blocks, &layer));
        if layer(pos.chunk()).is_some() {
            self.remember(&survey);
        } else {
            self.adrift = Some(Arc::clone(&survey));
        }
        survey
    }

    /// Find the way out of a drafty space from this very cell. Any other space has none.
    pub fn leak<'a>(
        &mut self,
        pos: BlockPos,
        blocks: &'a BlockRegistry,
        layer: impl Fn(ChunkPos) -> Option<&'a ChunkCells>,
    ) -> Option<AirSide> {
        if self.survey(pos, blocks, &layer).space != Space::Drafty {
            return None;
        }
        if let Some(known) = self.drafts.iter().find(|it| it.start == pos) {
            return Some(known.leak);
        }
        let draft = Draft::new(pos, blocks, layer)?;
        let leak = draft.leak;
        if self.drafts.len() >= Self::DRAFTS {
            self.drafts.remove(0);
        }
        self.drafts.push(draft);
        Some(leak)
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
        let column = chunk.0.xz();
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
        self.invalidate(chunk.0.xz(), |reach| reach.overlaps(&layer));
    }

    /// Drop the answers that depend on a column which leaves.
    pub fn unload(&mut self, column: IVec2) {
        let mut span = Span::from(ChunkPos(column.extend(0).xzy()));
        span.include(span.max.with_y(CHUNK_LAYERS * CHUNK_SIZE - 1));
        self.invalidate(column, |reach| reach.overlaps(&span));
    }

    /// Drop everything that a change in this column touches.
    fn invalidate(&mut self, column: IVec2, touches: impl Fn(&Reach) -> bool) {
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
    fn remember(&mut self, survey: &Arc<Survey>) {
        for column in survey.reach.columns() {
            let known = self.columns.entry(column).or_default();
            if known.len() >= Self::PER_COLUMN
                && let Some(oldest) = known.first().map(Arc::clone)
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
