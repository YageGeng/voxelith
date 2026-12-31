use voxelith_core::{
    DamageCause, Exposure, FallTracker, FoodCategory, Nourishment, Nutrition,
    Vitals, VitalsInput,
};

/// Make food that belongs to one group.
trait Bite {
    /// Feed this much satiety.
    fn of(category: FoodCategory, satiety: f32) -> Self;
}

impl Bite for Nourishment {
    /// Leave all other groups empty.
    fn of(category: FoodCategory, satiety: f32) -> Self {
        let mut food = Self::default();
        *food.satiety.get_mut(category as usize).expect("a group") = satiety;
        food
    }
}

/// Every state that a living or dead player gets into is fine on the disk, and no other. A
/// frost of `1e300` seconds would keep the server busy for good.
#[test]
fn damaged_meters_are_refused() {
    let read = |field: &str, value: serde_json::Value| {
        let mut saved = serde_json::to_value(Vitals::fresh()).expect("save");
        *saved.pointer_mut(field).expect(field) = value;
        serde_json::from_value::<Vitals>(saved)
            .expect("load")
            .is_valid()
    };
    assert!(read("/health", 15.into()));
    for (field, value) in [
        ("/health", 0.),
        ("/health", -1.),
        ("/health", 1e9),
        ("/satiety", -1.),
        ("/satiety", 1501.),
        ("/air", 21.),
        ("/nutrition/2", 101.),
        ("/sated_hours", 1e300),
        ("/wetness", 1.5),
        ("/chill_hours", 1e300),
        ("/sick_hours", 1e300),
        ("/frost", 1e300),
        ("/frost", -1e300),
    ] {
        assert!(!read(field, value.into()), "{field} = {value}");
    }
    assert!(!read("/dead", "Fall".into()));

    // Go through everything at once, up to the end and beyond it.
    let mut player = Vitals::fresh();
    let storm = Exposure::builder().air(-30.).soaking(2.).build();
    let mut input = VitalsInput::builder()
        .dt(0.05)
        .now(0.)
        .hours(0.01)
        .eye_underwater(true)
        .exposure(Some(storm))
        .build();
    player.sicken(9.);
    while player.dead.is_none() {
        input.now += 0.05;
        player.tick(&input);
        assert!(player.is_valid(), "{player:?}");
    }
    assert!(player.respawned().is_valid());
}

/// Walking and sprinting drain at different rates even at full health.
#[test]
fn satiety_drain_and_sprint_multiplier() {
    let mut player = Vitals::fresh();
    for (sprinting, now, expected) in [(false, 10., 1495.), (true, 20., 1487.5)]
    {
        let input = VitalsInput::builder()
            .dt(10.)
            .now(now)
            .sprinting(sprinting)
            .build();
        assert!(player.tick(&input).is_empty());
        assert!((player.satiety - expected).abs() < 0.001);
    }
    player.eat(&Nourishment::of(FoodCategory::Fruit, 100.));
    assert!((player.satiety - 1500.).abs() < 0.001);
}

/// Heavy armor makes hungrier by what its file says, and good chains do not.
#[test]
fn armor_costs_food() {
    let content = super::Shipped::content();
    let hunger = |code: &str| {
        let item = content.items.id(code).unwrap();
        let garment = content.items.def(item).unwrap().garment.as_ref();
        garment.unwrap().armor.unwrap().hunger
    };
    for (armor, spent) in [
        ("base:wooden-armor", 5.),
        ("base:copper-scale-armor", 5.25),
        ("base:iron-plate-armor", 5.75),
        ("base:tin-bronze-chain-armor", 5.),
    ] {
        let mut player = Vitals::fresh();
        player.sated_hours = 0.;
        let input = VitalsInput::builder().dt(10.).now(10.);
        player.tick(&input.burden(hunger(armor)).build());
        let left = Vitals::MAX_SATIETY - player.satiety;
        assert!((left - spent).abs() < 0.01, "{armor}: {left}");
    }
}

/// Only time spent at zero counts, including multiple intervals in one tick.
#[test]
fn starvation_damage_interval() {
    let mut player = Vitals::fresh();
    player.satiety = 0.5;
    let mut input = VitalsInput::builder().dt(5.).now(5.).build();
    assert!(player.tick(&input).is_empty());
    input.dt = 16.;
    input.now = 21.;
    assert_eq!(player.tick(&input), vec![DamageCause::Starvation; 4]);
    assert!((player.health - 13.).abs() < 0.001);

    // A meal interrupts the starvation interval even between two ticks.
    input.dt = 4.;
    input.now = 25.;
    assert!(player.tick(&input).is_empty());
    player.eat(&Nourishment::of(FoodCategory::Fruit, 0.5));
    input.now = 29.;
    assert!(player.tick(&input).is_empty());
}

/// Charge only restored health on top of normal drain when well fed.
#[test]
fn regen_consumes_satiety() {
    let input = VitalsInput::builder().dt(10.).now(10.).build();
    for (health, satiety, healed, left) in [
        (10., 1000., 11., 965.),
        (10., 299., 10., 294.),
        (14.5, 1000., 15., 980.),
    ] {
        // Splitting the same ten seconds into server steps must not change cost.
        for steps in [1, 200] {
            let mut player = Vitals::fresh();
            player.health = health;
            player.satiety = satiety;
            let mut step = input;
            step.dt /= steps as f32;
            for i in 1..=steps {
                step.now = 10. * f64::from(i) / f64::from(steps);
                assert!(player.tick(&step).is_empty());
            }
            assert!((player.health - healed).abs() < 0.001);
            assert!((player.satiety - left).abs() < 0.001, "{player:?}");
        }
    }
}

/// Use the airborne apex once per landing and preserve the lethal cause on disk.
#[test]
fn fall_damage_formula() {
    let mut fall = FallTracker::default();
    for (height, expected) in [(3.5, 0.), (6., 2.5), (20., 16.5)] {
        assert_eq!(fall.update(2., false, false), None);
        assert_eq!(fall.update(height, false, false), None);
        assert_eq!(fall.update(1., false, false), None);
        let amount = fall.update(0., true, false).expect("landing");
        assert!((amount - expected).abs() < 0.001);
        assert_eq!(fall.update(0., true, false), None);
        let mut player = Vitals::fresh();
        assert_eq!(
            player.damage(amount, &DamageCause::Fall, 0.),
            expected > 0.
        );
        if expected > Vitals::BASE_HEALTH {
            let saved = serde_json::to_vec(&player).expect("save");
            let mut restored: Vitals =
                serde_json::from_slice(&saved).expect("load");
            assert_eq!(restored.dead, Some(DamageCause::Fall));
            assert!(restored.health.abs() < 0.001);
            assert!(!restored.damage(1., &DamageCause::Drowning, 1.));
            assert_eq!(restored.dead, Some(DamageCause::Fall));
        } else {
            assert_eq!(player.dead, None);
        }
    }
}

/// Damage windows are independent and ignored hits do not extend them.
#[test]
fn invulnerability_window() {
    let mut player = Vitals::fresh().respawned();
    assert_eq!(player.dead, None);
    assert!((player.satiety - 750.).abs() < 0.001);
    assert!((player.air - 20.).abs() < 0.001);
    assert!(player.damage(1., &DamageCause::Fall, 0.));
    assert!(!player.damage(1., &DamageCause::Fall, 0.3));
    assert!(player.damage(1., &DamageCause::Drowning, 0.3));
    assert!(player.damage(1., &DamageCause::Fall, 0.5));
    // A simultaneous burn gets its own half-second cooldown.
    assert!(player.damage(1., &DamageCause::Fire, 0.5));
    assert!(!player.damage(1., &DamageCause::Fire, 0.99));
    assert!(player.damage(1., &DamageCause::Fire, 1.));
    assert!((player.health - 10.).abs() < 0.001);
}

/// Depleting air is safe until the first full second without oxygen.
#[test]
fn drowning_after_air_runs_out_core() {
    let mut player = Vitals::fresh();
    let mut input = VitalsInput::builder()
        .dt(20.)
        .now(20.)
        .eye_underwater(true)
        .build();
    assert!(player.tick(&input).is_empty());
    assert!(player.air.abs() < 0.001);
    assert!((player.health - 15.).abs() < 0.001);
    input.dt = 3.;
    input.now = 23.;
    assert_eq!(player.tick(&input), vec![DamageCause::Drowning; 3]);
    assert!((player.health - 12.).abs() < 0.001);
    input.eye_underwater = false;
    input.dt = 1.;
    input.now = 24.;
    assert!(player.tick(&input).is_empty());
    assert!((player.air - 5.).abs() < 0.001);
}

/// Fluid cancels both a direct landing and the dry peak before a swim.
#[test]
fn fluid_resets_fall_peak() {
    let mut fall = FallTracker::default();
    assert_eq!(fall.update(40., false, false), None);
    assert_eq!(fall.update(20., true, true), None);
    assert_eq!(fall.update(18., false, false), None);
    assert_eq!(fall.update(10., false, true), None);
    assert_eq!(fall.update(6., false, false), None);
    assert_eq!(fall.update(0., true, false), Some(2.5));
}

/// Match the server's 50 ms step without rounding a hit into the next tick.
#[test]
fn fixed_step_damage_boundaries() {
    let mut player = Vitals::fresh();
    player.satiety = 0.;
    let mut input = VitalsInput::builder()
        .dt(0.05)
        .now(0.)
        .eye_underwater(true)
        .build();
    for step in 1..=420 {
        input.now = f64::from(step) / 20.;
        let hits = player.tick(&input);
        match step {
            100 | 200 | 300 | 400 => {
                assert_eq!(hits, [DamageCause::Starvation])
            },
            420 => assert_eq!(hits, [DamageCause::Drowning]),
            _ => assert!(hits.is_empty()),
        }
    }
    assert!((player.health - 12.).abs() < 0.001);
}

/// Private hazard timers reset on reload and never enter a replicated snapshot.
#[test]
fn vitals_serialize_only_meters_and_cause() {
    let mut player = Vitals::fresh();
    player.satiety = 0.;
    player.air = 0.;
    let input = VitalsInput::builder()
        .dt(0.75)
        .now(0.75)
        .eye_underwater(true)
        .build();
    assert!(player.tick(&input).is_empty());
    let saved = serde_json::to_value(&player).unwrap();
    assert_eq!(
        saved,
        serde_json::json!({
            "health": 15.0, "air": 0.0, "satiety": 0.0, "dead": null,
            "nutrition": [0.0, 0.0, 0.0, 0.0, 0.0], "sated_hours": 0.0,
            "wetness": 0.0, "chill_hours": 0.0, "felt": null, "frost": 0.0,
            "sick_hours": 0.0,
        })
    );
    let mut restored: Vitals = serde_json::from_value(saved).unwrap();
    assert!(restored.tick(&input).is_empty());
    assert_eq!(player.tick(&input), [DamageCause::Drowning]);
}

/// Food nourishes by the satiety that it really adds, and only its own group.
#[test]
fn nutrition_counts_the_gained_satiety() {
    let fruit = FoodCategory::Fruit;
    for (satiety, food, gained) in [
        (1000., 100., 40.),
        // Only 30 of the 120 still fit.
        (1470., 120., 12.),
        (1500., 120., 0.),
        // A group is full at 100.
        (0., 400., 100.),
    ] {
        let mut player = Vitals::fresh();
        player.satiety = satiety;
        player.eat(&Nourishment::of(fruit, food));
        let level = player.nutrition.get(fruit);
        assert!((level - gained).abs() < 1e-6, "{satiety} {level}");
        let others = FoodCategory::ALL.into_iter().filter(|it| *it != fruit);
        for category in others {
            assert_eq!(player.nutrition.get(category), 0.);
        }
    }
    // Several groups share what fits.
    let mut player = Vitals::fresh();
    player.satiety = 1300.;
    let mut food = Nourishment::of(FoodCategory::Grain, 300.);
    food.satiety[FoodCategory::Vegetable as usize] = 100.;
    player.eat(&food);
    assert!((player.nutrition.get(FoodCategory::Grain) - 60.).abs() < 1e-6);
    assert!((player.nutrition.get(FoodCategory::Vegetable) - 20.).abs() < 1e-6);
}

/// A day takes five points of everything, no matter how many steps it has.
#[test]
fn nutrition_fades_by_the_day() {
    let day = VitalsInput::builder().dt(1.).now(1.).hours(24.).build();
    let mut once = Vitals::fresh();
    once.nutrition = Nutrition([100., 50., 5., 3., 0.]);
    let mut steps = once.clone();
    once.tick(&day);
    let expected = [95., 45., 0., 0., 0.];
    for _ in 0..2400 {
        let step = VitalsInput {
            dt: 1. / 2400.,
            hours: 0.01,
            ..day
        };
        steps.tick(&step);
    }
    for player in [once, steps] {
        for (level, expected) in player.nutrition.0.iter().zip(expected) {
            assert!((level - expected).abs() < 1e-6, "{player:?}");
        }
    }
}

/// Each well-fed group adds to the limit of the health, and takes it away again.
#[test]
fn nutrition_sets_the_health_limit() {
    let mut player = Vitals::fresh();
    for (fed, limit) in [(0, 15.), (1, 17.5), (3, 22.5), (5, 27.5)] {
        player.nutrition = Nutrition([79.99; 5]);
        player.nutrition.0[..fed].fill(Nutrition::GOAL);
        assert_eq!(player.max_health(), limit);
        assert_eq!(player.nutrition.floor().0[0] >= 80., fed > 0);
    }
    // Health grows into the new limit only by healing.
    player.nutrition = Nutrition([80.01, 100., 0., 0., 0.]);
    let mut input = VitalsInput::builder().dt(10.).now(10.).build();
    player.tick(&input);
    assert!((player.health - 16.).abs() < 1e-4);
    input.dt = 100.;
    player.tick(&input);
    assert!((player.health - 20.).abs() < 1e-4);
    // One group falls below the goal within the hour, and what is too much goes.
    input.dt = 0.05;
    input.hours = 1.;
    player.tick(&input);
    assert_eq!(player.max_health(), 17.5);
    assert_eq!(player.health, 17.5);
    // Death costs nothing of it.
    player.damage(100., &DamageCause::Fall, 0.);
    let back = player.respawned();
    assert_eq!((back.dead, back.health), (None, 17.5));
    assert_eq!(back.nutrition, player.nutrition);
    assert!((back.satiety - 750.).abs() < 1e-3);
}

/// After a meal nothing falls for half an hour, even while the player heals.
#[test]
fn meals_keep_players_full() {
    let bowl = Nourishment {
        meal: true,
        ..Nourishment::of(FoodCategory::Grain, 250.)
    };
    let step =
        |hours: f64| VitalsInput::builder().dt(1.).now(1.).hours(hours).build();
    let mut player = Vitals::fresh();
    player.health = 10.;
    player.satiety = 1000.;
    let mut raw = player.clone();
    raw.eat(&Nourishment {
        meal: false,
        ..bowl
    });
    raw.tick(&step(0.1));
    assert!(raw.satiety < 1249. && raw.nutrition.0[2] < 100.);
    player.eat(&bowl);
    let level = player.nutrition;
    // The time survives a save.
    let saved = serde_json::to_vec(&player).unwrap();
    let mut player: Vitals = serde_json::from_slice(&saved).unwrap();
    for _ in 0..5 {
        player.tick(&step(0.1));
        assert_eq!((player.satiety, player.nutrition), (1250., level));
    }
    assert!(player.health > 10.);
    player.tick(&step(0.1));
    assert!(player.satiety < 1250. && player.nutrition.0[2] < level.0[2]);
    // A long step only charges the part after the half hour.
    let mut player = Vitals::fresh();
    player.satiety = 1000.;
    player.eat(&bowl);
    player.tick(&step(24.5));
    assert!((player.nutrition.0[2] - 95.).abs() < 1e-9);
    // Another meal starts the time again, and never adds to it.
    player.eat(&bowl);
    player.eat(&bowl);
    assert!((player.sated_hours - 0.5).abs() < 1e-9);
}

/// A body that only waits.
trait Endure {
    /// Sit still in some weather for this long, in steps like those of the server.
    fn wait(&mut self, air: Exposure, hours: f64) -> Vec<DamageCause>;
}

impl Endure for Vitals {
    /// Tick like a day of 48 minutes, by which three hours of grace last six minutes.
    fn wait(&mut self, air: Exposure, hours: f64) -> Vec<DamageCause> {
        let step = VitalsInput::builder().dt(0.05).hours(0.05 / 120.).now(0.);
        let mut step = step.exposure(Some(air)).build();
        let mut hits = Vec::new();
        while step.now < hours * 120. - 0.025 {
            step.now += 0.05;
            hits.extend(self.tick(&step));
        }
        hits
    }
}

/// The cold does harm only after a long warning, and any warmth ends it at once.
#[test]
fn cold_leaves_time_to_react() {
    let frost = Exposure::builder().air(-1.).build();
    let mild = Exposure::builder().air(0.).build();
    let mut player = Vitals::fresh();
    assert_eq!(player.wait(frost, 2.95), []);
    assert!(!player.is_frozen() && player.felt == Some(-1.));
    assert!((player.health - Vitals::BASE_HEALTH).abs() < 1e-4);
    player.wait(mild, 0.01);
    assert_eq!(player.chill_hours, 0.);
    // The time starts over, and then every ten seconds take half a point.
    assert_eq!(player.wait(frost, 2.95), []);
    let hits = player.wait(frost, 0.05 + 1.);
    assert!(player.is_frozen());
    assert!((11..=12).contains(&hits.len()), "{}", hits.len());
    assert!(hits.iter().all(|hit| *hit == DamageCause::Cold));
    // Nothing heals out there, however much there is to eat.
    let lost = 0.5 * hits.len() as f32;
    assert!((player.health - (Vitals::BASE_HEALTH - lost)).abs() < 1e-4);
    assert_eq!(player.wait(mild, 0.5), []);
    assert!(player.health > Vitals::BASE_HEALTH - lost);
    // After the grace a healthy traveller still has five minutes.
    let mut player = Vitals::fresh();
    player.wait(frost, 5.45);
    assert!(player.dead.is_none());
    let mut player = Vitals::fresh();
    player.wait(frost, 5.55);
    assert_eq!(player.dead, Some(DamageCause::Cold));
    let next = player.respawned();
    assert_eq!((next.chill_hours, next.wetness), (0., 0.));
}

/// Rain soaks in half an hour, water in minutes, and a fire dries four times as fast.
#[test]
fn wet_clothes_take_their_warmth() {
    let air = Exposure::builder().air(12.).clothes(3.);
    let rain = air.clone().soaking(Exposure::RAIN_SOAKING).build();
    let pond = air.clone().soaking(Exposure::WATER_SOAKING).build();
    let dry = air.clone().build();
    let fire = air.fire(1.).build();
    let mut player = Vitals::fresh();
    player.wait(rain, 0.25);
    assert!((player.wetness - 0.5).abs() < 0.01);
    assert!((player.felt.unwrap() - 10.).abs() < 0.1);
    player.wait(rain, 0.3);
    assert_eq!((player.wetness, player.felt), (1., Some(5.)));
    player.wait(dry, 0.5);
    assert!((player.wetness - 0.5).abs() < 0.01);
    player.wait(fire, 0.13);
    assert_eq!((player.wetness, player.felt), (0., Some(30.)));
    player.wait(pond, 0.051);
    assert_eq!(player.wetness, 1.);
}

/// A fire in the open warms less with every step away from it.
#[test]
fn fires_reach_six_blocks() {
    for (distance, share) in
        [(0., 1.), (1.5, 1.), (3.75, 0.5), (6., 0.), (40., 0.)]
    {
        assert!((Exposure::fire_at(distance) - share).abs() < 1e-6);
    }
}

/// Whoever saves and comes back between two hits of the frost still takes the next one.
#[test]
fn frost_goes_on_after_a_reload() {
    let frost = Exposure::builder().air(-1.).build();
    let mut player = Vitals::fresh();
    player.wait(frost, 3.01);
    while player.wait(frost, 1. / 120.).is_empty() {}
    assert_eq!(player.wait(frost, 7. / 120.), []);
    let saved = serde_json::to_vec(&player).unwrap();
    let mut player: Vitals = serde_json::from_slice(&saved).unwrap();
    assert_eq!(player.wait(frost, 4. / 120.), [DamageCause::Cold]);
    // Nothing of it follows into a warmer mode of play.
    player.thaw();
    assert!(!player.is_frozen() && player.felt.is_none());
}

/// Bad food takes one point of health every half hour, and makes hungry twice as fast.
#[test]
fn sickness_wears_off_by_the_hour() {
    let mut player = Vitals::fresh();
    let mut healthy = Vitals::fresh();
    player.sicken(2.);
    let mut hits = Vec::new();
    for minute in 1..=180 {
        let input = VitalsInput::builder()
            .dt(1.)
            .now(f64::from(minute))
            .hours(1. / 60.)
            .build();
        hits.extend(player.tick(&input).into_iter().map(|it| (minute, it)));
        healthy.tick(&input);
        if minute == 100 {
            let lost = |it: &Vitals| Vitals::MAX_SATIETY - it.satiety;
            assert!((lost(&player) - 2. * lost(&healthy)).abs() < 0.01);
        }
    }
    assert_eq!(hits.len(), 4, "{hits:?}");
    assert!(hits.iter().all(|(_, cause)| *cause == DamageCause::Poison));
    assert_eq!(player.sick_hours, 0.);
    // More of it lasts longer, but not for ever.
    for _ in 0..10 {
        player.sicken(2.);
    }
    assert!((player.sick_hours - Vitals::MAX_SICK_HOURS).abs() < 1e-9);
}

/// A blow that a shield stops altogether hurts nobody, but holds off the next one as long
/// as any other.
#[test]
fn a_stopped_blow_holds_off_the_next_one() {
    let mut player = Vitals::fresh();
    player.deflect(&DamageCause::Spear, 10.);
    assert!(!player.is_exposed(&DamageCause::Spear, 10.2));
    assert!(!player.damage(3., &DamageCause::Spear, 10.2));
    assert!(player.is_exposed(&DamageCause::Bite("base:wolf".into()), 10.2));
    assert!(player.damage(3., &DamageCause::Spear, 10.6));
}
