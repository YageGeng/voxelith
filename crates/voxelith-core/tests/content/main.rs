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
mod looks;
mod meals;
mod models;
mod packs;
mod particles;
mod plants;
mod processing;
mod recipes;
mod reef;
mod scaffold;
mod shapes;
mod signs;
mod variants;
mod water;
mod worked;

use std::path::Path;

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

    /// Accept checked-in fixture names and absolute paths to isolated test packs.
    fn load(name: impl AsRef<Path>) -> Result<BlockRegistry, ContentError> {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/content/fixtures");
        Content::load(&fixtures.join(name)).map(|content| content.blocks)
    }
}
