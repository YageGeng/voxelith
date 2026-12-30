//! Files about shafts and machines, whole and broken.
use serde_json::{Value, json};
use voxelith_core::{Ingredient, Labor, Step, Ways};

use super::Fixtures;

/// Every shipped machine does some work, and both looks of a part are the same part.
#[test]
fn shipped_parts_are_complete() {
    let content = Fixtures::bundled();
    let part = |code: &str| {
        let block = content.blocks.id(&format!("base:{code}")).expect(code);
        *content.power.part(block).expect(code)
    };
    for code in ["axle", "pinion", "large-gear", "clutch", "brake"] {
        let [lying, upright] = [part(code), part(&format!("{code}-upright"))];
        assert_eq!(lying.kind, upright.kind, "{code}");
        assert_eq!(lying.limit, upright.limit, "{code}");
    }
    for (code, labor) in [("millstone", Labor::Grind), ("sawmill", Labor::Saw)]
    {
        for side in ["", "-east", "-south", "-west"] {
            let block = content.blocks.id(&format!("base:{code}{side}"));
            let machine = content.power.machine(block.unwrap()).unwrap();
            assert_eq!(machine.labor, labor, "{code}{side}");
            let station = machine.station().unwrap();
            let work = content.processing.at(station);
            assert!(work.filter(|it| it.is_automatic()).count() > 1);
        }
    }
    let helve = content.blocks.id("base:helve-hammer-west").unwrap();
    let machine = content.power.machine(helve).unwrap();
    assert_eq!((machine.labor, machine.station()), (Labor::Hammer, None));
    assert!(content.power.arm(helve).is_some());
    // Three blows in a turn, and none while the shaft creeps.
    assert!((machine.speed(10.) - 0.5).abs() < 1e-6);
    assert!(machine.speed(3.9) == 0.);
    // Only a server without the station has no use for the machine.
    let blocks: Vec<_> = content
        .blocks
        .iter()
        .map(|(_, def)| def.code.clone())
        .collect();
    let items: Vec<_> = content
        .items
        .iter()
        .map(|(_, def)| def.code.clone())
        .collect();
    let same = content.reordered(&blocks, &items).unwrap();
    assert_eq!(same.power.all().len(), content.power.all().len());
    let without = |codes: Vec<String>| -> Vec<_> {
        codes.into_iter().filter(|it| it != "base:quern").collect()
    };
    let [blocks, items] = [blocks, items].map(without);
    let less = content.reordered(&blocks, &items).unwrap();
    let stone = less.blocks.id("base:millstone").unwrap();
    let saw = less.blocks.id("base:sawmill").unwrap();
    assert!(less.power.machine(stone).is_none());
    assert!(less.power.machine(saw).is_some());
}

/// The handbook knows the work of a machine and of hands, whichever way the files name them.
#[test]
fn every_look_of_a_machine_does_the_same() {
    let ways = |changes: &[(&str, &str, Value)]| {
        let content = Fixtures::shipped_with(changes).unwrap();
        let planks = content.items.id("base:planks").unwrap();
        let log = content.items.id("base:log-oak").unwrap();
        let ways = Ways::from(&content);
        let from_logs = ways.sources(planks).filter(|way| {
            let mut inputs = way.inputs.iter().flatten();
            inputs.any(|it| it.item == Ingredient::Item(log))
        });
        let [mut mills, mut hands] = [0, 0];
        for way in from_logs {
            mills += usize::from(matches!(way.step, Step::Mill { .. }));
            hands += usize::from(matches!(way.step, Step::Process { .. }));
        }
        [mills, hands]
    };
    let looks = json!(["sawmill-east"]);
    for change in [
        vec![],
        vec![("power/sawmill", "machine.station", json!("sawmill-east"))],
        vec![("power/sawmill", "blocks", looks)],
        vec![("processing/mill-oak", "station", json!("sawmill-west"))],
    ] {
        assert_eq!(ways(&change), [1, 0], "{change:?}");
    }
}

/// A file that no machine could follow is refused, at the place that is wrong.
#[test]
fn broken_parts_are_refused() {
    let mill = json!({
        "sails": 4, "sail_kw": 1, "rated_wind": 8, "rated_rpm": 10
    });
    let chain = json!(["windmill-rotor", "granite", "windmill-rotor-8"]);
    for (file, field, value, place, word) in [
        ("power/axle", "blocks", json!([]), "blocks", "at least one"),
        ("power/axle", "loss", json!(0.5), "loss", "one half"),
        ("power/axle", "limit", json!(0), "limit", "above zero"),
        ("power/axle", "windmill", mill, "windmill", "only there"),
        // Only what faces some way has sides.
        ("power/axle", "shaft", json!("side"), "blocks[1]", "facing"),
        (
            "power/bearing",
            "blocks",
            json!(["bearing", "axle"]),
            "blocks[1]",
            "another",
        ),
        (
            "power/millstone",
            "machine",
            Value::Null,
            "machine",
            "only there",
        ),
        (
            "power/millstone",
            "machine.kw",
            json!(0),
            "machine.kw",
            "0.01",
        ),
        (
            "power/millstone",
            "machine.least_rpm",
            json!(61),
            "machine.least_rpm",
            "rated",
        ),
        // Nobody works at a rock, and a machine has neither sails to set nor another hand.
        (
            "power/millstone",
            "machine.station",
            json!("granite"),
            "machine.station",
            "work",
        ),
        (
            "power/millstone",
            "machine.station",
            json!("windmill-rotor"),
            "machine.station",
            "work",
        ),
        (
            "power/millstone",
            "machine.station",
            json!("crushing-stone"),
            "machine.station",
            "work",
        ),
        // The rows of a sawmill are for wood.
        (
            "power/sawmill",
            "machine.station",
            json!("quern"),
            "machine.station",
            "no row",
        ),
        // A hammer has cams instead of a station, and an arm that no other machine has.
        (
            "power/helve-hammer",
            "machine.station",
            json!("quern"),
            "machine",
            "for a hammer",
        ),
        (
            "power/helve-hammer",
            "machine.cams",
            json!(0),
            "machine.cams",
            "0.1",
        ),
        (
            "power/helve-hammer",
            "machine.tier",
            json!(0),
            "machine.tier",
            "1 or more",
        ),
        // What it is called and what it does belong together.
        (
            "power/helve-hammer",
            "machine.labor",
            json!("saw"),
            "machine",
            "for a hammer",
        ),
        (
            "power/millstone",
            "machine.labor",
            json!("hammer"),
            "machine",
            "for a hammer",
        ),
        ("power/helve-hammer", "arm", Value::Null, "arm", "hammer"),
        ("power/sawmill", "arm", json!("power/axle"), "arm", "hammer"),
        // Every step of a chain names its own block.
        (
            "processing/sails-set",
            "chain.1",
            json!("nowhere"),
            "chain[1]",
            "nowhere",
        ),
        (
            "processing/sails-set",
            "chain.1",
            json!("windmill-rotor"),
            "chain[1]",
            "another process",
        ),
        (
            "processing/sails-take",
            "chain.2",
            json!("windmill-rotor-8"),
            "chain[2]",
            "never stop",
        ),
        // A chain names the block that does not turn along.
        ("processing/sails-set", "chain", chain, "chain[1]", "facing"),
        // Two blocks cannot stand up as the same one.
        (
            "blocks/pinion",
            "state.upright",
            json!("axle-upright"),
            "state.upright",
            "another",
        ),
    ] {
        let error = Fixtures::shipped_with(&[(file, field, value)]);
        let message = error.expect_err(field).to_string();
        let place = format!("{file}.json at {place}: ");
        assert!(
            message.contains(&place) && message.contains(word),
            "expected {place}{word}, got {message}"
        );
    }
    // The saw could never put such a heap down, whoever has written about it.
    let heap = json!(vec![json!({ "item": "planks", "count": 64 }); 5]);
    let change = [("processing/mill-oak", "outputs", heap)];
    let error = Fixtures::shipped_with(&change).expect_err("a heap");
    let message = error.to_string();
    assert!(message.contains("power/sawmill.json at machine.station: "));
    assert!(message.contains("log-oak needs 5 slots"), "{message}");
}
