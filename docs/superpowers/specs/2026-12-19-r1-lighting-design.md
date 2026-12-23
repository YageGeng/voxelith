# R1 光照与着色设计

状态：部分现行（2026-12-19）。只计算天空光的限制和 16 项光照贴图已被 [M3c1 光与火设计](2026-12-19-m3c1-fire-light-design.md) 取代。
第 5 节的 70° 是世界视野的默认值。第一人称手部固定为 70°，见[人物模型与副手设计第 3 节](2026-12-22-avatar-offhand-design.md#3-视角)。第 4 节的光照贴图采样增加了[人物模型与副手设计第 6 节](2026-12-22-avatar-offhand-design.md#6-手持光源)的手持光。
第 3.2、3.3、4.1 节中玻璃的遮挡与着色以[多色建材设计第 4 节](2026-12-21-colored-blocks-design.md#4-玻璃渲染)为准。玻璃不参与 AO 和平滑光照遮挡，滤色层不再计算光照，边框仍正常受光。
第 1.2 节“不做 LOD”对植物和树叶例外：远处只画一半卡片，见[植被与树木设计第 6 节](2026-12-23-flora-design.md#6-渲染)。
前置：[M2b 雪与冰](2026-12-19-m2b-snow-ice-design.md)、[M2a 时间与天气](2026-12-19-m2a-time-weather-design.md)、[M1 地形](2026-12-18-m1-terrain-design.md)
后续：R2 天空与水（天空渐变和远景雾、水的颜色/透明度/动画/水下雾、日月星、云）

> 2026-12-19：验收完成后，MC 材质导入、本地贴图覆盖目录和对比工具（`assets/local`）已全部移除。下文涉及它们的内容只是验收时的历史记录；游戏只使用自有贴图。

## 1. 目标

在贴图完全相同的前提下，让 voxelith 的光照和着色接近 Minecraft Java 默认设置下的效果：
- 屋顶下、洞穴里、树冠下会变暗；
- 墙角和地面交界处有环境光遮蔽（AO）；
- 方块各个朝向的明暗与 MC 一致；
- 夜晚偏冷色，但仍分得清亮部和暗部。

对照基准：
- 2026-12-19 的 MC 实拍对比，报告见本地 `assets/local/mcref/REPORT.md`，该目录被 git 忽略。
- 光照贴图的公式和参数取自本机 MC 26.4.1 客户端里的资源：
  - `assets/minecraft/shaders/core/lightmap.fsh`
  - `data/minecraft/dimension_type/overworld.json`
  - `data/minecraft/timeline/day.json`
- 本文只记录数学关系和数值，代码由我们自己实现，不复制 MC 的源码。

### 1.1 量化验收

R1 完成后，重跑 `assets/local/mcref/capture-vx.sh` 和 `measure.py`。

| 指标 | MC | R1 之前 | 目标 |
|---|---|---|---|
| 09 台阶：西面/顶面亮度比（红通道） | 0.598 | 0.842 | 0.55–0.65 |
| 09 台阶：南面/顶面亮度比（红通道） | 0.795 | 0.907 | 0.75–0.85 |
| 04 石顶下后墙灰度 | 26.7 | 122.1 | ≤ 45 |
| 垂直视场角 | 69.9° | 45.1° | 70° ± 1° |
| 10 草/土/沙：相邻块纹理最佳相关系数 | 0.57 / 0.80 / 0.55 | 0.94 / 0.88 / 0.75 | 均 ≤ 0.82，且最佳方向不再全是 0° |
| 07/01 森林中央：夜间/白天灰度比 | 0.28 | 0.08 | 0.20–0.35 |

### 1.2 已确定的决策

| 决策 | 内容 |
|---|---|
| 光照类型 | 只做天空光（0–15）。没有发光方块之前不做方块光，但存储和着色器都为它预留了位置 |
| 计算位置 | 客户端计算，协议不变。光照计算放在不依赖 Bevy 的 crate 里，以后服务端可以直接复用 |
| 亮度在哪里生效 | 每像素查一次光照贴图（自定义片元着色器）。昼夜变化不需要重建网格 |
| 视觉约束 | 用户已经批准对标 MC 的渲染效果（R1、R2）。允许写地形着色器。仍然不做实时阴影、反射和折射、LOD、体积效果 |

### 1.3 不在 R1 范围内

方块光和火把、天空渐变、雾、水的效果、日月星、云（以上属于 R2），以及植物模型（另开内容里程碑）、实时阴影、亮度设置菜单。

## 2. 天空光

### 2.1 数据

方块 JSON 新增可选字段 `light_opacity`，取值 0–15。

默认值：
- 渲染层为 `opaque` 且形状是整格的方块，默认 15；
- 其他方块默认 0，包括镂空、半透明和所有非整格方块。

基础内容中需要显式设置的方块：

| 方块 | `light_opacity` |
|---|---|
| `leaves-oak`、`leaves-birch`、`leaves-pine` | 1 |
| `water-fresh`、`water-salt` | 1 |

超出 0–15 范围时加载报错，并指出出错的文件和键。

**形状遮挡面**：
- 非整格方块的某个面，如果被它的盒子完全覆盖（例如下半砖和 1–7 层雪层的底面），光就不能穿过这个面。
- 每个方块由形状算出一个 6 位的遮挡面掩码 `light_faces`；整格方块不需要这个掩码，它们的遮光值本来就是 15。
- 这与 MC 用遮挡形状控制光照的做法一致：
  - 半砖屋顶下面是暗的；
  - 半砖本身那一格仍然能从上方和侧面被照亮。

注册表启动时生成两张按 `BlockId` 索引的表，组成 `LightTables { opacity: Box<[u8]>, faces: Box<[u8]> }`。

### 2.2 规则

天空光 `L(c)` 定义为满足下列条件的最大不动点，它的值与计算顺序无关：

- **连通**：从格子 `a` 沿方向 `d` 到相邻格子 `b`，要求 `a` 没有遮挡 `d` 面，并且 `b` 没有遮挡 `−d` 面，光才能通过。
- **竖井**：从世界顶部（y = 383）向下逐格检查，直到遇到第一个遮光值大于 0 的格子，或者上下不连通为止，经过的格子都在竖井里。竖井里的格子 `seed = 15`，其余 `seed = 0`。世界顶部以上视为天空。
- **遮光值为 15 的格子**：`L = 0`。
- **其他格子**：`L(c) = max(seed(c), max over 连通的相邻格 n of L(n) − max(1, opacity(c)))`，结果下限为 0。

这与 MC 的天空光一致：
- 直射光穿过空气时不衰减；
- 被树叶或水挡住后，每向下一格减 1；
- 横向和向上扩散时，每格至少减 1。

已经点亮的列之间光照连通。尚未点亮的列和未加载的列都视为不存在：光不会进入这些列，也不会从这些列传出来。

### 2.3 存储

```rust
pub enum ChunkLight { Uniform(u8), Dense(Box<[u8; CELL_COUNT]>) }
```

- 每格存 1 字节，取值 0–15，高 4 位留给以后的方块光。
- 全是 15 的区块（天空）和全是 0 的区块（地下）用 `Uniform` 存储。
- 网格任务会持有光照快照，所以和 `ClientChunks` 一样，光照用 `Arc<ChunkLight>` 保存，写入时按需复制（`Arc::make_mut`）。

### 2.4 引擎接口（新 crate `voxelith-light`，不依赖 Bevy）

```rust
pub trait BlockSource { fn chunk(&self, pos: ChunkPos) -> Option<&ChunkStorage>; }

pub struct SkyLight { /* LightTables, HashMap<ChunkPos, Arc<ChunkLight>>, lit columns */ }

impl SkyLight {
    pub fn new(tables: LightTables) -> Self;
    /// Light a column whose 12 layers are all present, exchanging light with lit neighbours.
    pub fn light_column(&mut self, column: IVec2, blocks: &impl BlockSource) -> LightChanges;
    /// Re-light after block changes that were already written to `blocks`; `previous` is the old ID.
    pub fn edit(&mut self, cells: &[(BlockPos, BlockId)], blocks: &impl BlockSource) -> LightChanges;
    /// Remove a column and the light that flowed out of it into lit neighbours.
    /// Meshes keep the seam they were built with, so no changes are reported.
    pub fn unload_columns(&mut self, columns: &[IVec2], blocks: &impl BlockSource);
    /// Workers light a copied region, then the owner merges it back.
    pub fn region(&self, columns: impl IntoIterator<Item = IVec2>) -> Self;
    pub fn detach(&mut self, column: IVec2) -> Option<Self>;
    pub fn merge(&mut self, region: Self);
    pub fn chunk(&self, pos: ChunkPos) -> Option<&Arc<ChunkLight>>;
    pub fn is_lit(&self, column: IVec2) -> bool;
}

/// Chunks whose mesh samples a changed cell, including diagonal neighbours of changed border cells.
pub struct LightChanges { pub chunks: HashSet<ChunkPos> }
```

- **点亮一列**：
  1. 先为该列计算竖井种子，并在列内做广度优先传播（BFS）。
  2. 再把相邻已点亮列的边界格加入队列，双向传播。
  3. 返回的 `LightChanges` 包含：本列的全部区块；相邻列中光照有变化的区块；8 个相邻列中所有已加载的区块（它们之前生成网格时，用的是这一列的回退采样值，见 §3.3）。
- **编辑**：采用标准的两阶段增量算法。
  1. 移除阶段：从改动过的格子出发，清掉所有可能经由这些格子传来的光。
  2. 重新传播阶段：从移除区域的边界，以及新出现的竖井种子开始传播。

  放置和拆除方块会改变竖井，所以需要沿该格向下修正竖井。
- **卸载**：以被卸载列的边界为移除源，在相邻列中执行移除阶段和重新传播阶段，然后丢弃该列的数据。
- **快照替换**：已点亮的列如果收到同一位置的新 `ChunkData`，先执行 `unload_columns`，再执行 `light_column`。

### 2.5 客户端接入

- `ClientChunks` 收到一列的全部 12 层后，把该列标记为可点亮。
- **后台点亮**（2026-12-20，取代原来“每帧最多 4 列或 4 ms”的主线程预算）：新列每批最多 8 列，在工作线程上点亮，同一时间只有一个任务。任务只持有这些列及其周围一圈的方块和光照快照，完成后由主线程合并。
- **卸载和快照替换**：主线程只把该列的光照摘下，立即视为未点亮；从相邻列撤回光照由下一个后台任务完成，并且先于新列点亮。
- **冲突**：玩家编辑仍在主线程同步处理。如果编辑、卸载或替换的是任务中的列，或者是任务中某列两列范围内的已点亮列，就作废该任务，把它的列放回队首重算。
- T6 留下的统一逐格入口同时处理 `BlockChanged` 和 `BlockBatch`。写入方块后，调用一次 `SkyLight::edit`，同一帧内的改动合并成一次调用。
- `LightChanges.chunks` 交给 `MeshQueue::invalidate`。列卸载时例外（2026-12-20）：相邻列保留原网格，不重建，等该列再次到达并点亮时再更新。
- **网格预算**（2026-12-20）：初始加载完成后，每帧最多提交 64 个网格任务、发布 32 个网格，离玩家近的优先，单纯的季节重新上色排在最后。
- **网格门控**：满足以下两个条件后，才为区块生成网格：
  - 区块所在的列已经点亮；
  - 周围 8 列中，凡是 12 层都已到齐的，也都已点亮。
  
  层没到齐的邻列不阻塞，这样失败或残缺的列不会让网格永远等下去。这样做是为了避免先按回退值画一遍，邻列点亮后又重画一遍。
- **服务端发送顺序**：待发送队列按 (水平距离², |垂直距离|) 排序，近处的列可以尽快收齐 12 层。

## 3. 网格

### 3.1 采样体积

- `MeshInput` 改为持有 3×3×3 个区块的方块数据，以及同样范围的光照，都是 `Option<&…>`。
- 每次生成网格时，先把它们拼成一个 34³ 的带边数组，包含方块 ID 和光照。
- 原来按 6 个面判断邻居边界的代码，改为直接读带边数组。均一区块的外壳快速路径保留。

### 3.2 AO（MC 的 BlockModelLighter 语义）

对一个位于格子边界上的面：
- 设方块在格子 `p`，法线为 `n`，`s0 = p + n`；
- 对四个顶点，分别取面所在平面内朝向该顶点的两个切向 `t1`、`t2`，记 `s1 = s0 + t1`、`s2 = s0 + t2`、`s3 = s0 + t1 + t2`。

计算方法：
- 遮挡格是 `solid` 且形状为整格的方块，包括树叶。水和非整格方块不算。
- `occl(s)`：遮挡格取 0.2，其他取 1.0。
- 如果 `s1` 和 `s2` 都是遮挡格，`s3` 也按遮挡格处理。
- `ao = (occl(s0) + occl(s1) + occl(s2) + occl(s3)) / 4`。

例如：封闭墙角处的顶点，`ao = (1 + 0.2 + 0.2 + 0.2) / 4 = 0.4`。

### 3.3 平滑光照

- 顶点光照等级 `l = (L(s0) + L'(s1) + L'(s2) + L'(s3)) / 4`。
- 其中 `L'(s)` 的取法：如果 `s` 的遮光值是 15，或者 §3.2 规定要把它当作遮挡格，就用 `L(s0)` 代替；否则取 `L(s)`。
- 结果是 0–15 的实数，不取整。
- **回退采样**：如果采样格所在的区块未加载，或者所在列尚未点亮，光照按 15 计，AO 按非遮挡计。等那一列点亮后，相关区块会被重新生成网格（§2.4）。
- **外侧面**（2026-12-20 补充）：四周或下方的区块未加载时，边界上朝向它的面不生成，因为玩家看不到这些面。邻列点亮后重新生成网格，面随之补上；世界顶层朝上的面照常生成。

### 3.4 不在格子边界上的面

非整格方块中，不在格子边界上的面（例如半砖顶面、雪层顶面）：
- 光照取方块自身所在格 `p` 的等级；
- AO 固定为 1.0。

### 3.5 四边形对角线

每个顶点的权重为 `wᵢ = aoᵢ × (lᵢ + 1)`。

- 默认沿对角线 (0, 2) 切分两个三角形。
- 如果 `w₀ + w₂ < w₁ + w₃`，改为沿 (1, 3) 切分。

规则是选择两端权重之和较大的对角线。这样单个暗顶点会被限制在自己的三角形里，不会沿对角线拉出斜向的暗带。顶点顺序和 UV 不变。

### 3.6 顶点数据

| 属性 | 内容 |
|---|---|
| `COLOR` | 群系颜色（线性 RGB），alpha 为 1。不再乘方向阴影 |
| `UV_0` | 图集 UV（不变） |
| `UV_1` | `[l / 15, shade × ao]`：前者为平滑后的天空光等级，后者为显示空间里的方向阴影 × AO |

方向阴影按 MC 的 `CardinalLighting.DEFAULT`：上 1.0、下 0.5、北/南 0.8、东/西 0.6。

`Face::shade` 改成这组数值，并注明它们是显示空间里的系数。

## 4. 地形材质与光照贴图

### 4.1 材质

- 三层地形材质改为 `ExtendedMaterial<StandardMaterial, TerrainLight>`，基础材质仍然是不受光的 `StandardMaterial`。三层的透明模式不变：`Opaque`、`Mask(0.5)`、`Blend`。
- 扩展只替换片元着色器，不改顶点着色器。网格带有 `UV_1` 时，StandardMaterial 会把它作为 `uv_b` 传给片元着色器。

片元着色器的流程：
1. 按 StandardMaterial 的方式得到基础颜色，包括贴图、顶点色和 alpha 裁剪；
2. 计算显示空间亮度 `b = uv_b.y × lightmap(uv_b.x × 15)`，`lightmap` 返回 RGB；
3. `color.rgb *= srgb_to_linear(b)`；
4. 交给 Bevy 的标准后处理函数（R2 的雾会在这里生效）。

**光照表**：
- `TerrainLight` uniform 只有一个字段：`lightmap: [Vec4; 16]`，即等级 0–15 对应的显示空间 RGB。
- CPU 按 §4.2 计算这张表，参数变化时才写入。
- 着色器在相邻两个等级之间线性插值，相当于 MC 对 16×16 光照贴图纹理做的线性过滤。
- 好处：公式只有 Rust 一份，可以直接做单元测试；着色器只负责查表。

### 4.2 光照贴图

对天空光等级 `s = l / 15`，按下面的顺序计算：

1. `curve(s) = s / (4 − 3s)`
2. `c = ambient + sky_color × curve(s) × sky_factor`，再截断到 [0, 1]
3. `m = max(c.r, c.g, c.b)`
4. `ng = c × (1 − (1 − m)⁴) / m`；当 `m = 0` 时 `ng = 0`
5. `lightmap = mix(c, ng, brightness)`

参数取 MC 主世界的值：

| 参数 | 白天 | 夜晚 |
|---|---|---|
| `ambient` | #0a0a0a | #0a0a0a |
| `brightness` | 0.5（MC 默认亮度） | 0.5 |
| `sky_factor` | 1.0 | 0.24 |
| `sky_color` | #ffffff | #7a7aff |

- 白天和夜晚之间按现有的 `SunPosition::daylight()` 插值。
- 降水时 `sky_factor` 再乘 `1 − 0.3125 × precipitation`，即 MC 的 5/16。
- 删除 M2a 的做法：给材质整体乘亮度系数（`MIN_BRIGHTNESS`、`RAIN_DIM` 用于地形的部分）。天空清屏色保持现状，R2 再改。

结果参考：

| 情况 | 显示亮度 |
|---|---|
| 白天露天（l = 15） | 1.0 |
| 洞穴最暗处（l = 0） | ≈ 0.09 |
| 夜间露天 | ≈ (0.28, 0.28, 0.51)，偏蓝 |

## 5. 其他项

- **视场角**：游戏相机使用垂直 70° 的透视投影。
- **随机旋转**：
  - 方块 JSON 新增 `"random_rotation": true`。
  - 带这个标记的方块，按方块坐标的确定性哈希 `k ∈ {0, 1, 2, 3}`，把顶面和底面的 UV 旋转 k × 90°。侧面不变。
  - 适用于 `soil-low-grass`、`soil-medium-grass`、`soil-high-grass`、`soil-medium`、`soil-high`、`sand`。
  - 这与 MC 26.4.1 的方块状态一致：草方块、泥土、沙子带 Y 旋转变体，砂土和沙砾没有。`soil-low` 映射到砂土，所以不旋转。
- **草方块侧面覆盖层**：
  - 方块 JSON 新增 `"overlay": { "faces": ["sides"], "texture": "...", "tint": true }`。
  - 网格在镂空层为这些面额外输出一个四边形，按方块的颜色图着色，向外偏移 1/1024 格，避免深度冲突。光照和 AO 与底面相同。
  - 三种 `soil-*-grass` 都使用覆盖层。
  - 基础内容需要提供一张自有的覆盖贴图（灰度草边）。
- **HUD**：
  - 调试信息（FPS、坐标、区块、时间和天气）默认隐藏，按 F3 切换显示。
  - 底部的方块名在切换快捷栏后显示 2 秒，然后隐藏。

## 6. 测试与验收

### 6.1 测试

光照 crate：
- `open_sky_column_is_full_brightness`
- `overhang_decays_one_per_step`
- `leaves_and_water_attenuate`
- `sealed_cave_is_dark`
- `roof_darkens_below_and_removal_restores`
- `light_crosses_into_lit_neighbour_only`
- `slab_roof_blocks_downward_light`
- `light_independent_of_column_order`
- `incremental_matches_full_recompute`：用固定种子随机生成 3×3 列范围内的点亮、编辑和卸载序列，每一步之后，增量结果与从零全量计算的结果逐格相等。
- `unload_removes_light_that_came_from_column`

网格：
- `enclosed_corner_vertex_ao_is_0_4`
- `corner_excluded_when_both_sides_occlude`
- `cross_chunk_corner_reads_diagonal_neighbour`
- `smooth_light_replaces_opaque_samples_with_face_cell`
- `slab_top_uses_own_cell_light`
- `anisotropic_quad_flips_diagonal`
- `shade_moves_from_color_to_uv1`
- `random_rotation_is_deterministic_per_position`
- `grass_overlay_emits_tinted_cutout_quad`

内容：
- `light_opacity_defaults_and_bounds`
- `random_rotation_and_overlay_parse`

客户端：
- `column_meshed_only_after_lit`
- `edit_remeshes_light_affected_chunks`
- `lightmap_matches_reference_values`：§4.2 的参考结果，误差 ±0.01。
- `hud_hidden_until_f3`

服务端：
- `pending_sorted_horizontal_first`

### 6.2 基准测试

`voxelith-light/benches`：
- 典型地表列的 `light_column`（含 8 个已点亮的相邻列）中位数 ≤ 3 ms；
- 单格编辑中位数 ≤ 0.5 ms。

`voxelith-mesh/benches`：新增同一地表区块的网格生成基准测试，R1 的耗时不超过 R1 前的 2 倍。

另外，在 release 构建下，从进入世界到视距内所有网格生成完毕的时间，不超过 R1 前的 1.5 倍。

### 6.3 截图验收（隔离的虚拟会话）

1. 用 `capture-vx.sh` 重拍 14 个场景，用 `measure.py` 得到 §1.1 的指标，并人工查看每一组对照图。
2. 补拍一张洞穴内部，确认没有被照亮的缝隙或接缝。
3. 补拍一张雪层和半砖附近的近景，确认非整格方块的光照正常。

### 6.4 验收标准

- `cargo fmt --check`、`cargo clippy --workspace --tests --examples --benches -- -Dwarnings`、`cargo test --workspace` 全部通过，没有警告。
- 模块级自由函数只允许 `main`，以及已注明理由的纯数学函数。
- §1.1 的指标全部达标。没有达标的项，要记录原因，并经用户确认。
- README 补充光照、F3 和视场角的说明。
- 未提交 `assets/local` 下的任何文件。
