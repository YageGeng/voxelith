# M0 Foundation Implementation Plan

> **For agentic workers:** Implement exactly one task per run, in order. Steps use checkbox (`- [ ]`) syntax. Do NOT run `git commit` (AGENTS.md rule 2: the user commits). Read `AGENTS.md` before writing code; its rules are part of every task.

**Goal:** A server-authoritative, data-driven Bevy voxel skeleton: flat infinite world, walk/fly, break/place blocks, persistence, single-player through an in-process transport.

**Architecture:** Five crates. `voxelith-core` and `voxelith-mesh` are pure Rust (no Bevy). `voxelith-protocol` holds bevy_replicon messages plus an in-process backend. `voxelith-server` is a headless Bevy app that owns the world. `voxelith-client` renders, handles input, and starts the server on its own thread in single-player.

**Tech Stack:** Rust 2024, Bevy 0.20.1, bevy_replicon 0.45, glam 0.33, serde/serde_json/postcard, clap, thiserror, tracing, typed-builder.

**Spec:** `docs/superpowers/specs/2026-12-18-m0-foundation-design.md`. Read it before each task; this plan pins names and tests, the spec pins behaviour.

**Code organization (AGENTS rule 14, added 2026-12-18 during execution):** no free helper functions. Systems and observers are associated functions on their resource, component, or `SystemParam` type. Interfaces below were updated accordingly.

## Global Constraints

- Chunk is 32³. World Y ∈ [0, 384), 12 chunk layers. Horizontal is unbounded.
- `BlockId(0)` is always `core:air`. Other IDs are assigned from 1 in sorted full-code order.
- Local index layout is `x + z*32 + y*1024`.
- Face convention: Up = +Y, Down = −Y, North = −Z, South = +Z, East = +X, West = −X. The array order is `[Up, Down, North, South, East, West]`.
- Face shade: Up 1.0, North/South 0.8, East/West 0.7, Down 0.5.
- Rendering: one unlit `StandardMaterial`, a nearest-sampled atlas without mipmaps, vertex colours. No lights, shadows, fog, or custom shaders.
- Server fixed tick is 20 Hz. Client movement runs at 60 Hz in `FixedUpdate`.
- Reach is 8 blocks. View radius defaults to 8 and the client request is clamped to the server config.
- Streaming sends at most 32 chunks per client per tick, nearest first. Unload happens beyond R+1.
- Movement check:
  - Δt = interval between consecutive `PlayerMove` messages, minimum 50 ms.
  - Reject if horizontal displacement > `20*Δt+1`, if upward displacement > `20*Δt+1`, or if the AABB intersects a solid block.
  - Downward displacement is unlimited.
- Player AABB is 0.6×1.8×0.6, with eye height 1.62.
- Speeds: walk 4.3, sprint 5.6, fly 10. Gravity is 32 and jump velocity is 9.
- Save writes go to `.tmp` and are then atomically renamed. Autosave every 60 s.
- `PROTOCOL_VERSION = 1`. `world.json` `format_version = 1`, generator `{"kind":"flat","version":1}`.
- Flat terrain: y<60 stone, 60..63 dirt, y=63 grass, air above.
- Dependencies are declared only in the root `[workspace.dependencies]`, grouped per AGENTS rule 8. Remove every voxel-horizon leftover from the root `Cargo.toml`.
- Tracing macros use their full path (`tracing::info!(...)`) with plain format args.
- Tests go only in inline `#[cfg(test)] mod tests` or in the crate `tests/` dir. Directory-based integration tests use `tests/<name>/main.rs`.

## Review Focus

1. **Negative coordinates.** Block −1 belongs to chunk −1 at local 31. Floor division must be used everywhere. Pinned in Task 1.
2. **Edits on a chunk border.** These must remesh the neighbour chunk as well, or holes appear. Pinned in Task 1 (`BlockPos::touching_chunks`) and Task 7.
3. **Two clients sharing chunks.** One client leaving must not unload chunks the other still sees. Pinned in Task 5.
4. **Corrupt or foreign world directory.** Bad `world.json`, an unknown block code, or a generator version mismatch must give a clear error, not a panic or silent air. Pinned in Task 6.
5. **Closing the window while chunks are generating.** The game must still save dirty chunks and exit within 10 s. Pinned in Task 6 (`ServerHandle::shutdown`).

---

### Task 1: Workspace, coordinates, chunk storage, raycast and AABB helpers

**Files:**
- Modify: `Cargo.toml`. Rewrite members and dependencies for the 5 voxelith crates. Keep the lints and profiles.
- Create: `crates/voxelith-core/Cargo.toml`, `src/lib.rs`, `src/coords.rs`, `src/block.rs`, `src/chunk/mod.rs`, `src/raycast.rs`, `src/aabb.rs`.
- Create stub crates so the workspace builds: `crates/voxelith-{mesh,protocol,server}/src/lib.rs` and `crates/voxelith-client/src/main.rs`. The client `main` is a function that only exits.

**Interfaces (produces):**
```rust
pub const CHUNK_SIZE: i32 = 32; pub const WORLD_HEIGHT: i32 = 384; pub const CHUNK_LAYERS: i32 = 12;
pub struct BlockPos(pub IVec3);  pub struct ChunkPos(pub IVec3);  pub struct LocalIndex(pub u16);
impl BlockPos { fn chunk(self)->ChunkPos; fn local(self)->LocalIndex; fn in_world(self)->bool;
                fn touching_chunks(self)->Vec<ChunkPos> /* own chunk + neighbours whose border it sits on */ }
impl ChunkPos { fn origin(self)->BlockPos; fn block(self, LocalIndex)->BlockPos; fn in_world(self)->bool }
impl LocalIndex { fn new(x:u8,y:u8,z:u8)->Self; fn xyz(self)->(u8,u8,u8) }
pub enum Face { Up, Down, North, South, East, West }   // ALL: [Face;6] in that order; fn normal(self)->IVec3
pub struct BlockId(pub u16);  impl BlockId { pub const AIR: BlockId }
#[derive(Serialize, Deserialize, Clone)]
pub enum ChunkStorage { Uniform(BlockId), Paletted { palette: Vec<BlockId>, bits: u8, words: Vec<u64> } }
impl ChunkStorage { fn get(&self, LocalIndex)->BlockId; fn set(&mut self, LocalIndex, BlockId) }
pub struct Chunk { pub storage: ChunkStorage, pub dirty: bool }
impl Chunk { fn uniform(BlockId)->Self; fn get(&self, LocalIndex)->BlockId; fn set_edited(&mut self, LocalIndex, BlockId) /* sets dirty */ }
pub struct RayHit { pub pos: BlockPos, pub face: Face }
pub struct Ray { pub origin: Vec3, pub dir: Vec3, pub max_dist: f32 }
impl Ray { pub fn cast(&self, is_solid: impl Fn(BlockPos)->bool) -> Option<RayHit> }  // DDA
pub struct Aabb { pub min: Vec3, pub max: Vec3 }
impl Aabb { fn intersects_solid(&self, is_solid: impl Fn(BlockPos)->bool)->bool;
            fn sweep(&self, delta: Vec3, is_solid: impl Fn(BlockPos)->bool) -> (Vec3 /*applied*/, BVec3 /*blocked axes*/) }
```
Derive `Copy, Clone, Debug, PartialEq, Eq, Hash` on the ID and coordinate types, and serde on all of them.

- [ ] **Step 1: Write failing tests (inline `mod tests`)**
  - `negative_block_maps_to_previous_chunk`: `BlockPos(ivec3(-1,0,-33)).chunk() == ChunkPos(ivec3(-1,0,-2))` and `.local().xyz() == (31,0,31)`.
  - `local_index_layout`: `LocalIndex::new(1,2,3).0 == 1 + 3*32 + 2*1024`.
  - `touching_chunks_on_corner`: `BlockPos(ivec3(0,0,31))` returns 3 chunks (own, x−1, z+1). An interior block returns 1.
  - `in_world_bounds`: y=−1 and y=384 are false; y=0 and y=383 are true.
  - `palette_grows`: write 1, then 17, then 300 distinct ids at different indices. Every write reads back, and `bits` goes 4→8→16.
  - `uniform_becomes_paletted`: `set` a different id on `Uniform` turns it into `Paletted`, and other cells keep the old id.
  - `set_edited_marks_dirty`.
  - `raycast_hits_face`: solid at (0,0,5); from (0.5,0.5,0.5) along +Z with range 8, the hit is pos (0,0,5), face North. Out of range returns None.
  - `sweep_stops_on_floor`: an AABB falling onto a solid floor at y=0 stops at min.y == 1.0, with the y axis blocked.
- [ ] **Step 2:** `cargo test -p voxelith-core` fails (compile errors).
- [ ] **Step 3:** Implement. Paletted storage packs `bits`-wide indices into `u64` words with no straddling: `64/bits` entries per word. It widens when the palette exceeds `1<<bits` and never shrinks; mark that with a `ponytail:` comment.
- [ ] **Step 4:** `cargo test -p voxelith-core` passes, `cargo clippy --workspace --tests -- -Dwarnings` is clean, and `cargo fmt --check` is clean.

### Task 2: Content packs, block registry, saved-chunk codec, base pack

**Files:**
- Create: `crates/voxelith-core/src/content/mod.rs` (schema and loading), `content/registry.rs`, `crates/voxelith-core/src/chunk/codec.rs`.
- Create: `assets/content/base/pack.json`, `assets/content/base/blocks/{stone,cobblestone,dirt,grass,sand,gravel,planks,log,bricks}.json`, `tools/texgen.py`, and the generated `assets/content/base/textures/block/*.png`.
  - The textures are 32×32 noise placeholders: dirt, stone, cobblestone, grass_top, grass_side, sand, gravel, planks, log_top, log_side, bricks.
  - `texgen.py` uses only the stdlib (`zlib` and `struct` to write PNG), takes a seeded RNG, and is deterministic.
- Test fixtures: `crates/voxelith-core/tests/content/main.rs` plus fixture packs under `crates/voxelith-core/tests/content/fixtures/`.

**Interfaces (produces):**
```rust
pub struct BlockDef { pub code: String, pub solid: bool, pub textures: [PathBuf; 6] /* Face order, absolute paths */ }
pub struct BlockRegistry { .. }
impl BlockRegistry {
  pub fn load(content_root: &Path) -> Result<BlockRegistry, ContentError>;   // loads every pack dir under root
  pub fn id(&self, code: &str) -> Option<BlockId>;
  pub fn def(&self, id: BlockId) -> Option<&BlockDef>;
  pub fn codes(&self) -> Vec<String>;                                        // index == BlockId
  pub fn reordered(&self, server_codes: &[String]) -> Result<BlockRegistry, ContentError>; // IDs follow server order
  pub fn len(&self) -> usize;
}
pub enum ContentError { Io{..}, Json{ file, path, .. }, DuplicateCode(String), MissingTexture{ block, texture }, UnknownBehavior{ block, name }, MissingBlocks(Vec<String>) }
impl ChunkStorage { pub fn to_saved_bytes(&self, reg: &BlockRegistry) -> Vec<u8>;
                    pub fn from_saved_bytes(bytes: &[u8], reg: &BlockRegistry) -> Result<ChunkStorage, CodecError> }
pub enum CodecError { Decode(postcard::Error), UnknownCode(String) }
```
- Air is built in as `core:air` with `solid=false` and no textures; use an empty `PathBuf` for each face.
- The block JSON uses `#[serde(deny_unknown_fields)]` and is parsed through `serde_path_to_error`.
- Behaviours are checked against an empty `const KNOWN_BEHAVIORS: &[&str] = &[]`.
- The saved format is postcard of `{ palette: Vec<String>, storage: ChunkStorage }`, where storage ids index into `palette`.

- [ ] **Step 1: Write failing tests**
  - `loads_base_pack` loads the real `assets/content`:
    - 10 entries, including air.
    - `id("base:bricks") < id("base:cobblestone")` (sorted order).
    - The grass textures for Up, North and Down end with `grass_top.png`, `grass_side.png` and `dirt.png`.
  - One fixture test each:
    - `duplicate_code_rejected`
    - `missing_texture_rejected`
    - `unknown_behavior_rejected`
    - `unknown_field_rejected`: the error message names the file and the key.
  - `reordered_follows_server`: reversed server codes yield matching ids. An unknown code gives `MissingBlocks(vec!["x:nope"])`.
  - `saved_chunk_roundtrip`: encoding and decoding with the same registry is lossless. Decoding with a registry missing a code returns `UnknownCode`.
- [ ] **Step 2:** The tests fail.
- [ ] **Step 3:** Implement, then run `python3 tools/texgen.py` to generate the PNGs.
- [ ] **Step 4:** `cargo test -p voxelith-core` passes, clippy and fmt are clean.

### Task 3: Mesher

**Files:** `crates/voxelith-mesh/src/lib.rs`. Depends on `voxelith-core` only; no Bevy.

**Interfaces (produces):**
```rust
pub struct UvRect { pub min: [f32; 2], pub max: [f32; 2] }
pub struct MeshInput<'a> {
  pub center: &'a ChunkStorage,
  pub neighbors: [Option<&'a ChunkStorage>; 6],   // Face order; None = treat as air
  pub solid: &'a [bool],                            // indexed by BlockId.0
  pub uvs: &'a [[UvRect; 6]],                       // indexed by BlockId.0, Face order
}
pub struct ChunkMeshData { pub positions: Vec<[f32;3]>, pub normals: Vec<[f32;3]>, pub uvs: Vec<[f32;2]>, pub colors: Vec<[f32;4]>, pub indices: Vec<u32> }
impl MeshInput<'_> { pub fn build(&self) -> ChunkMeshData }   // positions local to chunk origin, 4 verts + 6 indices per face, CCW from outside
impl ChunkMeshData { pub fn face_count(&self) -> usize }
```
`MeshInput` has 4 fields, so it follows AGENTS rule 4: derive `TypedBuilder`.

- [ ] **Step 1: Write failing tests (inline)**
  - `single_block_six_faces`
  - `adjacent_blocks_ten_faces`
  - `border_face_culled_by_neighbor`: a block at x=31 with a solid neighbour chunk on East has 5 faces; with `None` it has 6.
  - `shade_by_face`: the Up face colour is 1.0 and the Down face colour is 0.5.
  - `winding_faces_outward`: for each face, the triangle normal from the cross product points along `Face::normal`.
- [ ] **Step 2:** The tests fail. **Step 3:** Implement. Mark that there is no greedy merge with a `ponytail:` comment. **Step 4:** Tests pass, clippy and fmt are clean.

### Task 4: Protocol and in-process transport

**Files:** `crates/voxelith-protocol/src/lib.rs`, `messages.rs`, `local.rs`. Tests go in `crates/voxelith-protocol/tests/local/main.rs`.

**Interfaces (produces):**
```rust
pub const PROTOCOL_VERSION: u32 = 1;
// client -> server
pub struct Hello { pub protocol_version: u32, pub player_name: String }
pub struct PlayerMove { pub position: Vec3, pub yaw: f32, pub pitch: f32 }        // unreliable channel
pub struct EditBlock { pub pos: BlockPos, pub action: EditAction }
pub enum EditAction { Break, Place(BlockId) }
// server -> client
pub struct Welcome { pub block_codes: Vec<String>, pub spawn: Vec3, pub view_radius: u32 }
pub struct Rejected { pub reason: String }       // sent just before the server disconnects a client
pub struct ChunkData { pub pos: ChunkPos, pub storage: ChunkStorage }
pub struct ChunkUnload { pub pos: ChunkPos }
pub struct BlockChanged { pub pos: BlockPos, pub block: BlockId }
pub struct Correction { pub position: Vec3 }
// replicated components
#[derive(Component)] pub struct PlayerName(pub String);
#[derive(Component)] pub struct PlayerPose { pub position: Vec3, pub yaw: f32, pub pitch: f32 }
pub struct ProtocolPlugin;                       // registers all of the above with replicon; used by both apps
pub struct LocalTransport;  impl LocalTransport { pub fn pair() -> (LocalServerEnd, LocalClientEnd) }
pub struct LocalServerPlugin(pub LocalServerEnd); // server app: owns the connected-client entity, moves bytes
pub struct LocalClientPlugin(pub LocalClientEnd); // client app: marks client connected, moves bytes
```
- Moving bytes means draining replicon `ClientMessages::drain_sent` / `ServerMessages::drain_sent` into a channel, and `insert_received` on the other side.
- Read `bevy_replicon` 0.45's `example_backend` (in `~/.cargo/registry/src/*/bevy_replicon-0.45.*/` or https://github.com/simgine/bevy_replicon) to see the connect, disconnect and client-entity lifecycle.
- Channels must be `Send + Sync`: use `std::sync::mpsc` behind a `Mutex`, or `async-channel` if it is already in Bevy's tree. Dropping either end must disconnect the other.
- Server-side lookup from a replicon client entity to the player is left to Task 5.

- [ ] **Step 1: Write failing tests.** Build two minimal headless `App`s with `MinimalPlugins + RepliconPlugins + ProtocolPlugin`:
  - `client_message_reaches_server`: `Hello` sent by the client is read by the server after a few `update()`s.
  - `server_message_reaches_client`: `Welcome` sent to that client arrives.
  - `player_entity_replicates`: a server entity with `Replicated + PlayerName` appears on the client.
  - `dropping_client_disconnects`: dropping the client app makes the server see the client entity removed.
- [ ] **Step 2:** The tests fail. **Step 3:** Implement. **Step 4:** Tests pass, clippy and fmt are clean.

### Task 5: Server world, sessions, streaming, edits, movement

**Files:**
- `crates/voxelith-server/src/lib.rs`, `config.rs`, `world.rs` (`ChunkMap`, `FlatGenerator`, async generation), `session.rs` (Hello/Welcome/Rejected, player entity), `streaming.rs`, `edits.rs`, `movement.rs`.
- Tests in `crates/voxelith-server/tests/server/main.rs` with submodules `harness.rs`, `session.rs`, `streaming.rs`, `edits.rs`, `movement.rs`.

**Interfaces:**
- Consumes everything from Tasks 1, 2 and 4.
- Produces:
```rust
#[derive(TypedBuilder, Clone)]
pub struct ServerConfig { pub world_dir: PathBuf, pub content_root: PathBuf, #[builder(default = 0)] pub seed: i64, #[builder(default = 8)] pub view_radius: u32 }
impl ServerConfig { pub fn build_app(self, transport: LocalServerEnd) -> Result<App, ServerError> } // headless, no runner attached
pub enum ServerError { Content(ContentError), World(String) }
```
- The test harness drives the server with `TimeUpdateStrategy::ManualDuration(Duration::from_millis(50))` and calls `update()` manually.
- The harness test client is a headless App with `ProtocolPlugin + LocalClientPlugin`. It collects every received message into a resource that tests can assert on.
- Use a `tempdir`-style unique dir under `std::env::temp_dir()`. Do not add a dependency for it.
- Spawn: `(0.5, 64.0, 0.5)`, or the saved player position once Task 6 exists.

- [ ] **Step 1: Write failing tests**
  - `hello_gets_welcome`: `Welcome.block_codes == registry.codes()`, and the view radius is clamped to the config.
  - `wrong_protocol_rejected`: `Hello{protocol_version: 999}` gets `Rejected` and is then disconnected.
  - `streams_nearby_chunks`: with radius 1, after enough ticks the client has received exactly 3×3×12 `ChunkData`; at most 32 arrive per tick, nearest first. Chunk (0,1,0) is Paletted with grass at y=63, and chunk (0,11,0) is `Uniform(AIR)`.
  - `moving_away_unloads`: moving by R+2 chunks yields `ChunkUnload` for the old columns.
  - `shared_chunk_survives_one_client_leaving`: two clients at the same spot. Disconnect one, then edit inside the shared area. The remaining client still gets `BlockChanged`, and the server's `ChunkMap` still contains the chunk.
  - `place_and_break_broadcast`: a place at (2,64,0) yields `BlockChanged` with the block; a break yields air.
  - `invalid_edits_rejected`, one case each, and no `BlockChanged` for any of them:
    - y=384
    - distance 9
    - place into the player's own AABB
    - break of air
    - place of `BlockId(999)`
    - chunk not loaded
  - `teleport_move_corrected`: a jump of 50 blocks within one tick gets `Correction` back to the last valid position.
  - `fall_not_corrected`: a downward move of 30 blocks in one tick, in empty air, gets no correction.
- [ ] **Step 2:** The tests fail. **Step 3:** Implement. Generation runs on `AsyncComputeTaskPool`. Edits are rejected with `tracing::debug!`. Connect and disconnect log with `tracing::info!`. **Step 4:** Tests pass, clippy and fmt are clean.

### Task 6: Server persistence and the server thread handle

**Files:**
- `crates/voxelith-server/src/save.rs` (`WorldSave`), `crates/voxelith-server/src/thread.rs` (`ServerHandle`).
- Modify `world.rs` (load-or-generate, save on unload, autosave) and `session.rs` (load and save the player).
- Tests go in `tests/server/persistence.rs`.

**Interfaces (produces):**
```rust
pub struct WorldSave { .. }
impl WorldSave {
  pub fn open_or_create(dir: &Path, seed: i64) -> Result<WorldSave, ServerError>;  // validates world.json versions
  pub fn load_chunk(&self, pos: ChunkPos, reg: &BlockRegistry) -> Result<Option<ChunkStorage>, ServerError>;
  pub fn save_chunk(&self, pos: ChunkPos, storage: &ChunkStorage, reg: &BlockRegistry) -> Result<(), ServerError>;
  pub fn load_player(&self, name: &str) -> Result<Option<PlayerPose>, ServerError>;
  pub fn save_player(&self, name: &str, pose: &PlayerPose) -> Result<(), ServerError>;
  pub fn seed(&self) -> i64;
}
pub struct ServerHandle { .. }
impl ServerHandle {
  pub fn spawn(config: ServerConfig, transport: LocalServerEnd) -> Result<ServerHandle, ServerError>; // runs app loop at 20 Hz on a std::thread
  pub fn shutdown(self, timeout: Duration) -> Result<(), ServerError>; // requests final save, joins; error on timeout
}
```
- Player files must not allow path traversal. Sanitise the name to `[A-Za-z0-9_-]` and reject the name if it is empty after that.
- The world layout follows spec §7 exactly.

- [ ] **Step 1: Write failing tests**
  - `edit_persists_across_restart`: place a block, shut down, rebuild the app on the same dir, and the block is still there.
  - `unedited_chunks_not_written`: after a restart, `chunks/` contains only the edited chunk's file.
  - `player_position_restored`.
  - `bad_world_json_errors`: garbage `world.json` gives `Err(ServerError::World(..))` mentioning `world.json`, and no panic.
  - `generator_version_mismatch_errors`.
  - `unknown_block_code_in_save_errors`: a hand-written chunk file with code `x:gone`; loading that chunk is an error, and the chunk is not filled with air.
  - `shutdown_saves_and_returns`: with `ServerHandle` running, edit, then `shutdown(10s)` returns `Ok` and the file exists.
  - `player_name_sanitized`: the name `../evil` writes to `players/evil.json`.
- [ ] **Step 2:** The tests fail. **Step 3:** Implement. Writes go to tmp and are then renamed. Use a `ponytail:` comment for one file per chunk. Save success and failure log with `tracing::info!`/`tracing::error!`. **Step 4:** Tests pass, clippy and fmt are clean.

### Task 7: Client boot, chunk mirror, atlas, rendering

**Files:**
- `crates/voxelith-client/src/main.rs` (CLI with clap, App)
- `boot.rs` (content load, `ServerHandle::spawn`, `Hello`, `Welcome` → `BlockRegistry::reordered`, states)
- `atlas.rs` (pack the PNGs into one `Image`, build the `[[UvRect;6]]` table)
- `chunks.rs` (`ClientChunks`, remesh queue, async mesh tasks, chunk entities)
- `render.rs` (shared material, `ClearColor`)

**Interfaces (produces):**
```rust
#[derive(States)] pub enum ClientState { #[default] Connecting, Playing, Failed }
#[derive(Resource)] pub struct ClientChunks(pub HashMap<ChunkPos, ChunkStorage>);
#[derive(Resource)] pub struct Registry(pub BlockRegistry);   // already reordered to server IDs
#[derive(Resource)] pub struct ServerThread(Option<ServerHandle>);
```
- CLI flags are as in spec §8. `--content` defaults to `assets/content`, resolved relative to the workspace root via `CARGO_MANIFEST_DIR/../../assets/content`.
- The bevy features for the client are added in `crates/voxelith-client/Cargo.toml` only.
- `Failed` state: show the error text full-screen; Esc exits.
- On `ChunkData` or `BlockChanged`, remesh the affected chunks. For `BlockChanged` that means `BlockPos::touching_chunks()`; for `ChunkData` it means the chunk plus its 6 neighbours that are already loaded.
- The window close path calls `ServerHandle::shutdown(10s)` and logs `tracing::error!` on failure.

- [ ] **Step 1: Write failing tests (inline in `atlas.rs` and `chunks.rs`)**
  - `atlas_uv_rects_distinct_and_in_unit_square`.
  - `remesh_targets_for_border_edit`: a pure method on `ClientChunks` returns the edited chunk plus the loaded neighbour, and does not return unloaded ones.
- [ ] **Step 2–4:** Implement until the tests pass, then run `cargo run -p voxelith-client -- --world /tmp/vx-t7`. Expected: a window showing flat grass terrain with a fixed camera at (0, 70, 0) looking at the ground (no controls yet), and the process exits cleanly when the window is closed.

### Task 8: Player movement, interaction, hotbar, HUD, README

**Files:**
- `crates/voxelith-client/src/player.rs` (camera, physics via `Aabb::sweep`, fly toggle, `PlayerMove` send, `Correction`, freeze until own chunk loaded)
- `interaction.rs` (`Ray::cast`, gizmo outline, `EditBlock`)
- `hud.rs` (crosshair, debug text, hotbar with numbers and scroll)
- `README.md` at the repo root (run instructions, M0 capabilities and limits, link to the spec)

**Interfaces:** Consumes Tasks 1, 4 and 7. Constants come from Global Constants.

- [ ] **Step 1: Write failing tests (inline in `player.rs`)**
  - `walk_speed_on_ground`: one second of forward input moves the player 4.3 ± 0.05 blocks.
  - `jump_apex`: the jump apex is 9²/(2·32) ≈ 1.27 ± 0.05.
  - `fly_toggle_ignores_gravity`.
  - All three test a pure method `Motion::step(&mut self, input: MoveInput, dt: f32, is_solid: impl Fn(BlockPos)->bool)`.
- [ ] **Step 2–4:** Implement until the tests pass.
- [ ] **Step 5: Manual acceptance.** `cargo run --release -p voxelith-client -- --world /tmp/vx-t8`:
  - Walk, jump, sprint and fly all work.
  - Break and place work across a chunk border, and no holes appear.
  - Keys 1–9 and the scroll wheel change the block, and the hotbar label updates.
  - Close the window and relaunch: the edits and the player position persist.
- [ ] **Step 6:** `cargo fmt --check`, `cargo clippy --workspace --tests --examples -- -Dwarnings`, and `cargo test --workspace` all pass.
