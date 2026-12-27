//! Tell where the herds of a world have their homes, from the seed alone.
use glam::{IVec2, IVec3, Vec3Swizzles};
use voxelith_core::{
    AnimalBook, AnimalDef, AnimalId, BlockPos, CHUNK_SIZE, Climate, SEA_LEVEL,
};

use crate::{Generator, column::Surface, seed::WorldSeed};

/// The home of one herd, before anybody has been there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Den {
    pub species: AnimalId,
    /// The highest block of the ground.
    pub ground: BlockPos,
    pub size: u8,
}

impl Den {
    /// How many places in its column a herd looks at.
    const TRIES: u32 = 12;
    /// Nobody meets hunters right where the world begins.
    const PEACE: i32 = 96;

    /// Tell whether animals of this kind live on such a surface.
    fn suits(def: &AnimalDef, surface: &Surface) -> bool {
        let [low, high] = def.forest;
        surface.y >= SEA_LEVEL
            && surface.pool_depth == 0
            && !surface.seaside
            && (low..=high).contains(&surface.forest)
            && def.habitat.judge(surface.temperature, surface.rainfall)
                == Climate::Suitable
    }
}

impl Generator {
    /// List the herds whose home is in this column. The order of a journey never matters.
    pub fn dens<'a>(
        &'a self,
        animals: &'a AnimalBook,
        column: IVec2,
    ) -> impl Iterator<Item = Den> + 'a {
        let range = self.rules().border.chunk_range();
        let inside = range.contains(&column.x) && range.contains(&column.y);
        animals
            .iter()
            .filter(move |_| inside)
            .filter_map(move |(species, def)| self.den(species, def, column))
    }

    /// Settle at most one herd of a species in each square of its spacing.
    fn den(
        &self,
        species: AnimalId,
        def: &AnimalDef,
        column: IVec2,
    ) -> Option<Den> {
        let spacing = i32::from(def.spacing);
        let square = column.div_euclid(IVec2::splat(spacing));
        // The code keeps every herd in its place when a pack gets another species.
        let code = def.code.bytes().fold(0_i32, |sum, byte| {
            sum.wrapping_mul(31).wrapping_add(byte.into())
        });
        let draw = self.rules().seed.at(square, code);
        let pick = |channel| {
            let hash = draw.hash(WorldSeed::DEN + channel);
            (hash % u64::from(def.spacing)) as i32
        };
        if square * spacing + IVec2::new(pick(0), pick(1)) != column
            || draw.unit(WorldSeed::DEN + 2) >= f64::from(def.chance)
        {
            return None;
        }
        let terrain = self.terrain(column);
        let surfaces = terrain.surfaces();
        let (index, surface) = (0..Den::TRIES).find_map(|n| {
            let hash = draw.hash(WorldSeed::DEN + 4 + n);
            let index = (hash % surfaces.len() as u64) as usize;
            let surface = surfaces.get(index)?;
            Den::suits(def, surface).then_some((index, surface))
        })?;
        let (x, _, z) = voxelith_core::LocalIndex::from_column(index, 0).xyz();
        let origin = column * CHUNK_SIZE;
        let ground = IVec3::new(
            origin.x + i32::from(x),
            surface.y,
            origin.y + i32::from(z),
        );
        if def.bite.is_some() {
            let spawn = self.spawn_point().floor().as_ivec3();
            // Far from the spawn the square of a distance needs more than 32 bits.
            let away = (ground - spawn).xz().as_i64vec2().length_squared();
            if away < i64::from(Den::PEACE).pow(2) {
                return None;
            }
        }
        let [least, most] = [*def.herd.start(), *def.herd.end()];
        let more = draw.hash(WorldSeed::DEN + 3) % u64::from(most - least + 1);
        Some(Den {
            species,
            ground: BlockPos(ground),
            size: least + more as u8,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeMap, path::Path};

    use voxelith_core::{BlockRegistry, Content};

    use super::*;
    use crate::tests::Bundled;

    /// Every species finds homes in reach of a spawn, only where its climate allows, and
    /// hunters keep away from the place where the world begins.
    #[test]
    fn herds_live_where_their_species_belongs() {
        let pack = Bundled::load();
        let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
        let animals = Content::load(root).unwrap().animals;
        let mut found = BTreeMap::new();
        for seed in 0..6 {
            let world = pack.world(seed);
            let spawn = world.spawn_point().floor().as_ivec3();
            let center = BlockPos(spawn).chunk().0.xz();
            for z in -12..=12 {
                for x in -12..=12 {
                    let column = center + IVec2::new(x, z);
                    let dens: Vec<_> = world.dens(&animals, column).collect();
                    let again: Vec<_> = world.dens(&animals, column).collect();
                    assert_eq!(dens, again);
                    for den in dens {
                        let def = animals.def(den.species).unwrap();
                        let ground = den.ground;
                        assert_eq!(ground.chunk().0.xz(), column);
                        assert!(def.herd.contains(&den.size));
                        let y = world.surface_height(ground.0.x, ground.0.z);
                        assert_eq!(y, ground.0.y);
                        assert!(y >= SEA_LEVEL);
                        let away = (ground.0 - spawn).xz().as_vec2().length();
                        assert!(def.bite.is_none() || away >= 96.);
                        *found.entry(def.code.clone()).or_insert(0) += 1;
                    }
                }
            }
        }
        assert_eq!(found.len(), animals.iter().count(), "{found:?}");
    }

    /// The distance to the spawn is no problem anywhere up to the border.
    #[test]
    fn herds_live_far_away_too() {
        let world = Bundled::load().world(0);
        let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
        let animals = Content::load(root).unwrap().animals;
        let dens = (0..32).flat_map(|z| (1900..1910).map(move |x| (x, z)));
        let dens = dens.flat_map(|(x, z)| {
            world.dens(&animals, IVec2::new(x, z)).collect::<Vec<_>>()
        });
        let hunter = |den: &Den| animals.def(den.species).unwrap().bite;
        assert!(dens.filter_map(|den| hunter(&den)).count() > 0);
    }
}
