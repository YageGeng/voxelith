//! Shipped language files and overlays from additional packs.
use std::{collections::BTreeMap, fs, path::Path};

use tempfile::tempdir;
use voxelith_core::{BlockRegistry, ContentError, Translations};

use crate::Fixtures;

/// Both shipped languages define the same keys and placeholders, and name every item.
#[test]
fn shipped_languages_are_complete() {
    let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
    // Interface texts stay in the game's own files and names in the pack's.
    for (dir, names_content) in [("../lang", false), ("base/lang", true)] {
        let [en, zh] = ["en_us", "zh_cn"].map(|code| {
            let file = root.join(dir).join(format!("{code}.json"));
            let table: BTreeMap<String, String> =
                serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
            table
                .into_iter()
                .map(|(key, text)| {
                    let mut names: Vec<_> = text
                        .split('{')
                        .skip(1)
                        .filter_map(|rest| {
                            Some(rest.split_once('}')?.0.to_owned())
                        })
                        .collect();
                    names.sort_unstable();
                    (key, names)
                })
                .collect::<BTreeMap<_, _>>()
        });
        assert_eq!(en, zh);
        // The materials of a kiln have names and measures only a pack knows, and so do the
        // meals. Its predators have their own advice for the dead.
        let of_pack = [
            "block.",
            "item.",
            "ore.",
            "tag.",
            "guide.",
            "animal.",
            "kiln.base.",
            "meal.base.",
            "death.base.",
            "ingredient.",
            "trader.",
        ];
        assert!(en.keys().all(|key| {
            names_content
                == of_pack.iter().any(|prefix| key.starts_with(prefix))
        }));
    }
    let content = Fixtures::bundled();
    let lang = Translations::load(root).unwrap();
    for (_, def) in content.items.iter() {
        // The key sets match, so naming an item in one language covers both.
        assert_ne!(lang.item_name("en_us", def), def.code);
    }
}

/// Later packs replace texts and add languages, and gaps fall back to English.
#[test]
fn packs_overlay_languages() {
    let root = tempdir().unwrap();
    for (file, json) in [
        ("a/pack.json", r#"{"id": "a"}"#),
        ("b/pack.json", r#"{"id": "b"}"#),
        ("a/lang/en_us.json", r#"{"menu.done": "A", "only.en": "E"}"#),
        ("b/lang/en_us.json", r#"{"menu.done": "B"}"#),
        ("b/lang/ja_jp.json", r#"{"language.name": "日本語"}"#),
        // Without its own name a file adds texts but no selectable language.
        ("b/lang/fr_fr.json", r#"{"menu.done": "C"}"#),
    ] {
        let path = root.path().join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, json).unwrap();
    }
    let lang = Translations::load(root.path()).unwrap();
    assert_eq!(lang.get("en_us", "menu.done"), Some("B"));
    assert_eq!(lang.get("zh_cn", "menu.done"), Some("完成"));
    assert_eq!(lang.get("zh_cn", "only.en"), Some("E"));
    assert_eq!(lang.get("zh_cn", "missing"), None);
    assert!(lang.languages().eq(["en_us", "ja_jp", "zh_cn"]));
    for (wanted, expected) in [
        ("ja_jp", "ja_jp"),
        ("zh_tw", "zh_cn"),
        ("fr_fr", "en_us"),
        ("c", "en_us"),
    ] {
        assert_eq!(lang.closest(wanted), expected);
    }
    fs::write(root.path().join("a/lang/en_us.json"), r#"{"a": 1}"#).unwrap();
    assert!(matches!(
        Translations::load(root.path()),
        Err(ContentError::Json { .. })
    ));
}
