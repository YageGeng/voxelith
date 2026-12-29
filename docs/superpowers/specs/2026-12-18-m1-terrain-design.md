# M1 无限地形设计

第 11 节的游泳规则由[人模动作设计第 6.2 节](2026-12-29-figure-motion-design.md#62-水里两态)取代。

状态：部分现行（2026-12-18）。world.json 格式、`Welcome.spawn`、`Latitude` 所在位置已被 [M2a 设计](2026-12-19-m2a-time-weather-design.md) 取代。视觉约束、无光照材质和顶点颜色明暗已被 [R1 光照设计](2026-12-19-r1-lighting-design.md) 取代。水下全屏色调已被 [R2 设计](2026-12-19-r2-sky-water-design.md) 的水下雾取代。地貌密度的八度数量已在 2026-12-19 的全局 review 中改为 8 个：去掉了波长 4 格的那一阶，它与 4 格采样网格发生混叠。噪声通道也重新连续编号，生成结果因此改变。现以代码和 `landforms.json` 为准。地表层与湿地水洼、`trees.json` 的树形和扎根条件、跨柱搜索范围及地图上的树根标记以[群系设计](2026-12-21-biomes-design.md)为准。
第 7.1 节的湖底已由[湖泊与含水方块设计第 4.1 节](2026-12-23-lakes-design.md#41-湖底)取代：厚 2 格，砾石中有成片的沙子和淤泥，浅水处还有黏土。普通地表层铺完之后，低处的草地会成片换成黏土地，见[黏土和陶器设计第 4.4 节](2026-12-24-pottery-design.md#44-黏土的分布)。
第 4 节的海洋度、第 5.3 节的 `ocean_shift`、第 7.1 节的沙滩和海底，以及第 7.2 节海水与淡水的分界，已由[海洋设计第 2 节](2026-12-23-sea-design.md#2-海底)取代：陆地按离岸度沿一条曲线下沉，海水从沙滩开始。
第 11.1 节中相机与眼睛重合的规则只适用于第一人称，第三人称的跟随与避障见[人物模型与副手设计第 3 节](2026-12-22-avatar-offhand-design.md#3-视角)。第 12 节的存档格式和协议版本以[存档说明](../../../README.md#存档)为准。
第 10.1、11.1 节的渲染层与混合方式以[多色建材设计第 4 节](2026-12-21-colored-blocks-design.md#4-玻璃渲染)为准。非流体的 `translucent` 改为单面相乘着色，水仍在 `Fluid` 层双面半透明绘制。
第 9 节的出生点还要在 150 格以内有一处合格的营地：32 格以内有淡水、黏土、芦苇、食物和树中的至少四样，见[营地设计第 10 节](2026-12-25-camp-design.md#10-营地选址g2)。
第 9 节的出生点另由[时代 I 验收版设计第 6 节](2026-12-25-era-one-design.md#6-开局季节)取代：只选北半球的温带，食物改为开局那个月够第一天吃的野生食物。
前置：[M0 地基设计](2026-12-18-m0-foundation-design.md)
调研背景：[参考项目调研](../../research/2026-12-18-reference-survey.md)

## 1. 目标

把 M0 的平地换成一个复古物语（下称 VS）风格的程序化世界。世界有温度和降雨的分布，有地貌、岩层、土壤、海洋湖泊和树木，并且按需生成、可以存档。

M1 完成后，玩家进入一个新世界，出生在温带的陆地上。四处走动能看到平原、丘陵、山地和海岸；在陆地上挖下去，能看到土壤、岩层和花岗岩基底；往南北方向走得足够远，地表会从温带土壤和阔叶林，逐渐变成寒带的雪、冰和针叶林，或者热带的沙地。玩家可以在水里游泳。

### 已确定的决策（来自讨论）

| 决策 | 内容 |
|---|---|
| 世界边界 | 参考 Minecraft：水平方向 ±29,999,984 格，写在 `world.json` 里，可以配置。边界是不可穿越的墙 |
| 生成方式 | 按需、按区域局部生成，每个区域只依赖种子和自身坐标，不做全图预计算 |
| 气候 | 和 VS 一致：Z 轴对应纬度，温度沿 Z 按三角波在赤道和极地之间往复（`polar_equator_distance` 默认 50,000 格）；出生点在温带；有南北半球 |
| 地形 | 3D 密度场，用 VS 的地貌模型，可以生成悬崖和内凹 |
| 生物群系 | 不划分离散群系。每列存连续的气候值，土壤、植被、树种按数据规则里的气候区间选择 |
| 水 | 静态的海洋和湖泊，水不流动；不做河流 |
| 数据驱动 | 地貌、岩层、地表层、树种都在内容包的 JSON 里定义，算法写在 Rust 里 |
| 生成位置 | 地形生成只在服务端运行，客户端只接收区块（M0 规则不变） |
| 边界处的一致性 | 采用"无状态列生成"：每列只写自己的方块；跨列的树，由每列按固定规则各自重新算出，不记录生成阶段 |

### 不在 M1 范围内

矿石、洞穴、草花等十字形植物、河流、池塘、积雪层（不满一格的雪）、VS 式的递归分枝树、地质省差异（数据结构预留，只配置一种）、地貌突变（mutation）、季节与天气（M2）、气候值同步到客户端（M2）。

**视觉约束继续有效**：不做阴影、环境光遮蔽、光照、雾、反射、自定义着色器。水只是半透明贴图，树叶只是镂空贴图。

## 2. 世界常量与坐标

| 常量 | 值 | 说明 |
|---|---|---|
| 世界高度 | Y ∈ [0, 384)，12 层区块 | 与 M0 相同 |
| 海平面 `SEA_LEVEL` | 160 | y < 160 的非实心格在地形阶段填水。VS 的比例是 0.4313 × 高度（约 166），取 160 是为了和区块边界对齐 |
| 世界边界 `border` | 29,999,984 | 由 core 的 `WorldBorder` 统一判断：玩家身体所在的连续区间是 [−b, b]；方块格 x 在 −b ≤ x < b 时才算在界内，z 同理。界外不生成、不下发，也不可进入 |
| 纬度半周期 `polar_equator_distance` | 50,000 | 从极地到赤道的距离（VS 默认值） |
| 海拔递减率 | 每高出海平面 1 格降温 0.15 °C | 与 VS 一致（每 10 格降约 1.5 °C） |

**f64 坐标**：离原点 3,000 万格时，f32 的分辨率约为 2 格，所以：
- **core**：`Aabb { min: DVec3, max: DVec3 }`，`Ray { origin: DVec3, dir: DVec3, max_dist: f64 }`，碰撞计算全部用 f64。
- **protocol**：`PlayerPose.position`、`PlayerMove.position`、`Welcome.spawn`、`Correction.position` 都改成 `DVec3`。yaw 和 pitch 仍用 f32。
- **方块和区块坐标**：仍用 i32，±3,000 万在 i32 范围内。
- **噪声**：用 f64 坐标求值。采用 `noise` crate（0.9），它是 Rust 生态里用户最多的噪声库，坐标原生就是 f64。只用它的单层 `OpenSimplex`（2D 和 3D），八度叠加和死区由我们自己实现，因为每一层的阈值不同。每个用途的子种子由 `(seed, 通道编号)` 哈希出 u32。如果 §13.3 的性能基准超出预算，再换成更快的 `fastnoise-lite`（需开启其 `f64` 特性）。
- **客户端渲染**：使用浮动原点，见 §11。

## 3. 架构

新增纯 Rust crate **`voxelith-worldgen`**（不依赖 Bevy），依赖 `voxelith-core`。只有服务端依赖它，客户端不依赖。M0 的 `FlatGenerator` 删除。

```
种子 ──► RegionMaps（512×512 一个区域：气候、地貌、海洋、森林）  LRU 缓存
             │
             ▼
         ColumnTerrain（一列 32×32：地表高度图、每格气候、岩层表）   LRU 缓存
             │                      ▲ 树需要邻列的地表高度
             ▼                      │
         generate_column ──► 12 个 ChunkStorage
```

### 对外接口

```rust
/// 从内容包的 worldgen/*.json 加载，并把方块 code 解析成 BlockId。
pub struct WorldGenConfig { .. }
impl WorldGenConfig {
    pub fn load(content_root: &Path, registry: &BlockRegistry) -> Result<Self, WorldGenError>;
}

pub struct Generator { .. }   // Send + Sync，内部缓存采用"同一个键只构建一次"的并发策略
impl Generator {
    pub fn new(seed: i64, border: i32, config: WorldGenConfig) -> Self;
    /// 一个区块列（区块坐标 x, z）的 12 个区块，下标就是区块层 y。
    pub fn generate_column(&self, column: IVec2) -> [ChunkStorage; 12];
    /// 某个方块列在地形阶段（种树之前）的地表高度，即最高实心格的 y；全空时返回 0。
    pub fn surface_height(&self, x: i32, z: i32) -> i32;
    /// 海平面高度的气候值，供 M2、M3 使用。
    pub fn climate_at(&self, x: i32, z: i32) -> ClimateSample;
    /// 确定性的出生点，见 §9。
    pub fn spawn_point(&self) -> DVec3;
}

pub struct ClimateSample {
    pub temperature: f32,   // °C，海平面年均温
    pub rainfall: f32,      // 0..1
    pub fertility: f32,     // 0..1
    pub forest: f32,        // 0..1
    pub latitude: Latitude,
}
pub struct Latitude { pub t: f32 /* 0 = 极地, 1 = 赤道 */, pub northern: bool }
```

### 缓存

- `RegionMaps` 最多缓存 64 个，`ColumnTerrain` 最多缓存 2048 个，淘汰策略都是 LRU。
- 缓存实现参考 voxel-horizon：`Mutex<HashMap<K, Arc<OnceLock<V>>>>`，多个线程同时未命中同一个键时只构建一次。voxel-horizon 用的是按插入先后的 FIFO 淘汰，这里改成 LRU。
- 区域地图不写进存档，每次都由种子重新算出。

### 确定性

所有随机量都是 `(seed, 整数坐标, 通道编号)` 的纯函数。用哈希函数生成随机数，不使用有状态的随机数生成器。同一个种子，无论用哪个线程、按什么顺序生成，结果都必须完全相同。

## 4. 区域地图（RegionMaps）

区域边长 512 格。每张地图比区域多算一圈边距，相邻区域的边界取值因此一致。

| 地图 | 精度 | 生成方式 |
|---|---|---|
| 气候 | 每 32 格一个格点 | 温度 = 纬度基准 + 区域扰动；降雨 = 平滑噪声（0..1）。逐列取值用双线性插值 |
| 地貌 | 每 16 格一个像素 | 见 §5.2 |
| 海洋 | 每 32 格一个像素 | 6 层连续 OpenSimplex 噪声（波长从 4096 格到 128 格），先做 ±512 格的坐标扰动；按噪声分布的分位数取阈值，使陆地占比等于 `land_cover`（默认 0.6）；阈值附近用 smoothstep 过渡，得到 0..1 的海洋度。最初的"1024 格方格 + 模糊"方案会产生方块形的岛和直线海岸，已经弃用 |
| 森林 | 每 32 格一个像素 | 平滑噪声，再乘以降雨和温度修正 |

### 气候公式（海平面年均温）

```
phase    = (z + 0.6·P).rem_euclid(2P)                 P = polar_equator_distance
t        = 1 − |phase − P| / P                        0 = 极地, 1 = 赤道；z = 0 时 t = 0.6（温带）
northern = phase < P                                  北方是 −Z 方向
T_base   = −20 + 50·t                                 极地 −20 °C，温带约 10 °C，赤道 30 °C
T        = T_base + jitter                            jitter ∈ [−8, +3.5] °C，按气候格点平滑取值（VS 的 −35..+15 单位换算成摄氏度）
T(y)     = T − 0.15·max(0, y − SEA_LEVEL)             用于地表层和树种的判定
rainfall = 平滑噪声 0..1
fertility = clamp(rainfall · smoothstep(−5, 15, T(y)) · (1 − 0.5·clamp((y − SEA_LEVEL)/150, 0, 1)), 0, 1)
forest   = clamp(森林噪声 · smoothstep(0.2, 0.6, rainfall) · smoothstep(−15, 5, T(y)), 0, 1)
```

逐列读取气候时，XZ 坐标先加 ±4 格的抖动，让过渡带呈锯齿状交错（VS 的做法）。

## 5. 地形密度

### 5.1 地貌数据

`worldgen/landforms.json`：

```json
{
  "landforms": [
    {
      "code": "rolling_hills",
      "weight": 10,
      "climate": { "min_temp": -50, "max_temp": 50, "min_rain": 0, "max_rain": 1 },
      "octaves":    [0.45, 0.50, 0.45, 0.35, 0.25, 0.15, 0.08, 0.04, 0.02],
      "thresholds": [0, 0, 0, 0, 0, 0, 0, 0, 0],
      "y_keys": [[0.0, 1.0], [0.40, 1.0], [0.47, 0.5], [0.55, 0.0], [1.0, 0.0]]
    }
  ]
}
```

- `octaves` 和 `thresholds` 都固定为 9 个，分别是各层噪声的振幅和"死区"阈值。
- `y_keys` 是一组 `[相对高度 0..1, 关键值 1=实心 … 0=空气]`。相对高度必须严格递增，首个点为 0.0，末个点为 1.0。
- `climate` 是可选项，限定这种地貌可以出现的温度和降雨范围。
- 加载时会检查：数组长度、关键点是否递增、数值范围、未知字段。任何一项不对都报错，并指出出错的文件和键。

**M1 初始地貌（7 种）**：

| 地貌 | 特征 |
|---|---|
| `flatlands` | 平原：最常见的内陆地貌（权重 36），地表约在海平面以上 6 格，起伏很小。关键点 `[[0,1],[0.424,1],[0.433,0.5],[0.444,0],[1,0]]`，高频层的死区较大 |
| `rolling_hills` | 缓丘 |
| `hills` | 丘陵 |
| `plateau` | 台地，边缘是陡崖 |
| `mountains` | 带阶梯状台坎的山地 |
| `tall_mountains` | 高山 |
| `lakeland` | 地表低于海平面，形成湖泊 |

具体数值由实现方参照 VS 的曲线形状调出，验收看的是 §13 的俯视图。

### 5.2 地貌选择与混合

1. 地貌图以 16 格为一个像素。地貌按抖动 Voronoi 分区：每 256 格的格子里有一个由哈希抖动出来的中心点，每个位置归属到 3×3 邻域内最近的中心；每个分区从气候条件满足的地貌里按权重随机选一种。查最近中心之前，坐标先经过多层噪声扰动（±128 格），让分区边界不是直线。
2. 对地貌编号做半径 3 像素的方框模糊，每个像素得到一组 `{地貌, 权重}`；逐列再做双线性插值。
3. 每一列按权重加权求和，得到混合后的 `octaves`、`thresholds` 和关键值曲线 `K(y)`。

### 5.3 密度判定

```
v_i      = simplex3(x·f_i, y·f_i·0.25, z·f_i)        f_i = 2^i / 1024，即第 0 层波长 1024 格，第 8 层 4 格；纵向频率是横向的 0.25 倍
v_i'     = sign(v_i) · max(0, |v_i| − thresholds_i)   死区：振幅很小的起伏被压平
n        = clamp(0.5 + 0.5 · Σ(octaves_i · v_i') / Σ(octaves_i), 0, 1)
y_eff    = y + ocean_shift                            ocean_shift = 海洋度 × 64，让海区的地形整体下沉
solid    ⇔ n > 1 − K(y_eff / 384)
```

**粗网格插值**：
- `n` 只在水平每 4 格、垂直每 8 格的网格点上求值，网格点之间用三线性插值。
- `K(y)` 和 `ocean_shift` 逐格计算。
- 写一条 `ponytail:` 注释：插值痕迹明显时，改为逐格求值，并加入 VS 的上下界提前退出。

**计算顺序**：生成一列时，先算出整列的实心和空气分布，再求地表高度图（每个方块列最高的实心格）。

## 6. 岩层

`worldgen/rockstrata.json`：

```json
{
  "base_rock": "base:granite",
  "groups": { "sedimentary": 48, "metamorphic": 32, "igneous": 64 },
  "strata": [
    { "block": "base:sandstone", "group": "sedimentary", "direction": "top_down",  "amplitude": 14, "wavelength": 320, "offset": -2 },
    { "block": "base:limestone", "group": "sedimentary", "direction": "top_down",  "amplitude": 20, "wavelength": 480, "offset": -4 },
    { "block": "base:slate",     "group": "metamorphic", "direction": "top_down",  "amplitude": 18, "wavelength": 400, "offset": -3 },
    { "block": "base:basalt",    "group": "igneous",     "direction": "bottom_up", "amplitude": 30, "wavelength": 560, "offset": -6 },
    { "block": "base:andesite",  "group": "igneous",     "direction": "bottom_up", "amplitude": 26, "wavelength": 360, "offset": -5 }
  ]
}
```

- **基底**：地形阶段先把所有实心格填成 `base_rock`。
- **逐列处理**：按文件顺序遍历各个岩层。
  - 厚度 = `max(0, amplitude × noise01(x, z; wavelength) + offset)`，再截断到所在岩组剩余的最大厚度（`groups` 的值是每组的厚度上限）。
  - 沉积岩在海平面以上会变薄：减去 `0.5 × (地表 − SEA_LEVEL)`。
  - 厚度小于 2 的直接跳过。
- **方向**：
  - `top_down`：从地表往下铺，并接在同方向的上一层下面。
  - `bottom_up`：从 y = 1 往上铺，并接在同方向的上一层上面。
- **只替换基底**：岩层只替换基底岩石，没被覆盖的部分保持花岗岩。
- **地质省**：数据结构预留，M1 只有一种，就是上面 `groups` 定义的这一种。

## 7. 地表层与水

### 7.1 地表层

`worldgen/blocklayers.json` 定义一组按顺序判定的层，每层有：
- 气候门槛：`min_temp`/`max_temp`、`min_rain`/`max_rain`、`min_fertility`/`max_fertility`、`min_y`/`max_y`，都是可选项。
- 方块：`block` 指定单一方块，或者 `by_fertility` 按肥力从高到低选第一个满足的。
- `thickness`：这一层的厚度。

**逐列处理**：
1. 用 §4 的气候值判定，用的是地表所在高度的 `T(y)`。
2. 土壤总深度 = `clamp(4 − (surface − SEA_LEVEL) / 40, 1, 4)`，即地势越高土越薄。
3. 按文件顺序检查每一层，门槛全部满足的层，从地表往下铺 `thickness` 格（覆盖岩石），直到铺满土壤总深度。
4. 地表所在格如果是土壤，就换成对应的带草版本。

**M1 初始规则**（按判定顺序，前面的层优先）：

| 层 | 条件 | 方块 |
|---|---|---|
| 冰川 | T ≤ −18 | 冰 3 格 |
| 雪原 | T ≤ −10 | 雪块 1 格，下面接低肥力土 |
| 沙漠 | T ≥ 20 且 rain ≤ 0.25 | 沙 4 格 |
| 表土 | 其余情况 | 按肥力分高（≥ 0.6）、中（≥ 0.3）、低三档，地表那一格带草 |
| 底土 | 表土之下 | 同一肥力档、不带草的土，铺到总深度为止 |

**特殊地表**：
- **沙滩**：地表在海平面附近（`SEA_LEVEL − 2 ≤ surface ≤ SEA_LEVEL + 1`）且该处是海洋（海洋度 > 0.3）时，表层改成沙。
- **水底**：被水覆盖的列不铺土壤，只把地表换成 1 格底床：湖底铺砾石，海底铺沙。

### 7.2 水

- y < SEA_LEVEL 的所有非实心格都填水，海洋度大于 0.5 的地方填海水，其余填淡水。
- 淡水在 `T(SEA_LEVEL) ≤ −15` 时，最上面一格换成冰。
- 水是静态的，没有流动模拟。

## 8. 树

`worldgen/trees.json`：

```json
{
  "spacing": 7,
  "species": [
    { "code": "oak",   "log": "base:log-oak",   "leaves": "base:leaves-oak",   "weight": 1,
      "min_temp": 2,  "max_temp": 24, "min_rain": 0.35, "min_forest": 0.15,
      "trunk": [5, 7], "crown_radius": [2, 3], "crown": "round" },
    { "code": "birch", "log": "base:log-birch", "leaves": "base:leaves-birch", "weight": 1,
      "min_temp": -4, "max_temp": 16, "min_rain": 0.30, "min_forest": 0.15,
      "trunk": [6, 8], "crown_radius": [2, 2], "crown": "round" },
    { "code": "pine",  "log": "base:log-pine",  "leaves": "base:leaves-pine",  "weight": 1,
      "min_temp": -16, "max_temp": 8, "min_rain": 0.20, "min_forest": 0.10,
      "trunk": [7, 11], "crown_radius": [2, 3], "crown": "cone" }
  ]
}
```

- **候选根点**：把世界划成 `spacing × spacing` 的格子，每格按哈希抖动出一个候选根点。
- **是否长树**：候选点满足以下全部条件才长树，然后按权重选树种：
  - 地表是带草的土；
  - 地表高于海平面；
  - 哈希随机数 < `forest²`（森林值取平方，让林缘更分明，VS 的做法）；
  - 至少有一个树种的气候门槛满足。
- **生长方式**：
  - 树干是竖直的原木，高度从 `trunk` 区间里由哈希取值。
  - 树冠以树干顶为中心：`round` 是球形叶团，`cone` 是逐层收窄的锥形。
  - 树叶只放在空气格里，不覆盖岩石或水。
- **跨列一致性**：
  - 树的最大水平伸展是 `R = max(crown_radius) + 1 = 4` 格。
  - 生成一列时，枚举所有可能伸进本列的根点，范围是列边界外扩 R 格；用每个根点自己的种子重新算出整棵树，只写落在本列内的方块。
  - 根点在邻列时，地表高度从邻列的 `ColumnTerrain` 读取（走缓存）。

## 9. 出生点

- 从原点出发，以 16 格为步长向外螺旋搜索，最远 2048 格。候选的方块列要满足：地表高于海平面，地表方块不是水、冰、树叶，上方两格站得下人。
- 候选点 50 格以内还要有第一天用得上的东西：石头和树枝各 4 处以上、走得到的淡水、当下能吃的采集物，见[第一天成立第 6 节](2026-12-25-first-day-design.md#6-出生保底g1)。取第一个全部满足的，都不满足时取满足最多的一个。
- 出生在该列中心，高度为地表 + 1。范围内没有陆地时，出生在原点，不低于水面。
- 结果是确定的：同一个种子总是得到同一个出生点。

## 10. 方块与内容

### 10.1 方块 JSON 新增字段

| 字段 | 取值 | 默认 | 作用 |
|---|---|---|---|
| `render` | `opaque` / `cutout` / `translucent` | `opaque` | 决定渲染层和面剔除 |
| `fluid` | bool | false | 玩家在其中按游泳规则移动（§11） |

`solid` 仍然表示碰撞。水的取值是 `solid: false, render: translucent, fluid: true`，树叶是 `solid: true, render: cutout`。

**面剔除规则**：当且仅当满足以下任一条件时，A 朝向邻格 B 的面不生成：
- B 是 `opaque`；
- A 和 B 是同一种方块，且 A 是 `translucent`。这样水与水之间没有内部面，树叶之间仍保留面，看起来更饱满。
- A 和 B 都是 `fluid`，不要求是同一种液体。这样淡水与海水交界处不会画出从海面到海底的"水墙"（试玩时发现的问题）。

空气既不生成面，也不遮挡别的面。M0 的网格构建用 `solid` 判断是否出面和遮挡；M1 改为用"是否为空气"和 `render` 判断，`solid` 只管碰撞。

### 10.2 base 内容包方块清单（M1 结束时）

| 类别 | 方块 |
|---|---|
| 岩石（6） | granite, andesite, basalt, limestone, sandstone, slate |
| 土壤（6） | soil-high, soil-medium, soil-low, soil-high-grass, soil-medium-grass, soil-low-grass |
| 松散物（2） | sand, gravel |
| 水与冰雪（4） | water-fresh, water-salt（translucent, fluid）；ice, snow |
| 树（6） | log-oak, leaves-oak, log-birch, leaves-birch, log-pine, leaves-pine（树叶为 cutout） |
| 建筑（3） | cobblestone, planks, bricks（沿用 M0） |

- M0 的 `stone`、`dirt`、`grass`、`log` 删除，它们的作用由上表的方块取代。
- 贴图仍由 `tools/texgen.py` 确定性生成，32×32。
- 树叶贴图带透明像素，水贴图半透明（alpha 约 0.6）。
- 原木的顶面是年轮，侧面是树皮，三种树颜色各不相同。

**地形生成配置的来源**：M1 只允许一个内容包提供 `worldgen/`。如果有多个内容包都提供，加载时报错（多包合并等以后做 JSON patch 时再处理）。

## 11. 客户端

### 11.1 渲染

- **网格分三层**：网格构建器按 `render` 分成 opaque、cutout、translucent 三份输出，每个区块最多 3 个网格实体。
- **材质**：三层共用同一张图集，各用一个无光照的 `StandardMaterial`，透明模式分别是 `Opaque`、`Mask(0.5)`、`Blend`。
- **半透明排序**：只靠 Bevy 按实体距离排序，区块内部的面不排序，用 `ponytail:` 注释标明。
- **浮动原点**：
  - `RenderOrigin(IVec3)` 资源记录当前原点，以方块为单位。
  - 区块实体的 `Transform` = 区块原点 − 渲染原点（换算成 f32）；相机位置 = 眼睛位置（f64）− 渲染原点。
  - 相机离原点超过 512 格时，把原点移到相机所在方块，并重设所有区块实体的位置。
  - 选中方块的线框也按相对坐标绘制。
- **半透明材质双面渲染**：从水下往上看也能看到水面（试玩时发现的问题）。
- **水下色调**：眼睛所在的格是液体时，显示一层全屏的半透明蓝色 UI 节点，位于 HUD 文字之后。这只是 UI，不涉及着色器或雾。
- **不上传法线**：材质无光照，面的明暗已经写在顶点颜色里。
- **视觉约束不变**：不加雾、不加光照，视距边缘的地形直接断开。

### 11.2 玩家

- **水中移动**：玩家碰撞盒和任何 `fluid` 方块重叠时：
  - 水平速度乘 0.5；
  - 重力降为 8 格/秒²，下沉速度最快 2 格/秒；
  - 按住空格以 3 格/秒上浮。
  - 碰撞盒的下半部分在水里、且前方被方块挡住时，按空格可以向上爬出水面，方便上岸。
- **世界边界**：碰撞判定把边界外当作实心墙。
- **调试信息**：左上角增加一行，显示玩家所在的区块列和离边界的距离。气候值要到 M2 才同步，M1 不显示。

## 12. 服务端与存档

- **按列生成**：区块请求按"列"合并，一个后台任务生成整列 12 个区块，完成后一起发布。每个区块各自判断：存档里有就用存档（包括写盘队列里的快照，M0 已有的逻辑），没有就用生成结果。
- **世界边界**：
  - 兴趣范围跳过边界外的区块列。
  - 移动校验拒绝玩家碰撞盒越出边界的位置。
  - 编辑校验拒绝边界外的方块。
- **出生点**：新玩家出生在 `Generator::spawn_point()`。
- **world.json**：

  ```json
  {"format_version": 2, "seed": <i64>, "border": 29999984}
  ```

  - `format_version` 升到 2，新增 `border` 字段，去掉 M0 的 `generator` 字段。
  - 项目接受任何破坏性改动：旧格式的世界直接报 format_version 不符，不做迁移，也不写专门提示。
- **协议版本**：`PROTOCOL_VERSION` 升到 2，原因是位置字段改成了 f64。
- **`Welcome` 新增 `border: i32`**：客户端用它把边界外当作实心墙，供碰撞、射线和 HUD 的边界距离使用。

## 13. 测试、工具与性能

### 13.1 测试

- **确定性**：
  - 同一个种子、同一列，用两个 `Generator` 实例在不同线程生成，结果完全相同。
  - 不写依赖具体坐标的地形断言（voxel-horizon 的教训）。
- **跨列一致性**：根在 A 列、树冠伸进 B 列的树，B 列生成的部分与从 A 列推算的结果一致。
- **气候**：
  - z = 0 时 t = 0.6；极地 −20 °C，赤道 30 °C；
  - 海拔递减率正确；
  - 跨过赤道时 `northern` 翻转；
  - fertility 和 forest 在 0..1 内。
- **地貌**：
  - 混合权重之和为 1；
  - 相邻两列的混合参数连续，差值有上界；
  - 配置文件的各种错误都能报出：长度不对、关键点不递增、未知字段、未知方块 code。
- **岩层**：顺序正确，不超过所在岩组的厚度上限，沉积岩在高处变薄，只替换基底。
- **地表层**：用合成的气候值逐条验证各层的判定规则；验证沙滩、水底、冰面。
- **水**：海平面以下的空格都是水；按海洋度区分海水和淡水；寒冷处淡水表层结冰。
- **出生点**：出生点在陆地上，附近有第一天用得上的东西，结果确定。
- **网格**：三层分离；水与水之间不出面；树叶之间保留面；不透明方块遮挡所有面。
- **f64**：在 x = 29,000,000 处，`Motion::step` 步行一秒的位移误差小于 0.01；同一位置的射线检测命中正确。
- **边界**：服务端拒绝越界的移动和编辑；客户端在边界处被墙挡住。

### 13.2 地图预览工具

在 `crates/voxelith-worldgen/examples/map/main.rs` 提供俯视图工具：

```sh
cargo run --release -p voxelith-worldgen --example map -- --seed 1 --x 0 --z 0 --size 4096 --out map.png
```

- 按地表方块着色：水是蓝色，岩石偏灰，沙是黄色，土壤为绿色，按肥力由深到浅，雪和冰是白色，有树的地方用深绿色点标出。
- 叠加等高线明暗，让起伏看得出来。
- 用于调参和验收：我会用它检查海岸、气候带、地貌是否合理。

### 13.3 性能

- 用 criterion 基准测试 `generate_column`：区域缓存已热、单线程、release 构建，**中位数 ≤ 25 ms**。
- 实测进入游戏的加载时间（从收到 Welcome 到初始区块全部加载完），作为参考值记录下来，不设硬性门槛。M0 的平地是 1.4 秒。

## 14. 验收

- `cargo fmt --check`、`cargo clippy --workspace --tests --examples -- -Dwarnings`、`cargo test --workspace` 全部通过。
- 地图预览工具输出的 4096×4096 俯视图里能看到：海岸线、湖泊、多种地貌，以及沿 Z 方向的气候带变化（另取一张沿 Z 跨 10 万格的长条图）。
- 实际运行游戏并截图：出生在陆地上，能看到起伏的地形、树、水面。
- 生成性能达标（§13.3）。
- README 更新：M1 的能力和限制，以及地图工具的用法。
