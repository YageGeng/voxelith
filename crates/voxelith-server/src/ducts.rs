//! Let liquid run down gutters and pipes into barrels.
//!
//! Nothing is on its way in between. Every half second the ways of all sources are followed
//! down once, and each end above a barrel with room takes a liter from the nearest of them. The
//! sources are those from the start of that round. If one runs dry, only the cells below it look
//! for another one. What nobody has loaded neither runs nor makes up for it later.
use bevy::{
    math::DVec3,
    platform::collections::{HashMap, HashSet},
    prelude::*,
};
use bevy_replicon::prelude::*;
use voxelith_core::{
    BlockDef, BlockId, BlockPos, ColumnPos, Content, Duct, Face, Facing, Feat,
    Flow, ItemId, ItemStack, Machine,
};
use voxelith_protocol::{BarrelChanged, PlayerPose, Runnel, TerrainEvent};

use crate::{
    ChunkMap, Interest, WorldClock, environment::Environment, reports::Reports,
    terrain::TerrainWriter, views::Locale,
};

/// Every gutter, pipe and tap in the loaded land, and what runs through them.
#[derive(Resource, Default)]
pub(crate) struct Ducts {
    /// All of them, by their columns.
    cells: HashMap<ColumnPos, HashSet<BlockPos>>,
    /// The seconds since the last liter. Less than none if nothing has run lately.
    waited: f32,
    /// What runs at each end since the last liter.
    running: HashMap<BlockPos, Runnel>,
    /// What clients see of that.
    shown: HashMap<BlockPos, (Entity, Runnel)>,
    /// The barrels in which anything has changed since clients have heard of them.
    stirred: HashSet<BlockPos>,
}

/// Where a liquid comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    /// A lake, or a channel with water from one.
    Lake,
    /// A barrel with an open tap.
    Barrel(BlockPos),
}

/// How a liquid gets into one cell by the shortest way.
#[derive(Clone, Copy, Debug)]
struct Arrival {
    source: Source,
    /// The cell before this one, unless the source is right here.
    from: Option<BlockPos>,
    /// How many cells it takes from the source on, this one included.
    steps: usize,
}

/// Look up the blocks along a way.
#[derive(Clone, Copy)]
struct Plumbing<'a> {
    chunks: &'a ChunkMap,
    content: &'a Content,
    /// The liquid in lakes and channels, if anything holds it.
    lake: Option<ItemId>,
}

/// Every cell that each liquid gets to.
#[derive(Default)]
struct Streams(HashMap<ItemId, HashMap<BlockPos, Arrival>>);

impl Ducts {
    /// So near an end somebody counts as the one who has built it.
    const WITNESS: f64 = 16.;
    /// The seconds between two looks at ducts through which nothing runs.
    const REST: f32 = 2.;

    /// Remember a duct that has come or gone.
    pub(crate) fn note(
        &mut self,
        pos: BlockPos,
        [old, new]: [BlockId; 2],
        content: &Content,
    ) {
        if content.is_duct(old) || content.is_duct(new) {
            // Whatever somebody has built or opened shows at once.
            self.waited = self.waited.max(0.);
        }
        if content.is_duct(new) {
            self.cells.entry(pos.column()).or_default().insert(pos);
        } else if content.is_duct(old)
            && let Some(cells) = self.cells.get_mut(&pos.column())
        {
            cells.remove(&pos);
            if cells.is_empty() {
                self.cells.remove(&pos.column());
            }
        }
    }

    /// Take over all ducts of a column that has just been published.
    pub(crate) fn load(&mut self, column: ColumnPos, ducts: Vec<BlockPos>) {
        if !ducts.is_empty() {
            self.cells.entry(column).or_default().extend(ducts);
        }
    }

    /// Forget the ducts of a column that goes to the disk.
    pub(crate) fn unload(&mut self, column: ColumnPos) {
        self.cells.remove(&column);
    }

    /// Remember to tell the clients about a barrel, once for everything in this tick. Nobody
    /// else sends them any news of it, or they could end up with a state in between.
    pub(crate) fn stir(&mut self, barrel: BlockPos) {
        self.stirred.insert(barrel);
    }

    /// Let a liter run out of every end as often as it takes.
    pub(crate) fn run(
        mut terrain: TerrainWriter<'_, '_>,
        environment: Res<'_, Environment>,
        (clock, fixed): (Res<'_, WorldClock>, Res<'_, Time<Fixed>>),
        players: Query<'_, '_, (Entity, &PlayerPose)>,
        mut reports: Reports<'_>,
    ) {
        let ducts = &mut *terrain.ducts;
        if clock.paused() {
            return;
        }
        if ducts.cells.is_empty() {
            ducts.running.clear();
            return;
        }
        ducts.waited += fixed.delta_secs();
        let liter = 1. / f32::from(Duct::FLOW);
        if ducts.waited < liter {
            return;
        }
        ducts.waited -= liter;
        ducts.running.clear();
        let mut ends = terrain.thirsty();
        if !ends.is_empty() {
            let water = environment.simulation.model.blocks.water;
            let content = &terrain.registry.0;
            let lake = content.liquids.of_source(water);
            let cells = terrain.ducts.cells.values().flatten().copied();
            let mut streams = terrain.plumbing(lake).follow(cells);
            ends.retain(|&end| {
                let ran = terrain.trickle(end, &streams);
                if let Some(Some((liquid, spent))) = ran {
                    terrain.plumbing(lake).bypass(&mut streams, liquid, spent);
                }
                ran.is_some()
            });
        }
        if ends.is_empty() {
            terrain.ducts.waited -= Self::REST;
        }
        for (player, pose) in &players {
            let near = |end: &BlockPos| {
                let at = end.0.as_dvec3() + DVec3::splat(0.5);
                pose.position.distance(at) < Self::WITNESS
            };
            if ends.iter().any(near) {
                reports.did(player, Feat::Flow);
            }
        }
    }

    /// Tell the clients once in a tick which ways run and what has become of the barrels,
    /// however many liters a night had.
    pub(crate) fn publish(
        mut ducts: ResMut<'_, Self>,
        chunks: Res<'_, ChunkMap>,
        clients: Query<'_, '_, (Entity, &'static Interest)>,
        mut events: MessageWriter<'_, ToClients<TerrainEvent>>,
        mut commands: Commands<'_, '_>,
    ) {
        if ducts.stirred.is_empty()
            && ducts.running.is_empty()
            && ducts.shown.is_empty()
        {
            return;
        }
        let Self {
            running,
            shown,
            stirred,
            ..
        } = &mut *ducts;
        for pos in stirred.drain() {
            let barrel = chunks.barrel(pos);
            let news = TerrainEvent::Barrel(BarrelChanged { pos, barrel });
            Interest::broadcast(&clients, &mut events, pos.chunk(), news);
        }
        shown.retain(|end, (entity, old)| {
            let Some(runnel) = running.get(end) else {
                commands.entity(*entity).despawn();
                return false;
            };
            if runnel != old {
                commands.entity(*entity).insert(runnel.clone());
                old.clone_from(runnel);
            }
            true
        });
        for (&end, runnel) in &*running {
            shown.entry(end).or_insert_with(|| {
                let place = Locale::of(end.0.as_dvec3());
                let replica = (Replicated, runnel.clone(), place);
                (commands.spawn(replica).id(), runnel.clone())
            });
        }
    }
}

impl TerrainWriter<'_, '_> {
    /// List the ends above barrels that take anything, in the same order every time, so that
    /// two ends share a source in the same way.
    fn thirsty(&self) -> Vec<BlockPos> {
        let ends = self.ducts.cells.values().flatten().copied();
        let mut ends: Vec<_> = ends
            .filter(|end| {
                let below = BlockPos(end.0 - IVec3::Y);
                self.barrel_holds(below).is_some_and(|holds| {
                    let barrel = self.chunks.barrel(below);
                    // Whatever soaks in there wants a measured amount.
                    barrel.sealed.is_none()
                        && barrel.goods.is_none()
                        && barrel.liters() < holds
                })
            })
            .collect();
        ends.sort_unstable_by_key(|it| it.0.to_array());
        ends
    }

    /// Look up the blocks along a way.
    fn plumbing(&self, lake: Option<ItemId>) -> Plumbing<'_> {
        Plumbing {
            chunks: &self.chunks,
            content: &self.registry.0,
            lake,
        }
    }

    /// Let one liter run out of an end into the barrel below, if anything gets there. Names the
    /// liquid and the barrel that it was the last one of.
    fn trickle(
        &mut self,
        end: BlockPos,
        streams: &Streams,
    ) -> Option<Option<(ItemId, BlockPos)>> {
        let below = BlockPos(end.0 - IVec3::Y);
        let holds = self.barrel_holds(below)?;
        let mut into = self.chunks.barrel(below);
        let wanted = into.liquid.map(|it| it.item);
        let (liquid, arrival) = streams.at(end, wanted)?;
        let (liter, spent) = match arrival.source {
            Source::Lake => {
                (ItemStack::fresh(liquid, 1, &self.registry.0)?, None)
            },
            Source::Barrel(from) => {
                let mut barrel = self.chunks.barrel(from);
                let liter = barrel.drain(1)?;
                barrel.stir(&self.registry.0);
                self.set_barrel(from, barrel);
                // The rest can have become something else.
                let dry = barrel.liquid.is_none_or(|it| it.item != liquid);
                (liter, dry.then_some((liquid, from)))
            },
        };
        into.fill(liter, holds);
        self.set_barrel(below, into);
        let way = streams.way(end, liquid);
        self.ducts.running.insert(end, Runnel { liquid, way });
        Some(spent)
    }
}

impl Streams {
    /// Find the nearest source of the wanted liquid, or of any, for an end.
    fn at(
        &self,
        end: BlockPos,
        wanted: Option<ItemId>,
    ) -> Option<(ItemId, Arrival)> {
        let found = self.0.iter().filter_map(|(&liquid, cells)| {
            let fits = wanted.is_none_or(|it| it == liquid);
            Some((liquid, *cells.get(&end).filter(|_| fits)?))
        });
        // The number of the liquid only settles a draw.
        found.min_by_key(|(liquid, arrival)| (arrival.steps, liquid.0))
    }

    /// List every cell from the source to an end that the liquid gets to.
    fn way(&self, end: BlockPos, liquid: ItemId) -> Vec<BlockPos> {
        let cells = self.0.get(&liquid);
        let before = |pos: &BlockPos| cells?.get(pos)?.from;
        let mut way: Vec<_> =
            std::iter::successors(Some(end), before).collect();
        way.reverse();
        way
    }
}

impl Plumbing<'_> {
    /// Look up a block with everything that is known about it.
    fn def(&self, pos: BlockPos) -> Option<&BlockDef> {
        self.content.blocks.def(self.chunks.block(pos)?)
    }

    /// Tell how liquid runs through a cell.
    fn duct(&self, pos: BlockPos) -> Option<Duct> {
        self.def(pos)?.duct()
    }

    /// Name the liquid that runs out of a neighbour without end.
    fn spring(&self, pos: BlockPos) -> Option<ItemId> {
        let block = self.chunks.block(pos)?;
        let def = self.content.blocks.def(block)?;
        if def.fluid {
            return self.content.liquids.of_source(block);
        }
        let machine = self.content.power.machine(block);
        let pours = machine.is_some_and(Machine::pours);
        self.lake
            .filter(|_| pours || matches!(def.flow(), Some(Flow::Wet(_))))
    }

    /// Find what runs into this very cell from outside of the ducts.
    fn source(&self, pos: BlockPos) -> Option<(Source, ItemId)> {
        let def = self.def(pos)?;
        match def.duct()? {
            Duct::OpenTap => {
                let ahead = Face::from(def.facing()?).normal();
                let from = BlockPos(pos.0 + ahead);
                self.def(from)?.barrel()?;
                let barrel = self.chunks.barrel(from);
                let open = barrel.sealed.is_none();
                let liquid = barrel.liquid.filter(|_| open)?.item;
                Some((Source::Barrel(from), liquid))
            },
            Duct::Gutter => {
                let liquid = Self::sides(pos).find_map(|at| self.spring(at));
                Some((Source::Lake, liquid?))
            },
            Duct::Pipe | Duct::Tap => None,
        }
    }

    /// List the four cells beside another one.
    fn sides(pos: BlockPos) -> impl Iterator<Item = BlockPos> {
        let sides = Facing::ALL.map(|side| Face::from(side).normal());
        sides.into_iter().map(move |side| BlockPos(pos.0 + side))
    }

    /// List the cells into which liquid runs on from this one.
    fn down(&self, pos: BlockPos) -> impl Iterator<Item = BlockPos> {
        // A tap takes nothing but what is in its barrel.
        let below = BlockPos(pos.0 - IVec3::Y);
        let falls = matches!(self.duct(below), Some(Duct::Gutter | Duct::Pipe));
        self.beside(pos).chain(falls.then_some(below))
    }

    /// List the cells from which liquid runs into this one.
    fn up(&self, pos: BlockPos) -> impl Iterator<Item = BlockPos> {
        let takes = matches!(self.duct(pos), Some(Duct::Gutter | Duct::Pipe));
        let above = BlockPos(pos.0 + IVec3::Y);
        let falls = takes && self.duct(above).is_some();
        self.beside(pos).chain(falls.then_some(above))
    }

    /// List the gutters beside a gutter, between which liquid runs both ways.
    fn beside(&self, pos: BlockPos) -> impl Iterator<Item = BlockPos> {
        let gutter = self.duct(pos) == Some(Duct::Gutter);
        Self::sides(pos).filter(move |&side| {
            gutter && self.duct(side) == Some(Duct::Gutter)
        })
    }

    /// Follow every liquid down from its sources, through each cell only once. The nearest
    /// source counts for a cell, and nothing gets farther than [`Duct::LENGTH`].
    fn follow(&self, cells: impl Iterator<Item = BlockPos>) -> Streams {
        let found = cells.filter_map(|pos| {
            let (source, liquid) = self.source(pos)?;
            Some((liquid, pos, source))
        });
        let mut found: Vec<_> = found.collect();
        found.sort_unstable_by_key(|it| it.1.0.to_array());
        let mut open: HashMap<ItemId, Vec<_>> = HashMap::default();
        for (liquid, pos, source) in found {
            let arrival = Arrival {
                source,
                from: None,
                steps: 1,
            };
            open.entry(liquid).or_default().push((pos, arrival));
        }
        let spread = |(liquid, open)| {
            let mut reached = HashMap::default();
            self.spread(&mut reached, open);
            (liquid, reached)
        };
        Streams(open.into_iter().map(spread).collect())
    }

    /// Lead one liquid on from some cells into all below that it has not reached yet, the
    /// shortest way first.
    fn spread(
        &self,
        reached: &mut HashMap<BlockPos, Arrival>,
        mut begin: Vec<(BlockPos, Arrival)>,
    ) {
        begin.sort_by_key(|(_, it)| it.steps);
        let mut begin = begin.into_iter().peekable();
        let mut open = Vec::new();
        for steps in 1..=Duct::LENGTH {
            while let Some(it) = begin.next_if(|(_, it)| it.steps == steps) {
                open.push(it);
            }
            for (pos, arrival) in std::mem::take(&mut open) {
                if reached.contains_key(&pos) {
                    continue;
                }
                reached.insert(pos, arrival);
                let next = Arrival {
                    from: Some(pos),
                    steps: steps + 1,
                    ..arrival
                };
                let down = self.down(pos);
                let down = down.filter(|down| !reached.contains_key(down));
                open.extend(down.map(|down| (down, next)));
            }
            if open.is_empty() && begin.peek().is_none() {
                return;
            }
        }
    }

    /// Give everything below a barrel that has run dry to the other sources. Nothing else
    /// changes, and no barrel becomes a source that has not been one before.
    fn bypass(&self, streams: &mut Streams, liquid: ItemId, dry: BlockPos) {
        let Some(reached) = streams.0.get_mut(&liquid) else {
            return;
        };
        let source = Source::Barrel(dry);
        let mut lost: Vec<_> = Self::sides(dry).collect();
        lost.retain(|pos| {
            reached.get(pos).is_some_and(|it| it.source == source)
                && reached.remove(pos).is_some()
        });
        let mut next = 0;
        while let Some(&pos) = lost.get(next) {
            for down in self.down(pos) {
                if reached.get(&down).is_some_and(|it| it.source == source) {
                    reached.remove(&down);
                    lost.push(down);
                }
            }
            next += 1;
        }
        // Whatever still runs beside or above them runs on into them.
        let begin = lost.iter().flat_map(|&pos| {
            let ways =
                self.up(pos).filter_map(|up| Some((up, reached.get(&up)?)));
            ways.filter(|(_, it)| it.steps < Duct::LENGTH).map(
                move |(up, it)| {
                    let arrival = Arrival {
                        from: Some(up),
                        steps: it.steps + 1,
                        ..*it
                    };
                    (pos, arrival)
                },
            )
        });
        let begin = begin.collect();
        self.spread(reached, begin);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::collections::BTreeMap;
    use std::sync::Arc;
    use voxelith_core::{Barrel, CellNote, Chunk, ChunkPos};

    /// Some ducts in empty air, by the places from the middle of a chunk.
    struct Loft {
        content: Arc<Content>,
        chunks: ChunkMap,
    }

    impl Loft {
        /// Build a few blocks.
        fn build(blocks: &[([i32; 3], &str)]) -> Self {
            let content = crate::tests::Harness::pack();
            let mut chunks = ChunkMap::default();
            let air = Chunk::uniform(BlockId::AIR);
            chunks.0.insert(ChunkPos(IVec3::ZERO), air);
            for &(at, code) in blocks {
                let pos = Self::at(at);
                let id = content.blocks.id(&format!("base:{code}"));
                let id = id.unwrap_or_else(|| panic!("no {code}"));
                let chunk = chunks.0.get_mut(&pos.chunk()).unwrap();
                chunk.set_edited(pos.local(), id);
            }
            Self { content, chunks }
        }

        /// Name a cell.
        fn at(at: [i32; 3]) -> BlockPos {
            BlockPos(IVec3::from(at) + 16)
        }

        /// List everything that liquid can run through.
        fn ducts(&self) -> impl Iterator<Item = BlockPos> {
            self.chunks.0.iter().flat_map(|(&layer, chunk)| {
                let found = chunk.cells.find(|id| self.content.is_duct(id));
                found.map(move |(index, _)| layer.block(index))
            })
        }

        /// Look up its blocks.
        fn plumbing(&self) -> Plumbing<'_> {
            Plumbing {
                chunks: &self.chunks,
                content: &self.content,
                lake: self.content.items.id("base:liquid-water"),
            }
        }

        /// Trace the way to an end, as the steps from its source.
        fn trace(
            &self,
            end: [i32; 3],
            wanted: Option<&str>,
        ) -> Option<Vec<IVec3>> {
            let id = |code: &str| {
                self.content.items.id(&format!("base:liquid-{code}"))
            };
            let plumbing = self.plumbing();
            let wanted = wanted.map(|code| id(code).expect(code));
            let streams = plumbing.follow(self.ducts());
            let (liquid, arrival) = streams.at(Self::at(end), wanted)?;
            let way = streams.way(Self::at(end), liquid);
            assert_eq!(way.len(), arrival.steps);
            Some(way.iter().map(|it| it.0 - 16).collect())
        }
    }

    /// Water finds its way down and sideways, the shortest one, and never up.
    #[test]
    fn water_only_runs_down() {
        let water = ([0, 5, 0], "water-fresh");
        let run = [
            water,
            ([1, 5, 0], "gutter"),
            ([2, 5, 0], "gutter"),
            ([3, 5, 0], "gutter"),
            ([3, 4, 0], "clay-pipe"),
            ([3, 3, 0], "gutter"),
            ([3, 3, 1], "gutter"),
        ];
        let loft = Loft::build(&run);
        let way = [
            [1, 5, 0],
            [2, 5, 0],
            [3, 5, 0],
            [3, 4, 0],
            [3, 3, 0],
            [3, 3, 1],
        ];
        let way: Vec<_> = way.map(IVec3::from).to_vec();
        assert_eq!(loft.trace([3, 3, 1], None), Some(way.clone()));
        assert_eq!(loft.trace([3, 3, 1], Some("water")), Some(way));
        assert_eq!(loft.trace([3, 3, 1], Some("milk")), None);
        assert_eq!(
            loft.trace([1, 5, 0], None),
            Some(vec![IVec3::new(1, 5, 0)])
        );
        // Upside down nothing comes, and neither does it through a gap.
        let up = [
            ([0, 2, 0], "water-fresh"),
            ([1, 2, 0], "gutter"),
            ([1, 3, 0], "clay-pipe"),
            ([1, 4, 0], "gutter"),
        ];
        assert_eq!(Loft::build(&up).trace([1, 4, 0], None), None);
        let gap: Vec<_> =
            run.into_iter().filter(|it| it.0 != [2, 5, 0]).collect();
        assert_eq!(Loft::build(&gap).trace([3, 3, 1], None), None);
        // Sea water stays where it is.
        let sea = [([0, 5, 0], "water-salt"), ([1, 5, 0], "gutter")];
        assert_eq!(Loft::build(&sea).trace([1, 5, 0], None), None);
        // A channel is as good as a lake while there is water in it.
        for (channel, runs) in
            [("water-channel-wet", true), ("water-channel", false)]
        {
            let loft =
                Loft::build(&[([0, 5, 0], channel), ([1, 5, 0], "gutter")]);
            assert_eq!(
                loft.trace([1, 5, 0], None).is_some(),
                runs,
                "{channel}"
            );
        }
    }

    /// Many branches lengthen no way, and every end finds the water.
    #[test]
    fn a_wide_net_runs_everywhere() {
        let plane = (0..256).map(|it| ([it % 16, 0, it / 16], "gutter"));
        let source = ([-1, 0, 0], "water-fresh");
        let blocks: Vec<_> = plane.chain([source]).collect();
        let loft = Loft::build(&blocks);
        for (x, z) in [(0, 0), (15, 15), (7, 9)] {
            let way = loft.trace([x, 0, z], None).expect("water");
            assert_eq!(way.len() as i32, 1 + x + z);
        }
    }

    /// When a barrel runs dry, mending the ways gives the same lengths as following them all
    /// again without it, in many heaps of random ducts.
    #[test]
    fn a_dry_barrel_leaves_no_trace() {
        let mut mended = 0;
        for seed in 0..60 {
            let mut random = seed * 7919 + 1;
            let mut pick = |most: usize| {
                random = (random * 1_103_515_245 + 12345) % (1 << 31);
                random / 1000 % most
            };
            let kinds = [
                "gutter",
                "gutter",
                "gutter",
                "gutter",
                "gutter",
                "gutter",
                "clay-pipe",
                "clay-pipe",
                "barrel-tap-open",
                "barrel-tap-open",
                "barrel-tap-open",
                "barrel",
                "barrel",
                "barrel",
            ];
            let cells = (0..216).map(|it| [it % 6, it / 36, it / 6 % 6]);
            let mut blocks: Vec<_> =
                cells.map(|at| (at, kinds[pick(kinds.len())])).collect();
            // A single lake at the top.
            blocks[180 + pick(36)].1 = "water-fresh";
            let mut loft = Loft::build(&blocks);
            let water = loft.content.items.id("base:liquid-water").unwrap();
            let fill = |loft: &mut Loft, pos: BlockPos, full: bool| {
                let liter = ItemStack::fresh(water, 1, &loft.content);
                let barrel = Barrel::builder().liquid(liter).build();
                let note = full.then_some(CellNote::Barrel(barrel));
                let chunk = loft.chunks.0.get_mut(&pos.chunk()).unwrap();
                chunk.set_note(pos.local(), note);
            };
            let barrels = blocks.iter().filter(|it| it.1 == "barrel");
            let barrels: Vec<_> = barrels.map(|it| Loft::at(it.0)).collect();
            for &pos in &barrels {
                fill(&mut loft, pos, true);
            }
            let follow = |loft: &Loft| loft.plumbing().follow(loft.ducts());
            let mut streams = follow(&loft);
            let steps = |streams: &Streams| {
                let reached = streams.0.get(&water).into_iter().flatten();
                let steps = reached.map(|(pos, it)| {
                    assert_eq!(streams.way(*pos, water).len(), it.steps);
                    (pos.0.to_array(), it.steps)
                });
                steps.collect::<BTreeMap<_, _>>()
            };
            for &dry in &barrels {
                let before = steps(&streams);
                loft.plumbing().bypass(&mut streams, water, dry);
                fill(&mut loft, dry, false);
                let after = steps(&streams);
                assert_eq!(after, steps(&follow(&loft)), "{seed}");
                let mut longer = after.iter();
                mended +=
                    usize::from(longer.any(|(pos, it)| *it > before[pos]));
            }
        }
        assert!(mended > 100, "{mended}");
    }

    /// The search ends after so many cells, however long somebody has built.
    #[test]
    fn a_way_has_an_end() {
        let line = |length: usize| {
            let mut blocks = vec![([-16, 0, 0], "water-fresh")];
            // A snake through one layer.
            let cells = (0..).flat_map(|row: i32| {
                let along =
                    (0..30).map(move |x| if row % 2 == 0 { x } else { 29 - x });
                let turn = if row % 2 == 0 { 29 } else { 0 };
                along.map(move |x| [x - 15, 0, 2 * row]).chain([[
                    turn - 15,
                    0,
                    2 * row + 1,
                ]])
            });
            let cells: Vec<_> = cells.take(length).collect();
            blocks.extend(cells.iter().map(|&at| (at, "gutter")));
            (Loft::build(&blocks), *cells.last().unwrap())
        };
        let most = Duct::LENGTH;
        for (length, runs) in [(most, true), (most + 1, false)] {
            let (loft, end) = line(length);
            assert_eq!(loft.trace(end, None).is_some(), runs, "{length}");
        }
    }

    /// Print what the search from many ends costs that lead nowhere through a whole floor of
    /// gutters, which is the worst that somebody can build.
    #[test]
    #[ignore = "a measurement for release builds"]
    fn measure_dry_ends() {
        let cells = (0..900).map(|it| [it % 30 - 15, 0, it / 30 - 15]);
        let blocks: Vec<_> = cells.map(|at| (at, "gutter")).collect();
        let loft = Loft::build(&blocks);
        let start = std::time::Instant::now();
        let streams = loft.plumbing().follow(loft.ducts());
        let found = blocks.iter().take(100);
        let found = found.filter_map(|(at, _)| streams.at(Loft::at(*at), None));
        assert_eq!(found.count(), 0);
        println!("100 dry ends take {:?}", start.elapsed());
    }

    /// Only ducts are on the list, and only as long as they are there.
    #[test]
    fn ducts_come_and_go() {
        let content = crate::tests::Harness::pack();
        let id =
            |code: &str| content.blocks.id(&format!("base:{code}")).unwrap();
        let mut ducts = Ducts::default();
        let pos = Loft::at([0; 3]);
        let air = BlockId::AIR;
        let mut seen = BTreeMap::new();
        for (step, looks) in [
            [air, id("stone-blank")],
            [air, id("gutter")],
            [id("gutter"), id("clay-pipe")],
            [id("clay-pipe"), air],
        ]
        .into_iter()
        .enumerate()
        {
            ducts.note(pos, looks, &content);
            seen.insert(step, ducts.cells.len());
        }
        assert_eq!(seen.into_values().collect::<Vec<_>>(), [0, 1, 1, 0]);
    }
}
