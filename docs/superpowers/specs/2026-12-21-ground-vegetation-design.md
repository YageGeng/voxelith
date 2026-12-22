# 地表植被设计

状态：部分现行（2026-12-21）。方块的 `needs_support` 字段和雪下掩埋条件已由[群系设计第 4 节](2026-12-21-biomes-design.md#4-附着方式)取代。第 3 节的单一植被配置与逐格选择规则已由[群系设计第 5 节](2026-12-21-biomes-design.md#5-植被群落)取代，原有参数由 `grassland` 群落沿用。
前置：[M1 地形](2026-12-18-m1-terrain-design.md)、[M2b 雪与冰](2026-12-19-m2b-snow-ice-design.md)、[M3a 物品与背包](2026-12-19-m3a-items-design.md)
参考：Vintage Story 的草地观感（地面几乎被不同高度的草铺满），MC 的交叉面片植物、随机偏移和基岩版雪与植物共存。

本文是“植被 → 群系 → 多色建材”三个子项目中的第一个。群系（新气候生态、更多树种、干旱和寒冷地区植被）和多色建材（染料、彩色陶瓦和玻璃等）另写 spec。

## 1. 目标

1. 温带湿润草地几乎被草铺满，草有矮、中、高和两格高几种，混着成片的野花；森林地面以蕨为主。
2. 植被是真实方块：可以选中、可以打掉、放方块时可以直接覆盖。
3. 下雪时雪片和植物共存：雪一层层积起来，高的草尖从薄雪里露出来；准星选中的是雪片；雪化或雪被挖掉后植物原样还在。

不做：植被掉落物和对应物品（纯装饰）、割草得干草、草重新长出来、花随季节开谢、随风摇摆、干旱和寒冷地区专属植被（留给群系子项目）。

## 2. 方块

### 2.1 种类

共 12 种植物、15 个方块（三种两格高植物各有上下两个方块）：

| 类别 | 方块代码 | 高度 | 上色 |
|---|---|---|---|
| 草 | `grass-short`、`grass-medium`、`grass-tall` | 1 格；贴图可见高度约 ⅓、⅔、满格 | `grass` 色图 |
| 草 | `grass-double-lower`、`grass-double-upper` | 2 格 | `grass` 色图 |
| 蕨 | `fern` | 1 格 | `grass` 色图 |
| 蕨 | `fern-large-lower`、`fern-large-upper` | 2 格 | `grass` 色图 |
| 花 | `flower-dandelion`（黄）、`flower-poppy`（红）、`flower-cornflower`（蓝）、`flower-daisy`（白）、`flower-heather`（紫） | 1 格 | 不上色 |
| 花 | `flower-lupine-lower`、`flower-lupine-upper`（蓝紫） | 2 格 | 不上色 |

### 2.2 共同属性

```json
{
  "code": "grass-medium",
  "hardness": 0.0,
  "drops": [],
  "no_item": true,
  "solid": false,
  "replaceable": true,
  "needs_support": true,
  "render": "cutout",
  "light_opacity": 0,
  "shape": {"cross": [2, 0, 2, 14, 10, 14]},
  "textures": {"all": "block/grass_medium"},
  "tint": {"colormap": "grass"}
}
```

- 没有碰撞，徒手瞬间打掉，什么都不掉。
- 放方块时可以直接覆盖（`replaceable`）。
- 需要支撑：只能长在 `supports` 为真的方块上；支撑消失时植物直接消失，不掉东西。
- 不挡光。

### 2.3 交叉形状

`shape` 新增一种写法 `{"cross": [x0, y0, z0, x1, y1, z1]}`，单位与盒子相同（1/16 格）。

- 渲染：两张面片沿格子的两条对角线竖直穿过整格（底到顶、角到角），正反两面都画。可见高度完全由贴图的透明部分决定，所以矮、中、高草共用同一种几何。
- 六个数字只决定选中框和射线点击范围，不产生碰撞。
- 交叉形状不是整格，也不是不透明，所以不会剔除邻居的面，也不支撑积雪。

### 2.4 随机偏移

交叉形状的方块按位置做水平偏移，打破网格感。偏移由 core 提供的同一个函数按方块坐标算出，在 x、z 两个方向各取 [-4/16, 4/16] 格，网格、选中框和射线判定都用它，所以三者永远一致。偏移不随种子变化，客户端和服务端各自算出相同结果。

### 2.5 两格高植物

下半格的方块文件声明它的上半格：

```json
{"code": "grass-double-lower", "upper": "grass-double-upper", "...": "..."}
```

- `upper` 与 `tint.colormap` 一样写不带包名的代码，在同一个包内解析。core 加载内容时建立双向配对。上半格必须是交叉形状，只能由一个下半格引用。同一方块不能同时是上半格和下半格，链式和循环配对都会报错。
- 上半格的支撑规则：正下方格子是它配对的下半格，或者正下方格子的 `buried`（见第 4 节）是它配对的下半格。
- 打掉任意一半，另一半一起消失。上半格失去支撑时消失。
- 世界生成只在上方两格都是空气时才放两格高植物。

### 2.6 贴图

在 `tools/texgen.py` 中用程序生成原创的 32×32 像素画，每个方块一张：

- 草和蕨：画成亮灰度，加入 `TINTED_TARGETS`，颜色由 `grass` 色图提供，因此跟随气候、季节和霜冻变化。
- 花：自带颜色（花瓣颜色 + 绿色茎叶），不上色。
- 两格高植物的上下半格各一张，拼起来是一株完整植物。

## 3. 世界生成

### 3.1 位置

植被在每个区块柱的最后放置：先地形、树、散落的树枝石块、浆果丛和蘑菇，最后是植被。只有地面方块属于 `vegetation.json` 中的 `ground` 列表，且上方格子是空气时才放。

### 3.2 配置

新增 `assets/content/base/worldgen/vegetation.json`：

```json
{
  "ground": ["base:soil-high-grass", "base:soil-medium-grass", "base:soil-low-grass"],
  "cover": {
    "rain": [[0.1, 0.15], [0.3, 0.5], [0.5, 0.85], [0.7, 0.92]],
    "forest_penalty": 0.4
  },
  "grass": [
    {"block": "base:grass-short",        "weight": [[0.1, 6], [0.5, 2], [0.8, 1]]},
    {"block": "base:grass-medium",       "weight": [[0.1, 2], [0.5, 4], [0.8, 3]]},
    {"block": "base:grass-tall",         "weight": [[0.1, 0], [0.5, 3], [0.8, 4]]},
    {"block": "base:grass-double-lower", "fallback": "base:grass-tall", "weight": [[0.3, 0], [0.6, 1], [0.8, 2]]}
  ],
  "ferns": {
    "min_forest": 0.3,
    "share": [[0.3, 0.0], [0.6, 0.5], [0.9, 0.8]],
    "blocks": [
      {"block": "base:fern", "weight": 3},
      {"block": "base:fern-large-lower", "fallback": "base:fern", "weight": 1}
    ]
  },
  "flowers": [
    {"block": "base:flower-dandelion", "min_temp": 4,  "max_temp": 24, "min_rain": 0.3,  "patch": 18, "cover": 0.06, "density": 0.35},
    {"block": "base:flower-poppy",     "min_temp": 8,  "max_temp": 26, "min_rain": 0.25, "patch": 22, "cover": 0.04, "density": 0.4},
    {"block": "base:flower-cornflower","min_temp": 6,  "max_temp": 22, "min_rain": 0.35, "patch": 20, "cover": 0.04, "density": 0.35},
    {"block": "base:flower-daisy",     "min_temp": 2,  "max_temp": 22, "min_rain": 0.4,  "patch": 16, "cover": 0.05, "density": 0.4},
    {"block": "base:flower-heather",   "min_temp": -8, "max_temp": 8,  "min_rain": 0.3,  "patch": 26, "cover": 0.08, "density": 0.5},
    {"block": "base:flower-lupine-lower", "min_temp": 4, "max_temp": 18, "min_rain": 0.45, "patch": 24, "cover": 0.03, "density": 0.3}
  ]
}
```

数值是初始值，验收时按截图调整。形如 `[[x, y], ...]` 的表是按 x 升序的分段线性曲线，两端之外取端点值。各曲线的横轴：`cover.rain` 是年降雨，`grass[].weight` 是肥力，`ferns.share` 是森林覆盖度。

`grass[]`、`ferns.blocks[]` 和 `flowers[]` 的条目都可以省略 `fallback`。只有 `block` 带有 `upper` 时才能指定 `fallback`，它必须指向一个既没有 `upper` 也没有 `lower` 的单格交叉形状方块。加载时按条目校验，错误指出具体字段（如 `grass[3].fallback`）。

### 3.3 每格的选择

对每个合格的地面格子，依次判断：

1. **花**：按列表顺序检查每种花。格子的年均温和降雨在它的范围内，以概率 `density` 通过抽样，且该花的成片噪声（波长 `patch` 格）落在面积占比为 `cover` 的区域内时，选中这种花，转第 5 步。
2. **是否有植被**：覆盖率 = `cover.rain` 曲线在当地降雨处的值 × (1 − `forest_penalty` × 森林覆盖度)。以这个概率决定这格有没有植被，没有则结束。
3. **蕨**：森林覆盖度不低于 `min_forest` 时，以 `share` 曲线在森林覆盖度处的值为概率改放蕨，按 `blocks` 的权重选一种，转第 5 步。
4. **草**：按每种草的 `weight` 曲线在当地肥力处的值加权选一种。
5. **放置**：选中两格高植物后，如果第二格被占用或超出世界高度，就在第一格放置该条目的 `fallback`。未指定时留空，不再抽选。基础包中双草改放 `grass-tall`，大蕨改放 `fern`，羽扇豆留空。

- 所有随机数都由（种子、方块 x、z、用途通道）哈希得到，与生成顺序无关，同一种子结果相同。
- 加载时校验所有方块引用，`ground` 中的方块必须支撑植物，花、蕨、草必须是单格或下半格交叉形状方块。各曲线的 x 严格升序，`cover.rain` 和 `ferns.share` 的 y 在 [0, 1] 内，草的相对权重只要求非负。花的 `patch` 必须是有限数且至少为 1 格，最低温度不得高于最高温度，`min_rain`、`cover` 和 `density` 均在 [0, 1] 内。

## 4. 雪与植物共存

### 4.1 数据

`Chunk` 增加一张附表：

```rust
/// Plants buried by a snow layer in the same cell, restored when the snow goes.
pub buried: Arc<BTreeMap<LocalIndex, BlockId>>,
```

格子本身仍是雪片方块（1–8 层），被压的植物记在表里。只有交叉形状且 `needs_support` 的方块可以被压，两格高植物只有下半格会被压。

### 4.2 规则

| 事件 | 结果 |
|---|---|
| 积雪落到有可被压植物的格子 | 格子变成对应层数的雪片，植物移入 `buried` |
| 雪片层数变化（1–8 层之间） | 只改格子，继续与快照共享同一张 `buried` 表 |
| 雪化到 0 层 | 格子恢复为 `buried` 里的植物，删除记录 |
| 玩家挖掉压着植物的雪片 | 格子恢复为植物，删除记录；照常记录挖雪的环境抵消量 |
| 其他任何对该格的写入（放方块、火、雪片以外的替换） | 删除该格的 `buried` 记录 |
| 压着植物的格子失去下方支撑 | 删除 `buried` 记录；配对的上半格按 2.5 消失 |
| 打掉两格高植物的上半格，而下半格被压在雪下 | 删除下半格的 `buried` 记录，雪片不动 |

- 服务端积雪计算把“可被压植物”和空气、雪片一样当作可落雪的格子；新生成的区块在积雪季节走同一条路径。
- 玩家割掉的草不在表里，所以雪化后不会长回来。

### 4.3 渲染与选中

- 客户端网格在同一格里先画雪片，再画 `buried` 里的植物（含随机偏移）。植物的两张面片在雪面高度处裁掉下半截，纹理坐标同步裁剪，所以偏移伸出雪块的部分也不会在雪面以下露出；高草的草尖从薄雪里露出来。
- 射线和选中框只看格子本身的方块，所以准星选中的是雪片。交叉植物的选中框按偏移平移后裁回本格范围（`BlockShape::selection_aabbs`），渲染仍使用完整偏移。
- 客户端没有挖方块的本地预测，挖雪后的植物由服务端的编辑消息带回。

## 5. 存档与协议

- **存档格式 10**：区块编码在末尾追加 `buried`，键为格子索引，值为方块代码。读到未知代码时返回 `CodecError::UnknownCode`。若内容包仍有该方块，但它已不符合 `buriable()` 的条件，读档时丢弃该条记录。格式 9 的区块仍可读取，`buried` 为空。
- **协议 v11**：
  - `ChunkData` 增加 `buried`。
  - `BlockBatch` 的每项变化改为 `(LocalIndex, CellState)`，`CellState` 是格子方块加上该格写入后的 `buried`（`Option<BlockId>`）。只有积雪的批量更新会写入非空的 `buried`。
  - `BlockChanged` 不变：任何编辑都会清掉该格的 `buried`（4.2 节），客户端收到编辑时同样删除该格记录。
  - 客户端用会话注册表校验收到的植物 ID，校验失败按现有的地形数据错误处理。
- **老世界**：已生成过的区域没有植被，新旧地形交界处会有明显分界。不做迁移。
- 实现时同步更新 `README.md` / `README.en.md` 中的存档格式和协议版本。

## 6. 日志

加载 `vegetation.json` 校验失败时，报错说明哪个字段、哪个方块。读档时若丢弃不再允许被雪掩埋的方块记录，每个受影响的区块只警告一次，列出丢弃条数。逐格放置、积雪替换不写日志。

## 7. 测试与验收

- **core**：`cross` 形状的解析、选中框和“非整格、不剔除邻居、不支撑积雪”；随机偏移在范围内且只依赖坐标；两格高配对的加载与错误情况；格式 10 的读写及读取格式 9。
- **worldgen**：温带湿润草地（降雨 ≥ 0.6、森林 < 0.2）覆盖率 ≥ 80%；植物只出现在 `ground` 方块上方；两格高植物总是成对且上半格在下半格正上方；同一种子生成两次结果相同；花的格子在空间上成片（同种花的邻格比例明显高于随机分布）；配置校验的错误情况。
- **server**：雪落到植物上 → 积厚 → 雪化后植物原样恢复；挖雪后植物出现；放方块覆盖植物时清掉 `buried`；两格高植物打掉任意一半两半都消失，下半格被压时打掉上半格只清记录；支撑被挖掉时植物和 `buried` 记录都消失。
- **客户端/网格**：交叉面片的面数（每株 4 个面）；同一格同时画出雪片和被压的植物；射线命中雪片而不是植物；偏移后的选中框与网格一致；收到 `buried` 后网格更新。
- **性能**：每株 4 个面，一个区块柱地表最多约 900 株、3600 个面。验收时测量草地密集区与改动前的网格生成耗时，记录在实施计划中。
- **验收截图**：温带草地、森林地面、干旱区边缘、雪地里露出的草尖，各一张，与改动前对比。
