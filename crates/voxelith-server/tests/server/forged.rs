//! Requests that no honest client sends, and honest ones that compete within one tick.
use bevy::{math::DVec3, prelude::*, state::app::StatesPlugin};
use bevy_replicon::prelude::*;
use voxelith_core::{
    BlockId, BlockPos, CHUNK_SIZE, DamageCause, Facing, GameMode, HammerBlow,
    HammerMode,
    HeldSlot::{self, Hotbar, Offhand},
    InventoryAction, SignText,
};
use voxelith_protocol::*;

use super::harness::Harness;

impl Harness {
    /// Send every request that names a cell, with whatever the first slot holds.
    fn poke(&mut self, pos: BlockPos) {
        for slot in [
            Hotbar(0),
            Hotbar(9),
            Hotbar(u8::MAX),
            Offhand,
            HeldSlot::Basket,
        ] {
            self.place(0, pos, slot);
            self.interact(0, pos, slot);
            let target = Some(pos);
            self.send(
                0,
                HoldUse::Start(Hold {
                    slot,
                    target,
                    press: 1,
                }),
            );
            self.pump(1);
        }
        self.send(0, MiningTarget::from(Some(pos)));
        let text = SignText::try_from("forged".to_owned()).expect("short text");
        self.send(0, WriteSign { pos, text });
        for action in [
            CraftAction::Shape(u8::MAX, u8::MAX),
            CraftAction::Choose(voxelith_core::ItemId(u16::MAX)),
            CraftAction::Strike(HammerBlow {
                at: (u8::MAX, u8::MAX),
                mode: HammerMode::Push,
                way: Facing::West,
            }),
        ] {
            self.send(0, Craft { pos, action });
        }
        let action = InventoryAction::OpenChest(pos);
        let (seq, chest) = (1, Some(pos));
        self.send(0, InventoryRequest { seq, action, chest });
        self.pump(2);
    }

    /// Check that the first player can still write on this sign.
    fn assert_alive(&mut self, sign: BlockPos, text: &str) {
        let text = SignText::try_from(text.to_owned()).expect("short text");
        let message = WriteSign { pos: sign, text };
        self.send(0, message.clone());
        self.pump(2);
        let kept = self.layer(sign).signs.get(&sign.local());
        assert_eq!(kept, Some(&message.text));
    }
}

/// Cells at the end of the numbers are outside the world like any other, for every tool.
#[test]
fn cells_beyond_the_world_change_nothing() {
    let mut h = Harness::yard(1);
    let sign = h.plot();
    h.stamp(sign, h.id("base:sign"));
    let ends = [i32::MIN, -1, i32::MAX];
    for (i, item) in [
        "base:sign",
        "base:scaffold",
        "base:hay-bed",
        "base:door",
        "base:stone-hoe",
        "base:bow-drill",
        "base:stone-spear",
    ]
    .into_iter()
    .enumerate()
    {
        let stack = h.in_hand(0, item, 1);
        h.player(0).inventory.offhand = Some(stack);
        let before = h.player(0).inventory.clone();
        for x in ends {
            for y in ends {
                for z in ends {
                    h.poke(BlockPos(IVec3::new(x, y, z)));
                }
            }
        }
        // The edge of a chunk column that is in memory, above and below the world.
        for y in [i32::MIN, -1, voxelith_core::WORLD_HEIGHT, i32::MAX] {
            h.poke(BlockPos(sign.0.with_y(y)));
        }
        assert_eq!(h.player(0).inventory, before, "{item}");
        assert!(
            h.drops().is_empty() && h.received::<BlockChanged>(0).is_empty()
        );
        h.assert_alive(sign, &format!("still here {i}"));
    }
}

/// No position is a place to stand if it is no number or lies outside of the world.
#[test]
fn poses_beyond_the_numbers_do_no_harm() {
    let mut h = Harness::yard(1);
    h.player(0).mode = GameMode::Creative;
    let home = h.spawn;
    let sign = h.plot();
    h.stamp(sign, h.id("base:sign"));
    h.in_hand(0, "base:stone-spear", 1);
    let mut round = 0;
    for bad in [
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::MAX,
        f64::MIN,
        -1e300,
        -3e9,
        f64::from(i32::MIN),
        3e9,
    ] {
        for axis in 0..3 {
            let mut position = home;
            position[axis] = bad;
            let pose = PlayerPose::builder()
                .position(position)
                .yaw(0.)
                .pitch(0.)
                .build();
            h.send(0, PlayerMove(pose));
            h.send(0, Stab);
            let target = None;
            let slot = Hotbar(0);
            h.send(
                0,
                HoldUse::Start(Hold {
                    slot,
                    target,
                    press: 1,
                }),
            );
            h.pump(3);
            h.send(0, HoldUse::Release);
            // The deep below the world is open, so a fall may have been allowed.
            h.face(0, home, 0.);
            h.pump(1);
            round += 1;
            h.assert_alive(sign, &format!("{round}"));
        }
    }
    for [yaw, pitch] in [[f32::NAN, 0.], [0., f32::INFINITY]] {
        let before = h.received::<Correction>(0).len();
        let position = home;
        let pose = PlayerPose::builder()
            .position(position)
            .yaw(yaw)
            .pitch(pitch)
            .build();
        h.send(0, PlayerMove(pose));
        h.pump(2);
        assert_eq!(h.received::<Correction>(0).len(), before + 1);
    }
    // An absurd but finite angle still names one of the four directions.
    let (yaw, pitch) = (f32::MAX, f32::MIN);
    let position = home;
    let pose = PlayerPose::builder()
        .position(position)
        .yaw(yaw)
        .pitch(pitch)
        .build();
    h.send(0, PlayerMove(pose));
    h.send(0, Stab);
    let pos = BlockPos(sign.0 + 2 * IVec3::Z);
    h.stamp(BlockPos(pos.0 - IVec3::Y), h.id("base:granite"));
    h.pump(2);
    h.in_hand(0, "base:sign", 1);
    h.place(0, pos, Hotbar(0));
    h.pump(2);
    assert!(h.code(pos).starts_with("sign"));
}

/// Bytes that are no message at all, or one with too much text, never reach the game.
#[test]
fn garbage_on_any_channel_is_ignored() {
    let mut h = Harness::yard(1);
    let sign = h.plot();
    h.stamp(sign, h.id("base:sign"));
    h.assert_alive(sign, "before");
    let long = "x".repeat(SignText::MAX_CHARS + 1);
    let lines = "\n".repeat(SignText::MAX_LINES);
    let mut packets = vec![vec![], vec![u8::MAX; 64], vec![0; 64]];
    for text in [long.as_str(), &lines, "bell\u{7}", "tab\t"] {
        packets.push(postcard::to_stdvec(&(sign, text)).unwrap());
    }
    // The channels of the library itself, where garbage ends the connection, come first.
    let mut bare = App::new();
    bare.add_plugins((MinimalPlugins, StatesPlugin, RepliconPlugins));
    let count = |world: &World| {
        world.resource::<RepliconChannels>().client_channels().len()
    };
    let client = h.clients[0].world_mut();
    let channels = count(bare.world())..count(client);
    assert!(channels.len() > 10);
    let mut out = client.resource_mut::<ClientMessages>();
    for channel in channels.clone() {
        for packet in &packets {
            out.send(channel, packet.clone());
        }
    }
    h.pump(3);
    let kept = h.layer(sign).signs.get(&sign.local());
    assert_eq!(kept.map(SignText::as_str), Some("before"));
    // The very same packet passes with a text that fits, so it reached the right channel.
    let packet = postcard::to_stdvec(&(sign, "after")).unwrap();
    let mut out = h.clients[0].world_mut().resource_mut::<ClientMessages>();
    for channel in channels {
        out.send(channel, packet.clone());
    }
    h.pump(3);
    let kept = h.layer(sign).signs.get(&sign.local());
    assert_eq!(kept.map(SignText::as_str), Some("after"));
}

/// Signs and scaffolds go down only from a living hand that holds them, onto a place within
/// reach and in memory.
#[test]
fn forged_placements_are_refused() {
    for (item, block) in [("base:sign", "sign"), ("base:scaffold", "scaffold")]
    {
        let mut h = Harness::yard(1);
        let pos = BlockPos(h.plot().0 - 2 * IVec3::Y);
        let stack = h.in_hand(0, item, 1);
        let before = h.player(0).inventory.clone();
        let far = BlockPos(pos.0 + 8 * IVec3::X);
        h.stamp(BlockPos(far.0 - IVec3::Y), h.id("base:granite"));
        let unloaded = BlockPos(pos.0 + 5 * CHUNK_SIZE * IVec3::X);
        for (at, slot, expected_item) in [
            (far, Hotbar(0), Some(stack.item)),
            (unloaded, Hotbar(0), Some(stack.item)),
            (pos, Hotbar(1), Some(stack.item)),
            (pos, Hotbar(u8::MAX), Some(stack.item)),
            (pos, Offhand, Some(stack.item)),
            (pos, HeldSlot::Basket, Some(stack.item)),
            (pos, Hotbar(0), Some(h.item("base:stone"))),
            (pos, Hotbar(0), None),
        ] {
            let pos = at;
            h.send(
                0,
                PlaceBlock::builder()
                    .pos(pos)
                    .face(voxelith_core::Face::Up)
                    .slot(slot)
                    .expected_item(expected_item)
                    .build(),
            );
            h.pump(2);
            assert!(
                h.received::<BlockChanged>(0).is_empty(),
                "{at:?} {slot:?}"
            );
            assert_eq!(h.player(0).inventory, before);
        }
        h.survival().vitals.dead = Some(DamageCause::Fall);
        h.place(0, pos, Hotbar(0));
        h.pump(2);
        assert_eq!(h.block(pos), BlockId::AIR, "a dead player");
        h.survival().vitals.dead = None;
        h.place(0, pos, Hotbar(0));
        h.pump(2);
        assert_eq!(h.code(pos), block);
        assert_eq!(h.player(0).inventory.hotbar[0], None);
        // Neither can the dead take it down again, nor anybody from afar.
        let home = h.spawn;
        for dead in [true, false] {
            if dead {
                h.survival().vitals.dead = Some(DamageCause::Fall);
            } else {
                h.move_player(home - DVec3::X * 9.);
            }
            h.send(0, MiningTarget::from(Some(pos)));
            h.pump(40);
            assert_eq!(h.code(pos), block, "dead: {dead}");
            h.survival().vitals.dead = None;
        }
    }
}

/// The last item and the last use of a tool are gone after the first of two requests in one
/// tick, wherever the second one goes.
#[test]
fn the_last_piece_is_spent_once() {
    let mut h = Harness::yard(1);
    let first = BlockPos(h.plot().0 - 2 * IVec3::Y);
    let cells = [first, BlockPos(first.0 + IVec3::Z)];
    for item in ["base:sign", "base:scaffold"] {
        h.in_hand(0, item, 1);
        for pos in cells {
            h.place(0, pos, Hotbar(0));
        }
        h.pump(2);
        assert_ne!(h.block(cells[0]), BlockId::AIR, "{item}");
        assert_eq!(h.block(cells[1]), BlockId::AIR, "{item}");
        assert_eq!(h.player(0).inventory.hotbar[0], None);
        h.stamp(cells[0], BlockId::AIR);
    }
    let soil = h.id("base:soil-low");
    for pos in cells {
        h.stamp(pos, soil);
    }
    let mut hoe = h.stack("base:stone-hoe", 1);
    hoe.durability = Some(1);
    h.player(0).inventory.hotbar[0] = Some(hoe);
    for pos in cells {
        h.interact(0, pos, Hotbar(0));
    }
    h.pump(2);
    assert_eq!(cells.map(|pos| h.code(pos)), ["farmland-low", "soil-low"]);
    assert_eq!(h.player(0).inventory.hotbar[0], None);
}

/// Two players put something into one cell in the same tick. One of them keeps the item.
#[test]
fn two_players_fill_one_cell_once() {
    for items in [["base:sign"; 2], ["base:sign", "base:scaffold"]] {
        let mut h = Harness::yard(2);
        let pos = BlockPos(h.plot().0 - 2 * IVec3::Y);
        for (player, item) in items.into_iter().enumerate() {
            h.in_hand(player, item, 1);
            h.place(player, pos, Hotbar(0));
        }
        h.pump(2);
        let left = [0, 1].map(|player| h.owned(player, items[player]));
        assert_eq!(left[0] + left[1], 1, "{items:?}");
        let winner = usize::from(left[0] == 1);
        let block = format!("base:{}", h.code(pos));
        assert_eq!(block, items[winner]);
        assert_eq!(h.received::<BlockChanged>(0).len(), 1);
        assert!(h.drops().is_empty());
    }
}

/// Whoever asks for far more than any hands can do gets only the first part of it, and hears
/// what became of the rest. Nobody else has to wait for that.
#[test]
fn a_flood_of_requests_is_cut_off() {
    /// More than one tick serves, but not twice as many.
    const FLOOD: usize = 100;
    const GATE: &str = "base:fence-gate";
    let mut h = Harness::yard(2);
    let feet = BlockPos::from(h.spawn).0;
    let [mine, other] = [2, -2].map(|x| BlockPos(feet + IVec3::X * x));
    for gate in [mine, other] {
        h.put_up(gate, GATE);
    }
    h.pump(2);
    let edits = h.received::<BlockChanged>(1).len();
    let known = h.received::<InventorySnapshot>(0).len();
    for _ in 0..FLOOD {
        h.interact(0, mine, Hotbar(0));
    }
    h.interact(1, other, Hotbar(0));
    h.pump(1);
    let served = |h: &Harness, pos: BlockPos| {
        let edits = h.received::<BlockChanged>(1).iter().skip(edits);
        edits.filter(|it| it.pos == pos).count()
    };
    h.pump(1);
    let count = served(&h, mine);
    assert!((32..FLOOD).contains(&count), "{count} were served");
    assert_eq!(served(&h, other), 1);
    assert_eq!(h.received::<InventorySnapshot>(0).len(), known + 1);
    // The next tick is a new one, and nothing of the rest is left.
    h.interact(0, mine, Hotbar(0));
    h.pump(2);
    assert_eq!(served(&h, mine), count + 1);
}

/// All kinds of actions share one budget, or a forged client would only have to mix them.
#[test]
fn different_requests_share_one_budget() {
    let mut h = Harness::yard(1);
    let sign = h.plot();
    h.put_up(sign, "base:sign");
    h.pump(2);
    for i in 0..60 {
        h.interact(0, sign, Hotbar(0));
        let text = SignText::try_from(format!("{i}")).expect("short");
        h.send(0, WriteSign { pos: sign, text });
    }
    h.pump(2);
    // The clicks come first in every tick, and nearly use it up.
    let texts = h.received::<SignChanged>(0).len();
    assert!((1..60).contains(&texts), "{texts} texts");
}

/// A prediction beyond the budget is answered as well, or the client would repeat it with
/// every later snapshot.
#[test]
fn excess_predictions_are_retired() {
    let mut h = Harness::yard(1);
    h.in_hand(0, "base:stone", 64);
    const FLOOD: u32 = 200;
    for seq in 1..=FLOOD {
        let action = InventoryAction::Drop { all: false };
        h.send(
            0,
            InventoryRequest {
                seq,
                action,
                chest: None,
            },
        );
    }
    h.pump(2);
    let last = h
        .received::<InventorySnapshot>(0)
        .last()
        .expect("an answer")
        .clone();
    assert_eq!(last.ack, FLOOD);
    assert_eq!(last.inventory, h.player(0).inventory);
}

/// Thousands of moves in one tick get a single answer, and the next honest one counts.
#[test]
fn a_flood_of_moves_gets_one_answer() {
    let mut h = Harness::yard(1);
    let home = h.pose(0).position;
    let before = h.received::<Correction>(0).len();
    let pose = |x: f64| {
        let pose = PlayerPose::builder().position(home + DVec3::X * x);
        PlayerMove(pose.yaw(0.).pitch(0.).build())
    };
    // Each of them would be fine by itself.
    for i in 0..2000 {
        h.send(0, pose(f64::from(i % 2) * 0.001));
    }
    h.send(0, pose(0.5));
    h.pump(2);
    let answers = h.received::<Correction>(0).len();
    assert_eq!(answers, before + 1);
    assert!(h.pose(0).position.distance(home) < 0.01);
    h.send(0, pose(0.1));
    h.pump(2);
    assert_eq!(h.received::<Correction>(0).len(), answers);
    assert_eq!(h.pose(0).position, home + DVec3::X * 0.1);
}

/// Report how long a tick takes in which one client clicks on a large field again and again.
#[test]
#[ignore = "a measurement, not a check"]
fn the_cost_of_a_flood() {
    let mut h = Harness::yard(1);
    let origin = BlockPos(BlockPos::from(h.spawn).0 - IVec3::Y);
    let corner = origin.column() * CHUNK_SIZE;
    for x in 0..CHUNK_SIZE {
        for z in 0..CHUNK_SIZE {
            let at = IVec3::new(corner.x + x, origin.0.y, corner.y + z);
            h.put_up(BlockPos(at), "base:farmland-medium");
        }
    }
    h.pump(3);
    for flood in [0, 64, 1000, 10_000] {
        let mut times: Vec<_> = (0..9)
            .map(|_| {
                for _ in 0..flood {
                    h.interact(0, origin, Hotbar(0));
                }
                // The client hands its requests over first.
                h.clients[0].update();
                let start = std::time::Instant::now();
                h.server.update();
                let time = start.elapsed();
                h.pump(1);
                time
            })
            .collect();
        times.sort_unstable();
        println!(
            "{flood} clicks: median {:?}, least {:?}",
            times[4], times[0]
        );
    }
}
