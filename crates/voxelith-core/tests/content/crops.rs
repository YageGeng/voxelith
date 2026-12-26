use std::{fs, os::unix::fs::symlink, path::Path};

use glam::IVec3;
use serde_json::Value;
use voxelith_core::{
    BlockId, BlockPos, BlockRegistry, CellState, Chunk, Content, ContentError,
    Farm, FarmWater, FarmWeather, Fertility, LocalIndex,
};

use super::Fixtures;

impl Fixtures {
    /// Load the shipped pack with another growing time for the carrot.
    fn carrot_days(days: f64) -> Result<Content, ContentError> {
        let shipped = Path::new(BlockRegistry::BUNDLED_CONTENT);
        let shipped =
            fs::canonicalize(shipped.join("base")).expect("a copy of the pack");
        let root = tempfile::tempdir().expect("a copy of the pack");
        let pack = root.path().join("base");
        fs::create_dir(&pack).expect("a copy of the pack");
        for entry in fs::read_dir(&shipped).expect("a copy of the pack") {
            let entry = entry.expect("a copy of the pack");
            if entry.file_name() != "crops" {
                symlink(entry.path(), pack.join(entry.file_name()))
                    .expect("a copy of the pack");
            }
        }
        fs::create_dir(pack.join("crops")).expect("a copy of the pack");
        for entry in
            fs::read_dir(shipped.join("crops")).expect("a copy of the pack")
        {
            let entry = entry.expect("a copy of the pack");
            let file = pack.join("crops").join(entry.file_name());
            fs::copy(entry.path(), file).expect("a copy of the pack");
        }
        let file = pack.join("crops/carrot.json");
        let mut crop: Value = serde_json::from_slice(
            &fs::read(&file).expect("a copy of the pack"),
        )
        .expect("a copy of the pack");
        *crop.get_mut("days").expect("the days of a crop") = days.into();
        fs::write(file, crop.to_string()).expect("a copy of the pack");
        Content::load(root.path())
    }

    /// Grow a crop in perfect weather, and count the hours until it is ripe.
    fn ripening(
        content: &Content,
        crop: &str,
        fertility: Fertility,
        mut each_hour: impl FnMut(&Farm),
    ) -> u32 {
        let blocks = &content.blocks;
        let mut plant = blocks
            .id(&format!("base:crop-{crop}-1"))
            .expect("a shipped crop");
        let crop = blocks.crop(plant).expect("a shipped crop");
        let mut farm = Farm::tilled(fertility, FarmWater::Fresh(1), 0);
        let [low, high] = crop.temperature;
        let weather = FarmWeather {
            temperature: low.midpoint(high),
            rain: false,
            buried: false,
        };
        while !crop.is_ripe(plant) {
            if let Some(next) =
                farm.advance(fertility, Some((crop, plant)), weather)
            {
                plant = next;
            }
            each_hour(&farm);
        }
        farm.settled
    }
}

/// Everything right means exactly the days of the file, for every shipped crop.
#[test]
fn crops_ripen_on_the_hour() {
    let content = Fixtures::bundled();
    for (crop, days) in [("carrot", 9), ("grain", 18), ("flax", 18)] {
        let file = content
            .blocks
            .id(&format!("base:crop-{crop}-1"))
            .and_then(|id| content.blocks.crop(id));
        assert!((file.unwrap().days - days as f32).abs() < 1e-6, "{crop}");
        let hours =
            Fixtures::ripening(&content, crop, Fertility::Medium, |_| ());
        assert_eq!(hours, days * 24, "{crop}");
    }
}

/// A crop in a hurry must not outgrow its record, which nobody could read back.
#[test]
fn a_stage_takes_longer_than_an_hour() {
    for days in [-1., 0., 0.1, 0.23959, 0.2396, 0.23999] {
        let error = Fixtures::carrot_days(days).err();
        let error = error.expect("too fast").to_string();
        assert!(error.contains("carrot.json"), "{error}");
        assert!(error.contains("days"), "{error}");
        assert!(error.contains("at least 0.24"), "{error}");
    }
    let content = Fixtures::carrot_days(0.24).expect("the fastest crop");
    let soil = content.blocks.id("base:farmland-high").unwrap();
    let index = LocalIndex::new(1, 2, 3);
    let save = |farm: &Farm| {
        let mut chunk = Chunk::uniform(BlockId::AIR);
        chunk.set_environment(index, soil);
        chunk.farms.insert(index, *farm);
        let bytes = chunk.to_saved_bytes(&content);
        let read = Chunk::from_saved_bytes(&bytes, &content).unwrap();
        assert_eq!(read.farms.get(&index), Some(farm));
    };
    let hours = Fixtures::ripening(&content, "carrot", Fertility::High, save);
    assert_eq!(hours, 6);
}

/// Water reaches a field through the soil and through its own crop, and by no other way.
#[test]
fn only_a_field_and_its_crop_take_water() {
    let content = Fixtures::bundled();
    let blocks = &content.blocks;
    let id = |code: &str| blocks.id(&format!("base:{code}")).expect(code);
    let soil = BlockPos(IVec3::new(4, 70, -3));
    let above = BlockPos(soil.0 + IVec3::Y);
    let find = |pos, ground: &str, top: CellState| {
        blocks.watered(pos, |at| match at {
            _ if at == soil => Some(id(ground).into()),
            _ if at == above => Some(top),
            _ => None,
        })
    };
    let crop = CellState::from(id("crop-carrot-3"));
    let buried = CellState {
        block: id("snow-layer-1"),
        inner: Some(crop.block),
    };
    for (ground, top, expected) in [
        ("farmland-low", crop, [true, true]),
        // Somebody took the crop a moment ago.
        ("farmland-low", BlockId::AIR.into(), [true, false]),
        ("farmland-low", id("fire-pit").into(), [true, false]),
        ("farmland-low", id("wild-carrot").into(), [true, false]),
        ("farmland-low", id("crop-dead").into(), [true, false]),
        ("farmland-low", buried, [true, false]),
        ("soil-low", crop, [false, false]),
    ] {
        let found = [soil, above].map(|pos| find(pos, ground, top));
        let expected = expected.map(|yes| yes.then_some(soil));
        assert_eq!(found, expected, "{ground} below {top:?}");
    }
}
