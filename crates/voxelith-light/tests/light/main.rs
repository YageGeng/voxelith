//! Compare incremental lighting with full relaxation on a padded 3x3 world.
#![expect(
    clippy::indexing_slicing,
    reason = "fixtures stay inside the padded test grid"
)]

use std::collections::{HashMap, HashSet};

use glam::{IVec2, IVec3, Vec3Swizzles, ivec2, ivec3};
use voxelith_core::{
    BlockId, BlockPos, CELL_COUNT, CHUNK_SIZE, COLUMN_CELLS, ChunkPos,
    ChunkStorage, ColumnPos, LocalIndex, WORLD_HEIGHT,
};
use voxelith_light::{BlockSource, ChunkLight, LightTables, WorldLight};

#[derive(Default)]
struct World {
    blocks: HashMap<ChunkPos, ChunkStorage>,
    lit: HashSet<ColumnPos>,
}

impl BlockSource for World {
    /// Keep unloaded columns available to catch accidental propagation into them.
    fn chunk(&self, pos: ChunkPos) -> Option<&ChunkStorage> {
        self.blocks.get(&pos)
    }
}

impl World {
    const STONE: BlockId = BlockId(1);
    const LEAF: BlockId = BlockId(2);
    const WATER: BlockId = BlockId(3);
    const SLAB: BlockId = BlockId(4);
    const TORCH: BlockId = BlockId(8);
    const PIT: BlockId = BlockId(9);
    const OUT: BlockId = BlockId(10);
    const OPAQUE_EMITTER: BlockId = BlockId(11);
    const DIM: BlockId = BlockId(12);
    const SIDE: usize = (3 * CHUNK_SIZE + 2) as usize;
    const PLANE: usize = Self::SIDE * Self::SIDE;

    /// Include a top slab, a vertical barrier and stronger attenuation for random edits.
    fn engine() -> WorldLight {
        WorldLight::new(LightTables {
            // IDs 8..=12 cover a torch, a pit, an extinguished source, an
            // opaque emitter and a dim source that can borrow stronger light.
            opacity: Box::new([0, 15, 1, 1, 0, 0, 0, 4, 0, 0, 0, 15, 0]),
            faces: Box::new([0, 0, 0, 0, 2, 1, 16, 0, 0, 0, 0, 0, 0]),
            emission: Box::new([0, 0, 0, 0, 0, 0, 0, 0, 14, 15, 0, 15, 5]),
        })
    }

    /// Load complete columns with a flat solid base below y=60.
    fn load(&mut self, col: ColumnPos) {
        for pos in ChunkPos::column_layers(col) {
            let mut layer = ChunkStorage::Uniform(if pos.0.y < 2 {
                Self::STONE
            } else {
                BlockId::AIR
            });
            if pos.0.y == 1 {
                for i in 28 * COLUMN_CELLS as u16..CELL_COUNT as u16 {
                    layer.set(LocalIndex(i), BlockId::AIR);
                }
            }
            self.blocks.insert(pos, layer);
        }
    }

    /// Record membership independently of the engine's ready flag.
    fn light(&mut self, sky: &mut WorldLight, col: ColumnPos) {
        self.lit.insert(col);
        // Go through a partial copy, as client workers do. The full solvers
        // below catch anything that lighting needs from outside the copy.
        let mut region = sky.region(col.neighborhood());
        let changes = region.light_column(col, self);
        sky.merge(region);
        for &pos in self.blocks.keys() {
            if (pos.column() - col).abs().max_element() <= 1 {
                assert!(changes.chunks.contains(&pos));
            }
        }
    }

    /// Detach columns, edit what remains, then withdraw their light like a client worker.
    fn withdraw(
        &mut self,
        light: &mut WorldLight,
        gone: &[ColumnPos],
        edits: &[(IVec3, BlockId)],
    ) {
        let detached: Vec<_> = gone
            .iter()
            .map(|&col| {
                self.lit.remove(&col);
                light.detach(col).expect("lit column")
            })
            .collect();
        let edits: Vec<_> =
            edits.iter().map(|&(p, id)| self.set(p, id)).collect();
        light.edit(&edits, self);
        let mut region =
            light.region(gone.iter().flat_map(|&col| col.neighborhood()));
        for column in detached {
            region.merge(column);
        }
        region.unload_columns(gone, self);
        light.merge(region);
    }

    /// Apply an edit before notifying the engine and retain the old ID.
    fn set(&mut self, p: IVec3, id: BlockId) -> (BlockPos, BlockId) {
        let pos = BlockPos(p);
        let layer = self.blocks.get_mut(&pos.chunk()).expect("loaded");
        let old = layer.get(pos.local());
        layer.set(pos.local(), id);
        (pos, old)
    }

    /// Fill a horizontal rectangle, including both endpoints.
    fn roof(&mut self, start: IVec3, end: IVec2, id: BlockId) {
        for z in start.z..=end.y {
            for x in start.x..=end.x {
                self.set(ivec3(x, start.y, z), id);
            }
        }
    }

    /// Sample by world coordinates to exercise chunk and local conversions.
    fn at(sky: &WorldLight, p: IVec3) -> u8 {
        let pos = BlockPos(p);
        sky.chunk(pos.chunk()).expect("lit").sky(pos.local())
    }

    /// Read emitted light independently of the sky reference solver.
    fn block(light: &WorldLight, p: IVec3) -> u8 {
        let pos = BlockPos(p);
        light.chunk(pos.chunk()).expect("lit").block(pos.local())
    }

    /// Compare every packed sample against a fresh load.
    fn check_relight(&self, light: &WorldLight) {
        let mut fresh = Self::engine();
        for &col in &self.lit {
            fresh.light_column(col, self);
        }
        for &pos in self.blocks.keys() {
            assert!(
                light.chunk(pos) == fresh.chunk(pos),
                "mismatch at {pos:?}"
            );
        }
    }

    /// Map negative coordinates and one cell of padding on each side.
    fn index(p: IVec3) -> usize {
        let q = (p + ivec3(33, 1, 33)).as_usizevec3();
        q.y * Self::PLANE + q.z * Self::SIDE + q.x
    }

    /// Rebuild all seeds and relax every non-fixed cell until no value changes.
    /// Missing columns remain black in the padding, independent of loaded blocks.
    fn check(&self, sky: &WorldLight) {
        let size = Self::PLANE * (WORLD_HEIGHT as usize + 2);
        let mut levels = vec![0u8; size];
        let mut faces = vec![0u8; size];
        let mut attenuation = vec![0u8; size];
        let mut unknowns = Vec::new();
        for &col in &self.lit {
            // Visit the same storage order as the reference's downward scan.
            let mut shaft = [true; COLUMN_CELLS];
            for pos in ChunkPos::column_layers(col).rev() {
                let ids = self.blocks[&pos].to_cells();
                for (local, id) in ids.iter().enumerate().rev() {
                    let p = pos.block(LocalIndex(local as u16)).0;
                    let i = Self::index(p);
                    let (cost, mask) = match *id {
                        Self::STONE => (ChunkLight::MAX, 0),
                        Self::LEAF | Self::WATER => (1, 0),
                        Self::SLAB => (0, 2),
                        BlockId(5) => (0, 1),
                        BlockId(6) => (0, 16),
                        BlockId(7) => (4, 0),
                        _ => (0, 0),
                    };
                    faces[i] = mask;
                    if p.y == WORLD_HEIGHT - 1 {
                        levels[i + Self::PLANE] = ChunkLight::MAX;
                    }
                    let open = &mut shaft[LocalIndex(local as u16).column()];
                    *open &= cost == 0
                        && mask & 1 == 0
                        && faces[i + Self::PLANE] & 2 == 0;
                    if *open {
                        levels[i] = ChunkLight::MAX;
                    } else if cost < ChunkLight::MAX {
                        attenuation[i] = cost.max(1);
                        unknowns.push(i);
                    }
                }
            }
            assert!(sky.is_lit(col));
        }
        let offsets = [
            Self::PLANE as isize,
            -(Self::PLANE as isize),
            -(Self::SIDE as isize),
            Self::SIDE as isize,
            1,
            -1,
        ];
        loop {
            let mut changed = false;
            for &i in &unknowns {
                let mut brightest = 0;
                for (dir, offset) in offsets.iter().enumerate() {
                    let j = i.wrapping_add_signed(*offset);
                    if faces[i] & (1 << dir) == 0
                        && faces[j] & (1 << (dir ^ 1)) == 0
                    {
                        brightest = brightest.max(levels[j]);
                    }
                }
                let next = brightest.saturating_sub(attenuation[i]);
                changed |= next != levels[i];
                levels[i] = next;
            }
            if !changed {
                break;
            }
        }
        for &pos in self.blocks.keys() {
            if !self.lit.contains(&pos.column()) {
                assert!(sky.chunk(pos).is_none());
                continue;
            }
            let chunk = sky.chunk(pos).expect("all layers");
            if let ChunkLight::Dense(cells) = chunk.as_ref() {
                assert!(
                    cells.iter().any(|&l| l != cells[0]),
                    "uncompacted {pos:?}"
                );
            }
            for local in 0..CELL_COUNT as u16 {
                let cell = LocalIndex(local);
                let p = pos.block(cell).0;
                assert_eq!(chunk.sky(cell), levels[Self::index(p)], "at {p:?}");
            }
        }
    }

    /// Cover part of each column with a different roof spanning a layer boundary.
    fn grid() -> Self {
        let mut world = Self::default();
        for z in -1..=1 {
            for x in -1..=1 {
                let col = ColumnPos::new(x, z);
                world.load(col);
                let o = col.origin();
                world.roof(
                    ivec3(o.x, 64 + x, o.y),
                    o + ivec2(22, 31),
                    if z == 0 { Self::SLAB } else { Self::STONE },
                );
                world.roof(
                    ivec3(o.x + 23, 62, o.y),
                    o + ivec2(27, 31),
                    Self::WATER,
                );
            }
        }
        world
    }
}

/// Air above the flat base is a single uninterrupted shaft per x/z.
#[test]
fn open_sky_column_is_full_brightness() {
    let mut world = World::default();
    let mut sky = World::engine();
    world.load(ColumnPos::default());
    world.light(&mut sky, ColumnPos::default());
    for pos in ChunkPos::column_layers(ColumnPos::default()) {
        for i in 0..CELL_COUNT as u16 {
            let p = pos.block(LocalIndex(i)).0;
            assert_eq!(
                World::at(&sky, p),
                if p.y >= 60 { ChunkLight::MAX } else { 0 }
            );
        }
    }
}

/// Exercise packed writes in both directions after seeding a full-bright sky layer.
#[test]
fn shaft_repair_and_extinguishing_preserve_the_other_channel() {
    let mut world = World::default();
    let mut light = World::engine();
    let torch = ivec3(16, 70, 16);
    world.load(ColumnPos::default());
    world.set(torch, World::TORCH);
    world.light(&mut light, ColumnPos::default());
    assert_eq!(World::at(&light, torch), 15);
    assert_eq!(World::block(&light, torch), 14);

    // Put the roof beyond torch range so only direct sky changes at the source.
    light.edit(&[world.set(torch + IVec3::Y * 16, World::STONE)], &world);
    assert_eq!(World::at(&light, torch), 14);
    assert_eq!(World::block(&light, torch), 14);
    light.edit(&[world.set(torch, World::OUT)], &world);
    assert_eq!(World::at(&light, torch), 14);
    assert_eq!(World::block(&light, torch), 0);
}

/// Horizontal light under a roof attenuates from the open edge.
#[test]
fn overhang_decays_one_per_step() {
    let mut world = World::default();
    let mut sky = World::engine();
    world.load(ColumnPos::default());
    world.roof(ivec3(8, 64, 0), ivec2(31, 31), World::STONE);
    world.light(&mut sky, ColumnPos::default());
    assert_eq!(
        [8, 9, 10].map(|x| World::at(&sky, ivec3(x, 63, 16))),
        [14, 13, 12]
    );
}

/// The first attenuating cell ends direct sky for the rest of its shaft.
#[test]
fn leaves_and_water_attenuate() {
    let mut world = World::default();
    let mut sky = World::engine();
    world.load(ColumnPos::default());
    for y in 70..72 {
        world.roof(ivec3(0, y, 0), ivec2(15, 31), World::LEAF);
    }
    for y in 60..65 {
        world.roof(ivec3(16, y, 0), ivec2(31, 31), World::WATER);
    }
    world.light(&mut sky, ColumnPos::default());
    assert_eq!(
        [71, 70, 69].map(|y| World::at(&sky, ivec3(7, y, 16))),
        [14, 13, 12]
    );
    assert_eq!(World::at(&sky, ivec3(24, 60, 16)), 10);
}

/// A buried air cell has no connected path to the sky.
#[test]
fn sealed_cave_is_dark() {
    let mut world = World::default();
    let mut sky = World::engine();
    world.load(ColumnPos::default());
    let p = ivec3(12, 40, 12);
    world.set(p, BlockId::AIR);
    world.light(&mut sky, ColumnPos::default());
    assert_eq!(World::at(&sky, p), 0);
}

/// An edit must preserve snapshots and invalidate diagonal meshes across corners.
#[test]
fn roof_darkens_below_and_removal_restores() {
    let mut world = World::default();
    let mut sky = World::engine();
    world.load(ColumnPos::default());
    world.light(&mut sky, ColumnPos::default());
    let p = ivec3(0, 96, 0);
    let before: Vec<_> = ChunkPos::column_layers(ColumnPos::default())
        .map(|pos| (pos, std::sync::Arc::clone(sky.chunk(pos).expect("lit"))))
        .collect();
    let changes = sky.edit(&[world.set(p, World::STONE)], &world);
    assert!(changes.chunks.contains(&ChunkPos(ivec3(-1, 2, -1))));
    assert!(World::at(&sky, p - IVec3::Y) < ChunkLight::MAX);
    assert_eq!(before[3].1.sky(LocalIndex(0)), ChunkLight::MAX);
    sky.edit(&[world.set(p, BlockId::AIR)], &world);
    for (pos, snapshot) in before {
        assert_eq!(snapshot, *sky.chunk(pos).expect("lit"));
    }
}

/// A cleared second edit is not evidence that the old shaft ended there.
#[test]
fn closed_shaft_repairs_seeds_below_consecutive_edits() {
    let mut world = World::default();
    let mut sky = World::engine();
    world.load(ColumnPos::default());
    world.light(&mut sky, ColumnPos::default());
    let top = ivec3(8, 96, 8);
    let edits = [
        world.set(top, World::STONE),
        world.set(top - IVec3::Y, World::LEAF),
    ];
    sky.edit(&edits, &world);
    assert_eq!(World::at(&sky, top - 2 * IVec3::Y), 14);
    world.check(&sky);
}

/// Streaming in the open side illuminates the neighbouring roof from its edge.
#[test]
fn light_crosses_into_lit_neighbour_only() {
    let mut world = World::default();
    let mut sky = World::engine();
    world.load(ColumnPos::default());
    world.load(ColumnPos::new(1, 0));
    world.roof(ivec3(0, 64, 0), ivec2(31, 31), World::STONE);
    world.light(&mut sky, ColumnPos::default());
    assert_eq!(World::at(&sky, ivec3(31, 63, 16)), 0);
    world.check(&sky);
    world.light(&mut sky, ColumnPos::new(1, 0));
    assert_eq!(World::at(&sky, ivec3(31, 63, 16)), 14);
    world.check(&sky);
}

/// The slab is sky-lit but its covered underside cuts the shaft.
#[test]
fn slab_roof_blocks_downward_light() {
    let mut world = World::default();
    let mut sky = World::engine();
    world.load(ColumnPos::default());
    world.roof(ivec3(8, 64, 0), ivec2(31, 31), World::SLAB);
    world.light(&mut sky, ColumnPos::default());
    for x in 8..32 {
        assert_eq!(World::at(&sky, ivec3(x, 64, 16)), ChunkLight::MAX);
        assert!(World::at(&sky, ivec3(x, 63, 16)) < ChunkLight::MAX);
    }
    world.check(&sky);
}

/// Opposite arrival orders converge to identical compact snapshots.
#[test]
fn light_independent_of_column_order() {
    let mut world = World::grid();
    let mut a = World::engine();
    let mut b = World::engine();
    for x in -1..=1 {
        for z in -1..=1 {
            world.light(&mut a, ColumnPos(ivec2(x, z)));
            world.light(&mut b, ColumnPos(ivec2(-x, -z)));
        }
    }
    for &pos in world.blocks.keys() {
        assert_eq!(a.chunk(pos), b.chunk(pos));
    }
    world.check(&a);
}

/// Mix loads, unloads and edits across boundaries, including edits in unlit columns.
#[test]
fn incremental_matches_full_recompute() {
    let mut world = World::grid();
    let mut sky = World::engine();
    let mut rng = fastrand::Rng::with_seed(0x5a17);
    for _ in 0..200 {
        let col = ColumnPos::new(rng.i32(-1..=1), rng.i32(-1..=1));
        match rng.u8(0..5) {
            0 | 1 if !world.lit.contains(&col) => world.light(&mut sky, col),
            0 | 1 => {
                // An edit may reach the neighbours before the withdrawal does.
                let start = col.origin() + IVec2::splat(15);
                let edits: Vec<_> = (0..rng.usize(0..=12))
                    .map(|_| {
                        let xz = (start
                            + ivec2(rng.i32(-20..=20), rng.i32(-20..=20)))
                        .clamp(IVec2::splat(-32), IVec2::splat(63));
                        let id = BlockId(rng.u16(0..8));
                        (ivec3(xz.x, rng.i32(56..=66), xz.y), id)
                    })
                    .collect();
                world.withdraw(&mut sky, &[col], &edits);
            },
            kind => {
                let count = if kind == 2 { 1 } else { rng.usize(2..=12) };
                let mut edits = Vec::new();
                let start =
                    col.origin() + ivec2(rng.i32(0..32), rng.i32(0..32));
                for _ in 0..count {
                    let xz = (start + ivec2(rng.i32(-2..=2), rng.i32(-2..=2)))
                        .clamp(IVec2::splat(-32), IVec2::splat(63));
                    let y = if rng.u8(0..20) == 0 {
                        383
                    } else {
                        rng.i32(58..=69)
                    };
                    edits.push(
                        world.set(ivec3(xz.x, y, xz.y), BlockId(rng.u16(0..8))),
                    );
                }
                sky.edit(&edits, &world);
            },
        }
        world.check(&sky);
    }
}

/// Removed terrain need no longer be readable when its old light is withdrawn.
#[test]
fn unload_removes_light_that_came_from_column() {
    let mut world = World::default();
    let mut sky = World::engine();
    world.load(ColumnPos::default());
    world.load(ColumnPos::new(1, 0));
    world.roof(ivec3(0, 64, 0), ivec2(31, 31), World::STONE);
    world.light(&mut sky, ColumnPos::new(1, 0));
    world.light(&mut sky, ColumnPos::default());
    let p = ivec3(31, 63, 16);
    assert_eq!(World::at(&sky, p), 14);
    world.lit.remove(&ColumnPos::new(1, 0));
    world.blocks.retain(|pos, _| pos.0.xz() != IVec2::X);
    sky.unload_columns(&[ColumnPos(IVec2::X)], &world);
    assert_eq!(World::at(&sky, p), 0);
    world.check(&sky);
}

/// Block light attenuates in every direction, including straight down.
#[test]
fn torch_light_falls_off_by_one() {
    let mut world = World::default();
    let mut light = World::engine();
    world.load(ColumnPos::default());
    let p = ivec3(16, 90, 16);
    world.set(p, World::TORCH);
    world.light(&mut light, ColumnPos::default());
    for distance in 0..=14 {
        for step in [IVec3::X, IVec3::NEG_Y] {
            let q = p + distance * step;
            assert_eq!(i32::from(World::block(&light, q)), 14 - distance);
            assert_eq!(World::at(&light, q), 15);
        }
    }
    assert_eq!(World::block(&light, p + ivec3(2, -3, 4)), 5);
}

/// Seal a tunnel so light cannot bypass the slab or wall from the side.
#[test]
fn block_light_respects_opacity_and_faces() {
    let mut world = World::default();
    let mut light = World::engine();
    world.load(ColumnPos::default());
    let p = ivec3(12, 40, 12);
    world.set(p, World::TORCH);
    world.set(p + IVec3::X, World::LEAF);
    world.set(p + 2 * IVec3::X, World::WATER);
    world.set(p + 3 * IVec3::X, BlockId(7));
    world.set(p + 5 * IVec3::X, BlockId::AIR);
    world.set(p + IVec3::Y, World::SLAB);
    world.set(p - IVec3::X, World::OPAQUE_EMITTER);
    world.light(&mut light, ColumnPos::default());
    assert_eq!(
        [1, 2, 3, 4, 5].map(|i| World::block(&light, p + i * IVec3::X)),
        [13, 12, 8, 0, 0]
    );
    assert_eq!(World::block(&light, p + IVec3::Y), 0);
    assert_eq!(World::block(&light, p - IVec3::X), 0);
    assert_eq!(World::at(&light, p), 0);
}

/// Repeated edits cover overlapping sources, duplicate positions and the world ceiling.
#[test]
fn block_light_edit_matches_full_relight() {
    let mut world = World::default();
    let mut light = World::engine();
    let mut rng = fastrand::Rng::with_seed(0x1a17);
    for col in [ColumnPos::default(), ColumnPos::new(1, 0)] {
        world.load(col);
        for _ in 0..500 {
            let p = ivec3(
                col.x * 32 + rng.i32(0..32),
                rng.i32(60..75),
                rng.i32(0..32),
            );
            world.set(p, BlockId(rng.u16(0..8)));
        }
        world.light(&mut light, col);
    }
    let edge = ivec3(31, 64, 16);
    let top = ivec3(32, WORLD_HEIGHT - 1, 16);
    for (p, id) in [
        (edge, World::PIT),
        (edge + IVec3::X, World::TORCH),
        (edge, World::OUT),
        (edge + IVec3::X, BlockId::AIR),
        // Removing the brighter neighbour must restore the dim source to 5.
        (edge + IVec3::X, World::DIM),
        (edge, World::PIT),
        (edge, World::OUT),
        (edge + IVec3::X, BlockId::AIR),
        (top, World::TORCH),
        (top, World::OUT),
        (edge, World::TORCH),
        (edge, World::PIT),
        (edge, BlockId::AIR),
    ] {
        light.edit(&[world.set(p, id)], &world);
        world.check_relight(&light);
    }
    for _ in 0..32 {
        let mut edits = Vec::new();
        for _ in 0..8 {
            let p =
                edge + ivec3(rng.i32(-3..=3), rng.i32(-3..=3), rng.i32(-3..=3));
            edits.push(world.set(p, BlockId(rng.u16(0..13))));
        }
        edits.push(world.set(edge, World::TORCH));
        edits.push(world.set(edge, World::OUT));
        light.edit(&edits, &world);
        world.check_relight(&light);
    }
}

/// A newly lit neighbour imports light and can later leave on either side of the seam.
#[test]
fn block_light_crosses_into_late_column() {
    let mut world = World::default();
    let mut light = World::engine();
    world.load(ColumnPos::default());
    world.load(ColumnPos::new(1, 0));
    let edge = ivec3(31, 64, 16);
    world.light(&mut light, ColumnPos::default());
    let changes = light.edit(&[world.set(edge, World::TORCH)], &world);
    assert!(changes.chunks.contains(&BlockPos(edge + IVec3::X).chunk()));
    assert_eq!(World::block(&light, edge), 14);
    assert!(!light.is_lit(ColumnPos(IVec2::X)));
    world.light(&mut light, ColumnPos::new(1, 0));
    assert_eq!(World::block(&light, edge + IVec3::X), 13);
    let before = light.clone();
    world.lit.remove(&ColumnPos::new(1, 0));
    light.unload_columns(&[ColumnPos(IVec2::X)], &world);
    world.check_relight(&light);
    world.light(&mut light, ColumnPos::new(1, 0));
    for &pos in world.blocks.keys() {
        assert_eq!(before.chunk(pos), light.chunk(pos));
    }
    // Unload the emitter after its block data has already been discarded.
    world.blocks.retain(|pos, _| pos.0.xz() != IVec2::ZERO);
    light.unload_columns(&[ColumnPos::default()], &world);
    assert_eq!(World::block(&light, edge + IVec3::X), 0);
    assert!(light.chunk(BlockPos(edge).chunk()).is_none());
}

/// Diagonal neighbours may arrive before either connecting column.
#[test]
fn block_light_order_independent() {
    let mut world = World::grid();
    // The eastern stone roof reaches y=65, so cross above it.
    world.set(ivec3(31, 66, 31), World::PIT);
    world.set(ivec3(-1, 61, -1), World::TORCH);
    let mut a = World::engine();
    let mut b = World::engine();
    for x in -1..=1 {
        for z in -1..=1 {
            world.light(&mut a, ColumnPos(ivec2(x, z)));
            world.light(&mut b, ColumnPos(ivec2(-x, -z)));
        }
    }
    assert_eq!(World::block(&a, ivec3(32, 66, 32)), 13);
    for &pos in world.blocks.keys() {
        assert_eq!(a.chunk(pos), b.chunk(pos));
    }
}

/// Stale palette entries must not light a column or survive a reload.
#[test]
fn stale_torch_palette_stays_dark() {
    let mut world = World::grid();
    let mut light = World::engine();
    let p = ivec3(31, 66, 31);
    world.set(p, World::TORCH);
    world.set(p, World::OUT);
    for x in -1..=1 {
        for z in -1..=1 {
            light.light_column(ColumnPos(ivec2(x, z)), &world);
        }
    }
    for &pos in world.blocks.keys() {
        let layer = light.chunk(pos).expect("lit");
        assert!(
            (0..CELL_COUNT as u16).all(|i| layer.block(LocalIndex(i)) == 0)
        );
    }
    light.edit(&[world.set(p, World::TORCH)], &world);
    // A distant emitter must not illuminate an out-of-range column.
    let distant = ivec2(2, 0);
    world.load(ColumnPos(distant));
    light.light_column(ColumnPos(distant), &world);
    assert_eq!(World::block(&light, ivec3(64, 66, 31)), 0);
    let diagonal = IVec2::ONE;
    light.unload_columns(&[ColumnPos(diagonal)], &world);
    light.light_column(ColumnPos(diagonal), &world);
    assert_eq!(World::block(&light, ivec3(32, 66, 32)), 12);
    light.edit(&[world.set(p, World::OUT)], &world);
    light.unload_columns(&[ColumnPos(diagonal)], &world);
    light.light_column(ColumnPos(diagonal), &world);
    assert_eq!(World::block(&light, ivec3(32, 66, 32)), 0);
}

/// Columns that leave together take all their light with them, even around a corner.
#[test]
fn batch_unload_withdraws_light_that_crossed_several_columns() {
    let mut world = World::default();
    let mut light = World::engine();
    let kept = ColumnPos::new(1, 1);
    let gone = [(2, 2), (1, 2), (2, 1)].map(|(x, z)| ColumnPos::new(x, z));
    for col in gone.into_iter().chain([kept]) {
        world.load(col);
    }
    world.set(ivec3(64, 64, 64), World::TORCH);
    for col in gone.into_iter().chain([kept]) {
        world.light(&mut light, col);
    }
    let corner = ivec3(63, 64, 63);
    assert_eq!(World::block(&light, corner), 12);
    world.withdraw(&mut light, &gone, &[]);
    assert_eq!(World::block(&light, corner), 0);
    world.check_relight(&light);
}

/// Leave random groups while edits land in the light their sources left behind.
#[test]
fn batch_unload_matches_full_relight() {
    for seed in 37..61 {
        let mut rng = fastrand::Rng::with_seed(seed);
        let mut world = World::grid();
        let mut light = World::engine();
        // Sparse sources near the seams reach across them but rarely overlap.
        for _ in 0..2 {
            let xz = ivec2(rng.i32(-6..=38), rng.i32(-6..=38));
            world.set(ivec3(xz.x, 67, xz.y), World::TORCH);
        }
        let mut cols: Vec<_> = ColumnPos::default().neighborhood().collect();
        rng.shuffle(&mut cols);
        for &col in &cols {
            world.light(&mut light, col);
        }
        let gone = cols.split_off(rng.usize(3..=8));
        let edits: Vec<_> = (0..rng.usize(0..=24))
            .map(|_| {
                let p = ivec3(
                    rng.i32(-12..=44),
                    rng.i32(66..=68),
                    rng.i32(-12..=44),
                );
                (p, BlockId(rng.u16(0..8)))
            })
            .collect();
        world.withdraw(&mut light, &gone, &edits);
        world.check_relight(&light);
    }
}
