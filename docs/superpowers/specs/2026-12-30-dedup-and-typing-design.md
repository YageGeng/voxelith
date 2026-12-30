# 去重与类型化设计

> 2026-12-30。基线 `e069e210`，存档 35，协议 40。本轮存档升到 36，协议升到 41，旧存档和旧客户端作废，不迁移。
>
> 状态：部分现行。协议版本和存档格式以[块炼炉炼铁设计](2026-12-30-bloomery-iron-design.md)第 10 节为准（43 和 37）。

## 1. 目标和范围

Geng 要求整体审查一遍重复逻辑和该类型化的地方，然后按批次全部修复。审查分五路（core、server、client 玩法与界面、client 渲染与世界、worldgen 与 protocol 及跨 crate），共 61 条发现。本文记录做法和逐项结果，没做或只做了一部分的写明原因。

这一轮不加玩法，也不改数值。世界生成的改动都不改变生成结果：用 4 个种子，对出生点周围 11×11 列的每一格、出生点和洞穴算哈希，改前改后完全一致。

## 2. 共用的底层放在 core

core 不依赖任何内部 crate，其余 crate 都依赖它，所以不另开 common crate，需要下沉的东西直接放进 core。

- `HOURS_PER_DAY` 和 `days_left` 移到 core，climate 的 `CalendarConfig::HOURS_PER_DAY` 改为引用它。
- `SplitMix64::unit`、`unit_f32`、`within` 和 `BlockPos::column_hash` 是所有按位置抽随机数的地方共用的换算。
- `wrap_angle` 和 `approach` 是人物、动物、商人和鱼共用的角度换算和平滑公式。
- `BlockPos::level` 用来从水平面上的点取列、查边界。

## 3. 类型

- **格子上的附属数据**：Chunk 里 blank、anvil、cast、rope、sign 原来各占一张表，现在合成一张 `notes: BTreeMap<LocalIndex, CellNote>`，配类型化的读取方法和 `set_note`。存档仍按种类分表写，各表的检查不变，所以存档布局没有变。协议的 `ChunkData` 改带 `notes`，绳子的耐久不发给客户端；每种附属数据仍有各自的变更消息，因为客户端对每种数据的处理方式不同。
- **拒绝原因**：server 的 `Why` 枚举列出其他代码要据此判断、或者很多地方都会给出的原因，其余原因用 `Rule(&str)`。原来靠比较字符串决定行为的 3 处，现在比较枚举。
- **半球**：`Latitude.hemisphere: Hemisphere`，季节偏移只在 `month_shift`/`year_shift` 里算一次。
- **打包的光照**：`PackedLight(u8)` 低 4 位是天光，高 4 位是方块光。客户端的采样、物品、动物、网格和天空光表都改用它，单个亮度级别和打包后的字节不会再混用。
- **存档里的堆叠**：`SavedStack` 是 `ItemStack<String>`，新增的字段不会漏存。
- **火塘和烤炉**：二者共用 `Coals<S>`（燃料、顶上的东西、灰），燃料消耗和锻炉共用 `FireEvents::spend`。存档格式因此升到 36。
- **内容表**：五本表合成 `Book<T: Entry>`。营养素和食物组用 `Nutrient::of` 和 `FoodCategory::of` 按枚举取值，不再用下标加 `expect`。

## 4. 去重

- 语言 key 由 `Translations::key` 统一生成；`Face::key`、`Firmness::key`、`Words::tag` 各管一类。client 的集成测试会扫描源码里写死的 key 字面量，逐个对照英文语言文件。
- server：`no_room` 统一了约 14 处“放不下就掉在脚边”，拴绳时剩下的绳子也改走这条路；`Tell` 统一了 31 处单发消息；`MinuteTurn` 统一了 4 份每游戏分钟执行一次的检查。
- worldgen：`IRect::squares/columns` 换掉了 5 处手写的网格遍历；`ColumnCells::index/of` 统一了 6 份列内下标算法，负高度一律按最底层处理；种子通道测试改为覆盖全部通道和通道区间。
- 其余：拆堆叠用 `ItemStack::in_stacks`；冷却时间用 `Hot::minutes_until`（client 原来自己反推公式）；带名字的物品标签用 `ItemRegistry::is_tagged`；包里的图片用 `PixelArt::open` 打开；商人共用一套部件网格；client 的 `Span::around` 和眼睛高度改用 core 的现成实现；光照传播用 `Face::opposite`，不再靠 `d ^ 1` 依赖枚举顺序。

## 5. 逐项结果

| 发现 | 结果 | 说明 |
|---|---|---|
| 坐标 newtype（`ColumnPos`/`Place`/`SheetPos`） | 已修，`Place` 不做 | 见第 6 节 |
| 存档时间戳统一类型 | 未做 | 要改存档语义和取整方式，风险大于收益。常量和换算已经统一（第 2 节） |
| 体素坐标 `U8Vec2` | 未做 | 共 28 处，只提升可读性 |
| `PerLayer<T>` | 未做 | 那 3 个 `expect` 用枚举的判别值索引定长数组，不可能触发。加一层类型只增加改动，抓不到问题 |
| 拒绝动作的标签改成枚举 | 未做 | 只用于日志。和浇铸重名的 `pour` 已改成 `water` |
| `max_stack` 缺省值统一 | 未做 | 取 0 表示放不下，取 1 表示一件一件拆，两种取法各有用途 |
| 协议里每种附属数据一条消息 | 保留 | 客户端对每种数据的处理不同，合成一条只会把分支挪到客户端 |
| `Remap` 闭包、内容加载器的范围提示、`ItemAmount`、`KnownTag` 枚举 | 未做 | 改动量大，收益只在可读性。三个重复的标签判断已合成 `is_tagged` |
| server 的 `Hand` 上下文、点火分派、`Reach::crushes`、各种布尔参数 | 未做 | 签名改动面大，3 处压人检查也各有不同 |
| client 的 `Sheets<T>`、骨骼生成、`push_quad`、声音枚举、视角布尔、`Ballistic`、贴图 UV、界面字体、设置项范围、`Awaiting<T>`、`ClientInventory::stack`、各种元组 | 未做 | 中小重构，留给以后改到那块代码时顺手做 |
| worldgen 的方格选点、`Percent`、`Bounds<T>`、`FaceMask`、线上传 `AnimalId`、`Traits<T>` | 未做 | 方格选点改了会改变生成结果；其余是中等改动。`FaceMask` 里依赖枚举顺序的部分已改用 `Face::opposite` |
| 其余发现 | 已修 | 见第 2 到 4 节 |

全量测试 2748 项通过（基线 2747 项，新增 1 项语言 key 测试）。全量并行跑时，`ecology::herds_of_a_cave_keep_to_its_floor` 有一次因为列还没加载完而失败；单独跑 3 次、只跑 server 部分 1 次都通过。这是负载下的时序问题，本轮的改动没有碰到它。

## 6. 坐标类型（第二轮）

Geng 同意后单独做了一轮。core 新增两个类型：`ColumnPos` 表示区块列，`SheetPos` 表示地图图幅。两者都是 `serde(transparent)`，所以存档和协议的字节不变，存档格式和协议版本都不升。

- `ColumnPos` 提供 `origin()`（列里第一格的方块坐标）、`neighborhood()`、`chebyshev_distance()` 和 `Display`。它能像 `IVec2` 一样读 `.x/.y`，但不能和方块坐标互相赋值，也不能直接乘上 `CHUNK_SIZE`。`BlockPos::column()` 和新增的 `ChunkPos::column()` 都返回它。
- 所有按列做键的缓存、队列和集合都改用 `ColumnPos`，覆盖 worldgen、light、server（加载、订阅、环境、野生动物、存档）和 client（光照、气候、天气、网格、地图）。协议里的 `ColumnClimate.column`、`ColumnUnload`、`Survey`、`SurveyReceipt` 用 `ColumnPos`，`SheetRequest`、`SheetData.pos` 用 `SheetPos`。
- 类型化过程中，编译器挑出了三处原以为按列、实际按方块水平坐标做键的数据：房间的天光线、出生点候选、洞穴网格方格。这三处保留 `IVec2`。
- 测试辅助代码里有一处把 `IVec3` 的 `.y`（层号）换成 `ColumnPos` 后读成了 Z，导致 82 个动物测试失败，已改为单独取层号。
- `Place`（方块的水平坐标）不做：`ColumnPos` 落地以后，剩下的 `IVec2` 已经不会是列，再给方块坐标加一层类型，收益小于改动量。体素坐标 `U8Vec2` 同样不做。

生成结果哈希不变；全量测试 2748 项通过，只有一项靠帧数计时的测试在满负载并行时失败过一次，单独跑和只跑 client 部分都通过。
