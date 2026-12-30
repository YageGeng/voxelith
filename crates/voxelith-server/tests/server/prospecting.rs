//! Read the land and count the ore around with a prospecting pick, and crush what a pickaxe
//! brings home.
use std::time::Duration;

use bevy::prelude::*;
use voxelith_core::{
    Amount, BlockId, BlockPos, Feat, GameMode,
    HeldSlot::{Hotbar, Offhand},
    MapRule, ProspectMode, SampleFit, Samples,
};
use voxelith_protocol::{
    Hold, HoldUse, MiningTarget, NewReading, ProspectNews, ReadingList,
    WorkStopped,
};
use voxelith_server::{ChunkMap, PlayerSave};

use super::harness::{Harness, TestWorld};

impl Harness {
    /// Stand on a floor of granite with a new pick in the hand.
    fn quarry(save: TestWorld) -> Self {
        let mut h = Self::yard_in(save, 1);
        h.in_hand(0, "base:copper-prospecting-pick", 1);
        h
    }

    /// Name a block of the floor, counted from the one below the feet.
    fn floor(&self, x: i32, z: i32) -> BlockPos {
        let feet = self.spawn.floor().as_ivec3();
        BlockPos(feet + IVec3::new(x, -1, z))
    }

    /// Break a block with the pick, and read what comes of it.
    fn prospect(
        &mut self,
        pos: BlockPos,
        mode: ProspectMode,
    ) -> Option<ProspectNews> {
        let before = self.received::<ProspectNews>(0).len();
        let pos = Some(pos);
        self.send(0, MiningTarget { pos, mode });
        self.pump(2 + Self::ticks(Duration::from_secs(3)));
        self.send(0, MiningTarget::from(None));
        self.pump(1);
        let mut news = self.received::<ProspectNews>(0).iter().skip(before);
        let first = news.next().cloned();
        assert_eq!(news.next(), None);
        first
    }

    /// Take one sample of the land.
    fn density(&mut self, x: i32, z: i32) -> NewReading {
        let pos = self.floor(x, z);
        let news = self.prospect(pos, ProspectMode::Density);
        let Some(ProspectNews::Density(reading)) = news else {
            unreachable!("no reading but {news:?}")
        };
        reading
    }
}

/// Three samples give the reading of the first one's place, exactly as the generator has it.
/// The rock is gone without a stone, and the map remembers the reading after a restart.
#[test]
fn three_samples_make_a_reading() {
    let mut h = Harness::quarry(TestWorld::new());
    let first = h.floor(-4, 2);
    let whole = h.generator().prospect(first.0.xz());
    for (x, z, samples, fit) in [
        (-4, 2, 1, SampleFit::Good),
        (-3, 2, 1, SampleFit::Near),
        (0, 2, 2, SampleFit::Good),
        (4, 2, 3, SampleFit::Good),
    ] {
        let expected = NewReading::builder()
            .samples(samples)
            .fit(fit)
            .findings(Samples::reveal(samples, whole.clone()))
            .kept(samples == 3)
            .build();
        assert!(!h.deeds().feats.contains(&Feat::Prospect));
        assert_eq!(h.density(x, z), expected);
        assert_eq!(h.block(h.floor(x, z)), BlockId::AIR);
    }
    assert!(h.spilled().is_empty());
    assert_eq!(
        h.player(0).inventory.hotbar[0].unwrap().durability,
        Some(296)
    );
    assert!(h.deeds().feats.contains(&Feat::Prospect));
    // The next one begins from nothing.
    assert_eq!(h.density(4, -2).samples, 1);
    let h = h.restart();
    let [ReadingList(list)] = h.received::<ReadingList>(0) else {
        panic!("one list on arrival");
    };
    assert_eq!(list.iter().collect::<Vec<_>>(), [&whole]);
}

/// Nodes count the ore that is really there, twice as hard on the pick. Once it is dug out,
/// nothing is left to find.
#[test]
fn nodes_count_real_ore() {
    let mut h = Harness::quarry(TestWorld::new());
    let below = |h: &Harness, x, y| BlockPos(h.floor(x, 0).0 - IVec3::Y * y);
    let ore = [
        ("ore-native-copper-poor-granite", 7, 1),
        ("ore-native-copper-rich-crystal-granite", 7, 2),
        ("quartz-vein", 7, 3),
        ("ore-gold-poor-quartz-vein", 7, 4),
    ];
    // Clear everything that the world itself may have put here.
    let corner = below(&h, -8, 9);
    for i in 0..17 * 10 * 17 {
        let step = IVec3::new(i % 17, i / 17 % 10, i / 170);
        let at = corner.0 + step - IVec3::Z * 8;
        h.stamp(BlockPos(at), h.id("base:granite"));
    }
    for (code, x, y) in ore {
        // Both rows lie in reach of a sample at one but not of one at zero.
        let at = below(&h, x, y);
        h.stamp(at, h.id(&format!("base:{code}")));
    }
    let mut node = |x| {
        let pos = h.floor(x, 0);
        let news = h.prospect(pos, ProspectMode::Node);
        let feat = h.deeds().feats.contains(&Feat::Probe);
        (news, feat)
    };
    assert_eq!(node(0), (Some(ProspectNews::Node(vec![])), false));
    let is = |ore: &str| (ore.to_owned(), Amount::Trace);
    let found = vec![is("gold"), is("native-copper"), is("quartz")];
    assert_eq!(node(1), (Some(ProspectNews::Node(found)), true));
    for (_, x, y) in ore {
        let at = below(&h, x, y);
        h.stamp(at, BlockId::AIR);
    }
    let pos = h.floor(2, 0);
    let news = h.prospect(pos, ProspectMode::Node);
    assert_eq!(news, Some(ProspectNews::Node(vec![])));
    assert_eq!(
        h.player(0).inventory.hotbar[0].unwrap().durability,
        Some(294)
    );
}

/// Nobody hears that there is no ore as long as a part of the land around is missing. The block
/// and the pick stay as they are for another try.
#[test]
fn nodes_wait_for_the_land_around() {
    let mut h = Harness::quarry(TestWorld::new());
    let pos = h.floor(1, 0);
    let away = (pos.0 + IVec3::X * 6, pos.0 - IVec3::X * 6);
    let layers = [away.0, away.1].map(|at| BlockPos(at).chunk());
    let below = BlockPos(pos.0 - IVec3::Y * 6).chunk();
    let mut gone = layers.into_iter().chain([below]);
    let gone = gone.find(|layer| *layer != pos.chunk());
    let gone = gone.expect("a floor near the edge of its layer");
    let mut chunks = h.server.world_mut().resource_mut::<ChunkMap>();
    let layer = chunks.0.remove(&gone).expect("a loaded layer");
    let news = h.prospect(pos, ProspectMode::Node);
    assert_eq!(news, Some(ProspectNews::Blind));
    assert_eq!(h.block(pos), h.id("base:granite"));
    assert_eq!(h.uses(0), Some(300));
    let mut chunks = h.server.world_mut().resource_mut::<ChunkMap>();
    chunks.0.insert(gone, layer);
    let news = h.prospect(pos, ProspectMode::Node);
    assert!(matches!(news, Some(ProspectNews::Node(_))), "{news:?}");
    assert_eq!((h.block(pos), h.uses(0)), (BlockId::AIR, Some(298)));
}

/// Only natural rock is a sample. Everything else falls apart as under any other pickaxe, and
/// ore crumbles like the rock around it.
#[test]
fn picks_only_sample_rock() {
    let mut h = Harness::quarry(TestWorld::new());
    for (code, drops) in [
        ("cobblestone", Some("base:cobblestone")),
        ("soil-low", Some("base:soil-low")),
        ("ore-native-copper-rich-granite", None),
        ("quartz-vein", None),
    ] {
        let pos = h.floor(2, 2);
        h.stamp(pos, h.id(&format!("base:{code}")));
        let before = h.spilled().len();
        let news = h.prospect(pos, ProspectMode::Density);
        assert_eq!(h.block(pos), BlockId::AIR, "{code}");
        assert_eq!(news.is_some(), drops.is_none(), "{code}");
        let fallen: Vec<_> = h.spilled()[before..]
            .iter()
            .map(|it| it.0.to_owned())
            .collect();
        let drops: Vec<_> = drops.map(str::to_owned).into_iter().collect();
        assert_eq!(fallen, drops, "{code}");
    }
    // A pickaxe at the same place asks nobody.
    let pos = h.floor(3, -3);
    h.in_hand(0, "base:copper-pickaxe", 1);
    assert_eq!(h.prospect(pos, ProspectMode::Node), None);
    assert_eq!(h.spilled().last().unwrap().0, "base:stone");
}

/// Without nodes both uses read the land, and without a map nobody writes it down. Creative
/// players find the same, but get no goals for it.
#[test]
fn worlds_can_hide_what_picks_find() {
    let mut save = TestWorld::new();
    let rules = save.0.creation.as_mut().expect("a new world");
    (rules.nodes, rules.map) = (false, MapRule::Off);
    let mut h = Harness::quarry(save);
    h.player(0).mode = GameMode::Creative;
    for (x, samples) in [(-4, 1), (0, 2), (4, 3)] {
        let pos = h.floor(x, 0);
        let news = h.prospect(pos, ProspectMode::Node);
        let Some(ProspectNews::Density(news)) = news else {
            panic!("{news:?}");
        };
        assert_eq!((news.samples, news.kept), (samples, false));
    }
    assert!(!h.deeds().feats.contains(&Feat::Prospect));
    assert!(h.received::<ReadingList>(0).is_empty());
    h.clients.clear();
    h.pump_until(|h| h.save.player_path("Player0").is_file(), 300);
    let data = std::fs::read(h.save.player_path("Player0")).unwrap();
    let saved: PlayerSave = serde_json::from_slice(&data).unwrap();
    assert!(saved.readings.is_empty());
}

/// The stone crushes one chunk after the other between a chunk in one hand and a copper hammer
/// in the other. A stone hammer or an empty hand does nothing.
#[test]
fn a_hammer_crushes_ore() {
    let mut h = Harness::yard(1);
    let pos = h.plot();
    h.stamp(pos, h.id("base:crushing-stone"));
    let chunk = "base:chunk-malachite-rich";
    let nuggets = |h: &mut Harness| h.owned(0, "base:copper-nugget");
    for (slot, hammer, crushes) in [
        (Hotbar(0), "base:stone-hammer", false),
        (Hotbar(0), "base:copper-hammer", true),
        (Offhand, "base:copper-hammer", true),
    ] {
        let before = nuggets(&mut h);
        let (chunks, tool) = (h.stack(chunk, 3), h.stack(hammer, 1));
        let bags = &mut h.player(0).inventory;
        (bags.hotbar[0], bags.offhand) = match slot {
            Offhand => (Some(tool), Some(chunks)),
            _ => (Some(chunks), Some(tool)),
        };
        let target = Some(pos);
        h.send(
            0,
            HoldUse::Start(Hold {
                slot,
                target,
                press: 1,
            }),
        );
        // Each of the three takes exactly 0.8 seconds, and the message one tick.
        h.pump(1 + 3 * Harness::ticks(Duration::from_millis(800)));
        let gain = nuggets(&mut h) - before;
        assert_eq!(gain, if crushes { 3 * 6 } else { 0 }, "{slot:?} {hammer}");
        let bags = &h.player(0).inventory;
        let (chunks, tool) = match slot {
            Offhand => (bags.offhand, bags.hotbar[0]),
            _ => (bags.hotbar[0], bags.offhand),
        };
        assert_eq!(chunks.is_none(), crushes);
        let wear = tool.unwrap().durability.unwrap();
        assert_eq!(wear, if crushes { 397 } else { 100 });
        assert!(!h.received::<WorkStopped>(0).is_empty());
        h.send(0, HoldUse::Release);
        h.pump(2);
    }
}
