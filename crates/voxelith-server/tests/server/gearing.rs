//! Drive whole workshops: gearboxes, belts, chains, freewheels and flywheels.
use bevy::{math::DVec3, prelude::*};
use voxelith_core::{
    BlockId, BlockPos, CellNote, Feat, GameMode, HeldSlot::Hotbar, Trouble,
};
use voxelith_protocol::{EngineState, Interact, Noise};

use super::harness::Harness;

impl Harness {
    /// The workshop of the handbook: a hammer on the main shaft, a gearbox behind that, and a line
    /// shaft with a belt to a millstone and to a saw.
    const WORKSHOP: [([i32; 3], &str); 19] = [
        ([0, 30, 1], "windmill-rotor-8"),
        ([0, 30, 0], "angle-gear"),
        // A branch to the hammer, which starts at rest.
        ([1, 30, 0], "clutch-open-east"),
        ([2, 30, 0], "helve-hammer"),
        ([2, 30, -1], "tin-bronze-anvil"),
        ([0, 30, -1], "brake"),
        ([0, 30, -2], "gearbox"),
        ([0, 30, -3], "pulley"),
        ([0, 30, -4], "shaft-hanger"),
        ([0, 31, -4], "planks"),
        ([0, 30, -5], "pulley"),
        ([0, 30, -6], "flywheel"),
        // The stone hangs lower on one side, and the saw on the other one.
        ([-3, 27, -3], "pulley"),
        ([-3, 27, -4], "angle-gear"),
        ([-3, 26, -4], "millstone"),
        ([4, 27, -5], "pulley"),
        ([4, 27, -6], "clutch"),
        ([4, 27, -7], "angle-gear"),
        ([5, 27, -7], "frame-saw"),
    ];

    /// Hang a strap around two pulleys, as players would.
    pub(crate) fn tie(&mut self, [a, b]: [[i32; 3]; 2], code: &str) {
        let [a, b] = [a, b].map(|at| self.aloft(at));
        let item = self.item(&format!("base:{code}"));
        let content = std::sync::Arc::clone(&self.content);
        assert!(content.straps.kind(item).is_some());
        self.player(0).mode = GameMode::Survival;
        let home = self.pose(0).position;
        self.move_player(a.0.as_dvec3() + DVec3::new(0.5, -1., 2.5));
        self.in_hand(0, &format!("base:{code}"), 2);
        self.interact(0, a, Hotbar(0));
        self.pump(2);
        let strap =
            |h: &Self, at: BlockPos| h.layer(at).strap(at.local()).copied();
        let hung = strap(self, a).expect("a strap");
        assert_eq!((hung.way, hung.stack.item), (b.0 - a.0, item));
        assert_eq!(strap(self, b).map(|it| it.way), Some(a.0 - b.0));
        self.player(0).inventory.hotbar[0] = None;
        self.move_player(home);
    }

    /// Click on something from close by with an empty hand.
    pub(crate) fn press(&mut self, at: [i32; 3]) {
        let pos = self.aloft(at);
        let home = self.pose(0).position;
        self.move_player(pos.0.as_dvec3() + DVec3::new(0.5, -1., 2.5));
        self.player(0).inventory.hotbar[0] = None;
        self.interact(0, pos, Hotbar(0));
        self.pump(3);
        self.move_player(home);
    }

    /// Tell what keeps a machine from its work.
    pub(crate) fn engine(&mut self, at: [i32; 3]) -> EngineState {
        let pos = self.aloft(at);
        let seen = self.turning();
        let engine = seen.engines.iter().find(|it| it.pos == pos);
        engine.expect("a machine").state
    }
}

/// One windmill drives a stone and a saw at once through a gearbox and a line shaft, and a
/// hammer in turns with them. Gears only change while they stand still.
#[test]
fn one_mill_drives_a_workshop() {
    let mut h = Harness::windy();
    h.player(0).mode = GameMode::Survival;
    h.rig(&Harness::WORKSHOP);
    h.tie([[0, 30, -3], [-3, 27, -3]], "leather-belt");
    h.tie([[0, 30, -5], [4, 27, -5]], "leather-belt");
    assert!(h.praise().contains(&Feat::Belt));
    let [stone, saw] = [[-3, 26, -4], [5, 27, -7]];
    let made = |h: &Harness| {
        [(stone, "flour"), (saw, "planks")]
            .map(|(at, code)| h.holds(h.aloft(at), code))
    };
    let fill = |h: &mut Harness| {
        for (at, code) in [(stone, "grain"), (saw, "log-oak")] {
            let pos = h.aloft(at);
            h.charge(pos, 0, code, 64);
        }
    };
    fill(&mut h);
    h.wait(15.);
    assert_eq!(h.turning().trouble, None);
    let slow = made(&h);
    let [brake, gearbox] = [[0, 30, -1], [0, 30, -2]];
    h.press(gearbox);
    assert_eq!(h.code(h.aloft(gearbox)), "gearbox");
    h.press(brake);
    h.wait(8.);
    h.press(gearbox);
    assert_eq!(h.code(h.aloft(gearbox)), "gearbox-high");
    h.press(brake);
    fill(&mut h);
    // The flywheel takes its time.
    h.wait(40.);
    fill(&mut h);
    h.wait(5.);
    let fast = made(&h);
    let both = [0, 1].map(|n| fast[n] - slow[n]);
    println!("{both:?} at {:?} rpm", h.turning().rpm);
    assert!(both[0] >= 8 && both[1] >= 16, "{both:?}");
    for at in [stone, saw] {
        assert_eq!(h.engine(at), EngineState::Working);
    }
    assert!(h.praise().contains(&Feat::Workshop));
    // Now the hammer has its turn, and the saw rests.
    h.press([4, 27, -6]);
    h.press([1, 30, 0]);
    let rested = made(&h)[1];
    let anvil = h.aloft([2, 30, -1]);
    let bloom = h.glowing("base:iron-bloom", 1, 1200);
    let note = Some(CellNote::Anvil(bloom));
    h.layer_mut(anvil).set_note(anvil.local(), note);
    let mut seconds = 0;
    while h.on_anvil(anvil).is_some() {
        h.wait(1.);
        seconds += 1;
        assert!(seconds < 60, "{:?}", h.engine([2, 30, 0]));
    }
    println!("one bloom in {seconds} s");
    let iron = h.item("base:iron-ingot");
    let fell = h.drops().iter().any(|it| it.stack.item == iron);
    assert!(fell || h.owned(0, "base:iron-ingot") == 1);
    assert!(made(&h)[1] <= rested + 8, "{rested} {:?}", made(&h));
    let broken = [Noise::Snap, Noise::Strip].map(|it| h.heard(it));
    assert_eq!(broken, [0; 2]);
}

/// Belts go up and come down by hand, one for every four blocks. They fall down with their
/// pulley, and are still there after a night on the disk.
#[test]
fn belts_go_up_and_down() {
    let mut h = Harness::windy();
    h.player(0).mode = GameMode::Survival;
    let [a, b] = [[2, 1, 0], [2, 6, 0]].map(|at| h.aloft(at));
    h.rig(&[([2, 1, 0], "pulley"), ([2, 6, 0], "pulley")]);
    let strap = |h: &Harness, at: BlockPos| {
        h.layer(at)
            .strap(at.local())
            .map(|it| (it.way, it.stack.count))
    };
    // One piece is too short for five blocks.
    h.in_hand(0, "base:leather-belt", 1);
    h.interact(0, a, Hotbar(0));
    h.pump(2);
    assert_eq!((strap(&h, a), strap(&h, b)), (None, None));
    h.in_hand(0, "base:leather-belt", 3);
    h.interact(0, a, Hotbar(0));
    h.pump(2);
    assert_eq!(strap(&h, a), Some((IVec3::Y * 5, 2)));
    assert_eq!(strap(&h, b), Some((IVec3::NEG_Y * 5, 2)));
    assert_eq!(h.owned(0, "base:leather-belt"), 1);
    h.interact(0, a, Hotbar(0));
    h.pump(2);
    assert_eq!(h.owned(0, "base:leather-belt"), 1);
    assert_eq!(h.turning().networks, 1);
    // The chunk remembers it.
    let content = std::sync::Arc::clone(&h.content);
    let bytes = h.layer(a).to_saved_bytes(&content);
    let again = voxelith_core::Chunk::from_saved_bytes(&bytes, &content);
    let again = again.expect("a whole chunk");
    assert_eq!(again.strap(a.local()), h.layer(a).strap(a.local()));
    h.player(0).inventory.hotbar[0] = None;
    h.interact(0, a, Hotbar(0));
    h.pump(4);
    assert_eq!((strap(&h, a), strap(&h, b)), (None, None));
    assert_eq!(h.owned(0, "base:leather-belt"), 2);
    assert_eq!(h.turning().networks, 2);
    h.in_hand(0, "base:leather-belt", 2);
    h.interact(0, a, Hotbar(0));
    h.pump(2);
    // Something in between holds everything, and so does nothing else.
    let between = h.aloft([2, 3, 0]);
    h.set(between, h.id("base:planks").into());
    h.wait(1.2);
    assert_eq!(h.turning().trouble, Some(Trouble::Blocked(between)));
    h.set(between, BlockId::AIR.into());
    h.wait(1.2);
    assert_eq!(h.turning().trouble, None);
    h.set(b, BlockId::AIR.into());
    h.pump(2);
    assert_eq!((strap(&h, a), strap(&h, b)), (None, None));
    let belt = h.item("base:leather-belt");
    let fallen = h.drops().iter().filter(|it| it.stack.item == belt);
    assert_eq!(fallen.map(|it| it.stack.count).sum::<u16>(), 2);
}

/// A strap whose ends have been out of sight of each other when somebody broke a pulley pays
/// exactly once: at the end that stands for it, whenever that goes.
#[test]
fn half_a_strap_pays_once() {
    for lost in [0, 1] {
        let mut h = Harness::windy();
        h.player(0).mode = GameMode::Survival;
        let ends = [[2, 1, 0], [2, 4, 0]].map(|at| h.aloft(at));
        h.rig(&[([2, 1, 0], "pulley"), ([2, 4, 0], "pulley")]);
        h.in_hand(0, "base:leather-belt", 1);
        h.interact(0, ends[0], Hotbar(0));
        h.pump(2);
        assert_eq!(h.owned(0, "base:leather-belt"), 0);
        // The lower one stands for the whole strap. The other one was gone before.
        h.layer_mut(ends[lost]).set_note(ends[lost].local(), None);
        let left = ends[1 - lost];
        h.interact(0, left, Hotbar(0));
        h.pump(2);
        assert_eq!(h.owned(0, "base:leather-belt"), 0);
        h.set(left, BlockId::AIR.into());
        h.pump(2);
        let belt = h.item("base:leather-belt");
        let fallen = h.drops().iter().filter(|it| it.stack.item == belt);
        assert_eq!(fallen.count(), lost, "without the end {lost}");
    }
}

/// What is left of an old belt takes nothing along that belongs to somebody else by now.
#[test]
fn old_ends_leave_new_straps_alone() {
    let mut h = Harness::windy();
    h.player(0).mode = GameMode::Survival;
    let ends = [[2, 1, 0], [2, 4, 0], [2, 7, 0]];
    let [a, b, c] = ends.map(|at| h.aloft(at));
    h.rig(&ends.map(|at| (at, "pulley")));
    h.in_hand(0, "base:leather-belt", 1);
    h.interact(0, a, Hotbar(0));
    h.pump(2);
    h.layer_mut(b).set_note(b.local(), None);
    // The new chain goes the other way, because the first pulley only looks free from here.
    let chain = h.stack("base:iron-chain", 1);
    for (at, way) in [(b, IVec3::Y * 3), (c, IVec3::NEG_Y * 3)] {
        let note = CellNote::Strap(voxelith_core::Strung { way, stack: chain });
        h.layer_mut(at).set_note(at.local(), Some(note));
    }
    h.set(a, BlockId::AIR.into());
    h.pump(2);
    assert!(h.layer(a).strap(a.local()).is_none());
    for at in [b, c] {
        let strap = h.layer(at).strap(at.local());
        assert_eq!(strap.map(|it| it.stack), Some(chain), "{at:?}");
    }
    // The old belt belongs to the lower pulley, and falls down with that.
    let belt = h.item("base:leather-belt");
    let drops: Vec<_> = h.drops().iter().map(|it| it.stack.item).collect();
    assert_eq!(drops, [belt]);
}

/// A flywheel lets a shaft gather speed slowly. Until it is fast enough no hammer comes down
/// and no saw counts as at work, and a machine without anything to do never does.
#[test]
fn slow_shafts_do_no_work() {
    let mut h = Harness::windy();
    h.player(0).mode = GameMode::Survival;
    let y = 30;
    h.rig(&[
        ([0, y, 1], "windmill-rotor-4"),
        ([0, y, 0], "brake-set"),
        ([0, y, -1], "gearbox-high"),
        ([0, y, -2], "flywheel"),
        ([0, y, -3], "angle-gear"),
        ([0, y - 1, -3], "millstone"),
        ([1, y, -3], "frame-saw"),
        ([-1, y, -3], "clutch-open-west"),
        ([-2, y, -3], "helve-hammer-late"),
        ([-2, y, -4], "tin-bronze-anvil"),
    ]);
    h.wait(1.);
    // Nothing is in the stone, so the brake holds no work of it.
    let stone = [0, y - 1, -3];
    assert_eq!(h.engine(stone), EngineState::Idle);
    for (at, code) in [(stone, "grain"), ([1, y, -3], "log-oak")] {
        let pos = h.aloft(at);
        h.charge(pos, 0, code, 64);
    }
    h.wait(1.);
    assert_eq!(h.engine(stone), EngineState::Held);
    h.press([0, y, 0]);
    let mut fastest = 0_f32;
    let mut done = false;
    for _ in 0..300 {
        h.pump(4);
        // The line shaft turns three times as fast as the first part.
        fastest = h.turning().rpm * 3.;
        let works = h.engine([1, y, -3]) == EngineState::Working;
        assert!(!works || fastest > 14.5, "at work with {fastest} rpm");
        done = h.praise().contains(&Feat::Workshop);
        if done {
            break;
        }
    }
    assert!(done && (14.5..40.).contains(&fastest), "{fastest}");
    // The hammer sits on a slow shaft of its own with another flywheel.
    let mut h = Harness::windy();
    h.rig(&[
        ([0, y, 1], "windmill-rotor-8"),
        ([0, y, 0], "brake-set"),
        ([0, y, -1], "angle-gear"),
        ([1, y, -1], "helve-hammer-late"),
        ([1, y, -2], "tin-bronze-anvil"),
        ([0, y, -2], "gearbox-high"),
        ([0, y, -3], "flywheel"),
    ]);
    h.wait(1.);
    let anvil = h.aloft([1, y, -2]);
    let bloom = h.glowing("base:iron-bloom", 1, 1200);
    let note = Some(CellNote::Anvil(bloom));
    h.layer_mut(anvil).set_note(anvil.local(), note);
    h.press([0, y, 0]);
    let mut rpm = 0.;
    for _ in 0..600 {
        h.pump(1);
        rpm = h.turning().rpm;
        if h.heard(Noise::Helve) > 0 {
            break;
        }
        // Below its least speed nobody calls that work.
        let state = h.engine([1, y, -1]);
        let starts = state == EngineState::Starting;
        assert!(rpm >= 4. || rpm <= 0. || starts, "{state:?} at {rpm}");
    }
    assert_eq!(h.heard(Noise::Helve), 1);
    assert!((3.8..6.).contains(&rpm), "first blow at {rpm} rpm");
}

/// Too many machines first make a belt slip, which harms nothing. Behind a chain the chain
/// breaks, and without one the teeth of a gear. Only that one place has to be mended.
#[test]
fn overload_shows_before_it_breaks() {
    let mut h = Harness::windy();
    h.player(0).mode = GameMode::Survival;
    let y = 28;
    let mut parts = vec![
        ([0, y, 1], "windmill-rotor-8"),
        ([0, y, 0], "axle"),
        ([0, y, -1], "gearbox"),
        ([0, y, -2], "pulley"),
        ([3, y, -2], "pulley"),
        ([3, y, -3], "gearbox-high"),
    ];
    let mut stones = Vec::new();
    for z in 0..13 {
        parts.push(([3, y, -4 - z], "angle-gear"));
        parts.push(([3, y - 1, -4 - z], "millstone"));
        stones.push([3, y - 1, -4 - z]);
    }
    let fill = |h: &mut Harness| {
        for &at in &stones {
            let pos = h.aloft(at);
            h.charge(pos, 0, "grain", 64);
        }
    };
    h.rig(&parts);
    let ends = [[0, y, -2], [3, y, -2]];
    h.tie(ends, "leather-belt");
    fill(&mut h);
    h.wait(20.);
    let seen = h.turning();
    assert!(
        matches!(seen.trouble, Some(Trouble::Slip(_))),
        "{:?}",
        seen.trouble
    );
    let count = |seen: &[voxelith_protocol::EngineView], state| {
        seen.iter().filter(|it| it.state == state).count()
    };
    let slips = count(&seen.engines, EngineState::Slipping);
    let works = count(&seen.engines, EngineState::Working);
    assert!(slips > 2 && works > 2, "{slips} {works}");
    let broken = |h: &Harness| {
        [Noise::Snap, Noise::Strip, Noise::Chain].map(|it| h.heard(it))
    };
    assert_eq!(broken(&h), [0; 3]);
    // The same work behind a chain.
    h.press([0, y, -2]);
    assert_eq!(h.owned(0, "base:leather-belt"), 1);
    h.tie(ends, "iron-chain");
    fill(&mut h);
    let mut warned = None;
    let mut wait = |h: &mut Harness, noise| {
        warned = None;
        for _ in 0..40 {
            h.wait(1.);
            if h.heard(noise) > 0 {
                break;
            }
            warned = h.turning().trouble.or(warned);
        }
        assert_eq!(h.heard(noise), 1, "{noise:?}, warned of {warned:?}");
        warned
    };
    let warned = wait(&mut h, Noise::Chain);
    assert_eq!(warned, Some(Trouble::Taut(h.aloft([0, y, -2]))));
    let whole = |h: &Harness| {
        let cells = parts.iter().map(|&(at, _)| h.aloft(at));
        cells.filter(|&at| h.block(at) != BlockId::AIR).count()
    };
    assert_eq!(whole(&h), parts.len());
    let chain = h.item("base:iron-chain");
    assert!(h.drops().iter().any(|it| it.stack.item == chain));
    let strap = h.aloft([3, y, -2]);
    assert!(h.layer(strap).strap(strap.local()).is_none());
}

/// Teeth break before the shaft on which they sit, and only some wood is left of them.
#[test]
fn teeth_break_before_their_shaft() {
    let mut h = Harness::windy();
    h.player(0).mode = GameMode::Survival;
    let y = 28;
    let mut parts = vec![
        ([0, y, 1], "windmill-rotor-8"),
        ([0, y, 0], "axle"),
        ([0, y, -1], "gearbox-high"),
    ];
    for z in 0..13 {
        parts.push(([0, y, -2 - z], "angle-gear"));
        parts.push(([0, y - 1, -2 - z], "millstone"));
    }
    h.rig(&parts);
    for z in 0..13 {
        let pos = h.aloft([0, y - 1, -2 - z]);
        h.charge(pos, 0, "grain", 64);
    }
    for _ in 0..50 {
        h.wait(1.);
        if h.heard(Noise::Strip) > 0 {
            break;
        }
    }
    assert_eq!((h.heard(Noise::Strip), h.heard(Noise::Snap)), (1, 0));
    let gone = parts
        .iter()
        .filter(|it| h.block(h.aloft(it.0)) == BlockId::AIR);
    assert_eq!(gone.map(|it| it.1).collect::<Vec<_>>(), ["gearbox-high"]);
    let case = h.item("base:gearbox-case");
    assert!(h.drops().iter().any(|it| it.stack.item == case));
}

/// Two mills share a workshop. Whoever is held lets go of it by itself, and comes back.
#[test]
fn freewheels_let_go_and_come_back() {
    let mut h = Harness::windy();
    h.player(0).mode = GameMode::Survival;
    let y = 30;
    let mut parts = vec![
        ([0, y, 1], "windmill-rotor-4"),
        ([0, y, 0], "brake"),
        ([0, y, -1], "freewheel"),
        ([0, y, -7], "freewheel-south"),
        ([0, y, -8], "axle"),
        ([0, y, -9], "windmill-rotor-4-south"),
    ];
    // Light work leaves everything to the faster mill, so there are several stones.
    let stones = [-2, -3, -4, -5, -6].map(|z| [0, y - 1, z]);
    for at in stones {
        parts.push(([0, y, at[2]], "angle-gear"));
        parts.push((at, "millstone"));
    }
    h.rig(&parts);
    let fill = |h: &mut Harness| {
        for at in stones {
            let pos = h.aloft(at);
            h.charge(pos, 0, "grain", 64);
        }
    };
    fill(&mut h);
    let stone = h.aloft(stones[0]);
    let [near, far] = [[0, y, -1], [0, y, -7]].map(|at| h.aloft(at));
    h.wait(12.);
    assert_eq!(
        [near, far].map(|it| h.code(it).to_owned()),
        ["freewheel", "freewheel-south"]
    );
    let brake = [0, y, 0];
    h.press(brake);
    h.wait(6.);
    assert_eq!(h.code(near), "freewheel-loose");
    assert_eq!(h.code(far), "freewheel-south");
    let before = h.holds(stone, "flour");
    h.wait(12.);
    assert!(h.holds(stone, "flour") > before, "the other mill goes on");
    assert_eq!(h.engine(stones[0]), EngineState::Working);
    h.press(brake);
    fill(&mut h);
    h.wait(15.);
    assert_eq!(h.code(near), "freewheel");
    assert_eq!(h.turning().networks, 1);
}

/// Whoever puts a lost pulley up again hangs the same kind of chain on it like any other, and
/// gets back what was left of the old one, whichever end that was.
#[test]
fn chains_go_up_again_over_old_ends() {
    for lost in [0, 1] {
        let mut h = Harness::windy();
        h.player(0).mode = GameMode::Survival;
        let ends = [[2, 1, 0], [2, 4, 0]].map(|at| h.aloft(at));
        h.rig(&[([2, 1, 0], "pulley"), ([2, 4, 0], "pulley")]);
        h.in_hand(0, "base:iron-chain", 1);
        h.interact(0, ends[0], Hotbar(0));
        // The network has come to rest, so that nobody looks at the old strap before the click.
        h.pump(8);
        assert_eq!(h.turning().networks, 1);
        // Somebody has broken this pulley while the other one was out of memory.
        h.layer_mut(ends[lost]).set_note(ends[lost].local(), None);
        h.in_hand(0, "base:iron-chain", 1);
        h.interact(0, ends[lost], Hotbar(0));
        h.pump(8);
        assert_eq!(h.turning().networks, 1);
        let hung = ends.map(|at| h.layer(at).strap(at.local()).copied());
        let [Some(low), Some(high)] = hung else {
            panic!("without the end {lost}: {hung:?}");
        };
        assert_eq!((low.way, high.way), (IVec3::Y * 3, IVec3::NEG_Y * 3));
        let chain = h.item("base:iron-chain");
        let fallen = h.drops().iter().filter(|it| it.stack.item == chain);
        assert_eq!(fallen.count(), lost, "without the end {lost}");
    }
}

/// A strap whose other end is gone falls down as soon as both places are in memory again.
#[test]
fn frayed_straps_fall_down() {
    let mut h = Harness::windy();
    h.player(0).mode = GameMode::Survival;
    let ends = [[2, 1, 0], [2, 4, 0]].map(|at| h.aloft(at));
    h.rig(&[([2, 1, 0], "pulley"), ([2, 4, 0], "pulley")]);
    h.in_hand(0, "base:iron-chain", 1);
    h.interact(0, ends[0], Hotbar(0));
    h.pump(2);
    h.layer_mut(ends[1]).set_note(ends[1].local(), None);
    // Anything new on the shaft has it searched again, just like a column that comes back.
    h.rig(&[([2, 1, 1], "axle")]);
    h.pump(3);
    assert!(h.layer(ends[0]).strap(ends[0].local()).is_none());
    let chain = h.item("base:iron-chain");
    let fallen = h.drops().iter().filter(|it| it.stack.item == chain);
    assert_eq!(fallen.count(), 1);
}

/// What a changed pack has left behind in a cell that is a pulley by now is worth more than a
/// place for a belt.
#[test]
fn belts_leave_other_things_alone() {
    let mut h = Harness::windy();
    h.player(0).mode = GameMode::Survival;
    let ends = [[2, 1, 0], [2, 4, 0]].map(|at| h.aloft(at));
    h.rig(&[([2, 1, 0], "pulley"), ([2, 4, 0], "pulley")]);
    let ingot = CellNote::Anvil(h.stack("base:iron-ingot", 1));
    for held in ends {
        h.layer_mut(held)
            .set_note(held.local(), Some(ingot.clone()));
        h.in_hand(0, "base:iron-chain", 1);
        h.interact(0, ends[0], Hotbar(0));
        h.pump(2);
        for at in ends {
            let note = h.layer(at).notes.get(&at.local()).cloned();
            let left = (at == held).then(|| ingot.clone());
            assert_eq!(note, left, "{at:?}");
        }
        assert_eq!(h.owned(0, "base:iron-chain"), 1);
        h.layer_mut(held).set_note(held.local(), None);
    }
}

/// A new chain has borne nothing yet, even if it takes the place of a tired one at once.
#[test]
fn new_chains_begin_anew() {
    let mut h = Harness::windy();
    h.player(0).mode = GameMode::Survival;
    let y = 28;
    let mut parts = vec![
        ([0, y, 1], "windmill-rotor-8"),
        ([0, y, 0], "axle"),
        ([0, y, -1], "pulley"),
        ([3, y, -1], "pulley"),
        ([3, y, -2], "bronze-gearbox-high"),
    ];
    let stones: Vec<_> = (0..9).map(|z| [3, y - 1, -3 - z]).collect();
    for &[x, y, z] in &stones {
        parts.push(([x, y + 1, z], "angle-gear"));
        parts.push(([x, y, z], "millstone"));
    }
    h.rig(&parts);
    h.tie([[0, y, -1], [3, y, -1]], "iron-chain");
    for at in stones {
        let pos = h.aloft(at);
        h.charge(pos, 0, "grain", 64);
    }
    let chain = h.item("base:iron-chain");
    // Wait until the chain bears too much, and count for how long each one does.
    let pulleys = [[0, y, -1], [3, y, -1]].map(|at| h.aloft(at));
    h.move_player(pulleys[0].0.as_dvec3() + DVec3::new(0.5, -1., 2.5));
    let mut worn = [0, 0];
    for _ in 0..400 {
        h.wait(0.1);
        if h.heard(Noise::Chain) > 0 {
            break;
        }
        if h.turning().trouble != Some(Trouble::Taut(pulleys[0])) {
            continue;
        }
        let new = usize::from(worn[0] >= 60);
        worn[new] += 1;
        if worn == [60, 0] {
            // Down with it and up again in the same step. The hand already counts on what the
            // first click brings.
            h.interact(0, pulleys[0], Hotbar(0));
            let again = Interact::builder().pos(pulleys[0]).slot(Hotbar(0));
            let again = again.expected_item(Some(chain)).careful(false);
            h.send(0, again.build());
            h.pump(1);
            for at in pulleys {
                assert!(h.layer(at).strap(at.local()).is_some());
            }
            assert_eq!(h.owned(0, "base:iron-chain"), 0);
        }
    }
    // The old one would have been through after two seconds more. Nothing else breaks.
    assert_eq!([Noise::Snap, Noise::Strip].map(|it| h.heard(it)), [0; 2]);
    assert_eq!(h.heard(Noise::Chain), 1);
    assert!(worn[1] >= 70, "{worn:?}");
}
