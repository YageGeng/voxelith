# M2a 时间、季节与天气设计

状态：部分现行（2026-12-19）。world.json 格式 3 和协议 v3 已被 [M2b 设计](2026-12-19-m2b-snow-ice-design.md) 取代。地形材质的亮度系数和 `vertex_color = face_shade × tint` 已被 [R1 光照设计](2026-12-19-r1-lighting-design.md) 取代。天空清屏色已被 [R2 设计](2026-12-19-r2-sky-water-design.md) 取代。
第 4.3 节的雨雪不再垂直下落，而是随风倾斜和漂移，见[风和物品尺寸设计第 2.3 节](2026-12-27-wind-display-design.md#23-谁跟着风走)。
第 4.3 节的降水面片随实际相机移动，见[人物模型与副手设计第 3 节](2026-12-22-avatar-offhand-design.md#3-视角)；雨雪落到水面为止，不再穿过水，见[湖泊与含水方块设计第 5.1 节](2026-12-23-lakes-design.md#51-颜色)。`ColumnClimate` 每格增加了离海远近，见[海洋设计第 6 节](2026-12-23-sea-design.md#6-协议与存档)。第 3 节的格式 3 和协议 v3 仅适用于当时的版本。当前存档格式和协议版本见[存档说明](../../../README.md#存档)。`Welcome` 不再携带极地到赤道的距离，两端共用同一个常量（协议 v17）。
第 2.1 节“新世界起始时间”和第 5.1 节“新世界为 5 月 1 日”的测试由[时代 I 验收版设计第 6 节](2026-12-25-era-one-design.md#6-开局季节)取代：默认 8 月 1 日，也可以选 5 月 1 日。
第 2.4 节雨雪的分界从 4 °C 改为 0 °C，见[保存与体温设计第 7 节](2026-12-26-keeping-warm-design.md)。
第 2.4 节末尾的公式后面多了一道放晴：一场雨雪最长 72 小时，降水门槛从 0.5 改为 0.45（2026-12-29），见该节的补充。
前置：[M1 地形设计](2026-12-18-m1-terrain-design.md)
后续：M2b（非整格方块、真实雪层、积雪积累与融化、湖面季节性结冰），依赖本阶段的温度和降水函数。

## 1. 目标

让世界随时间变化。M2a 完成后：
- 天会亮、会黑，太阳的起落随纬度和季节变化。
- 温度随季节、昼夜和降水起伏。
- 天会下雨和下雪，屋檐下不会下。
- 草和树叶随季节变色，入冬后结霜发白。
- HUD 显示日期、时刻、季节、当前温度和降水。

### 已确定的决策（来自讨论）

| 决策 | 内容 |
|---|---|
| 视觉范围 | 最小可见：天空颜色随时间和天气变化；夜间给无光照材质乘一个亮度系数（不是光照）；降水用无光照面片表示；季节变色写进顶点颜色。不写着色器，不做雾、云和光影 |
| 天气模型 | 照搬 VS 的实际机制：降水是 `(种子, 位置, 时间)` 的确定性噪声场。VS 的天气模式只影响云和雾的画面，本阶段不做 |
| 计算位置 | 新建共享的纯 Rust crate `voxelith-climate`。服务端只同步时间和每列的年均气候，客户端用同一套函数在本地计算。客户端仍然不运行地形生成 |
| 积雪 | 真实雪层和湖面结冰放在 M2b。M2a 的"雪"只有降雪面片和霜冻变色 |

### 不在 M2a 范围内

云、雾、闪电、雷声、冰雹、风、月相与月光、天气事件、真实雪层、季节性结冰、体温（M3）、作物（M6）。

## 2. 新 crate：voxelith-climate

纯 Rust，不依赖 Bevy。依赖 `glam` 和 `noise`。`voxelith-worldgen`、`voxelith-server` 和 `voxelith-client` 都依赖它。

M1 的 `Latitude` 从 worldgen 移到这里。worldgen 改为依赖 climate crate，计算结果保持不变。

```rust
pub struct CalendarConfig { pub minutes_per_day: f64, pub days_per_month: u32 }   // 默认 48.0、9；每年 12 个月
pub struct GameTime { pub total_hours: f64 }        // 从第 1 年 1 月 1 日 0 时起算
impl GameTime {
    pub fn year_rel(&self, cfg: &CalendarConfig) -> f64;     // 0..1，1 月 1 日为 0
    pub fn day_rel(&self) -> f64;                            // 0..1，0 点为 0
    pub fn hour(&self) -> f64;                               // 0..24
    pub fn date(&self, cfg: &CalendarConfig) -> CalendarDate; // 年、月(1..12)、日(1..days_per_month)、时、分
    pub fn season(&self, cfg: &CalendarConfig, northern: bool) -> Season;   // 春夏秋冬，南半球相反
    pub fn season_bucket(&self, cfg: &CalendarConfig) -> u8; // 0..24，每 1/24 年换一档
}
pub struct Latitude { pub t: f32, pub northern: bool }        // 从 worldgen 迁来；新增 signed() -> f32，范围 [-1, 1]，北为正，|值| = 1 − t
pub struct SunPosition { pub elevation: f32 }   impl SunPosition { pub fn at(lat: &Latitude, time: &GameTime, cfg: &CalendarConfig) -> Self; pub fn daylight(&self) -> f32 }
pub struct ClimateClock { .. }   // 持有由种子派生的噪声场，只构建一次
impl ClimateClock {
    pub fn new(seed: u64) -> Self;
    pub fn temperature(&self, mean: f32, rain_mean: f32, lat: &Latitude, time: &GameTime, cfg: &CalendarConfig) -> f32;
    pub fn seasonal_temperature(&self, mean: f32, lat: &Latitude, time: &GameTime, cfg: &CalendarConfig) -> f32; // 不含昼夜项和噪声，供霜冻使用
    pub fn precipitation(&self, x: i32, z: i32, rain_mean: f32, time: &GameTime) -> f32;   // 0..1
}
```

其中，`mean` 是该位置在当前高度的年均温，即 M1 的海平面年均温减去海拔递减；`rain_mean` 是 M1 的气候降雨。

### 2.1 日历

| 项 | 值 |
|---|---|
| 一天的现实时长 | 48 分钟，即每游戏小时 120 秒（VS 默认值） |
| 一个月 | 9 天，一年 12 个月，共 108 天 |
| 新世界起始时间 | 第 1 年 5 月 1 日 6:00，即 `total_hours = (4 × 9) × 24 + 6 = 870` |

季节按月份划分（北半球）：3–5 月为春，6–8 月为夏，9–11 月为秋，12–2 月为冬。南半球偏移 6 个月。

### 2.2 太阳（VS 的天文公式）

```
φ  = lat.signed() · π/2
δ  = −23.44° · cos(2π · (year_rel + 10/365))
h  = 2π · (day_rel − 0.5)
elevation = asin(sin φ · sin δ + cos φ · cos δ · cos h)
daylight  = smoothstep(−6°, +6°, elevation)      // 晨昏各有约 12° 的过渡带
```

高纬度会自然出现极昼和极夜。

### 2.3 温度（VS 公式，原样实现）

```
amp   = |lat.signed()| · 65                        // 赤道 0，纬度 ±0.5 处 ±16.25，极地 ±32.5
dist  = |cyc(北 0.5 / 南 6.5, year_rel·12, 12)| / 6
T     = mean − amp/2 + amp · smootherstep(dist)    // 北半球 1 月中最冷、7 月中最暖
diur  = 18 − rain_mean · 13                        // 昼夜温差：干燥时 ±9，湿润时 ±2.5
T    += (smoothstep(|cyc(4, hour, 24)| / 12) − 0.5) · diur    // 4 点最冷，16 点最暖
T    += yearly(total_days) · 3 + daily(total_days)  // 全局噪声，与位置无关
cyc(a, b, p) = ((b − a) % p + 1.5p) % p − p/2
smootherstep(x) = 6x⁵ − 15x⁴ + 10x³
```

- `yearly` 是 3 层 OpenSimplex，频率 0.001，按天数取值，输出范围 [−1, 1]。
- `daily` 也是 3 层 OpenSimplex，频率 1，输出范围 [−1, 1]。
- 两者的子种子都由 `seed` 派生。
- `seasonal_temperature` 只算到季节项，不加昼夜项和噪声。

### 2.4 降水（VS 的确定性噪声场）

```
offset    = clamp((rain_mean − 0.6) · 2, −1, 1)
cloudness = max(0, N4(x/18 + d·18, z/18, d·4) · 1.6
                 − clamp(N3(x/8 + d·24, z/8, d·6) · 5 − 1 − offset, 0, 1) + offset)
precipitation = clamp(cloudness − 0.5, 0, 1)        // d 为游戏天数（f64）
```

- `N4` 是 4 层 OpenSimplex，基础频率 0.02/3；`N3` 是 3 层，基础频率 0.004/3。两者的输出都归一化到 [0, 1]。
- VS 源码里噪声的归一化方式无法完全确认，所以由统计测试保证效果：同一个位置连续观察 108 天，有降水的小时数占比需满足：
  - `rain_mean = 0.1` 时 < 10%；
  - `rain_mean = 0.5` 时在 20%–40% 之间；
  - `rain_mean = 0.9` 时在 50%–85% 之间，不能常年降水。

  以上统计取 4 个种子 × 3 个位置的平均值；每个单独样本可以放宽 15 个百分点，但湿润地区的单个样本仍不得超过 90%。

  实现时以这组统计为准来调整参数。
- 最终调定的归一化（`ClimateClock` 的关联常量）：`N4 = clamp(云量噪声原值 + 0.52, 0, 1)`，`N3 = clamp(抑制噪声原值 × 4.0 + 0.38, 0, 1)`。2026-12-19 实测 4 个种子 × 3 个位置的平均值：干燥 0%，温带 25%，湿润 70%；加上本节末尾的放晴以后是 0%、22%、60%。
- 降水形态：当前温度低于 4 °C 时为雪，否则为雨。（2026-12-26 起改为 0 °C，见[保存与体温设计](2026-12-26-keeping-warm-design.md)。）
- 降水在空间上是连续的大片云团。相邻 32 格的强度差值有上界，有测试保证。

**一场雨的上限**（2026-12-29，Geng 决定）：原来的两个噪声场变化很慢，湿润地区一场雨常常下一周以上。天气是纯函数，两端和离线补算都用它，所以不能靠记住“已经下了多久”来停。做法是给每个地方排一条放晴的时间表：

- 每 60 小时一轮，每轮放晴一次。放晴的 12 小时里完全没有降水，前后各 2 小时里降水的强度有个渐变的上限。12 小时够在露天烧完一窑陶器（8 小时）。
- 每次放晴比最早的时刻晚 0–24 小时，由种子和轮数抽，所以不会像钟一样准。两次放晴之间最长 60 + 24 − 12 = 72 小时，这就是上限。它对固定的地点成立：放晴和云一起移动，一直跟着云跑的人看到的雨可以更长。
- 放晴和降水的噪声场朝同一个方向移动，每天扫过 8000 格，走路时看不到边界。雪也受这个上限。
- 放晴会拿走约两成降水，温带的平均占比掉到 20% 以下，所以把降水门槛从 0.5 调到 0.45，仍满足上面的占比指标。

100 个种子的出生点，每个从开头观察两年，每 15 分钟取一次，年降雨量和协议一样量化到 1/255：

| | 改之前 | 改之后 |
|---|---:|---:|
| 一场雨雪的中位数 | 169 小时 | 44.5 小时 |
| 最长的一场 | 3745 小时（156 天） | 71 小时 |
| 有过超过 72 小时的一场 | 96 个种子 | 0 |
| 每年几场 | 3.1 | 19.8 |
| 有降水的时间 | 37.8% | 32.0% |
| 平均强度 | 0.172 | 0.147 |

种子 16 出生点原来连下 21 天的那场雨，现在断成 10 场，最长 56 小时。全年积雪的时间和耕地的平均水分变化都在一个百分点以内（100 个出生点，审查时用相乘的写法量的）。

## 3. 世界与协议

### 3.1 world.json（format 3）

```json
{"format_version": 3, "seed": 1, "border": 29999984,
 "calendar": {"minutes_per_day": 48.0, "days_per_month": 9}, "total_hours": 870.0}
```

- `total_hours` 在每次存档时写入。
- 项目接受破坏性改动：format 2 的世界直接报版本不符。
- 想在固定时刻截图时，修改 `total_hours` 即可。

### 3.2 服务端时间

- `WorldClock` 资源持有 `GameTime` 和 `CalendarConfig`。
- 在 `FixedUpdate` 中按现实时间推进：每秒推进 `24 / (minutes_per_day · 60)` 游戏小时。没有任何会话时暂停，与 VS 的 `PassTimeWhenEmpty: false` 一致。
- 自动保存和关服保存时写入 `total_hours`。

### 3.3 协议（`PROTOCOL_VERSION` 升到 3）

| 消息 | 内容 | 时机 |
|---|---|---|
| `Welcome` 新增字段 | `pose: PlayerPose`（取代 `spawn`，包含 yaw 和 pitch，修复 M1 重进世界后视角重置的问题）、`calendar: CalendarConfig`、`time: GameTime`、`climate_seed: u64`、`polar_equator_distance: f64` | 握手时 |
| `TimeSync { time: GameTime, paused: bool }` | 服务端的权威时间 | 每 60 秒一次，暂停状态变化时立即发送 |
| `ColumnClimate { column: IVec2, temperature: Box<[i8; 1024]>, rainfall: Box<[u8; 1024]> }` | 每格的海平面年均温（单位 0.5 °C）和气候降雨（/255） | 某一列的第一个 `ChunkData` 之前发送一次，该列卸载后不再保留 |

- `climate_seed` 由世界种子派生（`WorldSeed::hash(.., CLIMATE)`），不直接下发世界种子本身。
- worldgen 新增 `Generator::column_climate(column) -> ColumnClimateData`，用于生成上面的数组，并使用已有的区域缓存。
- 客户端拿到 `ColumnClimate` 后，某个高度的年均温按 `温度 − 0.15 × max(0, y − SEA_LEVEL)` 计算。

### 3.4 客户端时间

- 客户端用 `Time<Real>` 在两次同步之间外推时间，收到 `TimeSync` 时直接校正。
- 暂停状态下不外推。

## 4. 客户端表现

### 4.1 天空和亮度

```
sky = 按太阳高度在三档颜色间插值：
      夜 (0.02, 0.03, 0.08) ← elevation −12°
      晨昏 (0.85, 0.55, 0.40) ← elevation 0°
      昼 (0.51, 0.76, 0.97) ← elevation +12° 及以上
rain_dim   = lerp(1.0, 0.65, precip)         // precip 取玩家所在位置的降水
brightness = (0.15 + 0.85 · daylight) · rain_dim
ClearColor = sky · rain_dim
```

三个地形材质的 `base_color` 设为 `Color::srgb(b, b, b)`，其中 b = brightness。只有 brightness 变化超过 0.01 时才更新材质。

### 4.2 季节和霜冻上色

**方块 JSON 新增可选字段 `tint`：**

```json
"tint": { "colormap": "grass", "faces": ["up"] }
```

`faces` 省略时作用于所有面。草地只给顶面上色，侧面的土层保留原色；树叶所有面都上色。

**颜色图：** 放在内容包的 `colormaps/<code>.json`。

```json
{
  "climate": { "cold_dry": "#7d8f5a", "cold_wet": "#4f7a46", "hot_dry": "#a8a24a", "hot_wet": "#3f8a2e" },
  "season": [
    { "at": 0.00, "color": "#6b5a3a", "weight": 0.6 },
    { "at": 0.25, "color": "#7fb04a", "weight": 0.2 },
    { "at": 0.50, "color": "#000000", "weight": 0.0 },
    { "at": 0.75, "color": "#c0602a", "weight": 0.8 }
  ],
  "frost": "#e6eef2"
}
```

- `climate`：按 (温度, 降雨) 做双线性插值。温度从 −20 °C 映射到 35 °C，降雨从 0 映射到 1。
- `season`：以 `season_rel` 为横坐标循环插值，取 `season_rel = (year_rel + 1/12) % 1`，让颜色提前一个月变化（VS 的观感）。南半球再加 0.5。
- `weight` 为 0 的关键帧表示这一时段不偏色。

**上色流程（每个方块列，在构建网格时计算）：**

```
base   = climate(mean_T, rain)
season_weight = clamp((20 − mean_T) / 20, 0, 1)          // 热带几乎没有季节变化，寒带最明显
tint   = lerp(base, season.color, season.weight · season_weight)
T_s    = seasonal_temperature(当前季节档的中点)
tint   = lerp(tint, frost, smoothstep(0, −4, T_s))         // 0 °C 开始变白，−4 °C 全白
vertex_color = face_shade × tint
```

**季节档与重建：**
- 季节按 24 档离散化，每档 4.5 游戏天，约等于现实 3.6 小时。
- 换档时，所有已加载、且含有 `tint` 方块的区块进入重建队列，每帧最多提交 64 个（2026-12-20 起与几何重建共用这个额度，几何优先）。
- 霜冻也使用季节档中点的温度，不随昼夜和天气抖动，所以和季节一起更新。

**贴图：**
- `grass_top*` 和 `leaves_*` 改为灰度贴图，由颜色图上色。灰度贴图必须足够亮，不透明像素的平均亮度控制在 185–220/255 之间，颜色完全交给颜色图决定（这也是 VS 的约定）。最初直接用原贴图的亮度（约 100/255），乘上颜色图后整体接近黑绿，试拍截图时发现了这个问题。
- 三种树叶各有自己的颜色图：
  - `oak`：秋天变橙红；
  - `birch`：秋天变金黄；
  - `pine`：四季权重都很小，常绿。

### 4.3 降水面片

- **雨柱高度：** `RainHeightmap` 记录每个方块列最高的非空气、非液体方块。按区块列缓存；收到 `ChunkData` 或 `BlockChanged` 时，只让受影响的那一列失效。
- **粒子数量：** 在玩家周围 24 格半径内，粒子数 = `precip × 600`（取整）。每个粒子从 [rain_height + 1, 眼睛高度 + 16] 之间的高度落下，落到雨柱高度以下就重生。
- **外观：**
  - 雨：竖直细条，宽 1/16 格、高 0.8 格，下落速度 12 格/秒，蓝白半透明。
  - 雪：0.12 格的方片，下落速度 1.5 格/秒，带少量横向漂移，白色。
  - 面片只绕 Y 轴朝向相机。
- **形态判定：** 按玩家位置的实时温度判断是雨还是雪。
- **实现：** 一个动态网格，每帧重写顶点位置；材质为无光照、`AlphaMode::Blend`。

### 4.4 HUD

新增一行：

```
第1年 06-14 13:24  夏  21.3°C  雨 0.42
```

降水为 0 时只显示"晴"。

## 5. 测试与验收

### 5.1 测试

- **日历：**
  - 新世界为 5 月 1 日 6:00。
  - 月和年的进位正确。
  - `year_rel` 在 1 月 1 日为 0。
  - 南半球的季节与北半球相反。
  - `season_bucket` 共 24 档，跨年时循环。
- **太阳：**
  - 春分（`year_rel ≈ 0.2`）赤道正午的仰角接近 90°。
  - 纬度 0.5 处夏至的白昼比冬至长 4 小时以上。
  - 纬度 1 在冬至全天 `daylight = 0`，夏至全天 `daylight > 0`。
- **温度：**
  - 北半球最冷在 1 月中、最暖在 7 月中，南半球相反。
  - 季节振幅等于 |纬度| × 65。
  - 一天中 4 点最冷、16 点最暖。
  - 降雨越多，昼夜温差越小。
  - 结果确定，与线程无关。
- **降水：**
  - §2.4 的三档统计。
  - 空间连续：相邻 32 格的强度差值有上界。
  - 结果确定。
  - 气温低于 4 °C 判为雪。（2026-12-26 起改为 0 °C。）
- **颜色图：**
  - 加载时校验（关键帧按 `at` 递增、颜色格式、未知字段）。
  - 夏天取到 base 色。
  - 热带的 `season_weight` 为 0。
  - −4 °C 时为霜冻色。
- **服务端：**
  - 有会话时时间推进，没有会话时暂停。
  - `total_hours` 写入存档，重开世界后恢复。
  - 每 60 秒发一次 `TimeSync`。
  - 每一列的 `ColumnClimate` 先于该列的任何 `ChunkData` 到达，并且只发一次。
- **客户端：**
  - 两次同步之间的外推误差在 0.01 小时以内。
  - 雨柱高度只因所在列的编辑而失效。
  - 降水粒子数与强度成正比。
  - 季节换档时只重建含 `tint` 的区块。
  - 亮度随太阳高度单调变化。
  - 重进世界后视角朝向恢复。

### 5.2 验收截图

通过修改 `world.json` 的 `total_hours` 和玩家存档来固定场景，截以下几张图：
1. 正午晴天；
2. 黄昏；
3. 深夜；
4. 雨天（取一处湿润地区，选正在下雨的时刻）；
5. 寒冷地区下雪；
6. 温带秋天的林地（橡树变橙红、桦树变金黄、松树保持绿色）；
7. 寒带冬天的霜冻地表。

### 5.3 验收标准

- `cargo fmt --check`、`cargo clippy --workspace --tests --examples --benches -- -Dwarnings`、`cargo test --workspace` 全部通过。
- 除 `main`、`#[test]` 和注释说明了理由的纯数学函数外，没有模块级函数。
- `voxelith-climate` 不依赖 Bevy。
- 上面 7 张截图都经过人工查看确认。
- README 更新，补充日历、季节、天气的说明，以及如何设定时间来截图。
