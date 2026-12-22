//! Derive every tree in world space before clipping it to the receiving column.
use glam::{IVec2, IVec3, Vec3Swizzles};
use voxelith_core::{
    BlockId, BlockPos, CELL_COUNT, CHUNK_SIZE, COLUMN_CELLS, SEA_LEVEL,
};

use crate::{
    BlockLayers, ColumnRules, TreeShape, TreeSpecies, Trees, WorldSeed,
    column::{ColumnPass, Surface},
};

/// Inclusive horizontal bounds in world blocks, independent of Bevy.
#[derive(Clone, Copy)]
pub(crate) struct IRect {
    pub min: IVec2,
    pub max: IVec2,
}

#[derive(Clone, Copy)]
pub(crate) struct TreeRoot {
    /// The lowest log, one cell above the dry ground or submerged bed.
    pub pos: IVec3,
    pub species: usize,
    pub seed: u64,
}

impl ColumnPass<'_> {
    /// Resolve each jittered site once in the chunk that owns its root.
    pub(crate) fn roots_in(&self, surfaces: &[Surface]) -> Vec<TreeRoot> {
        let trees = &self.world.rules().trees;
        if trees.species.is_empty() {
            return Vec::new();
        }
        // Preserve tree channels and traversal order while sharing grid clipping.
        self.jittered_sites(trees.spacing, WorldSeed::TREE_JITTER)
            .filter_map(|(p, index)| {
                self.root_at(
                    p,
                    surfaces.get(index).expect("local tree candidate"),
                )
            })
            .collect()
    }

    /// Visit each contributing terrain once (3×3 for the bundled crowns).
    /// Wider packs use the same calculation without a hard radius limit.
    pub(crate) fn roots_near(&self, area: IRect) -> Vec<TreeRoot> {
        let rules = self.world.rules();
        // Bent crowns and aerial roots can extend past the nominal radius.
        let Some(radius) = rules
            .trees
            .species
            .iter()
            .map(|s| s.shape.reach(s.crown_radius.1))
            .max()
        else {
            return Vec::new();
        };
        let size = IVec2::splat(CHUNK_SIZE);
        let reach = IVec2::splat(radius);
        let bounds = rules.border.cells();
        let min = (area.min - reach).max(IVec2::splat(bounds.start));
        let max = (area.max + reach).min(IVec2::splat(bounds.end - 1));
        let start = min.div_euclid(size);
        let end = max.div_euclid(size);
        let mut roots = Vec::new();
        for z in start.y..=end.y {
            for x in start.x..=end.x {
                let terrain = self.world.terrain(IVec2::new(x, z));
                roots.extend(terrain.roots.iter().copied().filter(|root| {
                    // The global radius selects columns. Cull short crowns before
                    // expanding their trunks, leaves and strands into individual cells.
                    let p = root.pos.xz();
                    let tree = rules
                        .trees
                        .species
                        .get(root.species)
                        .expect("cached species");
                    (p - p.clamp(area.min, area.max)).abs().max_element()
                        <= tree.shape.reach(tree.crown_radius.1)
                }));
            }
        }
        // Grid traversal does not order jittered positions; earlier leaves win ties.
        roots.sort_unstable_by_key(|root| root.pos.to_array());
        roots
    }

    /// Sample the bed material and select an eligible species before its density roll.
    fn root_at(&self, p: IVec2, surface: &Surface) -> Option<TreeRoot> {
        let rules = self.world.rules();
        if surface.y < 0 {
            return None;
        }
        // Flooding ends at SEA_LEVEL - 1. A carved pool instead retains its
        // original waterline and the soil below the removed surface cells.
        let depth =
            (SEA_LEVEL - 1 - surface.y).max(i32::from(surface.pool_depth));
        let mut original = *surface;
        original.y += i32::from(surface.pool_depth);
        let mut cover =
            [rules.strata.base_rock; BlockLayers::MAX_SOIL_DEPTH as usize];
        let bed = cover.get_mut(..=usize::from(surface.pool_depth))?;
        rules.layers.cover(&original, bed);
        let [x, z] = p.to_array().map(i64::from);
        let y = i64::from(surface.y);
        let draw = rules.seed.at(x, y, z);
        let species = rules.trees.choose(
            surface,
            *bed.first()?,
            depth,
            draw.unit(WorldSeed::SPECIES),
        )?;
        let tree = rules.trees.species.get(species).expect("selected species");
        let chance = (f64::from(tree.base_chance)
            + f64::from(surface.forest).powi(2))
        .min(1.);
        if draw.unit(WorldSeed::TREE_DENSITY) >= chance {
            return None;
        }
        Some(TreeRoot {
            pos: IVec3::new(p.x, surface.y + 1, p.y),
            species,
            seed: rules.seed.hash(x, y, z, WorldSeed::TREE_SEED),
        })
    }

    /// Clip each world-space tree against the same receiving area used for root discovery.
    pub(super) fn plant(&self, cells: &mut Vec<BlockId>) {
        let rules = self.world.rules();
        let border = rules.border.cells();
        let area = IRect {
            min: self.origin.max(IVec2::splat(border.start)),
            max: (self.origin + IVec2::splat(CHUNK_SIZE - 1))
                .min(IVec2::splat(border.end - 1)),
        };
        TreeColumn { rules, area, cells }.draw(self.roots_near(area));
    }
}

/// A column owns all vertical conflicts for its cells, even for roots outside it.
struct TreeColumn<'a> {
    rules: &'a ColumnRules,
    area: IRect,
    cells: &'a mut Vec<BlockId>,
}

impl TreeColumn<'_> {
    /// Resolve the solid pass first so later logs cannot sever an existing vine.
    fn draw(&mut self, roots: impl IntoIterator<Item = TreeRoot>) {
        let mut chains = Vec::new();
        for root in roots {
            let tree = self
                .rules
                .trees
                .species
                .get(root.species)
                .expect("selected species");
            let mut blocks = root.blocks(tree).peekable();
            while let Some((p, id)) = blocks.next() {
                if !p.xz().cmpge(self.area.min).all()
                    || !p.xz().cmple(self.area.max).all()
                    || !BlockPos(p).in_world()
                {
                    continue;
                }
                let index = p.y.cast_unsigned() as usize * COLUMN_CELLS
                    + BlockPos(p).local().column();
                if let TreeShape::Giant { vines: Some(vines) } = tree.shape
                    && id == vines.block
                {
                    // A strip emits its whole proposed chain contiguously, top first.
                    let mut length = 1;
                    while blocks.next_if(|(_, block)| *block == id).is_some() {
                        length += 1;
                    }
                    chains.push((index, tree.leaves, id, length));
                } else {
                    self.place(tree, index, id, p.y == root.pos.y);
                }
            }
        }
        for (index, leaf, vine, length) in chains {
            if self.cells.get(index + COLUMN_CELLS) != Some(&leaf) {
                continue;
            }
            // Stop at the first obstruction, even if the rest of the column is air.
            for cell in self
                .cells
                .get_mut(..=index)
                .expect("below the supporting leaf")
                .iter_mut()
                .rev()
                .step_by(COLUMN_CELLS)
                .take(length)
            {
                if *cell != BlockId::AIR {
                    break;
                }
                *cell = vine;
            }
        }
    }

    /// Preserve the first canopy and give logs priority over leaves and allowed water.
    fn place(
        &mut self,
        tree: &TreeSpecies,
        index: usize,
        id: BlockId,
        at_bed: bool,
    ) {
        if index >= self.cells.len() {
            self.cells
                .resize((index / CELL_COUNT + 1) * CELL_COUNT, BlockId::AIR);
        }
        let cell = self.cells.get_mut(index).expect("in-column block");
        let layers = &self.rules.layers;
        let water = [layers.fresh_water, layers.salt_water];
        if *cell != BlockId::AIR
            && (id != tree.log
                || !(tree.water_depth > 0 && water.contains(cell)
                    || self
                        .rules
                        .trees
                        .species
                        .iter()
                        .any(|s| *cell == s.leaves)))
        {
            return;
        }
        *cell = id;
        if at_bed
            && id == tree.log
            && matches!(tree.shape, TreeShape::Rooted { .. })
        {
            // A neighbouring foot can cross a step down in the bed. Follow water
            // to the first solid, without tunnelling through that solid into a cave.
            for below in self
                .cells
                .get_mut(..=index)
                .expect("allocated foot")
                .iter_mut()
                .rev()
                .step_by(COLUMN_CELLS)
                .skip(1)
            {
                if !water.contains(below) {
                    break;
                }
                *below = tree.log;
            }
        }
    }
}

impl Trees {
    /// Filter before weighting so incompatible species never absorb a valid site's draw.
    fn choose(
        &self,
        surface: &Surface,
        bed: BlockId,
        depth: i32,
        unit: f64,
    ) -> Option<usize> {
        let eligible = self
            .species
            .iter()
            .enumerate()
            .filter(|(_, tree)| {
                // Keep the original elevation limit for dry upland trees. A
                // species with explicit substrates can grow on a low wetland rim.
                let ground = if tree.ground.is_empty() {
                    (surface.y > SEA_LEVEL || depth > 0)
                        && self.ground.contains(&bed)
                } else {
                    tree.ground.contains(&bed)
                };
                ground
                    && depth <= i32::from(tree.water_depth)
                    && (depth > 0
                        || !matches!(tree.shape, TreeShape::Rooted { .. }))
                    && surface.forest >= tree.min_forest
                    // Both rainfall bounds belong to the shared climate range.
                    && tree
                        .climate
                        .contains(surface.temperature, surface.rainfall)
            })
            .map(|(i, tree)| (i, tree.weight));
        WorldSeed::weighted_pick(unit, eligible)
    }
}

impl TreeShape {
    // The roots parameter counts feet. Each foot extends three steps from the trunk.
    const ROOT_REACH: i32 = 3;

    /// Bound every horizontal offset, including the second half of a giant's trunk.
    pub(crate) fn reach(&self, crown_radius: u8) -> i32 {
        let r = i32::from(crown_radius);
        match self {
            Self::Umbrella { bend } => r + i32::from(bend.1),
            Self::Rooted { .. } => r.max(Self::ROOT_REACH),
            Self::Giant { .. } => r + 1,
            _ => r,
        }
    }
}

impl TreeRoot {
    /// Derive an inclusive size from the root and a local crown offset, never a chunk.
    fn size(&self, (lo, hi): (u8, u8), channel: u32, offset: IVec2) -> i32 {
        let hash = WorldSeed(self.seed.cast_signed()).hash(
            offset.x.into(),
            0,
            offset.y.into(),
            channel,
        );
        i32::from(lo) + (hash % (u64::from(hi - lo) + 1)) as i32
    }

    /// Number the four directions clockwise for both bends and branching roots.
    fn direction(index: i32) -> IVec3 {
        match index {
            0 => IVec3::X,
            1 => IVec3::Z,
            2 => IVec3::NEG_X,
            _ => IVec3::NEG_Z,
        }
    }

    /// Emit a connected bend, a straight trunk or the four shafts of a giant.
    pub(crate) fn blocks(
        &self,
        species: &TreeSpecies,
    ) -> impl Iterator<Item = (IVec3, BlockId)> {
        let height = match species.shape {
            TreeShape::Bush => 1,
            _ => self.size(species.trunk, WorldSeed::TRUNK, IVec2::ZERO),
        };
        let radius =
            self.size(species.crown_radius, WorldSeed::CROWN, IVec2::ZERO);
        let mid = height / 2;
        let (dir, bend) = if let TreeShape::Umbrella { bend } = species.shape {
            let dir = Self::direction(self.size(
                (0, 3),
                WorldSeed::TREE_DIRECTION,
                IVec2::ZERO,
            ));
            (dir, self.size(bend, WorldSeed::TREE_BEND, IVec2::ZERO))
        } else {
            (IVec3::ZERO, 0)
        };
        let top = self.pos + IVec3::Y * (height - 1) + dir * bend;
        let giant = matches!(species.shape, TreeShape::Giant { .. });
        let trunk = (0..height).flat_map(move |y| {
            let p = self.pos + IVec3::Y * y;
            let width = if giant {
                4
            } else if y == mid {
                bend + 1
            } else {
                1
            };
            (0..width).map(move |i| {
                // Fill the horizontal elbow so the upper trunk never floats.
                let offset = if giant {
                    IVec3::new(i % 2, 0, i / 2)
                } else {
                    dir * if y > mid { bend } else { i }
                };
                (p + offset, species.log)
            })
        });
        trunk
            .chain(self.aerial_roots(species))
            .chain(self.crown(species, top, radius))
    }

    /// Rotate evenly spaced feet around the trunk and descend to the shallow bed.
    fn aerial_roots(
        &self,
        species: &TreeSpecies,
    ) -> impl Iterator<Item = (IVec3, BlockId)> {
        let count = match species.shape {
            TreeShape::Rooted { roots } => {
                self.size(roots, WorldSeed::TREE_ROOTS, IVec2::ZERO)
            },
            _ => 0,
        };
        let start = self.size((0, 7), WorldSeed::TREE_DIRECTION, IVec2::ZERO);
        let mut used = 0_u8;
        (0..count).flat_map(move |i| {
            let slot = (start + i * 8 / count) % 8;
            let axis = Self::direction(slot / 2);
            let joint =
                self.pos + axis + IVec3::Y * (TreeShape::ROOT_REACH - 1);
            // Adjacent roots can share the first log but must emit it only once.
            let bit = 1 << (slot / 2);
            let shoulder = (used & bit == 0).then_some(joint);
            used |= bit;
            // Turn the middle step of alternate roots, keeping every log face-connected.
            let knee = joint
                + if slot % 2 == 0 {
                    axis
                } else {
                    IVec3::new(-axis.z, 0, axis.x)
                };
            let foot = knee - IVec3::Y + axis;
            shoulder
                .into_iter()
                .chain([knee, knee - IVec3::Y, foot, foot - IVec3::Y])
                .map(|p| (p, species.log))
        })
    }

    /// Emit vertical strips so a strand or vine starts exactly under its lowest leaf.
    fn crown(
        &self,
        tree: &TreeSpecies,
        top: IVec3,
        radius: i32,
    ) -> impl Iterator<Item = (IVec3, BlockId)> {
        let giant = matches!(tree.shape, TreeShape::Giant { .. });
        let range = -radius..=radius + i32::from(giant);
        range.clone().flat_map(move |z| {
            range
                .clone()
                .filter_map(move |x| {
                    let offset = IVec2::new(x, z);
                    let (mut bottom, high) =
                        self.section(tree.shape, offset, radius)?;
                    let shaft = (0..=i32::from(giant)).contains(&x)
                        && (0..=i32::from(giant)).contains(&z);
                    if shaft {
                        // A central cap can only occupy cells above the last log.
                        bottom = 1;
                    } else if matches!(tree.shape, TreeShape::Rooted { .. }) {
                        bottom = bottom
                            .max(self.pos.y + TreeShape::ROOT_REACH - top.y);
                    } else {
                        bottom = bottom.max(self.pos.y - top.y);
                    }
                    let center = top + IVec3::new(x, 0, z);
                    let leaves = (bottom..=high)
                        .rev()
                        .map(move |dy| (center + IVec3::Y * dy, tree.leaves));
                    let vines = if let TreeShape::Giant { vines: Some(vines) } =
                        tree.shape
                        && !shaft
                        && bottom <= high
                        && WorldSeed(self.seed.cast_signed()).unit(
                            x.into(),
                            0,
                            z.into(),
                            WorldSeed::TREE_VINE,
                        ) < f64::from(vines.chance)
                    {
                        Some(vines)
                    } else {
                        None
                    };
                    let hanging = vines.into_iter().flat_map(move |v| {
                        let length = self.size(
                            v.length,
                            WorldSeed::TREE_VINE_LENGTH,
                            offset,
                        );
                        (1..=length).map(move |i| {
                            (center + IVec3::Y * (bottom - i), v.block)
                        })
                    });
                    Some(leaves.chain(hanging))
                })
                .flatten()
        })
    }

    /// Invert the circular cross sections to get the first and last leaf at each XZ.
    fn section(
        &self,
        shape: TreeShape,
        offset: IVec2,
        r: i32,
    ) -> Option<(i32, i32)> {
        if matches!(shape, TreeShape::Giant { .. }) {
            // Measure radius from the nearest of the four shafts, so the
            // flattened crown reaches r blocks past both sides of the trunk.
            let radial = offset - offset.clamp(IVec2::ZERO, IVec2::ONE);
            let half = (r * r - radial.length_squared()).checked_isqrt()? / 2;
            return Some((-half, half));
        }
        let distance = offset.length_squared();
        let half = (r * r - distance).checked_isqrt()?;
        Some(match shape {
            TreeShape::Cone => {
                // Invert the old two-layers-per-step cone, rounding radial distance up.
                let side = distance.isqrt();
                let ceil = side + i32::from(side * side < distance);
                (-r, r.min(r + 1 - 2 * ceil))
            },
            TreeShape::Umbrella { .. } => (0, 1),
            TreeShape::Weeping { strands }
                if distance + 2 * offset.abs().max_element() + 1 > r * r =>
            {
                // Only a cardinal neighbour outside the disk exposes a rim.
                (
                    -half - self.size(strands, WorldSeed::TREE_STRAND, offset),
                    half,
                )
            },
            _ => (-half, half),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Generator, LayerBlock, WorldGenConfig};
    use std::{collections::HashMap, path::Path};
    use voxelith_core::{BlockRegistry, Content, SEA_LEVEL, WorldBorder};

    struct Grove {
        registry: BlockRegistry,
        config: WorldGenConfig,
    }

    impl Grove {
        // Keep an entire test tree inside one chunk, including the bed.
        const ROOT: TreeRoot = TreeRoot {
            pos: IVec3::new(16, 4, 16),
            species: 0,
            seed: 7,
        };

        /// Apply the real overlap policy to a known tree and an obstructed column.
        fn paint(mut self, tree: TreeSpecies, cells: &mut Vec<BlockId>) {
            self.config.trees.species = vec![tree];
            let world =
                Generator::new(1, WorldBorder::DEFAULT_RADIUS, self.config);
            let area = IRect {
                min: IVec2::ZERO,
                max: IVec2::splat(CHUNK_SIZE - 1),
            };
            TreeColumn {
                rules: world.rules(),
                area,
                cells,
            }
            .draw([Self::ROOT]);
        }

        /// Resolve the actual species so a wrong shape in the pack also fails the test.
        fn load() -> Self {
            let path = Path::new(BlockRegistry::BUNDLED_CONTENT);
            let registry = Content::load(path).unwrap().blocks;
            let config = WorldGenConfig::load(path, &registry).unwrap();
            Self { registry, config }
        }

        /// Fix size and root draws, distinguishing the two jungle species by height.
        fn specimen(&self, wood: &str, height: u8, radius: u8) -> TreeSpecies {
            let log = self.registry.id(&format!("base:log-{wood}")).unwrap();
            let mut tree = self
                .config
                .trees
                .species
                .iter()
                .find(|s| {
                    s.log == log && (s.trunk.0..=s.trunk.1).contains(&height)
                })
                .unwrap_or_else(|| {
                    panic!("missing {wood} tree of height {height}")
                })
                .clone();
            assert!(
                (tree.crown_radius.0..=tree.crown_radius.1).contains(&radius)
            );
            tree.trunk = (height, height);
            tree.crown_radius = (radius, radius);
            tree
        }
    }

    impl TreeRoot {
        /// Collect an isolated tree and reject duplicate or conflicting emissions.
        fn sample(seed: u64, tree: &TreeSpecies) -> HashMap<IVec3, BlockId> {
            let root = Self {
                pos: IVec3::ZERO,
                species: 0,
                seed,
            };
            let mut blocks = HashMap::new();
            for (p, id) in root.blocks(tree) {
                assert!(blocks.insert(p, id).is_none(), "duplicate {p}");
            }
            blocks
        }
    }

    /// A grass-only whitelist used to erase every root when podzol replaced grass.
    #[test]
    fn podzol_restores_cold_forest_roots() {
        let mut grove = Grove::load();
        // Keep the original seven landforms so adding wetlands cannot shift
        // the control heights, forest values or coordinate hashes.
        grove.config.landforms.retain(|form| form.code != "wetland");
        let podzol = grove.registry.id("base:podzol").unwrap();
        let spruce = grove.registry.id("base:log-spruce").unwrap();
        let mut old = grove.config.clone();
        // In this temperature band the pre-biome pack used grass over fertile soil
        // and only the original oak, birch and pine took part in the draw.
        old.layers
            .layers
            .retain(|l| matches!(l.block, LayerBlock::ByFertility(_)));
        old.trees.species.truncate(3);
        let before = Generator::new(1, WorldBorder::DEFAULT_RADIUS, old);
        let after =
            Generator::new(1, WorldBorder::DEFAULT_RADIUS, grove.config);
        let mut positions = [Vec::new(), Vec::new()];
        let mut spruces = 0;
        for (xs, zs) in [(16..20, -304..-302), (24..26, -304..-300)] {
            for z in zs {
                for x in xs.clone() {
                    let column = IVec2::new(x, z);
                    let origin = column * CHUNK_SIZE;
                    let region = after.region((origin.x, origin.y).into());
                    let chunks = after.generate_column(column);
                    for dz in 0..CHUNK_SIZE {
                        for dx in 0..CHUNK_SIZE {
                            let p = origin + IVec2::new(dx, dz);
                            let y = after.surface_height(p.x, p.y);
                            let c = region.climate(p.x, p.y);
                            assert!(
                                c.temperature_at(y) <= 4.0
                                    && c.forest_at(y) >= 0.5
                            );
                            let ground = BlockPos(IVec3::new(p.x, y, p.y));
                            assert_eq!(
                                chunks[ground.chunk().0.y.cast_unsigned()
                                    as usize]
                                    .get(ground.local()),
                                podzol,
                                "{p}"
                            );
                        }
                    }
                    let original = before.terrain(column);
                    let current = after.terrain(column);
                    positions[0].extend(original.roots.iter().map(|r| r.pos));
                    positions[1].extend(current.roots.iter().map(|r| r.pos));
                    spruces += current
                        .roots
                        .iter()
                        .filter(|r| {
                            after.rules().trees.species[r.species].log == spruce
                        })
                        .count();
                }
            }
        }
        let counts = positions.each_ref().map(Vec::len);
        eprintln!(
            "16 cold forest columns, grass vs podzol roots: {counts:?}, spruce: {spruces}"
        );
        assert!(spruces > 0);
        assert_eq!(positions[1], positions[0]);
    }

    /// Preserve the original horizontal disks when generating crowns in vertical strips.
    #[test]
    fn round_and_cone_keep_their_original_sections() {
        let grove = Grove::load();
        for (wood, height) in [("oak", 6), ("pine", 9)] {
            for r in [2_i32, 3] {
                let tree =
                    grove.specimen(wood, height, r.cast_unsigned() as u8);
                let blocks = TreeRoot::sample(5, &tree);
                let top = IVec3::Y * (i32::from(height) - 1);
                for dy in -r..=r {
                    let limit = if wood == "oak" {
                        r * r - dy * dy
                    } else {
                        ((r - dy + 1) / 2).pow(2)
                    };
                    for dx in -r..=r {
                        for dz in -r..=r {
                            let p = top + IVec3::new(dx, dy, dz);
                            let trunk = dx == 0 && dz == 0 && dy <= 0;
                            assert_eq!(
                                blocks.get(&p) == Some(&tree.leaves),
                                !trunk && dx * dx + dz * dz <= limit,
                                "{wood} {r} {p}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// Mid-height offsets must leave a connected trunk and two flat, circular layers.
    #[test]
    fn umbrella_trunk_bends_then_flat_crown() {
        let tree = Grove::load().specimen("acacia", 7, 4);
        for seed in 0..16 {
            let blocks = TreeRoot::sample(seed, &tree);
            let top = *blocks
                .iter()
                .find(|(p, id)| p.y == 6 && **id == tree.log)
                .unwrap()
                .0;
            let bend = top.x.abs() + top.z.abs();
            assert!((1..=2).contains(&bend) && (top.x == 0 || top.z == 0));
            for y in 0..=6 {
                let offset = if y <= 3 { IVec3::ZERO } else { top.with_y(0) };
                assert_eq!(blocks[&(offset + IVec3::Y * y)], tree.log);
            }
            for step in 0..=bend {
                let p = top.with_y(0).signum() * step + IVec3::Y * 3;
                assert_eq!(blocks[&p], tree.log);
            }
            for dx in -4..=4 {
                for dz in -4..=4 {
                    for dy in 0..=1 {
                        let offset = IVec3::new(dx, dy, dz);
                        if offset != IVec3::ZERO {
                            assert_eq!(
                                blocks.get(&(top + offset))
                                    == Some(&tree.leaves),
                                dx * dx + dz * dz <= 16
                            );
                        }
                    }
                }
            }
            assert!(
                blocks
                    .iter()
                    .all(|(p, id)| *id == tree.log || (6..=7).contains(&p.y))
            );
        }
    }

    /// Each exposed rim column extends its spherical base by two to four leaves.
    #[test]
    fn weeping_strands_hang_within_range() {
        let tree = Grove::load().specimen("willow", 7, 3);
        let mut lengths = std::collections::HashSet::new();
        for seed in 0..8 {
            let blocks = TreeRoot::sample(seed, &tree);
            for x in -3_i32..=3 {
                for z in -3_i32..=3 {
                    let d = x * x + z * z;
                    if d > 9 || d == 0 {
                        continue;
                    }
                    let bottom = 6 - (9 - d).isqrt();
                    let mut y = bottom;
                    while blocks.get(&IVec3::new(x, y - 1, z))
                        == Some(&tree.leaves)
                    {
                        y -= 1;
                    }
                    let edge = [IVec2::X, IVec2::NEG_X, IVec2::Y, IVec2::NEG_Y]
                        .iter()
                        .any(|dir| {
                            (IVec2::new(x, z) + dir).length_squared() > 9
                        });
                    if edge {
                        assert!((2..=4).contains(&(bottom - y)));
                        lengths.insert(bottom - y);
                    } else {
                        assert_eq!(y, bottom);
                    }
                }
            }
        }
        assert_eq!(lengths.len(), 3);
    }

    /// The broad crown carries continuous, bounded chains below real leaves only.
    #[test]
    fn giant_has_two_by_two_trunk_and_vines() {
        let grove = Grove::load();
        let tree = grove.specimen("jungle", 18, 6);
        let vine = grove.registry.id("base:vine").unwrap();
        let blocks = TreeRoot::sample(7, &tree);
        for y in 0..18 {
            for x in 0..2 {
                for z in 0..2 {
                    assert_eq!(blocks[&IVec3::new(x, y, z)], tree.log);
                }
            }
        }
        let mut chains = 0;
        for (&p, &id) in &blocks {
            if id == tree.leaves {
                assert!((p.y - 17).abs() < 6);
            }
            if id != vine {
                continue;
            }
            let above = blocks[&(p + IVec3::Y)];
            assert!(grove.registry.is_attached(
                vine,
                BlockId::AIR.into(),
                Some(above)
            ));
            if above == vine {
                continue;
            }
            assert_eq!(above, tree.leaves);
            let length = (0..)
                .take_while(|i| blocks.get(&(p - IVec3::Y * *i)) == Some(&vine))
                .count();
            assert!((2..=6).contains(&length));
            chains += 1;
        }
        assert!((1..100).contains(&chains), "{chains}");
    }

    /// In two water cells, three to five separate feet reach the bed beside the trunk.
    #[test]
    fn rooted_roots_reach_the_bed() {
        let tree = Grove::load().specimen("mangrove", 7, 2);
        let mut counts = std::collections::HashSet::new();
        for seed in 0..32 {
            let blocks = TreeRoot::sample(seed, &tree);
            assert_eq!(blocks[&IVec3::ZERO], tree.log);
            let feet: Vec<_> = blocks
                .iter()
                .filter(|(p, id)| {
                    p.y == 0 && **p != IVec3::ZERO && **id == tree.log
                })
                .collect();
            assert!((3..=5).contains(&feet.len()));
            counts.insert(feet.len());
            // A diagonal touching only at an edge has no path of solid faces
            // to the trunk, even if every foot reaches the correct height.
            let mut connected = std::collections::HashSet::from([IVec3::ZERO]);
            let mut pending = vec![IVec3::ZERO];
            while let Some(p) = pending.pop() {
                for face in voxelith_core::Face::ALL {
                    let q = p + face.normal();
                    if blocks.get(&q) == Some(&tree.log) && connected.insert(q)
                    {
                        pending.push(q);
                    }
                }
            }
            for (&p, _) in feet {
                assert!(p.xz().length_squared() > 1);
                assert!(connected.contains(&p), "disconnected foot at {p}");
            }
            assert!(blocks.keys().all(|p| p.y >= 0));
        }
        assert_eq!(counts.len(), 3);
    }

    /// A bush has one log and a skirt at exactly the same height, never below it.
    #[test]
    fn bush_crown_touches_ground() {
        let tree = Grove::load().specimen("jungle", 1, 2);
        let blocks = TreeRoot::sample(0, &tree);
        assert_eq!(blocks[&IVec3::ZERO], tree.log);
        assert_eq!(blocks.values().filter(|&&id| id == tree.log).count(), 1);
        assert_eq!(blocks[&IVec3::X], tree.leaves);
        assert!(blocks.keys().all(|p| p.y >= 0));
    }

    /// A solid ceiling cannot replace a leaf anchor, and a gap below a rock stays empty.
    #[test]
    fn vines_stop_at_the_first_obstruction() {
        let grove = Grove::load();
        let vine = grove.registry.id("base:vine").unwrap();
        let rock = grove.config.strata.base_rock;
        let mut tree = grove.specimen("jungle", 18, 6);
        let TreeShape::Giant { vines: Some(rule) } = &mut tree.shape else {
            panic!("expected hanging vines")
        };
        rule.chance = 1.;
        rule.length = (4, 4);
        // All three strips start with leaves at dy=15 on the same ellipsoid.
        let mut cells = vec![BlockId::AIR; CELL_COUNT];
        let index = |dy, dz| {
            BlockPos(Grove::ROOT.pos + IVec3::new(3, dy, dz)).local().0 as usize
        };
        cells[index(13, 0)] = rock;
        cells[index(15, 1)] = rock;
        grove.paint(tree, &mut cells);
        let column = |z| [14, 13, 12, 11].map(|y| cells[index(y, z)]);
        assert_eq!(column(0), [vine, rock, BlockId::AIR, BlockId::AIR]);
        assert_eq!(column(1), [BlockId::AIR; 4]);
        assert_eq!(column(2), [vine; 4]);
    }

    /// Feet must reach the local bed without overwriting soil or water under the soil.
    #[test]
    fn mangrove_logs_follow_both_water_types_to_the_bed() {
        for salt in [true, false] {
            let grove = Grove::load();
            let tree = grove.specimen("mangrove", 7, 2);
            let log = tree.log;
            let mud = grove.registry.id("base:mud").unwrap();
            let water = if salt {
                grove.config.layers.salt_water
            } else {
                grove.config.layers.fresh_water
            };
            let mut cells = vec![BlockId::AIR; CELL_COUNT];
            // The trunk stands on a shelf in one cell of water, with a
            // two-cell depth at every surrounding foot.
            let at = BlockPos(Grove::ROOT.pos).local().column();
            let bottom = 2 * COLUMN_CELLS;
            cells[..5 * COLUMN_CELLS].fill(water);
            cells[bottom..bottom + COLUMN_CELLS].fill(mud);
            cells[3 * COLUMN_CELLS + at] = mud;
            grove.paint(tree, &mut cells);
            let mut feet = 0;
            for i in 0..COLUMN_CELLS {
                assert_eq!(cells[COLUMN_CELLS + i], water);
                assert_eq!(cells[bottom + i], mud);
                if i == at {
                    assert_eq!(cells[3 * COLUMN_CELLS + i], mud);
                    assert_eq!(cells[4 * COLUMN_CELLS + i], log);
                } else if cells[4 * COLUMN_CELLS + i] == log {
                    assert_eq!(cells[3 * COLUMN_CELLS + i], log);
                    feet += 1;
                }
            }
            assert!((3..=5).contains(&feet));
        }
    }

    /// Dry mud admits willow, while mangroves require water even in a raised pool.
    #[test]
    fn wetland_tree_gates_use_the_carved_depth() {
        let grove = Grove::load();
        let wetland = grove
            .config
            .landforms
            .iter()
            .position(|f| f.code == "wetland")
            .unwrap() as u8;
        let world =
            Generator::new(1, WorldBorder::DEFAULT_RADIUS, grove.config);
        let pass = ColumnPass::new(&world, IVec2::ZERO);
        for (temperature, pool_depth, wood) in [
            (4., 0, Some("spruce")),
            (4., 1, None),
            (15., 0, Some("willow")),
            (15., 1, None),
            (25., 0, None),
            (25., 1, Some("mangrove")),
            (25., 2, Some("mangrove")),
        ] {
            let surface = Surface::builder()
                .y(SEA_LEVEL + 2 - i32::from(pool_depth))
                .temperature(temperature)
                .rainfall(0.8)
                .forest(1.)
                .oceanicity(0.)
                .landform(wetland)
                .pool_depth(pool_depth)
                .build();
            let actual = pass.root_at(IVec2::ZERO, &surface).map(|root| {
                assert_eq!(root.pos.y, surface.y + 1);
                world.rules().trees.species[root.species].log
            });
            let expected = wood.map(|code| {
                grove.registry.id(&format!("base:log-{code}")).unwrap()
            });
            assert_eq!(actual, expected, "{temperature}, depth={pool_depth}");
        }
    }

    /// The saline mud gate and the species' depth limit are independent.
    #[test]
    fn species_ground_and_water_depth_gate_roots() {
        let grove = Grove::load();
        let log = grove.registry.id("base:log-mangrove").unwrap();
        let world =
            Generator::new(1, WorldBorder::DEFAULT_RADIUS, grove.config);
        let pass = ColumnPass::new(&world, IVec2::ZERO);
        for (depth, ocean, expected) in [
            (1, 1., true),
            (2, 1., true),
            (3, 1., false),
            (2, 0., false),
            (0, 1., false),
        ] {
            let surface = Surface::builder()
                .y(SEA_LEVEL - 1 - depth)
                .temperature(20.)
                .rainfall(0.5)
                .forest(1.)
                .oceanicity(ocean)
                .build();
            let root = pass.root_at(IVec2::ZERO, &surface);
            assert_eq!(root.is_some(), expected, "{depth}, {ocean}");
            if let Some(root) = root {
                assert_eq!(world.rules().trees.species[root.species].log, log);
                assert_eq!(root.pos.y, surface.y + 1);
            }
        }
    }

    /// Dry acacias can grow in open savanna, up to and including the maximum rainfall.
    #[test]
    fn base_chance_grows_trees_without_forest() {
        let grove = Grove::load();
        // Every climate consumer must see the upper rain limit, even outside tree selection.
        let range = grove.specimen("acacia", 6, 3).climate;
        assert!(range.contains(26., 0.5));
        assert!(!range.contains(26., 0.5_f32.next_up()));
        let acacia = grove.registry.id("base:log-acacia").unwrap();
        let world =
            Generator::new(1, WorldBorder::DEFAULT_RADIUS, grove.config);
        let pass = ColumnPass::new(&world, IVec2::ZERO);
        let mut surface = Surface::builder()
            .y(SEA_LEVEL + 6)
            .temperature(26.)
            .rainfall(0.5)
            .forest(0.)
            .oceanicity(0.)
            .build();
        for (rain, forest, expected) in [
            (0.5, 0., 0.03),
            (0.5, 0.5, 0.28),
            (0.5, 1., 1.),
            (0.501, 0., 0.),
        ] {
            surface.rainfall = rain;
            surface.forest = forest;
            let mut count = 0;
            for x in 0..10_000 {
                if let Some(root) = pass.root_at(IVec2::new(x, 0), &surface) {
                    assert_eq!(
                        world.rules().trees.species[root.species].log,
                        acacia
                    );
                    count += 1;
                }
            }
            let fraction = f64::from(count) / 10_000.;
            assert!(
                (fraction - expected).abs() < 0.01,
                "{rain}, {forest}, {fraction}"
            );
        }
    }
}
