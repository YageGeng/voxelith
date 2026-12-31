//! Flames, sparks and smoke of burning blocks.
use serde_json::{Value, json};
use voxelith_core::{Content, ParticleColor, TextureRef};

use super::Fixtures;

impl Fixtures {
    /// Add a block with a flame and a picture for it to a small pack.
    fn burning() -> tempfile::TempDir {
        let dir = Self::crafting();
        Self::picture(&dir, 16, 16);
        Self::write_block(
            &dir,
            "fire",
            json!({
                "solid": true,
                "textures": {"all": "rock"},
                "particles": [Self::flame()],
            }),
        );
        dir
    }

    /// The fields that every kind of particle needs.
    fn flame() -> Value {
        json!({
            "rate": 10,
            "box": [4, 0, 4, 12, 8, 12],
            "life": [0.5, 2],
            "speed": [[-1, 0, -1], [1, 2, 1]],
            "size": [0.5, 0.25],
            "colors": ["#FF8000C0", "#ff800000"],
            "texture": "flame",
        })
    }

    /// Paint an empty picture of this size.
    fn picture(dir: &tempfile::TempDir, width: u32, height: u32) {
        let path = dir.path().join("test/textures/flame.png");
        image::RgbaImage::new(width, height)
            .save(path)
            .expect("write picture");
    }
}

/// All fires of the base pack paint smoke first, then flames and sparks. A pot steams.
#[test]
fn fires_give_off_smoke_flames_and_sparks() {
    let blocks = Fixtures::base();
    for (_, block) in blocks.iter() {
        let kinds: Vec<_> = block
            .art
            .particles
            .iter()
            .map(|kind| {
                let name = kind.picture.path().file_stem().unwrap();
                let name = name.to_str().unwrap();
                (name, kind.picture.frames(), kind.lit)
            })
            .collect();
        let expected: &[_] = match block.code.as_str() {
            "base:fire-pit-lit"
            | "base:kiln-lit"
            | "base:oven-lit"
            | "base:forge-lit"
            | "base:firewood-pile-lit" => &[
                ("smoke", 0, true),
                ("flame_tongue", 8, false),
                ("flame_core", 0, false),
                ("spark", 0, false),
            ],
            // The bricks hide the flames.
            "base:bloomery-lit"
            | "base:fire-grate-lit"
            | "base:kiln-hearth-lit" => {
                &[("smoke", 0, true), ("spark", 0, false)]
            },
            // Belts slip on any pulley, but only this one can hold the smoke of that.
            "base:cooking-pot-water"
            | "base:cooking-pot-brine"
            | "base:pulley-upright" => &[("smoke", 0, true)],
            _ => &[],
        };
        assert_eq!(kinds, expected, "{}", block.code);
    }
}

/// What a file leaves out has no effect, and colors keep their opacity.
#[test]
fn particles_know_their_defaults() {
    let dir = Fixtures::burning();
    let blocks = Fixtures::load(dir.path()).unwrap();
    let [flame] = &Fixtures::block(&blocks, "test:fire").art.particles[..]
    else {
        panic!("one kind");
    };
    assert_eq!(flame.alive(), 20.);
    assert_eq!(flame.space, [4., 0., 4., 12., 8., 12.]);
    assert_eq!(
        flame.colors,
        [[255, 128, 0, 192], [255, 128, 0, 0]].map(ParticleColor)
    );
    assert_eq!(flame.accel.to_array(), [0.; 3]);
    let rest = [flame.drag, flame.sway, flame.gather, flame.add, flame.turn];
    assert_eq!(rest, [0.; 5]);
    assert!(!flame.lit);
    let picture = dir.path().canonicalize().unwrap();
    let picture = picture.join("test/textures/flame.png");
    assert_eq!(flame.picture, TextureRef::Static(picture));
}

/// Each mistake names its file and the field, down to the wrong color.
#[test]
fn particles_are_checked() {
    let dir = Fixtures::burning();
    for (field, value, expected) in [
        ("rate", json!(0), "rate"),
        ("rate", json!(-1), "rate"),
        ("rate", json!(1e100), "rate"),
        ("box", json!([4, 0, 4, 12, 8]), "box"),
        ("box", json!([4, 9, 4, 12, 8, 12]), "box"),
        ("box", json!([4, 0, 4, 12, 49, 12]), "box"),
        ("life", json!([2, 1]), "life"),
        ("life", json!([0, 1]), "life"),
        ("life", json!([1, 11]), "life"),
        ("speed", json!([[0, 2, 0], [0, 1, 0]]), "speed"),
        ("speed", json!([[0, 0, 0], [0, 17, 0]]), "speed"),
        ("size", json!([]), "size"),
        ("size", json!([0.5, -0.1]), "size"),
        ("size", json!([4.5]), "size"),
        ("size", json!(vec![0.5; 9]), "size"),
        ("colors", json!([]), "colors"),
        ("colors", json!(vec!["#FFFFFFFF"; 9]), "colors"),
        ("colors", json!(["#FFFFFFFF", "#FFFFFF"]), "colors[1]"),
        ("colors", json!(["#FFFFFFFG"]), "colors[0]"),
        ("accel", json!([0, 65, 0]), "accel"),
        ("drag", json!(-1), "drag"),
        ("sway", json!(65), "sway"),
        ("gather", json!(-0.5), "gather"),
        ("add", json!(1.1), "add"),
        ("turn", json!(181), "turn"),
        ("lit", json!("yes"), "lit"),
        ("texture", json!("missing"), "texture"),
        ("glow", json!(1), "glow"),
    ] {
        let mut flame = Fixtures::flame();
        flame[field] = value;
        // The second entry proves that the place in the list is named as well.
        let kinds = json!([Fixtures::flame(), flame]);
        Fixtures::change(&dir, "blocks/fire", "particles", kinds);
        let place = format!("particles[1].{expected}");
        Fixtures::rejected(&dir, "blocks/fire", &place, &[]);
    }
    let mut bare = Fixtures::flame();
    bare.as_object_mut().unwrap().remove("texture");
    Fixtures::change(&dir, "blocks/fire", "particles", json!([bare]));
    Fixtures::rejected(&dir, "blocks/fire", "particles[0]", &["texture"]);
}

/// All frames come from one sheet, which has room for a few sizes only.
#[test]
fn particle_pictures_have_square_frames() {
    let dir = Fixtures::burning();
    let strip = json!({"strip": "flame"});
    for (texture, width, height, frames) in [
        (json!("flame"), 16, 16, Some(0)),
        (json!("flame"), 64, 64, Some(0)),
        (json!("flame"), 32, 64, None),
        (json!("flame"), 8, 8, None),
        (json!("flame"), 24, 24, None),
        (strip.clone(), 32, 128, Some(4)),
        (strip.clone(), 32, 96, None),
        (strip, 128, 256, None),
    ] {
        Fixtures::picture(&dir, width, height);
        let mut flame = Fixtures::flame();
        flame["texture"] = texture;
        Fixtures::change(&dir, "blocks/fire", "particles", json!([flame]));
        if let Some(frames) = frames {
            let content = Content::load(dir.path()).unwrap();
            let fire = Fixtures::block(&content.blocks, "test:fire");
            assert_eq!(fire.art.particles[0].picture.frames(), frames);
        } else {
            let place = "particles[0].texture";
            Fixtures::rejected(&dir, "blocks/fire", place, &["frames"]);
        }
    }
}

/// A single block cannot fill the screen with particles.
#[test]
fn particles_of_a_block_are_limited() {
    let dir = Fixtures::burning();
    let mut flame = Fixtures::flame();
    // Each of them lives for up to two seconds.
    for (rate, kinds, fine) in [
        (100, 1, true),
        (101, 1, false),
        (25, 4, true),
        (26, 4, false),
        (1, 5, false),
    ] {
        flame["rate"] = json!(rate);
        let kinds = json!(vec![flame.clone(); kinds]);
        Fixtures::change(&dir, "blocks/fire", "particles", kinds);
        if fine {
            Fixtures::load(dir.path()).unwrap();
        } else {
            Fixtures::rejected(&dir, "blocks/fire", "particles", &["200"]);
        }
    }
}
