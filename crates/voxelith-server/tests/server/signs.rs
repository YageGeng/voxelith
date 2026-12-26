//! Signs: who may write on them, who gets to read them, and when the text goes.
use std::f32::consts::FRAC_PI_2;

use bevy::{math::DVec3, prelude::*};
use voxelith_core::{
    BlockId, BlockPos, DamageCause, HeldSlot::Hotbar, SignText,
};
use voxelith_protocol::{BlockChanged, ChunkData, SignChanged, WriteSign};

use super::harness::Harness;

impl Harness {
    /// Wrap a text that has to fit on a sign.
    fn text(text: &str) -> SignText {
        SignText::try_from(text.to_owned()).expect("a text that fits")
    }

    /// Send a text without waiting for it.
    pub(super) fn write_on(
        &mut self,
        player: usize,
        pos: BlockPos,
        text: &str,
    ) {
        let text = Self::text(text);
        self.send(player, WriteSign { pos, text });
    }

    /// Read what the live sign says.
    fn sign(&self, pos: BlockPos) -> &str {
        let text = self.layer(pos).signs.get(&pos.local());
        text.map_or("", SignText::as_str)
    }

    /// Set up an empty sign within reach of everybody, on solid ground.
    fn signpost(players: usize) -> (Self, BlockPos) {
        let mut h = Self::yard(players);
        let pos = BlockPos(h.spawn.floor().as_ivec3() + 2 * IVec3::X);
        h.stamp(pos, h.id("base:sign"));
        (h, pos)
    }
}

/// The front turns to whoever places a sign, which needs a full top below it.
#[test]
fn signs_face_their_owner_and_stand_on_the_ground() {
    let mut h = Harness::yard(1);
    let feet = h.spawn.floor().as_ivec3();
    for (yaw, x, z, code) in [
        (0., 0, -2, "sign"),
        (-FRAC_PI_2, 2, 0, "sign-east"),
        (2. * FRAC_PI_2, 0, 2, "sign-south"),
        (FRAC_PI_2, -2, 0, "sign-west"),
    ] {
        let pos = BlockPos(feet + IVec3::new(x, 0, z));
        h.face(0, h.spawn, yaw);
        h.in_hand(0, "base:sign", 2);
        h.place(0, BlockPos(pos.0 + IVec3::Y), Hotbar(0));
        h.pump(2);
        assert_eq!(h.code(BlockPos(pos.0 + IVec3::Y)), "air");
        h.place(0, pos, Hotbar(0));
        h.pump(2);
        assert_eq!(h.code(pos), code);
        assert_eq!(h.owned(0, "base:sign"), 1);
    }
}

/// Everybody sees a text, and writing the same again changes nothing.
#[test]
fn a_text_reaches_everybody_once() {
    let (mut h, pos) = Harness::signpost(2);
    h.write_on(0, pos, "黏土\n往北 40 格");
    h.pump(3);
    assert_eq!(h.sign(pos), "黏土\n往北 40 格");
    let text = Harness::text("黏土\n往北 40 格");
    let sent = SignChanged { pos, text };
    for client in 0..2 {
        let got = h.received::<SignChanged>(client);
        assert_eq!(got, std::slice::from_ref(&sent));
    }
    h.layer_mut(pos).dirty = false;
    h.write_on(1, pos, "黏土\n往北 40 格");
    h.pump(3);
    assert_eq!(h.received::<SignChanged>(0).len(), 1);
    assert!(!h.layer(pos).dirty);
    // An erased sign leaves nothing behind.
    h.write_on(1, pos, "");
    h.pump(3);
    assert!(h.layer(pos).signs.is_empty() && h.layer(pos).dirty);
    let last = h.received::<SignChanged>(0).last().unwrap();
    assert_eq!(last.text, SignText::default());
}

/// The last of two texts in one tick stays.
#[test]
fn the_last_writer_in_a_tick_wins() {
    let (mut h, pos) = Harness::signpost(2);
    h.write_on(0, pos, "first");
    h.write_on(0, pos, "second");
    h.write_on(0, pos, "third");
    h.pump(3);
    assert_eq!(h.sign(pos), "third");
    // Two players reach the server in some order, and everybody ends up with one text.
    for round in 0..3 {
        let texts = [0, 1].map(|player| format!("{round} by {player}"));
        for (player, text) in texts.iter().enumerate() {
            h.write_on(player, pos, text);
        }
        h.pump(3);
        let kept = h.sign(pos).to_owned();
        assert!(texts.contains(&kept), "{kept}");
        for client in 0..2 {
            let seen = h.received::<SignChanged>(client);
            let [.., first, last] = seen else {
                panic!("two changes in round {round}");
            };
            assert_eq!(last.text.as_str(), kept);
            assert_ne!(first.text, last.text);
        }
    }
}

/// Only the living write, only on signs, and only on those within reach and in memory.
#[test]
fn refused_texts_change_nothing() {
    let (mut h, pos) = Harness::signpost(1);
    let far = BlockPos(pos.0 + 8 * IVec3::X);
    h.stamp(far, h.id("base:sign"));
    let floor = BlockPos(pos.0 - IVec3::Y);
    let unloaded = BlockPos(pos.0 + 4000 * IVec3::X);
    let below = BlockPos(IVec3::new(pos.0.x, -5, pos.0.z));
    for at in [far, floor, BlockPos(pos.0 + IVec3::Y), unloaded, below] {
        h.write_on(0, at, "no");
        h.pump(2);
        assert_eq!(h.received::<SignChanged>(0), [], "{at:?}");
    }
    assert!(h.layer(pos).signs.is_empty() && h.layer(far).signs.is_empty());
    h.survival().vitals.dead = Some(DamageCause::Fall);
    h.write_on(0, pos, "no");
    h.pump(2);
    assert_eq!(h.sign(pos), "");
    // The same request goes through as soon as nothing is in its way.
    h.survival().vitals.dead = None;
    h.write_on(0, pos, "yes");
    h.pump(2);
    assert_eq!(h.sign(pos), "yes");
}

/// However a sign goes, one empty sign is all that is left, and a new one starts empty.
#[test]
fn a_lost_sign_drops_once_without_its_text() {
    let ways: [fn(&mut Harness, BlockPos); 2] = [
        |h, pos| h.break_down(pos),
        |h, pos| {
            h.set(BlockPos(pos.0 - IVec3::Y), BlockId::AIR.into());
        },
    ];
    for (round, lose) in ways.into_iter().enumerate() {
        let (mut h, pos) = Harness::signpost(1);
        h.write_on(0, pos, "old");
        h.pump(2);
        assert_eq!(h.sign(pos), "old");
        lose(&mut h, pos);
        h.pump(3);
        let signs = h.spilled().into_iter();
        let signs: Vec<_> =
            signs.filter(|(code, _)| *code == "base:sign").collect();
        assert_eq!(signs, [("base:sign", 1)], "round {round}");
        h.stamp(BlockPos(pos.0 - IVec3::Y), h.id("base:granite"));
        h.set(pos, h.id("base:sign").into());
        assert_eq!(h.sign(pos), "", "round {round}");
        let last = h.received::<BlockChanged>(0).last().unwrap();
        assert_eq!((last.pos, last.cell.block), (pos, h.id("base:sign")));
        assert_eq!(h.received::<SignChanged>(0).len(), 1);
    }
    // Another block in the same place forgets the text as well.
    let (mut h, pos) = Harness::signpost(1);
    h.write_on(0, pos, "old");
    h.pump(2);
    h.set(pos, h.id("base:planks").into());
    assert!(h.layer(pos).signs.is_empty());
}

/// The text is part of the chunk for later players and after a restart.
#[test]
fn a_text_reaches_late_players_and_saves() {
    let (mut h, pos) = Harness::early_workplace();
    h.set(pos, h.id("base:sign").into());
    h.write_on(0, pos, "营地 →\n蓝莓 ←\n黏土 ↑\n别挖！");
    h.pump(2);
    let sent = |h: &Harness, client| -> Vec<_> {
        let chunks = h.received::<ChunkData>(client).iter();
        chunks
            .flat_map(|data| {
                let signs = data.signs.iter();
                signs.map(|(&i, text)| (data.pos.block(i), text.clone()))
            })
            .collect()
    };
    let text = Harness::text("营地 →\n蓝莓 ←\n黏土 ↑\n别挖！");
    assert_eq!(h.sign(pos), text.as_str());
    h.join(1);
    assert_eq!(sent(&h, 1), [(pos, text.clone())]);
    assert_eq!(h.received::<SignChanged>(1), []);
    let h = h.restart();
    assert_eq!(h.sign(pos), text.as_str());
    assert_eq!(sent(&h, 0), [(pos, text)]);
}

/// Nobody bumps into a sign.
#[test]
fn players_walk_through_signs() {
    let (mut h, pos) = Harness::signpost(1);
    let inside = pos.0.as_dvec3() + DVec3::new(0.5, 0., 0.5);
    for step in 1..=10 {
        let way = h.spawn.lerp(inside, f64::from(step) / 10.);
        h.move_to(way);
    }
    let end = h.server.world_mut();
    let mut poses = end.query::<&voxelith_protocol::PlayerPose>();
    assert_eq!(poses.single(end).unwrap().position, inside);
}
