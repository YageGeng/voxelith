//! Survey the herds around the spawns of many worlds.

use glam::{IVec2, Vec3Swizzles};
use voxelith_core::{BlockPos, WorldBorder};
use voxelith_worldgen::Generator;

use super::Terrain;

/// Whoever leaves the spawn finds something to hunt within a day, and hears the wolves.
#[test]
#[ignore = "takes a minute or two"]
fn herds_live_near_most_spawns() {
    // Sixteen columns are 512 blocks, which take two minutes on foot.
    const REACH: i32 = 16;
    let Terrain { config, .. } = Terrain::load();
    let animals = &Terrain::pack().animals;
    let worlds = Terrain::survey(100, |seed| {
        let world = Generator::new(
            seed.into(),
            WorldBorder::DEFAULT_RADIUS,
            config.clone(),
        );
        let spawn = world.spawn_point().floor().as_ivec3();
        let center = BlockPos(spawn).column();
        let around = (-REACH..=REACH)
            .flat_map(|z| (-REACH..=REACH).map(move |x| IVec2::new(x, z)));
        let dens: Vec<_> = around
            .flat_map(|step| world.dens(animals, center + step))
            .map(|den| {
                let way = (den.ground.0 - spawn).xz().as_vec2();
                (den.species, den.size, way.length())
            })
            .collect();
        dens
    });
    for (species, def) in animals.iter() {
        let own = worlds.iter().map(|dens| {
            let own = dens.iter().filter(|(it, ..)| *it == species);
            let nearest = own.clone().map(|it| it.2).reduce(f32::min);
            let heads: u32 = own.clone().map(|it| u32::from(it.1)).sum();
            (own.count(), heads, nearest)
        });
        let (mut herds, mut nearest) = (Vec::new(), Vec::new());
        let mut heads = 0;
        for (count, animals, near) in own {
            herds.push(count);
            heads += animals;
            // A world without a herd has no distance to one.
            nearest.extend(near);
        }
        herds.sort_unstable();
        nearest.sort_unstable_by(f32::total_cmp);
        // Of those worlds that have any of them.
        let away = [10, 50, 90].map(|percent| {
            let at = nearest.get(nearest.len() * percent / 100);
            at.map_or("none".to_owned(), |away| format!("{away:.0}"))
        });
        eprintln!(
            "{}: herds {}/{}/{}, {heads} heads, nearest {} in {} worlds, \
             missing in {}",
            def.code,
            herds[10],
            herds[50],
            herds[90],
            away.join("/"),
            nearest.len(),
            worlds.len() - nearest.len(),
        );
    }
    // Meat and wolves belong to the first days of every ordinary world.
    let game = worlds.iter().filter(|dens| {
        dens.iter().any(|(it, ..)| {
            animals.def(*it).is_some_and(|def| def.predator.is_none())
        })
    });
    let game = game.count();
    eprintln!("{game} of {} worlds have game", worlds.len());
    assert!(game >= 98, "{game} worlds");
}
