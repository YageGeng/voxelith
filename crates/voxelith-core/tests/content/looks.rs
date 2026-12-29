//! Blocks that turn, join their neighbours, take two cells or open.
use glam::ivec3;
use serde_json::{Value, json};
use voxelith_core::{
    BlockId, BlockRegistry, CHUNK_LAYERS, CellState, Chunk, ChunkPos, Content,
    DropEntry, Face, Facing, Flow, Partner, ShapeBox,
};

use super::Fixtures;

impl Fixtures {
    /// Build a pack with a turning door of two halves, a fence, a gate and a bed.
    fn camp() -> tempfile::TempDir {
        let dir = Self::plants();
        for side in ["north", "east", "south", "west", "up", "down", "rail"] {
            let path = dir.path().join(format!("test/textures/{side}.png"));
            std::fs::write(path, []).expect("write texture");
        }
        let sides = json!({
            "north": "north", "east": "east", "south": "south",
            "west": "west", "up": "up", "down": "down"
        });
        let closed = json!({"boxes": [[0, 0, 13, 16, 16, 16]]});
        let open = json!({"boxes": [[0, 0, 0, 3, 16, 16]]});
        let half = |block| json!({"block": block, "at": "up"});
        for (code, block) in [
            (
                "door",
                json!({
                    "shape": closed, "support": "below", "models": ["leaf"],
                    "state": {
                        "partner": half("door-upper"), "toggles": "door-open"
                    }
                }),
            ),
            ("door-upper", json!({"shape": closed, "no_item": true})),
            (
                "door-open",
                json!({
                    "shape": open, "support": "below", "no_item": true,
                    "porous": true,
                    "state": {"partner": half("door-open-upper")},
                    "drops": [{"item": "door", "count": [1, 1], "chance": 1}]
                }),
            ),
            (
                "door-open-upper",
                json!({"shape": open, "no_item": true, "porous": true}),
            ),
            (
                "bed",
                json!({
                    "shape": {"boxes": [[0, 0, 0, 16, 8, 16]]},
                    "state": {
                        "partner": {"block": "bed-head", "at": "front"},
                        "furniture": "bed"
                    }
                }),
            ),
            (
                "bed-head",
                json!({
                    "shape": {"boxes": [[0, 0, 4, 16, 9, 16]]}, "no_item": true
                }),
            ),
            (
                "gate",
                json!({
                    "shape": {"boxes": [[0, 0, 7, 16, 16, 9]]},
                    "state": {"connects": "fence"}, "porous": true
                }),
            ),
        ] {
            Self::write_block(&dir, code, block);
            let file = format!("blocks/{code}");
            Self::change(&dir, &file, "solid", true);
            Self::change(&dir, &file, "state.facing", true);
            Self::change(&dir, &file, "textures", sides.clone());
        }
        let fence = json!({
            "solid": true, "textures": sides, "porous": true,
            "shape": {"boxes": [[6, 0, 6, 10, 16, 10]]},
            "state": {"connects": "fence", "arms": {"boxes": [
                {"box": [7, 6, 0, 9, 9, 6], "texture": "rail"},
                {"box": [7, 12, 0, 9, 15, 6], "no_collision": true}
            ]}}
        });
        Self::write_block(&dir, "fence", fence);
        dir
    }
}

/// Bounds, face textures and cards all turn clockwise, and only the north look is an item.
#[test]
fn one_file_shows_four_directions() {
    let dir = Fixtures::camp();
    let content = Content::load(dir.path()).unwrap();
    let blocks = &content.blocks;
    let door = blocks.id("test:door").unwrap();
    let looks = &blocks.def(door).unwrap().state.as_ref().unwrap().looks;
    assert_eq!(looks.len(), 4);
    let corner =
        Fixtures::block(blocks, "test:door").art.models[0].0[0].corners[0];
    // The panel is on the side of the player, who faces the other way.
    for (facing, suffix, bounds, names, foot) in [
        (
            Facing::North,
            "",
            [0, 0, 13, 16, 16, 16],
            ["north", "south", "east", "west"],
            [0.25, 0.5],
        ),
        (
            Facing::East,
            "-east",
            [0, 0, 0, 3, 16, 16],
            ["west", "east", "north", "south"],
            [0.5, 0.25],
        ),
        (
            Facing::South,
            "-south",
            [0, 0, 0, 16, 16, 3],
            ["south", "north", "west", "east"],
            [0.75, 0.5],
        ),
        (
            Facing::West,
            "-west",
            [13, 0, 0, 16, 16, 16],
            ["east", "west", "south", "north"],
            [0.5, 0.75],
        ),
    ] {
        let code = format!("test:door{suffix}");
        let id = blocks.id(&code).unwrap();
        assert_eq!(blocks.faced(door, facing), Some(id));
        let def = blocks.def(id).unwrap();
        assert_eq!(
            (&def.state.as_ref().unwrap().looks, def.facing()),
            (looks, Some(facing))
        );
        assert_eq!(def.shape.boxes(), [ShapeBox::try_from(bounds).unwrap()]);
        assert_eq!(def.art.part_facings[..], [facing]);
        let stem = |at: usize| {
            let path = def.art.textures[at].path();
            path.file_stem().unwrap().to_str().unwrap()
        };
        assert_eq!([0, 1].map(stem), ["up", "down"]);
        // The remaining textures follow Face::ALL: north, south, east and west.
        assert_eq!([2, 3, 4, 5].map(stem), names, "{code}");
        // The panel closes the side behind the player and nothing else.
        let behind = Face::from(facing).opposite();
        assert_eq!(def.shape.covered_faces(), 1 << behind as u8, "{code}");
        let turned = def.art.models[0].0[0].corners[0];
        assert!((turned.x - foot[0]).abs() < 1e-6, "{code} {turned}");
        assert!((turned.z - foot[1]).abs() < 1e-6, "{code} {turned}");
        assert!((turned.y - corner.y).abs() < 1e-6);
        // Every look pays with the one item, and has the name of its block.
        let item = content.items.id("test:door").unwrap();
        assert_eq!(def.mining.drops, [DropEntry::one(item)]);
        assert_eq!(def.no_item, facing != Facing::North);
        assert_eq!(content.items.id(&code).is_some(), !def.no_item);
        assert_eq!(def.family(), "test:door");
    }
}

/// Headings between two directions choose the nearer one, also after many turns.
#[test]
fn players_face_the_nearest_direction() {
    use std::f32::consts::{FRAC_PI_2, TAU};
    for (turns, facing) in [
        (0., Facing::North),
        (0.45, Facing::North),
        (-0.55, Facing::East),
        (-1., Facing::East),
        (2., Facing::South),
        (-2., Facing::South),
        (1., Facing::West),
        (3.4, Facing::East),
    ] {
        for round in [-3., 0., 5.] {
            let yaw = turns * FRAC_PI_2 + round * TAU;
            assert_eq!(Facing::from_yaw(yaw), facing, "{turns} {round}");
        }
    }
}

/// Each side with an arm has all of its boxes, textures and gaps in the collision.
#[test]
fn fences_have_sixteen_forms() {
    let blocks = Fixtures::load(Fixtures::camp().path()).unwrap();
    let fence = Fixtures::block(&blocks, "test:fence");
    let looks = &fence.state.as_ref().unwrap().looks;
    assert_eq!(looks.len(), 16);
    let rails = [
        [7, 6, 0, 9, 9, 6],
        [10, 6, 7, 16, 9, 9],
        [7, 6, 10, 9, 9, 16],
        [0, 6, 7, 6, 9, 9],
    ];
    for (mask, &id) in looks.iter().enumerate() {
        let def = blocks.def(id).unwrap();
        let sides: Vec<_> = Facing::ALL
            .into_iter()
            .filter(|&side| mask & (1 << side as usize) != 0)
            .collect();
        let letters: String = sides
            .iter()
            .filter_map(|side| side.name().chars().next())
            .collect();
        let suffix = if mask == 0 { "" } else { "-" };
        assert_eq!(def.code, format!("test:fence{suffix}{letters}"));
        assert_eq!(def.no_item, mask != 0);
        assert_eq!(def.shape.boxes().len(), 1 + 2 * sides.len());
        // The upper rail is only for show.
        assert_eq!(def.shape.collision_boxes().count(), 1 + sides.len());
        for (at, &side) in sides.iter().enumerate() {
            let rail = ShapeBox::try_from(rails[side as usize]).unwrap();
            let part = 1 + 2 * at;
            assert_eq!(def.shape.boxes()[part], rail, "{}", def.code);
            assert_eq!(def.art.part_facings[part], side);
            let texture = def.art.part_textures[part].as_ref().unwrap();
            assert!(texture.path().ends_with("rail.png"));
            assert_eq!(def.art.part_textures[part + 1], None);
        }
    }
}

/// Arms reach for the group and for solid sides, and wait for unknown neighbours.
#[test]
fn fences_join_the_right_neighbours() {
    let blocks = Fixtures::load(Fixtures::camp().path()).unwrap();
    let id = |code: &str| blocks.id(&format!("test:{code}")).unwrap();
    let fence = id("fence");
    for (neighbor, joins) in [
        ("fence", true),
        ("fence-nesw", true),
        ("gate", true),
        ("gate-east", true),
        ("andesite", true),
        ("plant", false),
        ("bed", false),
    ] {
        for side in Facing::ALL {
            let look = blocks.joined(fence, |face| {
                Some(if face == side.into() {
                    id(neighbor)
                } else {
                    BlockId::AIR
                })
            });
            let form = format!("fence-{}", side.name().split_at(1).0);
            let expected = if joins { id(&form) } else { fence };
            assert_eq!(look, expected, "{neighbor} {side:?}");
        }
    }
    // A closed door has one solid side, which is only good for a fence behind it.
    for (side, joins) in [(Face::North, true), (Face::South, false)] {
        let look = blocks.joined(fence, |face| {
            Some(if face == side {
                id("door")
            } else {
                BlockId::AIR
            })
        });
        assert_eq!(look != fence, joins, "{side:?}");
    }
    assert_eq!(blocks.joined(id("fence-es"), |_| None), id("fence-es"));
    let air = |_| Some(BlockId::AIR);
    assert_eq!(blocks.joined(id("fence-es"), air), fence);
    for code in ["gate-east", "andesite", "door"] {
        assert_eq!(blocks.joined(id(code), |_| Some(fence)), id(code));
    }
}

/// Halves and open looks agree on the direction, also under the IDs of a server.
#[test]
fn halves_and_toggles_keep_the_direction() {
    let content = Fixtures::content(Fixtures::camp().path()).unwrap();
    let mut codes = content.blocks.codes();
    codes[1..].reverse();
    let remote = Fixtures::negotiated(&content, &codes).unwrap();
    for blocks in [&content.blocks, &remote] {
        let id = |code: String| blocks.id(&code).expect(&code);
        let def = |id| blocks.def(id).unwrap();
        for facing in Facing::ALL {
            let look = |code: &str| {
                blocks.faced(id(format!("test:{code}")), facing).unwrap()
            };
            let suffix = match facing {
                Facing::North => String::new(),
                _ => format!("-{}", facing.name()),
            };
            assert_eq!(look("door"), id(format!("test:door{suffix}")));
            let front = Face::from(facing);
            for (main, other, side) in [
                ("door", "door-upper", Face::Up),
                ("door-open", "door-open-upper", Face::Up),
                ("bed", "bed-head", front),
            ] {
                let [main, other] = [main, other].map(look);
                for (half, block, side) in
                    [(main, other, side), (other, main, side.opposite())]
                {
                    let partner = Some(Partner { block, side });
                    assert_eq!(def(half).partner(), partner);
                }
            }
            for (closed, open) in
                [("door", "door-open"), ("door-upper", "door-open-upper")]
            {
                let [closed, open] = [closed, open].map(look);
                assert_eq!(def(closed).toggles(), Some(open));
                assert_eq!(def(open).toggles(), Some(closed));
            }
            // Only the right lower half carries an upper one.
            let [lower, upper] = ["door", "door-upper"].map(look);
            assert!(blocks.is_attached(upper, lower.into(), None));
            for other in ["door-open", "andesite"] {
                let other = CellState::from(look(other));
                assert!(!blocks.is_attached(upper, other, None));
            }
        }
        let fence = id("test:fence".into());
        let all = |_| Some(fence);
        assert_eq!(blocks.joined(fence, all), id("test:fence-nesw".into()));
    }
    // With looks missing, no direction may point at a block in an old slot.
    let codes = ["core:air", "test:door"].map(String::from);
    let partial = Fixtures::negotiated(&content, &codes).unwrap();
    let door = partial.id("test:door").unwrap();
    let def = partial.def(door).unwrap();
    assert_eq!((def.partner(), def.toggles()), (None, None));
    assert_eq!(partial.faced(door, Facing::North), None);
}

/// Contradictory files fail at the field that is wrong.
#[test]
fn impossible_looks_rejected() {
    let boxes = |count| json!({"boxes": vec![[0, 0, 0, 1, 1, 1]; count]});
    let half = |block: &str, at: &str| json!({"block": block, "at": at});
    for (block, field, value, blamed) in [
        ("plant", "state.facing", json!(true), "state.facing"),
        ("door", "random_rotation", json!(true), "state.facing"),
        ("door", "state.arms", boxes(1), "state.facing"),
        (
            "rock",
            "state.partner",
            half("bed-head", "front"),
            "state.partner.at",
        ),
        ("fence", "state.connects", Value::Null, "state.arms"),
        ("fence", "state.arms", json!("cube"), "state.arms"),
        ("fence", "state.arms", boxes(4), "state.arms"),
        ("rock", "insulation", json!(1.5), "insulation"),
        ("rock", "insulation", json!(-0.1), "insulation"),
        (
            "bed",
            "state.partner",
            half("door-upper", "front"),
            "state.partner",
        ),
        (
            "bed",
            "state.partner",
            half("gate", "front"),
            "state.partner",
        ),
        ("door", "state.furniture", json!("bed"), "state.furniture"),
        ("rock", "state.furniture", json!("bed"), "state.furniture"),
        ("rock", "state.furniture", json!("sign"), "state.furniture"),
        ("door", "state.toggles", json!("door"), "state.toggles"),
        ("door", "state.toggles", json!("gate"), "state.toggles"),
        ("door", "state.toggles", json!("missing"), "state.toggles"),
        (
            "bed-head",
            "state.furniture",
            json!("sign"),
            "state.partner",
        ),
    ] {
        let dir = Fixtures::camp();
        let file = format!("blocks/{block}");
        Fixtures::change(&dir, &file, field, value.clone());
        let message = Fixtures::load(dir.path())
            .expect_err(&format!("{block} {field} {value}"))
            .to_string();
        let place = format!(".json at {blamed}: ");
        assert!(message.contains(&place), "{field} {value}: {message}");
        // Only the reason tells that the other file has to change.
        if block == "bed-head" {
            let reason = "the other half of a bed cannot have state.furniture";
            assert!(message.contains(reason), "{message}");
        }
    }
}

/// Rain falls through porous blocks and what has neither bulk nor shade.
#[test]
fn porous_blocks_give_no_shelter() {
    let blocks = Fixtures::load(Fixtures::camp().path()).unwrap();
    let sheltered = |roof: BlockId| {
        let column: Vec<_> = (0..CHUNK_LAYERS)
            .map(|layer| {
                let mut chunk = Chunk::uniform(BlockId::AIR);
                if layer == 3 {
                    let pos = voxelith_core::BlockPos(ivec3(5, 0, 5));
                    chunk.set_edited(pos.local(), roof);
                }
                chunk
            })
            .collect();
        blocks.is_sheltered(
            voxelith_core::BlockPos(ivec3(5, 40, 5)),
            |pos: ChunkPos| {
                let layer = usize::try_from(pos.0.y).unwrap();
                column.get(layer).map(|chunk| &chunk.cells)
            },
        )
    };
    for (code, stops) in [
        ("andesite", true),
        ("door-upper-west", true),
        ("door-open-upper-west", false),
        ("fence-nesw", false),
        ("gate", false),
        ("plant", false),
        ("bed", true),
    ] {
        let id = blocks.id(&format!("test:{code}")).unwrap();
        assert_eq!(blocks.stops_rain(id), stops, "{code}");
        assert_eq!(sheltered(id), stops, "{code}");
    }
    assert!(!BlockRegistry::stops_rain(&blocks, BlockId::AIR));
}

/// A channel is closed on every side without a neighbour, opens into its own kind and into
/// water, and has the same sixteen forms when it is full.
#[test]
fn channels_open_into_channels_and_water() {
    let content = Fixtures::bundled();
    let blocks = &content.blocks;
    let id = |code: &str| blocks.id(&format!("base:{code}")).expect(code);
    let channel = id("water-channel");
    for (neighbor, joins) in [
        ("water-channel", true),
        ("water-channel-wet-ns", true),
        ("sluice-gate-east", true),
        ("sluice-gate-open-wet", true),
        ("water-fresh", true),
        ("granite", false),
        ("farmland-medium", false),
        ("fence-planks", false),
        ("copper-fence", false),
    ] {
        let neighbor = id(neighbor);
        let look = blocks.joined(channel, |face| {
            Some(if face == Face::East {
                neighbor
            } else {
                BlockId::AIR
            })
        });
        let expected = if joins {
            id("water-channel-e")
        } else {
            channel
        };
        assert_eq!(look, expected, "{neighbor:?}");
    }
    // Copper fences and wooden ones belong to the same group.
    let fence = id("copper-fence");
    let joined = blocks.joined(fence, |_| Some(id("fence-planks")));
    assert_eq!(joined, id("copper-fence-nesw"));
    let looks = |code: &str| {
        let state = blocks.def(id(code)).unwrap().state.as_ref();
        state.unwrap().looks.clone()
    };
    let [dry, wet] = ["water-channel", "water-channel-wet"].map(looks);
    // Water in a channel makes no other roof or wall of it.
    for (id, def) in blocks.iter() {
        if let Some(Flow::Dry(other) | Flow::Wet(other)) = def.flow() {
            assert!(blocks.shelters_alike(id, other), "{}", def.code);
        }
    }
    assert!(!blocks.shelters_alike(id("water-channel"), BlockId::AIR));
    assert_eq!((dry.len(), wet.len()), (16, 16));
    for (mask, (&dry, &wet)) in dry.iter().zip(&*wet).enumerate() {
        let [empty, full] = [dry, wet].map(|it| blocks.def(it).unwrap());
        assert_eq!(empty.flow(), Some(Flow::Dry(wet)), "{}", empty.code);
        assert_eq!(full.flow(), Some(Flow::Wet(dry)), "{}", full.code);
        // One box closes each side that leads nowhere.
        let ends = 4 - (mask as u32).count_ones() as usize;
        let open = blocks.def(id("water-channel-nesw")).unwrap();
        let least = open.shape.boxes().len();
        assert_eq!(empty.shape.boxes().len(), least + ends);
    }
    // Both looks of an open gate shut again, and the shut one opens empty.
    for facing in ["", "-east", "-south", "-west"] {
        let look = |code: &str| blocks.def(id(&format!("{code}{facing}")));
        let [shut, open, full] =
            ["sluice-gate", "sluice-gate-open", "sluice-gate-open-wet"]
                .map(|code| look(code).unwrap());
        let shut_id = id(&format!("sluice-gate{facing}"));
        let open_id = id(&format!("sluice-gate-open{facing}"));
        assert_eq!(shut.toggles(), Some(open_id));
        assert_eq!([open, full].map(|it| it.toggles()), [Some(shut_id); 2]);
        assert_eq!(shut.flow(), Some(Flow::Shut));
        assert!([shut, open, full].iter().all(|it| !it.is_fence()));
    }
    // A server numbers its blocks as it likes.
    let mut codes = blocks.codes();
    codes[1..].reverse();
    let other = Fixtures::negotiated(&content, &codes).unwrap();
    let there = |code: &str| other.id(&format!("base:{code}")).unwrap();
    let flow = other.def(there("water-channel-ns")).unwrap().flow();
    assert_eq!(flow, Some(Flow::Dry(there("water-channel-wet-ns"))));
}

/// Water needs a block of the same group to go to, and a look that nobody else fills.
#[test]
fn broken_channels_are_rejected() {
    let channel = |code: &str, state: Value| {
        json!({
            "code": code, "solid": true, "state": state,
            "shape": {"boxes": [[0, 0, 0, 16, 8, 16]]},
            "textures": {"all": "rock"},
        })
    };
    let wet = json!({"connects": "channel"});
    for (dry, full, key) in [
        (
            json!({"connects": "channel", "fills": "none"}),
            &wet,
            "fills",
        ),
        (
            json!({"connects": "channel", "fills": "dry"}),
            &wet,
            "fills",
        ),
        (json!({"connects": "ditch", "fills": "wet"}), &wet, "fills"),
        (json!({"fills": "wet"}), &wet, "fills"),
        (
            json!({"ends": {"boxes": [[0, 8, 0, 16, 16, 1]]}}),
            &wet,
            "ends",
        ),
    ] {
        let dir = Fixtures::camp();
        Fixtures::write(&dir, "blocks/dry", channel("dry", dry.clone()));
        Fixtures::write(&dir, "blocks/wet", channel("wet", full.clone()));
        let key = format!("state.{key}");
        Fixtures::rejected(&dir, "blocks/dry", &key, &[]);
    }
    let dir = Fixtures::camp();
    let dry = json!({"connects": "channel", "fills": "wet"});
    Fixtures::write(&dir, "blocks/dry", channel("dry", dry.clone()));
    Fixtures::write(&dir, "blocks/wet", channel("wet", wet));
    Fixtures::load(dir.path()).unwrap();
    // Two empty looks of the same full one.
    Fixtures::write(&dir, "blocks/other", channel("other", dry));
    Fixtures::rejected(&dir, "blocks/other", "state.fills", &["one other"]);
}
