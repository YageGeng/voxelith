//! Content packs, from their files to the registries.
mod base;
mod berries;
// Exercise the save codec with the same plant registry as the shape tests.
mod camp;
mod chunk;
mod clay;
// Exercise the colormap schema and sampling through the public registry.
mod colormap;
// Blocks that store items or hold a plant.
mod containers;
mod crops;
mod fire;
mod handbook;
mod items;
mod kilns;
mod knapping;
mod lang;
// What one file claims about the blocks and items of another one.
mod links;
mod looks;
mod meals;
mod models;
mod packs;
mod particles;
mod plants;
mod processing;
mod recipes;
mod reef;
mod roles;
mod scaffold;
mod shapes;
mod signs;
mod variants;
mod water;
mod worked;

use std::{collections::BTreeMap, fs, os::unix::fs::symlink, path::Path};

use serde_json::Value;

use voxelith_core::{
    BlockDef, BlockRegistry, Content, ContentError, ItemDef, ItemRegistry,
};

/// Resolve both shipped and intentionally invalid packs from this crate.
struct Fixtures;

impl Fixtures {
    /// Create an isolated pack for testing invalid definitions without editing assets.
    fn pack() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("temporary content root");
        let pack = dir.path().join("test");
        std::fs::create_dir(&pack).expect("create test pack");
        std::fs::write(pack.join("pack.json"), r#"{"id":"test"}"#)
            .expect("write pack metadata");
        dir
    }

    /// Build a tiny pack with one block and artwork for standalone items.
    fn crafting() -> tempfile::TempDir {
        let dir = Self::pack();
        let textures = dir.path().join("test/textures");
        std::fs::create_dir(&textures).expect("create textures");
        std::fs::write(textures.join("rock.png"), []).expect("write texture");
        Self::write(
            &dir,
            "blocks/rock",
            r#"{"code":"andesite","solid":true,"textures":{"all":"rock"}}"#,
        );
        Self::write(
            &dir,
            "items/axe",
            r#"{"code":"axe","texture":"rock",
                "tool":{"kind":"axe","tier":2,"speed":3,"durability":5}}"#,
        );
        dir
    }

    /// Add or replace one file of the test pack.
    fn write(dir: &tempfile::TempDir, file: &str, body: impl ToString) {
        let path = dir.path().join(format!("test/{file}.json"));
        let folder = path.parent().expect("file inside the pack");
        std::fs::create_dir_all(folder).expect("pack directory");
        std::fs::write(path, body.to_string()).expect("pack file");
    }

    /// Save one block of the test pack under its own code.
    fn write_block(
        dir: &tempfile::TempDir,
        code: &str,
        mut block: serde_json::Value,
    ) {
        let fields = block.as_object_mut().expect("block object");
        fields.insert("code".into(), code.into());
        Self::write(dir, &format!("blocks/{code}"), block);
    }

    /// Set one field of a file that a fixture wrote, by its path such as `state.facing`.
    fn change(
        dir: &tempfile::TempDir,
        file: &str,
        field: &str,
        value: impl Into<serde_json::Value>,
    ) {
        let path = dir.path().join(format!("test/{file}.json"));
        let text = std::fs::read(path).expect("fixture file");
        let mut body: serde_json::Value =
            serde_json::from_slice(&text).expect("fixture object");
        // Only blocks have groups. The keys of a language file have dots of their own.
        let depth = if file.starts_with("blocks/") { 2 } else { 1 };
        // Indexing creates a group that is still missing.
        let keys = field.splitn(depth, '.');
        *keys.fold(&mut body, |at, key| &mut at[key]) = value.into();
        Self::write(dir, file, body);
    }

    /// Require that a pack fails on one field, with all these words in the message.
    #[track_caller]
    fn rejected(
        pack: impl AsRef<Path>,
        file: &str,
        field: &str,
        words: &[&str],
    ) {
        let message = Self::load(pack).expect_err("invalid pack").to_string();
        let place = format!("{file}.json at {field}: ");
        assert!(
            message.contains(&place)
                && words.iter().all(|word| message.contains(word)),
            "expected {place}{words:?}, got {message}"
        );
    }

    /// Look up a block by its code.
    fn block<'a>(blocks: &'a BlockRegistry, code: &str) -> &'a BlockDef {
        blocks.id(code).and_then(|id| blocks.def(id)).expect(code)
    }

    /// Look up an item by its code.
    fn item<'a>(items: &'a ItemRegistry, code: &str) -> &'a ItemDef {
        items.id(code).and_then(|id| items.def(id)).expect(code)
    }

    /// Load the shipped pack independently of the caller's working directory.
    fn bundled() -> Content {
        Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT))
            .expect("load base pack")
    }

    /// Keep only the blocks of the shipped pack.
    fn base() -> BlockRegistry {
        Self::bundled().blocks
    }

    /// Load a copy of the shipped pack in which some values are different.
    ///
    /// Each change names a file, the path of a value in it such as `yields.0.item`, and
    /// what stands there now. An empty path writes the whole file.
    fn shipped_with(
        changes: &[(&str, &str, Value)],
    ) -> Result<Content, ContentError> {
        let shipped = Path::new(BlockRegistry::BUNDLED_CONTENT).join("base");
        let shipped = fs::canonicalize(shipped).expect("the shipped pack");
        let root = tempfile::tempdir().expect("a copy of the pack");
        let pack = root.path().join("base");
        let mut files = BTreeMap::new();
        for (file, field, value) in changes {
            let body = files.entry(format!("{file}.json")).or_insert_with_key(
                |file| match fs::read(shipped.join(file)) {
                    Ok(text) => serde_json::from_slice(&text).expect("JSON"),
                    Err(_new) => Value::Null,
                },
            );
            let keys = field.split('.').filter(|key| !key.is_empty());
            *keys.fold(body, |at: &mut Value, key| match key.parse() {
                Ok(index) if at.is_array() => {
                    at.get_mut::<usize>(index).expect("a place")
                },
                _ => &mut at[key],
            }) = value.clone();
        }
        // Everything else is only linked, because the pictures alone are large.
        let folders: Vec<_> = files
            .keys()
            .filter_map(|file| Path::new(file).parent())
            .collect();
        let link = |folder: &Path| {
            fs::create_dir(pack.join(folder)).expect("a copy of the pack");
            for entry in fs::read_dir(shipped.join(folder)).expect("a pack") {
                let file = folder.join(entry.expect("a pack").file_name());
                let changed = files.keys().any(|it| Path::new(it) == file);
                if !changed && !folders.contains(&&*file) {
                    symlink(shipped.join(&file), pack.join(&file))
                        .expect("a copy of the pack");
                }
            }
        };
        link(Path::new(""));
        for folder in folders.iter().collect::<std::collections::BTreeSet<_>>()
        {
            link(folder);
        }
        for (file, body) in &files {
            fs::write(pack.join(file), body.to_string()).expect("a file");
        }
        Content::load(root.path())
    }

    /// Accept checked-in fixture names and absolute paths to isolated test packs.
    fn load(name: impl AsRef<Path>) -> Result<BlockRegistry, ContentError> {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/content/fixtures");
        Content::load(&fixtures.join(name)).map(|content| content.blocks)
    }
}
