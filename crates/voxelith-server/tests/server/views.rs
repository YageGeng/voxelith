//! What a client hears of, and what is too far away for it.
use bevy::{math::DVec3, prelude::*};
use voxelith_core::{BlockPos, CHUNK_SIZE};
use voxelith_protocol::{AnimalPose, DroppedItem, FirePit, PlayerName};
use voxelith_server::DropSpawn;

use super::harness::Harness;

impl Harness {
    /// Tell which players a client knows, and how many items and fires.
    fn known(&mut self, client: usize) -> (Vec<(Entity, String)>, [usize; 2]) {
        let world = self.clients.get_mut(client).expect("client").world_mut();
        let mut players: Vec<_> = world
            .query::<(Entity, &PlayerName)>()
            .iter(world)
            .map(|(id, name)| (id, name.0.clone()))
            .collect();
        players.sort_unstable_by(|a, b| a.1.cmp(&b.1));
        let items = world.query::<&DroppedItem>().iter(world).count();
        let fires = world.query::<&FirePit>().iter(world).count();
        (players, [items, fires])
    }
}

/// Things, fires and other players belong only to those around them. Nobody ever loses the
/// own body, however far a single step goes.
#[test]
fn far_things_are_not_sent() {
    let mut h = Harness::yard(2);
    let home = h.spawn;
    let pit = BlockPos(BlockPos::from(home).0 + IVec3::X * 3);
    h.put_up(pit, "base:fire-pit");
    let stack = h.stack("base:stone", 1);
    let drop = DropSpawn::builder()
        .pos(home + DVec3::new(-4., 0.5, 0.))
        .stack(stack)
        .velocity(Vec3::ZERO)
        .build();
    h.server.world_mut().write_message(drop);
    h.pump(3);
    let names = |known: &[(Entity, String)]| {
        known.iter().map(|it| it.1.clone()).collect::<Vec<_>>()
    };
    let (all, things) = h.known(1);
    assert_eq!(names(&all), ["Player0", "Player1"]);
    assert_eq!(things, [1, 1]);
    let own = all[1].0;

    let columns = f64::from(AnimalPose::COLUMNS);
    let side = f64::from(CHUNK_SIZE);
    // The last column that still counts, and the first one that does not.
    for (away, near) in [(columns, true), (columns + 1., false)] {
        h.pose(1).position = home + DVec3::X * side * away;
        h.pump(3);
        let (known, things) = h.known(1);
        assert_eq!(names(&known).contains(&"Player0".into()), near);
        assert_eq!(things, [usize::from(near); 2], "{away} columns");
        assert!(known.contains(&(own, "Player1".into())), "lost the body");
        // The one who stayed sees the things as before, and the other one by the same rule.
        let (known, things) = h.known(0);
        assert_eq!(known.len(), 1 + usize::from(near));
        assert_eq!(things, [1, 1]);
    }

    h.pose(1).position = home;
    h.pump(3);
    let (known, things) = h.known(1);
    assert_eq!(names(&known), ["Player0", "Player1"]);
    assert_eq!(things, [1, 1]);
    assert_eq!(known[1].0, own);
    assert_eq!(names(&h.known(0).0), ["Player0", "Player1"]);
}
