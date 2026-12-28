# M3b 生命设计

状态：部分现行（2026-12-19）。存档格式 6、协议 v6、`Harvest` 和 `UseItem` 已被 [M3c1 光与火设计](2026-12-19-m3c1-fire-light-design.md) 取代。
玩家的生命状态不再发给所有客户端，每个客户端只收到自己 6 列以内的玩家，见[全仓审查修复设计第 4 节](2026-12-28-repository-fixes-design.md#4-服务端运行时)。
第 3–5、7 节的死亡掉落、进食、腐烂和进度环均覆盖副手，见[人物模型与副手设计第 5 节](2026-12-22-avatar-offhand-design.md#5-副手)。第 8 节的存档格式和协议版本以[存档说明](../../../README.md#存档)为准。
第 6.1、6.2 节的采集物地面和蓝莓温度范围已由[群系设计第 5.4 节](2026-12-21-biomes-design.md#54-采集物)取代。
第 5.2 节的腐烂速度按容器分快慢，储物罐里的食物只有一半的速度，见[黏土和陶器设计第 2.6 节](2026-12-24-pottery-design.md#26-储物罐)。
第 5.2 节的补算改为按离开期间每个游戏小时的气温逐小时推进，不再用加载时的气温，倍率还要乘地窖和密封，见[保存与体温设计第 2 节](2026-12-26-keeping-warm-design.md)。
第 2 节的生命上限改为 15 加营养给的部分，回血和饱食消耗在吃过餐食后有 30 分钟例外，第 4 节的食物多了营养类别和入锅数值，见[农业设计第 5、6 节](2026-12-26-farming-design.md)。
第 3 节的重生地点改为床优先，第 6.1 节的蓝莓丛规则推广到四种浆果，成熟月份和气候写在方块文件里，`harvested` 改名为 `tended`，统一记世界小时数，分别见[营地设计第 6 节](2026-12-25-camp-design.md#6-干草床e6)和[第 8 节](2026-12-25-camp-design.md#8-浆果和插条d2)。
第 2 节的伤害来源和第 3 节的死因增加石矛，见[时代 I 验收版设计第 5.4 节](2026-12-25-era-one-design.md#54-石矛刺和投)。
前置：[M3a 物品与背包](2026-12-19-m3a-items-design.md)、[M2b 雪与冰](2026-12-19-m2b-snow-ice-design.md)、[M2a 时间与天气](2026-12-19-m2a-time-weather-design.md)
后续：M3c 火（体温、衣物、潮湿、火塘、火把与方块光、烹饪）

## 1. 目标

在生存模式下，玩家会受伤、挨饿、死亡：
- 摔落和溺水会造成伤害，饱食度随时间下降，降到 0 后开始掉血。
- 吃食物恢复饱食度；饱食度充足时缓慢回血。
- 死亡后在出生点重生，背包按世界配置处理。
- 食物靠采集获得，有蓝莓丛和牛肝菌。食物会腐烂，越热烂得越快。

所有判定以服务端为准。创造模式不受伤、不挨饿，也没有氧气消耗。

### 1.1 已确定的决策

| 决策 | 内容 |
|---|---|
| 饮食 | 只做饱食度。食物标注营养类别，但暂不产生效果；五类营养等有了谷物和肉以后再做 |
| 死亡惩罚 | 做成世界配置 `death_penalty`，默认是掉落 |
| 腐烂 | 按时间腐烂，速度受物品所在位置的气温影响 |
| 浆果成熟 | 复用 M2b 的环境物化：处在当地成熟季、且今年还没采过时，显示为成熟 |

### 1.2 不在 M3b 范围内

五类营养效果、体温与寒冷伤害、火焰伤害、烹饪、有毒蘑菇、怪物与动物、床和个人重生点、地窖与房间检测、蘑菇再生。

## 2. 生命体征

```rust
pub struct Vitals { pub health: f32, pub satiety: f32, pub air: f32, pub dead: Option<DamageCause> }
pub enum DamageCause { Fall, Drowning, Starvation }
```

| 项 | 规则 |
|---|---|
| 生命值 | 上限 15。受伤后 0.5 s 内不再受同类伤害 |
| 饱食度 | 上限 1500。每秒消耗 0.5，冲刺时 ×1.5。服务端按已接受的水平路程估算速度，超过步行与冲刺速度的中点视为冲刺。计时取服务端经过时间和本批样本按客户端固定频率覆盖时长的较大值。玩家在线才消耗 |
| 饥饿 | 饱食度为 0 时，每 5 s 扣 0.5 生命 |
| 回血 | 饱食度 ≥ 300 且未满血时，每秒回 0.1 生命，每回 1 点生命消耗 30 饱食度 |
| 摔落 | 着地时 `damage = max(0, 下落高度 − 3.5) × 1.0`。落进流体格不受伤 |
| 溺水 | 氧气上限 20。眼睛在水下时每秒减 1，降到 0 后每秒扣 1 生命；出水后每秒回 5 |

**下落高度**
- 服务端只依据已校验通过的移动来计算：玩家离地期间到达的最高脚部 y，减去着地时的脚部 y。
- 是否着地，由服务端用与移动校验相同的碰撞盒判断。
- 进入流体格时，下落高度清零。

**眼睛是否在水下**
- 沿用 R2 的规则：上方没有流体的水格，水面高度按 `BlockShape::FLUID_SURFACE` 计算。

**伤害入口**
- 所有伤害统一调用 `Vitals::damage(amount, cause, now)`。以后加入的火焰、寒冷、怪物伤害也走这一个入口。

## 3. 死亡与重生

- 生命值 ≤ 0 时，把 `dead` 设为死因，玩家停止移动、挖掘和进食。客户端显示死亡画面，包括死因和"重生"按钮。
- `world.json` 新增 `death_penalty: "drop" | "keep"`，默认 `"drop"`：
  - `drop`：快捷栏、背包、合成格和鼠标上的物品全部在死亡位置生成掉落物。这些掉落物有两点特殊：
    - 存活 1800 s；
    - 不与其他掉落物合并（服务端 `ItemBody` 带 `keep_separate` 标记，不复制给客户端），方便找回。
  - `keep`：物品留在背包里。
- 客户端发送 `Respawn` 后，服务端把玩家传送到世界出生点，生命值 15、饱食度 750、氧气 20，清除 `dead`。
- 已死亡状态写入玩家存档。退出后重新进入，仍然停在死亡画面。

## 4. 食物与进食

### 4.1 数据

物品 JSON 新增：

```json
"food": { "satiety": 100, "category": "fruit", "fresh_hours": 72, "rot_hours": 48, "rots_into": "rot" }
```

- `category` 的取值：`fruit`、`vegetable`、`grain`、`protein`、`dairy`。只做记录，不影响结算。
- `rots_into` 跨包默认使用 `base:rot`（不可食用，最大堆叠 64）。加载时校验产物不能是工具或食物，且最大堆叠数不得小于原食物。

### 4.2 进食

- 手持食物时按住右键，开始时只发送一次 `UseItem(Some(slot))`，结束时只发送一次 `UseItem(None)`。同一帧按下又松开不启动进食，失去鼠标捕获时取消进食。与 `MiningTarget` 相同，同一 tick 内以最后一条为准。
- 服务端维护 `Eating { slot, item, elapsed }`，仅对食物开始计时。一次按住请求即可每 1.5 s 吃掉 1 个，重复相同请求不重置进度。以下情况会取消进食：
  - 松开按键或吃完这一组食物；
  - 换了格子；
  - 格子里的物品种类变了；
  - 已经死亡；
  - 生存模式下饱食度已满。
- 获得的饱食度 = `satiety × 新鲜系数`，加上去后不超过上限：
  - 新鲜期内为 1；
  - 变质期内从 1 线性降到 0。
- 右键的优先级：
  1. 对准成熟的浆果丛时，采摘（§6.1）。
  2. 否则，手里是方块物品、并且对准了方块时，放置（M3a）。
  3. 否则，手里是食物时，进食，不管有没有对准方块。
- 创造模式也可以进食，但饱食度不会变化。

## 5. 腐烂

### 5.1 表示

- `ItemStack` 新增 `spoil: Option<u32>`，表示已经过的"新鲜等效分钟数"。
- 食物在生成时（掉落、合成产出、创造模式拿取）`spoil = Some(0)`，非食物为 `None`。
- 同种食物堆叠时，`spoil` 取按数量加权的平均值，向下取整。不同新鲜度的同种食物也可以合并（与 VS 相同）。

### 5.2 速度

`rate(T)`：T 是物品所在位置的实时气温，按分段线性插值：

| T | ≤ 0°C | 20°C | ≥ 40°C |
|---|---|---|---|
| rate | 0.1 | 1.0 | 2.5 |

每个游戏小时结算一次：`spoil += 60 × rate`。当 `spoil ≥ (fresh_hours + rot_hours) × 60` 时，整堆变成 `rots_into`，数量不变，`spoil` 置为 `None`。

各处物品取温度的位置：
- **玩家背包**（含合成格和鼠标上的物品）：玩家所在列。
- **地上的掉落物**：掉落物所在列。
- **区块存档里的掉落物**：记录 `saved_hour`。加载时按 `(now − saved_hour) × rate(当前该位置气温)` 补算，并在补算中完成到腐烂物的转换。
- **离线玩家**：玩家存档记录 `last_spoil_hour`。重新加入时，按出生或下线位置当前的气温补算。

### 5.3 显示

- 食物格显示一条新鲜度条，位置与耐久条相同：新鲜期内为绿色，变质期内从黄过渡到红。
- 鼠标悬停时，提示里额外显示"新鲜 / 变质"和剩余游戏小时。

## 6. 食物来源

### 6.1 蓝莓丛

- 方块 `berry-bush-blueberry` 和 `berry-bush-blueberry-ripe`：
  - 镂空、不参与碰撞、`replaceable` 为 false；
  - 硬度 0.5，合适工具为 `knife`；
  - 掉落 `stick` ×1，概率 0.5。
- **成熟规则**：
  - 当地月份按 `GameTime::season` 的半球规则换算（南半球错开 6 个月），处在 7–8 月为成熟季；
  - 成熟季内且这个位置今年没有采过，就是成熟形态，否则是未成熟形态。
- **物化**：并入 M2b 的环境更新，每个游戏小时更新一次，区块发布时也会执行。规则与 M2b 一致：只改动当前方块仍是蓝莓丛两种形态之一的格子，不改变 `dirty`。
- **采摘**：
  - 对准成熟的浆果丛按右键，发送 `Harvest { pos }`。
  - 服务端校验距离（`REACH`）和方块后执行：
    - 生成 2–4 个 `blueberry`；
    - 把方块换成未成熟形态；
    - 在区块的 `harvested: BTreeMap<LocalIndex, u32>` 里记下当前日历年份，挖掉蓝莓丛或替换成其他方块时清除该格记录。割过的芦苇也记在这张表里，记的是世界小时数，见[第一天成立第 2 节](2026-12-25-first-day-design.md#2-芦苇b1)；
    - 把区块标记为 dirty。
- **世界生成**：
  - 在温带（年均温 5–20°C）森林边缘生成，即森林覆盖率在 0.2–0.6 之间的草地。
  - 沿用 M3a 散落物的抖动网格，每 8×8 一个候选点，概率为 0.15。

### 6.2 牛肝菌

- 方块 `mushroom-bolete`：小形状，不参与碰撞，硬度 0，掉落 `bolete` ×1。
- 世界生成放在森林里（森林覆盖率 ≥ 0.5）、上方有树冠遮挡的土或草地上。网格为 6×6，概率 0.08。
- M3b 不再生。

### 6.3 数值

| 物品 | satiety | category | fresh_hours | rot_hours |
|---|---|---|---|---|
| blueberry | 100 | fruit | 72 | 48 |
| bolete | 120 | vegetable | 48 | 48 |

贴图由 `tools/texgen.py` 生成：两种浆果丛形态、牛肝菌方块、`blueberry`、`bolete`、`rot`。

## 7. 界面

- **状态条**：快捷栏上方左侧是生命条（红色，15 格刻度），右侧是饱食度条（橙色）。在水下或氧气未满时，生命条上方再显示氧气条（蓝色）。
- **受伤反馈**：受伤时屏幕边缘泛红 0.3 s。
- **进食进度**：快捷栏选中格上的进度环按每口 1.5 s 循环显示。
- **死亡画面**：半透明黑底，显示"你死了"和死因（中文），下方一个"重生"按钮。显示时释放鼠标。重生后保持释放，下一次点击只捕获鼠标。
- **创造模式**：不显示生命、饱食度、氧气三条状态条。

## 8. 存档与协议

**存档格式 6**
- `world.json`：`format_version = 6`，新增 `death_penalty`。
- 玩家存档：新增 `vitals`、`last_spoil_hour`。饥饿与溺水计时、舍入余量和受伤冷却在读档时重置。
- 区块存档：
  - 新增 `harvested`；
  - 掉落物新增 `spoil` 和 `keep_separate`，并记录 `saved_hour`（每个区块一个）。
- 不做迁移。

**协议 v6**
- 用 replicon 仅复制 `Vitals` 的生命值、饱食度、氧气和死因，发给所有客户端，为以后显示队友血量做准备。
- 新增消息：`UseItem(Option<u8>)`、`Harvest { pos }`、`Respawn`、`Hurt { cause }`。`Hurt` 只发给本人，用来触发受伤反馈。

## 9. 测试与验收

### 9.1 测试

core：
- `satiety_drain_and_sprint_multiplier`
- `starvation_damage_interval`
- `regen_consumes_satiety`
- `fall_damage_formula`
- `invulnerability_window`
- `spoil_rate_piecewise`
- `spoil_merge_weighted_average`
- `food_value_scales_with_freshness`
- `rots_into_after_total_hours`

server：
- `fall_from_height_damages_once`
- `landing_in_water_no_damage`
- `drowning_after_air_runs_out`
- `death_drops_inventory_when_configured`
- `death_keeps_inventory_when_keep`
- `death_drops_do_not_merge_and_last_1800_s`
- `respawn_restores_vitals_at_spawn`
- `dead_state_persists_across_rejoin`
- `eating_takes_1_5_s_and_adds_satiety`
- `eating_cancelled_when_slot_changes`
- `harvest_ripe_bush_marks_year`
- `bush_ripens_in_local_summer_only`
- `harvested_bush_stays_unripe_until_next_year`
- `offline_inventory_spoils_on_rejoin`
- `unloaded_drops_spoil_on_load`
- `creative_mode_no_damage_no_hunger`
- `world_json_format_6`

worldgen：
- `bushes_and_mushrooms_deterministic_and_placed`

client：
- `vitals_bars_hidden_in_creative`
- `death_screen_releases_cursor`
- `freshness_bar_colors`

### 9.2 截图验收

1. 生存模式 HUD：生命、饱食度两条状态条，加上快捷栏。
2. 水下的氧气条。
3. 死亡画面。
4. 林地边缘的成熟蓝莓丛和未成熟蓝莓丛。
5. 林下的牛肝菌。
6. 背包里不同新鲜度的食物条，以及一堆腐烂物。

### 9.3 验收标准

- `cargo fmt --check`、`cargo clippy --workspace --tests --examples --benches -- -Dwarnings`、`cargo test --workspace` 全部通过，没有警告。
- 模块级自由函数只允许 `main`，以及已注明理由的纯数学函数。
- core 和 worldgen 不依赖 Bevy。
- 截图都经过人工查看。
- README 补充以下说明：生命体征、死亡惩罚配置、进食、腐烂、采集，以及 `world.json` 格式 6。
