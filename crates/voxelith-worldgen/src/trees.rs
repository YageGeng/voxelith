//! Derive every tree in world space before clipping it to the receiving column.
use glam::{IVec2, IVec3, Vec3Swizzles};
use voxelith_core::{BlockId, BlockPos, CELL_COUNT, CHUNK_SIZE, LocalIndex};

use crate::{
    CrownShape, TreeSpecies, Trees, WorldSeed,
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
    /// The lowest log, one cell above grass.
    pub pos: IVec3,
    pub species: usize,
    pub seed: u64,
}

impl ColumnPass<'_> {
    /// Resolve each jittered site once in the chunk that owns its root.
    pub(crate) fn roots_in(&self, surfaces: &[Surface]) -> Vec<TreeRoot> {
        let origin = self.origin;
        let rules = self.world.rules();
        let trees = &rules.trees;
        if trees.species.is_empty() {
            return Vec::new();
        }
        let min = origin;
        let max = origin + IVec2::splat(CHUNK_SIZE - 1);
        let spacing = IVec2::splat(trees.spacing);
        let start = min.div_euclid(spacing);
        let end = max.div_euclid(spacing);
        let seed = rules.seed;
        let mut roots = Vec::new();
        for z in start.y..=end.y {
            for x in start.x..=end.x {
                // Wide intermediates keep even very large pack spacings in range.
                let jitter = |channel| {
                    (seed.hash(x.into(), 0, z.into(), channel)
                        % u64::from(trees.spacing.cast_unsigned()))
                        as i64
                };
                let p = IVec2::new(x, z).as_i64vec2()
                    * i64::from(trees.spacing)
                    + glam::I64Vec2::from_array(
                        WorldSeed::TREE_JITTER.map(jitter),
                    );
                if p.cmpge(min.as_i64vec2()).all()
                    && p.cmple(max.as_i64vec2()).all()
                {
                    let p = p.as_ivec2();
                    let local = p - origin;
                    let index = LocalIndex::column_index(
                        local.x.cast_unsigned() as u8,
                        local.y.cast_unsigned() as u8,
                    );
                    let surface =
                        surfaces.get(index).expect("local tree candidate");
                    if rules
                        .border
                        .contains_block(BlockPos(IVec3::new(p.x, 0, p.y)))
                        && let Some(root) = self.root_at(p, surface)
                    {
                        roots.push(root);
                    }
                }
            }
        }
        roots
    }

    /// Visit each contributing terrain once (3×3 for the bundled crowns).
    /// Wider packs use the same calculation without a hard radius limit.
    pub(crate) fn roots_near(&self, area: IRect) -> Vec<TreeRoot> {
        let rules = self.world.rules();
        let Some(radius) =
            rules.trees.species.iter().map(|s| s.crown_radius.1).max()
        else {
            return Vec::new();
        };
        let size = IVec2::splat(CHUNK_SIZE);
        let reach = IVec2::splat(i32::from(radius) + 1);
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
                    let p = root.pos.xz();
                    p.cmpge(min).all() && p.cmple(max).all()
                }));
            }
        }
        // Grid traversal does not order jittered positions; earlier leaves win ties.
        roots.sort_unstable_by_key(|root| root.pos.to_array());
        roots
    }

    /// Evaluate the top material using the cached surface climate.
    fn root_at(&self, p: IVec2, surface: &Surface) -> Option<TreeRoot> {
        let rules = self.world.rules();
        let seed = rules.seed;
        let [x, z] = p.to_array().map(i64::from);
        let y = i64::from(surface.y);
        if surface.y <= voxelith_core::SEA_LEVEL
            || seed.unit(x, y, z, WorldSeed::TREE_DENSITY)
                >= f64::from(surface.forest).powi(2)
        {
            return None;
        }
        let layers = &rules.layers;
        let mut top = [rules.strata.base_rock];
        layers.cover(surface, &mut top);
        if !layers.grass.values().any(|&grass| grass == top[0]) {
            return None;
        }
        Some(TreeRoot {
            pos: IVec3::new(p.x, surface.y + 1, p.y),
            species: rules
                .trees
                .choose(surface, seed.unit(x, y, z, WorldSeed::SPECIES))?,
            seed: seed.hash(x, y, z, WorldSeed::TREE_SEED),
        })
    }

    /// Write only the in-world part of the receiving column, preserving water and rock.
    pub(super) fn plant(&self, cells: &mut Vec<BlockId>) {
        let origin = self.origin;
        let rules = self.world.rules();
        let trees = &rules.trees;
        let border = rules.border.cells();
        let area = IRect {
            min: origin.max(IVec2::splat(border.start)),
            max: (origin + IVec2::splat(CHUNK_SIZE - 1))
                .min(IVec2::splat(border.end - 1)),
        };
        for root in self.roots_near(area) {
            let tree =
                trees.species.get(root.species).expect("selected species");
            for (p, id) in root.blocks(tree) {
                if !p.xz().cmpge(area.min).all()
                    || !p.xz().cmple(area.max).all()
                    || !BlockPos(p).in_world()
                {
                    continue;
                }
                // The dense column spans multiple chunk layers in storage order.
                let index = p.y.cast_unsigned() as usize
                    * voxelith_core::COLUMN_CELLS
                    + BlockPos(p).local().column();
                // A canopy may be the first write above the terrain's top layer.
                if index >= cells.len() {
                    cells.resize(
                        (index / CELL_COUNT + 1) * CELL_COUNT,
                        BlockId::AIR,
                    );
                }
                let cell = cells.get_mut(index).expect("in-column block");
                if *cell == BlockId::AIR
                    || (id == tree.log
                        && trees.species.iter().any(|s| *cell == s.leaves))
                {
                    *cell = id;
                }
            }
        }
    }
}

impl Trees {
    /// Draw only from species adapted to the root's altitude and moisture.
    fn choose(&self, surface: &Surface, unit: f64) -> Option<usize> {
        let eligible = self
            .species
            .iter()
            .enumerate()
            .filter(|(_, tree)| {
                surface.forest >= tree.min_forest
                    && tree
                        .climate
                        .contains(surface.temperature, surface.rainfall)
            })
            .map(|(i, tree)| (i, tree.weight));
        WorldSeed::weighted_pick(unit, eligible)
    }
}
impl TreeRoot {
    /// Emit a solid trunk and a crown centred at its last log, without duplicate cells.
    pub(crate) fn blocks(
        &self,
        species: &TreeSpecies,
    ) -> impl Iterator<Item = (IVec3, BlockId)> {
        let size = |(low, high): (u8, u8), channel| {
            let hash =
                WorldSeed(self.seed.cast_signed()).hash(0, 0, 0, channel);
            i32::from(low) + (hash % u64::from(high - low + 1)) as i32
        };
        let height = size(species.trunk, WorldSeed::TRUNK);
        let radius = size(species.crown_radius, WorldSeed::CROWN);
        let top = self.pos + IVec3::Y * (height - 1);
        let trunk =
            (0..height).map(move |i| (self.pos + IVec3::Y * i, species.log));
        let crown = (-radius..=radius).flat_map(move |dy| {
            // A sphere uses circular cross sections; a cone narrows every two layers.
            let limit = match species.crown {
                CrownShape::Round => radius * radius - dy * dy,
                CrownShape::Cone => ((radius - dy + 1) / 2).pow(2),
            };
            (-radius..=radius).flat_map(move |dz| {
                (-radius..=radius).filter_map(move |dx| {
                    let log =
                        dx == 0 && dz == 0 && (1 - height..=0).contains(&dy);
                    (!log && dx * dx + dz * dz <= limit)
                        .then(|| (top + IVec3::new(dx, dy, dz), species.leaves))
                })
            })
        });
        trunk.chain(crown)
    }
}
