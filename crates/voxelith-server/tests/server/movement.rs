use std::fs;

use bevy::math::{DVec3, IVec3};
use voxelith_core::{BlockPos, Vitals};
use voxelith_protocol::{Correction, PlayerMove, PlayerPose, Posture, Welcome};
use voxelith_server::ChunkMap;

use super::harness::{Harness, TestWorld};

impl TestWorld {
    /// Add two solid partial shapes without requiring bundled slabs or snow.
    fn with_steps() -> Self {
        // Step shapes and plant drop tests need independent copies of the base pack.
        let save = Self::with_private_content();
        let root = &save.0.content_root;
        for (code, height) in [("test-slab", 8), ("test-snow-3", 6)] {
            let block = serde_json::json!({
                "code": code, "solid": true, "textures": {"all": "block/granite"},
                "shape": {"boxes": [[0, 0, 0, 16, height, 16]]}
            });
            fs::write(
                root.join(format!("base/blocks/{code}.json")),
                block.to_string(),
            )
            .expect("fixture block");
        }
        save
    }
}

/// Walk from level ground onto each partial surface over the local transport.
#[test]
fn server_accepts_step_up_moves() {
    let mut h = Harness::enter(TestWorld::with_steps(), 1);
    h.bare_ground();

    for (code, axis, rise) in [
        ("base:test-slab", IVec3::X, 0.5),
        ("base:test-snow-3", IVec3::Z, 0.375),
    ] {
        let cell = h.spawn.floor().as_ivec3() + axis;
        h.stamp(BlockPos(cell - IVec3::Y), h.id("base:granite"));
        h.stamp(BlockPos(cell), h.id(code));
        // The leading edge crosses first, while the centre is still over ground.
        for distance in [0.25, 0.5, 0.75, 1., 0.75, 0.5, 0.25, 0.] {
            let y = if distance > 0. { rise } else { 0. };
            let feet = h.spawn + axis.as_dvec3() * distance + DVec3::Y * y;
            h.move_to(feet);
            assert!(h.received::<Correction>(0).is_empty(), "{code} at {feet}");
            let world = h.server.world_mut();
            let pose =
                world.query::<&PlayerPose>().single(world).expect("player");
            assert_eq!(pose.position, feet);
        }
    }
}

/// Neither excessive speed nor ground penetration can displace the last valid pose.
#[test]
fn teleport_move_corrected() {
    let mut h = Harness::playing(1);
    h.bare_ground();
    // Keep the accepted sample over known ground, even on a slope.
    let good = h.spawn + DVec3::Y;
    for position in [
        good,
        good + DVec3::X * 50.,
        good + DVec3::Y * 3.,
        good - 2. * DVec3::Y,
    ] {
        h.send(
            0,
            PlayerMove(
                PlayerPose::builder()
                    .position(position)
                    .yaw(0.)
                    .pitch(0.)
                    .build(),
            ),
        );
        h.pump(1);
    }
    h.pump(1);
    assert_eq!(
        h.received::<Correction>(0),
        [Correction { position: good }; 3]
    );
    // A longer pause permits a larger step; rejected moves reset the clock too.
    h.pump(2);
    let next = good + DVec3::Y * 4.;
    h.move_to(next);
    assert_eq!(h.received::<Correction>(0).len(), 3);
    // The client ticks faster than the server. Both packets get at least 50 ms.
    for offset in [2., 4.] {
        h.send(
            0,
            PlayerMove(
                PlayerPose::builder()
                    .position(next + DVec3::Z * offset)
                    .yaw(0.)
                    .pitch(0.)
                    .build(),
            ),
        );
    }
    h.pump(2);
    assert_eq!(h.received::<Correction>(0).len(), 3);
    let world = h.server.world_mut();
    assert_eq!(
        world
            .query::<&PlayerPose>()
            .single(world)
            .expect("player")
            .position,
        next + DVec3::Z * 4.
    );
}

/// Descend thirty blocks in one tick after climbing through open air.
#[test]
fn fall_not_corrected() {
    let mut h = Harness::playing(1);
    h.bare_ground();
    for step in (1..=16).chain([1]) {
        let position = h.spawn + DVec3::Y * f64::from(2 * step);
        h.send(
            0,
            PlayerMove(
                PlayerPose::builder()
                    .position(position)
                    .yaw(0.25)
                    .pitch(-0.5)
                    .build(),
            ),
        );
        // Nobody climbs faster than people fly.
        h.pump(4);
    }
    assert!(h.received::<Correction>(0).is_empty());
    let world = h.server.world_mut();
    assert_eq!(
        *world.query::<&PlayerPose>().single(world).expect("player"),
        PlayerPose::builder()
            .position(h.spawn + DVec3::Y * 2.)
            .yaw(0.25)
            .pitch(-0.5)
            .build()
    );
}

/// Unloaded ground may have been excavated, so it cannot reject a move.
#[test]
fn absent_chunk_not_solid_for_movement() {
    let mut h = Harness::playing(1);
    h.bare_ground();
    let target = h.spawn - DVec3::Y;
    h.send(
        0,
        PlayerMove(
            PlayerPose::builder()
                .position(target)
                .yaw(0.)
                .pitch(0.)
                .build(),
        ),
    );
    h.pump(1);
    // Remove the ground just before validation, before streaming can refill it.
    h.server
        .world_mut()
        .resource_mut::<ChunkMap>()
        .0
        .remove(&BlockPos::from(target).chunk())
        .expect("loaded ground");
    h.pump(1);
    assert!(h.received::<Correction>(0).is_empty());
    let world = h.server.world_mut();
    assert_eq!(
        world
            .query::<&PlayerPose>()
            .single(world)
            .expect("player")
            .position,
        target
    );
}

/// Reject a short step whose centre stays inside while the body crosses the wall.
#[test]
fn border_move_rejected() {
    let mut h = Harness::bounded(2);
    h.bare_ground();
    let mut position = h.spawn + DVec3::Y;
    position.x =
        f64::from(h.received::<Welcome>(0)[0].border) - PlayerPose::HALF_WIDTH;
    h.move_to(position);
    assert!(h.received::<Correction>(0).is_empty());
    h.move_to(position + DVec3::X * 0.1);
    assert_eq!(h.received::<Correction>(0), [Correction { position }]);
}

impl Harness {
    /// Send one move of the only player with this posture.
    fn send_pose(&mut self, position: DVec3, posture: Posture) {
        let pose = PlayerPose::builder()
            .position(position)
            .yaw(0.)
            .pitch(0.)
            .posture(posture);
        self.send(0, PlayerMove(pose.build()));
    }

    /// Count how often the server has put the only player back.
    fn refusals(&self) -> usize {
        self.received::<Correction>(0).len()
    }

    /// Go this way in the steps of a client, three to a tick or all of them at once, and
    /// return where that ends.
    fn go(
        &mut self,
        from: DVec3,
        way: DVec3,
        posture: impl Fn(DVec3) -> Posture,
        (steps, batch): (u32, usize),
    ) -> DVec3 {
        for step in 1..=steps {
            let at = from + way * f64::from(step) / PlayerPose::MOVEMENT_HZ;
            self.send_pose(at, posture(at));
            if (step as usize).is_multiple_of(batch) {
                self.pump(1);
            }
        }
        self.pump(2);
        from + way * f64::from(steps) / PlayerPose::MOVEMENT_HZ
    }

    /// Fill a box of cells around the spawn with one block, in the coordinates of its cell.
    fn fill(&mut self, low: [i32; 3], high: [i32; 3], code: &str) {
        let (block, feet) = (self.id(code), self.spawn.floor().as_ivec3());
        for x in low[0]..=high[0] {
            for y in low[1]..=high[1] {
                for z in low[2]..=high[2] {
                    let at = BlockPos(feet + IVec3::new(x, y, z));
                    self.stamp(at, block);
                }
            }
        }
    }
}

/// Only water makes a body flat, and only a gap too low to stand in keeps it so on land.
#[test]
fn nobody_lies_down_on_dry_land() {
    use Posture::{Standing, Swimming};
    // The floor of a gap of one block, which begins one block east of the spawn. There is
    // water in its first two cells or nowhere.
    for wet in [false, true] {
        let mut h = Harness::shaft();
        h.fill([-2, -1, -2], [8, -1, 2], "base:granite");
        h.fill([1, 0, -2], [5, 3, 2], "base:granite");
        h.fill([1, 0, 0], [5, 0, 0], "core:air");
        if wet {
            h.fill([0, 0, 0], [2, 0, 0], "base:water-fresh");
        }
        let home = h.spawn;
        h.move_player(home);
        h.send_pose(home, Swimming);
        h.pump(2);
        // A forged posture does no harm, and is not even refused.
        assert_eq!(h.refusals(), 0);
        let posture = if wet { Swimming } else { Standing };
        assert_eq!(h.pose(0).posture, posture);
        // Crawl through all of the gap, and lie on the ground behind it.
        let crawl = DVec3::X * PlayerPose::SNEAK_SPEED;
        // Six and a half blocks.
        let steps = 301;
        let end = h.go(home, crawl, |_| Swimming, (steps, 3));
        assert_eq!(h.refusals() == 0, wet);
        assert_eq!(h.pose(0).posture, Standing);
        let passed = h.pose(0).position.distance(end) < 1e-9;
        assert_eq!(passed, wet, "{}", h.pose(0).position);
        if !wet {
            continue;
        }
        // Nobody stands up in there, and whoever comes back into the world stands at first and
        // can go on. Water is no part of the dry half.
        let inside = home + DVec3::X * 4.;
        *h.pose(0) = PlayerPose {
            position: inside,
            posture: Swimming,
            ..*h.pose(0)
        };
        h.send_pose(inside, Standing);
        h.pump(2);
        assert_eq!((h.refusals(), h.pose(0).posture), (1, Swimming));
        h.pose(0).posture = Standing;
        h.send_pose(inside + DVec3::X * 0.02, Swimming);
        h.pump(2);
        assert_eq!((h.refusals(), h.pose(0).posture), (1, Swimming));
    }
}

/// Honest swimmers and waders are never put back, and forged ones are within twenty
/// seconds.
#[test]
fn water_limits_the_speed() {
    use Posture::{Standing, Swimming};
    let (wade, swim) = (PlayerPose::WADE_SPEED, PlayerPose::SWIM_SPEED);
    for (posture, speed, honest) in [
        (Standing, wade, true),
        (Swimming, swim, true),
        (Standing, swim, false),
        (Swimming, PlayerPose::SPRINT_SPEED, false),
        // An upright run on the bottom of the pool.
        (Standing, PlayerPose::SPRINT_SPEED, false),
    ] {
        let mut h = Harness::shaft();
        h.fill([-1, 0, -1], [15, 2, 1], "base:water-fresh");
        h.move_player(h.spawn);
        // Up and down the pool.
        let mut at = h.spawn;
        for way in [1., -1.].repeat(5) {
            at = h.go(at, DVec3::X * speed * way, |_| posture, (120, 3));
        }
        assert_eq!(h.refusals() == 0, honest, "{posture:?} at {speed}");
    }
}

/// A connection that stalls for a second hands over a whole run at once, also if that leads
/// into the water or out of it.
#[test]
fn a_stall_at_the_shore_refuses_nobody() {
    use Posture::{Standing, Swimming};
    for swims in [true, false] {
        for east in [true, false] {
            for shore in 0..=8 {
                let mut h = Harness::shaft();
                h.fill([-9, -2, -1], [-1, -2, 1], "base:granite");
                h.fill([-9, -1, -1], [9, -1, 1], "base:granite");
                h.fill([0, 0, -1], [9, 1, 1], "base:water-fresh");
                let land = h.spawn.floor().x - PlayerPose::HALF_WIDTH;
                let (posture, slow) = if swims {
                    (Swimming, PlayerPose::SWIM_SPEED)
                } else {
                    (Standing, PlayerPose::WADE_SPEED)
                };
                // Cross the shore in another moment of that second each time.
                let part = f64::from(shore) / 8.;
                let first = if east { PlayerPose::SPRINT_SPEED } else { slow };
                let way = if east { 1. } else { -1. };
                let mut x = land - way * first * part;
                h.move_player(h.spawn.with_x(x));
                h.pump(30);
                for _ in 0..60 {
                    let speed = if x > land {
                        slow
                    } else {
                        PlayerPose::SPRINT_SPEED
                    };
                    x += way * speed / PlayerPose::MOVEMENT_HZ;
                    let posture = if x > land { posture } else { Standing };
                    h.send_pose(h.spawn.with_x(x), posture);
                }
                h.pump(2);
                assert_eq!(h.refusals(), 0, "{swims} {east} {shore}");
                assert!((h.pose(0).position.x - x).abs() < 1e-9);
            }
        }
    }
}

/// A swim costs as much as a sprint, in any direction, and everything slower in water or in
/// a low gap costs as much as a walk.
#[test]
fn swimming_is_as_hard_as_a_sprint() {
    use Posture::{Standing, Swimming};
    let (wade, swim) = (PlayerPose::WADE_SPEED, PlayerPose::SWIM_SPEED);
    for (way, posture, rate) in [
        (DVec3::X * swim, Swimming, 0.75),
        (DVec3::NEG_Y * swim, Swimming, 0.75),
        (DVec3::X * wade, Standing, 0.5),
        (DVec3::X * wade, Swimming, 0.5),
        (DVec3::NEG_Y * 2., Standing, 0.5),
        (DVec3::ZERO, Swimming, 0.5),
    ] {
        let mut h = Harness::shaft();
        h.fill([-1, -8, -1], [9, 8, 1], "base:water-fresh");
        h.move_player(h.spawn);
        h.pump(2);
        h.survival().vitals = Vitals::fresh();
        // Two seconds, and the two ticks after them.
        h.go(h.spawn, way, |_| posture, (120, 3));
        assert_eq!(h.refusals(), 0);
        let lost = Vitals::MAX_SATIETY - h.survival().vitals.satiety;
        let expected = 2. * rate + 0.05;
        assert!((lost - expected).abs() < 0.051, "{way} {posture:?} {lost}");
    }
}

/// Moves that come in bursts, or unevenly, cost as much as those that come one by one, and
/// nobody pays for a walk between two sprints.
#[test]
fn every_step_costs_what_it_is() {
    // The speeds of a stretch with its ticks, and how many moves come before each tick.
    let swim: &[(f64, usize)] = &[(PlayerPose::SPRINT_SPEED, 300)];
    let mixed = &[(PlayerPose::WALK_SPEED, 8), (PlayerPose::SPRINT_SPEED, 12)];
    for (way, beat) in [
        (swim, &[3][..]),
        (swim, &[2, 4]),
        (swim, &[4, 2]),
        (swim, &[0, 1, 8]),
        (swim, &[2, 2, 3, 5]),
        (swim, &[0, 5, 0, 5, 2, 6]),
        (swim, &[0, 0, 0, 0, 0, 0, 0, 0, 0, 30]),
        // The first ticks get too few moves, and a late one all that are missing.
        (
            swim,
            &[
                2, 2, 2, 2, 2, 2, 2, 2, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 11,
            ],
        ),
        (mixed, &[3]),
        (mixed, &[2, 4]),
        (mixed, &[1, 5]),
    ] {
        let mut h = Harness::shaft();
        h.move_player(h.spawn);
        // Every client tells its place at first.
        h.send_pose(h.spawn, Posture::Standing);
        h.pump(2);
        h.survival().vitals = Vitals::fresh();
        let speeds = way
            .iter()
            .flat_map(|&(speed, ticks)| std::iter::repeat_n(speed, ticks * 3));
        let mut speeds = speeds.cycle();
        let (mut at, mut sprinted) = (h.spawn, 0);
        // To and fro within the loaded land.
        let mut step = 0;
        for moves in beat.iter().cycle().take(beat.len() * (240 / beat.len())) {
            for _ in 0..*moves {
                let speed = speeds.next().unwrap();
                sprinted += u32::from(speed > PlayerPose::WALK_SPEED);
                let ahead = if step / 120 % 2 == 0 { 1. } else { -1. };
                at.x += ahead * speed / PlayerPose::MOVEMENT_HZ;
                step += 1;
                h.send_pose(at, Posture::Standing);
            }
            h.pump(1);
        }
        let ticks = beat.len() * (240 / beat.len()) + 22;
        // What has come in at once is charged in the ticks after it.
        h.pump(22);
        assert_eq!(h.refusals(), 0, "{beat:?}");
        let lost = Vitals::MAX_SATIETY - h.survival().vitals.satiety;
        let expected = ticks as f32 * 0.05 * 0.5 + sprinted as f32 / 60. * 0.25;
        assert!(
            (lost - expected).abs() < 0.02,
            "{beat:?}: {lost} {expected}"
        );
    }
}

/// The same way costs the same, however a client cuts it into moves or how many of them are
/// lost, and whether it leads up or down as well.
#[test]
fn no_cut_of_the_way_saves_anything() {
    use Posture::{Flying, Standing, Swimming};
    let [walk, run, swim, fly] = [
        PlayerPose::WALK_SPEED,
        PlayerPose::SPRINT_SPEED,
        PlayerPose::SWIM_SPEED,
        PlayerPose::FLY_SPEED,
    ]
    .map(|speed| DVec3::X * speed);
    let slope = |speed: f64, up: f64| DVec3::new(1., up, 0.) * speed;
    // The speed, the parts of an even step for each move of a tick, and the share of a sprint.
    for (posture, way, cuts, share) in [
        (Standing, run, &[1., 1., 1.][..], 1.),
        (Standing, run, &[1.5, 1.5], 1.),
        (Standing, run, &[1.1, 1.1, 0.8], 1.),
        (Standing, run, &[3.], 1.),
        // Too many moves can only be a burst at first.
        (Standing, run, &[0.5, 0.5, 0.5, 0.5, 0.5, 0.5], 5. / 6.),
        (Standing, walk, &[1., 1., 1.], 0.),
        (Standing, walk, &[3.], 0.),
        (Swimming, swim, &[1., 1., 1.], 1.),
        (Swimming, swim + DVec3::Y * 3., &[1., 1., 1.], 1.),
        (Swimming, swim - DVec3::Y * 3., &[1., 1., 1.], 1.),
        (Flying, fly, &[1., 1., 1.], 1.),
        (Flying, slope(fly.x * 0.5_f64.sqrt(), 1.), &[1., 1., 1.], 1.),
    ] {
        let mut h = Harness::shaft();
        if posture == Swimming {
            h.fill([-1, -9, -1], [14, 9, 1], "base:water-fresh");
        }
        h.move_player(h.spawn);
        // Every client tells its place at first.
        h.send_pose(h.spawn, Posture::Standing);
        h.pump(2);
        h.survival().vitals = Vitals::fresh();
        let mut at = h.spawn;
        // Six seconds to and fro.
        for tick in 0..120 {
            let ahead = if tick / 5 % 2 == 0 { 1. } else { -1. };
            for cut in cuts {
                at += way * (ahead * cut / PlayerPose::MOVEMENT_HZ);
                h.send_pose(at, posture);
            }
            h.pump(1);
        }
        h.pump(22);
        assert_eq!(h.refusals(), 0, "{posture:?} {way} {cuts:?}");
        let lost = Vitals::MAX_SATIETY - h.survival().vitals.satiety;
        let expected = 142. * 0.05 * 0.5 + 6. * 0.25 * share;
        assert!(
            (lost - expected).abs() < 0.05,
            "{posture:?} {way} {cuts:?} {lost}"
        );
    }
}

/// Slow moves take nothing back, and long pauses between the moves hide nothing.
#[test]
fn slow_and_rare_moves_change_no_price() {
    let [walk, run, sneak, wade, swim] = [
        PlayerPose::WALK_SPEED,
        PlayerPose::SPRINT_SPEED,
        PlayerPose::SNEAK_SPEED,
        PlayerPose::WADE_SPEED,
        PlayerPose::SWIM_SPEED,
    ]
    .map(|speed| DVec3::X * speed / PlayerPose::MOVEMENT_HZ);
    let up = DVec3::Y * 3. / PlayerPose::MOVEMENT_HZ;
    let steps = |way: DVec3, count: usize| vec![way; count];
    let (dry, wet) = (Posture::Standing, Posture::Swimming);
    // The moves before every so many ticks, their posture, and the steps of a sprint in them.
    for (moves, ticks, sprint) in [
        (
            vec![(dry, steps(run, 15)), (dry, steps(sneak, 15))],
            10,
            15.,
        ),
        // Turns on the spot in front of one long move.
        (
            vec![(dry, steps(DVec3::ZERO, 8)), (dry, vec![run * 9.])],
            3,
            9.,
        ),
        (vec![(dry, vec![run * 15.])], 5, 15.),
        (vec![(dry, vec![run * 30.])], 10, 30.),
        (vec![(dry, vec![run * 60.])], 20, 60.),
        (vec![(dry, vec![walk * 30.])], 10, 0.),
        (vec![(dry, vec![walk * 60.])], 20, 0.),
        (
            vec![(wet, steps(swim - up, 12)), (dry, steps(wade + up, 12))],
            8,
            12.,
        ),
    ] {
        let mut h = Harness::shaft();
        if moves.iter().any(|(posture, _)| *posture == wet) {
            h.fill([-1, -9, -1], [14, 9, 1], "base:water-fresh");
        }
        h.move_player(h.spawn);
        // Every client tells its place at first.
        h.send_pose(h.spawn, Posture::Standing);
        h.pump(2);
        h.survival().vitals = Vitals::fresh();
        let mut at = h.spawn;
        let rounds = 240 / ticks;
        for round in 0..rounds {
            h.survival().vitals.air = Vitals::MAX_AIR;
            // The moves come at the end of their time.
            h.pump(ticks);
            let ahead = if round % 2 == 0 { 1. } else { -1. };
            for (posture, ways) in &moves {
                for way in ways {
                    at += *way * DVec3::new(ahead, 1., 1.);
                    h.send_pose(at, *posture);
                }
            }
        }
        h.pump(24);
        assert_eq!(h.refusals(), 0, "{moves:?}");
        let lost = Vitals::MAX_SATIETY - h.survival().vitals.satiety;
        let passed = (rounds * ticks + 24) as f64 * 0.05;
        let sprinted = sprint * rounds as f64 / PlayerPose::MOVEMENT_HZ;
        let expected = passed * 0.5 + sprinted * 0.25;
        let gap = f64::from(lost) - expected;
        // A pause at the beginning counts once, and nothing adds up over the time.
        assert!(gap.abs() < 0.1, "{moves:?}: {lost} {expected}");
    }
}

/// Moves that get lost on the way cost a walker nothing.
#[test]
fn lost_moves_are_no_sprint() {
    let mut h = Harness::shaft();
    h.move_player(h.spawn);
    h.pump(2);
    h.survival().vitals = Vitals::fresh();
    let mut at = h.spawn;
    for step in 1..=720_u32 {
        let ahead = if step / 120 % 2 == 0 { 1. } else { -1. };
        at.x += ahead * PlayerPose::WALK_SPEED / PlayerPose::MOVEMENT_HZ;
        // Four in a row are missing in every second.
        if step % 60 >= 4 {
            h.send_pose(at, Posture::Standing);
        }
        if step % 3 == 0 {
            h.pump(1);
        }
    }
    h.pump(22);
    assert_eq!(h.refusals(), 0);
    let lost = Vitals::MAX_SATIETY - h.survival().vitals.satiety;
    let expected = (240. + 22.) * 0.05 * 0.5;
    assert!((lost - expected).abs() < 0.05, "{lost}");
}

/// Nobody sneaks through water, whatever a forged client says, but everybody may fly there.
#[test]
fn water_shows_the_true_posture() {
    use Posture::{Flying, Sneaking, Standing};
    let mut h = Harness::shaft();
    h.fill([-1, -3, -1], [14, 3, 1], "base:water-fresh");
    h.move_player(h.spawn);
    h.pump(2);
    let wade = DVec3::X * PlayerPose::WADE_SPEED;
    let from = h.go(h.spawn, wade, |_| Sneaking, (60, 3));
    assert_eq!(h.pose(0).posture, Standing);
    let fly = DVec3::X * PlayerPose::FLY_SPEED;
    let mut from = from;
    for way in [fly, -fly].repeat(3) {
        from = h.go(from, way, |_| Flying, (60, 3));
    }
    assert_eq!(h.pose(0).posture, Flying);
    assert_eq!(h.refusals(), 0);
}

/// The eye of a swimmer at the surface breathes, and one that dives does not.
#[test]
fn swimmers_breathe_at_the_surface() {
    let mut h = Harness::shaft();
    h.fill([-1, -4, -1], [1, 0, 1], "base:water-fresh");
    let surface = h.spawn.floor().y + 0.875;
    let line = h.spawn.with_y(surface + 0.15 - 0.4);
    for (depth, diving) in [(0., false), (0.3, true), (2., true)] {
        h.survival().vitals = Vitals::fresh();
        h.move_player(line);
        h.send_pose(line - DVec3::Y * depth, Posture::Swimming);
        h.pump(40);
        assert_eq!(h.refusals(), 0);
        let air = h.survival().vitals.air;
        assert_eq!(air < Vitals::MAX_AIR - 1.5, diving, "{depth}: {air}");
        assert_eq!(air < Vitals::MAX_AIR, diving, "{depth}: {air}");
    }
}
