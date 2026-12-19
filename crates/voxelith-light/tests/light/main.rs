//! Compare incremental lighting with full relaxation on a padded 3x3 world.
#![expect(
    clippy::indexing_slicing,
    reason = "fixtures stay inside the padded test grid"
)]

use std::collections::{HashMap, HashSet};

use glam::{IVec2, IVec3, Vec3Swizzles, ivec2, ivec3};
use voxelith_core::{
    BlockId, BlockPos, CELL_COUNT, CHUNK_SIZE, COLUMN_CELLS, ChunkPos,
    ChunkStorage, LocalIndex, WORLD_HEIGHT,
};
use voxelith_light::{BlockSource, ChunkLight, LightTables, SkyLight};

#[derive(Default)]
struct World {
    blocks: HashMap<ChunkPos, ChunkStorage>,
    lit: HashSet<IVec2>,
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
    const SIDE: usize = (3 * CHUNK_SIZE + 2) as usize;
    const PLANE: usize = Self::SIDE * Self::SIDE;

    /// Include a top slab, a vertical barrier and stronger attenuation for random edits.
    fn engine() -> SkyLight {
        SkyLight::new(LightTables {
            opacity: Box::new([0, ChunkLight::MAX, 1, 1, 0, 0, 0, 4]),
            faces: Box::new([0, 0, 0, 0, 2, 1, 16, 0]),
        })
    }

    /// Load complete columns with a flat solid base below y=60.
    fn load(&mut self, col: IVec2) {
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
    fn light(&mut self, sky: &mut SkyLight, col: IVec2) {
        self.lit.insert(col);
        let changes = sky.light_column(col, self);
        for &pos in self.blocks.keys() {
            if (pos.0.xz() - col).abs().max_element() <= 1 {
                assert!(changes.chunks.contains(&pos));
            }
        }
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
    fn at(sky: &SkyLight, p: IVec3) -> u8 {
        let pos = BlockPos(p);
        sky.chunk(pos.chunk()).expect("lit").get(pos.local())
    }

    /// Map negative coordinates and one cell of padding on each side.
    fn index(p: IVec3) -> usize {
        let q = (p + ivec3(33, 1, 33)).as_usizevec3();
        q.y * Self::PLANE + q.z * Self::SIDE + q.x
    }

    /// Rebuild all seeds and relax every non-fixed cell until no value changes.
    /// Missing columns remain black in the padding, independent of loaded blocks.
    fn check(&self, sky: &SkyLight) {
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
            if !self.lit.contains(&pos.0.xz()) {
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
                assert_eq!(chunk.get(cell), levels[Self::index(p)], "at {p:?}");
            }
        }
    }

    /// Cover part of each column with a different roof spanning a layer boundary.
    fn grid() -> Self {
        let mut world = Self::default();
        for z in -1..=1 {
            for x in -1..=1 {
                let col = ivec2(x, z);
                world.load(col);
                let o = col * 32;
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
    world.load(IVec2::ZERO);
    world.light(&mut sky, IVec2::ZERO);
    for pos in ChunkPos::column_layers(IVec2::ZERO) {
        for i in 0..CELL_COUNT as u16 {
            let p = pos.block(LocalIndex(i)).0;
            assert_eq!(
                World::at(&sky, p),
                if p.y >= 60 { ChunkLight::MAX } else { 0 }
            );
        }
    }
}

/// Horizontal light under a roof attenuates from the open edge.
#[test]
fn overhang_decays_one_per_step() {
    let mut world = World::default();
    let mut sky = World::engine();
    world.load(IVec2::ZERO);
    world.roof(ivec3(8, 64, 0), ivec2(31, 31), World::STONE);
    world.light(&mut sky, IVec2::ZERO);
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
    world.load(IVec2::ZERO);
    for y in 70..72 {
        world.roof(ivec3(0, y, 0), ivec2(15, 31), World::LEAF);
    }
    for y in 60..65 {
        world.roof(ivec3(16, y, 0), ivec2(31, 31), World::WATER);
    }
    world.light(&mut sky, IVec2::ZERO);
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
    world.load(IVec2::ZERO);
    let p = ivec3(12, 40, 12);
    world.set(p, BlockId::AIR);
    world.light(&mut sky, IVec2::ZERO);
    assert_eq!(World::at(&sky, p), 0);
}

/// An edit must preserve snapshots and invalidate diagonal meshes across corners.
#[test]
fn roof_darkens_below_and_removal_restores() {
    let mut world = World::default();
    let mut sky = World::engine();
    world.load(IVec2::ZERO);
    world.light(&mut sky, IVec2::ZERO);
    let p = ivec3(0, 96, 0);
    let before: Vec<_> = ChunkPos::column_layers(IVec2::ZERO)
        .map(|pos| (pos, std::sync::Arc::clone(sky.chunk(pos).expect("lit"))))
        .collect();
    let changes = sky.edit(&[world.set(p, World::STONE)], &world);
    assert!(changes.chunks.contains(&ChunkPos(ivec3(-1, 2, -1))));
    assert!(World::at(&sky, p - IVec3::Y) < ChunkLight::MAX);
    assert_eq!(before[3].1.get(LocalIndex(0)), ChunkLight::MAX);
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
    world.load(IVec2::ZERO);
    world.light(&mut sky, IVec2::ZERO);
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
    world.load(IVec2::ZERO);
    world.load(IVec2::X);
    world.roof(ivec3(0, 64, 0), ivec2(31, 31), World::STONE);
    world.light(&mut sky, IVec2::ZERO);
    assert_eq!(World::at(&sky, ivec3(31, 63, 16)), 0);
    world.check(&sky);
    world.light(&mut sky, IVec2::X);
    assert_eq!(World::at(&sky, ivec3(31, 63, 16)), 14);
    world.check(&sky);
}

/// The slab is sky-lit but its covered underside cuts the shaft.
#[test]
fn slab_roof_blocks_downward_light() {
    let mut world = World::default();
    let mut sky = World::engine();
    world.load(IVec2::ZERO);
    world.roof(ivec3(8, 64, 0), ivec2(31, 31), World::SLAB);
    world.light(&mut sky, IVec2::ZERO);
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
            world.light(&mut a, ivec2(x, z));
            world.light(&mut b, ivec2(-x, -z));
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
        let col = ivec2(rng.i32(-1..=1), rng.i32(-1..=1));
        match rng.u8(0..5) {
            0 | 1 if !world.lit.contains(&col) => world.light(&mut sky, col),
            0 | 1 => {
                world.lit.remove(&col);
                sky.unload_column(col, &world);
            },
            kind => {
                let count = if kind == 2 { 1 } else { rng.usize(2..=12) };
                let mut edits = Vec::new();
                let start = col * 32 + ivec2(rng.i32(0..32), rng.i32(0..32));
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
    world.load(IVec2::ZERO);
    world.load(IVec2::X);
    world.roof(ivec3(0, 64, 0), ivec2(31, 31), World::STONE);
    world.light(&mut sky, IVec2::X);
    world.light(&mut sky, IVec2::ZERO);
    let p = ivec3(31, 63, 16);
    assert_eq!(World::at(&sky, p), 14);
    world.lit.remove(&IVec2::X);
    world.blocks.retain(|pos, _| pos.0.xz() != IVec2::X);
    sky.unload_column(IVec2::X, &world);
    assert_eq!(World::at(&sky, p), 0);
    world.check(&sky);
}
