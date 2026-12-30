//! Every text key that the client spells out must exist, else the player reads the raw key.
use std::path::Path;

use voxelith_core::Translations;

/// Scan the string literals of the client's sources for keys such as `pile.too_few`, and look
/// each one up in English. A literal counts as a key when its first part names a group of keys
/// that exists, so file names and other dotted strings stay out.
#[test]
fn every_spelled_out_key_exists() {
    let crate_root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let assets = crate_root.join("../../assets");
    let lang = Translations::load(&assets.join("content"))
        .expect("load the language files");
    let mut groups = std::collections::BTreeSet::new();
    for file in ["lang/en_us.json", "content/base/lang/en_us.json"] {
        let text = std::fs::read_to_string(assets.join(file)).expect("read");
        let keys: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(&text).expect("parse");
        groups.extend(keys.keys().filter_map(|key| {
            key.split_once('.').map(|(group, _)| group.to_owned())
        }));
    }
    let mut missing = Vec::new();
    let mut sources = vec![crate_root.join("src")];
    while let Some(path) = sources.pop() {
        if path.is_dir() {
            let entries = std::fs::read_dir(&path).expect("list sources");
            sources.extend(entries.map(|entry| entry.expect("entry").path()));
            continue;
        }
        if path.extension().is_none_or(|it| it != "rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("read source");
        for (number, line) in text.lines().enumerate() {
            // Every second piece between quotes is the inside of a literal.
            for literal in line.split('"').skip(1).step_by(2) {
                let is_key =
                    literal.split_once('.').is_some_and(|(group, rest)| {
                        groups.contains(group)
                            && !rest.is_empty()
                            && literal.chars().all(|c| {
                                c.is_ascii_lowercase()
                                    || c.is_ascii_digit()
                                    || "._".contains(c)
                            })
                    });
                let is_file = [".png", ".json", ".wesl", ".ogg"]
                    .iter()
                    .any(|end| literal.ends_with(end));
                if is_key && !is_file && lang.get("en_us", literal).is_none() {
                    missing.push(format!(
                        "{}:{}: {literal}",
                        path.display(),
                        number + 1
                    ));
                }
            }
        }
    }
    assert!(
        missing.is_empty(),
        "keys without a text:\n{}",
        missing.join("\n")
    );
}
