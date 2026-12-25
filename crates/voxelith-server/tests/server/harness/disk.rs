//! World directories that tests prepare, damage and read back.
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

use voxelith_core::{BlockRegistry, Chunk, ChunkPos, Content};
use voxelith_server::{
    OpenWorld, ServerConfig, ServerError, WorldRules, WorldSave,
};

/// Own the temporary directory across restarts and clean it after the apps.
pub struct TestWorld(pub ServerConfig);

impl TestWorld {
    /// After the app drops, wait for any writer still holding this world's lock.
    pub fn wait_for_writer(&self) {
        let path = self.0.world_dir.join("session.lock");
        // Some fixtures create only a directory and never open a world.
        if path.exists() {
            fs::File::open(path)
                .and_then(|lock| lock.lock())
                .expect("released world");
        }
    }

    /// Read the actual on-disk metadata after a save boundary.
    pub fn metadata(&self) -> serde_json::Value {
        let bytes =
            fs::read(self.0.world_dir.join("world.json")).expect("metadata");
        serde_json::from_slice(&bytes).expect("world JSON")
    }

    /// Install a metadata fixture before the server opens the world.
    pub fn write_metadata(&self, metadata: &serde_json::Value) {
        fs::write(self.0.world_dir.join("world.json"), metadata.to_string())
            .expect("metadata fixture");
    }

    /// Change one value of the metadata between two sessions.
    pub fn set_metadata(
        &self,
        pointer: &str,
        value: impl Into<serde_json::Value>,
    ) {
        let mut metadata = self.metadata();
        *metadata.pointer_mut(pointer).expect(pointer) = value.into();
        self.write_metadata(&metadata);
    }

    /// Let the next session start at another hour.
    pub fn set_hour(&self, hour: f64) {
        self.set_metadata("/total_hours", hour);
    }

    /// Create or reopen the files as the server does, and keep them locked with the result.
    pub fn create(config: &ServerConfig) -> Result<WorldSave, ServerError> {
        let content = Content::load(&config.content_root)?;
        let (save, ..) = OpenWorld::load(config, &content.blocks)?.commit()?;
        Ok(save)
    }

    /// Create or reopen the files of this world.
    pub fn files(&self) -> Result<WorldSave, ServerError> {
        Self::create(&self.0)
    }

    /// Give a layer a file, as if a player had edited it.
    pub fn write_chunk(&self, pos: ChunkPos, chunk: &Chunk, content: &Content) {
        fs::write(self.chunk_path(pos), chunk.to_saved_bytes(content))
            .expect("chunk fixture");
    }

    /// Locate the save of a player by the name without any unsafe letters.
    pub fn player_path(&self, name: &str) -> PathBuf {
        self.0.world_dir.join(format!("players/{name}.json"))
    }

    /// Locate the batch that is still being written.
    pub fn journal(&self) -> PathBuf {
        self.0.world_dir.join("journal.bin")
    }

    /// Locate files from actual chunk coordinates, including negative columns.
    pub fn chunk_path(&self, pos: ChunkPos) -> PathBuf {
        let [x, y, z] = pos.0.to_array();
        self.0.world_dir.join(format!("chunks/{x}_{y}_{z}.bin"))
    }

    /// Copy the bundled pack before a test changes definitions on disk.
    pub fn with_private_content() -> Self {
        let mut save = Self::new();
        let root = save.0.world_dir.join("content");
        // Keep world generation intact and all fixture writes in the private save.
        let mut dirs =
            vec![(save.0.content_root.join("base"), root.join("base"))];
        while let Some((source, target)) = dirs.pop() {
            fs::create_dir_all(&target).expect("fixture directory");
            for entry in fs::read_dir(source).expect("base pack") {
                let entry = entry.expect("pack entry");
                let dest = target.join(entry.file_name());
                if entry.path().is_dir() {
                    dirs.push((entry.path(), dest));
                } else {
                    fs::copy(entry.path(), dest).expect("copy pack file");
                }
            }
        }
        save.0.content_root = root;
        save
    }

    /// Allocate a private directory so cleanup can never remove a preexisting save.
    pub fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "voxelith-server-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let root = PathBuf::from(BlockRegistry::BUNDLED_CONTENT);
        fs::create_dir(&dir).expect("private world directory");
        Self(
            ServerConfig::builder()
                .creation(Some(WorldRules::for_directory(&dir, 0)))
                .world_dir(dir)
                .content_root(root)
                .view_radius(1)
                .build(),
        )
    }
}

impl Drop for TestWorld {
    /// Remove only the private world created for this test.
    fn drop(&mut self) {
        // A background rename during removal can leave a partially deleted world.
        self.wait_for_writer();
        fs::remove_dir_all(&self.0.world_dir).expect("clean test world");
    }
}
