//! Check the arithmetic of herds, and what the disk keeps of an animal.
use glam::{DVec3, IVec3};
use voxelith_core::{
    AnimalDef, BlockPos, Care, Content, Fauna, Herd, Individual, Plight,
    Pregnancy, Sex, Sire,
};

use super::Shipped;

/// The bundled pack with its deer, which the numbers of the design are about.
struct Deer(Content);

impl Deer {
    /// Copy the pack that every world uses. It is loaded only once.
    fn load() -> Self {
        Self(Shipped::content())
    }

    /// Look up the species.
    fn def(&self) -> &AnimalDef {
        let id = self.0.animals.id("base:deer").expect("deer");
        self.0.animals.def(id).expect("deer")
    }

    /// Found a herd that has all of its animals in the books, and none in the field.
    fn herd(&self, room: u8, stock: f64) -> Herd {
        Herd::builder()
            .species(self.0.animals.id("base:deer").expect("deer"))
            .home(BlockPos(IVec3::ZERO))
            .room(room)
            .stock(stock)
            .hour(0.)
            .build()
    }
}

/// The more somebody takes, the longer the land stays empty, and no way of counting the
/// hours changes that.
#[test]
fn hunted_herds_come_back_slowly() {
    let deer = Deer::load();
    // One of six is back within a week or so. A herd down to one takes more than three.
    for (left, whole, days) in
        [(5., 6, 6..10), (1., 5, 20..27), (0., 5, 30..38)]
    {
        let mut herd = deer.herd(6, left);
        let day = (1..100).find(|_| {
            herd.grow(24.);
            herd.newcomers(0) >= whole
        });
        let day = day.expect("it recovers");
        assert!(days.contains(&day), "{left} left: {day} days");
    }
    let mut once = deer.herd(6, 2.);
    let mut often = once.clone();
    once.grow(1000.);
    for _ in 0..1000 {
        often.grow(1.);
    }
    assert!((once.stock - often.stock).abs() < 1e-6);
    assert!(once.stock <= 6.);
    // Animals without land never get company.
    let mut strays = deer.herd(0, 1.);
    strays.grow(10_000.);
    assert_eq!(strays.newcomers(1), 0);
    strays.lose_one();
    strays.lose_one();
    assert_eq!(strays.stock, 0.);
}

/// Wounds heal, the season decides the weight, and a carcass lies around for a day only.
#[test]
fn time_passes_for_animals_too() {
    let deer = Deer::load();
    let def = deer.def();
    let mut rng = fastrand::Rng::with_seed(1);
    let mut animal = Individual::wild(def, DVec3::ZERO, 0., 0.8, &mut rng);
    animal.health = 1.;
    animal.pass(def, 48., 0.8);
    assert!((animal.health - (1. + def.health / 2.)).abs() < 1e-3);
    animal.pass(def, 10_048., 1.);
    assert_eq!(animal.health, def.health);
    assert!(animal.weight > 0.99);
    // Autumn meat is worth more than that of the spring.
    let [autumn, spring] = [0.72, 0.22].map(Individual::season_weight);
    assert!((autumn - 1.).abs() < 1e-3 && (spring - 0.6).abs() < 1e-2);
    let meat = def.yields.iter().map(|it| {
        let at = |weight| it.amount(&Individual { weight, ..animal }, true);
        (at(autumn), at(spring))
    });
    let (fat, lean) = meat.fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
    assert!(fat > lean, "{fat} {lean}");

    // The time in a trap is not time at large.
    let trap = BlockPos(IVec3::ZERO);
    for (until, now, out) in
        [(20_000., 21_000., 20_000.), (22_000., 21_000., 21_000.)]
    {
        let mut prey = animal;
        prey.health = 0.;
        prey.plight = Plight::Trapped { trap, until };
        prey.get_out(def, now, 1.);
        assert_eq!((prey.plight, prey.hour), (Plight::Free, out));
        assert_eq!(prey.health, def.health);
    }

    animal.plight = Plight::Dead { since: 0. };
    let mut herd = deer.herd(1, 0.);
    herd.animals.push(animal);
    herd.pass(def, 23., 1.);
    assert_eq!(herd.animals, [animal], "the dead do not change");
    herd.pass(def, 24., 1.);
    assert!(herd.animals.is_empty());
}

/// Every single value of an animal survives the disk, and a damaged file is refused.
#[test]
fn saved_herds_are_exact_and_checked() {
    let deer = Deer::load();
    let def = deer.def();
    let mut rng = fastrand::Rng::with_seed(2);
    let mut animal =
        Individual::wild(def, DVec3::new(1.5, 80., 3.25), 90., 0.9, &mut rng);
    animal.sex = Sex::Female;
    animal.generation = 4;
    animal.tameness = 0.25;
    animal.pregnancy = Some(Pregnancy {
        due: 500.,
        father: Sire::from(&animal),
        litter: 2,
    });
    animal.care = Care::builder()
        .food(6.5)
        .water(4.5)
        .reserve(24.)
        .ready(140.)
        .nursing(700.)
        .patted(80.)
        .illness(2.5)
        .foul(true)
        .build();
    animal.inbred = true;
    animal.plight = Plight::Trapped {
        trap: BlockPos(IVec3::new(1, 80, 3)),
        until: 102.,
    };
    let mut herd = deer.herd(6, 3.7);
    herd.animals.push(animal);
    let column = herd.home.column();
    let write = |herds: Vec<Herd>| {
        let fauna = Fauna {
            herds,
            ..Fauna::default()
        };
        fauna.to_saved_bytes(&deer.0)
    };
    let read = |herd: &Herd| {
        let bytes = write(vec![herd.clone()]);
        Fauna::from_saved_bytes(&bytes, column, &deer.0)
    };
    assert_eq!(read(&herd).expect("valid").herds, [herd.clone()]);
    let bad: [fn(&mut Herd); 21] = [
        // Hours that no clock ever shows.
        |it| it.hour = -1e300,
        |it| it.animals[0].care.ready = -1e300,
        |it| it.animals[0].born = 1e300,
        |it| it.animals[0].care.illness = -1.,
        |it| {
            it.animals[0].pregnancy.as_mut().expect("young").litter = 0;
        },
        |it| it.animals[0].care.food = f32::NAN,
        |it| it.animals[0].care.reserve = -1.,
        |it| it.stock = f64::NAN,
        |it| it.stock = -1.,
        |it| it.stock = 1e30,
        // Nobody lives where there is no room, except for those whom players bring.
        |it| it.room = 0,
        |it| it.home.0.x += 32,
        |it| it.home.0.y = -1,
        |it| it.animals[0].pos.y = 1e9,
        |it| it.hour = f64::INFINITY,
        |it| it.animals[0].pos.x = f64::NAN,
        |it| it.animals[0].weight = 9.,
        |it| it.animals[0].hour = f64::NAN,
        |it| it.animals[0].traits.growth = 1.5,
        |it| it.animals[0].plight = Plight::Dead { since: f64::NAN },
        // A trap in another column would come and go without its prey.
        |it| {
            it.animals[0].plight = Plight::Trapped {
                trap: BlockPos(IVec3::new(40, 80, 3)),
                until: 102.,
            };
        },
    ];
    for (i, harm) in bad.into_iter().enumerate() {
        let mut herd = herd.clone();
        harm(&mut herd);
        assert!(read(&herd).is_err(), "case {i}");
    }
    let twins = write(vec![herd.clone(), herd.clone()]);
    Fauna::from_saved_bytes(&twins, column, &deer.0).unwrap_err();
    // Animals that were put down there are another herd than the wild one.
    let mut strays = herd.clone();
    (strays.room, strays.stock) = (0, 0.);
    let both = write(vec![herd, strays]);
    Fauna::from_saved_bytes(&both, column, &deer.0).expect("two kinds");
    Fauna::from_saved_bytes(&[3, 1], column, &deer.0).unwrap_err();
}
