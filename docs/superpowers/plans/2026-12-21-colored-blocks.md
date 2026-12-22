# Coloured Building Blocks Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking. Implement exactly one task per run. Do NOT run `git commit` or any git write (AGENTS.md rule 2); end every task with its checks and leave the tree uncommitted. Read `AGENTS.md` first; rules 1, 4, 6, 7, 12 and 14 bite most often.

**Goal:** Add 66 creative-only building blocks (terracotta, plaster, cloth and glass in 16 colours, plus plain terracotta and clear glass), with stained glass that blends correctly in any order.

**Architecture:** The block loader expands one JSON file with `variants` into many definitions before the normal parse, so nothing downstream knows about variants. The unused `Translucent` render layer becomes a multiplicative colour filter with its own material, while `Fluid` keeps today's alpha blend. The creative catalog becomes an 8-column grid.

**Tech Stack:** Rust workspace (Bevy 0.20.1, serde_json, serde_path_to_error, typed-builder), WESL shader, Python `tools/texgen.py`.

**Spec:** `docs/superpowers/specs/2026-12-21-colored-blocks-design.md`

## Global Constraints

- Save format stays 10, protocol stays v11; no migrations.
- Colour codes, in this order: `white silver gray black brown red orange yellow lime green cyan sky blue purple magenta pink`. Base colours: spec §2.1.
- Block codes: `terracotta`, `terracotta-<c>`, `plaster-<c>`, `cloth-<c>`, `glass`, `glass-<c>`. All are full solid cubes with items and without recipes; tier 0; no `fuel_hours`.
- Hardness/tool/drops: terracotta and plaster 1.5, pickaxe, self; cloth 0.6, no tool, self; glass 0.3, no tool, `[]`.
- Texture names: `block/terracotta[_<c>]`, `block/plaster_<c>`, `block/cloth_<c>`, `block/glass[_<c>]`, `block/glass_frame[_<c>]`, `item/glass[_<c>]`; 32×32; exactly 100 new PNGs.
- Existing PNGs stay byte-identical. Scenes without glass, water above all, must look unchanged.
- No dyes, clay, recipes, slabs, panes, connected frames, coloured light, item search or tabs.
- Mesh benchmark may grow at most 3%.

## Review Focus

1. Glass at a chunk boundary: two same-colour panes across the seam show no inner wall and no inner frame (Task 2, `glass_frame_follows_hidden_faces`).
2. Distant glass: it must fade into fog, not stay as a dark coloured square against the sky (Task 2 shader rule, Task 5 screenshot 3).
3. Glass frames seen from far away must not flicker or be tinted by their own pane, which a pipeline depth bias would cause (Task 2, `glass_material_filters_after_water`, Task 5 screenshot 3).
4. A variant whose code equals an existing plain block must fail loading as a duplicate, not replace it (Task 1, `variant_code_collision_is_rejected`).
5. Breaking a glass block that holds up a torch or a vine detaches it with its normal drops (Task 4, `glass_supports_torch_and_vine`).

## Order

Task 1, Task 2, Task 3 and Task A touch different files and may run in any order, but only one Rust task runs at a time in the shared checkout. Task 4 needs 1, 2 and A. Task 5 is last.

---

### Task 1: Block `variants`

**Files:**
- Modify: `crates/voxelith-core/src/content/mod.rs` (`ContentLoader::load_blocks` ~:525, `BlockFile::resolve` ~:891, `PackLoader::read_json` ~:593)
- Test: `crates/voxelith-core/tests/content/main.rs`; use the existing temporary-pack helper there

**Interfaces:**
- Produces: the JSON field `"variants": ["white", ...]` with the `{variant}` placeholder, used by Task 4. No new public Rust API.

**Decisions:**
- Read the file as `serde_json::Value` only to look for a top-level `variants` key. Without it, call the existing typed `read_json::<Block>` on the file, so line and column diagnostics and duplicate-key rejection stay as they are.
- With it: remove the key, validate, then for each variant substitute `{variant}` in every string value recursively (not in object keys) and deserialize with `serde_path_to_error`.
- `BlockFile.file` and `PendingBlock.file` are used only in diagnostics. For a variant pass `<path>#<variant>` as that path, so every later error names the variant without new error fields.
- Validation errors use `ContentError::Invalid` on the real file path, with these JSON paths: empty list → `variants`; duplicate or a name outside `[a-z0-9-]+` → `variants[<index>]`; `code` without `{variant}` → `code`.

- [ ] **Step 1:** Write failing tests:
  - `variants_expand_every_string`: one file with variants `red`, `sky` and `{variant}` in `code`, `textures.all`, `drops[0].item` and `tags[0]` → two blocks and two items; each drop resolves to its own item, each texture path ends in its own name.
  - `variant_errors_name_their_field`: table test for empty list, duplicate, `"Red"`, `""`, and `code` without the placeholder; assert the reported path for each.
  - `variant_error_names_the_variant`: only the `sky` texture is missing → the error text contains `#sky`.
  - `variant_code_collision_is_rejected`: `wool-{variant}` with `red`, plus a plain `wool-red` file → the existing item-registration error: `ContentError::Invalid` at `code`, with `test:wool-red` in the reason.
- [ ] **Step 2:** Run `cargo test -p voxelith-core --test content variant`. Expected: FAIL (unknown field `variants`).
- [ ] **Step 3:** Implement as decided above. Put the expansion on the type that owns the file (`BlockFile` or `PackLoader`), not in a free function.
- [ ] **Step 4:** Run `cargo test -p voxelith-core`. Expected: PASS, with no existing diagnostic test changed.

### Task 2: Glass as a colour filter

**Files:**
- Modify: `crates/voxelith-client/src/render/terrain.rs` (materials, `bind`, `specialize`), `crates/voxelith-client/src/render/terrain.wesl`, stale comments in `render/mod.rs`, `atlas.rs` and `core/src/content/mod.rs`
- Test: inline tests in `render/terrain.rs` and `render/queue.rs`; `crates/voxelith-mesh/src/mesher.rs` tests

**Interfaces:**
- Consumes: `RenderLayer::{Translucent, Fluid}`; `RenderLayer::blended()` keeps meaning "uses the translucent atlas".
- Produces: `Terrain.materials: [Handle<TerrainMaterial>; 4]`, indexed directly by `RenderLayer as usize`. No new layer, no mesher production change expected.

**Decisions:**

| Layer | Alpha mode | Culling | `depth_bias` | filter flag |
|---|---|---|---|---|
| Opaque / Cutout | unchanged | back | 0 | 0 |
| Translucent | `AlphaMode::Multiply` | back, single-sided | `1000.0` | 1 |
| Fluid | `Blend`, unchanged | none, double-sided | 0 | 0 |

- `depth_bias` is wanted only for its effect on transparent sort order. Reset `descriptor.depth_stencil.bias.constant` to 0 in `TerrainLight::specialize`, which runs after the base material; otherwise distant panes win the depth test against their own frame, which sits only 1/1024 block in front.
- Carry the filter flag in the free `animation.z` component. In the fragment shader, a filter fragment skips `shade`, fades with the existing fog factor toward white, and returns alpha 1: `rgb = mix(texel.rgb, vec3(1.0), fog)`. All other fragments run exactly the current code.
- `bind` no longer maps blended layers onto one material.

- [ ] **Step 1:** Write failing tests:
  - `glass_material_filters_after_water` (replaces `translucent_material_is_double_sided`): asserts the whole table above for Translucent and Fluid, that both use the same atlas texture, and that glass and water have different material handles.
  - Update `layer_entities_follow_edits_and_unload`: Translucent is now `Multiply`; water no longer shares the glass handle but shares its texture; Fluid stays `Blend`, double-sided, `cull_mode: None`.
  - `glass_frame_follows_hidden_faces` in the mesher: give the fixture glass an all-face overlay. A single block → 6 Translucent and 6 Cutout faces; two same-ID blocks → 10 and 10, both inside a chunk and across a chunk seam; two different glass IDs → 12 and 12; stone beside glass still emits all 6 opaque faces.
- [ ] **Step 2:** Run `cargo test -p voxelith-client render` and `cargo test -p voxelith-mesh glass`. Expected: the material tests FAIL. The mesher test may already pass; it pins existing behaviour.
- [ ] **Step 3:** Implement the table, the bias reset and the shader branch.
- [ ] **Step 4:** Run `cargo test -p voxelith-client -p voxelith-mesh`. Expected: PASS.
- [ ] **Step 5:** Start the client once in the isolated KWin session (Task 5 describes it) and confirm that the shader compiles, no pipeline error is logged, and water looks unchanged.

### Task 3: Creative catalog grid

**Files:**
- Modify: `crates/voxelith-client/src/ui/inventory_screen/mod.rs` (`Catalog` ~:99, its spawn ~:430, `grid` ~:266)
- Test: inline tests in the same file

**Interfaces:**
- Produces: `Catalog::COLUMNS: u8 = 8`. `Slot::Creative(ItemId)` and its input handling stay as they are.

**Decisions:**
- Width is `COLUMNS * (Slot::SIZE + Slot::GAP) - Slot::GAP`, with wrapped rows and `Slot::GAP` both ways. Share the row-width and wrap style with `grid` instead of repeating it.
- Keep the 392 px height, the `scroll_y` overflow, one row per wheel notch, and registry order. Rows must not shrink to fit the height.

- [ ] **Step 1:** Write failing test `catalog_wraps_into_eight_columns`: in creative mode, after layout with the bundled content, items 0–7 share one row, item 8 starts the next row directly under item 0, and slot pitch is 44 px both ways.
- [ ] **Step 2:** Write test `catalog_scrolls_to_its_last_item`: scroll to the end, then click the centre of the last slot → `InventoryAction::CreativePick(last)`. Reuse the harness of `wheel_belongs_to_the_place_under_it`. If the headless harness cannot run UI layout, compute it with the same approach the harness uses today and say so in the report.
- [ ] **Step 3:** Run `cargo test -p voxelith-client catalog`. Expected: FAIL on the first test.
- [ ] **Step 4:** Implement; run `cargo test -p voxelith-client`. Expected: PASS, including the existing wheel and click tests.

### Task A (art, Gemini): 100 textures

**Files:**
- Modify: `tools/texgen.py`
- Create: the 100 PNGs named in Global Constraints, under `assets/content/base/textures/{block,item}/`

**Decisions:**
- One `DYES` table in `texgen.py` holds the 16 names and spec §2.1 base colours. One generator per series, registered by looping over the table, not 64 hand-written entries. Item icons follow the existing `item` output path.
- Plain `terracotta` is an unglazed warm orange-brown, clearly different from `terracotta_orange` and `terracotta_brown`.
- Pane tiles are flat, fully opaque filters. Clear glass is exactly `(255, 255, 255)`. Every coloured filter has a linear luminance of at least 0.2, so lift dark base colours and keep the hue.
- Frame tiles have alpha 0 or 255 only: the outer 1-pixel ring plus at most 12 highlight pixels. Icons are fully opaque.
- Textures must tile without a visible seam. Terracotta: matte fine grain. Plaster: nearly flat, faint trowel marks. Cloth: visible over-under weave.
- Original artwork only; do not sample or imitate textures from another game.

- [ ] Hash all existing PNGs, generate, and verify that the old ones are byte-identical and exactly 100 are new.
- [ ] Check numerically: within each series, the mean colours of every pair differ by at least CIE76 ΔE 8 (panes included); filter luminance and frame alpha follow the rules above.
- [ ] Deliver a contact sheet at `/tmp/colored-blocks/contact.png`: one row per series, each tile shown 2×2 at 4× scale.

### Task 4: Content and system behaviour

**Files:**
- Create: `assets/content/base/blocks/{terracotta,terracotta-colors,plaster-colors,cloth-colors,glass,glass-colors}.json`
- Modify: `assets/content/base/lang/{zh_cn,en_us}.json` (66 names each)
- Test: `crates/voxelith-core/tests/content/main.rs`, `crates/voxelith-server/tests/server/support.rs`, inline tests in `crates/voxelith-worldgen/src/environment/mod.rs` and `crates/voxelith-light`

**Interfaces:**
- Consumes: `variants` (Task 1), the texture names (Task A), the filter layer (Task 2).

**Decisions:**
- Glass: `"render": "translucent"`, `"overlay": {"faces": ["sides", "up", "down"], "texture": "block/glass_frame_{variant}", "tint": false}`, `"item_texture": "item/glass_{variant}"`, `light_opacity` omitted.
- Chinese colour names, in palette order: 白色 浅灰色 灰色 黑色 棕色 红色 橙色 黄色 黄绿色 绿色 青色 浅蓝色 蓝色 紫色 品红色 粉色; series 陶瓦, 灰泥, 织物, 玻璃. Plain blocks: 陶瓦, 玻璃. English: White, Light Gray, Gray, Black, Brown, Red, Orange, Yellow, Lime, Green, Cyan, Light Blue, Blue, Purple, Magenta, Pink; Terracotta, Plaster, Cloth, Glass (`Red Glass`).

- Glass must not darken its surroundings: exclude `RenderLayer::Translucent` from `MeshBlock.occluder` in `crates/voxelith-mesh/src/block.rs`. Found in the Task 2 screenshots; every other block keeps its occlusion.

- [ ] **Step 1:** Write failing tests:
  - `glass_casts_no_ambient_occlusion` (mesher): the top face of a stone floor beside a glass wall has the same light vertices as an open floor; the same wall in stone still darkens it.
  - `coloured_blocks_are_complete`: loops over the 16 codes and 4 series plus the two plain blocks; asserts 66 blocks with items, the hardness/tool/drop table, distinct texture paths, and a unique name in both languages.
  - `glass_supports_torch_and_vine`: a torch on top of glass and a vine under it stay attached; breaking the glass removes both, and the torch drops once.
  - `glass_roof_collects_snow`: in the environment model, glass above grass holds the snow and the grass below gets none (changed during execution: glass now counts as a full snow surface). Separately, sky light directly under one glass layer equals sky light in the open.
  - `glass_roof_stops_rain`: the client rain heightmap treats glass as a roof. Put it beside the existing `RainHeightmap` tests.
- [ ] **Step 2:** Run the five tests. Expected: FAIL.
- [ ] **Step 3:** Add the six JSON files and the names. If a behaviour test fails because of existing rules rather than missing content, stop and report; do not change those rules.
- [ ] **Step 4:** Run `cargo test --workspace --no-fail-fast`. Expected: PASS.

### Task 5: Acceptance and documents

**Files:**
- Modify: `README.md`, `README.en.md`, `docs/superpowers/README.md`, the spec's status line
- Modify: the M1, R1, R2 and container-interaction specs only where they describe behaviour this work changes (translucent blend mode, water and glass sharing one material, single-column catalog): add the pointer and update the index row, per the Documentation rules in AGENTS.md

- [ ] **Step 1:** Mesh benchmark: build `cargo bench -p voxelith-mesh --bench mesh` for the current tree and for a clean export of `453a4eb` outside the repo. Alternate at least 5 rounds on one fixed CPU and report medians. Limit: +3%.
- [ ] **Step 2:** Screenshots in the isolated KWin session, following `/tmp/biomes-shots/scripts/{kwin.sh,capture.py}` with new output and data directories under `/tmp/colored-blocks/`. Build the scenes through a temporary tool outside the repo that writes a save with the server crate; do not add test-only code to production. Take:
  1. four colour walls, daylight;
  2. red, blue and yellow glass one behind another, from both sides;
  3. water, sky and foggy distant terrain through glass, plus distant glass in fog;
  4. a glass house with a torch at night, from inside and outside;
  5. the creative catalog at 1280×720 and 1920×1080, UI scale 1.0;
  6. one lake view without glass, identical pose, at `453a4eb` and now.
- [ ] **Step 3:** Check the images: the overlap colour in shot 2 matches from both sides (sample pixels, allow 3/255 per channel); the panel in shot 5 is fully visible; shot 6 shows no material difference in the water.
- [ ] **Step 4:** Update the documents. Record final column count, benchmark numbers and any deviation in the index row for this plan, and set this plan to `历史`.
- [ ] **Step 5:** Run `cargo test --workspace --no-fail-fast` and `pre-commit run --all-files`. Expected: PASS. Leave everything uncommitted.
