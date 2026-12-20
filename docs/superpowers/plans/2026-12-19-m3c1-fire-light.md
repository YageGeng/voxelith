# M3c1 Fire and Light Implementation Plan

> **For agentic workers:** Implement exactly one task per run, in the order given below. Steps use checkbox (`- [ ]`) syntax. Do NOT run `git commit` or any git write (AGENTS.md rule 2). Read `AGENTS.md` first. Rule 14 matters most: no free helper functions; systems are associated functions; constants live on their owning type; test setup goes on harness structs. Do not edit `docs/` except where a task says so. Breaking changes are accepted project-wide: no migrations, no compatibility shims.

**Goal:** Add client-side block light, a fire pit (fuel, cooking, ignition by bow drill, rain, burns), torches that burn out, support-dependent blocks, and protocol v7 `Interact` / `HoldUse`.

**Architecture:**
- **Core (Bevy-free):**
  - the new content fields;
  - generic animated strip textures and per-box textures;
  - `FireState` with its pure `burn` rule, shared by live ticks and load catch-up;
  - the chunk `fires` table and `saved_time` (save format 7).
- **`voxelith-light`:** gains a block-light channel in the reserved high nibble, propagated by the same BFS code as sky light. `SkyLight` is renamed `WorldLight`.
- **Mesh and client render:** smooth both channels separately; a 16×16 lightmap with flicker; strips animated per vertex in every atlas.
- **Server:** owns fire simulation, catch-up, rain, burns, support drops and the two new messages.
- **Client:** routes right-click by the spec's priority table and shows rack items, pit info and the ignition ring.

**Tech Stack:** Rust 2024, Bevy 0.20.1 (WESL shaders), bevy_replicon 0.45, criterion, `tools/texgen.py`.

**Spec:** `docs/superpowers/specs/2026-12-19-m3c1-fire-light-design.md`. Read it before each task. Numbers come from the spec; this plan pins names, files and tests.

## Global Constraints

- **Light emission:**
  - `fire-pit-lit` 15, `torch` 14, every other block 0;
  - `light_emission` must lie in 0..=15, otherwise a load error.
- **Block light rule:**
  - `B(c) = max(emission(c), max over connected n of B(n) − max(1, opacity(c)))`;
  - opacity-15 cells hold 0;
  - connectivity uses R1's face-occlusion rule;
  - no shaft seeding.
- **Storage:** low nibble holds sky light, high nibble holds block light. Light is client-only and the protocol carries no light.
- **Skip:** a column whose own chunks and whose 8 neighbour columns contain no emitters skips block propagation.
- **Lightmap:**
  - 16×16 entries, indexed by sky level × block level;
  - block term `mix(#FFD88C, white, 0.9·(2b/15−1)²) · bright(b/15) · (1.4 + flicker)`, where `bright(L) = L/(4−3L)`;
  - the sky term, ambient #0A0A0A and the final brightness lift are unchanged from R1.
- **Flicker:**
  - updated at 20 Hz: `f += (r1−r2)·r3·r4·0.1`, then `f *= 0.9`;
  - one global value.
- **Animation:**
  - `{"strip": "<path>"}` texture refs;
  - frames = height / width;
  - every strip advances one frame per 0.1 s;
  - fluids use the same mechanism, and the old single-fluid-strip rule is deleted.
- **Fuel:** planks 1 h, logs 3 h; sticks are not fuel. A pit holds at most 12 h, and adding fuel past that is rejected.
- **Cooking:**
  - a rack holds one stack of at most 4 of the same raw cookable item;
  - it cooks only while lit, and after 0.25 h it converts to `cooks_into` with the count kept and `spoil` reset;
  - cooked food never burns;
  - rack food spoils like drops.
- **Torch:** a placed torch burns 48 h, then becomes `torch-out`. Re-placing a torch item restarts it at 48 h, and torches in inventories do not burn.
- **Rain:**
  - checked every game minute for every burning fire;
  - the fire goes out if it is raining (precipitation and temperature at or above the snow threshold) and nothing solid and nothing with opacity > 0 lies above, up to the world top;
  - the pit goes unlit and keeps its fuel; a torch becomes `torch-out`;
  - snow never extinguishes.
- **Burns:**
  - a player AABB intersecting a lit pit cell takes 1 `Fire` damage;
  - the existing 0.5 s per-cause cooldown applies;
  - torches never hurt.
- **Support:**
  - `needs_support` blocks need a full solid block below and cannot be placed into fluid;
  - when the block below is replaced by anything else, through edits or environment changes, they drop their drop table, plus the rack for pits.
- **Ignition:**
  - `HoldUse` with a bow drill on an unlit pit with fuel;
  - takes 3 s (`FireState::IGNITE_DURATION`);
  - bow drill durability 10, −1 only on success.
- **Formats:** save format 7 and protocol v7, with no migration.
  - `Interact { pos, slot }` replaces `Harvest`.
  - `HoldUse(Option<Hold { slot, target }>)` replaces `UseItem`.
  - `FirePit { pos, fuel_minutes, rack }` is a new replicated component.
  - `DamageCause::Fire` is added.
- **Time:** default calendar, so 1 game hour = 2 real minutes. All fire durations are game hours.

## Review Focus

1. **Environment removes the support.** Lake ice melting or a snow block disappearing under a torch or a fire pit must drop it, never leave it floating. Pinned in Task 4 (`torch_drops_when_supporting_ice_melts`).
2. **Two players act on one pit in the same tick.** Both take the rack: the rack is handed out exactly once. Both add fuel at 11.5 h: only the first succeeds. Pinned in Task 5 (`two_players_take_rack_once`, `fuel_cap_applies_per_action`).
3. **A chunk with a burning pit is unloaded and reloaded several times without a save in between.** The catch-up must equal continuous burning, with no double-counted hours. Pinned in Task 4 (`reload_without_save_matches_continuous_burn`).
4. **A torch at a column edge whose neighbour column lights later, then unloads.** Light must flow into the late column and be removed again without leftovers. Pinned in Task 2 (`block_light_crosses_into_late_column`).
5. **Placing a torch or fire pit into water, or onto a slab or loose stones.** The placement is rejected and the item is not consumed. Pinned in Task 5 (`support_blocks_reject_fluid_and_partial_tops`).

---

## Execution order

```
T1 core data ─► T2 light engine ─► T3 mesh + render ─► T4 server fire simulation ─► T5 server interactions + protocol v7 ─► T6 client gameplay UI ─► T7 acceptance
```

All tasks run sequentially in the shared worktree. Every task ends with: `cargo fmt --check`; `cargo clippy --workspace --tests --examples --benches -q -- -Dwarnings` with no output; `cargo test --workspace` passing. It also reports the test count.

---

### Task 1: Core content, fire state and chunk format 7

**Files:**
- `crates/voxelith-core/src/content/{mod.rs,items.rs}`;
- `crates/voxelith-core/src/shape.rs`;
- new `crates/voxelith-core/src/fire.rs`;
- `crates/voxelith-core/src/chunk/{mod.rs,codec.rs}`;
- `crates/voxelith-core/src/vitals.rs`, for `DamageCause::Fire`;
- `crates/voxelith-core/src/lib.rs`;
- `assets/content/base/{blocks,items,recipes}/*.json`;
- `tools/texgen.py` and the generated PNGs;
- core tests (`tests/content`, `tests/inventory`, `tests/vitals.rs`, new `tests/fire.rs`).

The client and server must still compile:
- add `DamageCause::Fire` to the death-screen match as "烧伤";
- rename `saved_hour` users to `saved_time` (spoilage uses `saved_time.floor() as i64`);
- the fluid atlas keeps working by reading the strip from the new texture ref. Full render support comes in T3.

**Interfaces (produces):**
```rust
// content
pub enum TextureRef { Static(PathBuf), Strip(PathBuf) }      // JSON: "block/x" or {"strip": "block/x"}
impl TextureRef { pub const FRAME_SECONDS: f32 = 0.1; pub fn path(&self) -> &Path; }
// BlockDef gains
pub light_emission: u8, pub needs_support: bool, pub fuel_hours: Option<f32>,
pub part_textures: Box<[Option<TextureRef>]>,   // parallel to the shape's boxes, None = block textures
// face textures change from PathBuf to TextureRef
// ItemDef gains
pub fuel_hours: Option<f32>, pub cooks_into: Option<ItemId>,
// ToolKind gains Firestarter (never speeds up mining)
// shape JSON boxes accept [x0,y0,z0,x1,y1,z1] or {"box": [...], "texture": <ref>}

// fire.rs
pub enum FireState { Pit { fuel_hours: f32, rack: Option<Rack> }, Torch { hours_left: f32 } }
pub struct Rack { pub stack: ItemStack, pub cooked_hours: f32 }
pub struct FireEvents { pub went_out: bool, pub cooked: bool }
impl FireState {
    pub const MAX_FUEL_HOURS: f32 = 12.; pub const COOK_HOURS: f32 = 0.25;
    pub const TORCH_HOURS: f32 = 48.;    pub const RACK_MAX: u16 = 4;
    pub const IGNITE_DURATION: Duration = Duration::from_secs(3);
    /// Advance a burning fire by `hours`; for pits burns min(hours, fuel) and cooks for the same time.
    pub fn burn(&mut self, hours: f32, content: &Content) -> FireEvents;
}
// chunk
pub fires: BTreeMap<LocalIndex, FireState>,   // pits (lit or not) and burning torches only
pub saved_time: f64,                          // replaces saved_hour
Chunk::SAVE_FORMAT = 7
```

**Rules:**
- A block's `fuel_hours` applies to its block item.
- The loader rejects:
  - a non-finite or non-positive `fuel_hours`;
  - an emission above 15;
  - a `cooks_into` that is unknown or that targets a non-food;
  - a strip whose height is not a multiple of its width.

**Content** (spec §6):
- New entries:
  - items `bow-drill` and `roasted-bolete`;
  - blocks `fire-pit`, `fire-pit-lit`, `torch` and `torch-out`;
  - recipes `bow-drill.json` and `fire-pit.json`.
- `bolete.cooks_into = "roasted-bolete"`.
- `fuel_hours` set to 1 on every planks block and 3 on every log block.
- `needs_support` set on loose stones, loose sticks, both bush blocks, the bolete block and the four new blocks.
- Water uses `{"strip": "block/water_still"}`.
- `tools/texgen.py` generates:
  - `block/fire_pit.png`;
  - `block/fire.png` (16×128, 8 frames);
  - `block/torch.png` and `block/torch_out.png`;
  - `item/bow_drill.png` and `item/roasted_bolete.png`.

- [ ] **Step 1: Tests**
  - `fire_content_loads`: emissions are 15/14/0/0; the bow drill is a `Firestarter` with durability 10; roasted bolete has 200 satiety and 96/48 h; planks have 1 fuel hour and logs 3; sticks have `None`; `needs_support` is set on the 9 blocks listed above.
  - `box_texture_and_strip_refs_parse`: `fire-pit-lit` has `part_textures` with `Strip("block/fire")` on its flame boxes and `None` on its log boxes.
  - `content_rejects_bad_fire_fields`: each of emission 16, fuel 0, fuel NaN, `cooks_into` a non-food, and a 16×40 strip fails, naming its key.
  - `pit_burn_stops_at_fuel_and_goes_out`: fuel 0.5, `burn(2.)` gives fuel 0 and `went_out`. The rack's `cooked_hours` grew by only 0.5.
  - `rack_cooks_after_quarter_hour`: 4 bolete, `burn(0.24)` leaves them raw; a further `burn(0.02)` gives 4 roasted bolete with `spoil == Some(0)` and `cooked`.
  - `cooked_rack_never_changes`: a rack of roasted bolete under `burn(10.)` is unchanged.
  - `torch_burns_out_after_48_hours`
  - `chunk_fires_roundtrip`: a chunk with a pit (rack included), a torch and `saved_time = 123.456` survives the codec exactly.
- [ ] **Step 2–3:** Implement until green.
- [ ] **Step 4:** Workspace green. Core has no Bevy dependency.

### Task 2: Block-light channel in `voxelith-light`

**Files:**
- `crates/voxelith-light/src/{lib.rs,engine.rs,chunk.rs}`;
- `crates/voxelith-light/benches/light.rs`;
- `crates/voxelith-light/tests/light/*`;
- call sites in client and mesh, for the rename and the accessors.

**Interfaces:**
- Consumes `BlockDef::light_emission`.
- Produces:
```rust
pub struct WorldLight { /* was SkyLight; same constructor and entry points */ }
impl WorldLight { pub fn light_column(..) -> LightChanges; pub fn edit(..) -> LightChanges; pub fn unload_column(..) -> LightChanges; pub fn chunk(&self, ChunkPos) -> Option<&Arc<ChunkLight>>; pub fn is_lit(&self, IVec2) -> bool; }
impl ChunkLight { pub fn sky(&self, i: LocalIndex) -> u8; pub fn block(&self, i: LocalIndex) -> u8; }   // replaces get()
pub struct LightTables { /* existing */ pub emission: Box<[u8]> }
```
- One propagation routine, parameterised by channel. Only the sky channel seeds shafts.
- Emitter counts are kept per loaded chunk for the skip rule. An edit that adds or removes an emitter updates the count.

- [ ] **Step 1: Tests** (`crates/voxelith-light/tests/light/`)
  - `torch_light_falls_off_by_one`: a 14 emitter in open air reads 14, 13, … 1, 0 along an axis; diagonal distance is Manhattan.
  - `block_light_respects_opacity_and_faces`: a leaf or water cell costs 1 per step; an opaque wall stops it; a bottom slab's covered face blocks it from below.
  - `block_light_edit_matches_full_relight`: on a random scene, place, remove and swap lit/unlit emitters in sequence. After each edit the incremental result equals relighting from scratch, for both channels.
  - `block_light_crosses_into_late_column` (Review Focus 4): a torch at x = 31 of column (0,0); lighting (1,0) later raises its cells; unloading (1,0) then relighting it gives the same values with no leftovers in (0,0).
  - `block_light_order_independent`: lighting a 3×3 column set in two different orders gives identical arrays.
  - `no_emitters_skips_block_pass`: a column set with no emitters has all block nibbles 0. Use a counter or a public stat to prove the block pass did not run.
- [ ] **Step 2–3:** Implement until green.
- [ ] **Step 4: Bench.** Run `cargo bench -p voxelith-light` before and after. Lighting columns with no emitters regresses ≤ 5%; report both numbers. Workspace green.

### Task 3: Mesh, atlas strips, shader and lightmap

**Files:**
- `crates/voxelith-mesh/src/{lib.rs,volume.rs}`;
- `crates/voxelith-client/src/{atlas.rs,items.rs,light.rs}`;
- `crates/voxelith-client/src/render/{terrain.rs,terrain.wesl,fluid.wesl,lightmap.wesl}`;
- `crates/voxelith-client/src/sky/mod.rs`, for the lightmap and flicker;
- mesh benches and tests.

**Interfaces:**
```rust
// voxelith-mesh
pub struct ChunkMeshData { /* … */ pub light: Vec<[f32; 4]> }  // [sky/15, block/15, shade×ao, frames (0 = static)]
pub struct MeshBlock { /* … */ pub frames: [u8; 6], pub parts: Box<[Option<(UvRect, u8)>]> } // per-box uv + frames
// client
impl SkyState { pub(crate) fn lightmap(daylight: f32, rain: f32, flicker: f32) -> [Vec4; 256] }   // index = sky * 16 + block
pub(crate) struct Flicker(pub f32);   // Resource, stepped at 20 Hz in FixedUpdate-like timer
```

**Implementation:**
- **Vertex data:** a custom `Float32x4` vertex attribute at the current UV_1 location replaces UV_1. `terrain.wesl` passes it through its own varyings struct. The fragment shaders build Bevy's `VertexOutput` from those varyings before calling `pbr_input_from_standard_material`.
- **Animation:** when `frames > 0`, the fragment adds `(floor(time / 0.1) % frames) * stride` to `uv.y`. `stride` is a per-atlas uniform: one padded slot divided by the atlas height.
- **Atlas:** each strip's frames are packed into consecutive rows of one column in its layer's atlas.
- **Fluid:** `FluidLight.frames` and the special strip path are deleted. The fluid layer samples the translucent atlas with the same per-vertex animation.
- **Lightmap sampling:** `lightmap.wesl` interpolates bilinearly over (sky, block).
- **Items:** dropped items fill `[sky, block, 1, 0]`, both channels sampled from `ClientLight`.

- [ ] **Step 1: Tests**
  - `block_light_smoothed_per_channel`: a quad next to a torch has its corner block light averaged from 4 samples with the R1 `L'` substitution. Sky light is unaffected by the torch.
  - `fallback_block_light_is_zero`: corners in an unloaded neighbour read block 0 and sky 15.
  - `diagonal_uses_max_channel`: R1's flip test case reproduced with block light instead of sky light.
  - `box_texture_override_meshes_part_uv`: the flame boxes of `fire-pit-lit` carry the strip UV with frames = 8; the log boxes carry the block UV with frames = 0.
  - `lightmap_block_reference_values`: on the pre-lift colour, at sky 0 and flicker 0, block 15 gives (1, 1, 1), block 12 gives (0.74, 0.67, 0.53) ± 0.01, block 8 gives (0.35, 0.30, 0.21) ± 0.01 and block 0 gives 0.04. The sky-only column (block 0) equals the old 16-entry table.
  - `flicker_bounded_and_decays`: 10 000 steps stay within ±0.9; with the random terms forced to 0 it decays geometrically.
  - `strip_frames_packed_contiguously`: the water (32) and fire (8) strips occupy consecutive rows with the advertised stride.
  - Keep existing atlas and fluid tests green, updated to the new layout.
- [ ] **Step 2–3:** Implement until green.
- [ ] **Step 4:**
  - Mesh bench: the regression is ≤ 5% on terrain without emitters; report it.
  - Smoke screenshot in a private virtual KWin session (§ isolation rule below): a torch placed by a throwaway driver in a dark area shows warm light, and water still animates. Save to `/tmp/vx-m3c1-t3/`.
  - Workspace green.

### Task 4: Server fire simulation, support, burns and format 7

**Files:**
- new `crates/voxelith-server/src/fire.rs` (`Fires` resource plus systems);
- `crates/voxelith-server/src/{edits.rs,environment.rs,items.rs,vitals.rs,world.rs,lib.rs}`;
- `crates/voxelith-server/src/save/{mod.rs,queue.rs}`;
- `crates/voxelith-protocol/src/messages.rs`, for the `FirePit` component and its registration;
- server tests: new `tests/server/fire.rs` and `tests/server/support.rs`.

**Interfaces:**
```rust
// protocol
#[derive(Component, Serialize, Deserialize, Clone, PartialEq)]
pub struct FirePit { pub pos: BlockPos, pub fuel_minutes: u16, pub rack: Option<(ItemStack, u8)> }
// server
pub(crate) struct Fires { active: HashSet<BlockPos>, pits: HashMap<BlockPos, Entity> }   // Resource
impl Fires {
    pub(crate) fn tick(..);            // advances active fires by this tick's game hours via FireState::burn
    pub(crate) fn rain(..);            // once per game minute
    pub(crate) fn on_load(chunk: &mut Chunk, now: f64, content: &Content, …);   // catch-up, then index
    pub(crate) fn publish(..);         // FirePit components, only when rounded values change
}
pub(crate) struct Support;             // settles needs_support above every changed cell
```
- Every block write funnels into the same post-write hook:
  - `Edits::apply`;
  - environment batches;
  - the fire state swaps (lit↔unlit, `torch`→`torch-out`).
- The hook keeps `fires` entries consistent:
  - create a `Pit { fuel_hours: 0, rack: None }` entry on placing a pit;
  - create a `Torch { hours_left: 48 }` entry on placing a torch;
  - remove the entry when the cell becomes something else.
- The same hook runs `Support`.
- **Burns:** `PlayerVitals::tick` applies `DamageCause::Fire` for a lit pit cell intersecting the player AABB.
- **Mining a pit:** returns the `fire-pit` item and spawns the rack stack as a drop.
- **Spoilage:** `Spoilage::chunk` and `Spoilage::hourly` age rack stacks like drops.
- **Dirty and save:**
  - Value-only changes (fuel, progress) do not dirty the chunk. State swaps do.
  - On save, the current `fires` and `saved_time = now` are written.
  - On load, `Fires::on_load` catches up from `saved_time` (spec §4.8).

- [ ] **Step 1: Tests**
  - `lit_pit_burns_fuel_then_goes_out`: a pit with 1 h of fuel, lit, after 1 game hour (60 real s) is the `fire-pit` block with fuel 0; clients received the block change.
  - `rack_cooks_only_while_lit`
  - `torch_burns_out_after_48_hours`: a time skip of 48 h gives `torch-out` and removes the `fires` entry.
  - `rain_extinguishes_exposed_not_sheltered`: rain forced, two lit pits, one under a plank roof; after one game minute the exposed one is unlit with its fuel kept and the sheltered one still burns. `snow_does_not_extinguish` is the same setup with snow.
  - `standing_in_lit_pit_burns_and_kills`: health drops 2/s; death cause is `Fire`. An unlit pit does no damage.
  - `support_drops_attached_blocks`: mining the block below a torch, a pit (with rack), loose stones, a bush and a bolete drops each one's drop table, and the rack, and leaves air.
  - `torch_drops_when_supporting_ice_melts` (Review Focus 1)
  - `catch_up_after_unload`: a pit with 3 h of fuel and a raw rack is unloaded for 2 h, then reloaded: fuel 1 h, rack cooked. A torch is unloaded for 50 h: `torch-out`.
  - `reload_without_save_matches_continuous_burn` (Review Focus 3): three unload/reload cycles without dirtying the chunk give the same fuel as an uninterrupted burn, ±1 tick.
  - `fire_pit_component_updates_on_rounded_change_only`
  - `mining_pit_returns_item_and_rack`
  - `format_7_roundtrip`: fires and `saved_time` persist through a server restart.
- [ ] **Step 2–3:** Implement until green.
- [ ] **Step 4:** Run `cargo test -p voxelith-server` 5 times, all green. Workspace green.

### Task 5: Protocol v7 `Interact` and `HoldUse`, and server interactions

**Files:**
- `crates/voxelith-protocol/src/{lib.rs,messages.rs}` and `tests/local`;
- `crates/voxelith-server/src/{harvest.rs,eating.rs,fire.rs,edits.rs,lib.rs}`;
- new `crates/voxelith-server/src/interact.rs`;
- `crates/voxelith-client/src/interaction.rs`: a minimal switch to the new messages so the client compiles and keeps harvest and eating working. The full priority table is T6.
- Server tests.

**Interfaces:**
```rust
pub const PROTOCOL_VERSION: u32 = 7;
pub struct Interact { pub pos: BlockPos, pub slot: u8 }                 // client → server, ordered; replaces Harvest
pub struct HoldUse(pub Option<Hold>);                                    // client → server, ordered; replaces UseItem
pub struct Hold { pub slot: u8, pub target: Option<BlockPos> }
// server
pub(crate) struct Interactions;   // routes Interact by spec §5.1 rows 1,3,4,5,6 in order
// Eating becomes the food branch of the held-use state; ignition is the other branch:
pub(crate) enum HeldUse { Eat { slot: u8, item: ItemId, elapsed: Duration }, Ignite { slot: u8, pos: BlockPos, elapsed: Duration } }
```
- Every request is validated for:
  - reach, border and not dead;
  - target block ID and held stack (slot and item);
  - the fuel cap and the rack limit.
- **Interact outcomes:**
  - a torch from the pit goes to the inventory first, otherwise drops at the player's feet;
  - taking the rack moves what fits and leaves the rest on the rack;
  - when no row 1–6 applies, nothing happens. Placing still uses the existing `PlaceBlock`.
- **Placement:** `PlaceBlock` rejects `needs_support` blocks onto non-full or non-solid tops or into fluid, and does not consume the item.
- **Ignite:**
  - It continues while: the target is unchanged, the pit is still unlit with fuel, and the selected stack is the same bow drill.
  - After `IGNITE_DURATION` the pit is swapped to `fire-pit-lit` and the drill loses 1 durability. At 0 the drill is removed.
  - The hold then ends.

- [ ] **Step 1: Tests**
  - `protocol_delivery_guarantees`: `Interact` and `HoldUse` are ordered client→server; `Harvest` and `UseItem` no longer exist.
  - `interact_harvests_ripe_bush`: the existing harvest tests are ported to `Interact`.
  - `add_fuel_until_cap`: logs at 10 h, then 11 h: the second log (to 14 h) is rejected and not consumed. Sticks are never accepted as fuel.
  - `fuel_cap_applies_per_action` (Review Focus 2)
  - `light_torch_from_lit_pit`: a stick on a lit pit gives −1 stick and +1 `torch`; with a full inventory the torch drops at the feet. A `torch-out` works the same way. On an unlit pit nothing happens.
  - `rack_put_and_take`: putting 6 bolete places 4 and leaves 2 in hand; adding 1 more bolete to 3 raw gives 4; adding roasted to raw is rejected; an empty hand takes all of it; a full inventory takes what fits.
  - `two_players_take_rack_once` (Review Focus 2)
  - `ignite_after_three_seconds`: one `HoldUse` lights the pit at 3 s and not at 2.9 s; durability is 9.
  - `ignite_interrupts`: changing the slot, losing reach, the pit being mined, fuel 0, or releasing each cancels and keeps durability.
  - `bow_drill_last_use_breaks_after_lighting`
  - `eating_still_works_via_holduse`: the existing eating tests are ported.
  - `support_blocks_reject_fluid_and_partial_tops` (Review Focus 5)
- [ ] **Step 2–3:** Implement until green.
- [ ] **Step 4:** Run `cargo test -p voxelith-server` 5 times. Workspace green.

### Task 6: Client right-click routing, rack rendering, pit info and burns UI

**Files:**
- `crates/voxelith-client/src/{interaction.rs,items.rs,hud.rs}`;
- `crates/voxelith-client/src/ui/death_screen.rs`;
- client tests.

**Interfaces:**
- Consumes `FirePit`, `Interact`, `HoldUse` and `FireState::IGNITE_DURATION`.
- `InteractionMessages::right_click` implements spec §5.1 in order:
  - rows 1 and 3–6 send `Interact`;
  - row 2 starts a `HoldUse` with a target;
  - row 7 sends the existing `PlaceBlock`;
  - row 8 starts a `HoldUse` without a target.
- The client mirrors only what it can see:
  - the target block ID;
  - the held item's definition;
  - `FirePit` (fuel > 0, rack contents).
  The server remains authoritative.
- The progress ring cycles `BITE_DURATION` for eating and `IGNITE_DURATION` for ignition.
- Rack items render with the dropped-item renderer, centred 0.5 above the pit's top, without spin or bob.
- The HUD selection label shows `火塘 · 燃料 {h:.1} 小时 · 烤制 {p}%` or `已烤熟`, omitting the empty parts.
- The death screen maps `Fire` to "烧伤".

- [ ] **Step 1: Tests**
  - `right_click_routes_by_priority`: table-driven over the spec rows. Each case asserts exactly one written message of the expected type, and no message for "nothing applies".
  - `ignite_hold_sends_once`: holding for 4 s writes one `HoldUse(Some { target })` and the release writes one `None`.
  - `pit_label_text`: fuel 150 min with rack 60% gives `火塘 · 燃料 2.5 小时 · 烤制 60%`; fuel 0 with a cooked rack gives `火塘 · 已烤熟`; empty gives `火塘`.
  - `rack_item_follows_component`: adding or removing the rack spawns or despawns the display entity.
- [ ] **Step 2–3:** Implement until green.
- [ ] **Step 4:** `cargo test -p voxelith-client` 3 times. Workspace green.

### Task 7: Acceptance, README and docs

**Files:**
- `README.md`;
- `docs/superpowers/README.md`;
- `docs/superpowers/specs/2026-12-19-m3b-vitals-design.md` and `docs/superpowers/specs/2026-12-19-r1-lighting-design.md`: a one-line status pointer at the top of each.

- [ ] **Step 1:** Take the screenshots of spec §9.2 in a private virtual KWin session and save them to `/tmp/vx-m3c1/`. Prepare state with a throwaway driver outside the repo; add no debug hooks to production code. Look at every image and describe it; fix and reshoot anything wrong.
- [ ] **Step 2:** README: block light, the fire pit loop, the fuel table, torches, rain, burns, support, save format 7 and protocol v7.
- [ ] **Step 3:** Docs index:
  - mark the M3b spec 部分现行: format 6, protocol v6, `Harvest` and `UseItem` are superseded by M3c1;
  - mark the R1 spec 部分现行: sky-only light and the 16-entry lightmap are superseded by M3c1;
  - mark this plan 历史, with any deviations noted;
  - add matching status lines at the top of those specs.
- [ ] **Step 4:** Final run:
  - fmt, clippy and workspace tests;
  - server tests 5×;
  - the free-function scan on Rust files: only `main`, `cyc`, `smoothstep` and `smootherstep` may be free;
  - core, worldgen, light and mesh stay Bevy-free.

**Isolation rule (T3, T7):** run the real client only inside a private virtual session:

```
XDG_RUNTIME_DIR=$(mktemp -d); unset WAYLAND_DISPLAY DISPLAY
dbus-run-session -- kwin_wayland --virtual --width 1280 --height 720 --exit-with-session <script>
```

Take screenshots with `spectacle -b -n -f -o <file>`. Never use the user's desktop.
