# 3D Item Icons Implementation Plan

> 状态：历史。2026-12-22 评审后的文件位置见下文，空白图标的判定以[现行设计第 6 节](../specs/2026-12-22-item-icons-design.md#6-错误处理)为准。

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking. Implement exactly one task per run, in order. Do NOT run `git commit` or any git write (AGENTS.md rule 2); end every task with its checks and leave the tree uncommitted. Read `AGENTS.md` first; rules 1, 4, 6, 7, 12, 13 and 14 bite most often.

**Goal:** Show block items as 3D models in every inventory slot and as dropped items, without any per-block icon art.

**Architecture:** `voxelith-mesh` gains one entry point that meshes a single block in open air. The client rasterizes those meshes on the CPU once at startup into an icon atlas, and builds dropped-item meshes from the same models. `item_texture` stays the only switch to a flat sprite.

**Tech Stack:** Rust workspace (Bevy 0.20.1, `image`, typed-builder), Python `tools/texgen.py`.

**Spec:** `docs/superpowers/specs/2026-12-22-item-icons-design.md`

## Global Constraints

- Save format stays 10, protocol stays v11.
- View: orthographic, yaw 45°, pitch 30° down, scale 0.625, showing Up, South and East.
- Icon cell 128×128, mip levels 128/64/32/16, linear filtering, displayed at 32 px as today.
- Shade: up 1.0, north/south 0.8, east/west 0.6, taken from the mesh; no world light.
- Glass film alpha: `0.15 + 0.8 * (1 - min(r, g, b))` with sRGB channels in 0–1; frame opaque.
- Neutral tint: mean and seasonal temperature 7.5, rainfall 0.5, default season.
- Flat items (standalone items, `torch`, `torch-out`, `fire-pit`) must look exactly as before.
- All icons in at most 100 ms in release; `voxelith-client` test time grows at most 20%; no new per-frame work.
- No new dependencies, no GPU render pass, no icon camera.

## Review Focus

1. Joining a second world in one process: icons still match after the item table is reordered (Task 1, `icons_follow_reordered_ids`).
2. UI scale 0.75 or 2.0: icons stay smooth with no neighbour's pixels at the edges (Task 1, `icon_cells_keep_clear_margins`; Task 3 screenshots).
3. A stationary glass drop when a torch is placed beside it: both layers must change together (Task 2, `drop_layers_follow_light`).
4. A thin snow layer or a loose stick must be visible, not an empty slot (Task 1, `every_block_item_has_visible_icon`).
5. Picking up or merging a multi-layer drop must leave no orphan mesh in the world (Task 2, `despawned_drop_leaves_no_layers`).

---

### Task 1: Block models and the icon atlas

**Files:**
- Modify: `crates/voxelith-mesh/src/input.rs`, `crates/voxelith-mesh/src/output.rs` (single-block entry point)
- 图标烘焙和图集位于 `crates/voxelith-client/src/render/icons.rs`，物品 ID 查找和格子绘制位于 `crates/voxelith-client/src/ui/icons.rs`。
- `crates/voxelith-client/src/ui/mod.rs` 注册显示系统，`crates/voxelith-client/src/boot.rs` 的 `PreparedAssets` 统一准备和上传资源，`crates/voxelith-client/src/items.rs` 负责掉落物，`crates/voxelith-client/src/atlas.rs` 的 `TileFilter` 提供共用的线性颜色表和缩小算法。

**Interfaces:**
- Produces:
  - `ChunkMeshes::of_block(id: BlockId, blocks: &[Option<MeshBlock>], tints: &ColumnTints) -> ChunkMeshes` in `voxelith-mesh`: the block at cell (0, 0, 0) of a chunk with air on all six sides, no buried plants and open-sky light. Positions are block-local, 0–1. Used by Task 2.
  - `ColumnTints::neutral(colormaps: &[Colormap]) -> ColumnTints` in `voxelith-mesh`, replacing the neutral sample built in `ItemShape::cube`.
  - `IconAtlas::bake(content: &Content, atlas: &PackedAtlas) -> Result<IconAtlas, String>` in the client: one image plus a rectangle per item code.
  - `ItemIcons` keeps its role as `HashMap<ItemId, ImageNode>`; its `draw` is unchanged.

**Decisions:**
- Bake in `load_assets` and `ClientSession`, before `Terrain::install` moves the atlas images: afterwards their pixels exist only on the GPU. Store the uploaded atlas handle and code-keyed rectangles next to `ClientAssets`; resolve them to negotiated IDs when `ItemIcons` loads.
- Flat items keep the nearest-sampled crop of the terrain atlas. Only 3D items enter the new atlas.
- Pack cells in a near-square grid without gutters. The 0.625 scale leaves a transparent margin of about 7 px at 128 and 0.9 px at 16, which is why the chain stops at 16.
- Rasterize only front faces of each quad with nearest sampling of atlas mip 0. Opaque and cutout quads use a depth buffer (cutout at alpha 0.5). Blended quads are drawn after them, depth-tested. Work in linear light: `texel * tint * srgb_to_linear(shade)`, as `lightmap.wesl` does, then encode to sRGB with straight alpha.
- `RenderLayer::Translucent` uses the film formula above; `Fluid` uses its texture alpha.
- A model without any drawn pixel is an error naming the block code.

- [ ] **Step 1:** Failing mesh tests: `block_model_matches_isolated_block` (cube 6 faces, glass 6 + 6, slab bounds 0–0.5 in y, rotation of a `random_rotation` block equal to the one at the origin), `neutral_tints_cover_every_colormap`.
- [ ] **Step 2:** Implement the two mesh functions; `cargo test -p voxelith-mesh` passes.
- [ ] **步骤 3** 在 `render/icons.rs` 中测试烘焙结果，在 `ui/icons.rs` 中测试协商后的物品 ID 和图标对应关系。
  - `every_block_item_has_visible_icon`: all bundled block items without `item_texture` have at least 100 opaque or translucent pixels; the other items have no cell.
  - `cube_icon_projects_three_shaded_faces`: with a white test block, the three face centres have exactly the shades 1.0, 0.8, 0.6 and all four corners are transparent.
  - `log_top_differs_from_side`, `slab_icon_is_shorter_than_cube`, `grass_tints_only_its_top`, `leaves_icon_has_holes`.
  - `glass_icon_is_a_framed_film`: alpha at a face centre equals the formula within 1/255 for clear and black glass, and a frame pixel has alpha 255. Glass still has `item_texture` until Task 2, so build this case from a copied definition without it.
  - `icon_cells_keep_clear_margins`: at every mip level the outermost pixel ring of each cell has alpha 0 at 128, 64 and 32, and at most 16/255 at 16.
  - `icons_follow_reordered_ids`: reverse the negotiated item codes; each item still gets its own cell.
- [ ] **Step 4:** Implement; adapt `tinted_block_icons_use_colormap_default` and the icon half of `fire_items_use_sprite_icons_and_planks_keep_cube_faces` to the new source without weakening them.
- [ ] **Step 5:** Measure: release time of `IconAtlas::bake` for the bundled pack, and `cargo test -p voxelith-client` wall time before and after. Report both. If a limit is missed, optimise the inner loop or bake in parallel on the existing task pool before anything else.
- [ ] **Step 6:** `cargo test --workspace --no-fail-fast` and `pre-commit run --all-files` pass.

### Task 2: Dropped blocks with real shapes, glass without icon art

**Files:**
- Modify: `crates/voxelith-client/src/items.rs`
- Modify: `assets/content/base/blocks/{glass,glass-colors}.json` (remove `item_texture`), `tools/texgen.py` (remove `glass_item`, `ITEM_GENERATORS` and helpers that become unused)
- Delete: the 17 `assets/content/base/textures/item/glass*.png`
- Modify: `crates/voxelith-core/tests/content/main.rs` (`coloured_blocks_are_complete`)

**Interfaces:**
- Consumes: `ChunkMeshes::of_block`, `ColumnTints::neutral`.
- Produces: `ItemShape::{Model(ChunkMeshes), Sprite(UvRect)}`; `ItemShape::Cube` and its face code are gone.

**Decisions:**
- Model positions become `(p - 0.5) * 0.25`. The per-face shade from the mesh is kept; the two light channels are replaced by the drop's packed light level, as today. Keep the frame count so water stays animated.
- One child entity per non-empty layer under the replicated item, bound with `Terrain::bind`. The parent keeps `ItemMesh` and the transform. Cache handles per `(ItemId, light)`.
- Sprites keep their single quad, their full brightness and their camera-facing rotation.

- [ ] **Step 1:** Failing tests: `slab_and_chest_drops_match_their_shape` (bounds), `glass_drop_has_filter_and_frame` (Translucent and Cutout children with the matching materials), `drop_layers_follow_light` (both layer meshes change, child entities stay), `despawned_drop_leaves_no_layers`, `sprite_drops_are_unchanged` (vertices equal the current output for torch and stick).
- [ ] **Step 2:** Implement; `cargo test -p voxelith-client` passes.
- [ ] **步骤 3** 删除玻璃物品贴图和生成代码，更新 `coloured_blocks_are_complete`，确认共 83 张贴图，玻璃的 `model_block` 返回 `Some`。重新生成并确认当时剩余的 219 张 PNG 逐字节一致。
- [ ] **Step 4:** `cargo test --workspace --no-fail-fast` and `pre-commit run --all-files` pass.

### Task 3: Acceptance and documents

- [ ] **Step 1:** Take the screenshots of spec §7 in the isolated virtual KWin session, reusing the tooling under `/tmp/colored-blocks/acceptance/`, with output under `/tmp/item-icons/`. Compare flat icons pixel by pixel with commit `936cd15`.
- [ ] **Step 2:** Repeat the two measurements of Task 1 Step 5 on the final tree.
- [ ] **Step 3:** Documents: README (both languages) where it describes inventory, drops or `item_texture`; supersession pointers and index rows for the M3a spec (block icons from the north face), the M3c1 spec (what `item_texture` omission means) and the coloured-blocks spec (glass icons, texture count); this spec's status; this plan's row as `历史` with numbers and deviations.
- [ ] **Step 4:** `cargo test --workspace --no-fail-fast` and `pre-commit run --all-files` pass. Report every visual problem noticed. Leave everything uncommitted.
