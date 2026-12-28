//! Cast lines, wait for a bite, and leave some fish for others.
use std::{fs, time::Instant};

use bevy::{math::DVec3, prelude::*};
use serde_json::{Value, json};
use voxelith_core::{
    BlockPos, DamageCause, Feat, FishSize, GameMode, Gear, HeldSlot, ItemId,
    ItemStack, Plenty, School, Sex, Vitals,
};
use voxelith_protocol::{
    Angler, AnimalLook, Carrying, FishCourse, FishLook, Hook, LineLanded,
    LineRequest,
};
use voxelith_server::{ChunkMap, PlayerInventory};

use super::harness::{Harness, NOON, TestWorld};

/// A fish as one app knows it: what it is, and where it swims.
type Shown = (Entity, ItemId, FishCourse);

impl Harness {
    /// Read what everybody can see of the only line.
    fn angler(&self) -> Option<Angler> {
        let world = self.server.world();
        let mut query = world.try_query::<&Angler>().expect("replicated");
        query.iter(world).next().copied()
    }

    /// Ask for a line along the sight of a player.
    pub(super) fn cast(&mut self, player: usize) {
        let cast = self.sight(player);
        self.send(player, cast);
        self.pump(3);
    }

    /// Name the cast that a client asks for with what it sees and holds.
    fn sight(&mut self, player: usize) -> LineRequest {
        let pose = *self.pose(player);
        let content = std::sync::Arc::clone(&self.content);
        let any = self.stack("base:fishing-rod", 1);
        let bags = &self.player(player).inventory;
        LineRequest::Cast {
            yaw: pose.yaw,
            pitch: pose.pitch,
            slot: bags.main_hand(),
            // Without a rod a broken client can still send anything.
            rod: bags.held(bags.main_hand()).copied().unwrap_or(any),
            bait: bags.bait(&content.items),
        }
    }

    /// Ask for the end of a line.
    pub(super) fn reel(&mut self, player: usize) {
        self.send(player, LineRequest::Reel);
        self.pump(3);
    }

    /// Dig a pond of this size and depth into the column of the spawn, stand at its edge
    /// with a rod, and look at the water.
    fn flood(save: TestWorld, size: i32, depth: i32, players: usize) -> Self {
        let mut h = Self::meadow_in(save, NOON, players, &[], |_| {});
        let corner = h.corner();
        for (x, z) in (0..size).flat_map(|x| (0..size).map(move |z| (x, z))) {
            for y in 0..depth {
                let at = BlockPos(corner + IVec3::new(x, -y, z));
                h.put_up(at, "base:water-fresh");
            }
        }
        for player in 0..players {
            h.in_hand(player, "base:fishing-rod", 1);
            h.bank(player, size);
            h.player(player).mode = GameMode::Survival;
        }
        h
    }

    /// Put a player on the bank to the east of the pond, with the eyes on the water.
    fn bank(&mut self, player: usize, size: i32) {
        let z = 3 + player as i32 * 2;
        let bank = (self.corner() + IVec3::new(size, 1, z)).as_dvec3();
        let west = std::f32::consts::FRAC_PI_2;
        self.face(player, bank + DVec3::new(0.5, 0., 0.5), west);
        self.pose(player).pitch = -0.5;
    }

    /// Dig a flat pond, in which no fish ever shows itself.
    pub(super) fn pond(size: i32) -> Self {
        Self::flood(TestWorld::new(), size, 1, 1)
    }

    /// Name the ground cell in the corner of the column where everything begins.
    fn corner(&self) -> IVec3 {
        let ground = BlockPos::from(self.spawn - DVec3::Y * 0.5);
        ground.chunk().origin().0.with_y(ground.0.y)
    }

    /// Put bait into the other hand of the first player.
    fn bait(&mut self, code: &str, count: u16) {
        self.player(0).inventory.offhand = Some(self.stack(code, count));
    }

    /// Count what is left in the other hand of the first player.
    fn left(&mut self) -> u16 {
        self.player(0).inventory.offhand.map_or(0, |it| it.count)
    }

    /// Wait until something pulls at the only line, and tell what it is.
    pub(super) fn tug(&mut self, ticks: usize) -> Option<ItemId> {
        for _ in 0..ticks {
            if let Some(it) = self.angler().and_then(|it| it.bites) {
                return Some(it);
            }
            self.pump(1);
        }
        None
    }

    /// Count the ticks until something pulls at the only line.
    fn patience(&mut self) -> usize {
        let mut waited = 0..2000;
        let bite = waited.find(|_| {
            let bites = self.angler().is_some_and(|it| it.bites.is_some());
            if !bites {
                self.pump(1);
            }
            bites
        });
        bite.expect("something bites")
    }

    /// List the fish that an app shows.
    fn fish_in(world: &World) -> Vec<Shown> {
        let Some(mut query) =
            world.try_query::<(Entity, &FishLook, &FishCourse)>()
        else {
            return Vec::new();
        };
        let found = query.iter(world);
        found.map(|(id, look, way)| (id, look.0, *way)).collect()
    }

    /// Wait until a fish swims so near to the first player that it will see any hook there,
    /// and tell what it is.
    fn visitor(&mut self) -> ItemId {
        let bank = self.pose(0).position;
        let find = |h: &Self| {
            let fish = Self::fish_in(h.server.world());
            let near = |at: DVec3| at.distance(bank) < 11.;
            let mut fish = fish.into_iter();
            fish.find(|it| near(it.2.from) && near(it.2.to))
        };
        self.pump_until(|h| find(h).is_some(), 1500);
        find(self).expect("found").1
    }

    /// Give the first player bait that this fish likes.
    fn tempt(&mut self, fish: ItemId) {
        let small = fish == self.item("base:minnow");
        self.bait(if small { "base:grain" } else { "base:raw-meat" }, 1);
    }

    /// Read the fish of the column where everything begins from the disk.
    fn school(self) -> (Self, School) {
        let column = self.center();
        let h = self.come_back();
        let fauna = h.save.fauna(column, &h.content);
        (h, fauna.school.expect("a school"))
    }
}

impl TestWorld {
    /// Change some fields of the fishing rod in a pack of this world alone.
    fn with_rod(changes: &[(&str, Value)]) -> Self {
        let save = Self::with_private_content();
        let path = save.0.content_root.join("base/items/fishing-rod.json");
        let text = fs::read(&path).expect("the rod");
        let mut rod: Value = serde_json::from_slice(&text).expect("json");
        let line = rod.get_mut("angling").and_then(Value::as_object_mut);
        let line = line.expect("what it brings up");
        for (key, value) in changes {
            line.insert((*key).to_owned(), value.clone());
        }
        fs::write(path, rod.to_string()).expect("the rod");
        save
    }

    /// Let a bare hook bring only fish of this size, at this speed.
    fn with_hook(speed: f32, size: &str) -> Self {
        let share = |other: &str| u16::from(size == other);
        let bare = json!({
            "speed": speed,
            "small": share("small"),
            "medium": share("medium"),
            "large": share("large"),
        });
        Self::with_rod(&[
            ("bare", bare),
            ("junk", json!({"chance": 0, "items": {}})),
        ])
    }
}

/// One click casts, and another one pulls the line in. Neither ever does the other, whatever
/// a client believes, and only the main hand holds a rod.
#[test]
fn clicks_mean_what_they_say() {
    let mut h = Harness::pond(16);
    h.reel(0);
    assert_eq!(h.angler(), None);
    h.cast(0);
    let line = h.angler().expect("a line in the water");
    assert_eq!((line.plenty, line.hook), (Plenty::Many, Hook::Bare));
    assert_eq!(line.bites, None);
    // Everybody sees it, and the sound comes from the water.
    let world = h.clients[0].world_mut();
    let shown = world.query::<&Angler>().single(world).copied();
    assert_eq!(shown.expect("the replica"), line);
    // Another click before the first one is through is no order to pull it in.
    h.pose(0).pitch = -0.7;
    h.cast(0);
    assert_eq!(h.angler(), Some(line));
    h.reel(0);
    assert_eq!(h.angler(), None);
    // Both in one tick leave nothing behind.
    h.bait("base:dough", 2);
    let cast = h.sight(0);
    h.send(0, cast);
    h.send(0, LineRequest::Reel);
    h.pump(3);
    assert_eq!((h.angler(), h.left()), (None, 2));
    // The sky has no water, and neither has a broken client a sight.
    let LineRequest::Cast {
        yaw,
        pitch,
        slot,
        rod,
        bait,
    } = cast
    else {
        panic!("a cast");
    };
    let grain = Some(h.item("base:grain"));
    let mut worn = rod;
    worn.durability = Some(7);
    for (yaw, pitch, slot, rod, bait) in [
        (yaw, 0.5, slot, rod, bait),
        (f32::NAN, pitch, slot, rod, bait),
        // The hands of the player held something else at the click.
        (yaw, pitch, slot, worn, bait),
        // An equal rod in another place is another one.
        (yaw, pitch, HeldSlot::Hotbar(1), rod, bait),
        (yaw, pitch, slot, rod, grain),
        (yaw, pitch, slot, rod, None),
    ] {
        let cast = LineRequest::Cast {
            yaw,
            pitch,
            slot,
            rod,
            bait,
        };
        h.send(0, cast);
        h.pump(3);
        assert_eq!((h.angler(), h.left()), (None, 2));
    }
    let rod = h.player(0).inventory.hotbar[0].take();
    h.player(0).inventory.offhand = rod;
    h.cast(0);
    assert_eq!(h.angler(), None);
}

/// Within a second the fish is in the bag. After that it is gone with the bait, and the bare
/// hook stays in the water.
#[test]
fn a_bite_lasts_a_second() {
    for (late, ticks) in [(false, 13), (true, 17)] {
        let save = TestWorld::with_hook(5., "medium");
        let mut h = Harness::flood(save, 16, 1, 1);
        h.bait("base:dough", 3);
        h.cast(0);
        let dough = h.item("base:dough");
        assert_eq!(h.angler().expect("a line").hook, Hook::Bait(dough));
        assert_eq!(h.left(), 2);
        let fish = h.tug(1200).expect("a bite");
        // The click itself takes three more ticks to get through and be answered.
        h.pump(ticks);
        assert_eq!(h.angler().expect("a line").bites, Some(fish));
        if late {
            h.pump(3);
            let line = h.angler().expect("the line stays");
            assert_eq!((line.bites, line.hook), (None, Hook::Robbed));
            h.reel(0);
            assert_eq!(h.left(), 2);
            assert_eq!(h.spilled(), []);
            let bags = h.player(0).inventory.backpack;
            assert!(bags.iter().all(Option::is_none));
            assert_eq!(h.received::<LineLanded>(0), []);
            continue;
        }
        h.reel(0);
        assert_eq!(h.angler(), None);
        let caught = h.player(0).inventory.clone();
        let caught = caught.hotbar.into_iter().chain(caught.backpack);
        let caught: Vec<_> = caught.flatten().map(|it| it.item).collect();
        assert_eq!(caught, [h.item("base:fishing-rod"), fish]);
        assert_eq!(h.received::<LineLanded>(0), [LineLanded(fish)]);
        assert_eq!(h.left(), 2);
        let rod = h.player(0).inventory.hotbar[0].expect("the rod");
        assert_eq!(rod.durability, Some(39));
    }
}

/// Whoever pulls the line in before anything bites gets the bait back, at its own age. A
/// builder never pays for any.
#[test]
fn an_early_line_returns_its_bait() {
    let mut h = Harness::pond(16);
    h.bait("base:raw-meat", 1);
    let old = ItemStack {
        spoil: Some(300),
        ..h.stack("base:raw-meat", 1)
    };
    h.player(0).inventory.offhand = Some(old);
    h.cast(0);
    assert_eq!(h.player(0).inventory.offhand, None);
    h.reel(0);
    assert_eq!(h.player(0).inventory.offhand, Some(old));
    // Something else in that hand sends it into the bags.
    h.cast(0);
    let torch = h.stack("base:torch", 1);
    h.player(0).inventory.offhand = Some(torch);
    h.reel(0);
    assert_eq!(h.player(0).inventory.offhand, Some(torch));
    assert_eq!(h.owned(0, "base:raw-meat"), 1);
    // A torch is no bait, and stays where it is.
    h.cast(0);
    assert_eq!(h.angler().expect("a line").hook, Hook::Bare);
    h.reel(0);
    h.player(0).mode = GameMode::Creative;
    h.bait("base:dough", 1);
    h.cast(0);
    assert_eq!(h.left(), 1);
    h.reel(0);
    assert_eq!((h.left(), h.owned(0, "base:dough")), (1, 0));
}

/// Dough brings fish much faster than a bare hook, and cold water slows both down.
#[test]
fn bait_and_warmth_save_time() {
    // The hook sinks for a second, and then luck decides between a half and one and a half.
    let bounds = |seconds: f64| {
        let ticks = |share: f64| (1. + seconds * share) * 20.;
        ticks(0.5) - 4.0..ticks(1.5) + 2.
    };
    let mut h = Harness::pond(16);
    for (bait, seconds) in [("dough", 6.), ("grain", 12.)] {
        h.bait(&format!("base:{bait}"), 1);
        h.cast(0);
        let ticks = h.patience();
        assert!(bounds(seconds).contains(&(ticks as f64)), "{bait}: {ticks}");
        h.pump(25);
        h.reel(0);
    }
    h.player(0).inventory.offhand = None;
    h.cast(0);
    let ticks = h.patience();
    assert!(
        bounds(12. / 0.35).contains(&(ticks as f64)),
        "bare: {ticks}"
    );
    h.reel(0);
    let mut h = Harness::pond(16);
    // The coldest hour of a night in January, before anything has turned into ice.
    let hour = h.next(voxelith_climate::Season::Winter) + 24. * 13. + 5.;
    // Nobody survives the way there without any food.
    h.player(0).mode = GameMode::Creative;
    h.jump_to(hour);
    h.pump(100);
    h.player(0).mode = GameMode::Survival;
    h.bait("base:dough", 1);
    // Somebody has broken all of the ice.
    for (x, z) in (0..16).flat_map(|x| (0..16).map(move |z| (x, z))) {
        let cell = h.corner() + IVec3::new(x, 0, z);
        h.put_up(BlockPos(cell), "base:water-fresh");
    }
    h.cast(0);
    assert!(h.angler().is_some());
    let ticks = h.patience();
    assert!(bounds(12.).contains(&(ticks as f64)), "cold: {ticks}");
}

/// Now and then something else hangs on the hook. It costs the water no fish, and it is
/// nothing to be proud of.
#[test]
fn junk_leaves_the_fish_alone() {
    let junk = json!({"chance": 1, "items": {"bone": 1}});
    let bare = json!({"speed": 20, "small": 1, "medium": 1, "large": 1});
    let save = TestWorld::with_rod(&[("junk", junk), ("bare", bare)]);
    let mut h = Harness::flood(save, 16, 1, 1);
    for caught in 1..=5 {
        h.cast(0);
        assert_eq!(h.tug(200), Some(h.item("base:bone")));
        h.reel(0);
        assert_eq!(h.owned(0, "base:bone"), caught);
    }
    assert!(!h.praise().contains(&Feat::Fish));
    let (_, school) = h.school();
    assert_eq!(school.stock, 2.);
}

/// A pond gives as many fish as it has. After that nothing bites there, while the water of
/// the next column still has its own, and two weeks later all of them are back.
#[test]
fn each_column_has_its_own_fish() {
    let save = TestWorld::with_hook(20., "medium");
    let mut h = Harness::flood(save, 16, 1, 1);
    // The same water goes on into the column to the west, which has more of it.
    for (x, z) in (1..=32).flat_map(|x| (0..16).map(move |z| (x, z))) {
        let at = BlockPos(h.corner() + IVec3::new(-x, 0, z));
        h.put_up(at, "base:water-fresh");
    }
    for caught in 1..=2 {
        h.cast(0);
        assert!(h.tug(400).is_some(), "fish {caught}");
        h.reel(0);
        assert_eq!(h.owned(0, "base:raw-fish"), caught);
    }
    assert!(h.praise().contains(&Feat::Fish));
    h.cast(0);
    assert_eq!(h.angler().expect("a line").plenty, Plenty::None);
    assert_eq!(h.tug(400), None);
    h.reel(0);
    // From a boat in the middle it is only a few blocks to the others.
    let bank = h.pose(0).position;
    let west = (h.corner() + IVec3::new(2, 1, 3)).as_dvec3();
    h.pose(0).position = west;
    h.cast(0);
    let line = h.angler().expect("a line");
    assert!(line.float.x < h.corner().x.into());
    assert_eq!(line.plenty, Plenty::Many);
    assert!(h.tug(400).is_some());
    h.reel(0);
    assert_eq!(h.owned(0, "base:raw-fish"), 3);
    h.pose(0).position = bank;
    // The water remembers.
    let (mut h, school) = h.school();
    assert!(school.stock < 0.2, "{school:?}");
    h.cast(0);
    assert_eq!(h.angler().expect("a line").plenty, Plenty::None);
    h.reel(0);
    h.leap(24. * School::REFILL_DAYS);
    h.cast(0);
    assert_eq!(h.angler().expect("a line").plenty, Plenty::Many);
}

/// A line needs water in sight, and tears with its bait when its owner walks off, takes
/// something else into the hand, takes an animal into the arms, dies or loses the water.
#[test]
fn lines_tear() {
    for case in ["puddle", "walk", "swap", "select", "arms", "death", "ice"] {
        let mut h = Harness::pond(if case == "puddle" { 8 } else { 16 });
        h.bait("base:dough", 1);
        h.cast(0);
        let line = h.angler().expect(case);
        match case {
            // Not even one fish lives in so little water.
            "puddle" => {
                assert_eq!(line.plenty, Plenty::None);
                assert_eq!(h.tug(800), None);
                continue;
            },
            "walk" => {
                h.pose(0).position = line.float + DVec3::new(13., 1., 0.);
            },
            "swap" => {
                let mut rod = h.stack("base:fishing-rod", 1);
                rod.durability = Some(7);
                h.player(0).inventory.hotbar[0] = Some(rod);
            },
            "select" => h.player(0).inventory.selected = 1,
            "arms" => {
                let look = AnimalLook {
                    species: "base:rabbit".into(),
                    sex: Sex::Male,
                    grown: true,
                };
                let world = h.server.world_mut();
                let mut players =
                    world.query_filtered::<Entity, With<PlayerInventory>>();
                let player = players.single(world).expect("a player");
                let load = Carrying { look, seconds: 9 };
                world.entity_mut(player).insert(load);
                h.pump(3);
                assert_eq!(h.angler(), None);
                // Nor does anybody begin like that.
                h.cast(0);
            },
            "death" => {
                h.survival().vitals = Vitals::builder()
                    .health(0.)
                    .satiety(100.)
                    .air(Vitals::MAX_AIR)
                    .dead(Some(DamageCause::Fall))
                    .build();
            },
            _ => h.put_up(line.float.into(), "base:lake-ice"),
        }
        h.pump(3);
        assert_eq!(h.angler(), None, "{case}");
        h.reel(0);
        assert_eq!(h.owned(0, "base:dough") + h.left(), 0, "{case}");
    }
}

/// Fish show themselves in deep water near somebody, no more of them than there are. They
/// stay in the water, hardly cost any traffic, and go when nobody is left.
#[test]
fn deep_water_shows_its_fish() {
    let mut h = Harness::flood(TestWorld::new(), 20, 3, 1);
    h.pump_until(|h| Harness::fish_in(h.server.world()).len() == 3, 200);
    // Another round of looks brings no fourth one.
    let mut turns = 0;
    let mut before = Harness::fish_in(h.server.world());
    for _ in 0..600 {
        h.pump(1);
        let now = Harness::fish_in(h.server.world());
        assert_eq!(now.len(), 3);
        turns += now.iter().filter(|it| !before.contains(it)).count();
        for (.., way) in &now {
            for step in 0..=10 {
                let at = way.at(way.seconds() * f64::from(step) / 10.);
                assert_eq!(h.code(at.into()), "water-fresh", "{way:?}");
            }
        }
        before = now;
    }
    // Three fish in half a minute, each of which turns every few seconds.
    assert!((5..60).contains(&turns), "{turns}");
    let there = Harness::fish_in(h.clients[0].world());
    assert_eq!(there.len(), 3);
    let looks = |fish: &[Shown]| {
        let mut looks: Vec<_> = fish.iter().map(|it| it.1.0).collect();
        looks.sort_unstable();
        looks
    };
    assert_eq!(looks(&there), looks(&before));
    let away = h.pose(0).position + DVec3::X * 45.;
    h.pose(0).position = away;
    h.pump(25);
    assert_eq!(Harness::fish_in(h.server.world()), []);
    assert_eq!(Harness::fish_in(h.clients[0].world()), []);
}

/// Three layers of water over one column have as many visible fish as the school has whole
/// ones.
#[test]
fn a_small_school_shows_less() {
    let mut h = Harness::flood(TestWorld::new(), 12, 3, 1);
    h.pump(300);
    assert_eq!(Harness::fish_in(h.server.world()).len(), 1);
    // Flat water hides them.
    let mut h = Harness::pond(16);
    h.pump(300);
    assert_eq!(Harness::fish_in(h.server.world()), []);
}

/// A fish that likes the bait comes to the hook and is the one that bites. Without it the
/// column has one less.
#[test]
fn a_visible_fish_takes_the_bait() {
    let mut h = Harness::flood(TestWorld::new(), 20, 3, 1);
    h.pump_until(|h| Harness::fish_in(h.server.world()).len() == 3, 200);
    let visitor = h.visitor();
    h.tempt(visitor);
    h.cast(0);
    let float = h.angler().expect("a line").float;
    h.pump(22);
    let coming = |h: &Harness| {
        let fish = Harness::fish_in(h.server.world());
        fish.into_iter().find(|it| it.2.to.distance(float) < 0.5)
    };
    let (id, look, way) = coming(&h).expect("a fish on its way");
    // Meat is nothing for the small ones, and grain nothing for the large ones.
    let bait = match h.angler().expect("a line").hook {
        Hook::Bait(bait) => h.content.items.def(bait).and_then(|it| it.bait),
        _ => None,
    };
    let rod = h.content.items.def(h.item("base:fishing-rod"));
    let Some(Gear::Rod(rod)) = rod.and_then(|it| it.gear()) else {
        panic!("no rod");
    };
    let size = FishSize::ALL.into_iter().find(|&it| rod.catch(it) == look);
    assert!(bait.expect("bait").appeal(size.expect("a fish")) > 0);
    assert!(way.seconds() < 15.);
    #[expect(clippy::cast_sign_loss, reason = "no time is negative")]
    let ticks = (way.seconds() * 20.) as usize;
    assert_eq!(h.tug(ticks + 8), Some(look));
    h.reel(0);
    let caught = h.content.items.def(look).expect("fish").code.clone();
    assert_eq!(h.owned(0, &caught), 1);
    assert!(h.praise().contains(&Feat::Fish));
    let left = Harness::fish_in(h.server.world());
    assert!(left.iter().all(|it| it.0 != id));
    // Of a little more than three there are two whole ones left to see.
    h.pump(100);
    assert_eq!(Harness::fish_in(h.server.world()).len(), 2);
    let (_, school) = h.school();
    assert!(
        (school.stock - (400. / 128. - 1.)).abs() < 0.05,
        "{school:?}"
    );
}

/// A fish that gets away has the bait, swims off, and leaves the next line alone.
#[test]
fn a_fish_gets_away_with_the_bait() {
    let mut h = Harness::flood(TestWorld::new(), 20, 3, 1);
    h.pump_until(|h| Harness::fish_in(h.server.world()).len() == 3, 200);
    let visitor = h.visitor();
    h.tempt(visitor);
    h.cast(0);
    let float = h.angler().expect("a line").float;
    let bite = h.tug(400);
    assert!(bite.is_some());
    let near = |h: &Harness, at: DVec3| {
        let fish = Harness::fish_in(h.server.world());
        fish.into_iter()
            .filter(|it| it.2.to.distance(at) < 0.5)
            .count()
    };
    assert_eq!(near(&h, float), 1);
    h.pump(23);
    assert_eq!(h.angler().expect("a line").hook, Hook::Robbed);
    assert_eq!(near(&h, float), 0);
    assert_eq!(Harness::fish_in(h.server.world()).len(), 3);
    let (_, school) = h.school();
    assert_eq!(school.stock, 400. / 128.);
}

/// A wall that somebody puts in the way of a fish keeps it from the hook, also where it has
/// come from.
#[test]
fn a_new_wall_stops_a_fish() {
    // A chest can stand in water, which goes on around it.
    let chest = ("base:water-fresh", Some("base:chest"));
    let rock = ("base:granite", None);
    for (share, (wall, inner)) in [(0.5, rock), (0., rock), (0., chest)] {
        let mut h = Harness::flood(TestWorld::new(), 20, 3, 1);
        h.pump_until(|h| Harness::fish_in(h.server.world()).len() == 3, 200);
        let visitor = h.visitor();
        h.tempt(visitor);
        h.cast(0);
        let float = h.angler().expect("a line").float;
        h.pump(22);
        let fish = Harness::fish_in(h.server.world()).into_iter();
        let mut fish = fish.map(|it| (it.0, it.2));
        let coming = fish.find(|it| it.1.to.distance(float) < 0.5);
        let (id, way) = coming.expect("a fish on its way");
        let at = BlockPos::from(way.from.lerp(way.to, share));
        let cell = h.holding(wall, inner);
        assert!(ChunkMap::set_block(h.server.world_mut(), at, cell));
        #[expect(clippy::cast_sign_loss, reason = "no time is negative")]
        let ticks = (way.seconds() * 20.) as usize;
        // Nothing else bites as early as that, and nobody comes out behind the wall.
        assert_eq!(h.tug(ticks + 8), None);
        let left = Harness::fish_in(h.server.world());
        assert!(left.iter().all(|it| it.0 != id));
    }
}

/// Two lines wait for the only fish of a pond. It never pulls at both of them.
#[test]
fn the_last_fish_takes_one_hook() {
    let save = TestWorld::with_hook(20., "medium");
    let mut h = Harness::flood(save, 12, 1, 2);
    h.cast(0);
    h.cast(1);
    let mut bites = [0; 3];
    for _ in 0..600 {
        h.pump(1);
        let world = h.server.world();
        let mut query = world.try_query::<&Angler>().expect("replicated");
        let pulls = query.iter(world).filter(|it| it.bites.is_some());
        bites[pulls.count()] += 1;
    }
    assert!(bites[1] > 100 && bites[2] == 0, "{bites:?}");
}

/// A fish that finds no way to the hook gives up after a quarter of a minute, and then one
/// bites that nobody has seen.
#[test]
fn a_wall_leaves_the_bait_to_others() {
    // Every fish likes this hook.
    let bare = json!({"speed": 12, "small": 1, "medium": 1, "large": 1});
    let junk = json!({"chance": 0, "items": {}});
    let save = TestWorld::with_rod(&[("bare", bare), ("junk", junk)]);
    let mut h = Harness::flood(save, 20, 3, 1);
    // Fish only show themselves behind the wall. In front of it the water is too flat.
    let corner = h.corner();
    for (x, z) in (15..20).flat_map(|x| (0..20).map(move |z| (x, z))) {
        for y in 1..3 {
            h.put_up(BlockPos(corner + IVec3::new(x, -y, z)), "base:granite");
        }
        if x == 15 {
            h.put_up(BlockPos(corner + IVec3::new(x, 0, z)), "base:granite");
        }
    }
    h.visitor();
    h.cast(0);
    let float = h.angler().expect("a line").float;
    assert!(float.x > f64::from(corner.x + 16));
    // One second to sink, fifteen for the fish, and at least half of one for the others.
    let ticks = h.patience();
    assert!((325..=370).contains(&ticks), "{ticks}");
    let fish = Harness::fish_in(h.server.world());
    assert!(fish.iter().all(|it| it.2.to.x < f64::from(corner.x + 15)));
    h.reel(0);
    assert!(h.praise().contains(&Feat::Fish));
    // Nobody waits for a fish that does not like the hook.
    let save = TestWorld::with_hook(12., "large");
    let mut h = Harness::flood(save, 16, 1, 1);
    h.cast(0);
    assert!(h.patience() < 60);
}

/// All water of a column has the same fish, also when most of it is below ice.
#[test]
fn ice_keeps_the_fish() {
    let mut h = Harness::pond(16);
    let corner = h.corner();
    for (x, z) in (0..16).flat_map(|x| (0..16).map(move |z| (x, z))) {
        let at = corner + IVec3::new(x, 0, z);
        h.put_up(BlockPos(at - IVec3::Y), "base:water-fresh");
        // One line of cells is open.
        if z != 3 {
            h.put_up(BlockPos(at), "base:lake-ice");
        }
    }
    h.cast(0);
    assert_eq!(h.angler().expect("a line").plenty, Plenty::Many);
    assert!(h.tug(1200).is_some());
}

/// Somebody can drain the pond while a line is in it. The fish are gone then.
#[test]
fn a_drained_pond_has_no_fish_left() {
    let save = TestWorld::with_hook(5., "medium");
    let mut h = Harness::flood(save, 16, 1, 1);
    h.cast(0);
    assert!(h.tug(1200).is_some());
    let corner = h.corner();
    for (x, z) in (0..16).flat_map(|x| (8..16).map(move |z| (x, z))) {
        h.put_up(BlockPos(corner + IVec3::new(x, 0, z)), "base:granite");
    }
    // Half of it still holds one, so one more cell makes the difference.
    h.put_up(BlockPos(corner + IVec3::new(15, 0, 0)), "base:granite");
    h.reel(0);
    // Clients hear nothing either, although something has pulled at the hook.
    assert_eq!(h.received::<LineLanded>(0), []);
    assert_eq!(h.owned(0, "base:raw-fish"), 0);
}

/// A pond that somebody has made larger does not come with fish. They need their time, also
/// if nobody has caught anything there before.
#[test]
fn a_larger_pond_has_no_more_fish() {
    let mut h = Harness::pond(16);
    h.cast(0);
    assert_eq!(h.angler().expect("a line").plenty, Plenty::Many);
    h.reel(0);
    let corner = h.corner();
    for (x, z) in (0..32).flat_map(|x| (0..32).map(move |z| (x, z))) {
        // The bank stays, because somebody stands on it.
        if x < 16 || z > 6 {
            let at = BlockPos(corner + IVec3::new(x, 0, z));
            h.put_up(at, "base:water-fresh");
        }
    }
    h.cast(0);
    assert_eq!(h.angler().expect("a line").plenty, Plenty::Few);
}

/// Print what one tick of the server costs with eight players at the water, each in a column
/// of their own, compared with the same land without any water, and how many messages the
/// fish send.
#[test]
#[ignore = "a measurement for release builds"]
fn measure_shoals() {
    for depth in [0, 4] {
        let mut h = Harness::flood(TestWorld::new(), 32, depth, 8);
        let corner = h.corner();
        for (x, z) in (-64..96).flat_map(|x| (-64..96).map(move |z| (x, z))) {
            for y in 0..depth {
                let at = BlockPos(corner + IVec3::new(x, -y, z));
                h.put_up(at, "base:water-fresh");
            }
        }
        for player in 0..8 {
            let [x, z] = [player as i32 % 3, player as i32 / 3];
            let at = corner + IVec3::new(x * 32 - 16, 1, z * 32 - 16);
            h.face(player, at.as_dvec3(), 0.);
            h.player(player).mode = GameMode::Creative;
            h.pose(player).pitch = -0.5;
        }
        h.pump(200);
        for player in 0..8 {
            h.cast(player);
        }
        let mut before = Harness::fish_in(h.server.world());
        let count = before.len();
        let mut turns = 0;
        let mut ticks: Vec<_> = (0..1200)
            .map(|_| {
                h.clients.iter_mut().for_each(App::update);
                let start = Instant::now();
                h.server.update();
                let took = start.elapsed();
                let now = Harness::fish_in(h.server.world());
                turns += now.iter().filter(|it| !before.contains(it)).count();
                before = now;
                took
            })
            .collect();
        ticks.sort_unstable();
        eprintln!(
            "depth {depth}: {count} fish, median {:?}, 99% {:?}, most {:?}, \
             {:.1} courses per second",
            ticks[600],
            ticks[1188],
            ticks[1199],
            turns as f64 / 60.
        );
    }
}
