# Avatar and Off-hand Implementation Plan

> 状态：历史。以下为原始执行记录，复选框保留计划拟定时的状态。现行规则见[人物模型与副手设计](../specs/2026-12-22-avatar-offhand-design.md)，最终验收数据和执行中的调整见[计划索引](../README.md#plans)。

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking. Implement exactly one task per run, in order. Do NOT run `git commit` or any git write (AGENTS.md rule 2); end every task with its checks and leave the tree uncommitted. Read `AGENTS.md` first; rules 1, 4, 6, 7, 12, 13 and 14 bite most often.

**Goal:** Give the player a visible body and hands in first and third person, an off-hand slot, and light from a held torch.

**Architecture:** A pure pose function drives a six-box avatar drawn with the terrain shader. A depth-range material draws the first-person hands over the world with the same camera. The inventory gains one slot, and one `HeldSlot` type names the hand in every request. Held light is a per-pixel term fed by one small shared buffer.

**Tech Stack:** Rust workspace (Bevy 0.20.1, bevy_replicon, postcard, serde), WESL, Python `tools/texgen.py`.

**Spec:** `docs/superpowers/specs/2026-12-22-avatar-offhand-design.md` (all dimensions, angles, timings and rules)

## Global Constraints

- Save format 11, still loading 8–10; protocol v12. Both change only in Task 3.
- Keys: `F5` = `toggle_perspective`, `X` = `swap_offhand`. `F` stays `toggle_fly`.
- Picking, mining and placing always start at the eye, never at the camera.
- The avatar and its pose take plain inputs (pose, motion, actions, held items). They must not read the local inventory or input directly, so that remote players can reuse them later.
- No animation files, no per-item placement config, no new dependencies.
- Frame time may grow at most 5% in the spawn scene.

## Review Focus

1. Drawing the hands must not change how the world is drawn: same indirect drawing and culling as before at every view distance (Task 2, `world_camera_keeps_indirect_drawing`; Task 6 measures distances 5, 7 and 16).
2. Switching slot, or the off-hand item, in the middle of eating or igniting cancels it, on both sides (Task 3 and 4, `hold_follows_its_own_hand`).
3. Main hand torch, off-hand stone: one click places exactly one block and charges exactly one hand, also when the request arrives after a slot change (Task 3, `placement_charges_the_named_hand`).
4. Third person inside a one-block tunnel or against a ceiling never shows the inside of a wall (Task 1, `camera_stays_out_of_walls`).
5. A torch burns in the off-hand while the chest screen is open or the game is paused: light stays, nothing flickers (Task 5, `held_light_survives_screens`).

---

### Task A (art, Gemini, parallel with Task 1): traveller skin

**Files:** `tools/texgen.py`; create `assets/content/base/textures/entity/traveler.png`

- 128×128, layout exactly as spec §2.2; helper functions address a face by part, layer and side, so no hand-written pixel rectangles are scattered around.
- Original character: weathered wool or linen tunic, belt, trousers, leather boots, short tousled hair, friendly plain face. Muted palette matching the block textures; soft shading, no pure black or white. Front, back and sides differ; seams between adjacent faces match in colour.
- Outer layer: hair volume, collar, cuffs, boot tops, belt pouch. Alpha is only 0 or 255.
- [ ] Verify size, opaque inner faces, binary alpha, unused areas fully transparent, all other PNGs byte-identical.
- [ ] Deliver `/tmp/avatar/preview.png`: the assembled figure from front, back, side and a three-quarter view beside a plank block, at rest and in a walking pose.

### Task 1: Avatar and third person

**Files:**
- Create: `crates/voxelith-client/src/avatar/mod.rs` (plugin, entities, lighting), `avatar/pose.rs` (pure pose), `avatar/rig.rs` (boxes, UVs, meshes), `crates/voxelith-client/src/view.rs` (perspective and camera)
- Modify: `player.rs` (`Motion::spawn`, `Motion::follow` move into `view.rs`), `render/terrain.rs` (material for another texture), `input/mod.rs`, `assets/keymap.json`, `interaction.rs`, `hud.rs`, `boot.rs`, and every query on `Camera3d` (`items.rs`, `settings.rs`, `sky/*`, `menu/pause.rs`)

**Interfaces:**
- Produces:
  - `struct WorldCamera;` marker; all existing `With<Camera3d>` queries use it.
  - `enum Perspective { First, Back, Front }` resource, session-scoped, default `First`.
  - `struct AvatarInput { position: DVec3, yaw: f32, pitch: f32, grounded: bool, flying: bool, swing: [f32; 2], eating: [Option<f32>; 2], held: [Option<ItemId>; 2] }`, index 0 = right hand, 1 = left; written each frame by one local-player system.
  - `struct AvatarPose { body_yaw: f32, head: Quat, arms: [Quat; 2], legs: [Quat; 2] }` and `Gait::advance(&mut self, input: &AvatarInput, dt: f32) -> AvatarPose`, where `Gait` holds the smoothed state.
  - `enum AvatarPart`, and `Avatar` with one child entity per part, so Task 2 can attach items to the arms.

- [ ] **Step 1:** Failing tests for `Gait`: `limbs_swing_in_opposition`, `gait_settles_when_stopped`, `body_yaw_stays_near_view`, `swing_moves_only_its_arm`, `eating_raises_the_hand`, `walking_backwards_and_strafing_turn_the_body`. Assert the angles and times of spec §2.3.
- [ ] **Step 2:** Failing tests for the rig: `skin_faces_use_their_regions` (all 72 faces of both layers), `avatar_fits_the_player_bounds` (height 1.8, feet at 0), `missing_or_misshapen_skin_fails_boot`.
- [ ] **Step 3:** Failing tests for the view: `perspective_cycles`, `third_person_distances`, `camera_stays_out_of_walls` (open field, wall behind, 1×2 tunnel, low ceiling, slab), `picking_ignores_the_camera`, `front_view_sends_no_actions`.
- [ ] **Step 4:** Implement. The avatar is hidden in first person and after death. Sky, fog, clouds and rain follow the camera; interpolation uses the same blend as `Motion::follow`.
- [ ] **Step 5:** `cargo test --workspace --no-fail-fast` and `pre-commit run --all-files` pass. Until Task A is accepted, develop with a generated placeholder outside the repo.

### Task 2: First-person hands and held items

**Files:**
- Create: `crates/voxelith-client/src/avatar/held.rs` (held items in both views), `avatar/hands.rs` (first-person camera, sway, equip motion)
- Modify: `items.rs` (share `ItemVisuals` meshes and layer children), `interaction.rs` (swing and eating signals), `ui` and `menu` only where the default UI camera matters

**Interfaces:**
- Consumes: `AvatarInput`, `AvatarPose`, `AvatarPart`, `Perspective`, `WorldCamera`.
- Produces: `HeldItems { right: Option<ItemId>, left: Option<ItemId> }`, filled from the selected stack; the left hand stays `None` until Task 4. `Swing` with one timer per hand and `Swing::start(&mut self, hand: usize)`.

- Changed during execution: no second camera. A first draft with one disabled indirect drawing for the world and cost 84% at view distance 16. Hands use copies of the terrain materials whose vertex shader rescales the projection to 70° and maps depth into the nearest tenth of the range.
- Reuse the drop's per-layer children code by extracting it, not by copying it.

- [ ] **Step 1:** Failing tests: `world_camera_keeps_indirect_drawing`, `hands_only_in_first_person`, `empty_main_hand_shows_the_arm_only`, `held_block_uses_every_layer` (glass), `held_sprite_is_double_sided`, `changing_item_plays_one_equip`, `mining_loops_the_swing_and_placing_swings_once`, `held_items_follow_light`, `despawned_session_leaves_no_hands`.
- [ ] **Step 2:** Implement with the fixed placements as named constants in `held.rs`. Tune them against screenshots: planks, slab, glass, torch, stone axe, bolete, empty hand; nothing may cover the crosshair or hotbar at 16:9 and 4:3.
- [ ] **Step 3:** All checks pass.

### Task B (art, Gemini, parallel): 3D models for standalone items

Requested by the user during execution: held tools, torch and mushrooms must be 3D, not flat sprites. Box models with textures for all 11 standalone items, prepared outside the repo.

### Task 2c: 3D held items and a slimmer arm

**Files:** `crates/voxelith-core/src/content/items.rs` (item models), `crates/voxelith-mesh` and `crates/voxelith-client/src/{items.rs,avatar/{hands,held}.rs}`, item JSON, `tools/texgen.py`

- Item files gain an optional `model` with the block `shape` schema plus `textures`, and an optional `"grip": "handle"`. Blocks may also set `grip`; the default is `palm`.
- Held and dropped items use the item's model, or else the block's own shape, even when `item_texture` is set. A flat sprite is only the last resort for content without a model. Inventory icons do not change: `item_texture` and item textures stay flat there.
- `handle` items pass through the fist: the grip point is the model's centre line at y = 3/16, the model's +Y is the working end. `palm` items rest on the hand as blocks do.
- First person only: the arm is three quarters as thick and sits lower; third-person proportions do not change.

- [ ] Tests: every standalone item has a model; model errors name file and field; held and dropped torch, tool and bolete are models with more than one face direction; icons are byte-identical; the fist encloses the handle with material visible on both sides; empty hand unchanged in length.

### Task 3: Off-hand in core, protocol and server

**Files:**
- Modify: `crates/voxelith-core/src/inventory/{mod,menu}.rs`, `crates/voxelith-core/src/chunk/codec.rs` (format number), `crates/voxelith-protocol/src/{player,lib}.rs`, `crates/voxelith-server/src/{edits,interact,held_use,mining}.rs`, save code and fixtures; in the client only what is needed to compile, sending `HeldSlot::Hotbar(selected)`

**Interfaces:**
- Produces:
  - `enum HeldSlot { Hotbar(u8), Offhand }` with `From<HeldSlot> for SlotRef`; `SlotRef::Offhand`; `InventoryData::offhand: Option<S>` with `#[serde(default)]`.
  - `Inventory::held(&self, HeldSlot) -> Option<&ItemStack>`, `take_held(&mut self, HeldSlot) -> Option<ItemStack>`, `damage_held(&mut self, HeldSlot)`, `Inventory::wields(&self, HeldSlot) -> bool` (selected slot or off-hand). The `*_selected` helpers go away where these replace them.
  - `InventoryAction::Swap { slot: SlotRef, with: HeldSlot }`; `slot` fields of `PlaceBlock`, `Interact` and `Hold` are `HeldSlot`.

- `slots_mut`, `map_stacks`, `area`, `cell`, `destinations`, `spread` limits and `collect` include the off-hand as spec §5.2 says; `insert` does not.

- [ ] **Step 1:** Failing core tests: every `InventoryAction` on the off-hand slot, with and without a chest; `swap_with_offhand` (hotbar, backpack, chest, crafting output into empty and occupied off-hand); `pickup_never_enters_the_offhand`; `spread_limit_counts_the_offhand`.
- [ ] **Step 2:** Failing server tests: `placement_charges_the_named_hand`, `offhand_feeds_lights_and_ignites_the_pit`, `eating_from_the_offhand`, `hold_follows_its_own_hand`, `forged_hand_is_rejected`, `death_drops_the_offhand`, `offhand_food_spoils`, `mining_ignores_the_offhand`.
- [ ] **Step 3:** Failing persistence tests: format 8 and 10 player files load with an empty off-hand; format 11 round-trips; format 12 is refused.
- [ ] **Step 4:** Implement; update constants, README format example and fixtures. All checks pass.

### Task 4: Off-hand in the client

**Files:**
- Modify: `interaction.rs` (`decide`, `right_click`, `hold`, prediction), `inventory.rs`, `ui/inventory_screen/{mod,input,gesture}.rs`, `hud.rs`, `input/mod.rs`, `assets/keymap.json`, `assets/lang/*.json`, `avatar/held.rs`

- `decide` becomes: target-only actions, then `for hand in [Hotbar(selected), Offhand]` over one per-hand function that returns `Option<RightClick>`; skip an empty off-hand. `RightClick::Place` carries the hand.
- The panel must still fit `Settings::MIN_UI_SIZE`.

- [ ] **Step 1:** Failing tests: `right_click_falls_back_to_the_offhand`, a table with every row of spec §5.4 plus shift-use; `offhand_prediction_matches_the_server`; `hold_follows_its_own_hand`; `x_swaps_in_world_and_over_slots`; `x_does_nothing_while_carrying`; `offhand_slot_takes_all_gestures`; `hud_shows_the_offhand_only_when_filled`; `left_hand_shows_the_offhand_item`.
- [ ] **Step 2:** Implement. The left hand swings and eats for off-hand actions. All checks pass.

### Task 5: Held light

**Files:**
- Modify: `render/{terrain.rs,terrain.wesl,lightmap.wesl}`, `avatar/held.rs`

**Interfaces:**
- Produces: `HeldLight(Handle<ShaderBuffer>)` with one `Vec4` (render-space position, level), bound at 103 by every `TerrainMaterial`.

- `shade` receives the adjusted levels. The glass branch is untouched. The buffer is rewritten only when its value changes, including after a floating-origin move.

- [ ] **Step 1:** Failing tests: `held_light_takes_the_brighter_hand`, `held_light_follows_origin_shifts`, `held_light_is_idle_when_unchanged`, `held_light_survives_screens`, `unlit_torch_gives_no_light`.
- [ ] **Step 2:** Implement; prove in the GPU session that a wall at distance d gets the same brightness as with block light `level − d`, that glass filter pixels are identical with and without the torch, and that daylight scenes do not change.
- [ ] **Step 3:** All checks pass.

### Task 6: Acceptance and documents

- [ ] **Step 1:** Screenshots of spec §8 in the isolated virtual KWin session, output under `/tmp/avatar/acceptance/`.
- [ ] **Step 2:** Frame time against `a14ee4c`: real `--release` builds without `RUST_BACKTRACE`, default scheduling, every build equally often in each position of a round, a repeated baseline as the noise floor, median, P95 and P99 (method: `/tmp/avatar/perf-hunt/report.md`), same scene, uncapped, at least 8 rounds, at view distances 5, 7 and 16; first person with an empty hand, first person with items in both hands, third person. Limit +5%.
- [ ] **Step 3:** Documents: README (both languages: keys, views, off-hand, held torch, save and protocol versions); supersession pointers and index rows for the specs whose rules change (M3a hands and format, M3c1 held-torch exclusion and right-click table, container interaction slot list and format/protocol, vegetation format/protocol, U1 or others that state versions); this spec's status; this plan's row as `历史` with numbers and deviations.
- [ ] **Step 4:** `cargo test --workspace --no-fail-fast` and `pre-commit run --all-files` pass. Report every visual problem noticed. Leave everything uncommitted.
