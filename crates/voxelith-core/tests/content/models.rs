//! Models built from cards.
use std::{collections::BTreeSet, path::Path};

use serde_json::{Value, json};
use voxelith_core::BlockRegistry;

use super::Fixtures;

impl Fixtures {
    /// Describe a model of one upright card for tests that change single fields.
    pub(super) fn card() -> Value {
        json!({
            "textures": {"green": "leaf"},
            "cards": [{
                "texture": "green", "from": [4, 0, 8], "to": [12, 16, 8],
                "uv": [0, 0, 4, 8], "pivot": [8, 0, 8], "rotate": [0, 0, 0],
                "shade": [0.5, 1]
            }]
        })
    }
}

/// Roll about Z first, then pitch about X, then turn about Y, all around the pivot.
#[test]
fn card_corners_follow_roll_pitch_yaw() {
    let dir = Fixtures::plants();
    let corners = |change: &dyn Fn(&mut Value)| {
        let mut model = Fixtures::card();
        change(&mut model["cards"][0]);
        Fixtures::write(&dir, "models/leaf", &model);
        let blocks = Fixtures::load(dir.path()).unwrap();
        let plant = Fixtures::block(&blocks, "test:plant");
        let [model] = &plant.art.models[..] else {
            panic!("one model expected");
        };
        let [card] = &model.0[..] else {
            panic!("one card expected");
        };
        assert!(card.texture.ends_with("textures/leaf.png"));
        (card.corners.map(|corner| corner.to_array()), card.uv)
    };
    let near = |actual: [[f32; 3]; 4], expected: [[f32; 3]; 4]| {
        for (a, b) in actual.as_flattened().iter().zip(expected.as_flattened())
        {
            assert!((a - b).abs() < 1e-5, "{actual:?} != {expected:?}");
        }
    };
    // The upright card shows its front to the south.
    let (upright, uv) = corners(&|card| card["uv"] = [1, 2, 3, 8].into());
    let (left, right) = (0.25, 0.75);
    near(
        upright,
        [
            [left, 0., 0.5],
            [right, 0., 0.5],
            [right, 1., 0.5],
            [left, 1., 0.5],
        ],
    );
    assert_eq!(uv, [0.25, 0.25, 0.75, 1.]);
    // A pitch leans the upper edge towards the viewer. The yaw then turns that
    // lean to the east.
    near(
        corners(&|card| card["rotate"] = [90, 90, 0].into()).0,
        [
            [0.5, 0., right],
            [0.5, 0., left],
            [1.5, 0., left],
            [1.5, 0., right],
        ],
    );
    // A roll keeps the card in its plane and lays its upper edge to the west.
    near(
        corners(&|card| card["rotate"] = [0, 0, 90].into()).0,
        [
            [0.5, -0.25, 0.5],
            [0.5, 0.25, 0.5],
            [-0.5, 0.25, 0.5],
            [-0.5, -0.25, 0.5],
        ],
    );
    // Level cards face up, and cards along Z face east.
    near(
        corners(&|card| {
            card["from"] = [0, 4, 0].into();
            card["to"] = [16, 4, 16].into();
        })
        .0,
        [
            [0., 0.25, 1.],
            [1., 0.25, 1.],
            [1., 0.25, 0.],
            [0., 0.25, 0.],
        ],
    );
    near(
        corners(&|card| {
            card["from"] = [8, 0, 0].into();
            card["to"] = [8, 16, 16].into();
        })
        .0,
        [[0.5, 0., 1.], [0.5, 0., 0.], [0.5, 1., 0.], [0.5, 1., 1.]],
    );
}

/// A broken model must name its file and field instead of showing nothing.
#[test]
fn model_errors_name_their_field() {
    let dir = Fixtures::plants();
    for (field, value, expected) in [
        ("texture", json!("blue"), "cards[0].texture"),
        ("from", json!([-17, 0, 8]), "cards[0].from"),
        ("to", json!([12, 49, 8]), "cards[0].to"),
        // A box, a line and a reversed card are no cards.
        ("to", json!([12, 16, 9]), "cards[0].to"),
        ("to", json!([4, 16, 8]), "cards[0].to"),
        ("to", json!([2, 16, 8]), "cards[0].to"),
        ("uv", json!([0, 0, 5, 8]), "cards[0].uv"),
        ("uv", json!([2, 0, 2, 8]), "cards[0].uv"),
        ("shade", json!([0.5, 1.5]), "cards[0].shade"),
        ("spin", json!(1), "cards[0].spin"),
    ] {
        let mut model = Fixtures::card();
        model["cards"][0][field] = value;
        Fixtures::write(&dir, "models/leaf", &model);
        Fixtures::rejected(&dir, "models/leaf", expected, &[]);
    }
    let card = Fixtures::card()["cards"][0].clone();
    // A distant pivot throws the turned card out of sight.
    let mut thrown = card.clone();
    thrown["pivot"] = json!([400, 0, 8]);
    thrown["rotate"] = json!([0, 90, 0]);
    for (field, value, expected) in [
        ("cards", json!([thrown]), "cards[0].rotate"),
        ("textures", json!({"green": "missing"}), "textures.green"),
        ("textures", json!({"green": "rock"}), "textures.green"),
        ("cards", json!([]), "cards"),
        ("cards", json!(vec![card; 33]), "cards"),
    ] {
        let mut model = Fixtures::card();
        model[field] = value;
        Fixtures::write(&dir, "models/leaf", &model);
        Fixtures::rejected(&dir, "models/leaf", expected, &[]);
    }
}

/// Only the upper half of a tall plant shows nothing, because its lower half shows both.
#[test]
fn plant_needs_models_unless_upper() {
    for (field, value, blamed) in [
        ("models", json!([]), "models"),
        ("models", json!(["leaf", "missing"]), "models[1]"),
        ("models", json!(["../leaf"]), "models[0]"),
        // Faces of its own would stay invisible.
        ("textures", json!({"all": "rock"}), "textures"),
    ] {
        let dir = Fixtures::plants();
        Fixtures::change(&dir, "blocks/plant", field, value);
        Fixtures::rejected(&dir, "blocks/plant", blamed, &[]);
    }
    // The lower half reports the pair.
    let dir = Fixtures::plants();
    Fixtures::change(&dir, "blocks/plant-upper", "models", json!(["leaf"]));
    Fixtures::rejected(&dir, "blocks/plant-lower", "state.partner", &[]);
}

/// Every shipped model and flora texture must appear in the game.
#[test]
fn bundled_models_and_flora_textures_are_all_used() {
    let root = Path::new(BlockRegistry::BUNDLED_CONTENT)
        .canonicalize()
        .unwrap()
        .join("base");
    let files = |directory: &str| -> BTreeSet<_> {
        std::fs::read_dir(root.join(directory))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            // Animals have models of their own kind.
            .filter(|path| path.is_file())
            .collect()
    };
    let blocks = Fixtures::base();
    // Turned blocks share the models of their file.
    let models: Vec<_> = blocks
        .iter()
        .filter(|(_, def)| def.family() == def.code)
        .flat_map(|(_, def)| {
            let tips = def.plant.iter().flat_map(|plant| plant.tips.iter());
            def.art.models.iter().chain(tips)
        })
        .collect();
    let mut textures: BTreeSet<_> = models
        .iter()
        .flat_map(|model| &model.0)
        .map(|card| card.texture.clone())
        // The straw of a bed lies among the textures of ordinary blocks.
        .filter(|path| !path.starts_with(root.join("textures/block")))
        .collect();
    let items = Fixtures::bundled().items;
    // A bow has another model for every stage of its draw.
    let carried = items.iter().flat_map(|(_, item)| item.models());
    let carried = carried.filter(|model| model.cards.is_some()).count();
    // Each file belongs to exactly one block or item, apart from the skeleton of the
    // traveller.
    let skeletons = 1;
    let known = models.len() + carried + skeletons;
    assert_eq!(known, files("models").len());
    textures.extend(
        blocks
            .iter()
            .filter(|(_, def)| def.code.starts_with("base:leaves-"))
            .map(|(_, def)| def.art.textures[0].path().to_owned()),
    );
    let shipped: BTreeSet<_> = ["textures/leaves", "textures/plant"]
        .into_iter()
        .flat_map(files)
        .collect();
    assert_eq!(textures, shipped);
}
