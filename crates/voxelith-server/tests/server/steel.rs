//! Bake steel and coke in a furnace of refractory bricks, harden it in water, and let the wind
//! crush stones.
use bevy::{math::DVec3, prelude::*};
use voxelith_core::{
    Barrel, BlockId, BlockPos, CHUNK_SIZE, CellNote, CellState, Chunk,
    ChunkPos, ClickButton, Feat, FireState, GameMode, HeldSlot, Hot,
    InventoryAction, ItemStack, Quality, Retort, RetortDef, SlotRef, Temper,
};
use voxelith_protocol::{
    ChunkData, EngineState, FirePit, ForgeWork, Interact, MiningTarget, Noise,
    PROTOCOL_VERSION, WorldNoise,
};
use voxelith_server::ChunkMap;

use super::harness::{Damaged, Harness};

impl Harness {
    /// Stand in front of a whole furnace with its door open, with tongs in the off-hand.
    fn steelworks(grade: u8) -> (Self, BlockPos) {
        let mut h = Self::yard(1);
        let grate = h.near(-3, 0, 0);
        h.brick_up(grate, grade);
        let tongs = h.stack("base:wooden-tongs", 1);
        h.player(0).inventory.offhand = Some(tongs);
        (h, grate)
    }

    /// Build the furnace around a grate, with its door to the east.
    fn brick_up(&mut self, grate: BlockPos, grade: u8) {
        self.set(grate, self.id("base:fire-grate").into());
        self.set(Self::casket(grate), self.id("base:casket").into());
        let brick = self.id(&format!("base:refractory-bricks-{grade}"));
        let door = Self::doorstep(grate);
        for at in RetortDef::walls_around(grate) {
            if at.0.with_y(0) != door.0.with_y(0) || at.0.y > door.0.y + 1 {
                self.set(at, brick.into());
            }
        }
        self.stamp(door, self.id("base:furnace-door-open-east"));
        let above = BlockPos(door.0 + IVec3::Y);
        self.stamp(above, self.id("base:furnace-door-open-upper-east"));
    }

    /// Build the furnace around a grate at the edge of two columns, and stand before its door.
    fn brick_up_at_a_corner(&mut self, grade: u8) -> BlockPos {
        let feet = self.near(0, 0, 0).0;
        let edge = |at: i32| at - at.rem_euclid(CHUNK_SIZE);
        let grate = BlockPos(IVec3::new(edge(feet.x), feet.y, edge(feet.z)));
        let floor = self.id("base:granite");
        for (x, z) in (-1..=4).flat_map(|x| (-1..=1).map(move |z| (x, z))) {
            self.stamp(BlockPos(grate.0 + IVec3::new(x, -1, z)), floor);
        }
        self.brick_up(grate, grade);
        self.move_player(grate.0.as_dvec3() + DVec3::new(3.5, 0., 0.5));
        grate
    }

    /// Take the whole column of a cell out of memory.
    fn shelve(&mut self, pos: BlockPos) -> Vec<(ChunkPos, Chunk)> {
        let mut chunks = self.server.world_mut().resource_mut::<ChunkMap>();
        let layers = ChunkPos::column_layers(pos.column());
        let layers = layers.filter_map(|it| Some((it, chunks.0.remove(&it)?)));
        layers.collect()
    }

    /// Bring back what was out of memory.
    fn unshelve(&mut self, away: Vec<(ChunkPos, Chunk)>) {
        let mut chunks = self.server.world_mut().resource_mut::<ChunkMap>();
        chunks.0.extend(away);
    }

    /// Count the cracked bricks around a grate.
    fn cracked_around(&self, grate: BlockPos) -> usize {
        let cracked = self.id("base:refractory-bricks-cracked");
        let walls = RetortDef::walls_around(grate);
        walls.filter(|&at| self.block(at) == cracked).count()
    }

    /// Name the cell of the casket.
    fn casket(grate: BlockPos) -> BlockPos {
        BlockPos(grate.0 + IVec3::Y)
    }

    /// Name the lower cell of the door.
    fn doorstep(grate: BlockPos) -> BlockPos {
        BlockPos(grate.0 + IVec3::X)
    }

    /// Open or shut the door.
    fn swing(&mut self, grate: BlockPos) {
        self.player(0).inventory.hotbar[0] = None;
        self.interact(0, Self::doorstep(grate), Self::MAIN);
        self.pump(2);
    }

    /// Look into a furnace.
    fn retort(&self, grate: BlockPos) -> Retort {
        match self.layer(grate).fires.get(&grate.local()) {
            Some(FireState::Retort(inside)) => Some(*inside),
            _ => None,
        }
        .expect("a furnace")
    }

    /// Change what a furnace remembers.
    fn set_retort(&mut self, grate: BlockPos, inside: Retort) {
        let fires = &mut self.layer_mut(grate).fires;
        fires.insert(grate.local(), FireState::Retort(inside));
    }

    /// See the same furnace as a client.
    fn retort_seen(&mut self, grate: BlockPos) -> Option<Retort> {
        let world = self.clients.first_mut().expect("a client").world_mut();
        let mut pits = world.query::<&FirePit>();
        let mut pits = pits.iter(world);
        pits.find(|pit| pit.pos == grate).and_then(|pit| pit.retort)
    }

    /// See a forge as a client.
    fn forge_seen(&mut self, forge: BlockPos) -> ForgeWork {
        let world = self.clients.first_mut().expect("a client").world_mut();
        let mut pits = world.query::<&FirePit>();
        let pit = pits.iter(world).find(|pit| pit.pos == forge);
        pit.and_then(|pit| pit.forge).expect("a forge")
    }

    /// Click with an empty hand while crouching.
    fn pry(&mut self, pos: BlockPos) {
        self.player(0).inventory.hotbar[0] = None;
        let click = Interact::builder()
            .pos(pos)
            .slot(Self::MAIN)
            .careful(true)
            .expected_item(None);
        self.send(0, click.build());
        self.pump(2);
    }

    /// Fill, close and light a casket, and shut the door.
    fn bake(&mut self, grate: BlockPos, count: u16) {
        let casket = Self::casket(grate);
        assert_eq!(self.click_with(casket, "base:iron-ingot", count), 0);
        assert_eq!(self.click_with(casket, "base:charcoal", count), 0);
        assert_eq!(self.click_with(casket, "base:fire-clay", 2), 1);
        self.click_with(grate, "base:coal", 7);
        self.click_with(grate, "base:torch", 1);
        assert_eq!(self.code(grate), "fire-grate-lit");
        self.swing(grate);
    }

    /// Make a stack of forged heads of so many degrees.
    fn heads(&self, count: u16, quality: Quality) -> ItemStack {
        ItemStack {
            hot: Some(Hot::new(900, self.hours())),
            quality,
            ..self.stack("base:steel-pickaxe-head", count)
        }
    }

    /// Dip a stack into the water of a cell, and tell how many pieces are still whole.
    fn dip(&mut self, water: BlockPos, stack: ItemStack) -> Option<ItemStack> {
        self.player(0).inventory.hotbar[0] = Some(stack);
        self.interact(0, water, Self::MAIN);
        self.pump(2);
        self.player(0).inventory.hotbar[0].take()
    }

    /// Put a barrel with so many liters of water beside the player.
    fn trough(&mut self) -> BlockPos {
        let pos = self.near(2, 0, 0);
        self.set(pos, self.id("base:barrel").into());
        let liquid = Some(self.stack("base:liquid-water", 10));
        let barrel = Barrel::builder().liquid(liquid).build();
        let note = Some(CellNote::Barrel(barrel));
        self.layer_mut(pos).set_note(pos.local(), note);
        pos
    }
}

/// Iron, charcoal and clay go into the casket, coal onto the grate, and after five days with
/// coal for each of them there is steel.
#[test]
fn a_furnace_makes_steel() {
    let (mut h, grate) = Harness::steelworks(3);
    let casket = Harness::casket(grate);
    // Nothing goes in but what belongs there, and an open casket does not burn.
    assert_eq!(h.click_with(casket, "base:copper-ingot", 5), 5);
    assert_eq!(h.click_with(casket, "base:iron-ingot", 16), 0);
    assert_eq!(h.click_with(casket, "base:fire-clay", 1), 1);
    assert_eq!(h.click_with(casket, "base:charcoal", 20), 4);
    assert_eq!(h.click_with(grate, "base:coal", 64), 57);
    h.click_with(grate, "base:torch", 1);
    assert_eq!(h.code(grate), "fire-grate");
    // An empty hand gets everything back that is in the casket.
    let whole = h.grab(casket).unwrap();
    assert_eq!(whole, h.stack("base:iron-ingot", 16));
    assert_eq!(h.owned(0, "base:charcoal"), 16);
    h.set_retort(grate, Retort::builder().build());
    h.bake(grate, 16);
    assert_eq!(h.code(Harness::doorstep(grate)), "furnace-door-east");
    // Nobody reaches through a door that is shut.
    assert_eq!(h.click_with(grate, "base:coal", 1), 1);
    for day in 0..5 {
        h.pass(24.);
        let inside = h.retort(grate);
        let baked = f64::from(day + 1) * 24.;
        if day < 4 {
            assert!((inside.baked - baked).abs() < 0.6, "{}", inside.baked);
            let shown = h.retort_seen(grate).unwrap();
            assert!((shown.baked - inside.baked).abs() < 0.1);
        }
        h.swing(grate);
        h.click_with(grate, "base:coal", 6);
        assert_eq!(h.click_with(casket, "base:iron-ingot", 1), 1);
        h.swing(grate);
    }
    h.pass(1.);
    h.swing(grate);
    let steel = h.stack("base:blister-steel", 16);
    assert_eq!(h.retort(grate).goods, Some(steel));
    // It glows for as long as the fire burns, so bare hands leave it in there.
    let tongs = h.player(0).inventory.offhand.take();
    assert_eq!(h.grab(casket), None);
    h.player(0).inventory.offhand = tongs;
    assert!(!h.deeds().feats.contains(&Feat::Bake));
    let taken = h.grab(casket).unwrap();
    assert_eq!((taken.item, taken.count), (steel.item, 16));
    assert!(taken.degrees(h.hours()) > 900.);
    assert!(h.deeds().feats.contains(&Feat::Bake));
    assert!(h.retort(grate).goods.is_none() && !h.retort(grate).sealed);
}

/// While the door is open or a wall is missing, the coal burns for nothing. That also holds for
/// the time after somebody has left.
#[test]
fn heat_escapes_through_any_gap() {
    let (mut h, grate) = Harness::steelworks(1);
    // Without a single brick nobody lights it.
    let gap = BlockPos(grate.0 + IVec3::new(-1, 2, -1));
    h.set(gap, BlockId::AIR.into());
    let casket = Harness::casket(grate);
    h.click_with(casket, "base:iron-ingot", 4);
    h.click_with(casket, "base:charcoal", 4);
    h.click_with(casket, "base:fire-clay", 1);
    h.click_with(grate, "base:coal", 7);
    h.click_with(grate, "base:torch", 1);
    assert_eq!(h.code(grate), "fire-grate");
    h.set(gap, h.id("base:refractory-bricks-2").into());
    h.click_with(grate, "base:torch", 1);
    assert_eq!(h.code(grate), "fire-grate-lit");
    assert!(!h.retort(grate).whole, "the door is open");
    h.pass(3.);
    assert_eq!(h.retort(grate).baked, 0.);
    h.swing(grate);
    assert!(h.retort(grate).whole);
    h.pass(3.);
    let baked = h.retort(grate).baked;
    assert!((2.5..3.5).contains(&baked), "{baked}");
    // The change counts at once, so that nobody saves the wrong state.
    h.set(gap, BlockId::AIR.into());
    assert!(!h.retort(grate).whole);
    let mut h = h.restart();
    h.pass(4.);
    let inside = h.retort(grate);
    assert!((inside.baked - baked).abs() < 0.2, "{}", inside.baked);
    assert!(inside.fuel_hours < 19., "{}", inside.fuel_hours);
    h.set(gap, h.id("base:refractory-bricks-1").into());
    assert!(h.retort(grate).whole);
}

/// The casket opens too early only for whoever crouches, and a fire that goes out takes
/// nothing with it.
#[test]
fn an_early_look_costs_the_time() {
    let (mut h, grate) = Harness::steelworks(3);
    let casket = Harness::casket(grate);
    h.bake(grate, 3);
    h.pass(40.);
    assert_eq!(h.code(grate), "fire-grate");
    let baked = h.retort(grate).baked;
    assert!((27.5..=28.).contains(&baked), "{baked}");
    h.swing(grate);
    assert_eq!(h.grab(casket), None);
    h.click_with(grate, "base:charcoal", 1);
    h.click_with(grate, "base:torch", 1);
    assert_eq!(h.code(grate), "fire-grate-lit");
    assert!(h.retort(grate).baked >= baked);
    h.pry(casket);
    let inside = h.retort(grate);
    assert!(inside.goods.is_none() && inside.baked == 0. && !inside.sealed);
    assert_eq!(h.owned(0, "base:iron-ingot"), 3);
    assert_eq!(h.owned(0, "base:charcoal"), 3);
}

/// Whoever breaks the casket or the grate gets back what is in there.
#[test]
fn a_broken_casket_spills_its_iron() {
    for (part, grate_left) in [(IVec3::Y, true), (IVec3::ZERO, false)] {
        let (mut h, grate) = Harness::steelworks(1);
        h.bake(grate, 5);
        h.swing(grate);
        h.pass(1.);
        h.in_hand(0, "base:iron-pickaxe", 1);
        h.break_down(BlockPos(grate.0 + part));
        let spilled = h.spilled();
        for piece in [
            ("base:iron-ingot", 5),
            ("base:charcoal", 5),
            ("base:casket", 1),
        ] {
            assert!(spilled.contains(&piece), "{piece:?} of {spilled:?}");
        }
        if grate_left {
            let inside = h.retort(grate);
            assert!(inside.goods.is_none() && !inside.sealed);
        }
    }
}

/// Walls crack as often as their grade says, each block by itself, and only as often as there
/// was a long firing. A cracked one is a gap.
#[test]
fn walls_crack_as_often_as_they_should() {
    // The best bricks take more firings to see one break. The chances of a test are the same in
    // every run.
    for (grade, nominal, rounds, least, most) in [
        (1, 0.1, 90, 0.08, 0.12),
        (2, 0.05, 90, 0.035, 0.065),
        (3, 0.001, 300, 0.0003, 0.002),
    ] {
        let (mut h, grate) = Harness::steelworks(grade);
        h.survival();
        let def = h.content.fire.unwrap().retort.unwrap();
        let wall = def.walls[usize::from(grade) - 1].unwrap();
        assert_eq!(wall.breaks, nominal);
        let brick = h.id(&format!("base:refractory-bricks-{grade}"));
        let cracked = h.id("base:refractory-bricks-cracked");
        let walls: Vec<_> = RetortDef::walls_around(grate)
            .filter(|&at| h.block(at) == brick)
            .collect();
        assert_eq!(walls.len(), 23);
        let mut broken = 0;
        for _ in 0..rounds {
            let worn = Retort::builder().worn(1.).build();
            h.set_retort(grate, worn);
            // A game minute takes two seconds.
            h.pump(Harness::ticks(std::time::Duration::from_millis(2100)));
            assert_eq!(h.retort(grate).worn, 0.);
            for &at in &walls {
                if h.block(at) == cracked {
                    broken += 1;
                    h.stamp(at, CellState::from(brick));
                }
            }
        }
        let share = f64::from(broken) / f64::from(rounds * 23);
        println!("takes grade {grade}: {broken} of {}", rounds * 23);
        assert!((least..=most).contains(&share), "grade {grade}: {share}");
    }
}

/// Heads crack in the water as often as the handbook says, and what is left is as good as it
/// says. Water from a lake and from a barrel does the same.
#[test]
fn quenching_keeps_its_odds() {
    let (mut h, _) = Harness::foundry();
    let barrel = h.trough();
    let lake = h.near(0, 0, 3);
    h.stamp(lake, h.id("base:water-fresh"));
    let mut quality = Quality::Forged;
    for (dips, risk) in [(1, 0.05), (2, 0.1), (3, 0.15)] {
        let (mut whole, mut all) = (0, 0);
        let mut last = quality;
        for round in 0..60 {
            let heads = h.heads(64, quality);
            let water = if round % 2 == 0 { barrel } else { lake };
            let left = h.dip(water, heads).expect("some of them");
            assert_eq!(left.hot, None);
            whole += u32::from(left.count);
            all += 64;
            last = left.quality;
            // Half of the metal of every other one comes back.
            let shards = h.owned(0, "base:steel-bits");
            assert_eq!(shards, (64 - left.count) * 10);
            h.player(0).inventory.backpack.fill(None);
            h.player(0).inventory.hotbar.fill(None);
        }
        let cracked = 1. - f64::from(whole) / f64::from(all);
        println!("takes dip {dips}: {cracked:.4} of {all}");
        // Three standard deviations of so many rolls are less than this.
        assert!((cracked - risk).abs() < 0.02, "dip {dips}: {cracked}");
        assert_eq!(last.temper().unwrap().dips(), dips);
        quality = last;
    }
    // Among so many heads there was always one that cracked, but not among a few. Everybody
    // hears where that was.
    assert!(h.heard(Noise::Crack) > 0);
    let noises = h.received::<WorldNoise>(0).iter();
    let mut cracks = noises.filter(|it| it.noise == Noise::Crack);
    assert!(
        cracks.all(|it| {
            [barrel, lake].contains(&BlockPos::from(it.position))
        })
    );
    for _ in 0..40 {
        let one = h.heads(1, Quality::Forged);
        h.dip(lake, one);
    }
    // Nearly all of those stay whole, and each of them hisses.
    assert!(h.heard(Noise::Quench) > 20);
    assert!(h.deeds().feats.contains(&Feat::Quench));
    let barrel = *h.layer(barrel).barrel(barrel.local()).unwrap();
    assert_eq!(barrel.liters(), 10, "dipping takes no water away");
    // A fourth time does nothing, and neither does a cold head.
    let full = h.heads(1, quality);
    assert_eq!(h.dip(lake, full), Some(full));
    let cold = h.stack("base:steel-pickaxe-head", 1);
    let cold = cold.of_quality(Quality::Forged, &h.content);
    assert_eq!(h.dip(lake, cold), Some(cold));
}

/// A hardened head that somebody takes out of the coals of lignite is tempered as soon as it is
/// cold, wherever that is.
#[test]
fn still_coals_temper_a_head() {
    let (mut h, forge) = Harness::foundry();
    let once = Temper::builder().tough(1).stress(1).build();
    let head = ItemStack {
        quality: Quality::Fine(once),
        ..h.stack("base:steel-pickaxe-head", 1)
    };
    h.click_with(forge, "base:lignite", 1);
    h.click_with(forge, "base:lignite", 1);
    h.player(0).inventory.hotbar[0] = Some(head);
    h.interact(0, forge, HeldSlot::Hotbar(0));
    h.pump(2);
    assert!(
        h.player(0).inventory.hotbar[0].is_none(),
        "it is in the coals"
    );
    h.click_with(forge, "base:torch", 1);
    h.pass(0.75);
    assert_eq!(h.coals(forge).heat, 600.);
    let taken = h.grab(forge).unwrap();
    assert_eq!(taken.quality, Quality::Fine(once));
    h.player(0).inventory.hotbar[0] = Some(taken);
    h.pass(1.25);
    let cold = h.player(0).inventory.hotbar[0].unwrap();
    let eased = Temper { stress: 0, ..once };
    assert_eq!((cold.quality, cold.hot), (Quality::Fine(eased), None));
}

/// The wind breaks stones into powder, but only those for which the caps are hard enough.
#[test]
fn the_wind_crushes_stones() {
    let mut h = Harness::windy();
    h.player(0).mode = GameMode::Survival;
    let y = 30;
    h.rig(&[
        ([0, y, 1], "windmill-rotor-8"),
        ([0, y, 0], "large-gear"),
        ([2, y, 0], "pinion"),
        ([2, y, -1], "iron-crusher-east"),
        ([2, y, -2], "steel-crusher-east"),
    ]);
    let [iron, steel] = [-1, -2].map(|z| h.aloft([2, y, z]));
    for crusher in [iron, steel] {
        h.charge(crusher, 0, "chunk-ilmenite", 6);
        h.charge(crusher, 1, "chunk-olivine", 5);
        h.charge(crusher, 2, "chunk-hematite-rich", 2);
    }
    h.wait(30.);
    for (crusher, ilmenite) in [(iron, 0), (steel, 6)] {
        assert_eq!(h.holds(crusher, "olivine-powder"), 5);
        assert_eq!(h.holds(crusher, "iron-nugget"), 12);
        assert_eq!(h.holds(crusher, "ilmenite-powder"), ilmenite);
        assert_eq!(h.holds(crusher, "chunk-ilmenite"), 6 - ilmenite);
    }
    let seen = h.turning();
    let idle = seen.engines.iter().find(|it| it.pos == iron).unwrap();
    assert_eq!(idle.state, EngineState::Idle);
    assert!(h.praise().contains(&Feat::Crush));
}

/// Nobody dips a head into water behind a wall.
#[test]
fn walls_hide_the_water() {
    let (mut h, _) = Harness::foundry();
    let lake = h.near(0, 0, 3);
    h.stamp(lake, h.id("base:water-fresh"));
    let heads = h.heads(4, Quality::Forged);
    for (x, y) in (-1..=1).flat_map(|x| (0..=2).map(move |y| (x, y))) {
        let at = h.near(x, y, 1);
        h.stamp(at, h.id("base:granite"));
    }
    assert_eq!(h.dip(lake, heads), Some(heads));
    for (x, y) in (-1..=1).flat_map(|x| (0..=2).map(move |y| (x, y))) {
        let at = h.near(x, y, 1);
        h.stamp(at, BlockId::AIR);
    }
    assert_ne!(h.dip(lake, heads), Some(heads));
    // A pond in the ground is no harder to reach, however near its shore.
    for z in 2..=4 {
        let pond = h.near(0, -1, z);
        h.stamp(pond, h.id("base:water-fresh"));
        assert_ne!(h.dip(pond, heads), Some(heads), "{z} blocks ahead");
        h.stamp(pond, h.id("base:granite"));
    }
    // A rock on the water leaves its side in sight.
    let (pool, rock) = (h.near(0, 0, 3), h.near(0, 1, 3));
    h.stamp(pool, h.id("base:water-fresh"));
    h.stamp(rock, h.id("base:granite"));
    let side = pool.0.as_dvec3() + DVec3::new(0.5, 0.4, 0.);
    let eye = h.pose(0).eye();
    let look = (side - eye).normalize();
    let mut pose = h.pose(0);
    pose.yaw = (-look.x).atan2(-look.z) as f32;
    pose.pitch = look.y.asin() as f32;
    assert_ne!(h.dip(pool, heads), Some(heads));
}

/// A gap that somebody makes while a part of the furnace is out of memory counts at once.
#[test]
fn a_gap_counts_beside_missing_chunks() {
    for breaks in [false, true] {
        let mut h = Harness::yard(1);
        let grate = h.brick_up_at_a_corner(3);
        h.bake(grate, 3);
        assert!(h.retort(grate).whole);
        let corner = BlockPos(grate.0 - IVec3::X - IVec3::Z).chunk();
        assert_ne!(grate.chunk(), corner);
        let mut chunks = h.server.world_mut().resource_mut::<ChunkMap>();
        let away = chunks.0.remove(&corner).unwrap();
        if breaks {
            let gap = BlockPos(grate.0 + IVec3::new(0, 2, 1));
            let world = h.server.world_mut();
            assert!(ChunkMap::set_block(world, gap, BlockId::AIR));
        } else {
            h.swing(grate);
        }
        let inside = h.retort(grate);
        h.wait(4.2);
        assert!(!inside.whole);
        assert_eq!(h.retort(grate).baked, inside.baked);
        let mut chunks = h.server.world_mut().resource_mut::<ChunkMap>();
        chunks.0.insert(corner, away);
    }
}

/// A furnace whose casket is gone from the save bakes nothing for the time that nobody saw.
#[test]
fn a_save_without_a_casket_stays_cold() {
    let mut h = Harness::yard(1);
    let grate = h.near(-3, 0, 2);
    h.brick_up(grate, 3);
    h.move_player(grate.0.as_dvec3() + DVec3::new(3.5, 0., 0.5));
    h.bake(grate, 3);
    let inside = Retort {
        baked: 119.,
        ..h.retort(grate)
    };
    h.set_retort(grate, inside);
    let casket = Harness::casket(grate);
    let mut chunk = h.layer(grate).clone();
    chunk.set_edited(casket.local(), BlockId::AIR);
    chunk.saved_time = h.hours();
    h.save.write_chunk(grate.chunk(), &chunk, &h.content);
    let later = chunk.saved_time + 3.;
    let h = h.reopen_at(later);
    assert_eq!(h.retort(grate).goods, inside.goods);
    assert!(!h.retort(grate).whole);
}

/// The heat takes its bricks in the moment in which the steel is done, so nobody is quicker.
#[test]
fn nobody_outruns_the_heat() {
    let (mut h, grate) = Harness::steelworks(1);
    h.bake(grate, 3);
    let inside = Retort {
        baked: 119.9999,
        // So many firings leave no brick of the first grade.
        worn: 10.,
        ..h.retort(grate)
    };
    h.set_retort(grate, inside);
    h.pump(2);
    let steel = h.stack("base:blister-steel", 3);
    assert_eq!(h.retort(grate).goods, Some(steel));
    assert_eq!(h.retort(grate).worn, 0.);
    let cracked = h.id("base:refractory-bricks-cracked");
    let walls = RetortDef::walls_around(grate);
    assert_eq!(walls.filter(|&at| h.block(at) == cracked).count(), 23);
}

/// Warm ingots lie together with cold ones, because the furnace heats them all anew.
#[test]
fn warm_ingots_join_cold_ones() {
    let (mut h, grate) = Harness::steelworks(1);
    let casket = Harness::casket(grate);
    let warm = h.glowing("base:iron-ingot", 2, 900);
    h.player(0).inventory.hotbar[0] = Some(warm);
    h.interact(0, casket, Harness::MAIN);
    h.pump(2);
    assert_eq!(h.click_with(casket, "base:iron-ingot", 3), 0);
    let warm = h.glowing("base:iron-ingot", 1, 700);
    h.player(0).inventory.hotbar[0] = Some(warm);
    h.interact(0, casket, Harness::MAIN);
    h.pump(2);
    let all = h.stack("base:iron-ingot", 6);
    assert_eq!(h.retort(grate).goods, Some(all));
}

/// A head that has gone cold a moment ago is tempered before somebody uses it, whether with a
/// handle or in the coals.
#[test]
fn cold_heads_count_at_once() {
    let once = Temper::builder().hard(1).stress(1).build();
    let eased = Quality::Fine(Temper { stress: 0, ..once });
    let minute = |h: &Harness| h.hours() * 60.;
    for handle in [false, true] {
        let (mut h, forge) = Harness::foundry();
        h.run_until(|h| minute(h).fract() < 0.05, 100);
        // It is cold a quarter of a minute later, long before anybody looks into the bags.
        let start = (minute(&h).floor() + 0.25 - 58.) / 60.;
        let head = ItemStack {
            quality: Quality::Fine(once),
            hot: Some(Hot::new(600, start)),
            ..h.stack("base:steel-pickaxe-head", 1)
        };
        let end = minute(&h).floor() + 0.35;
        let stick = h.stack("base:stick", 1);
        let mut player = h.player(0);
        if handle {
            player.inventory.craft[0] = Some(head);
            player.inventory.craft[3] = Some(stick);
        } else {
            player.inventory.hotbar[0] = Some(head);
        }
        h.run_until(|h| minute(h) >= end, 100);
        let quality = if handle {
            h.act(InventoryAction::Click {
                slot: SlotRef::CraftOutput,
                button: ClickButton::Left,
                shift: false,
            });
            let tool = h.player(0).inventory.cursor.take();
            tool.expect("a pickaxe").quality
        } else {
            h.interact(0, forge, Harness::MAIN);
            h.pump(2);
            assert_eq!(h.player(0).inventory.hotbar[0], None);
            // Not only as soon as somebody takes it out again.
            h.coals(forge).work.expect("the same head").quality
        };
        assert_eq!(quality, eased, "with a handle: {handle}");
    }
}

/// Bricks that were out of memory while the steel got done have stood the same heat, in the
/// moment in which they are back. Until then nobody takes a part of the furnace away or changes
/// a brick for another, or it would not be those that stood it.
#[test]
fn late_walls_have_stood_the_heat() {
    let mut h = Harness::yard(1);
    let grate = h.brick_up_at_a_corner(1);
    h.bake(grate, 3);
    h.swing(grate);
    let away = h.shelve(BlockPos(grate.0 - IVec3::X - IVec3::Z));
    let inside = Retort {
        worn: 10.,
        goods: Some(h.stack("base:blister-steel", 3)),
        ..h.retort(grate)
    };
    h.set_retort(grate, inside);
    let brick = BlockPos(grate.0 + IVec3::new(1, 0, 1));
    let floor = BlockPos(grate.0 - IVec3::Y);
    h.survival();
    for part in [grate, Harness::casket(grate), brick, floor] {
        let before = h.block(part);
        h.in_hand(0, "base:steel-pickaxe", 1);
        // Any of them breaks within two seconds otherwise.
        h.send(0, MiningTarget::from(Some(part)));
        h.pump(Harness::ticks(std::time::Duration::from_secs(4)));
        h.send(0, MiningTarget::from(None));
        assert_eq!(h.block(part), before, "{part:?}");
    }
    // The steel itself waits for nothing.
    let tongs = h.stack("base:wooden-tongs", 1);
    h.player(0).inventory.offhand = Some(tongs);
    assert_eq!(h.grab(Harness::casket(grate)).unwrap().count, 3);
    // Whoever keeps at it does not have to begin again.
    h.in_hand(0, "base:steel-pickaxe", 1);
    h.send(0, MiningTarget::from(Some(grate)));
    h.pump(Harness::ticks(std::time::Duration::from_secs(2)));
    assert_eq!(h.code(grate), "fire-grate-lit");
    h.unshelve(away);
    h.pump(2);
    assert_eq!(h.cracked_around(grate), 23);
    assert_eq!(h.block(grate), BlockId::AIR);
}

/// A grate that falls because it loses its hold takes nothing back of what its walls have
/// stood.
#[test]
fn a_falling_grate_saves_no_walls() {
    for whole in [true, false] {
        let mut h = Harness::yard(1);
        let grate = h.brick_up_at_a_corner(1);
        let away = if whole {
            Vec::new()
        } else {
            h.shelve(BlockPos(grate.0 - IVec3::X - IVec3::Z))
        };
        let worn = Retort::builder().worn(10.).build();
        h.set_retort(grate, worn);
        h.set(BlockPos(grate.0 - IVec3::Y), BlockId::AIR.into());
        assert_ne!(h.block(grate), h.id("base:fire-grate"));
        // Neither does the next minute forget it.
        h.wait(2.5);
        h.unshelve(away);
        h.pump(2);
        assert_eq!(h.cracked_around(grate), 23, "all loaded: {whole}");
    }
}

/// Bricks that load before their grate do not come away before it either, or others could take
/// their place.
#[test]
fn bricks_wait_for_their_grate() {
    let mut h = Harness::yard(1);
    let grate = h.brick_up_at_a_corner(1);
    let brick = BlockPos(grate.0 + IVec3::new(-1, 0, 1));
    assert_ne!(brick.column(), grate.column());
    h.survival();
    h.move_player(brick.0.as_dvec3() + DVec3::new(-2.5, 0., 0.5));
    h.set_retort(grate, Retort::builder().worn(10.).build());
    let away = h.shelve(grate);
    h.in_hand(0, "base:steel-pickaxe", 1);
    h.send(0, MiningTarget::from(Some(brick)));
    h.pump(Harness::ticks(std::time::Duration::from_secs(4)));
    assert_eq!(h.code(brick), "refractory-bricks-1");
    h.unshelve(away);
    // The next minute finds it. Until then the brick stays where it is.
    h.wait(2.5);
    assert_eq!(h.cracked_around(grate), 23);
}

/// While a furnace waits for a part of itself, its bricks stay, and everything beside it may go.
#[test]
fn a_waiting_furnace_holds_only_its_own() {
    let mut h = Harness::yard(1);
    let grate = h.brick_up_at_a_corner(1);
    let brick = BlockPos(grate.0 + IVec3::new(1, 0, 1));
    let beside = BlockPos(brick.0 + IVec3::X);
    h.stamp(beside, h.id("base:granite"));
    h.survival();
    h.move_player(beside.0.as_dvec3() + DVec3::new(2.5, 0., 0.5));
    let away = h.shelve(BlockPos(grate.0 - IVec3::X - IVec3::Z));
    h.set_retort(grate, Retort::builder().worn(0.1).build());
    h.in_hand(0, "base:steel-pickaxe", 1);
    for at in [beside, brick] {
        h.send(0, MiningTarget::from(Some(at)));
        h.pump(Harness::ticks(std::time::Duration::from_secs(4)));
    }
    assert_eq!(h.code(beside), "air");
    assert_eq!(h.code(brick), "refractory-bricks-1");
    h.unshelve(away);
}

/// A helve hammer with an iron anvil makes steel, and that alone counts.
#[test]
fn the_wind_hammers_steel() {
    let mut h = Harness::windy();
    h.rig(&[
        ([0, 12, 1], "windmill-rotor-8"),
        ([0, 12, 0], "axle"),
        ([0, 12, -1], "angle-gear"),
        ([1, 12, -1], "helve-hammer"),
        ([1, 12, -2], "iron-anvil"),
    ]);
    let anvil = h.aloft([1, 12, -2]);
    h.player(0).mode = GameMode::Survival;
    h.wait(8.);
    // As hot as it comes out of the casket, so nobody needs any bellows.
    let bloom = h.glowing("base:blister-steel", 1, 950);
    let note = Some(CellNote::Anvil(bloom));
    h.layer_mut(anvil).set_note(anvil.local(), note);
    h.wait(30.);
    assert_eq!(h.on_anvil(anvil), None);
    let ingots = h.lying("base:steel-ingot") + h.owned(0, "base:steel-ingot");
    assert_eq!(ingots, 1);
    let praise = h.praise();
    assert!(praise.contains(&Feat::Steel) && !praise.contains(&Feat::Helve));
}

/// In dead coals only heads lie together that are equally good by now.
#[test]
fn dead_coals_sort_their_heads() {
    let once = Temper::builder().hard(1).stress(1).build();
    for (stress, all) in [(0, 2), (1, 1)] {
        let (mut h, forge) = Harness::foundry();
        let first = ItemStack {
            quality: Quality::Fine(once),
            ..h.glowing("base:steel-pickaxe-head", 1, 600)
        };
        h.player(0).inventory.hotbar[0] = Some(first);
        h.interact(0, forge, Harness::MAIN);
        h.pump(2);
        let work = h.coals(forge).work.expect("a hot head");
        assert_eq!(work.quality, Quality::Fine(once));
        let seen = h.forge_seen(forge);
        assert_eq!((seen.dips, seen.eases), (false, true));
        // Both have gone cold when the other one comes, which was warm before or never was.
        h.pass(1.25);
        let warm = Hot::new(600, h.hours() - 1.2);
        let other = ItemStack {
            quality: Quality::Fine(once),
            hot: (stress == 0).then_some(warm),
            ..first
        };
        h.player(0).inventory.hotbar[0] = Some(other);
        h.interact(0, forge, Harness::MAIN);
        h.pump(2);
        let left = h.player(0).inventory.hotbar[0];
        assert_eq!(left.is_none(), all == 2, "stress {stress}");
        let work = h.coals(forge).work.unwrap();
        assert_eq!(work.count, all);
        assert_eq!(work.quality.temper().unwrap().stress, 0);
    }
}

/// Dead coals are as still as the air.
#[test]
fn a_dead_forge_tempers_a_head() {
    let (mut h, forge) = Harness::foundry();
    let once = Temper::builder().hard(1).stress(1).build();
    let head = ItemStack {
        quality: Quality::Fine(once),
        ..h.glowing("base:steel-pickaxe-head", 1, 600)
    };
    h.player(0).inventory.hotbar[0] = Some(head);
    h.interact(0, forge, Harness::MAIN);
    h.pump(2);
    h.pass(1.25);
    let taken = h.grab(forge).unwrap();
    let eased = Quality::Fine(Temper { stress: 0, ..once });
    assert_eq!((taken.quality, taken.hot), (eased, None));
    // Everybody sees when a head is ready for the water.
    let head = h.heads(1, Quality::Forged);
    h.player(0).inventory.hotbar[0] = Some(head);
    h.interact(0, forge, Harness::MAIN);
    h.pump(2);
    let seen = h.forge_seen(forge);
    assert_eq!((seen.dips, seen.eases), (true, false));
}

/// A minute of the fire goes to the clients only once, whatever bakes above it.
#[test]
fn a_furnace_talks_once_a_minute() {
    #[derive(Resource, Default)]
    struct Talk(usize);
    let (mut h, grate) = Harness::steelworks(3);
    h.server.init_resource::<Talk>().add_systems(
        Last,
        |pits: Query<'_, '_, (), Changed<FirePit>>,
         mut talk: ResMut<'_, Talk>| talk.0 += pits.iter().count(),
    );
    h.bake(grate, 16);
    for (goods, sealed) in [("iron-ingot", true), ("coke", true)] {
        let goods = Some(h.stack(&format!("base:{goods}"), 16));
        let inside = h.retort(grate);
        let inside = Retort {
            goods,
            sealed,
            baked: 0.007,
            ..inside
        };
        h.set_retort(grate, inside);
        h.pump(5);
        h.server.world_mut().resource_mut::<Talk>().0 = 0;
        // Ten game minutes.
        h.wait(20.);
        let talk = h.server.world().resource::<Talk>().0;
        assert!((9..=11).contains(&talk), "{talk} times");
    }
}

/// Without a fire everybody knows to the degree how hot the steel still is, because that decides
/// who needs tongs.
#[test]
fn cooling_steel_looks_as_hot_as_it_is() {
    let (mut h, grate) = Harness::steelworks(3);
    h.bake(grate, 3);
    let def = h.content.fire.unwrap().retort.unwrap();
    let inside = Retort {
        goods: Some(h.stack("base:blister-steel", 3)),
        fuel_hours: 0.013,
        ..h.retort(grate)
    };
    h.set_retort(grate, inside);
    h.run_until(|h| h.code(grate) == "fire-grate", 200);
    h.pass(1.45);
    let hours = h.hours();
    let steel = h.retort(grate).degrees(&def, false, hours);
    assert!((60..200).contains(&steel), "{steel}");
    let seen = h.retort_seen(grate).unwrap();
    assert_eq!(seen.degrees(&def, false, hours), steel);
}

/// Next to a column that nobody can read a brick comes away like any other, because nothing
/// there can load any more.
#[test]
fn damaged_columns_hold_no_bricks() {
    let mut h = Harness::connected(1);
    let brick = h.near(-3, 0, 0);
    let missing = BlockPos(brick.0 - IVec3::Z);
    assert_ne!(brick.column(), missing.column());
    let hour = h.hours();
    for x in -4..=2 {
        h.seed_cell(h.near(x, -1, 0), "base:granite", None, hour);
    }
    h.seed_cell(brick, "base:refractory-bricks-1", None, hour);
    let layers: Vec<_> = ChunkPos::column_layers(missing.column()).collect();
    for &layer in &layers {
        std::fs::write(h.save.chunk_path(layer), b"damaged").unwrap();
    }
    h.hello(0, PROTOCOL_VERSION);
    let damaged = |h: &Harness| h.received::<Damaged>(0).len();
    let loaded = |h: &Harness| h.received::<ChunkData>(0).len();
    let all = Harness::chunks_for(h.save.0.view_radius);
    h.pump_until(|h| damaged(h) + loaded(h) == all, 400);
    assert_eq!(damaged(&h), layers.len());
    h.in_hand(0, "base:steel-pickaxe", 1);
    h.break_down(brick);
    assert_eq!(h.block(brick), BlockId::AIR);
}
