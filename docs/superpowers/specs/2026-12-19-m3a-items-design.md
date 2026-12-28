# M3a 物品与背包设计

状态：部分现行（2026-12-19）。用斧头砍自然树以[手感与视觉切片第 2 节](2026-12-28-feel-and-fishing-design.md#2-砍树)为准，一次砍下整棵。存档格式 5 和协议 v5 已被 [M3b 设计](2026-12-19-m3b-vitals-design.md) 取代。背包的鼠标操作、关闭界面时的归还顺序和操作列表以[容器与鼠标操作设计](2026-12-21-container-interaction-design.md)为准。第 2.3 节的三条原木配方和不使用标签的限制已由[群系设计第 3.3 节](2026-12-21-biomes-design.md#33-物品标签与配方)的分树种木板和标签配方取代。
掉落物不再发给所有客户端，每个客户端只收到自己 6 列以内的，见[全仓审查修复设计第 4 节](2026-12-28-repository-fixes-design.md#4-服务端运行时)。
第 1.2 节暂缓的第一人称持物已按[人物模型与副手设计第 4 节](2026-12-22-avatar-offhand-design.md#4-手持物)实现。第 3、4.3、6 节的背包、放置和界面规则已更新。新增独立副手格，生存模式放置成功后从指定手扣除物品，挖掘和世界中的 Q 仍用主手，见[人物模型与副手设计第 5 节](2026-12-22-avatar-offhand-design.md#5-副手)。第 3.2 节的背包同步规则和第 7 节的存档格式、协议版本以[存档说明](../../../README.md#存档)为准。
第 2.2 节的 `drops` 每一项可以加 `tool`，主手拿着这类工具挖才掉，见[黏土和陶器设计第 4.2 节](2026-12-24-pottery-design.md#42-方块字段)。
第 2.4 节“不放进水里”的规则对石头例外，石头也散落在湖底和海底，见[湖泊与含水方块设计第 4.1 节](2026-12-23-lakes-design.md#41-湖底)和[海洋设计第 4 节](2026-12-23-sea-design.md#4-生成)。海滩和海底的沙子上另有贝壳，见[珊瑚礁设计第 5 节](2026-12-23-reef-design.md#5-贝壳和海星)。
第 1.1、2.1、2.3 节的石器临时配方和物品的 `temporary` 字段已由[打制石器设计](2026-12-24-knapping-design.md)取代。第 4.3 节放置时顶掉的散落物会掉出来，见[该设计第 2.5 节](2026-12-24-knapping-design.md#25-放方块不再弄丢散落物)。
第 2.1 节和第 6 节的方块图标、第 5 节的掉落物外观以 [3D 物品图标设计](2026-12-22-item-icons-design.md)为准。原先取北面贴图的图标和统一画成立方体的掉落物，现默认使用方块模型。没有模型的物品不再是朝向镜头的面片，而是 2 像素厚的贴图，和其他掉落物一样转动，见[生存与创造](../../../README.md#生存与创造)。
第 5 节的 `Aabb::sweep` 以[狩猎设计](2026-12-26-hunting-design.md)第 14.7 节为准：移动的身体改为推进保存的坐标，见 `voxelith_core::Hull`。
第 4.2 节的裂纹罩在方块的外包盒上。由图样或几个盒子拼成的方块例外，裂纹贴着每个外露的面，见[黏土和陶器设计第 6 节](2026-12-24-pottery-design.md#6-做法和取舍)。
第 2.1 节石器的耐久已改为刀和铲 80、斧和镐 100，低耐久有提示，见[营地设计第 12 节](2026-12-25-camp-design.md#12-石器耐久f1)。第 2.2 节的方块新增朝向、成对、开合和连接等字段，见[该设计第 2 节](2026-12-25-camp-design.md#2-朝向成对和连接)。
第 2.1 节的 `tool.kind` 新增 `hoe`、`hammer`、`spear`，物品新增 `weapon`；第 5 节的掉落物增加投出的石矛，它插在落点，保留 30 分钟，不合并。见[时代 I 验收版设计第 5 节](2026-12-25-era-one-design.md#5-石锄石锤和石矛)。
前置：[M2b 雪与冰](2026-12-19-m2b-snow-ice-design.md)、[R1 光照](2026-12-19-r1-lighting-design.md)、[M0 地基](2026-12-18-m0-foundation-design.md)
M3 路线图已于 2026-12-21 废弃：M3b 和 M3c 的光与火已实现，体温、潮湿和衣物暂不继续。
后续：M3b 生命（生命值、伤害、死亡与重生、饥饿、食物、腐烂），M3c 火（体温、衣物、潮湿、火塘、火把与方块光、烹饪）

## 1. 目标

让游戏从现在的创造式玩法变成生存循环的第一步：
- 挖方块要花时间。工具类别和等级决定能不能挖、挖多快。
- 挖下来的东西变成掉落物，走近自动捡进背包。
- 放置方块消耗背包里的物品。
- 按 E 打开背包，用 3×3 合成格合成工具和基础材料。
- 创造模式保留现在的玩法：瞬间挖、方块无限、快捷栏随便放。

背包、挖掘进度、掉落和合成都以服务端为准。

### 1.1 已确定的决策

| 决策 | 内容 |
|---|---|
| M3 拆分 | M3a 物品 → M3b 生命 → M3c 火；动物和狩猎放在更后面 |
| 工具来源 | 先用临时网格配方（石头 + 树枝 → 石器）。M4 做出敲制后，改成 VS 的"敲制石器头 + 木棍"，临时配方随之删除 |
| 背包容量 | 快捷栏 10 格 + 固定背包 30 格（类似 MC）。背上手提篮多 12 格，见[第一天成立第 3 节](2026-12-25-first-day-design.md#3-手提篮b2) |
| 背包同步 | 客户端只发操作消息，先本地预测；服务端校验后只给本人回发背包快照。不用 replicon 复制背包组件 |
| 挖掘计时 | 服务端计时。客户端用同一个公式只负责显示进度 |
| 共享逻辑 | 物品、堆叠、背包操作、配方匹配、挖掘公式都放在不依赖 Bevy 的 `voxelith-core`。客户端预测和服务端校验跑的是同一份代码 |

### 1.2 不在 M3a 范围内

生命值与饥饿（M3b）、体温与火（M3c）、敲制等手工艺（M4）、包袋扩容、3D 物品图标、第一人称手持模型、动物、物品本地化名称、指令系统。

## 2. 内容数据

### 2.1 物品

内容包新增 `items/*.json`：

```json
{ "code": "stone-pickaxe", "texture": "item/stone_pickaxe", "max_stack": 1,
  "tool": { "kind": "pickaxe", "tier": 1, "speed": 3.0, "durability": 100 },
  "temporary": true }
```

- `max_stack` 默认 64，带 `tool` 的物品强制为 1。
- `tool.kind` 取值：`pickaxe`、`axe`、`shovel`、`knife`。
- `temporary: true` 表示这是要在 M4 删除的临时内容，只做标记，不影响行为。
- 每个方块自动对应一个同名的方块物品，放置时用它，不需要单独写 JSON。方块物品的图标暂时取方块的 `north` 面贴图，没有就取 `all`。
- 物品和方块的 code 共享同一个命名空间，重名时加载报错。

基础内容新增的物品：

| 物品 | 贴图 | 说明 |
|---|---|---|
| `stone` | 灰色石块 | 挖岩石和捡散石得到 |
| `stick` | 树枝 | 捡散落树枝、树叶概率掉落、木板合成 |
| `stone-pickaxe` | | tier 1，speed 3.0，耐久 100（临时） |
| `stone-axe` | | tier 1，speed 3.0，耐久 80（临时） |
| `stone-shovel` | | tier 1，speed 3.0，耐久 80（临时） |
| `stone-knife` | | tier 1，speed 2.0，耐久 50（临时） |

物品贴图由 `tools/texgen.py` 生成，规格为 32×32 的像素画。

### 2.2 方块新增字段

| 字段 | 默认值 | 说明 |
|---|---|---|
| `hardness` | 1.0 | 徒手挖掘的基准秒数。`< 0` 表示挖不掉（例如水） |
| `tool` | 无 | 合适的工具类别 |
| `tier` | 0 | 最低工具等级。`tier > 0` 时，手上必须拿着 `kind == tool` 且等级 `>= tier` 的工具，否则挖不动 |
| `drops` | 掉落方块自身 ×1 | 掉落表，见下 |

```json
"drops": [ { "item": "stick", "count": [1, 1], "chance": 0.1 } ]
"drops": []
```

`drops: []` 表示不掉任何东西。

基础内容的数值：

| 方块 | hardness | tool | tier | drops |
|---|---|---|---|---|
| 岩石（andesite、basalt、granite、limestone、sandstone、slate） | 6.0 | pickaxe | 1 | `stone` ×2–4 |
| cobblestone、bricks、slab-cobblestone | 5.0 | pickaxe | 1 | 自身 |
| soil-* | 1.0 | shovel | 0 | 自身 |
| soil-*-grass | 1.2 | shovel | 0 | 同肥力的 soil-* |
| sand、gravel | 0.8 / 1.0 | shovel | 0 | 自身 |
| log-* | 3.0 | axe | 0 | 自身 |
| planks、slab-planks | 2.0 | axe | 0 | 自身 |
| leaves-* | 0.3 | knife | 0 | `stick` ×1，概率 0.1 |
| snow | 0.5 | shovel | 0 | 无 |
| snow-layer-* | 0.1 | shovel | 0 | 无 |
| ice | 1.0 | pickaxe | 0 | 无 |
| lake-ice | 1.0 | pickaxe | 0 | 无（按 M2b 变回 `water-fresh`） |
| water-* | −1 | — | — | 挖不掉 |
| loose-stones | 0 | — | 0 | `stone` ×1–2 |
| loose-sticks | 0 | — | 0 | `stick` ×1–2 |

`loose-stones` 和 `loose-sticks` 是新增方块：
- 形状是贴地的小盒子，不参与碰撞，`replaceable`。
- 硬度为 0，挖一下立即掉落。

### 2.3 配方

内容包新增 `recipes/*.json`：

```json
{ "shape": ["SSS", " T ", " T "], "keys": { "S": "stone", "T": "stick" },
  "output": { "item": "stone-pickaxe", "count": 1 }, "temporary": true }
{ "ingredients": ["log-oak", { "tool": "axe" }], "output": { "item": "planks", "count": 4 } }
```

**有形状配方**
- 最大 3×3。
- 可以在格子里平移，不能镜像。
- 不能多也不能少：格子里每个非空格都必须被配方用到。
- 一格可以要求几个同样的物品：`{"item": "reed", "count": 2}`，合成一批就扣这么多，见[第一天成立第 4 节](2026-12-25-first-day-design.md#4-芦苇箱b3)。

**无形状配方**
- 只比较物品集合，不看位置。

**工具材料 `{ "tool": "<kind>" }`**
- 匹配任意等级的该类工具。
- 合成时工具不被消耗，只扣 1 点耐久。耐久扣到 0，工具就没了。

**匹配规则**
- 加载时检查：任何两个配方都不能匹配同一种格子内容，否则报错。

基础配方：

| 产出 | 配方 | 临时 |
|---|---|---|
| stone-pickaxe | `SSS / T / T` | 是 |
| stone-axe | `SS / ST / T` | 是 |
| stone-shovel | `S / T / T` | 是 |
| stone-knife | `S / T` | 是 |
| planks ×4 | 无形状：log-oak/birch/pine 任一 + axe | 否（M4 以后可改为锯） |
| stick ×4 | `P / P`（P = planks） | 否 |
| cobblestone | `SS / SS` | 否 |
| slab-planks ×6 | `PPP` | 否 |
| slab-cobblestone ×6 | `CCC`（C = cobblestone） | 否 |

每种原木对应一条无形状配方，共 3 条。暂不引入标签或通配机制。

### 2.4 世界生成：地面散落物

- 在可放置方块的地表（草地、土、沙、砾石），往上方一格放 `loose-stones` 或 `loose-sticks`。
- 生成方式与树相同：在抖动网格上做确定性摆放，每 6×6 格一个候选点。
  - **散石**：概率 = 0.04 + 0.10 × 岩石露头度（坡度越陡、土层越薄，露头度越高）。
  - **树枝**：概率 = 0.12 × 森林覆盖率。
- 不放进水里，也不放在雪层上。
- 散落物不作为积雪的支撑面。按 M2b 的规则，积雪只写入空气格和雪层格，所以散落物所在的那一格没有积雪，冬天会留下一小块空地，物品也不会被雪覆盖或抹掉。

### 2.5 ID 协商

- 物品沿用方块的做法：`Welcome` 新增 `item_codes: Vec<String>`，以服务端为准。
- 客户端遇到不认识的 code 就拒绝进入，并列出缺少哪些。
- `ItemId(u16)`：前 N 个 ID 是方块物品，与 `BlockId` 一一对应，其余是独立物品。空气（`BlockId(0)`）没有对应的物品，`ItemId(0)` 永远无效。

## 3. 物品堆、背包与模式（`voxelith-core`，不依赖 Bevy）

```rust
pub struct ItemStack { pub item: ItemId, pub count: u16, pub durability: Option<u16> }
pub enum SlotRef { Hotbar(u8), Backpack(u8), Craft(u8), CraftOutput }
pub struct Inventory { hotbar: [Option<ItemStack>; 10], backpack: [Option<ItemStack>; 30],
                       craft: [Option<ItemStack>; 9], cursor: Option<ItemStack>, selected: u8 }
pub enum InventoryAction {
    Click { slot: SlotRef, button: MouseButton, shift: bool },
    Select(u8), Drop { all: bool }, Close,
}
pub enum GameMode { Survival, Creative }
impl Inventory { pub fn apply(&mut self, action: &InventoryAction, ctx: &ItemContext) -> Result<Outcome, Reject>; }
```

`ItemContext` 里放物品表、配方表和游戏模式。

### 3.1 操作语义

**左键**
- 手上是空的：拿起这一格的整堆。
- 手上有物品、格子是空的：整堆放下。
- 同一种物品：尽量合并到这一格，不超过 `max_stack`。
- 不同物品：手上的和格子里的互换。

**右键**
- 手上是空的：拿起这一格的一半，向上取整。
- 手上有物品：往格子里放 1 个，要求格子为空或者是同一种物品。

**Shift + 左键**
- 在快捷栏和背包之间快速移动：先补到已有的同种堆上，再放进空格。
- 点合成格：移回背包。
- 点产出格：一直合成到放不下或材料用完。

**产出格**
- 产出格只能拿，不能往里放。
- 左键取出一次产出：
  - 手上为空，或者是同种物品且还装得下，就合成一次；
  - 合成时每格材料扣掉配方要求的个数，没写就是 1 个，工具类材料扣 1 点耐久。

**`Select(i)`**：选中第 i 格快捷栏。快捷键是数字键 1–9、0，也可以用滚轮。

**`Drop`**
- 按 Q：扔出手上快捷栏物品中的 1 个。
- 按 Ctrl+Q：扔出整堆。
- 背包界面打开时，把手上拿着的物品拖到窗口外，等同于扔出。

**`Close`**：关闭背包界面时，把手上和合成格里的东西放回背包。放不下的部分扔在脚下。

**创造模式**
- 放置方块不消耗物品。
- 背包界面另有一栏，列出所有方块物品，点一下就拿起一整堆。

**校验失败**：服务端拒绝这个操作，并回发快照，客户端回滚到快照。

### 3.2 同步

- 客户端发 `InventoryAction`，同时用同一个 `Inventory::apply` 在本地预测。
- 服务端成功执行后，只给本人发 `InventorySnapshot { revision, inventory, mode }`。客户端以快照为准，丢掉更早的预测。
- 拾取、挖掘扣耐久、放置消耗这些服务端发起的变化，同样通过快照下发。
- 背包只有本人看得到，其他玩家什么也收不到。

### 3.3 模式

- `world.json` 新增 `game_mode`，默认 `"survival"`。
- 玩家存档里可以单独覆盖。
- 不做游戏内切换。README 说明手动修改存档的方法。

## 4. 挖掘

### 4.1 公式

```
needs = block.tier > 0
ok    = !needs || (held.kind == block.tool && held.tier >= block.tier)
speed = (held 是工具 && held.kind == block.tool) ? held.speed : 1.0
time  = ok ? block.hardness / speed : 无法挖掘
```

**特殊情况**
- `hardness = 0`：按下就立即破坏。
- `hardness < 0`：永远挖不掉。
- 创造模式：`time = 0`，不产生掉落，也不扣耐久。

### 4.2 流程

**客户端**
- 按住左键对准方块时，发 `MiningStart { pos }`。
- 松开、换了目标或切换了快捷栏，就发 `MiningStop`，改换目标时紧接着发新的 `MiningStart`。

**服务端**
- 每个玩家记录 `Mining { pos, elapsed, required }`，在 FixedUpdate 里累加。
- 每个 tick 检查三件事，任何一条不满足就取消：
  - 距离和 R2 之后的 `REACH` 规则一致；
  - 目标方块没有变化；
  - 手上的物品没有变化。
- 累计时间达到 `required` 后：
  1. 破坏方块，走 M2b 的编辑路径，包括环境抵消量和湖冰规则；
  2. 按掉落表在方块中心生成掉落物；
  3. 如果用的是匹配类别的工具，并且方块 `hardness > 0`，扣 1 点耐久；
  4. 回发背包快照。

**显示**
- 客户端用同一个公式在本地显示 10 级裂纹，服务端不发进度消息。
- 裂纹的画法：一个放大 1.002 倍的方块，用镂空的裂纹贴图 `destroy_stage_0..9`（由 texgen 生成），不受光照影响。
- 挖不动的方块不显示裂纹。

### 4.3 放置

- `EditAction::Place(BlockId)` 改成 `EditAction::Place`。
- 服务端取玩家当前选中格的物品：
  - 必须是方块物品；
  - 生存模式下数量至少为 1，放置后扣 1；
  - 创造模式下不扣。
- `EditAction::Break` 删除，破坏统一走挖掘流程。
- `replaceable` 的规则沿用 M2b。

## 5. 掉落物实体

**组成**
- 服务端实体，挂 `DroppedItem { stack }`、`ItemBody { position: DVec3, velocity: Vec3, age: f32, pickup_delay: f32 }`。
- 用 replicon 把 `DroppedItem` 和位置复制给所有客户端。

```rust
// ponytail: 全世界可见；接入兴趣范围在 M5 联机时做
```

**物理**（FixedUpdate）
- 碰撞盒 0.25³，复用核心的 `Aabb::sweep` 与地形碰撞。
- 重力 20 格/s²。
- 落地后，水平速度每秒乘以 0.1，按指数衰减。
- 在水里时下沉速度上限 1 格/s。

**合并**
- 每 0.5 s 检查一次：1 格内的同种物品，并且耐久相同，就合并。

**拾取**
- 条件：
  - 玩家脚部中心 1.5 格以内；
  - `pickup_delay` 已过：生成后 0.5 s，玩家自己扔出的是 1.5 s；
  - 背包装得下（可以只捡走一部分）。
- 捡完后回发背包快照。

**扔出**
- 从眼睛位置沿视线方向抛出，初速度为视线方向 × 6 格/s，再加向上 2 格/s。

**消失**
- `age` 达到 600 s（服务端时间）时删除。

**存档**
- 掉落物随所在区块存进存档：`items: Vec<SavedItem { pos, stack, age }>`，存档格式升到 5。
- 区块卸载时，里面的掉落物存档并删除。
- 区块加载时恢复。

**渲染**
- 方块物品：边长 0.25 的小方块。
- 其他物品：朝向镜头的贴图面片。
- 都绕 Y 轴每秒转 1 圈、上下轻微浮动。
- 用 R1 的地形材质和光照，光照等级取所在格的天空光。

## 6. 界面

**快捷栏**
- 位于屏幕底部，10 格，每格 40 px，带图标、数量和耐久条。
- 选中的格子有高亮框。
- 原来的方块名标签移到快捷栏上方，仍然是切换后显示 2 秒。

**背包界面**（按 E 打开或关闭，Esc 也能关闭）
- 打开时释放鼠标，暂停视角转动。
- 布局：
  - 上方是 3×3 合成格，旁边是产出格；
  - 中间是背包 3×10；
  - 下方是快捷栏 1×10；
  - 创造模式在右侧多一栏，列出全部方块物品。
- 手上拿着的物品跟随鼠标移动。
- 鼠标悬停时显示物品 code，物品本地化以后再做。

**图标**
- 物品贴图直接用作 UI 图片。
- 方块物品取 §2.1 规定的那一面贴图，与图集分开加载。

**按键**
- E 背包、Q 扔出、Ctrl+Q 扔出整堆、数字键和滚轮选择快捷栏。
- 左键按住是挖掘，右键是放置。这两项沿用现有操作。

## 7. 存档与协议

**存档**
- `world.json` 升到 `format_version = 5`，新增 `game_mode`。
- 玩家存档从只存 `PlayerPose` 改为 `PlayerSave { pose, game_mode: Option<GameMode>, inventory }`。
- 区块存档新增 `items`。
- 不兼容格式 4，不做迁移。

**协议**
- `PROTOCOL_VERSION = 5`。
- 新增消息：
  - `Welcome.item_codes`
  - `InventoryAction`（客户端 → 服务端）
  - `InventorySnapshot`（只发给本人）
  - `MiningStart`、`MiningStop`
- 修改消息：`EditAction::Place` 不再携带参数，删除 `EditAction::Break`。

## 8. 测试与验收

### 8.1 测试

core：
- `stack_merge_and_split`
- `click_semantics_match_spec`：覆盖 §3.1 的每一条规则
- `shift_click_quick_move`
- `craft_output_consumes_ingredients_and_tool_durability`
- `shaped_recipe_translates_but_does_not_mirror`
- `recipe_rejects_extra_items`
- `ambiguous_recipes_rejected_at_load`
- `mining_time_formula`
- `tier_too_low_cannot_mine`
- `hardness_zero_is_instant_negative_is_unbreakable`
- `drops_table_counts_and_chance`：固定随机种子
- `creative_mode_places_without_consuming`
- `item_and_block_codes_share_namespace`

worldgen：
- `loose_items_deterministic_and_on_surface`

server：
- `mining_completes_after_required_ticks`
- `mining_cancelled_when_target_changes`
- `break_spawns_drops_and_uses_durability`
- `pickup_respects_capacity_and_delay`
- `drops_merge_within_one_block`
- `dropped_items_persist_with_chunk`
- `place_consumes_selected_item`
- `invalid_inventory_action_rejected_with_snapshot`
- `inventory_persists_in_player_save`
- `world_json_format_5`

client：
- `prediction_reconciles_to_snapshot`
- `crack_stage_follows_local_formula`
- `inventory_screen_toggles_cursor`

### 8.2 截图验收

1. 快捷栏：有物品、数量和耐久条。
2. 背包界面打开，合成格里摆着石镐配方，产出格有石镐。
3. 挖岩石进行到一半，能看到裂纹。
4. 地上的掉落物：方块小方块和树枝贴图各一个。
5. 地面散落的石头和树枝。
6. 创造模式的背包界面，带全部方块的那一栏。

### 8.3 验收标准

- `cargo fmt --check`、`cargo clippy --workspace --tests --examples --benches -- -Dwarnings`、`cargo test --workspace` 全部通过，没有警告。
- 模块级自由函数只允许 `main`，以及已注明理由的纯数学函数。
- 截图全部人工查看过。
- README 补充以下说明：生存与创造模式、按键、挖掘与工具、临时配方的说明，以及 `world.json` 格式 5。
