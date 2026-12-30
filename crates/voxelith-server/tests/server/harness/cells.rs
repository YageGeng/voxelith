//! Single cells of the running server or of its files.
use bevy::{math::DVec3, prelude::*};
use voxelith_climate::CalendarConfig;
use voxelith_core::{
    BlockId, BlockPos, CELL_COUNT, CellState, Chunk, ChunkCells, Coals,
    FireState, PitTop, Rack,
};
use voxelith_server::{ChunkMap, WorldSave};

use super::Harness;

impl Harness {
    /// Pick the first reachable cell above the players' bodies for both transports.
    pub fn target(spawn: DVec3) -> BlockPos {
        BlockPos(spawn.floor().as_ivec3() + 2 * IVec3::Y)
    }

    /// Keep each plot within reach but clear of the player's body.
    pub fn plot(&self) -> BlockPos {
        BlockPos(Self::target(self.spawn).0 + 2 * IVec3::X)
    }

    /// Look up a block of the pack under test.
    pub fn id(&self, code: &str) -> BlockId {
        self.content.blocks.id(code).expect(code)
    }

    /// Name a cell by the codes of its block and of the thing inside.
    pub fn holding(&self, block: &str, inner: Option<&str>) -> CellState {
        CellState {
            block: self.id(block),
            inner: inner.map(|code| self.id(code)),
        }
    }

    /// Borrow the live layer around a cell.
    pub fn layer(&self, pos: BlockPos) -> &Chunk {
        let chunks = self.server.world().resource::<ChunkMap>();
        chunks.0.get(&pos.chunk()).expect("resident layer")
    }

    /// Borrow the live layer around a cell to change it behind the back of the simulation.
    pub fn layer_mut(&mut self, pos: BlockPos) -> &mut Chunk {
        let chunks = self.server.world_mut().resource_mut::<ChunkMap>();
        let layer = chunks.into_inner().0.get_mut(&pos.chunk());
        layer.expect("resident layer")
    }

    /// Read a cell with the thing inside of it.
    pub fn cell(&self, pos: BlockPos) -> CellState {
        self.layer(pos).cell(pos.local())
    }

    /// List the blocks of a layer with every wild crop in the form of a new world.
    pub fn as_generated(
        &self,
        cells: &ChunkCells,
    ) -> Box<[BlockId; CELL_COUNT]> {
        let blocks = &self.content.blocks;
        let wild = |id| blocks.crop(id)?.wild.map(|wild| wild.ripe);
        let mut cells = cells.storage.to_cells();
        for id in &mut *cells {
            *id = wild(*id).unwrap_or(*id);
        }
        cells
    }

    /// Read the block that fills a cell.
    pub fn block(&self, pos: BlockPos) -> BlockId {
        self.layer(pos).get(pos.local())
    }

    /// Set a known starting cell without registering a player edit or dirtying the chunk.
    ///
    /// Use `ChunkMap::set_block` once the simulation tracks the cell.
    pub fn stamp(&mut self, pos: BlockPos, cell: impl Into<CellState>) {
        let layer = self.layer_mut(pos);
        assert!(!layer.fires.contains_key(&pos.local()), "burning {pos:?}");
        layer.set_environment(pos.local(), cell);
    }

    /// Put one block down with all consequences.
    pub fn put_up(&mut self, pos: BlockPos, code: &str) {
        let id = self.id(code);
        assert!(ChunkMap::set_block(self.server.world_mut(), pos, id));
    }

    /// Edit a cell with all consequences and let the clients hear of it.
    pub fn set(&mut self, pos: BlockPos, cell: CellState) {
        assert!(ChunkMap::set_block(self.server.world_mut(), pos, cell));
        self.pump(2);
    }

    /// Isolate motion from terrain and place solid ground directly beneath the feet.
    pub fn bare_ground(&mut self) {
        let mut chunks = self.server.world_mut().resource_mut::<ChunkMap>();
        for chunk in chunks.0.values_mut() {
            *chunk = Chunk::uniform(BlockId::AIR);
        }
        let ground = BlockPos(self.spawn.floor().as_ivec3() - IVec3::Y);
        self.stamp(ground, self.id("base:granite"));
    }

    /// Write controlled cells before admission so the real loader creates the fire indexes.
    pub fn seed_cell(
        &self,
        pos: BlockPos,
        code: &str,
        fire: Option<FireState>,
        now: f64,
    ) {
        let disk = self.server.world().resource::<WorldSave>();
        let mut chunk = disk
            .load_chunk(pos.chunk(), &self.content)
            .expect("read fixture layer")
            .unwrap_or_else(|| Chunk::uniform(BlockId::AIR));
        chunk.set_edited(pos.local(), self.id(code));
        if let Some(fire) = fire {
            chunk.fires.insert(pos.local(), fire);
        }
        chunk.saved_time = now;
        self.save.write_chunk(pos.chunk(), &chunk, &self.content);
    }

    /// Give a pit a raw batch with a detectable freshness reset.
    pub fn raw_pit(&self, fuel_hours: f32) -> FireState {
        let mut stack = self.stack("base:bolete", 3);
        stack.spoil = Some(17);
        FireState::Pit(Coals {
            ash: 0.,
            fuel_hours,
            top: Some(PitTop::Rack(Rack {
                stack,
                cooked_hours: 0.,
            })),
        })
    }

    /// Keep a reachable pit dry and away from the player until a test moves them.
    // Interaction tests need the same sheltered, indexed pit.
    pub fn pit_scene(lit: bool, fuel: f32, food: bool) -> (Self, BlockPos) {
        let mut h = Self::connected(1);
        let pos = h.plot();
        let now = CalendarConfig::default()
            .new_world_in(Default::default())
            .total_hours;
        let fire = if food {
            h.raw_pit(fuel)
        } else {
            FireState::Pit(Coals {
                ash: 0.,
                fuel_hours: fuel,
                top: None,
            })
        };
        h.seed_cell(BlockPos(pos.0 - IVec3::Y), "base:planks", None, now);
        h.seed_cell(
            pos,
            if lit {
                "base:fire-pit-lit"
            } else {
                "base:fire-pit"
            },
            Some(fire),
            now,
        );
        h.seed_cell(BlockPos(pos.0 + IVec3::Y * 3), "base:planks", None, now);
        h.admit();
        (h, pos)
    }

    /// Read a loaded pit while checking that its state survived any variant swap.
    pub fn pit(&self, pos: BlockPos) -> (f32, Option<Rack>) {
        let fire = self.layer(pos).fires.get(&pos.local());
        let Some(&FireState::Pit(Coals {
            fuel_hours, top, ..
        })) = fire
        else {
            unreachable!("no pit but {fire:?} at {pos:?}")
        };
        let rack = top.map(|top| match top {
            PitTop::Rack(rack) => rack,
            PitTop::Pot(pot) => unreachable!("no rack but {pot:?} at {pos:?}"),
        });
        (fuel_hours, rack)
    }

    /// Change the resident state without replacing the block or its simulation index.
    pub fn set_pit(&mut self, pos: BlockPos, pit: FireState) {
        self.layer_mut(pos).fires.insert(pos.local(), pit);
    }
}
