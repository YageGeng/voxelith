# M2a Time and Weather Implementation Plan

> **For agentic workers:** Implement exactly one task per run, in the order given below. Steps use checkbox (`- [ ]`) syntax. Do NOT run `git commit` or any git write (AGENTS.md rule 2). Read `AGENTS.md` first. In particular, rule 14 forbids free helper functions: systems are associated functions on their owner type, and test setup belongs on harness structs. Do not edit `docs/`. Breaking changes are accepted project-wide.

**Goal:** Add a calendar, a sun, runtime temperature and deterministic precipitation, shared between server and client through a pure crate. Use them to drive the sky colour, night brightness, seasonal and frost tinting, rain and snow quads, and the HUD.

**Architecture:**
- A new pure-Rust crate `voxelith-climate` holds calendar, sun, temperature and precipitation math. Worldgen, server and client all use it.
- The server owns time. It syncs time every 60 s and sends each column's annual climate once. The client computes everything else locally.
- Seasonal tint is baked into vertex colours at mesh time. No shaders.

**Tech Stack:** Rust 2024, Bevy 0.20.1, bevy_replicon 0.45, glam, `noise` 0.9 (OpenSimplex), serde.

**Spec:** `docs/superpowers/specs/2026-12-19-m2a-time-weather-design.md`. Read it before each task. Formulas and numbers come from the spec; this plan pins names, files and tests.

## Global Constraints

- **Calendar:** `minutes_per_day = 48.0`, `days_per_month = 9`, 12 months (108 days), 24 hours per day. New world starts at `total_hours = 870.0` (year 1, May 1, 06:00). Year 1 is the first year.
- **Seasons:** northern spring is months 3–5, summer 6–8, autumn 9–11, winter 12–2. The southern hemisphere is shifted 6 months.
- **Season buckets:** 24 per year. `season_rel = (year_rel + 1/12 [+ 0.5 if southern]) % 1`.
- **Sun:** `δ = −23.44°·cos(2π(year_rel + 10/365))`, `h = 2π(day_rel − 0.5)`, `φ = signed_lat·π/2`, and `daylight = smoothstep(−6°, +6°, elevation)`.
- **Temperature:** exactly spec §2.3 (`amp = |lat|·65`, smootherstep season term, diurnal `18 − rain·13` with coldest 04:00 and warmest 16:00, `yearly·3 + daily` noise).
- **Precipitation:** spec §2.4. Hours with precipitation > 0 over 108 days must be < 10% at rain 0.1, 20–40% at rain 0.5, and 50–85% at rain 0.9, averaged over 4 seeds × 3 positions. Each individual sample may deviate by 15 points, but no wet sample may exceed 90%. It is snow when T < 4 °C.
- **world.json:** `{"format_version":3,"seed":..,"border":..,"calendar":{"minutes_per_day":48.0,"days_per_month":9},"total_hours":..}`.
- **Protocol:** `PROTOCOL_VERSION = 3`.
- **Server time:** the server clock advances only while at least one session exists. `TimeSync` is sent every 60 real seconds and immediately when the paused state changes.
- **Sky:** night `(0.02,0.03,0.08)` at −12°, dusk `(0.85,0.55,0.40)` at 0°, day `(0.51,0.76,0.97)` at ≥ +12°. Rain dimming is `lerp(1, 0.65, precip)`. `brightness = (0.15 + 0.85·daylight)·rain_dim`. Only update materials when brightness changes by more than 0.01.
- **Tint (spec §4.2):**
  - Climate is bilinear over T ∈ [−20, 35] °C and rain ∈ [0, 1].
  - `season_weight = clamp((20 − mean_T)/20, 0, 1)`.
  - Frost is `smoothstep(0, −4, seasonal_T)` using the bucket's midpoint time.
  - Remesh at most 64 tinted chunks per frame after a bucket change.
- **Precipitation quads:**
  - Radius 24, count `precip × 600`, spawned between `rain_height + 1` and `eye + 16`.
  - Rain: 1/16 × 0.8 blocks at 12 b/s.
  - Snow: 0.12 blocks at 1.5 b/s with drift.
  - Billboarded around Y only. Unlit `AlphaMode::Blend`.
- **Visual constraint:** no lights, shadows, fog, clouds or custom shaders.

## Review Focus

1. **Chunk meshed before its column climate arrives** (reconnect, ordering slip). It must mesh with a neutral tint (white), not panic, and remesh when the climate arrives. Pinned in Task 6 (`chunk_without_climate_uses_neutral_tint_then_remeshes`).
2. **Far coordinates** (x or z ≈ 29,000,000). Temperature and precipitation must stay finite and spatially continuous. Pinned in Task 1 (`climate_finite_and_continuous_far_from_origin`).
3. **Southern hemisphere.** The season label, the colormap season shift (+0.5) and the temperature phase must all flip together. Pinned in Task 1 (`southern_seasons_opposite`, `southern_season_rel_shifted_half_year`).
4. **Rain next to unloaded columns.** Particles over columns without a heightmap are skipped, with no panic and no rain through unknown roofs. Pinned in Task 7 (`no_particles_over_unloaded_columns`).
5. **Paused server time.** A paused `TimeSync` must freeze the client clock (sky and HUD stop advancing) until an unpaused sync arrives. Pinned in Task 5 (`paused_clock_does_not_advance`).

---

## Execution order and workers

```
T1 climate crate (astra) ─┬─► T4 worldgen+server+protocol (astra) ─► T5 client time/climate/sky/HUD (astra) ─┐
T2 colormaps in core (astra) ─► T3 content: grey textures, colormaps, tint fields (deepseek) ──────────────────┼─► T6 tint meshing (astra) ─► T7 precipitation + screenshots + README (astra)
```

T1 and T2 can run in parallel; they touch disjoint crates. Re-read the root `Cargo.toml` before editing it.

---

### Task 1: `voxelith-climate` crate

**Files:**
- Create `crates/voxelith-climate/{Cargo.toml,src/lib.rs,src/calendar.rs,src/latitude.rs,src/sun.rs,src/clock.rs}`. Tests go inline.
- Move `Latitude` from `crates/voxelith-worldgen` into this crate.
- Make worldgen depend on `voxelith-climate`. Worldgen output must stay byte-identical: the M1 map command must produce the same PNG hash as before (compute it before your change).

**Interfaces (produces):**
```rust
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CalendarConfig { pub minutes_per_day: f64, pub days_per_month: u32 }   // Default: 48.0, 9
impl CalendarConfig { pub const MONTHS: u32 = 12; pub const HOURS_PER_DAY: f64 = 24.0;
  pub fn days_per_year(&self) -> u32; pub fn game_hours_per_real_second(&self) -> f64 }
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GameTime { pub total_hours: f64 }
impl GameTime { pub const NEW_WORLD: GameTime = GameTime { total_hours: 870.0 };
  pub fn total_days(&self) -> f64; pub fn year_rel(&self, cfg: &CalendarConfig) -> f64; pub fn day_rel(&self) -> f64; pub fn hour(&self) -> f64;
  pub fn date(&self, cfg: &CalendarConfig) -> CalendarDate;            // year from 1, month 1..=12, day 1..=days_per_month, hour, minute
  pub fn season(&self, cfg: &CalendarConfig, northern: bool) -> Season;
  pub fn season_rel(&self, cfg: &CalendarConfig, northern: bool) -> f64;
  pub fn season_bucket(&self, cfg: &CalendarConfig) -> u8;              // 0..24
  pub fn bucket_midpoint(&self, cfg: &CalendarConfig) -> GameTime;      // middle of the current bucket
  pub fn advanced(&self, real_seconds: f64, cfg: &CalendarConfig) -> GameTime }
pub struct CalendarDate { pub year: u32, pub month: u8, pub day: u8, pub hour: u8, pub minute: u8 }
pub enum Season { Spring, Summer, Autumn, Winter }
pub struct Latitude { pub t: f32, pub northern: bool }   // moved; adds:
impl Latitude { pub fn at(z: i32, polar_equator_distance: f64) -> Self; pub fn signed(&self) -> f32 /* ±(1 − t), north positive */ }
pub struct SunPosition { pub elevation: f32 /* radians */ }
impl SunPosition { pub fn at(lat: &Latitude, time: &GameTime, cfg: &CalendarConfig) -> Self; pub fn daylight(&self) -> f32 }
pub struct ClimateClock { .. }     // owns the yearly/daily/N4/N3 noise fields, built once
impl ClimateClock { pub fn new(seed: u64) -> Self;
  pub fn temperature(&self, mean: f32, rain_mean: f32, lat: &Latitude, time: &GameTime, cfg: &CalendarConfig) -> f32;
  pub fn seasonal_temperature(&self, mean: f32, lat: &Latitude, time: &GameTime, cfg: &CalendarConfig) -> f32;
  pub fn precipitation(&self, x: i32, z: i32, rain_mean: f32, time: &GameTime) -> f32;
  pub const SNOW_BELOW: f32 = 4.0; }
```
`smoothstep`, `smootherstep` and `cyc` are owner-less pure math. They may stay free functions, each with a comment explaining why (rule 14).

- [ ] **Step 1: Tests**
  - Calendar:
    - `new_world_is_may_first_six`
    - `month_and_year_roll_over`
    - `year_rel_zero_on_jan_first`
    - `season_buckets_wrap`
    - `southern_seasons_opposite` (Review Focus 3)
    - `southern_season_rel_shifted_half_year` (Review Focus 3): `season_rel(.., northern=false) == (season_rel(.., true) + 0.5) % 1`.
  - Sun:
    - `equinox_noon_equator_overhead`: elevation > 85° at `year_rel ≈ 0.2`.
    - `summer_days_longer_at_mid_latitude`: at signed latitude 0.5, the summer day is more than 4 h longer than the winter day (count hours with daylight > 0.5).
    - `polar_night_and_day`: at latitude ±1 in winter, daylight is 0 at every hour; in summer it is > 0 at every hour.
  - Temperature:
    - `coldest_mid_january_north_mid_july_south`
    - `seasonal_amplitude_is_lat_times_65`
    - `coldest_4am_warmest_4pm`
    - `rain_damps_daily_swing`
    - `deterministic_across_instances`
  - Precipitation:
    - `rain_fraction_matches_climate`: over 108 days, hourly, at 3 positions, for rain means 0.1 / 0.5 / 0.9, the hours with precip > 0 are < 10% / 20–40% / > 50%.
    - `precipitation_spatially_continuous`
    - `climate_finite_and_continuous_far_from_origin` (Review Focus 2)
    - `snow_below_four_degrees`
- [ ] **Step 2–4:** Implement until green. Then:
  - `cargo tree -p voxelith-climate | grep -c bevy` prints 0.
  - Workspace tests, clippy (with tests, examples and benches) and fmt all pass.
  - The map PNG hash is unchanged.

### Task 2: Colormaps and block tint in core content

**Files:**
- `crates/voxelith-core/src/content/{mod.rs,registry.rs}`
- A new `crates/voxelith-core/src/content/colormap.rs`
- Fixtures under `crates/voxelith-core/tests/content/fixtures/`

**Interfaces (produces):**
```rust
pub struct ColormapId(pub u16);
pub struct Colormap { pub climate: [[[f32; 3]; 2]; 2] /* [cold|hot][dry|wet], linear RGB */, pub season: Vec<SeasonKey>, pub frost: [f32; 3] }
pub struct SeasonKey { pub at: f32, pub color: [f32; 3], pub weight: f32 }
#[derive(TypedBuilder)] pub struct TintSample { pub mean_temperature: f32, pub rainfall: f32, pub season_rel: f32, pub seasonal_temperature: f32 }
impl Colormap { pub fn sample(&self, s: &TintSample) -> [f32; 3] }   // spec §4.2, linear RGB 0..1
pub struct BlockTint { pub colormap: ColormapId, pub faces: [bool; 6] /* Face::ALL order */ }
// BlockDef gains: pub tint: Option<BlockTint>
impl BlockRegistry { pub fn colormap(&self, id: ColormapId) -> &Colormap; pub fn colormaps(&self) -> &[Colormap] }
```
- **Content format:** `colormaps/<code>.json` in each pack. Colours are sRGB `"#rrggbb"` strings, converted to linear at load. Season keys must be sorted by `at` within [0, 1), and the keyframes wrap cyclically.
- **Block JSON:** `"tint": { "colormap": "grass", "faces": ["up"] }`. A bare code resolves in the same pack; `pack:code` resolves elsewhere. Omitted `faces` means all faces.
- **Errors** name the file and key: unknown colormap, unknown face name, unsorted keys, bad colour string, unknown field.

- [ ] **Step 1: Tests**
  - `summer_samples_base_climate_colour`
  - `tropics_ignore_season`: mean T = 25 gives `season_weight` 0.
  - `frost_full_at_minus_four`
  - `climate_bilinear_corners`
  - `season_keys_wrap_cyclically`
  - Fixture tests: `unknown_colormap_rejected`, `unsorted_season_keys_rejected`, `bad_colour_rejected`, `tint_faces_default_all`.
- [ ] **Step 2–4:** Implement until green. Existing content (no tints yet) still loads. clippy and fmt pass.

### Task 3: Content — grey textures, colormaps, tint fields (deepseek)

**Files:**
- `tools/texgen.py`, and regenerate `assets/content/base/textures/block/*.png`
- New `assets/content/base/colormaps/{grass,oak,birch,pine}.json`
- `assets/content/base/blocks/{soil-*-grass,leaves-*}.json`

**What to do:**
- Make `grass_top_lush`, `grass_top` and `grass_top_dry` greyscale, keeping their relative brightness. Make `leaves_oak`, `leaves_birch` and `leaves_pine` greyscale, keeping their alpha masks.
- Every other texture stays byte-identical.
- Add `"tint": {"colormap": "grass", "faces": ["up"]}` to the three grass soils. Add `"tint": {"colormap": "<species>"}` to the three leaves.
- Colormap values:

| Colormap | Climate | Season keys | Frost |
|---|---|---|---|
| `grass` | cold_dry `#8a9a5b`, cold_wet `#5a8a4a`, hot_dry `#b0a050`, hot_wet `#4a9a38` | `{0.00,#7a6a48,0.6}`, `{0.25,#86c04e,0.25}`, `{0.50,#000000,0.0}`, `{0.75,#a89048,0.5}` | `#e6eef2` |
| `oak` | cold_dry `#5f7f3f`, cold_wet `#4a7a3a`, hot_dry `#7a8a3a`, hot_wet `#3f7f2f` | `{0.00,#6a5034,0.7}`, `{0.25,#7cb848,0.25}`, `{0.50,#000000,0.0}`, `{0.75,#c4602a,0.85}` | `#dfe8ec` |
| `birch` | climate as oak | autumn key `{0.75,#d8b032,0.9}`; other keys as oak | `#dfe8ec` |
| `pine` | cold_dry `#3f5f3f`, cold_wet `#2f5a3a`, hot_dry `#4f6a3a`, hot_wet `#2f603a` | every key has weight ≤ 0.15 (evergreen), colour a slightly darker green | `#d8e4e8` |

- [ ] **Step 1:** Run `python3 tools/texgen.py` twice. The `sha256sum` output must be identical between runs. Only the 6 intended PNGs may differ from before the change.
- [ ] **Step 2:** `cargo test -p voxelith-core` passes; add an assertion in `loads_base_pack` that the 4 colormaps load and `base:leaves-oak` has a tint. Clippy and fmt pass.

### Task 4: Worldgen column climate, server clock, protocol v3

**Files:**
- worldgen: `Generator::column_climate`.
- protocol: `messages.rs`, `lib.rs`.
- server: `config.rs`, `save/mod.rs`, a new `clock.rs`, `session.rs`, `streaming.rs`, `lib.rs`.
- Tests in `crates/voxelith-server/tests/server/`.

**Interfaces (produces):**
```rust
// worldgen
pub struct ColumnClimateData { pub temperature: Box<[f32; 1024]> /* sea-level annual mean °C */, pub rainfall: Box<[f32; 1024]> }
impl Generator { pub fn column_climate(&self, column: IVec2) -> ColumnClimateData; pub fn climate_seed(&self) -> u64 /* WorldSeed::hash(.., CLIMATE channel) */ }
// protocol (PROTOCOL_VERSION = 3)
pub struct Welcome { pub block_codes: Vec<String>, pub pose: PlayerPose, pub view_radius: u32, pub border: i32,
                     pub calendar: CalendarConfig, pub time: GameTime, pub climate_seed: u64, pub polar_equator_distance: f64 }
pub struct TimeSync { pub time: GameTime, pub paused: bool }
pub struct ColumnClimate { pub column: IVec2, pub temperature: Box<[i8; 1024]> /* 0.5 °C units */, pub rainfall: Box<[u8; 1024]> /* /255 */ }
impl ColumnClimate { pub fn temperature_at(&self, x: u8, z: u8) -> f32; pub fn rainfall_at(&self, x: u8, z: u8) -> f32 }
impl From<(IVec2, &ColumnClimateData)> for ColumnClimate     // quantise with rounding + clamp
// server
#[derive(Resource)] pub struct WorldClock { time: GameTime, config: CalendarConfig, paused: bool, since_sync: f64 }
impl WorldClock { pub const SYNC_SECONDS: f64 = 60.0; /* systems: advance (FixedUpdate), sync */ }
```
- `world.json` format 3 per Global Constraints. `total_hours` is written on every save. A new world uses `GameTime::NEW_WORLD`.
- `ColumnClimate` is sent to a client before the first `ChunkData` of that column. It is sent once per column per subscription; when all layers of a column unload, it may be sent again later. The quantised arrays are cached in the column loader to avoid recomputing.
- Saved players keep their yaw and pitch; `Welcome.pose` carries them.

- [ ] **Step 1: Tests**
  - `clock_advances_only_with_sessions`
  - `total_hours_persist_across_restart`
  - `time_sync_every_sixty_seconds_and_on_pause_change`
  - `column_climate_precedes_chunk_data_once`
  - `resubscribed_column_resends_climate`
  - `welcome_carries_saved_orientation`
  - `world_json_format_3`
  - worldgen: `column_climate_matches_climate_at`, and the quantisation round-trip is within 0.25 °C.
- [ ] **Step 2–4:** Implement until green. Run the server tests 5 times with no flakes. Workspace clippy and fmt pass. The client is adapted only as far as needed to compile: it reads `Welcome.pose` and ignores the new fields. Task 5 does the real work.

### Task 5: Client clock, climate store, sky, brightness, HUD, orientation

**Files:** `crates/voxelith-client/src/{boot.rs,player.rs,hud.rs,render.rs}` and a new `crates/voxelith-client/src/climate.rs`.

**Interfaces (produces):**
```rust
#[derive(Resource)] pub struct ClientClock { time: GameTime, config: CalendarConfig, paused: bool, .. }
impl ClientClock { pub fn now(&self) -> GameTime; /* systems: apply TimeSync, extrapolate with Time<Real> */ }
#[derive(Resource)] pub struct ClientClimate { columns: HashMap<IVec2, ColumnClimate>, clock: ClimateClock, polar_equator_distance: f64 }
#[derive(SystemParam)] pub struct ClimateQuery<'w> { .. }
impl ClimateQuery<'_> { pub fn mean_temperature(&self, pos: BlockPos) -> Option<f32>;   // sea-level mean − 0.15·max(0, y − 160)
  pub fn temperature_now(&self, pos: BlockPos) -> Option<f32>; pub fn precipitation_now(&self, pos: BlockPos) -> Option<f32>; pub fn latitude(&self, z: i32) -> Latitude }
#[derive(Resource, Default)] pub struct SkyState { brightness: f32 }   // system SkyState::update sets ClearColor and the three materials' base_color per Global Constraints
```
The HUD adds the spec §4.4 line, for example `第1年 06-14 13:24  夏  21.3°C  雨 0.42` (`晴` when precip is 0). Values are `—` while the column climate is missing. The camera starts from `Welcome.pose` yaw and pitch.

- [ ] **Step 1: Tests**
  - `extrapolates_between_syncs`: error < 0.01 h.
  - `paused_clock_does_not_advance` (Review Focus 5)
  - `brightness_monotonic_in_sun_elevation`
  - `rain_dims_sky_and_brightness`
  - `materials_update_only_on_change`
  - `hud_line_format`
  - `orientation_restored_from_welcome`
  - `climate_query_none_without_column`
- [ ] **Step 2–4:** Implement until green. Workspace tests, clippy and fmt pass.

### Task 6: Seasonal and frost tint baked into meshes

**Files:**
- `crates/voxelith-mesh/src/lib.rs`, where `MeshBlock` gains `tint: Option<BlockTint>` and `MeshInput` gains `tints: &ColumnTints`.
- `crates/voxelith-client/src/{atlas.rs,render.rs,chunks.rs,climate.rs}`.

**Interfaces (produces):**
```rust
// mesh
pub struct ColumnTints { pub colors: Vec<[[f32; 3]; 1024]> /* per ColormapId, per (x,z) cell; empty = neutral white */ }
// vertex colour = face_shade × tint(cell) for faces in BlockTint.faces; others = face_shade (unchanged)
// client
impl ClientClimate { pub fn column_tints(&self, column: IVec2, bucket_time: GameTime, cfg: &CalendarConfig, registry: &BlockRegistry) -> Arc<ColumnTints> }  // cached per (column, bucket)
```
- When the season bucket changes, enqueue every loaded chunk whose last mesh contained a tinted face (track a `tinted` flag per chunk), with at most 64 submitted per frame.
- When a column's climate arrives, remesh that column's tinted chunks.
- A missing climate means neutral (white) tints (Review Focus 1).

- [ ] **Step 1: Tests**
  - mesh:
    - `tinted_face_multiplies_shade`
    - `untinted_faces_unchanged`
    - `grass_only_up_face_tinted`
  - client:
    - `bucket_change_remeshes_only_tinted_chunks`
    - `remesh_rate_limited_to_64_per_frame`
    - `chunk_without_climate_uses_neutral_tint_then_remeshes` (Review Focus 1)
    - `column_tints_cached_per_bucket`
- [ ] **Step 2–4:** Implement until green. The existing mesher equivalence test still passes; update its reference to include tint. Workspace tests, clippy and fmt pass.

### Task 7: Precipitation quads, acceptance screenshots, README

**Files:** a new `crates/voxelith-client/src/weather.rs` (precipitation plugin and rain heightmap), `README.md`.

**Interfaces (produces):**
```rust
#[derive(Resource, Default)] pub struct RainHeightmap { .. }   // per column: highest non-air, non-fluid block y; invalidated per column on ChunkData/BlockChanged
impl RainHeightmap { pub fn height(&self, x: i32, z: i32) -> Option<i32> }
#[derive(Component)] pub struct Precipitation { .. }           // owns particle state + one dynamic Mesh, unlit Blend material
```
Follow Global Constraints for counts, sizes, speeds and billboarding. The particle form (rain or snow) uses the player's `temperature_now`.

- [ ] **Step 1: Tests**
  - `heightmap_invalidated_only_for_edited_column`
  - `particle_count_proportional_to_intensity`
  - `snow_below_four_degrees_rain_above`
  - `particles_respawn_below_rain_height`
  - `no_particles_over_unloaded_columns` (Review Focus 4)
- [ ] **Step 2–4:** Implement until green. Workspace tests, clippy (with tests, examples and benches) and fmt pass. There are no module-level fns except `main` / `#[test]` / commented pure math.
- [ ] **Step 5: Acceptance screenshots.** Use the private virtual KWin session (see `/tmp/vx-water/inner.sh`; never the user's desktop). Prepare worlds by writing `world.json` (format 3, chosen `total_hours`) and `players/Player.json` (position, yaw, pitch). Take the 7 shots of spec §5.2:
  1. noon, clear sky
  2. dusk
  3. night
  4. rain (a wet region at a raining hour; find one with `ClimateClock::precipitation`)
  5. snow (a cold latitude)
  6. temperate autumn forest
  7. winter frost

  Inspect each one yourself and report the paths with what each shows.
- [ ] **Step 6:** Update `README.md` (Chinese): calendar, seasons, weather, the HUD line, how to set `total_hours` for a chosen date and time, and the new world.json format 3 (old worlds cannot be opened).
