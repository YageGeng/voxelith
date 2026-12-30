//! Follow hives and fish through the seasons, without any terrain around them.
use std::collections::HashMap;

use glam::IVec3;
use voxelith_core::{
    Angling, Apiary, BlockId, BlockPos, CellState, ChunkCells, ChunkPos,
    ChunkStorage, ColumnPos, Content, Fauna, Hive, HiveStage, Meadow, Plenty,
    Ray, School,
};

use super::Shipped;

/// The bundled pack with some blocks in the air.
struct Garden {
    content: Content,
    layers: HashMap<ChunkPos, ChunkCells>,
}

impl Garden {
    /// Where the hive stands.
    const HIVE: BlockPos = BlockPos(IVec3::new(5, 80, 10));

    /// Load the pack that every world uses.
    fn new() -> Self {
        Self {
            content: Shipped::content(),
            layers: HashMap::new(),
        }
    }

    /// Put up a hive at an hour.
    fn hive(stage: HiveStage, hour: f64) -> Hive {
        let hive = Hive::builder().pos(Self::HIVE).stage(stage);
        hive.hour(hour).build()
    }

    /// Borrow what the pack says about bees.
    fn bees(&self) -> &Apiary {
        self.content.bees.as_ref().expect("bees")
    }

    /// Put a block some steps away from the hive.
    fn put(&mut self, code: &str, step: [i32; 3]) {
        let id = self.content.blocks.id(&format!("base:{code}")).expect(code);
        let at = BlockPos(Self::HIVE.0 + IVec3::from_array(step));
        let layer = self.layers.entry(at.chunk());
        let layer = layer.or_insert_with(Self::air);
        layer.set(at.local(), id.into());
    }

    /// Let snow cover whatever stands some steps away from the hive.
    fn bury(&mut self, step: [i32; 3]) {
        let at = BlockPos(Self::HIVE.0 + IVec3::from_array(step));
        let snow = self.content.blocks.id("base:snow-layer-2").expect("snow");
        let layer = self.layers.get_mut(&at.chunk()).expect("something");
        let inner = Some(layer.get(at.local()));
        layer.set(at.local(), CellState { block: snow, inner });
    }

    /// Fill a layer with nothing.
    fn air() -> ChunkCells {
        ChunkStorage::Uniform(BlockId::AIR).into()
    }

    /// Look around the hive, perhaps with the next column to the west missing.
    fn survey(&self, whole: bool) -> Option<Meadow> {
        let air = Self::air();
        self.bees().survey(Self::HIVE, |pos| {
            let known = whole || pos.0.x >= 0;
            known.then(|| self.layers.get(&pos).unwrap_or(&air))
        })
    }

    /// Read one block.
    fn block(&self, at: BlockPos) -> BlockId {
        let layer = self.layers.get(&at.chunk());
        layer.map_or(BlockId::AIR, |it| it.get(at.local()))
    }
}

/// Bees see the flowers and the other colonies around, but neither the hive itself nor
/// anything farther away.
#[test]
fn bees_look_around() {
    let mut garden = Garden::new();
    assert_eq!(garden.survey(true), Some(Meadow::default()));
    garden.put("skep-bees", [0, 0, 0]);
    for (i, flower) in ["daisy", "poppy", "lupine-lower"].iter().enumerate() {
        garden.put(&format!("flower-{flower}"), [i as i32 - 8, 0, 3]);
    }
    garden.put("crop-sunflower-6", [8, -4, 8]);
    garden.put("flower-daisy", [9, 0, 0]);
    garden.put("flower-daisy", [0, 5, 0]);
    // The upper half of a tall flower is no second one.
    garden.put("flower-lupine-upper", [-6, 1, 3]);
    garden.put("wild-beehive", [3, 4, 0]);
    garden.put("skep-full", [-3, 0, 0]);
    garden.put("skep", [-4, 0, 0]);
    let meadow = garden.survey(true).expect("all of it");
    assert_eq!((meadow.flowers, meadow.colonies), (4, 2));
    assert_eq!(meadow.need(), 11);
    // Snow hides them from people, but the bees will find them again. It hides no more of
    // them than there are.
    garden.bury([-8, 0, 3]);
    garden.bury([8, -4, 8]);
    garden.bury([9, 0, 0]);
    assert_eq!(garden.survey(true), Some(meadow));
    // Nobody can tell while some of the land is missing.
    assert_eq!(garden.survey(false), None);
}

/// A swarm needs a colony and flowers, the honey only flowers. More flowers make it faster,
/// however long the steps are, and cold stops everything.
#[test]
fn hives_fill_with_the_flowers() {
    let garden = Garden::new();
    let bees = garden.bees();
    let days = |stage, flowers, colonies, step: f64| {
        let mut hive = Garden::hive(stage, 100.);
        let meadow = Meadow { flowers, colonies };
        while hive.stage == stage && hive.hour < 100. + 24. * 60. {
            hive.pass(bees, &meadow, 15., step);
        }
        (hive.stage != stage).then_some((hive.hour - 100.) / 24.)
    };
    use HiveStage::{Empty, Full, Settled};
    for step in [1., 6.] {
        assert_eq!(days(Empty, 8, 1, step), Some(6.));
        assert_eq!(days(Empty, 16, 1, step), Some(3.));
        assert_eq!(days(Empty, 99, 1, step), Some(3.));
        assert_eq!(days(Empty, 7, 1, step), None);
        assert_eq!(days(Empty, 99, 0, step), None);
        assert_eq!(days(Settled, 5, 0, step), Some(12.));
        assert_eq!(days(Settled, 10, 0, step), Some(6.));
        assert_eq!(days(Settled, 4, 0, step), None);
        assert_eq!(days(Full, 99, 9, step), None);
    }
    let meadow = Meadow {
        flowers: 5,
        colonies: 0,
    };
    let mut hive = Garden::hive(Settled, 0.);
    hive.pass(bees, &meadow, 15., 144.);
    assert!((hive.progress - 0.5).abs() < 1e-9);
    hive.pass(bees, &meadow, -5., 1000.);
    assert!((hive.progress - 0.5).abs() < 1e-9);
    hive.pass(bees, &meadow, -10.5, 6.);
    assert_eq!((hive.progress, hive.stage), (0., Settled));
    // The frost does not care whether there is still a colony that could move in.
    let mut hive = Garden::hive(Empty, 0.);
    hive.progress = 0.5;
    hive.pass(bees, &meadow, -10.5, 6.);
    assert_eq!(hive.progress, 0.);
}

/// Every stage has its block, and the pack lets nobody pick up bees.
#[test]
fn stages_belong_to_blocks() {
    let garden = Garden::new();
    let bees = garden.bees();
    for stage in [HiveStage::Empty, HiveStage::Settled, HiveStage::Full] {
        assert_eq!(bees.stage(bees.block(stage)), Some(stage));
    }
    assert_eq!(bees.stage(bees.wild), None);
    assert!(bees.is_colony(bees.wild) && !bees.is_colony(bees.empty));
    let items = &garden.content.items;
    assert!(items.id("base:skep").is_some());
    assert!(items.id("base:skep-bees").is_none());
}

/// The more somebody takes, the longer the next one takes, until nothing is left. Nobody
/// has to be there for the water to fill up again.
#[test]
fn fish_become_rare_and_come_back() {
    let room = School::room(1024);
    assert_eq!(room, 8.);
    let mut school = School::untouched(room, 0.);
    assert_eq!(school.plenty(room), Plenty::Many);
    let mut patience = school.patience(room).expect("full");
    assert_eq!(patience, 1.);
    let mut ratings = Vec::new();
    for _ in 0..7 {
        assert!(school.take());
        let next = school.patience(room).expect("some left");
        assert!(next > patience);
        patience = next;
        ratings.push(school.plenty(room));
    }
    assert!(ratings.is_sorted_by(|a, b| a >= b));
    assert!(ratings.contains(&Plenty::Few));
    assert!(school.take() && !school.take());
    assert_eq!(school.patience(room), None);
    assert_eq!(school.plenty(room), Plenty::None);
    let mut often = school;
    let full = School::REFILL_DAYS;
    school.pass(room, 24. * full / 2.);
    assert!((3. ..5.).contains(&school.stock), "{}", school.stock);
    school.pass(room, 24. * full);
    for day in 1..=14 {
        often.pass(room, 24. * f64::from(day));
    }
    assert!((school.stock - often.stock).abs() < 1e-6);
    // Two weeks are enough for all but the last one.
    assert_eq!(school.count(), 7);
    assert!(school.stock > 7.4, "{}", school.stock);
    // Whoever drains a lake finds no more fish in there than it has room for.
    school.pass(1., 24. * full);
    assert_eq!((school.stock, school.count()), (1., 1));
    // The smallest pond with any has one again after the same time.
    let least = School::room(School::CELLS_EACH);
    assert_eq!((least, School::room(School::CELLS_EACH - 1)), (1., 0.));
    let mut pond = School::untouched(least, 0.);
    assert!(pond.take() && !pond.take());
    pond.pass(least, 24. * full);
    assert_eq!(pond.plenty(least), Plenty::Many);
    assert!(pond.take());
    // Whoever digs a larger lake finds the fish of the old one in there, and only from now
    // on more of them.
    let mut dug = pond;
    dug.pass(room, 24. * 400.);
    assert!(dug.stock <= least);
    let before = dug.stock;
    dug.pass(room, 24. * 401.);
    assert!(before < dug.stock && dug.stock < 1.5, "{}", dug.stock);
    dug.pass(room, 24. * 500.);
    assert!(dug.stock > 7.9);
    school.pass(0., 24. * 15.);
    assert_eq!(school.patience(0.), None);
}

/// A line falls into open water in reach. Nothing solid may be in between, and ice is solid.
#[test]
fn lines_need_open_water() {
    let mut garden = Garden::new();
    for x in -8..=8 {
        for z in -8..=8 {
            garden.put("water-fresh", [x, -1, z]);
            garden.put("water-fresh", [x, -2, z]);
        }
    }
    let aim = |garden: &Garden, dir: [f64; 3]| {
        let sight = Ray {
            origin: Garden::HIVE.0.as_dvec3() + 0.5,
            dir: glam::DVec3::from_array(dir).normalize(),
            max_dist: 5.,
        };
        let block = |at| Some(garden.block(at));
        Angling::aim(sight, &garden.content.blocks, block)
    };
    let step = |hit: Option<BlockPos>| {
        hit.map(|at| (at.0 - Garden::HIVE.0).to_array())
    };
    assert_eq!(step(aim(&garden, [6., -0.6, 0.])), Some([5, -1, 0]));
    assert_eq!(aim(&garden, [1., 0.1, 0.]), None);
    // Far beyond the reach of a hand, but not of a rod, and not any farther.
    assert_eq!(aim(&garden, [20., -1., 0.]), None);
    garden.put("granite", [3, 0, 0]);
    assert_eq!(aim(&garden, [6., -0.6, 0.]), None);
    // Nor does a float find its way under something that lies on the water.
    garden.put("granite", [0, 0, -5]);
    assert_eq!(aim(&garden, [0., -0.6, -6.]), None);
    // From below or from the side there is no surface to fall on.
    garden.put("water-fresh", [5, 1, 5]);
    assert_eq!(aim(&garden, [5., 1., 5.]), None);
    garden.put("lake-ice", [0, -1, 5]);
    assert_eq!(aim(&garden, [0., -0.6, 6.]), None);
}

/// Bees and fish survive the disk, and a damaged file is refused.
#[test]
fn saved_bees_and_fish_are_exact_and_checked() {
    let garden = Garden::new();
    let mut hive = Garden::hive(HiveStage::Settled, 50.5);
    hive.progress = 0.25;
    let school = School {
        stock: 3.5,
        hour: 7.25,
        room: 8.,
    };
    let fauna = Fauna {
        herds: Vec::new(),
        school: Some(school),
        hives: vec![hive],
    };
    let read = |fauna: &Fauna| {
        let bytes = fauna.to_saved_bytes(&garden.content);
        Fauna::from_saved_bytes(&bytes, ColumnPos::default(), &garden.content)
    };
    assert_eq!(read(&fauna).expect("valid"), fauna);
    let bad: [fn(&mut Fauna); 9] = [
        |it| it.hives[0].hour = -1e300,
        |it| it.school.as_mut().expect("fish").room = 1e300,
        |it| it.hives[0].progress = 1.5,
        |it| it.hives[0].hour = f64::NAN,
        |it| it.hives[0].pos.0.x += 32,
        |it| it.school.as_mut().expect("fish").stock = -1.,
        |it| it.school.as_mut().expect("fish").hour = f64::INFINITY,
        |it| it.school.as_mut().expect("fish").room = 3.,
        |it| it.school.as_mut().expect("fish").room = f64::NAN,
    ];
    for (i, harm) in bad.into_iter().enumerate() {
        let mut fauna = fauna.clone();
        harm(&mut fauna);
        assert!(read(&fauna).is_err(), "case {i}");
    }
}
