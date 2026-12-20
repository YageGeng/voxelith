use voxelith_core::{DamageCause, FallTracker, Vitals, VitalsInput};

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
    player.eat(100.);
    assert!((player.satiety - 1500.).abs() < 0.001);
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
    assert_eq!(player.tick(&input), [DamageCause::Starvation; 4]);
    assert!((player.health - 13.).abs() < 0.001);

    // A meal interrupts the starvation interval even between two ticks.
    input.dt = 4.;
    input.now = 25.;
    assert!(player.tick(&input).is_empty());
    player.eat(0.5);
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
        assert_eq!(player.damage(amount, DamageCause::Fall, 0.), expected > 0.);
        if expected > Vitals::MAX_HEALTH {
            let saved = serde_json::to_vec(&player).expect("save");
            let mut restored: Vitals =
                serde_json::from_slice(&saved).expect("load");
            assert_eq!(restored.dead, Some(DamageCause::Fall));
            assert!(restored.health.abs() < 0.001);
            assert!(!restored.damage(1., DamageCause::Drowning, 1.));
            assert_eq!(restored.dead, Some(DamageCause::Fall));
        } else {
            assert_eq!(player.dead, None);
        }
    }
}

/// Damage windows are independent and ignored hits do not extend them.
#[test]
fn invulnerability_window() {
    let mut player = Vitals::respawned();
    assert_eq!(player.dead, None);
    assert!((player.satiety - 750.).abs() < 0.001);
    assert!((player.air - 20.).abs() < 0.001);
    assert!(player.damage(1., DamageCause::Fall, 0.));
    assert!(!player.damage(1., DamageCause::Fall, 0.3));
    assert!(player.damage(1., DamageCause::Drowning, 0.3));
    assert!(player.damage(1., DamageCause::Fall, 0.5));
    // A simultaneous burn gets its own half-second cooldown.
    assert!(player.damage(1., DamageCause::Fire, 0.5));
    assert!(!player.damage(1., DamageCause::Fire, 0.99));
    assert!(player.damage(1., DamageCause::Fire, 1.));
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
    assert_eq!(player.tick(&input), [DamageCause::Drowning; 3]);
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
    let saved = serde_json::to_value(player).unwrap();
    assert_eq!(
        saved,
        serde_json::json!({"health":15.0,"air":0.0,"satiety":0.0,"dead":null})
    );
    let mut restored: Vitals = serde_json::from_value(saved).unwrap();
    assert!(restored.tick(&input).is_empty());
    assert_eq!(player.tick(&input), [DamageCause::Drowning]);
}
