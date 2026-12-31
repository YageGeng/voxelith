//! Fresh water in channels. Nothing flows from tick to tick: an edit or a new layer decides
//! once for the channels around it whether they are full or empty. Only what is too much for
//! one tick goes on in the next ones.
use std::collections::VecDeque;

use bevy::{
    math::Vec3Swizzles,
    platform::collections::{HashMap, HashSet, hash_map::Entry},
    prelude::*,
};
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockId, BlockPos, COLUMN_CELLS, CellState, Chunk, ChunkPos, ColumnPos,
    Flow, Machine, Span,
};

use crate::{
    ChunkMap, environment::Environment, terrain::TerrainWriter, world::Registry,
};

/// What a block means to the water in a channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Course {
    /// Nothing gets through.
    Dam,
    /// A lake, frozen or not, which fills every channel beside it.
    Lake,
    /// A channel or an open gate with its look after the next change of the water, and
    /// whether it is full now.
    Channel { full: bool, other: BlockId },
}

impl Course {
    /// Look up what a block means to the water.
    fn of(block: BlockId, courses: &[Self]) -> Self {
        let course = courses.get(usize::from(block.0));
        course.copied().unwrap_or(Self::Dam)
    }

    /// Tell whether water runs here at all, or could.
    fn is_channel(self) -> bool {
        matches!(self, Self::Channel { .. })
    }

    /// Tell whether this means the same to all others around, and shows the right water if
    /// the other did.
    fn is_like(self, other: Self) -> bool {
        match (self, other) {
            (Self::Channel { full, .. }, Self::Channel { full: now, .. }) => {
                full == now
            },
            _ => self == other,
        }
    }
}

impl TerrainWriter<'_, '_> {
    /// Write down what all edits since the last time do to the channels around them. Tells how many
    /// have changed, and how many more there is time to look at.
    fn follow_channels(
        &mut self,
        environment: &mut Environment,
    ) -> (usize, usize) {
        let Self {
            channels, chunks, ..
        } = self;
        let edits = channels.edits.len();
        let (cells, left) = channels.follow_edits(chunks);
        let written = cells.len();
        if written > 0 {
            tracing::debug!(
                "{edits} edits changed the water in {written} channels"
            );
            self.commit(environment, &cells);
        }
        (written, left)
    }
}

/// The channels that somebody has to look at again.
#[derive(Resource, TypedBuilder)]
#[builder(builder_method(vis = ""), builder_type(vis = ""))]
pub(crate) struct Channels {
    /// What each block of this session means to the water, by its ID.
    courses: Box<[Course]>,
    /// Cells in or beside a channel that somebody has changed in this tick, however often.
    #[builder(default)]
    edits: HashSet<BlockPos>,
    /// Channels that have been published lately, in the order of their layers. Those without
    /// a doubt any more are only still in here because nobody has got to them.
    #[builder(default)]
    queue: VecDeque<BlockPos>,
    /// What can be wrong of those, each with the number of steps up to which the channels
    /// around it can be as well.
    #[builder(default)]
    doubts: HashMap<BlockPos, usize>,
    /// Published channels that are wrong, by their columns, and whether they should be full.
    #[builder(default)]
    flips: HashMap<ColumnPos, HashMap<BlockPos, bool>>,
    /// How many channels the steps of this tick have changed and looked at so far.
    #[builder(default)]
    rushed: (usize, usize),
}

impl FromWorld for Channels {
    /// Look at every block of the session once.
    fn from_world(world: &mut World) -> Self {
        let simulation = &world.resource::<Environment>().simulation;
        let lakes =
            [simulation.model.blocks.water, simulation.model.blocks.ice];
        let blocks = &world.resource::<Registry>().0.blocks;
        let power = &world.resource::<Registry>().0.power;
        // Water runs out of the top of a pump as out of a lake.
        let pours = |id| power.machine(id).is_some_and(Machine::pours);
        let courses = blocks.iter().map(|(id, def)| match def.flow() {
            _ if lakes.contains(&id) || pours(id) => Course::Lake,
            Some(Flow::Dry(other)) => Course::Channel { full: false, other },
            Some(Flow::Wet(other)) => Course::Channel { full: true, other },
            Some(Flow::Shut) | None => Course::Dam,
        });
        Self::builder().courses(courses.collect()).build()
    }
}

impl Channels {
    /// The most published channels that one tick looks at, together with those around its
    /// edits. That is more than twice of what a single doubt can take.
    const SEARCH: usize = 40_000;
    /// How far around an edit somebody has to look. The water changes at most
    /// [`Flow::LENGTH`] cells away, and the lakes that matter there can be as far again.
    const WAY: usize = 2 * Flow::LENGTH;
    /// After so many changes one tick begins no more. All that a single edit does fits in.
    const WRITES: usize = 5_000;
    const SIDES: [IVec3; 4] = [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z];

    /// Look up what a block means to the water.
    fn course(&self, block: BlockId) -> Course {
        Course::of(block, &self.courses)
    }

    /// Tell whether there is a channel in a cell.
    fn is_channel(&self, pos: BlockPos, chunks: &ChunkMap) -> bool {
        let block = chunks.block(pos);
        block.is_some_and(|id| self.course(id).is_channel())
    }

    /// Doubt a channel together with all others up to so many steps away from it.
    fn doubt(&mut self, pos: BlockPos, reach: usize) {
        match self.doubts.entry(pos) {
            Entry::Occupied(mut known) => {
                let known = known.get_mut();
                *known = reach.max(*known);
            },
            Entry::Vacant(entry) => {
                entry.insert(reach);
                self.queue.push_back(pos);
            },
        }
    }

    /// Tell whether only the water in a channel has come or gone.
    pub(crate) fn is_flip(&self, old: BlockId, new: BlockId) -> bool {
        matches!(self.course(old), Course::Channel { other, .. } if other == new)
    }

    /// Remember an edit that can change the water in the channels around it. Water that
    /// comes or goes is no such edit.
    pub(crate) fn note(&mut self, pos: BlockPos, old: BlockId, new: BlockId) {
        if !self.is_flip(old, new)
            && !self.course(old).is_like(self.course(new))
        {
            self.edits.insert(pos);
        }
    }

    /// Look at all channels in and beside a layer that has just been published.
    ///
    /// Somebody can have dug up the lake or shut the gate while the layer was away, and a
    /// crash can have saved the two ends of a channel at different times. Beyond the layer,
    /// only what leads over its rim can have changed.
    pub(crate) fn load(&mut self, layer: ChunkPos, chunks: &ChunkMap) {
        let own = Span::from(layer);
        let around = own.grown(IVec3::new(1, 0, 1));
        let found = around.find(
            |pos| Some(&chunks.0.get(&pos)?.cells),
            |id| self.course(id).is_channel(),
        );
        for (pos, _) in found {
            let inside = own.min.xz().cmplt(pos.0.xz()).all()
                && pos.0.xz().cmplt(own.max.xz()).all();
            self.doubt(pos, if inside { 0 } else { Flow::LENGTH });
        }
    }

    /// Fill and empty the channels around all changes since the last tick. What an edit does
    /// is over before anybody can save the world. Where somebody has built more channels than
    /// one tick can look at, those that have just been published follow in the next ones.
    pub(crate) fn settle(
        mut terrain: TerrainWriter<'_, '_>,
        mut environment: ResMut<'_, Environment>,
    ) {
        // The steps of this tick have used up some of the time already.
        let (before, looked) = std::mem::take(&mut terrain.channels.rushed);
        let channels = &*terrain.channels;
        if channels.edits.is_empty()
            && channels.queue.is_empty()
            && channels.flips.is_empty()
        {
            return;
        }
        let (mut written, mut left) = terrain.follow_channels(&mut environment);
        written += before;
        left = left.saturating_sub(looked);
        let TerrainWriter {
            channels, chunks, ..
        } = &mut terrain;
        channels.search(chunks, left);
        let cells = channels.take_flips(chunks, written);
        if !cells.is_empty() {
            let rest = channels.queue.len();
            tracing::debug!(
                "the water in {} published channels changed, and {rest} wait",
                cells.len()
            );
            terrain.commit(&mut environment, &cells);
        }
    }

    /// Begin with all time for the next tick, whatever the steps of a night have taken.
    pub(crate) fn rest(&mut self) {
        self.rushed = (0, 0);
    }

    /// Fill and empty the channels around the edits of one step, but leave everything else to
    /// [`Self::settle`], which only has so much time in each tick.
    pub(crate) fn rush(
        mut terrain: TerrainWriter<'_, '_>,
        mut environment: ResMut<'_, Environment>,
    ) {
        if !terrain.channels.edits.is_empty() {
            let (written, left) = terrain.follow_channels(&mut environment);
            let rushed = &mut terrain.channels.rushed;
            rushed.0 += written;
            rushed.1 += Self::SEARCH - left;
        }
    }

    /// Find out what all edits of this tick change. Tell as well how many more channels there
    /// is time to look at.
    ///
    /// The edits get all the time that they need, because the world can be saved right after
    /// them. Only so many requests of each player count in a tick.
    fn follow_edits(
        &mut self,
        chunks: &ChunkMap,
    ) -> (Vec<(BlockPos, CellState)>, usize) {
        let edits = std::mem::take(&mut self.edits);
        let mut survey = Surveyor::new(self, chunks);
        for edit in edits {
            for step in std::iter::once(IVec3::ZERO).chain(Self::SIDES) {
                survey.start(BlockPos(edit.0 + step));
            }
        }
        survey.follow(Self::WAY, usize::MAX);
        let survey = survey.finish();
        let mut cells = Vec::new();
        for (reach, fills) in self.learn(&survey) {
            // Whatever is wrong farther away has been so before, and can wait for its turn.
            if reach.steps < Flow::LENGTH {
                cells.extend(self.flipped(reach.pos, fills, chunks));
            } else {
                self.flip_later(reach.pos, fills);
            }
        }
        (cells, Self::SEARCH.saturating_sub(survey.reached.len()))
    }

    /// Remember a channel that is wrong until there is time for it.
    fn flip_later(&mut self, pos: BlockPos, fills: bool) {
        let flips = self.flips.entry(pos.column()).or_default();
        flips.insert(pos, fills);
    }

    /// Clear up as many doubts about published channels as there is time for.
    fn search(&mut self, chunks: &ChunkMap, most: usize) {
        let mut starts = Vec::new();
        let mut survey = Surveyor::new(self, chunks);
        let mut queue = self.queue.iter();
        while !survey.is_partial()
            && survey.reached.len().max(starts.len()) < most
            && let Some(&start) = queue.next()
        {
            starts.push(start);
            // One look settles all doubts near each other.
            if self.doubts.contains_key(&start) && !survey.knows(start) {
                survey.start(start);
                survey.follow(usize::MAX, most);
            }
        }
        let survey = survey.finish();
        self.queue.drain(..starts.len());
        for (reach, fills) in self.learn(&survey) {
            self.flip_later(reach.pos, fills);
        }
        // There was not enough time for the last ones. They are the first of the next tick.
        for start in starts.into_iter().rev() {
            if !self.doubts.contains_key(&start) {
                continue;
            }
            if self.is_channel(start, chunks) {
                self.queue.push_front(start);
            } else {
                self.doubts.remove(&start);
            }
        }
    }

    /// Take over what somebody has found out for sure. List the channels that are wrong, and
    /// whether they should be full.
    fn learn<'a>(&mut self, survey: &'a Survey) -> Vec<(&'a Reach, bool)> {
        let mut wrong = Vec::new();
        let water = survey.fed.iter().zip(&survey.open);
        let reached = survey.reached.iter().enumerate();
        for ((place, reach), (&fills, &open)) in reached.zip(water) {
            if !survey.is_sure(place, reach.steps) {
                continue;
            }
            if let Some(doubt) = self.doubts.get(&reach.pos)
                && survey.is_sure(place, reach.steps + doubt)
            {
                self.doubts.remove(&reach.pos);
            }
            if let Some(flips) = self.flips.get_mut(&reach.pos.column()) {
                flips.remove(&reach.pos);
            }
            let Course::Channel { full, .. } = self.course(reach.block) else {
                continue;
            };
            // Nobody knows whether water comes from there, so whatever is here stays.
            if fills != full && !(full && open) {
                wrong.push((reach, fills));
            }
        }
        wrong
    }

    /// Look up what a channel turns into to be full or empty. It can be so already, another
    /// block by now, or out of memory.
    fn flipped(
        &self,
        pos: BlockPos,
        fills: bool,
        chunks: &ChunkMap,
    ) -> Option<(BlockPos, CellState)> {
        match self.course(chunks.block(pos)?) {
            Course::Channel { full, other } if full != fills => {
                Some((pos, other.into()))
            },
            _ => None,
        }
    }

    /// Take as many of the other changes as this tick still has time for after those of its
    /// edits, column by column, because each of them has all of its fields looked at.
    fn take_flips(
        &mut self,
        chunks: &ChunkMap,
        written: usize,
    ) -> Vec<(BlockPos, CellState)> {
        let most = Self::WRITES.saturating_sub(written);
        let mut cells = Vec::new();
        let mut all = std::mem::take(&mut self.flips);
        all.retain(|_, flips| {
            if cells.len() < most {
                flips.retain(|&pos, &mut fills| {
                    let waits = cells.len() >= most;
                    if !waits {
                        cells.extend(self.flipped(pos, fills, chunks));
                    }
                    waits
                });
            }
            !flips.is_empty()
        });
        self.flips = all;
        cells
    }
}

/// What somebody has found out about the channels in some places.
#[derive(TypedBuilder)]
struct Survey {
    /// In each place the nearest ones come first.
    reached: Vec<Reach>,
    /// Which of them get water from a lake.
    fed: Vec<bool>,
    /// Which of them could get some from land that is not in memory.
    open: Vec<bool>,
    /// Where the last place begins, if there was no time to come to the end of its channels.
    /// Then everything around those that are fewer steps away than this has been seen.
    #[builder(default)]
    depth: Option<(usize, usize)>,
}

/// A channel on the way of a survey.
#[derive(TypedBuilder)]
struct Reach {
    pos: BlockPos,
    block: BlockId,
    /// The cells between here and the beginning.
    steps: usize,
    /// The level that it is in.
    level: usize,
    /// Where the channels beside it are in the list, as far as somebody has looked.
    #[builder(default)]
    beside: [Option<usize>; 4],
}

/// One level of a chunk. Water never leaves its height, so that nearly all of its steps stay
/// in here, and only those over the rim have to look for the next chunk.
struct Level<'a> {
    /// Nothing if it is not in memory.
    chunk: Option<&'a Chunk>,
    /// Where the channels in its cells are in the list, if somebody has been there.
    places: Places,
}

/// The channels of a level by the numbers of their cells. Most levels only have a few of them,
/// while others are full.
enum Places {
    Few(Vec<(usize, u32)>),
    /// One entry for every cell. [`Places::NONE`] stands for no channel.
    Many(Box<[u32]>),
}

impl Places {
    const NONE: u32 = u32::MAX;
    /// As many entries as it takes no longer to go through than to look one up.
    const FEW: usize = 16;

    /// Look up the channel in a cell.
    fn get(&self, cell: usize) -> Option<usize> {
        let place = match self {
            Self::Few(all) => all.iter().find(|it| it.0 == cell)?.1,
            Self::Many(all) => *all.get(cell)?,
        };
        (place != Self::NONE).then_some(place as usize)
    }

    /// Remember the channel in a cell without any so far.
    fn insert(&mut self, cell: usize, place: usize) {
        let place = u32::try_from(place).expect("fewer channels than cells");
        if let Self::Few(all) = self {
            if all.len() < Self::FEW {
                all.push((cell, place));
                return;
            }
            let mut many = vec![Self::NONE; COLUMN_CELLS];
            for &(cell, place) in &*all {
                if let Some(slot) = many.get_mut(cell) {
                    *slot = place;
                }
            }
            *self = Self::Many(many.into());
        }
        if let Self::Many(all) = self
            && let Some(slot) = all.get_mut(cell)
        {
            *slot = place;
        }
    }
}

/// Somebody who follows the channels, one place after the other.
#[derive(TypedBuilder)]
struct Surveyor<'a> {
    courses: &'a [Course],
    chunks: &'a ChunkMap,
    #[builder(default)]
    levels: Vec<Level<'a>>,
    /// Which level is which, by the chunk and the height in it.
    #[builder(default)]
    known: HashMap<(ChunkPos, u8), usize>,
    #[builder(default)]
    reached: Vec<Reach>,
    /// Channels beside a lake.
    #[builder(default)]
    fed: Vec<usize>,
    /// Channels beside land that nobody can see now.
    #[builder(default)]
    open: Vec<usize>,
    /// How many channels have been followed to those beside them.
    #[builder(default)]
    next: usize,
    /// See [`Survey::depth`].
    #[builder(default)]
    depth: Option<(usize, usize)>,
}

impl<'a> Surveyor<'a> {
    /// Begin without any place.
    fn new(channels: &'a Channels, chunks: &'a ChunkMap) -> Self {
        let courses = &channels.courses;
        Self::builder().courses(courses).chunks(chunks).build()
    }

    /// Tell whether somebody has already been in a cell.
    fn knows(&self, pos: BlockPos) -> bool {
        let index = pos.local();
        let level = self.known.get(&(pos.chunk(), index.xyz().1));
        let level = level.and_then(|&level| self.levels.get(level));
        level.is_some_and(|it| it.places.get(index.column()).is_some())
    }

    /// Find the level of a cell.
    fn level(&mut self, pos: BlockPos) -> usize {
        let (chunk, (_, y, _)) = (pos.chunk(), pos.local().xyz());
        *self.known.entry((chunk, y)).or_insert_with(|| {
            self.levels.push(Level {
                chunk: self.chunks.0.get(&chunk),
                places: Places::Few(Vec::new()),
            });
            self.levels.len() - 1
        })
    }

    /// Look into a cell of a level so many steps from the beginning, and go on from there
    /// later if it has a channel. Tell what there is.
    fn visit(&mut self, pos: BlockPos, level: usize, steps: usize) -> Beside {
        let index = pos.local();
        let Some(Level {
            chunk: Some(chunk),
            places,
        }) = self.levels.get_mut(level)
        else {
            return Beside::Unknown;
        };
        if let Some(place) = places.get(index.column()) {
            return Beside::Channel(place);
        }
        let block = chunk.get(index);
        match Course::of(block, self.courses) {
            Course::Dam => Beside::Dam,
            Course::Lake => Beside::Lake,
            Course::Channel { .. } => {
                let reach = Reach::builder().pos(pos).block(block);
                let next = self.reached.len();
                self.reached.push(reach.steps(steps).level(level).build());
                places.insert(index.column(), next);
                Beside::Channel(next)
            },
        }
    }

    /// Begin at a cell, if it has a channel.
    fn start(&mut self, pos: BlockPos) {
        let level = self.level(pos);
        self.visit(pos, level, 0);
    }

    /// Follow the channels from the places that are new, up to so many steps and until about
    /// so many channels are known.
    fn follow(&mut self, way: usize, most: usize) {
        let first = self.next;
        while let Some(&Reach {
            pos, steps, level, ..
        }) = self.reached.get(self.next)
        {
            if steps >= way || self.reached.len() >= most {
                self.depth = Some((first, steps));
                break;
            }
            let beside = Channels::SIDES.map(|side| {
                let at = BlockPos(pos.0 + side);
                let level = if at.chunk() == pos.chunk() {
                    level
                } else {
                    self.level(at)
                };
                match self.visit(at, level, steps + 1) {
                    Beside::Channel(place) => return Some(place),
                    Beside::Lake => self.fed.push(self.next),
                    Beside::Unknown => self.open.push(self.next),
                    Beside::Dam => {},
                }
                None
            });
            if let Some(reach) = self.reached.get_mut(self.next) {
                reach.beside = beside;
            }
            self.next += 1;
        }
    }

    /// Tell whether there was no time to see all of the last place.
    fn is_partial(&self) -> bool {
        self.depth.is_some()
    }

    /// Work out where the water goes.
    fn finish(self) -> Survey {
        let Self {
            reached,
            fed,
            open,
            depth,
            ..
        } = self;
        let builder = Survey::builder()
            .fed(Survey::spread(fed, &reached))
            .open(Survey::spread(open, &reached));
        builder.reached(reached).depth(depth).build()
    }
}

impl Survey {
    /// Tell whether the water of all channels up to so many steps away is certain, for one
    /// of those that were reached. That takes a look at everything from where it could come.
    fn is_sure(&self, place: usize, steps: usize) -> bool {
        self.depth.is_none_or(|(first, depth)| {
            place < first || steps + Flow::LENGTH <= depth
        })
    }

    /// Follow the channels from these on, as far as the water of a lake goes, and mark all
    /// that it gets to.
    fn spread(from: Vec<usize>, reached: &[Reach]) -> Vec<bool> {
        let mut found = vec![false; reached.len()];
        let mut ring = from;
        for length in 0..Flow::LENGTH {
            let mut next = Vec::new();
            for place in ring {
                let Some((from, mark)) =
                    reached.get(place).zip(found.get_mut(place))
                else {
                    continue;
                };
                if std::mem::replace(mark, true) || length + 1 == Flow::LENGTH {
                    continue;
                }
                next.extend(from.beside.iter().flatten());
            }
            ring = next;
        }
        found
    }
}

/// What a channel touches.
enum Beside {
    /// Another channel, and its place in the list.
    Channel(usize),
    Lake,
    Dam,
    /// Land that is not in memory.
    Unknown,
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;
    use voxelith_core::{CHUNK_SIZE, Farm, FarmWater, Fertility};

    use super::*;
    use crate::{fire::Fires, tests::Harness};

    /// A flat world of channels without anybody in it.
    struct Plane(Harness);

    impl Plane {
        const Y: i32 = 40;

        /// Fill a square of this many chunks with empty channels, all joined already.
        fn new(name: &str, chunks: i32) -> Self {
            let mut plane = Self(Harness::new(name));
            let dry = plane.id("water-channel-nesw");
            let mut layer = Chunk::uniform(BlockId::AIR);
            for x in 0..CHUNK_SIZE {
                for z in 0..CHUNK_SIZE {
                    layer.set_environment(Self::at(x, z).local(), dry);
                }
            }
            let mut all = plane.0.app.world_mut().resource_mut::<ChunkMap>();
            for x in 0..chunks {
                for z in 0..chunks {
                    let pos = IVec3::new(x, Self::Y / CHUNK_SIZE, z);
                    all.0.insert(ChunkPos(pos), layer.clone());
                }
            }
            plane
        }

        /// Fill a square of this many chunks with channels, none of which touches another.
        fn islands(name: &str, chunks: i32) -> Self {
            let mut plane = Self::new(name, chunks);
            for (x, z) in (0..chunks * CHUNK_SIZE)
                .flat_map(|x| (0..chunks * CHUNK_SIZE).map(move |z| (x, z)))
                .filter(|(x, z)| (x + z) % 2 == 0)
            {
                plane.put(Self::at(x, z), BlockId::AIR);
            }
            plane
        }

        /// Fill a square of this many chunks with full channels that no lake feeds, between
        /// walls of rock.
        fn stale(name: &str, chunks: i32) -> Self {
            let mut plane = Self::new(name, chunks);
            let [wet, rock] =
                ["water-channel-wet-nesw", "granite"].map(|it| plane.id(it));
            let inner = 1..chunks * CHUNK_SIZE - 1;
            for (x, z) in (0..chunks * CHUNK_SIZE)
                .flat_map(|x| (0..chunks * CHUNK_SIZE).map(move |z| (x, z)))
            {
                let inside = inner.contains(&x) && inner.contains(&z);
                plane.put(Self::at(x, z), if inside { wet } else { rock });
            }
            plane
        }

        /// Put a block into a cell without anybody noticing.
        fn put(&mut self, at: BlockPos, block: BlockId) {
            let world = self.0.app.world_mut();
            let mut chunks = world.resource_mut::<ChunkMap>();
            let chunk = chunks.0.get_mut(&at.chunk()).unwrap();
            chunk.set_environment(at.local(), block);
        }

        /// Look up a block of the shipped pack.
        fn id(&self, code: &str) -> BlockId {
            let blocks = &self.0.app.world().resource::<Registry>().0.blocks;
            blocks.id(&format!("base:{code}")).expect(code)
        }

        /// Name a cell of the plane.
        fn at(x: i32, z: i32) -> BlockPos {
            BlockPos(IVec3::new(x, Self::Y, z))
        }

        /// Change one cell like a player does.
        fn set(&mut self, at: BlockPos, block: BlockId) {
            let world = self.0.app.world_mut();
            assert!(ChunkMap::set_block(world, at, block));
        }

        /// Put a field with its record into a cell, in a layer that may not be there yet.
        fn farm(&mut self, at: BlockPos) {
            let soil = self.id("farmland-medium");
            let world = self.0.app.world_mut();
            let mut chunks = world.resource_mut::<ChunkMap>();
            let chunk = chunks.0.entry(at.chunk());
            let chunk = chunk.or_insert_with(|| Chunk::uniform(BlockId::AIR));
            chunk.set_environment(at.local(), soil);
            let farm = Farm::tilled(Fertility::Medium, FarmWater::Dry, 0);
            chunk.farms.insert(at.local(), farm);
        }

        /// Let one tick pass for the channels, and count what still waits.
        fn settle(&mut self) -> usize {
            let world = self.0.app.world_mut();
            world.run_system_once(Channels::settle).unwrap();
            let channels = world.resource::<Channels>();
            let flips = channels.flips.values().map(HashMap::len);
            let waiting = channels.edits.len() + channels.doubts.len();
            waiting + flips.sum::<usize>()
        }

        /// Publish all layers at once, like after a long way through the world.
        fn load(&mut self) {
            let world = self.0.app.world_mut();
            world.resource_scope(|world, mut channels: Mut<'_, Channels>| {
                let map = world.resource::<ChunkMap>();
                for &pos in map.0.keys() {
                    channels.load(pos, map);
                }
            });
        }

        /// Settle everything, and print how many ticks that took and the longest of them.
        fn measure(&mut self, scene: &str) {
            let mut ticks = Vec::new();
            loop {
                let start = std::time::Instant::now();
                let left = self.settle();
                ticks.push(start.elapsed());
                if left == 0 {
                    break;
                }
            }
            let longest = ticks.iter().max();
            let sum: std::time::Duration = ticks.iter().sum();
            println!(
                "{scene}: {} ticks, at most {longest:?}, all {sum:?}",
                ticks.len()
            );
        }

        /// Tell whether a channel has water.
        fn is_full(&self, at: BlockPos) -> bool {
            let world = self.0.app.world();
            let block = world.resource::<ChunkMap>().block(at).unwrap();
            let course = world.resource::<Channels>().course(block);
            matches!(course, Course::Channel { full: true, .. })
        }
    }

    /// In every direction the water goes as far as the channel is long, and one tick is enough
    /// for the largest area that an edit can reach.
    #[test]
    fn water_spreads_evenly_and_leaves_at_once() {
        // Nobody knows what lies beyond the rim, so that has to be far away as well.
        let mut plane = Plane::new("channel-plane", 7);
        let [lake, rock] = ["water-fresh", "granite"].map(|it| plane.id(it));
        let middle = 7 * CHUNK_SIZE / 2;
        for (block, reach) in [(lake, Flow::LENGTH as i32), (rock, 0)] {
            plane.set(Plane::at(middle, middle), block);
            assert_eq!(plane.settle(), 0);
            for (x, z) in (0..2 * middle)
                .flat_map(|x| (0..2 * middle).map(move |z| (x, z)))
                .filter(|&at| at != (middle, middle))
            {
                let way = (x - middle).abs() + (z - middle).abs();
                let full = plane.is_full(Plane::at(x, z));
                assert_eq!(full, way <= reach, "{x} {z}");
            }
        }
    }

    /// However many edits there are in one tick, and however often in the same cell, each
    /// channel around them is looked at only once.
    #[test]
    fn a_crowd_of_edits_looks_once() {
        let mut plane = Plane::new("channel-crowd", 2);
        let [dry, rock] =
            ["water-channel-nesw", "granite"].map(|it| plane.id(it));
        let wide = 2 * CHUNK_SIZE;
        for (x, z) in (0..wide).flat_map(|x| (0..wide).map(move |z| (x, z))) {
            for y in 1..3 {
                plane.put(BlockPos(Plane::at(x, z).0 + IVec3::Y * y), dry);
            }
        }
        for count in [1, 40] {
            for (step, floor) in
                (0..count).flat_map(|step| (0..3).map(move |y| (step, y)))
            {
                let at = Plane::at(20 + step % 8, 20 + step / 8).0;
                let at = BlockPos(at + IVec3::Y * floor);
                for block in [rock, dry, rock, dry] {
                    plane.set(at, block);
                }
            }
            let world = plane.0.app.world_mut();
            world.resource_scope(|world, mut channels: Mut<'_, Channels>| {
                let edits = usize::try_from(3 * count).unwrap();
                assert_eq!(channels.edits.len(), edits);
                let map = world.resource::<ChunkMap>();
                let (_, left) = channels.follow_edits(map);
                let all = usize::try_from(3 * wide * wide).unwrap();
                assert_eq!(Channels::SEARCH - left, all, "{count} edits");
            });
        }
    }

    /// Whoever shuts a gate below more channels than one tick can look at has dry channels
    /// behind it in the same tick, while the backlog of a new land still waits.
    #[test]
    fn a_gate_shuts_in_one_tick_whatever_lies_above() {
        let mut plane = Plane::new("channel-gate", 8);
        let [lake, gate] =
            ["water-fresh", "sluice-gate"].map(|it| plane.id(it));
        let [x, z] = [4 * CHUNK_SIZE, 7 * CHUNK_SIZE + 8];
        // A single row leads out of the plane, over a gap, to some more channels.
        for other in 0..8 * CHUNK_SIZE {
            for row in z..8 * CHUNK_SIZE {
                if other != x || row > z + 20 {
                    plane.put(Plane::at(other, row), BlockId::AIR);
                }
            }
        }
        plane.set(Plane::at(x + 3, z - 1), lake);
        while plane.settle() > 0 {}
        let row = |plane: &Plane, place| plane.is_full(Plane::at(x, z + place));
        assert!((0..=20).all(|place| row(&plane, place)));
        plane.load();
        plane.set(Plane::at(x, z), gate);
        assert!(plane.settle() > 0);
        assert!(!(1..=20).any(|place| row(&plane, place)));
        assert!(plane.is_full(Plane::at(x, z - 1)));
    }

    /// An edit does not wait for the backlog around it, and does not bring all of that into
    /// its own tick either.
    #[test]
    fn an_edit_writes_only_what_it_reaches() {
        let mut plane = Plane::stale("channel-backlog", 3);
        plane.load();
        let wide = 3 * CHUNK_SIZE;
        let middle = wide / 2;
        let rock = plane.id("granite");
        plane.set(Plane::at(middle, middle), rock);
        let all: Vec<_> = (0..wide)
            .flat_map(|x| (0..wide).map(move |z| (x, z)))
            .collect();
        let left = |plane: &Plane| {
            let full = all.iter().filter(|&&(x, z)| {
                let at = Plane::at(x, z);
                plane.0.app.world().resource::<ChunkMap>().block(at)
                    != Some(rock)
                    && plane.is_full(at)
            });
            full.copied().collect::<Vec<_>>()
        };
        let before = left(&plane).len();
        assert!(before > Channels::WRITES);
        assert!(plane.settle() > 0);
        let rest = left(&plane);
        assert!(before - rest.len() <= Channels::WRITES);
        let near = |&(x, z): &(i32, i32)| {
            (x - middle).abs() + (z - middle).abs() <= Flow::LENGTH as i32
        };
        assert!(!rest.iter().any(near));
        while plane.settle() > 0 {}
        assert!(left(&plane).is_empty());
    }

    /// A lone channel takes no room for a whole level, and neither does land out of memory.
    #[test]
    fn sparse_levels_stay_small() {
        let mut plane = Plane::new("channel-sparse", 1);
        let dry = plane.id("water-channel");
        let corner = Plane::at(0, 0).0;
        let places: Vec<_> = (1..60)
            .map(|y| BlockPos(corner + IVec3::Y * 2 * y))
            .filter(|at| at.chunk() == Plane::at(0, 0).chunk())
            .collect();
        for &at in &places {
            plane.put(at, dry);
        }
        let world = plane.0.app.world();
        let channels = world.resource::<Channels>();
        let map = world.resource::<ChunkMap>();
        let mut surveyor = Surveyor::new(channels, map);
        for &at in &places {
            surveyor.start(at);
        }
        surveyor.follow(usize::MAX, usize::MAX);
        assert_eq!(surveyor.reached.len(), places.len());
        for level in &surveyor.levels {
            let Places::Few(all) = &level.places else {
                panic!("a whole level for one channel");
            };
            assert_eq!(all.capacity() > 0, level.chunk.is_some());
        }
        // A full level still finds every single one again.
        surveyor.start(Plane::at(3, 3));
        surveyor.follow(usize::MAX, usize::MAX);
        let all = COLUMN_CELLS + places.len();
        assert_eq!(surveyor.reached.len(), all);
        assert!((0..CHUNK_SIZE).all(|x| surveyor.knows(Plane::at(x, 31))));
        assert!(!surveyor.knows(Plane::at(32, 31)));
    }

    /// Thousands of channels that do not touch each other are only looked at once.
    #[test]
    fn lone_channels_settle_together() {
        let mut plane = Plane::islands("channel-islands", 12);
        plane.load();
        let waiting = plane.settle();
        assert!((1..=Channels::SEARCH).contains(&waiting), "{waiting}");
        assert_eq!(plane.settle(), 0);
        assert!(plane.0.app.world().resource::<Channels>().queue.is_empty());
    }

    /// More channels than one tick can look at take a few, and an edit does not wait for them.
    #[test]
    fn many_channels_settle_in_a_few_ticks() {
        let mut plane = Plane::new("channel-queue", 12);
        let lake = plane.id("water-fresh");
        plane.load();
        let mut waiting = plane.settle();
        assert!(waiting > Channels::SEARCH);
        let middle = 6 * CHUNK_SIZE;
        plane.set(Plane::at(middle, middle), lake);
        let mut ticks = 1;
        while waiting > 0 {
            let left = plane.settle();
            let way = Flow::LENGTH as i32;
            assert!(plane.is_full(Plane::at(middle + way, middle)));
            assert!(!plane.is_full(Plane::at(middle + way + 1, middle)));
            assert!(left < waiting, "{left} of {waiting} are left");
            waiting = left;
            ticks += 1;
        }
        assert!(ticks <= 60, "{ticks} ticks");
    }

    /// A channel that fills or empties changes no roof and no wall, so the fields below it
    /// only hear of the water, and the kilns of nothing.
    #[test]
    fn water_disturbs_nothing_that_it_does_not_reach() {
        let mut plane = Plane::new("channel-roof", 1);
        let lake = plane.id("water-fresh");
        let field = BlockPos(IVec3::new(5, 3, 5));
        plane.farm(field);
        // Whether the field has news, and whether the kilns do.
        let news = |plane: &mut Plane| {
            let world = plane.0.app.world_mut();
            let mut chunks = world.resource_mut::<ChunkMap>();
            let chunk = chunks.0.get_mut(&field.chunk()).unwrap();
            let dirty = std::mem::take(&mut chunk.dirty);
            let mut fires = world.resource_mut::<Fires>();
            [dirty, !fires.take_disturbed().is_empty()]
        };
        let mut fires = plane.0.app.world_mut().resource_mut::<Fires>();
        let pile = BlockPos(field.0 - IVec3::Y);
        fires.piles.entry(pile.column()).or_default().insert(pile);
        plane.set(Plane::at(4, 4), lake);
        news(&mut plane);
        assert_eq!(plane.settle(), 0);
        assert!(plane.is_full(Plane::at(5, 5)));
        assert_eq!(news(&mut plane), [false; 2]);
        // Another block over it is a new roof, or an old one that is gone.
        plane.set(Plane::at(5, 5), BlockId::AIR);
        assert_eq!(news(&mut plane), [true; 2]);
    }

    /// Print how long the worst cases take: a visit to a land full of channels, one full of
    /// lone channels, water for three floors at once, over eight floors of fields, and among
    /// thousands of kilns.
    #[test]
    #[ignore = "a measurement for release builds"]
    fn measure_a_plane_of_channels() {
        let mut plane = Plane::new("plane-visit", 12);
        plane.load();
        plane.measure("visit");
        let mut plane = Plane::islands("plane-islands", 12);
        plane.load();
        plane.measure("lone channels");
        let middle = 3 * CHUNK_SIZE;
        for (scene, floors, fields, kilns) in [
            ("one floor", 1, 0, 0),
            ("three floors", 3, 0, 0),
            ("fields", 1, 8, 0),
            ("kilns", 1, 0, 8192),
        ] {
            let mut plane = Plane::new(&format!("plane-{fields}"), 6);
            let mut fires = plane.0.app.world_mut().resource_mut::<Fires>();
            let piles = (0..kilns).map(|it| Plane::at(it % 90, 2 * (it / 90)));
            for at in piles.map(|at| BlockPos(at.0 - IVec3::Y * 30)) {
                fires.piles.entry(at.column()).or_default().insert(at);
            }
            let [lake, rock, dry] =
                ["water-fresh", "granite", "water-channel-nesw"]
                    .map(|it| plane.id(it));
            for (x, z) in (0..2 * middle)
                .flat_map(|x| (0..2 * middle).map(move |z| (x, z)))
            {
                for y in 1..floors {
                    let at = BlockPos(Plane::at(x, z).0 + IVec3::Y * y);
                    plane.put(at, dry);
                }
                for y in 0..fields {
                    plane.farm(BlockPos(IVec3::new(x, 3 * y + 1, z)));
                }
            }
            for block in [lake, rock] {
                for y in 0..floors {
                    let at = Plane::at(middle, middle).0 + IVec3::Y * y;
                    plane.set(BlockPos(at), block);
                }
                plane.measure(scene);
            }
        }
        // Edits that share hardly any channels.
        let mut plane = Plane::new("plane-edits", 6);
        let lake = plane.id("water-fresh");
        for step in [-60, 0, 60] {
            plane.set(Plane::at(middle + step, middle), lake);
        }
        plane.measure("three edits");
        let mut plane = Plane::stale("plane-stale", 3);
        plane.load();
        let rock = plane.id("granite");
        let middle = 3 * CHUNK_SIZE / 2;
        plane.set(Plane::at(middle, middle), rock);
        plane.measure("an edit in a backlog");
    }

    /// Print how long it takes when sixteen players each change a lake on three floors in the
    /// same tick: as far apart as their water goes, and all of them side by side.
    #[test]
    #[ignore = "a measurement for release builds"]
    fn measure_a_crowd_at_the_channels() {
        let wide = 12 * CHUNK_SIZE;
        for (scene, step) in [("sixteen lakes", 96), ("one crowd", 4)] {
            let mut plane = Plane::new(&format!("plane-crowd-{step}"), 12);
            let [lake, rock, dry] =
                ["water-fresh", "granite", "water-channel-nesw"]
                    .map(|it| plane.id(it));
            for (x, z) in (0..wide).flat_map(|x| (0..wide).map(move |z| (x, z)))
            {
                for y in 1..3 {
                    plane.put(BlockPos(Plane::at(x, z).0 + IVec3::Y * y), dry);
                }
            }
            for _ in 0..3 {
                for block in [lake, rock] {
                    for place in 0..48 {
                        let at = IVec3::new(place % 4, 0, place / 4 % 4) * step;
                        let at = at + IVec3::new(48, place / 16, 48);
                        plane.set(BlockPos(Plane::at(0, 0).0 + at), block);
                    }
                    plane.measure(scene);
                }
            }
        }
    }
}
