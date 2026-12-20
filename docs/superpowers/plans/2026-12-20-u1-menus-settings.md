# U1 Menus, Saves and Settings Implementation Plan

> **For agentic workers:** Implement exactly one task per run, in the order given below. Steps use checkbox (`- [ ]`) syntax. Do NOT run `git commit` or any git write (AGENTS.md rule 2). Read `AGENTS.md` first. Rule 14 matters most: no free helper functions; systems are associated functions; constants live on their owning type; test setup goes on harness structs. Do not edit `docs/` except where a task says so. Breaking changes are accepted project-wide: no migrations, no compatibility shims.

**Goal:** Start the game in a main menu with a world list (create, rename, delete, enter). Add a pause menu that pauses single-player and offers save-and-quit. Add persisted settings: view distance, FOV, brightness, fullscreen, vsync, UI scale, mouse sensitivity and invert-Y.

**Architecture:**
- **Server (`voxelith-server`):**
  - world creation parameters and `world.json` `name`/`last_played` (format 8);
  - a `Catalog` API that lists, renames and deletes worlds;
  - `ViewDistance` and `Pause` (protocol v8, `voxelith-protocol`) with a `pausable` gate.
- **Client:**
  - a top-level `AppState { MainMenu, Session }`, with `ClientState` as a sub-state of `Session`;
  - persistent assets loaded once at startup, and per-session state built on entry and torn down in one place on exit;
  - `Settings` persisted to `settings.json` in the data directory;
  - menu screens built on Bevy 0.20 headless widgets plus `EditableText`;
  - text rendered with system fonts (Bevy `system_font_discovery`), replacing the embedded CJK subset.

**Tech Stack:** Rust 2024, Bevy 0.20.1 (`bevy_state` sub-states, `bevy_ui_widgets`, `EditableText`), bevy_replicon 0.45, `dirs`.

**Spec:** `docs/superpowers/specs/2026-12-20-u1-menus-settings-design.md`. Read it before each task. Numbers and UI copy come from the spec; this plan pins names, files and tests.

## Global Constraints

- **Settings** (all defaults per spec §3), each clamped to its range:
  - view distance 2–16 (8);
  - FOV 30–110° (70);
  - brightness 0–1 (0.5);
  - fullscreen off;
  - vsync on;
  - UI scale 0.75–2.0, step 0.25 (1.0);
  - sensitivity 0.1–2.0 (1.0);
  - invert-Y off.
- **Settings file:** missing, invalid or partial files fall back per field to defaults with one `tracing::warn!`, and never fail startup. The file is written when the settings screen closes and immediately on F11.
- **Data directory:** `dirs::data_dir()/voxelith`, overridable with `--data-dir`. Worlds go in `saves/<folder>/`, settings in `settings.json`.
- **Folder names:** derived from the world name, filesystem-safe, numbered on collision, and never changed by a rename.
- **World creation:**
  - name defaults to "新的世界", numbered on duplicates;
  - an empty seed means random;
  - mode survival|creative (survival);
  - death penalty drop|keep (drop);
  - day length 10–120 minutes (48);
  - days per month 3–30 (9).
- **`world.json`:** gains `name` (string) and `last_played` (Unix seconds, updated on every save). Save format 8.
- **Protocol v8:**
  - `ViewDistance(u32)`: client→server request and server→client confirmation, ordered;
  - `Pause(bool)`: client→server, ordered.
  - A single-player integrated server is `pausable` and caps view distance at 16.
- **Pause:** a pausable server stops the whole FixedUpdate gameplay chain (clock, movement, vitals, fire, items, autosave) but keeps networking and pause handling. Non-pausable servers ignore `Pause`.
- **Esc:**
  - closes an open in-game screen first; otherwise opens pause;
  - also works on the death screen;
  - goes back in menus;
  - resumes from pause.
- **Focus loss** in game opens pause.
- **CLI:** `--world` skips the menu and enters directly; quitting it returns to the main menu. `--view-radius` overrides settings for one run without saving.
- **UI style:** the existing inventory palette (dark slate panels, gold borders) and the CJK font. Mouse-first; keyboard covers Esc, Enter in dialogs and Tab between text fields.

## Review Focus

1. **Quitting to the menu while background mesh, light or column work is still in flight.** Late results must be dropped, never inserted into the next session or crash. Pinned in Task 3 (`late_worker_results_dropped_after_exit`).
2. **Hostile or odd world names.** `"../x"`, names with `/` or `\`, all-whitespace, very long or emoji names, and names differing only by case must produce safe, unique folders inside `saves/`, never a path outside. Pinned in Task 1 (`folder_names_are_sanitized_and_unique`).
3. **A settings file with out-of-range or wrong-typed values.** FOV 500, view distance 99 or a string brightness: other fields keep their values and the bad ones clamp or fall back. Pinned in Task 2 (`settings_clamp_and_fallback_per_field`).
4. **Closing the window while paused.** The paused server must still save everything and stop within the shutdown timeout. Pinned in Task 1 (`shutdown_saves_while_paused`).
5. **Several view-distance changes in one tick, or while paused.** The last request wins, no chunk is sent twice, and the confirmation equals the final clamped value. Pinned in Task 1 (`view_distance_latest_request_wins`).

---

## Execution order

```
T1 server + protocol v8 + catalog ─► T2 client settings + data dir ─► T3 client session state machine + pause ─► T4 menu UI ─► T5 system fonts ─► T6 acceptance
```

All tasks run sequentially in the shared worktree. Every task ends with: `cargo fmt --check`; `cargo clippy --workspace --tests --examples --benches -q -- -Dwarnings` with no output; `cargo test --workspace` passing. It also reports the test count.

---

### Task 1: Server: world creation params, catalog, format 8, ViewDistance and Pause

**Files:**
- `crates/voxelith-server/src/{config.rs,lib.rs,session.rs,streaming.rs,clock.rs}`;
- `crates/voxelith-server/src/save/{mod.rs,queue.rs}`;
- new `crates/voxelith-server/src/save/catalog.rs`;
- `crates/voxelith-protocol/src/{lib.rs,messages.rs}` and its tests;
- server tests: new `tests/server/catalog.rs` and `tests/server/pause.rs`, plus additions to `persistence.rs` and `streaming`-related tests;
- minimal client compile fixes only.

**Interfaces (produces):**
```rust
// protocol
pub const PROTOCOL_VERSION: u32 = 8;
pub struct ViewDistance(pub u32);   // client→server request, server→client confirmation; ordered both ways
pub struct Pause(pub bool);         // client→server, ordered
// server config (existing builder gains)
pub struct WorldCreation { pub name: String, pub game_mode: GameMode, pub death_penalty: DeathPenalty, pub calendar: CalendarConfig }
pub struct ServerConfig { /* … */ #[builder(default)] pub creation: Option<WorldCreation>, #[builder(default)] pub pausable: bool }
// catalog (pub, used by the client menu)
pub struct WorldEntry { pub folder: String, pub dir: PathBuf, pub summary: Result<WorldSummary, String> }
pub struct WorldSummary { pub name: String, pub game_mode: GameMode, pub total_hours: f64, pub calendar: CalendarConfig, pub last_played: u64 }
pub struct Catalog { saves: PathBuf }
impl Catalog {
    pub fn new(saves: PathBuf) -> Self;
    pub fn list(&self) -> Vec<WorldEntry>;                      // newest last_played first; unreadable entries keep Err(reason)
    pub fn new_folder(&self, name: &str) -> PathBuf;            // sanitized + numbered, inside saves/
    pub fn unique_name(&self, base: &str) -> String;            // "新的世界", "新的世界 (2)", …
    pub fn rename(&self, dir: &Path, name: &str) -> Result<(), ServerError>;  // rewrites world.json name only
    pub fn delete(&self, dir: &Path) -> Result<(), ServerError>; // refuses paths outside saves/
}
```

**Rules:**
- `DeathPenalty` and the calendar must be public from the server crate for the client.
- **Opening a world:** `creation` only applies when `world.json` does not exist yet. Existing worlds keep their saved values.
- **ViewDistance:** the server clamps to `[1, config.view_radius]`, updates `Interest` so the existing planning unloads or streams columns, and replies with the effective value. Within a tick, the last request wins.
- **Pause:** applies only when `pausable`. It gates the existing FixedUpdate gameplay chain with a run condition. `TimeSync` reports `paused`, so the client clock freezes through the existing path.
- **Shutdown** saves even while paused.

- [ ] **Step 1: Tests**
  - `create_world_writes_name_and_options`: creating with name "测试世界", creative, keep, 24-minute days and 5-day months writes `world.json` with those values, `format_version: 8` and `last_played` ≈ now.
  - `existing_world_ignores_creation`
  - `last_played_updates_on_save`
  - `folder_names_are_sanitized_and_unique` (Review Focus 2): `"../x"`, `"a/b"`, `"a\\b"`, `"   "`, a 300-character name, `"🌲"`, `"World"` and `"world"` all yield distinct folders whose canonical paths start with `saves/`.
  - `catalog_lists_sorts_and_marks_unreadable`: three worlds plus one folder with a corrupt `world.json` are listed newest first, with the corrupt one as `Err`.
  - `catalog_rename_and_delete`: delete refuses `saves/..`.
  - `view_distance_clamps_and_streams`: a request for 20 is confirmed as 16 (cap); shrinking unloads the outer columns; growing streams new ones.
  - `view_distance_latest_request_wins` (Review Focus 5)
  - `pause_freezes_world_and_resumes`: while paused the clock stops, a lit pit's fuel stays put and autosave does not fire; after resuming they advance. A non-pausable server ignores `Pause(true)`.
  - `shutdown_saves_while_paused` (Review Focus 4)
  - `protocol_delivery_guarantees`: covers both new messages.
- [ ] **Step 2–3:** Implement until green.
- [ ] **Step 4:** Run `cargo test -p voxelith-server` 5 times. Workspace green.

### Task 2: Client settings, data directory and live application

**Files:**
- new `crates/voxelith-client/src/settings.rs`;
- `crates/voxelith-client/src/{lib.rs,player.rs,chunks.rs,boot.rs}`;
- `crates/voxelith-client/src/sky/mod.rs` (brightness);
- the workspace and client `Cargo.toml`, for `dirs`;
- client tests.

**Interfaces (produces):**
```rust
#[derive(Resource, Serialize, Deserialize, Clone, PartialEq)]
pub struct Settings { pub view_distance: u32, pub fov: f32, pub brightness: f32, pub fullscreen: bool, pub vsync: bool, pub ui_scale: f32, pub sensitivity: f32, pub invert_y: bool }
impl Settings {
    pub fn load(path: &Path) -> Self;        // per-field fallback + clamp, one warn on problems, never panics
    pub fn save(&self, path: &Path) -> std::io::Result<()>;
    pub fn clamped(self) -> Self;
    pub fn window(&self) -> Window;          // title "Voxelith", mode and present mode from settings
}
pub struct DataDir(pub PathBuf);             // Resource; saves() and settings() paths
```

**Rules:**
- `Cli` gains `--data-dir`. `--world` becomes `Option<PathBuf>`. `--view-radius` becomes `Option<u32>` and overrides the setting for this run without saving.
- **Live application:**
  - FOV goes to the camera projection (replacing the hard-coded 70° in `player.rs`);
  - brightness goes to `SkyState::lightmap` (replacing `BRIGHTNESS = 0.5`);
  - `sensitivity` and `invert_y` go to `Motion` (`SENSITIVITY = 0.002` stays the base);
  - `ui_scale` goes to `UiScale`;
  - fullscreen uses `WindowMode::BorderlessFullscreen(MonitorSelection::Current)` or `Windowed`;
  - vsync uses `PresentMode::AutoVsync` or `AutoNoVsync`;
  - F11 toggles fullscreen and saves immediately.
- **View distance:** a changed value is sent as `ViewDistance` (sending happens when the T4 slider releases; T2 exposes `Settings` change detection plus a system that sends on change while a session is connected). The server confirmation updates `WorldBounds.view_radius`, and through it the fog and mesh gating.

- [ ] **Step 1: Tests**
  - `settings_roundtrip`
  - `settings_missing_file_defaults`
  - `settings_clamp_and_fallback_per_field` (Review Focus 3): `{"fov": 500, "view_distance": 99, "brightness": "x", "vsync": false}` loads as fov 110, view distance 16, brightness 0.5 and vsync false.
  - `fov_and_sensitivity_apply_live`: changing `Settings` updates the projection FOV and the yaw delta per mouse pixel; invert-Y flips the pitch sign.
  - `brightness_changes_lightmap`: brightness 0 and 1 produce different tables, and 0.5 equals today's table.
  - `ui_scale_applies`
  - `view_distance_change_sends_and_confirmation_updates_bounds`
  - `cli_view_radius_overrides_without_saving`
- [ ] **Step 2–3:** Implement until green.
- [ ] **Step 4:** Workspace green.

### Task 3: Client session state machine, teardown, pause and Esc

**Files:**
- `crates/voxelith-client/src/{boot.rs,lib.rs,interaction.rs,player.rs,climate.rs}`;
- `crates/voxelith-client/src/ui/{death_screen.rs,inventory_screen.rs}`;
- new `crates/voxelith-client/src/session.rs`, or split `boot.rs` into `boot/` per rule 13;
- `tests/client/harness.rs` and new `tests/client/session.rs`.

**Interfaces (produces):**
```rust
#[derive(States, Default)] pub enum AppState { #[default] MainMenu, Session }
#[derive(SubStates, Default)] #[source(AppState = AppState::Session)] pub enum ClientState { #[default] Connecting, Playing, Failed }
#[derive(States, Default)] pub enum MenuScreen { #[default] Title, Worlds, Create, Settings, Pause, Saving, Failed, ConfirmDelete, Rename, None }
pub struct SessionRequest { pub dir: PathBuf, pub creation: Option<WorldCreation> }   // Resource, consumed on entering Session
pub struct ClientAssets { /* content, atlas layout/tables, environment, cracks */ }  // Resource, loaded once at startup
pub struct Paused(pub bool);                                                          // Resource; drives Pause messages and input gating
```

**Rules:**
- **Startup:** loads `ClientAssets` once, as the persistent column of spec §5.2. Each session reorders content from them.
- **Entering `Session`:** spawns `ServerHandle` (`pausable: true`, view cap 16, `creation` from the request) and connects.
- **Exiting:**
  - disconnect;
  - run `ServerHandle::shutdown` on an `AsyncComputeTaskPool` task while `MenuScreen::Saving` shows;
  - when it finishes, go to `MainMenu` with `MenuScreen::Worlds`.
- **Teardown:**
  - one `Session::teardown` system on `OnExit(AppState::Session)` removes every per-session resource;
  - session entities use `DespawnOnExit(AppState::Session)`, replacing the current `DespawnOnExit(ClientState::Playing)` where they are session-scoped;
  - replicated entities are despawned.
- **Failure:** `Failed` shows `MenuScreen::Failed` with "返回主菜单", replacing `Failure::exit`.
- **`--world`:** startup writes a `SessionRequest` and enters `Session` directly.
- **Pause:**
  - opening the pause screen sets `Paused(true)` and sends `Pause(true)`; the settings screen opened from pause keeps it; returning to the game sends `Pause(false)`;
  - player input is gated by `ClientSet::Input.run_if(not paused)`;
  - the clock freeze comes from server `TimeSync`.
- **Esc and focus:**
  - Esc follows spec §2 (inventory open → close it; else pause; dead → pause);
  - `Pointer::captured()` no longer releases the cursor on Esc; the pause screen releases it;
  - focus loss while `Playing` opens pause.

- [ ] **Step 1: Tests** (`tests/client/session.rs`, headless harness with a real local server in a temp data dir)
  - `enter_exit_twice_leaves_no_residue`: record the entity count and the resource type list before entering; enter, play a few ticks and exit twice. After each exit both equal the baseline. The second entry restores the saved pose and inventory.
  - `late_worker_results_dropped_after_exit` (Review Focus 1): exit while mesh, light and column tasks are pending; their completions are ignored and the next session is unaffected.
  - `save_and_quit_persists_and_updates_last_played`
  - `failure_returns_to_menu`: the server thread dies, giving `Failed`; "返回主菜单" leads to `MainMenu`.
  - `pause_sends_and_gates_input`: Esc in game → `Paused(true)` plus `Pause(true)` sent, movement input ignored; Esc again → resume.
  - `esc_closes_inventory_before_pausing`
  - `focus_loss_pauses`
  - `cli_world_enters_directly_and_quits_to_menu`
- [ ] **Step 2–3:** Implement until green.
- [ ] **Step 4:** `cargo test -p voxelith-client` 3 times. Workspace green.

### Task 4: Menu screens and widgets

**Files:**
- new `crates/voxelith-client/src/menu/{mod.rs,widgets.rs,title.rs,worlds.rs,create.rs,settings.rs,pause.rs,dialogs.rs}`;
- the client `Cargo.toml` (bevy feature `bevy_ui_widgets`, and whatever `EditableText` needs);
- client tests.

**Interfaces:**
- Consumes `Catalog`, `WorldCreation`, `Settings`, `DataDir`, `MenuScreen`, `SessionRequest` and `Paused`.
- Produces:
```rust
pub struct MenuPlugin;                        // registers every screen's OnEnter spawn / OnExit despawn and interaction systems
// widgets.rs: styled wrappers on Bevy headless widgets
impl MenuButton { fn spawn(parent, label: &str, action: MenuAction) }  // shape free; actions as an enum, not closures
pub enum MenuAction { Singleplayer, Settings, Quit, Enter, New, Rename, Delete, Back, Create, Done, Resume, SaveAndQuit, ConfirmDelete, ConfirmRename }
```

**Rules:**
- The screens and copy are exactly those of spec §2.
- **World list:** selection state; Enter, Rename and Delete are disabled until a world is selected; double-click enters; unreadable entries show "无法读取" and can only be deleted.
- **Create screen:**
  - text fields for the name and seed;
  - an empty or non-numeric seed text hashes to a seed (empty means random);
  - mode and penalty toggles;
  - two sliders for the calendar.
- **Settings screen:** the three spec groups. The view slider applies on release; the others apply live. "完成" saves the file and returns to the source screen (Title or Pause).
- **Pause screen:** a translucent overlay, shown over the world.
- **Keyboard:** Esc goes back; Enter confirms dialogs; Tab moves between text fields.
- **IME:** verify that Chinese input works in the name field. If Bevy's `EditableText` cannot accept IME input, restrict the field to ASCII and record this in the report. Existing Chinese names must still display.

- [ ] **Step 1: Tests**
  - `title_buttons_navigate`
  - `worlds_actions_require_selection`
  - `create_defaults_and_unique_name`: the defaults match spec §2, and a second create gets "新的世界 (2)".
  - `create_enters_session_with_request`: the emitted `SessionRequest.creation` carries the chosen values.
  - `delete_requires_confirmation`
  - `rename_updates_list`
  - `settings_returns_to_source_and_saves`
  - `view_slider_applies_on_release_only`
  - `pause_overlay_buttons`: Resume sends `Pause(false)`; save-and-quit goes to Saving.
- [ ] **Step 2–3:** Implement until green.
- [ ] **Step 4:** `cargo test -p voxelith-client` 3 times. Workspace green.

### Task 5: System fonts

**Files:**
- `crates/voxelith-client/src/ui/mod.rs` (`UiFont`) and every place that builds `TextFont`;
- the client `Cargo.toml` (bevy feature `system_font_discovery`);
- delete `crates/voxelith-client/fonts/hud-cjk.otf` and `crates/voxelith-client/fonts/OFL.txt`.

**Rules:**
- `UiFont` resolves text through `FontSource::Families("Noto Sans CJK SC, Noto Sans SC, Source Han Sans SC, Microsoft YaHei, PingFang SC, sans-serif")` (an associated const on `UiFont`). HUD, inventory, death screen and menus all use it.
- Delete the embedded font and its `include_bytes!`.
- At startup, if no listed CJK family resolves in the system font database, log one `tracing::warn!` naming the families searched. Never fail startup.
- `complex_script_segmentation` stays enabled.

- [ ] **Step 1: Tests**
  - `ui_font_uses_system_families`: every `TextFont` spawned by the HUD and menus uses `UiFont`'s family list.
  - `missing_cjk_font_warns_once`: headless, with an empty font database the warning fires once and startup continues.
- [ ] **Step 2:** Implement until green. In a private virtual KWin session, take a screenshot of the world list with a Chinese world name and the HUD; describe the glyph rendering.
- [ ] **Step 3:** Workspace green.

### Task 6: Acceptance, README and docs

**Files:**
- `README.md`;
- `docs/superpowers/README.md`;
- `docs/superpowers/specs/2026-12-19-m3c1-fire-light-design.md`: a one-line status pointer at the top.

- [ ] **Step 1:** Take the screenshots of spec §8.2 in a private virtual KWin session and save them to `/tmp/vx-u1/`.
  - Never use the user's desktop.
  - Drive the UI with a throwaway driver outside the repo, using real input events or Bevy input injection. Add no debug hooks to production code.
  - Look at every image and describe it; fix and reshoot anything wrong.
- [ ] **Step 2:** README: the main menu flow, the data directory layout, the settings list and ranges, `--data-dir`/`--world`/`--view-radius`, save format 8 and protocol v8.
- [ ] **Step 3:** Docs index:
  - this plan → 历史, with deviations noted (IME outcome included);
  - the U1 spec row drops "尚未实施";
  - the M3c1 spec → 部分现行: save format 7 and protocol v7 are superseded by U1.
- [ ] **Step 4:** Final run:
  - fmt, clippy and workspace tests;
  - server tests 5×;
  - the free-function scan on Rust files;
  - core, worldgen, light and mesh stay Bevy-free.

**Isolation rule (T6):** run the real client only in a private virtual session:

```
XDG_RUNTIME_DIR=$(mktemp -d); unset WAYLAND_DISPLAY DISPLAY
dbus-run-session -- kwin_wayland --virtual --width 1280 --height 720 --exit-with-session <script>
```

Take screenshots with `spectacle -b -n -f -o <file>`. Never use the user's desktop.
