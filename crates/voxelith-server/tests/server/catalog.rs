use super::harness::TestWorld;
use std::{collections::HashSet, fs};
use voxelith_core::GameMode;
use voxelith_server::{Catalog, WorldRules};

/// Unsafe names and collisions must produce distinct, portable direct children.
#[test]
fn folder_names_are_sanitized_and_unique() {
    let root = TestWorld::new();
    let saves = &root.0.world_dir;
    let catalog = Catalog::new(saves.clone());
    let mut seen = HashSet::new();
    for name in [
        "../x",
        "a/b",
        "a\\b",
        "   ",
        &"树".repeat(300),
        "🌲",
        "World",
        "world",
        ".",
        "..",
        "a/b",
    ] {
        let dir = catalog.new_folder(name);
        let folder = dir.file_name().unwrap().to_str().unwrap();
        assert!(!folder.contains(['/', '\\']));
        assert!(seen.insert(folder.to_lowercase()));
        fs::create_dir(&dir).unwrap();
        assert_eq!(
            dir.canonicalize().unwrap().parent(),
            Some(saves.canonicalize().unwrap().as_path())
        );
    }
}

/// Read only the headers and keep corrupt directories available for removal.
#[test]
fn catalog_lists_sorts_and_marks_unreadable() {
    let root = TestWorld::new();
    let catalog = Catalog::new(root.0.world_dir.clone());
    let fixture = TestWorld::new();
    fixture.files().unwrap();
    let mut meta = fixture.metadata();
    for time in [3, 1, 2] {
        let name =
            Catalog::unique_name(&catalog.list(), WorldRules::DEFAULT_NAME);
        let dir = catalog.new_folder(&name);
        fs::create_dir(&dir).unwrap();
        meta["last_played"] = time.into();
        meta["rules"]["name"] = name.into();
        fs::write(dir.join("world.json"), meta.to_string()).unwrap();
    }
    assert_eq!(
        Catalog::unique_name(&catalog.list(), WorldRules::DEFAULT_NAME),
        "New World (4)"
    );
    let bad = catalog.new_folder("bad");
    fs::create_dir(&bad).unwrap();
    fs::write(bad.join("world.json"), b"{").unwrap();
    let entries = catalog.list();
    assert_eq!(entries.len(), 4);
    for (entry, (time, name)) in entries.iter().zip([
        (3, WorldRules::DEFAULT_NAME),
        (2, "New World (3)"),
        (1, "New World (2)"),
    ]) {
        let summary = entry.summary.as_ref().unwrap();
        assert_eq!(summary.last_played, time);
        assert_eq!(summary.name, name);
        assert_eq!(summary.game_mode, GameMode::Survival);
        assert_eq!(entry.dir, root.0.world_dir.join(&entry.folder));
    }
    assert!(
        entries[3]
            .summary
            .as_ref()
            .unwrap_err()
            .contains("world.json")
    );
    assert_eq!(entries[3].dir, bad);
    catalog.delete(&bad).unwrap();
}

/// A calendar that no menu offers could stop the clock, so nobody gets to play in it.
#[test]
fn a_foreign_calendar_makes_a_world_unreadable() {
    let world = TestWorld::new();
    drop(world.files().unwrap());
    world.wait_for_writer();
    let root = world.0.world_dir.parent().unwrap().to_owned();
    let folder = world.0.world_dir.file_name().unwrap().to_owned();
    let summary = || {
        let entries = Catalog::new(root.clone()).list();
        let entry = entries.into_iter().find(|entry| *entry.folder == folder);
        entry.unwrap().summary
    };
    let days = WorldRules::MINUTES_PER_DAY;
    let months = WorldRules::DAYS_PER_MONTH;
    for (field, good, bad) in [
        (
            "minutes_per_day",
            [*days.start(), *days.end()],
            [days.start() - 1., 1e14],
        ),
        (
            "days_per_month",
            [*months.start(), *months.end()].map(f64::from),
            [months.start() - 1, months.end() + 1].map(f64::from),
        ),
    ] {
        let pointer = format!("/rules/calendar/{field}");
        let old = world.metadata().pointer(&pointer).unwrap().clone();
        let write = |value: f64| {
            // Whole days have to stay whole numbers in the file.
            if field == "days_per_month" {
                world.set_metadata(&pointer, value.round() as i64);
            } else {
                world.set_metadata(&pointer, value);
            }
        };
        for value in good {
            write(value);
            assert!(summary().is_ok(), "{field} {value}");
            drop(world.files().unwrap());
            world.wait_for_writer();
        }
        for value in bad {
            write(value);
            let reason = summary().unwrap_err();
            assert!(reason.contains("calendar"), "{reason}");
            let reason = world.files().err().unwrap().to_string();
            assert!(reason.contains("calendar"), "{reason}");
        }
        world.set_metadata(&pointer, old);
    }
}

/// Mutations must preserve the folder identity and reject unrelated paths.
#[test]
fn catalog_rename_and_delete() {
    let root = TestWorld::new();
    let saves = root.0.world_dir.join("saves");
    let catalog = Catalog::new(saves.clone());
    let mut config = root.0.clone();
    config.world_dir = catalog.new_folder("first");
    TestWorld::create(&config).unwrap();
    let dir = &config.world_dir;
    let read = || {
        serde_json::from_slice::<serde_json::Value>(
            &fs::read(dir.join("world.json")).unwrap(),
        )
        .unwrap()
    };
    let mut expected = read();
    // A rename must not discard unknown rules or supply missing ones.
    for field in ["game_mode", "death_penalty", "pvp", "unknown"] {
        let mut invalid = expected.clone();
        if field == "unknown" {
            invalid["rules"][field] = true.into();
        } else {
            invalid["rules"].as_object_mut().unwrap().remove(field);
        }
        fs::write(dir.join("world.json"), invalid.to_string()).unwrap();
        assert!(catalog.rename(dir, "invalid").is_err());
        assert_eq!(read(), invalid);
    }
    fs::write(dir.join("world.json"), expected.to_string()).unwrap();
    // Never write through a stale temporary link.
    let outside = root.0.world_dir.join("outside");
    fs::write(&outside, "unchanged").unwrap();
    fs::hard_link(&outside, dir.join("world.json.tmp")).unwrap();
    expected["rules"]["name"] = "renamed".into();
    catalog.rename(dir, "renamed").unwrap();
    assert_eq!(read(), expected);
    assert_eq!(fs::read_to_string(outside).unwrap(), "unchanged");
    assert!(catalog.delete(&saves.join("..")).is_err());
    assert!(catalog.delete(&saves).is_err());
    assert!(catalog.delete(&root.0.world_dir).is_err());
    assert!(catalog.delete(&dir.join("chunks")).is_err());
    #[cfg(unix)]
    {
        let link = saves.join("link");
        std::os::unix::fs::symlink(&root.0.world_dir, &link).unwrap();
        // Listing skips directory links, but all links reserve their names for creation.
        let dangling = saves.join("dangling");
        std::os::unix::fs::symlink(saves.join("missing"), &dangling).unwrap();
        assert_eq!(catalog.list().len(), 1);
        assert_eq!(catalog.new_folder("link"), saves.join("link (2)"));
        assert_eq!(catalog.new_folder("dangling"), saves.join("dangling (2)"));
        assert!(catalog.delete(&link).is_err());
        assert!(catalog.rename(&link, "escaped").is_err());
    }
    catalog.delete(dir).unwrap();
    assert!(!dir.exists());
}
