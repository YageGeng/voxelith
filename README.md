# Voxelith

[English](README.en.md)

Voxelith 是用 Rust 和 Bevy 构建的体素游戏。单人世界按种子生成，昼夜、四季和天气随游戏时间变化。你可以徒步穿过丘陵和森林，游过湖泊，挖开土层寻找不同的岩石，也可以飞行和自由搭建。

客户端在独立线程启动内置服务端。服务端生成地形、校验移动和编辑、保存世界，并通过进程内协议 v49 同步区块、石坯和黏土坯、砧上的金属、模具里的金属液和木桶里的东西、告示牌的文字、背包、箱子、掉落物、动物、生命体征、火塘、锻炉、块炼炉、渗碳炉、窑和蜂窝窑、转动的机器。客户端负责输入、碰撞和渲染，先显示背包操作和挖掘进度，收到服务端确认后才显示方块变化。

## 运行

在仓库根目录使用 Rust stable 运行，需要可用的图形桌面和显卡驱动。游戏使用系统字体，显示中文需要安装支持中文的字体，例如 Noto Sans CJK SC。在 Linux 上编译还需要 `pkg-config` 和 ALSA 的开发文件，Debian 和 Ubuntu 上是 `libasound2-dev`，Fedora 上是 `alsa-lib-devel`，Arch 上是 `alsa-lib`。

```sh
cargo run --release -p voxelith-client
```

在主菜单点击“单人游戏”，世界列表按最后游玩时间从新到旧排列。

- **新建**时可以填写名字和种子，种子留空就随机生成。选择生存或创造模式、死亡时掉落或保留物品，选择[开局季节](#开局季节)（默认夏末）、[地图、淘洗和矿藏的规则](#地图淘洗矿藏和探矿的规则)，设置一天时长（10–120 分钟，默认 48 分钟）和每月天数（3–30 天，默认 9 天），点击“创建并进入”开始游戏。
- **进入**已有世界时，双击世界名，或选中后点击“进入”。使用同一玩家名会恢复上次保存的位置和背包。准备期间显示“正在进入世界…”，按 Esc 或点击“取消”回到世界列表。
- **重命名**只改显示名称，存档目录不变。**删除**需要确认，确认后会删除整个世界目录，无法撤销。标为“无法读取”的世界只能删除。

游戏中按 Esc 打开暂停菜单，窗口失去焦点也会自动暂停。单人世界会停止计时，火塘、掉落物和自动保存也会暂停。点击“继续游戏”或再按 Esc 恢复。选择“保存并退出到主菜单”，等“正在保存…”消失后就会回到世界列表。

### 命令行参数

例如，直接创建或打开指定目录中的世界，可以运行以下命令。

```sh
cargo run --release -p voxelith-client -- --world saves/demo --seed 1
```

| 参数 | 默认值 | 用途 |
| --- | --- | --- |
| `--data-dir <DIR>` | 系统数据目录下的 `voxelith/` | 指定[存档和设置](#存档)的根目录 |
| `--world <DIR>` | 不指定，显示主菜单 | 跳过菜单，直接创建或打开指定路径，保存退出后回到主菜单的世界列表 |
| `--seed <i64>` | `0` | 仅用于通过 `--world` 创建新世界。已有世界沿用存档中的种子 |
| `--season <SEASON>` | `late-summer` | 仅用于通过 `--world` 创建新世界。`late-summer` 是夏末，`spring` 是春季，见[开局季节](#开局季节)。已有世界沿用存档中的开局季节 |
| `--name <NAME>` | `Player` | 选择玩家存档，1 到 32 个英文字母、数字、下划线或连字符，不分大小写，其他名字会被拒绝 |
| `--view-radius <N>` | 使用设置中的视距 | 仅本次运行覆盖进入世界时的水平视距，内置服务端限制在 1–16 列，命令行值不写回设置 |
| `--content <DIR>` | 仓库的 `assets/content` | 指定包含各内容包的目录 |

### 设置

从主菜单或暂停菜单打开“设置”。视距和界面缩放在松开滑块后生效，其他设置即时生效。点击“完成”或按 Esc 会保存到数据目录的 `settings.json`，并返回打开设置的菜单。按 F11 切换全屏时会立即保存。

| 设置 | 范围 | 默认值 |
| --- | --- | --- |
| 视距 | 2–16 列，每列宽 32 格 | 8 列 |
| 视野角 | 30°–110° | 70° |
| 亮度 | 0%–100% | 50% |
| 全屏 | 开（无边框） / 关（窗口） | 关 |
| 垂直同步 | 开 / 关 | 关 |
| 界面缩放 | 75%–200%，每次调整 25 个百分点 | 100% |
| 语言 | 跟随系统 / English / 简体中文，点击切换到下一种 | 跟随系统 |
| 鼠标灵敏度 | 10%–200% | 100% |
| 音量 | 0%–100%，0 不播放声音 | 80% |
| 反转 Y 轴 | 开 / 关 | 关 |
| 情境提示 | 开 / 关 | 开 |

小地图开没开着也记在这里，按 N 切换。

右下角的**情境提示**一次只显示一条，说明眼下可以做的事：放石坯、敲石坯、编篮子、生火过夜、给火搭屋顶、用储物罐保鲜。做过一次就不再出现。学会了哪些记在 `settings.json`，换一个世界也不用重学。点击“重置提示”可以从头再看。提示只在生存模式出现。

窗口放不下完整的创造模式背包时，游戏会临时缩小整个界面，包括菜单和快捷栏。滑块和保存的缩放值仍是你选的比例。放大窗口或切换到全屏后，空间足够时会自动恢复。

跟随系统时，游戏按 `LC_ALL`、`LC_MESSAGES`、`LANG` 环境变量选择语言，没有对应翻译就显示英文。本文引用的界面文字以简体中文为准。

### 翻译

文字分两处保存，文件名都是 `<语言代码>.json`，例如 `zh_cn.json`：

- `assets/lang/`：游戏本体的界面文字。编译进程序，修改后要重新编译。
- `assets/content/<包>/lang/`：该内容包的方块和物品名。启动时读取，修改后重启即可。

添加新语言不用改代码：新建一个内容包（一个目录，内含 `{"id": "包名"}` 的 `pack.json`），把上面两处 `en_us.json` 的内容合并翻译到它的 `lang/<语言代码>.json`，`language.name` 填这种语言自己的名字，重启后就能在设置中选择。缺少的文字会显示英文。

### 方块变体

内容包的 `blocks/*.json` 可以用顶层字段 `variants` 在一个文件里定义多个方块。例如在[彩色陶瓦](assets/content/base/blocks/terracotta-colors.json)中，`code` 是 `terracotta-{variant}`，贴图是 `block/terracotta_{variant}`。展开到 `red` 时，方块代码和掉落物都变成 `terracotta-red`，贴图变成 `block/terracotta_red`。

各种样子不止名字不同时，`variants` 改写成对象：键是名称，值列出要换掉的字段，例如[亚麻](assets/content/base/blocks/crop-flax.json)的 `"2": {"shape.plant[4]": 7}`。字段写完整路径，方括号里是从 0 数起的位置，写到最后一个的下一位就是添加。没列出的字段照模板。

再加一个列表 `rocks`，就按每种岩石各展开一遍，`code` 和其他字段里用 `{rock}` 代表岩石的名字，例如[自然铜](assets/content/base/blocks/ore-native-copper.json)有 8 种样子、3 种岩石，一共 24 个方块。

包编号、`code` 和内容文件的文件名都只能用小写英文字母、数字、下划线和连字符。内容目录里只能有 `.json` 文件，`worldgen/` 只认自己的九个文件，其中 `ruins.json`、`settlements.json`、`ores.json` 和 `caves.json` 可以没有，拼错的目录和文件名会报错，以点开头的文件不算。

`variants` 不能是空的，名称不能重复，每个名称由一个或多个小写英文字母、数字或连字符组成。`variants` 和 `code` 中的 `{variant}` 必须同时出现。加载器先按方块定义校验整个文件，再逐个替换原文中直接写出的 `{variant}` 并重新校验。除了上面说的路径，字段名都要照原样写，不能包含占位符。展开后的代码与已有方块重名会报错。物品文件也能写 `variants`，没有 `rocks`，例如[自然铜矿块](assets/content/base/items/chunk-native-copper.json)。配方和语言文件不支持变体，每种方块和物品的译名要单独填写。

非流体方块的 `"render": "translucent"` 使用单面相乘着色，写法见[彩色玻璃](assets/content/base/blocks/glass-colors.json)。`"fluid": true` 的方块自动进入流体层，水仍使用双面半透明混合。

### 方块文件的分组

大多数字段直接写在方块文件的顶层。只有少数方块才用的字段分成四组，每组是一个嵌套的对象，用不到就不写：

| 分组 | 字段 |
| --- | --- |
| `plant` | `cut_into`、`regrows`、`berry`、`picked_into`、`tips` |
| `container` | `slots`、`spoilage`、`sections`、`carried` |
| `state` | `facing`、`upright`、`partner`、`toggles`、`connects`、`arms`、`ends`、`fills`、`furniture`、`bedding` |
| `craft` | `work`、`fires_into`、`fires_at`、`worked`、`soil`、`fertility`、`anvil`、`barrel`、`duct`、`bellows`、`conveys` |

生坯写 `craft.fires_into`，坑窑和蜂窝窑都能烧；再写 `craft.fires_at` 就是至少要多少度，只有蜂窝窑烧得了。实心方块在顶层写 `pace`，是在上面走路快几倍，见[路面](assets/content/base/blocks/pavement.json)。

不是植物却会自己变样的方块，在顶层写 `becomes`，字段和 `plant.regrows` 一样，见[发酵中的堆肥箱](assets/content/base/blocks/compost-bin-full.json)。

例如[门](assets/content/base/blocks/door.json)写 `"state": {"facing": true, "toggles": "door-open"}`。这些字段写在顶层会报错。下文用 `state.facing` 表示 `state` 里的 `facing`，加载时的错误信息也这样写。

新增方块时，客户端默认按方块模型生成 [3D 物品图标](docs/superpowers/specs/2026-12-22-item-icons-design.md)。可以像[火把](assets/content/base/blocks/torch.json)那样用 `item_texture` 指定平面图标。手持和掉落时仍显示方块本身的形状。

独立物品的 `texture` 指定平面图标。在 `items/*.json` 里一起写入 `model` 和 `textures` 即可定义手持、掉落和火塘烤架共用的模型，格式与方块的 `shape` 和 `textures` 相同。物品的 `model.boxes` 至少要有一个盒子。没有模型时，手持和掉落的样子由平面图标挤成 2 像素（1/16 格）厚。物品和方块的 `grip` 默认是 `palm`，物品放在掌上。[石斧](assets/content/base/items/stone-axe.json)等带柄物品使用 `handle`，握点位于柄的中轴线上，高度为 3/16 格，工作端朝模型的 +Y 方向。物品写上 `places` 后，右键会放下另一个方块，物品自己的样子不变，例如[石头](assets/content/base/items/stone.json)。

物品在手里、地上和烤架上一样大。带柄的物品是模型原大的 0.9 倍，方块的最长边是 0.3 格，其他物品是 0.45 格。物品和方块都可以用 `display_size` 改：一个数是最长边，三个数是三条边，单位是格，从 0.05 到 2。`display_scale` 里的 `held`、`dropped` 和 `resting` 再分别微调手持、掉落和烤架上的大小，从 0.25 到 4，默认是 1。弓不能写这两个字段，它总是模型原大的 0.9 倍。弓和鱼竿比一格长，超出的部分用 `cards` 画。烤炉里放不下的食物会缩小一点。

### 打制图样

`knapping/*.json` 每个文件定义一种能从石坯里敲出来的形状，写法见[石斧头](assets/content/base/knapping/stone-axe-head.json)。`pattern` 是 10 行、每行 10 个字符，`#` 留下，`.` 敲掉，第一行朝北。`#` 必须靠边连成一整块，只碰到角不算。`output` 是做出的物品，同一种石坯不能有两个图样做出同一种物品。`blank` 是石坯方块，它的定义要写上 `"craft": {"work": "knapping"}` 和 `"no_item": true`，形状固定而且不透明，不能再写 `shape` 和 `render`，见[石坯](assets/content/base/blocks/stone-blank.json)。带 `hammerstone` 标签的物品都能用来敲。

### 黏土图样

`clayforming/*.json` 每个文件定义一种能用黏土捏出来的形状，写法见[生花盆](assets/content/base/clayforming/flowerpot.json)。`layers` 从最下面一层写起，总共 1–16 层。每层的 `rows` 是一幅方形图样，`#` 有黏土，`.` 没有，边长是 2–16 之间的偶数，摆在方块正中，第一行朝北。写上 `repeat` 就把这一层重复几遍。从第二层起，靠边相连的每一片都至少要有一格压在下面那层上。`output` 是做出的物品，每 25 格用一块黏土。`blank` 是黏土坯方块，它的定义要写上 `"craft": {"work": "clay"}` 和 `"no_item": true`，再用占不满整格的 `boxes` 画出还没选形状时的样子，见[黏土坯](assets/content/base/blocks/clay-lump.json)。带 `clay` 标签的物品都能用来捏。

做出的方块写上 `"shape": {"pattern": "flowerpot"}`，外形就直接取自这份图样，见[生花盆方块](assets/content/base/blocks/flowerpot-raw.json)。碰撞和准星使用它的外包盒。改了图样以后，旧存档里捏到一半的坯按新图样算。

### 坑窑的盖料

[`kilns/pit.json`](assets/content/base/kilns/pit.json) 定义坑窑怎么盖、烧多久，全部内容包合起来只能有一份这样的文件。`stages` 按顺序列出每一步：`item` 是材料，`count` 是一次要放的数量，不能超过一堆，`block` 是盖好后显示的方块。最后一步可以用 `tag` 代替 `item`，带这个标签的物品都能用。前面几步不能用工具和食物，因为拆窑时还回来的是新的一份。`lit` 是燃烧时的方块，`hours` 是要烧的游戏小时数。这些方块都要写上 `"no_item": true`，各不相同，也不能用任何物品的 `places` 放出来。生坯方块用 `craft.fires_into` 写明烧成哪种方块，见[生储物罐](assets/content/base/blocks/storage-vessel-raw.json)。

### 火塘、烤炉、火把和陶锅

[`hearths/fire.json`](assets/content/base/hearths/fire.json) 写明各种火用哪些方块和物品、烧多久，全部内容包合起来只能有一份这样的文件。时间都是游戏小时，方块不能重复。没有这份文件就不能进入世界。

| 字段 | 含义 |
| --- | --- |
| `pit`、`oven` | 火塘和烤炉。`cold`、`lit` 是没点着和点着的方块，`batch` 最多放几件食物，`cook_hours` 烤多久，燃料按火塘烧多少小时计。只有烤炉能写 `fuel_rate`（一小时烧掉多少燃料，不写是 1）和 `preheat_hours`（要先热多久）。`degrees` 是火有多热，100 到 3000 之间，只用来告诉玩家熔不熔得了金属。点着的方块不能写 `state`，也不能是物品能直接放下的 |
| `fuel_hours` | 火塘和烤炉最多存多少燃料 |
| `ash` | 每烧 `hours` 小时留下一份 `item`，最多留 `most` 份，不超过 255 |
| `torch` | `lit`、`spent` 是点着和燃尽的火把，方块和物品同名。`hours` 是能烧多久，`stick` 是能在火上点成火把的物品 |
| `lamp` | 油灯，写法和火把一样，没有 `stick`。`rainproof` 写 `true` 就不怕雨 |
| `forge` | 锻炉。`cold`、`lit` 同上，`batch` 最多放几块锭，`fuel_hours` 最多存多少小时的炭。炉温由炭决定 |
| `bloomery` | 块炼炉。`cold`、`lit` 同上，`chimney` 是要放在它顶上的方块，`batch` 一炉最多几个铁块，`hours` 烧多久，`needs` 燃料至少要多热，`degrees` 是铁块出炉时多热 |
| `retort` | 渗碳炉。`cold`、`lit` 是炉排，`casket` 是上面的石棺，`door` 是能开的两格高的门的下半，`walls` 是各档砖，每档写每炉破损的机会 `breaks` 和烧裂以后的样子 `cracked`，`seal` 封口，`carbon` 是能渗碳的物品标签。`charges` 最多四种料：`input` 和 `output` 是一批进多少、出多少，`carbon` 每批要几份炭，`hours` 闷多久，`wear` 伤墙的倍数，`glows` 是出来时还烫。`batch` 一次最多几块，`fuel_hours` 最多存多少小时的煤，`draft` 是同一块煤比锻炉里耐烧几倍，`needs` 和 `degrees` 同上 |
| `dome` | 蜂窝窑。`cold`、`lit` 是窑膛，`door`、`walls`、`fuel_hours` 和 `draft` 同上，能和渗碳炉用同样的门和砖，`hours` 是一窑烧多久 |
| `charcoal` | 炭窑。`piles` 是从少到多的柴火堆，`lit` 是烧着的，`firewood` 是柴火，`item` 是烧出来的木炭 |
| `pot` | `filled` 是能放上火塘的一锅水，`empty` 是空锅，怎么打水写在[液体](#液体和木桶)里。一锅要煮 `hours` 小时，从第二份起每份再加 `portion_hours` |
| `pot.brine` | `pot` 是一锅海水，煮 `hours` 小时后剩下 `count` 份 `salt` |

`oven`、`lamp`、`forge`、`charcoal`、`bloomery`、`retort`、`dome`、`pot`、`pot.brine` 和 `ash.item` 可以不写，不写就没有这样东西。物品写上 `coal` 就能进锻炉和块炼炉：`hours` 是在锻炉里烧几小时，`burns` 是坩埚能热到多少度，`rests` 是锭和锻件能到多少度，`blown` 是鼓着风时，见[木炭](assets/content/base/items/charcoal.json)。

### 金属、模具和锻打

| 目录 | 一个文件写什么 |
| --- | --- |
| `metals/` | 一种金属，见[铜](assets/content/base/metals/copper.json)。`ingot`、`bits`、`billet` 是锭、碎块和锻件，`melts` 是熔点，`anvil` 是要几级的砧，也是要几级的锤子，从 1 起，而且要真有这么硬的砧。`smelts` 列出能放进坩埚的东西和每件的单位数，一块锭是 100 单位。坩埚熔不了的金属写 `bloom`：`item` 是炼出来的铁块，`ores` 是能放进块炼炉的东西，每件算一块碎块，见[铁](assets/content/base/metals/iron.json)。不写 `ores`，毛坯就只能从渗碳炉里出来，见[钢](assets/content/base/metals/steel.json)。带 `hardens` 标签的工具头能淬火。不能锻打的金属不写 `billet` 和 `anvil`，见[锡](assets/content/base/metals/tin.json)。合金写 `alloy`，列出两到四种纯金属，每种最少和最多占百分之几，见[锡青铜](assets/content/base/metals/tin-bronze.json)。`spoils` 只有一种金属能写：配比不对的都变成它，它再熔时只当写着的那种金属算，见[劣质青铜](assets/content/base/metals/poor-bronze.json)。内容包里有两种以上金属时，必须有一种写 `spoils`，每种碎块的单位数也必须一样 |
| `casting/` | 一种模具，见[镐头](assets/content/base/casting/pickaxe.json)。`mould` 是模具方块，型腔就是它的[黏土图样](#黏土图样)里被黏土围住的空格，每一层单独看，通到边缘的不算。`outputs` 按金属写成品，`units` 是要多少单位（1 到 10000），`uses` 是能浇几次 |
| `smithing/` | 一种能锻打的形状，见[斧头](assets/content/base/smithing/axe-head.json)。`outputs` 按金属写成品。`layers` 从下往上最多 3 层，每层 8 行、每行 16 个字符，`#` 是要有金属的地方。不能悬空，要连成一块。`ingots` 是要几块锭，1 到 6，不写是 1，每块锭有 42 个体素。形状要用得上最后一块锭，不然加载报错。见[铁砧上半](assets/content/base/smithing/anvil-top.json)。`count` 是打出几件，不写是 1。`helve` 写 `true`，动力锤也能打，要正好用完一块锭，见[板](assets/content/base/smithing/plate.json) |
| `traders/` | 一种商人，见[矿石商人](assets/content/base/traders/ore.json)。`posts` 是他站的方块，那种方块要写 `state.furniture` 为 `trader`，能朝四个方向，有上半格；`skin` 是整张皮肤，`holds` 是手里拿的，`coin` 是当钱用的物品，要能叠 50 个以上，不会坏也不磨损，`purse` 是一周开始时最少和最多带多少钱。`knows` 是他给人指什么路，不写是最近的村子 `village`，写 `cellar` 就是附近一座带地下室的遗迹，有几座时每次来换一座。`sells` 和 `buys` 各有 `all` 和每周露面的样数 `shown`（最多 9），`all` 至少有这么多样，最多 64 样，一种物品只能写一次。每一样写 `item`、一份几个 `count`、一份多少钱 `price`、一周最少和最多几份 `lots`，以及抽中的权重 `weight`。卖的东西里只能锻打的工具写 `quality` 为 `forged`，`buys` 里不能写，什么品质都收。价钱每周在标价上下约两成里变，取整数。站在同一种方块上的几种商人按每 7 天一换轮流来 |

坩埚是写了 `crucible` 的物品，见[坩埚](assets/content/base/items/crucible.json)。带 `tongs` 标签的物品放在副手能夹烫的东西。方块写 `craft.anvil` 就是砧，数字是等级，它的形状要有一块长 16、宽 8、高不超过 13 的平顶。能转方向的方块写 `craft.bellows` 就是风箱，`puff` 是压一下吹几分钟，`lungs` 是最多攒几分钟，见[小风箱](assets/content/base/blocks/small-bellows.json)。

### 朝向、成对、开合和连接

有朝向、能开合或会互相连接的方块，每种样子都是一个独立的方块，由加载器从一个文件生成，写法见[门](assets/content/base/blocks/door.json)和[木栅栏](assets/content/base/blocks/fence-planks.json)。

| 字段 | 含义 |
| --- | --- |
| `state.facing` | 写 `true` 就按玩家面朝的方向放下。文件里写朝北的样子，东、南、西三种由加载器转动得到 |
| `state.upright` | 可选，竖着放时的样子，那个方块不能有物品和朝向，名字和物品沿用这个。写了它，方块就顺着点中的那一面放，见[木轴](assets/content/base/blocks/axle.json) |
| `state.partner` | 方块占两格，`block` 是另一半，`at` 是 `up`（上方）或 `front`（面朝的方向）。两半一起放下、一起消失 |
| `state.toggles` | 右键变成的另一种样子，对方也要写明变回来 |
| `state.connects`、`state.arms` | 同组的方块相邻时互相连接，也连接整面实心的方块。`arms` 是朝北伸出去的部分，不写就只让别人连过来。`ends` 反过来，是北边没有邻居时补上的部分 |
| `state.fills` | 水渠。写有水时变成的方块，见[水渠](assets/content/base/blocks/water-channel.json) |
| `"porous": true` | 透气也漏雨，挡在头顶不算屋顶，也封不住房间。能开合的方块只有一种样子透气时，判定房间一律按不透气的那种算，所以门的打开样子要写 |
| `state.furniture` | 写 `"bed"` 就能睡觉，也能当重生点。`state.partner` 必须在 `front`，另一半不用写 |
| `state.bedding` | 可选，写在床脚。躺在床里多保暖几度，见[毛毯床](assets/content/base/blocks/wool-bed.json) |
| `insulation` | 保温，0–1。按 F3 能看到所在房间的平均值，目前只用于显示 |
| `"cellar_wall": true` | 能当[地窖](#地窖和粮仓)的墙，只用在整格实心的泥土、石头和陶上 |
| `ground` | 天然的地面。`pasture` 是长草的泥土，圈里算牧草；`barren` 是沙和砾石，野生动物可以落脚，但是吃草的在这里长不肥。不写就是玩家的作品，例如夯土和耕地 |

只有朝北或没有连接的那种样子能有物品。背包里、掉落物和配方都用它。

### 工具加工、告示牌、脚手架、梯子、绳索和武器

除了最后三行，都写在方块文件里。写法见[低肥泥土](assets/content/base/blocks/soil-low.json)、[告示牌](assets/content/base/blocks/sign.json)、[脚手架](assets/content/base/blocks/scaffold.json)和[石矛](assets/content/base/items/stone-spear.json)。

| 字段 | 含义 |
| --- | --- |
| `craft.worked` | 拿着某类工具右键会变成什么方块，例如 `{"hoe": "farmland-low", "hammer": "rammed-earth"}`。每次消耗工具 1 点耐久 |
| `state.furniture` | 写 `"sign"` 就能在上面写字。必须同时写 `"facing": true`。一个方块不能既是床又是告示牌 |
| `"climbable": true` | 人在里面不会下落，可以上下爬，也能站在顶上。必须同时写 `"solid": false` |
| `"support": "stack"` | 立在完整的顶面或同一种方块上。拿着它右键这一列的任何一段，新的一段加在最上面。失去支撑时，上面的全部掉落 |
| `"support": "wall"` | 贴着背后的墙，墙是一整面实心的侧面，关着的门也算。必须同时写 `"facing": true`。见[梯子](assets/content/base/blocks/ladder.json) |
| `"support": "hang"` | 挂在实心的底面、同一种方块下面，或者贴着墙。拿着它右键这一列，新的一段接在最下面，一列最多 32 段。见[绳索](assets/content/base/blocks/rope-hanging.json) |
| `"support": {"above": [...]}` | 挂在实心的底面或列出的方块下面。见[钟乳石](assets/content/base/blocks/stalactite.json) |
| `"ore_trace": true` | 第一次捡到时，提示在地图上打“矿”路标 |
| `weapon` | 武器的伤害，例如 `{"stab": 3.0, "throw": 5.0, "level": 1}`。`stab` 是刺，`throw` 是投，都必须大于 0。`level` 是攻击等级，比护甲高时更容易穿透。三个都要写。物品必须同时有 `tool`，因为武器会磨损 |
| `sword` | 不能投的武器，例如 `{"stab": 4.0, "reach": 3.0, "seconds": 0.5, "level": 3}`，`seconds` 是两下之间最短的间隔 |
| `crushes` | 一块砸出什么、几个，例如 `{"item": "copper-nugget", "count": 3}`。砸矿的配方和砸矿台都从这里读，见[加工](#加工) |
| `contains` | 新做一件用多少碎块，例如 `{"item": "copper-bits", "count": 20}`。在砧上修一次要四分之一，凿子拆开得七成 |
| `tool.sweep` | 锄头一次翻几格，或镰刀割的方块边长，写 1、3 或 5 |

`craft.worked` 的键和物品的 `tool.kind` 用同一组名称。加工前后必须是两种不同的方块，都是实心的整格，不能有朝向、另一半、开合、支撑要求、容器、花盆土面，也不能是坯。上面的东西在新方块上待不住时不能加工，草这类能被直接替换的除外。

告示牌的字总是画在同一个位置。在朝北的样子里，它在南面，X 从 1 到 15，Y 从 6.5 到 14.5，紧贴 Z = 9 的平面，单位是 1/16 格。加载时不检查牌面，自己做的牌面要对准这个位置。

`tool.kind` 还可以写 `hoe`、`hammer`、`spear`、`sword`、`saw`、`chisel`、`sickle`、`shears` 和 `prospector`。配方里的 `tool` 旁边可以写 `tier`，要求工具至少是几级。它们不能写在方块的 `tool` 里。探矿镐挖得动写着 `pickaxe` 的方块，镰刀割得动写着 `knife` 的。

### 浆果和插条

浆果丛的绿色方块用 `plant.berry` 写明一种浆果的全部规则，见[野草莓丛](assets/content/base/blocks/berry-bush-strawberry.json)：`ripe` 是结果时的方块，`fruit` 和 `count` 是采到什么、几个，`months` 是北半球成熟的月份，`habitat` 是适宜的年均温和最低降雨。世界生成、季节变化和插条都读这一处。结果的方块用 `plant.picked_into` 指回绿色的方块。

插条用 `plant.regrows` 写明 `days` 天以后长成什么，气候不合适时变成 `withers_into`，见[西印度樱桃插条](assets/content/base/blocks/acerola-cutting.json)。

### 作物和耕地

实心的方块写上 `"craft": {"fertility": "low"}` 就是耕地，可以是 `poor`、`low`、`medium` 或 `high`，决定作物长得多快、收多少，见[低肥耕地](assets/content/base/blocks/farmland-low.json)。

`crops/*.json` 每个文件定义一种作物，见[胡萝卜](assets/content/base/crops/carrot.json)。

| 字段 | 含义 |
| --- | --- |
| `days` | 水肥和气温都合适时，从播种到成熟的游戏天数，不能少于 0.24 |
| `temperature` | 还能生长的最低和最高气温。离边缘不到 5 °C 时减速，超出 10 °C 会受伤 |
| `stages` | 从苗到成熟的 6 个方块。它们的 `support` 只能是耕地，掉落写在各自的 `drops` 里 |
| `dead` | 可选。枯死后的方块，默认是 `base:crop-dead`。几种作物可以共用，但它不能是哪种作物的某个阶段 |
| `seed` | 种子。这个物品要用 `places` 放下第一个阶段。种子的数量不受肥力影响 |
| `needs` | 可选。一茬在普通土上用掉多少养分，例如 `{"nitrogen": 25}`，负数表示还给土里。可写 `nitrogen`、`phosphorus` 和 `potassium`，最多 100 |
| `wild` | 可选。`ripe` 和 `young` 是野生的成熟株和幼苗，`days` 是各持续几天，默认是 `[9, 6]` |

这些方块都是没有对应物品的植物。同一个方块不能属于两种作物。野生作物长在哪里写在 [`worldgen/vegetation.json`](assets/content/base/worldgen/vegetation.json) 的花丛里，`max_rain` 是可选的降雨上限。

物品写上 `fertilizer` 就能撒在耕地上，见[堆肥](assets/content/base/items/compost.json)和[草木灰](assets/content/base/items/ash.json)。`feed` 是慢慢放出来的氮、磷、钾，`ash` 是把钾的上限抬高多少。

### 动物和陷阱

`animals/*.json` 每个文件定义一种动物，见[鹿](assets/content/base/animals/deer.json)。

| 字段 | 含义 |
| --- | --- |
| `health`、`size`、`speed` | 生命、成年个体的宽和高、走和跑每秒几格 |
| `sight` | 能看见几格外正面走来的人 |
| `herd`、`spacing`、`chance` | 一群几头。每个边长 `spacing` 列的方格最多有一群，有的几率是 `chance` |
| `habitat`、`forest` | 年均温的范围和降雨的下限，森林覆盖的范围 |
| `mature_days` | 几天长大 |
| `yields` | 屠宰得到的东西，按成年、满体重算。`only` 写 `male` 或 `female` 就只有这个性别才有 |
| `night_vision` | 可选。写 `true` 时夜里看得和白天一样远 |
| `predator` | 可选。写了就是会咬人的猛兽，字段见下表 |
| `fights_back` | 可选，要有 `predator`。写 `true` 时挨打会还手，不写就逃 |
| `shuns_fire` | 可选。离火多少格以内不敢进 |
| `carnivore` | 可选。写 `true` 就不吃草 |
| `eats_bait` | 可选。写 `true` 就会去吃陷阱里的诱饵 |
| `light` | 可选。写 `true` 就踩不塌落穴盖 |
| `carried_seconds` | 可选。写了就能从陷阱里抱起来，数字是挣脱要几秒 |
| `eats_crops` | 可选。写 `true` 就会啃庄稼 |
| `husbandry` | 可选。写了就能养，字段见下表 |
| `model` | `models/` 下的模型，见[鹿的模型](assets/content/base/models/animal/deer.json)。部件、动作和贴图的写法见[狩猎设计](docs/superpowers/specs/2026-12-26-hunting-design.md)第 9.2 节 |
| `sounds` | 每种叫声用 `sounds/` 下的哪几个 `.ogg`，随机挑一个。可写 `idle`、`alarm`、`hurt`、`death`、`growl` 和 `howl`。用单声道的文件才听得出方向 |

`predator` 里写猛兽怎么咬人，见[狼](assets/content/base/animals/wolf.json)和[熊](assets/content/base/animals/bear.json)。

| 字段 | 含义 |
| --- | --- |
| `damage`、`level`、`seconds` | 一口的伤害，牙的攻击等级（狼 2，熊 4），两口的间隔 |
| `patience` | 多少秒咬不到人就放弃 |
| `rests` | 放弃以后几小时不再出猎 |
| `habit` | 习性，下面两种选一种。距离都按格算，时间按秒算 |
| `habit.prowl` | 夜里成群出猎：在 `searches` 格内找人，`company` 格内有同伴的人不算，先在 `ring` 格外绕圈 `stalks` 秒，离得最近的一只也落后 `follows` 格以上就放弃 |
| `habit.territory` | 独自守着地盘，不分昼夜：`warns` 格内警告，等 `waits` 秒，近到 `charges` 格就冲，追到 `follows` 格为止。写上 `sleeps` 冬天就睡觉 |

被它咬死的人看到的话写在内容包的语言文件里，键是 `death.` 加上包名和物种，例如 `death.base.wolf`。不写就只显示物种的名字。

`husbandry` 里写养在圈里的规则，见[牛](assets/content/base/animals/cow.json)和[鸡](assets/content/base/animals/chicken.json)。

| 字段 | 含义 |
| --- | --- |
| `feeds` | 吃食槽里的哪几类：`hay`（干草）、`mash`（谷物、根菜） |
| `appetite` | 成年的每天吃几份。1 份干草是 1 份，1 份谷物是 4 份 |
| `grazes` | 可选。写 `true` 时，12 月到 2 月以外在草地上只吃一半 |
| `breeds_after` | 母的吃够几份才怀胎 |
| `gestation_days`、`litter`、`nursing_days` | 妊娠或孵化几天、每胎几只、带幼崽几天 |
| `milk` | 可选。`vessel` 是空容器，`filled` 是装满以后的物品，`count` 是平均一次装几个 |
| `laying` | 可选。`item` 是蛋，`hours` 是平均几小时一枚。写了就要在窝里孵，不再怀胎 |
| `wool` | 可选。剪下来的 `item`，`count` 是野外最差的和养得最好的各得几份，`days` 是平均几天长回来，见[羊](assets/content/base/animals/sheep.json) |
| `kick` | 可选。野生的挤奶或剪毛时踢一下的伤害 |
| `led` | 可选。写 `true` 就能用绳子牵 |
| `cub_seconds` | 幼崽在怀里待几秒后挣脱 |

`stables/*.json` 把方块从空到满连起来，见[装干草的食槽](assets/content/base/stables/hay.json)。`holds` 是 `hay`、`mash`、`water`、`eggs` 或 `dung`，`levels` 按顺序列出方块，粪便只有一个。`portions` 是一层够吃几份，`hay`、`mash` 和 `water` 必须写。同一个空食槽可以是几种食槽的开头。怎么往里装、怎么取出来，写在[加工](#加工)里。

`traps/*.json` 把方块连成陷阱：`empty`、`baited` 和 `shut` 是空着、放了饵和关上的样子，`hours` 是困多久，`breaks` 写 `true` 表示挣脱后陷阱就没了，见[芦苇篮陷阱](assets/content/base/traps/basket.json)。只写 `cover` 的文件是[落穴盖](assets/content/base/traps/pit.json)。一个方块只能属于一种陷阱。带 `bait` 标签的物品能当饵。

`bees/` 里的文件写明蜂箱的三种样子（`empty`、`settled`、`full`）、野蜂窝 `wild`、花的标签 `flower_tag` 和替人挨蜇的 `decoy`，见[蜂箱](assets/content/base/bees/skep.json)。带这个标签的方块都算花，开花的作物把标签写在开花的那个阶段。`reach` 是找花和找邻居的水平和上下距离，`decoy_reach` 是稻草人管多远，`swarm_days` 和 `honey_days` 是花刚够时分群和攒满蜜的天数，`sting` 是蜇一次的伤害。所有内容包合起来最多一个。`worldgen/trees.json` 的 `nests` 写明多少树上有野蜂窝、在什么气候里。

物品写上 `angling` 就是[鱼竿](assets/content/base/items/fishing-rod.json)，工具的种类写 `rod`。`seconds` 是鱼满、饵的速度为 1 时平均等几秒。`fish` 写小、中、大三种鱼各是什么物品，所有鱼竿必须写得一样，`bare` 是空钩的速度和三种鱼的份数。`junk` 写钓上杂物的机会和各种杂物的份数。`float` 是浮漂的模型。能当饵的物品写 `bait`，字段和 `bare` 一样，例如[谷粒](assets/content/base/items/grain.json)。

物品写上 `bow` 就是弓，见[简易弓](assets/content/base/items/simple-bow.json)。`arrows` 是箭的标签，`damage`、`speed` 和 `spread` 各写刚拉开和拉满时的数值，`level` 是箭的攻击等级（简易弓 2），`seconds` 是拉满要几秒，`drawn` 是从松到满的手持模型。

### 加工

`processing/*.json` 每个文件写一件能对着方块做的事，见[磨面](assets/content/base/processing/flour-grain.json)和[取堆肥](assets/content/base/processing/compost-take.json)。

| 字段 | 含义 |
| --- | --- |
| `station` | 对着哪种方块做 |
| `chain` | 代替 `station` 和 `becomes`：列出一串方块，每做一次就变成下一个，见[装食槽](assets/content/base/processing/trough-hay.json) |
| `input`、`seconds` | 手里要有的一批材料，和按住多少秒，0.1–60。两个都不写，就是空手单击取出来 |
| `outputs` | 得到的物品，可以没有。液体流进工位正下方敞开的木桶，一次只能有一种，加起来不超过一桶 |
| `becomes` | 可选，做完以后方块变成什么。空手取的时候必须写 |
| `tool` | 可选。另一只手要拿的工具，写法和配方里一样，例如 `{"tool": "hammer", "tier": 2}`，每批磨 1 点耐久。配方和加工台都一样：至少要有一种工具符合，能叠放的东西（例如绳子）不能当工具 |
| `crushes` | 可选。写 `true` 时，产物是原料自己的 `crushes`，每次一块，见[砸矿](assets/content/base/processing/crush-ore.json)。配方也能写，这时不写 `output`，见[合成格里砸矿](assets/content/base/recipes/crush-ore.json)。配方写 `salvages` 时，给写着 `contains` 的每样东西各出一个配方，旁边只写一件工具，一样写着 `contains` 的东西都没有时会报错，见[拆解](assets/content/base/recipes/salvage.json)。配方写 `coats` 时，`ingredients` 的第一样是一组工具头，第二样是泥，见[裹泥](assets/content/base/recipes/clay-coat.json)。配方也能写 `variants`，占位符要出现在产物里 |
| `exposed` | 可选。写 `true` 时，隔着墙够不着，比如食槽和鸡窝 |

同一种方块上，两件事不能收同一种材料。要等几天的步骤，写在变成的那个方块的 `becomes` 里，见[发酵中的堆肥箱](assets/content/base/blocks/compost-bin-full.json)。

配方可以写 `byproduct`，和成品一起给，见[脱粒](assets/content/base/recipes/threshing.json)。食物做成的食物，按最不新鲜的那份材料折算，不会变新鲜。

### 液体和木桶

实心方块写 `craft.barrel` 就是木桶，数字是装几升，最多 50，这种方块不能再有别的用途，也不能和邻居连接。`craft.duct` 是液体能走的方块：`gutter` 横着走，`pipe` 往下走，`tap` 和 `open-tap` 是关着和开着的龙头，面朝它的木桶。`craft.conveys` 写 `hopper` 是漏斗，要有不分区的 `container`；写 `chute` 是溜槽，要有朝向，不能有容器。

一种液体就是一种带 `liquid` 标签的物品，一件是一升，`max_stack` 至少 50，图标就是液面。它写了 `food` 就会坏，坏了只能变成另一种液体。`liquids/*.json` 写它怎么装，见[淡水](assets/content/base/liquids/water.json)：`liquid` 是那种物品，`source` 可选，是能打出它的方块，一种方块只出一种液体，`waters` 说明它能浇地，`vessels` 列出每种容器空着和装满时的物品，以及装几升。同一种容器装什么都是同样多升。

`steeping/*.json` 每个文件写一样桶里做的东西，见[皮革](assets/content/base/steeping/leather.json)：`liquid` 和 `goods` 是一份要几升液体和几份东西，`goods` 可以不写，`hours` 是封多久，不写就是当场化开，`output` 是得到什么。产物是液体时，升数要和用掉的一样，而且整桶都会变。同一种液体里，两个文件不能要同样的东西。

### 传动件和机器

`power/*.json` 每个文件写一种会转的部件，见[木轴](assets/content/base/power/axle.json)、[四帆风车](assets/content/base/power/windmill-rotor-4.json)和[动力石磨](assets/content/base/power/millstone.json)。

| 字段 | 含义 |
| --- | --- |
| `blocks` | 哪些方块是这种部件。能转朝向的方块只写一次，四个方向都算 |
| `part` | `axle`、`bearing`、`bevel`、`large-gear`、`pinion`、`clutch`、`clutch-open`、`brake`、`brake-set`、`storm-brake`、`storm-brake-set`、`gearbox`、`freewheel`、`freewheel-loose`、`flywheel`、`pulley`、`windmill`、`water-wheel` 或 `machine`。怎么相连由程序定 |
| `shaft` | 可选，轴从哪里伸出来：`front`（面朝的方向，没有朝向就是上面）、`up` 或 `side`（左右两侧） |
| `loss` | 可选，经过这里损失几成力，小于 0.5。齿轮只在咬合时损失 |
| `limit` | 可选，最多扛多少扭矩，单位 N·m |
| `next` | 变成哪个方块：变速箱的下一挡、动力锤凸轮的另一个位置、泵头出水的样子、自己会动的离合器和刹车的另一种样子。最后要绕回来 |
| `ratio` / `mass` | 只给 `gearbox`：正面转得是背面的几倍 / 只给 `flywheel`：多出几倍的惯性 |
| `scrap` | 可选，坏掉时掉什么，写了就不掉方块自己 |
| `slide` | 可选，曲柄带着上下走的 `model`，和离正中多远的 `reach`（像素）。`pair` 写 true，对面再站一个转了半圈的，一上一下 |
| `model` | 可选，里面会转的模型，变速箱只画北边一半，画成沿南北方向的轴。每个最多 400 张卡片，坐标 −64 到 80 |
| `water_wheel` | 只给 `water-wheel`：水从上面来和从下面来时各几千瓦（`over_kw`、`under_kw`），`rated_rpm` 转/分。`stream` 是从渠尾落下来的水的模型 |
| `wears` | 可选，过几天（`days`）没人照看变成哪个方块（`into`）。要是同一种部件的另一种样子，朝向一样多。变回来的办法写在 `processing/` 里 |
| `snows` | 可选，积了雪是哪个方块，天暖自己变回来 |
| `windmill` | 只给 `windmill`：`sails` 几面帆，`sail_kw` 每面在额定风速和转速下几千瓦，`rated_wind` 米/秒，`rated_rpm` 转/分 |
| `machine` | 只给 `machine`：`kw`、`rated_rpm`、`least_rpm`，`labor` 是 `grind`（磨）、`saw`（锯）、`crush`（粉碎）、`press`（榨）、`weave`（织）、`hammer`（锤）、`blow`（吹面朝的锻炉）或 `lift`（泵的一节），决定声音和手册目标。`blow` 和 `lift` 不写别的，泵头出水的样子写 `pours`。前五种写 `station` 和 `pace`：`station` 是手工做同样事情的方块（也可以是它自己），机器只做那里不用另一只手、也不改变方块的活，写了 `tool` 就等于自己带着那件工具，`pace` 是额定转速下比手快几倍。方块要有分成两组的 `container`，上排放料，下排出成品。锤子写 `tier`（对付得了要几级砧的金属）和 `cams`（每圈砸几下），可选的 `phase` 是凸轮提前几成行程，它砸面朝的那一格砧上的铁块，另要一个 `arm` |
| `arm` | 只给锤子：落下时的长柄和锤头，画成朝北的样子，限制和 `model` 一样 |

`straps/*.json` 写能挂在带轮上的物品，见[皮带](assets/content/base/straps/leather-belt.json)：`item`，`loss` 损失几成，`limit` 最多传多少 N·m，`slips` 是过载时打滑还是断开，可选的 `wears` 写挂满几天（`days`）变成哪种旧的（`into`），`strand` 和 `ring` 是一格长的直段和绕在轮上的一圈两个模型。皮带打滑时的烟写在竖着的带轮方块的 `particles` 里。

### 木盘和破罐

物品写上 `pan` 就是空的木盘：`seconds` 是一段多久，`satiety` 是每段耗的饱食度，`loads` 写每种料装成哪种满盘，见[木盘](assets/content/base/items/wooden-pan.json)。写上 `panful` 就是满盘：`stretches` 是段数，`leaves` 是淘完剩下的空盘，`finds` 是每段里每样东西的几率，见[装着砾石的木盘](assets/content/base/items/wooden-pan-gravel.json)。

方块写上 `loot`，打碎时按权重抽出几样，抽过的不再抽，见[破罐](assets/content/base/blocks/cracked-vessel.json)。`draws` 是最少和最多抽几样，最多 4，`entries` 最多 16 条。`drops` 则是每一行各自碰运气。

### 遗迹的图样

[`worldgen/ruins.json`](assets/content/base/worldgen/ruins.json) 决定遗迹的疏密和样子。`spacing` 是每多少格最多一处，`chance` 是这一处真的有的几率。`spacing` 最多 12288，图样最多 256 个，每个最多 64 层。`plans` 里每个图样有权重 `weight` 和几层字符图，字符的意思写在图例里：当地的岩石、风化砖、两者混砌、破罐、水、挖空的地下室（`hollow`），或者指定一种方块。指定的方块要能放在岩石上，不能是液体，也不能是门那样成对的；埋在地里的那几层只能用岩石、风化砖、水、挖空的格子和整格的实心方块，下面是墙的那一格也能放罐子和家具。加一种遗迹只要加一个图样。写错时启动就会报出是哪一层的哪一格。

### 营地和聚落的图样

[`worldgen/settlements.json`](assets/content/base/worldgen/settlements.json) 决定还有人住的地方。`houses` 里是房子，也是一层层的字符图，但是整座房子在同一个高度上：`.` 保留原来的地，空格清空，别的字符在图例里写成 `block` 和它在没转过的房子里的朝向 `facing`。`buried` 是埋在地里的层数，最上面那层就是地板，地势低的地方用 `foundation` 垫起来。门和床的两半都要画。`kinds` 是聚落的种类：`spacing` 是每多少格最多一处，`chance` 是真的有的几率，`tries` 是一个格子里最多看几个地方，`known` 表示商人会指路。`lots` 是每座房子的位置 `at`、转几个直角 `turn`，`optional` 的地不平就不盖。写在前面的种类先选地方，后面的离它至少 96 格。`spacing` 最多 12288，房子最多 64 座，种类最多 256 种，每种最多 64 块地。

### 岩层、矿和洞穴

[`worldgen/rockstrata.json`](assets/content/base/worldgen/rockstrata.json) 从上往下（`top_down`）和从下往上（`bottom_up`）铺岩层，剩下的是 `base_rock`。一层的厚度是噪声（0 到 1）乘 `amplitude` 再加 `offset`，不到 2 格就没有，每一类岩石加起来不超过 `groups` 里的厚度。`offset` 写成很大的负数，这一层就只在少数地方出现，流到地面的玄武岩和安山岩就是这样来的。

[`worldgen/ores.json`](assets/content/base/worldgen/ores.json) 写明每种矿：

| 字段 | 含义 |
| --- | --- |
| `code`、`block` | 名字，以及矿石方块代码的开头。矿田的位置只跟名字有关，加一种矿不会挪动别的矿 |
| `hosts` | 能长在哪些岩石里，以及每种岩石里最高的品位：`poor`、`medium`、`rich`、`bountiful` |
| `grades`、`deepening` | 四档品位的比例，以及越深品位越好的程度（0 到 1） |
| `patch`、`cover` | 矿田的大小（格）和占整个世界的比例 |
| `stones` | 地面上的含矿小石 |
| `floor` | 可选。矿体紧下面的岩石变成什么，例如煤层下的耐火黏土层 |
| `lodes` | 单独成矿的几种方式。`place` 是贴着地表的 `outcrop`、地面以下几格的 `shallow`、海平面以下几格的 `sea_level`、任意深度的 `any`；`shape` 是圆盘 `disc`（半径）或石英脉那样的 `vein`（长度）；`height` 是厚度，`fill` 是里面矿的比例。每个边长 `spacing`（最多 12288）的方格最多一处，`chance` 是矿田中心的几率。一种矿最多写 16 条 |
| `silent` | 可选。写 `true` 时，探矿镐的密度读不出它。只要有一种矿体的深度是 `any`，就必须写 `true` |
| `massive` | 可选。写 `true` 时没有带晶体的方块，不用另写一份。`hosts` 写成列表、不分品位的矿才用得上 |
| `child` | 长在另一种矿里：`of` 是哪一种，`depth` 是深度，`chance` 和 `fill` 同上 |

列表里靠前的矿先放，洞穴的通道也先通到靠前的矿。`crystals` 是结晶矿的比例。除了 `outcrop`，矿体都按 `Generator::ore_density` 的读数掷骰，这个函数是矿田唯一的公式。

[`worldgen/caves.json`](assets/content/base/worldgen/caves.json) 决定洞穴：每个边长 `spacing` 列的方格最多一个系统，`chance` 是几率，`shafts` 是竖井口的比例，`halls` 是洞厅的数量，`depth` 是最深多少格，`water` 是有地下水的比例，`dens` 是住着狼或熊的比例。`dripstone` 写明每种岩石的钟乳石有多密，`crust` 是地上的硝石壳。

以下命令统计一批世界里的矿和洞穴，`--out` 画出洞穴的俯视图和剖面图：

```sh
cargo run --release -p voxelith-worldgen --example ores -- --seeds 100
cargo run --release -p voxelith-worldgen --example caves -- --seed 8 --radius 700 --out caves
```

### 容器和花盆

方块写上 `"container": {"slots": 12, "spoilage": 0.5}` 就能存放物品，见[储物罐](assets/content/base/blocks/storage-vessel.json)。`slots` 是 3 的倍数时排成三行，最多 27；是 2 的倍数时排成两行，最多 18。标题用方块的名字。`spoilage` 是里面食物的腐烂倍数，默认是 1。它和气温、地窖等倍率相乘，最低算 0.05，所以写 0 也只是最慢，不是永不腐烂。写上 `"sections": ["grain-store", "seed-store"]`，两排格子就各收一种标签的物品，必须正好是两排，见[粮仓](assets/content/base/blocks/granary.json)，不能和下面的 `carried` 同时用。在 `container` 里再写上 `"carried": true`，玩家就能把它连同里面的东西背在身上，见[手提篮](assets/content/base/blocks/basket.json)。这样的方块最多 18 格，并且要有对应的物品。

方块写上 `"craft": {"soil": 6}` 就成了花盆，数值是土面的高度，单位是像素，见[花盆](assets/content/base/blocks/flowerpot.json)。带 `potted` 标签的植物都能插进去，见[蕨](assets/content/base/blocks/fern.json)。这种植物必须是单格的陆生植物，用立体模型，有对应的物品，自己不发光。它们插在盆里、拿在手里和掉在地上时，都会收拢成小小的一束。

雪层和湖冰的方块要写上 `"buries": true`，才能把植物盖在里面，也因此不能是容器，见[湖冰](assets/content/base/blocks/lake-ice.json)。世界生成用到的雪层和湖冰都必须有这个字段。

### 食物和餐食

物品写上 `food` 就能吃，见[胡萝卜](assets/content/base/items/carrot.json)和[谷粒](assets/content/base/items/grain.json)。

| 字段 | 含义 |
| --- | --- |
| `satiety` | 新鲜时直接吃恢复的饱食度。餐食和写了 `cook_only` 的不写，别的都要写 |
| `category` | 营养类别：`protein`、`vegetable`、`grain`、`fruit` 或 `dairy`。只有餐食不写 |
| `stew` | 做成餐食后每份提供的饱食度。不写就不能做餐食，这时只有写了 `boils_into` 的还能入锅煮干 |
| `cook_only` | 写 `true` 就不能直接吃 |
| `fresh_hours`、`rot_hours` | 20 °C 下的保鲜期和变质期，单位是游戏小时 |
| `rots_into` | 烂掉以后变成的物品。餐食写它的容器，吃完和馊掉后都还回来 |
| `sickness` | 生吃会不会中毒，例如 `{"chance": 0.5, "hours": 2}`，见[生肉](assets/content/base/items/raw-meat.json) |
| `keeps` | 这个物品自己的腐烂倍数，默认是 1，和容器的倍率相乘，见[密封陶罐](assets/content/base/items/crock-sealed.json) |
| `leaves` | 吃完还回来的空容器，见[一碗奶](assets/content/base/items/milk-bowl.json)。这样的食物不能入锅，餐食不用写它 |
| `opens_into` | 吃第一口就变成的餐食，它不能再是密封的，吃完要还同一种容器。`keeps` 小于 1 的餐食必须写它 |

食物之外还有几个字段写在物品上：`cooks_into` 是在火塘或烤炉里烤成什么，`bakes_into` 是只在烤炉里烤成什么，`boils_into` 是在水里单独煮干后剩下什么，见[甜菜](assets/content/base/items/beet.json)。`seasoning` 是调味料，每份加这么多饱食度，不算任何类别，见[油](assets/content/base/items/oil.json)。

盛餐食的容器写 `holds`，例如 `{"meal": "crock-meal", "portions": 4}`，见[陶罐](assets/content/base/items/crock.json)。

`meals/*.json` 每个文件定义一种餐食，见[粥](assets/content/base/meals/porridge.json)。`base` 是前两格的两个类别，不分先后，`extras` 是后两格可以放的类别，`output` 是盛出来的物品。`seasonings` 列出后两格还收哪些调味料，每一项是物品名，或者写 `{"tag": "fat"}` 收下带这个标签的所有调味料。每种调味料至少要有一种餐食收，否则加载时报错。写了 `requires`，就要有那种调味料才做得成，见[果酱](assets/content/base/meals/jam.json)。`preserve` 是用陶罐盛的时候换成的物品，它的 `rots_into` 必须是写了 `holds` 的容器，这样吃完能拿回来。餐食只能这样做出来，配方、加工、烤和煮干都不能产出它。`base` 相同的两种餐食，`requires` 必须不同。餐食物品的饱食度和营养由食材决定，名字是 `meal.<包>.<编号>`，里面的 `{items}` 换成食材。食材用在菜名里的短名是 `ingredient.<包>.<编号>`，不写就用物品名。

### 衣物

物品写上 `garment` 就能穿，见[亚麻上衣](assets/content/base/items/flax-shirt.json)。`slot` 是 `upper`（上装）或 `lower`（下装），`warmth` 是崭新时保暖几度，`hours` 是能穿几个游戏小时，`texture` 是盖在人物皮肤上的贴图。修补用普通的无序配方，把同一件衣服写进材料和 `carries`，见[修补亚麻上衣](assets/content/base/recipes/flax-shirt-mending.json)。

`slot` 写 `lining`（里层）、`mail`（链层）或 `plate`（板层）就是护甲，见[木甲](assets/content/base/items/wooden-armor.json)。它不写 `hours`，改写 `blows`（能挨几下）和 `armor`：`flat` 是每次先减几点，`share` 是剩下的再减几成，`level` 是护甲等级。攻击每高一级，`share` 少四分之一，最少剩四分之一；挨一下至少 0.5 点。`slows` 和 `hunger` 可以不写，是走路慢几成和多饿几成，`sways` 是射箭多散开几度，`needs` 是里面要垫几层，见[铁板甲](assets/content/base/items/iron-plate-armor.json)和[铜鳞甲](assets/content/base/items/copper-scale-armor.json)。护甲也能写 `warmth`，再写 `"soaks": true` 就是淋湿了不暖，见[棉甲](assets/content/base/items/gambeson.json)。带 `metal-armor` 标签的护甲才算进 `armor` 目标。衣物写 `"dyeable": true` 就能染，颜料写 `dye`，配方写 `"dyes": true`，见[染衣服](assets/content/base/recipes/dyeing.json)。盾是 `kind` 为 `shield` 的工具，另写 `shield`：`lowered` 和 `raised` 是垂着和蹲下时各挡几点，见[木盾](assets/content/base/items/wooden-shield.json)。

### 人物的动作

`motions/` 里一个文件是人物的一个动作，见[走路](assets/content/base/motions/walk.json)和[拉弓](assets/content/base/motions/draw-bow.json)。`when` 写明什么时候播放，条件全部满足就播放，几个动作可以同时播放：`layer` 高的盖住低的，但只盖它提到的关节，所以拉弓时腿照样走路。`seconds`、`stride` 和 `follows` 三选一，分别按时间、按走过的格数、按动作的进度推进。`tracks` 是每个关节的关键帧，角度单位是度，偏移的单位和骨骼文件一样，是 0.045 格。只写右侧 `_r` 的关节再加 `twin`，左侧会自动镜像。

关节的名字见[人物的骨骼](assets/content/base/models/traveler.json)，全部字段和信号见[人模动作设计第 4 节](docs/superpowers/specs/2026-12-29-figure-motion-design.md#4-动作文件)。后面的内容包可以用同名文件替换动作，也可以增加新的。动作只影响画面，两端可以不同。文件写错时启动就会报出文件名和字段。

### 手册的指南

手册的物品页自动生成，指南写在 `handbook/*.json` 里，例如[第一天](assets/content/base/handbook/first-day.json)。

| 字段 | 含义 |
| --- | --- |
| `code`、`order` | 编号，和在列表里的先后 |
| `icon`、`image` | 列表里的物品图标，和可选的插图 |
| `about` | 讲到的物品和方块。`{"tag": "roasted"}` 表示带这个标签的所有物品 |
| `goals` | 可选的目标。`obtain` 列出要得到过的东西，`feat` 是 `fire`（点着火塘或烤炉，坑窑不算）、`roof`（天黑时头顶有屋顶）、`sleep`（睡到天亮）、`preserve`（把食物存进保存得更久的容器）、`sow`（播种）、`harvest`（收获自己种的庄稼）、`meal`（吃下一顿餐食）、`cellar`（往地窖里的容器存食物）、`dress`（穿上衣服）、`feed`（施肥）、`rotate`（在用过的地上种不缺养分的作物）、`ambush`（偷袭）、`butcher`（屠宰）、`capture`（从陷阱里抱起动物）、`lead`（用绳子牵动物）、`birth`（圈里生下幼崽时在附近）、`milk`（挤奶）、`block`（用盾挡下一击）、`pan`（淘完一段）、`mark`（打一个路标）、`forge`（锻出一件）、`char`（打开有木炭的窑）、`cast`（从模具取出一件）、`alloy`（浇出配比正确的合金）、`mend`（在砧上修好一件）、`anvil`（放下一座 3 级砧）、`armor`（穿上金属甲）、`prospect`（采满三个样本）、`probe`（用节点找到矿）或 `grind`（离自己磨粉的机器 64 格以内）、`saw`（离锯木的机器 64 格以内）、`smelt`（点着块炼炉）、`bloom`（取出铁块）、`refine`（亲手把铁块打成锭）、`helve`（离打出铁锭的动力锤 64 格以内）、`blow`（给点着的锻炉鼓风）、`seal`（打开做好的木桶）、`flow`（液体自己流进木桶时，离它 16 格以内）、`belt`（挂上皮带或铁链）、`crush`（64 格内有粉碎机自己砸好一批）、`bake`（从石棺里取出一炉）、`steel`（打出一块钢锭，动力锤打的也算）、`quench`（淬火没裂）、`workshop`（同一套传动上两种机器一起干活时，离它 64 格以内）、`wheel`、`press`、`draft`、`pump`（水车转着、机器榨出一批、机械风箱吹着锻炉、泵抬上水时，离它 64 格以内）、`tend`（上油、补帆、扫雪、换皮带或者清淤）、`haul`（漏斗送出东西时，离它 16 格以内）、`weave`（机器织出一批时，离它 64 格以内）、`kiln`（蜂窝窑烧好一窑时，离它 64 格以内）、`glass`（收了玻璃底下的庄稼）、`plate`（三层护甲都穿着，最外面是金属板甲）、`coal`（从岩石里挖出煤）、`trade`（和商人成交） |
| `diagnosis` | 可选，写 `true` 时这一篇开头列出附近那套传动眼下的毛病，对着有毛病的传动按手册键也翻到它 |
| `table` | 可选，列出要比较的存放方式，自动算出每种食物能放几天，见[保存计算表](assets/content/base/handbook/keeping.json) |

标题、正文和目标写在内容包的 `lang/*.json` 里，键名是 `guide.<包>.<编号>.title`、`.text` 和 `.goal.<目标编号>`。正文里以 `# ` 开头的行是小标题。数值不要直接写进正文，用 `{bolete.satiety}`、`{kiln.hours}`、`{key.use}` 这样的占位，游戏会填上当前的数据和键位。全部写法见 [`GuideWriter`](crates/voxelith-core/src/content/handbook/text.rs)。

基础包的每个物品都必须有指南讲到，并且在生存模式里有来源，或者带 `creative` 标签。漏写物品、漏写译文时测试不会通过，提交前的 `handbook` 钩子会列出要补的文件。其他内容包有遗漏时只在日志里警告。

### 火焰和烟

方块用 `particles` 列出冒出的火焰、火星和烟，写法见[燃烧的坑窑](assets/content/base/blocks/kiln-lit.json)。最多 4 种，合起来同时不超过 200 个，按 `rate` 乘以最长的 `life` 计算。目前只有燃烧的火塘、坑窑和烤炉会把它们画出来。火塘上正在煮的陶锅也会冒汽，写在[装水的陶锅](assets/content/base/blocks/cooking-pot-water.json)里。

| 字段 | 含义 |
| --- | --- |
| `texture` | 必填。每一帧是边长 16、32 或 64 像素的正方形，最外一圈留透明。写成 `{"strip": "..."}` 的长条贴图在粒子的一生里播放一遍 |
| `box` | 冒出来的范围，单位是 1/16 格 |
| `rate`、`life` | 每秒冒出几个，最短和最长存在几秒 |
| `speed` | X、Y、Z 方向最慢和最快的初速度，单位是格/秒 |
| `size`、`colors` | 从出现到消失依次经过的宽度（格）和颜色（`#rrggbbaa`），各 1–8 个 |
| `accel`、`drag` | 持续的推力，每秒损失多少速度 |
| `sway`、`gather` | 同一处的火一起随气流摆动的强弱，往中间聚拢的强弱 |
| `turn` | 刚出现时最多向左右转多少度 |
| `add` | 0 像颜料一样盖住后面，1 只增加亮度 |
| `lit` | 写成 `true` 时像烟一样由周围的光照亮，不写就自己发光 |

### 植物与树

植物用 `"shape": {"plant": [...]}` 声明选中框，六个数字的单位是 1/16 格，再用 `models` 列出可以互换的模型，写法见[高草](assets/content/base/blocks/grass-tall.json)。模型放在内容包的 `models/` 目录，由带贴图的双面卡片组成，字段说明见[植被与树木设计](docs/superpowers/specs/2026-12-23-flora-design.md#21-文件)。整格方块写上 `models` 后会像[树叶](assets/content/base/blocks/leaves.json)一样显示成一簇簇小枝。

`water` 字段说明方块能否和水共用一格。`"holds"` 的方块水陆两用，例如[台阶](assets/content/base/blocks/slab-planks.json)。`"needs"` 的方块只能待在水里，例如[狐尾藻](assets/content/base/blocks/water-stems.json)。省略这个字段的方块放进水里时会把水挤掉。满格、发光、挂在上方方块下面（`above`）的方块不能写这个字段，绳子那样的 `hang` 可以。能逐格叠高的水草用 `plant.tips` 列出顶端的模型，数量与 `models` 相同。

`wind` 说明植物和树叶怎样随风摆动：`none` 不动，`weak` 是灌木和矮作物，`normal` 是草、花和谷物，`tall` 是芦苇这样的长茎，`leaves` 是原地抖动的树叶和藤蔓，`aquatic` 随水流摆动。省略时，陆地植物按 `normal`，树叶按 `leaves`，只能待在水里的植物按 `aquatic`，其他方块不动。写了不合适的值会报错。硬珊瑚写 `"wind": "none"`。各档的幅度见[风和物品尺寸设计](docs/superpowers/specs/2026-12-27-wind-display-design.md#31-内容字段)。

[`worldgen/vegetation.json`](assets/content/base/worldgen/vegetation.json) 的 `aquatic` 按水的种类列出水生植物，靠前的优先。`depth` 是湖底以上的水格数，0 表示与水面齐平的湖岸。`range` 是这种植物所在区域占的比例，`patch`、`cover` 和 `density` 决定区域内草丛的大小、比例和疏密。实心的水生方块（例如[礁墩](assets/content/base/blocks/reef-pedestal.json)）顶上会按同样的规则再选一种。湖底和海底的材料由 [`worldgen/blocklayers.json`](assets/content/base/worldgen/blocklayers.json) 的 `lakebed` 和 `oceanbed` 决定，`oceanbed.rocks` 是海底成片隆起的礁石，`height` 是最多高出几格。`oceanbed.reef` 是年均温 `min_temp` 以上代替礁石的珊瑚礁，`cover` 是它在大陆架外缘占的比例，`crest` 是礁顶以上至少留几格水。`scatter.shells` 列出散落在海滩和海底的贝壳，以及它们能落在哪些地面上。

同一个文件的 `deposits` 把成片的草地换成另一种地面，例如[黏土地](assets/content/base/blocks/clay-soil-grass.json)。`top` 换掉草皮，`block` 换掉下面的土，`thickness` 是两者合起来的层数。`max_rise` 是最多高出海平面几格，`min_temp` 和 `min_rain` 是年均温和降雨的下限，`patch` 和 `cover` 决定每片的大小和所占的比例。同一处符合几种时用靠前的一种。

`outcrops` 列出零星露出干旱地面的矿物，例如[岩盐](assets/content/base/blocks/rock-salt.json)和硼砂。`crust` 写 `true` 就铺成贴着地面的薄壳。`min_temp` 和 `max_rain` 是年均温的下限和降雨的上限，每个边长 `spacing` 的方格最多有一处，出现的几率是 `chance`，`size` 是一处最少和最多几块，不超过 8，薄壳不超过 4。

`camp` 列出哪些方块算黏土、哪些算芦苇。出生点附近一定有个地方，32 格以内有淡水、黏土、芦苇、食物和树这五样中的至少四样。

水的颜色由[色图](assets/content/base/colormaps/water.json)决定：`temperature_stops` 是湖水的颜色，`sea_stops` 是外海的颜色，两者按离海远近渐变。流体方块用 `fog` 指定水下雾的色图，不写就是白雾。流体贴图的透明度表示从正上方看时大约 6 格深的流体能挡住多少，完全不透明的贴图在任何深度都看不透。

树种和树形都写在 [`worldgen/trees.json`](assets/content/base/worldgen/trees.json) 里。修改高度、大枝或叶团的数值并重启，新生成的区块就会长出新的树。树高最多 96 格，两轮大枝至少相隔 0.25 格，太大或长不完的树加载时会报错。

## 操作

| 输入 | 动作 |
| --- | --- |
| 首次单击左键或右键 | 锁定光标，这次点击不会编辑方块 |
| Esc | 打开暂停菜单或继续游戏。背包或箱子打开时先关闭界面，在菜单中返回上一页 |
| F11 | 切换无边框全屏和窗口模式 |
| 移动鼠标 | 转动视角 |
| W、A、S、D | 前、左、后、右移动 |
| 按住 Ctrl / 空格 | 步行时冲刺 / 跳跃 |
| 水中按住空格 / Shift | 上浮，头露出水面为止 / 下潜。朝岸边移动时继续按住空格，可爬上一格高的岸 |
| 水中按住 Ctrl + W | 放平身体游泳，朝视线方向前进，到了岸边会自己上岸 |
| F | 切换飞行 |
| F3 | 显示 / 隐藏左上角的调试信息，默认隐藏 |
| F4 | 显示 / 隐藏所在房间的轮廓、漏风处和阳光泄漏处，默认隐藏。可通过 `toggle_rooms` 改键 |
| F5 | 依次切换第一人称、第三人称背后、第三人称正面，再回到第一人称。可通过 `toggle_perspective` 改键 |
| 飞行时按空格 / Shift | 上升 / 下降 |
| 在地上按住 Shift | 蹲下[潜行](#狩猎)，走得慢，不容易惊动动物 |
| 在脚手架里按空格 / Shift | 上升 / 下降，都不按就停在原处 |
| 数字键 1–9、0 / 滚轮 | 直接选择 / 循环切换快捷栏槽位，0 选第 10 格 |
| B | 把背着的手提篮连同里面的东西放到准星指的地方，可通过 `place_basket` 改键 |
| X | 互换当前快捷栏格与副手的物品，可通过 `swap_offhand` 改键 |
| R | 换锤子的[打法](#锻打)或探矿镐的[用法](#探矿)，可通过 `switch_mode` 改键 |
| 按住左键 | 挖掘准星指向的方块，松开或移开准星会中断挖掘。主手拿着石头对准石坯时改为[敲石坯](#打制石器)，拿着黏土对准黏土坯时改为[捏黏土](#捏制陶器)，拿着铜锤对准砧上的铜时改为[锻打](#锻打)。拿着镰刀割掉周围 3×3 的草。拿着石矛、面前没有方块挡着时改为[刺](#石锄石锤和石矛) |
| 右键 | 优先采摘成熟的浆果丛、打开箱子和储物罐、开关门和栅栏门、睡觉、在告示牌上写字，或者选择石坯和黏土坯的形状。其他情况先尝试主手，再尝试副手。按住右键可用弓钻点火、进食、投矛、拉弓、屠宰、放饵、浇注或挂铃铛 |
| Shift + 右键 | 跳过箱子、储物罐、门、床、告示牌、石坯和黏土坯，按平常的用手顺序操作，例如贴着箱子放置方块 |
| E | 打开或关闭背包，也可以关闭箱子和储物罐 |
| M | 打开或关闭[大地图](#地图和路标)，可通过 `open_map` 改键 |
| N | 显示或隐藏右上角的小地图，可通过 `toggle_minimap` 改键 |
| H | 打开或关闭[手册](#手册)。准星或鼠标指着东西时直接翻到它那一页，可通过 `open_handbook` 改键 |
| Q / Ctrl+Q | 从当前快捷栏槽位丢出一个物品 / 整组物品 |

主手是当前选中的快捷栏格。副手可以装任何物品，有物品时才在快捷栏左侧显示独立的一格。挖掘、挖掘造成的工具磨损、用石矛刺和在世界中按 Q 丢出物品都只用主手。

采摘、开箱、开关门、睡觉、写告示牌、石坯和黏土坯优先。其余右键操作先用主手依次判断火塘和坑窑的操作、往花盆里插花、翻地和夯土、放置方块、进食和投石矛，主手都用不上时才轮到有物品的副手。例如主手拿石斧，副手拿火把，对准合适的地面就能插火把。换成主手拿木板后，右键只会尝试放木板，即使放置失败也不会再插火把。只有空着的主手能从烤架取食物。

准星上有动物时，右键只对它起作用：屠宰、拴绳、挤奶、抚摸，也能吃手里的食物、投矛和拉弓。它身后的箱子、门和食槽都打不开，方块也放不下去，等它走开或者换个角度。比它更近的东西照常可用，例如它前面成熟的庄稼。长在它前面的草和没熟的庄稼不挡它。

刚切换快捷栏格子就按住右键时，主手会等服务端确认选格后再开始进食、点火或投石矛。等待期间松开原按键就会取消，副手无需等待选格确认。同一动作绑定多个按键时，只有发起动作的按键能结束这次长按。

### 自定义键位

上表是默认键位。要修改时，在[数据目录](#存档)里新建 `keymap.json`，只写想改的部分，重启游戏后生效。例如把丢出物品从 Q 改到 G，并让 C 只在飞行时下降：

```json
[
  {"context": "world", "bindings": {"q": null, "g": "drop"}},
  {"context": "world && flying", "bindings": {"c": "descend"}}
]
```

`context` 是生效条件，可以用 `!`、`&&`、`||` 和括号组合，省略时始终生效。`null` 表示取消绑定，只影响写出的这一个组合：上例里 `ctrl-q` 仍然丢出整叠。写错的条目会在日志里给出警告并被跳过。默认键位见 [`assets/keymap.json`](assets/keymap.json)，全部条件、动作和键名规则见[键位表设计](docs/superpowers/specs/2026-12-21-keymap-design.md)。

走 4.317 格/秒，跑 5.612 格/秒，潜行 1.295 格/秒，和 Minecraft 一样。

在水里站着走每秒 2.2 格。按住空格上浮，每秒 3 格，浮到头露出水面就停在那里踩水；按 Shift 以同样的速度下潜；都不按就慢慢下沉，最快每秒 2 格。水至少两格深时，按住疾跑往前走就会放平身体游泳，每秒 3.918 格，身体只有 0.6 格高，能钻一格高的水道。游泳时视线往哪边，人就往哪边，包括上下。在水面附近只要不低头超过 12 度，就会浮在水面上，眼睛露出水面，可以一直呼吸；低头或按 Shift 就潜下去。松开疾跑或前进、离开水，人就站起来；头顶太低站不起来时保持趴着，慢慢爬出来。游泳和疾跑一样费饱食度。水不会流动。准星可以穿过水面选中水里和水底的东西。

台阶、箱子、贝壳、散落的石头、梯子和绳子可以和水共用一格，放进去时水会留下，打掉后也还在。珊瑚只能待在水里，并且要放在礁石上。其他方块会把水挤掉，火塘、火把等别的需要支撑的方块不能放进水里，油灯放进去就成了空灯。挖掉水边或水底的方块后，如果上方是水，或者四周至少有两格是水，空出的这一格会补满水。补水不会继续向外扩散。

木板半砖和圆石半砖都占据方块的下半格。贴地行走时，遇到不超过 0.6 格的高差会自动跨上去，走上半砖或薄雪时不用跳。

准星指向 8 格内可选中的方块时会显示线框。选中半砖或积雪时，线框贴合实际高度。右键放置的方块会贴在命中面外侧，指向雪层或地面散落物时则直接替换，被换掉的石头、树枝或贝壳会掉出来。同一种方块不能替换自己。屏幕底部的 10 格快捷栏显示物品数量和工具耐久条，切换时会短暂显示槽位和物品名。

按 F3 可以查看帧率、脚部坐标、所在区块（[不显示坐标的世界](#地图淘洗矿藏和探矿的规则)里没有这两项）、区块列（Column）、距最近世界边界的格数（Border）、已加载区块数、当地天气和所在的房间。

房间的每边最多 14 格，四周、地面和屋顶都要封住。整格方块、玻璃、门和半砖的底面能封住，门开着关着都算，栅栏和栅栏门不能。[地窖](#地窖和粮仓)另有要求，每边最多 32 格。按 F4 时，红色虚线框和叉标出漏风的开口，黄色菱形标出照进阳光的窗。房间会影响[体温](#体温和衣物)，地窖会影响食物腐烂。

## 生存与创造

新世界默认为**生存模式**。放置方块会消耗物品，挖掘需要时间。开局可以去林地找交叠的树枝，去山坡或土层薄的地方找四块一组的石头。把准星对准其中一根树枝或一块石头，单击左键就能打散，每处掉落 1–2 个对应的物品。

靠近到 1.5 格内，有空位或能堆叠时会自动拾取掉落物。挖出的物品要等 0.5 秒才能拾取，主动丢出的物品要等 1.5 秒。普通掉落物在已加载的区块中累计停留 10 分钟后消失。合并后整堆按最新掉落的物品计算剩余时间。

快捷栏、背包、箱子、合成格和创造模式方块栏默认按方块的实际形状显示 3D 图标，用鼠标拿起时也一样。工具、食物、火把、燃尽的火把和火塘在界面中保留平面图标。手持物、地上的掉落物和火塘烤架上的食物都使用 3D 模型。没有模型的平面贴图和由卡片拼成的植物在手里、地上和烤架上都有 2 像素厚，从侧面看不会消失。同一件东西拿在手里和掉在地上一样大，半砖仍是半高，玻璃保留边框和滤色。

**创造模式**下，按 E 打开背包，右侧的方块栏按代码排列成 8 列网格。把指针移到方块栏上，滚轮每格滚动一行。一屏放不下时，右侧会出现滚动条。可以拖动滑块，或点击滑块上方或下方的轨道翻页。单击方块取一整组，再放进快捷栏。打开箱子时也能使用方块栏。

创造模式下放置方块、进食、施肥、添燃料、播种和加工都不消耗手里的东西，可以瞬间挖掉可破坏的方块，不产生掉落物，也不消耗工具耐久。投出的矛和射出的箭照样离手。手提篮和皮革背包例外：放下后背上就没有了，挖起来连同里面的东西回到背上，背上已有篮子时会掉在地上。玩家不会受伤，不消耗饱食度和氧气，快捷栏上方不显示状态条。切换模式的方法见[存档](#存档)。

### 手册

按 **H** 打开手册。准星对着方块，或者鼠标停在背包、箱子里的物品上时，直接翻到讲它的那一页，否则翻到第一天的目标。如果服务器缺少某篇指南讲到的东西，这一篇不会显示。再按 H、E 或 Esc 关闭。单人世界在看手册时暂停。

- **指南**有 90 篇，从第一天要做的事讲到种田、保存食物、过冬、加工、狩猎、养殖、养蜂、钓鱼、地图、淘洗、岩石、遗迹、商人、洞穴、探矿、采矿、木炭、铸造、锻打、铜工具、青铜、维修、水渠、风车、煤和耐火砖、块炼炉、打铁、动力锤、粉碎和耐火砖墙、渗碳炉和钢、淬火、变速箱和皮带、水车、螺旋泵、压榨机、铁轴和铁齿轮、漏斗、照看作坊、蜂窝窑、玻璃和温室、水泥和路面、颜料、动力织布机、木桶、制革和酿酒。《传动诊断》写着附近那套传动眼下哪里不对。《第二个春天》列着在这个时代站稳脚跟的标准，《找铜》讲下一个时代从哪里开始，《铜与青铜时代》列着这个时代的标准。第一天那一篇写明夏末和春季开局的差别。其中四十一篇列出目标，做到了自动打勾，没有期限，也没有奖励。《保存计算表》里有一张表，写着每种食物在箱子、粮仓、储物罐和地窖里各能放几天。
- **物品页**由游戏数据生成，写着怎么得到、能做什么和相关的指南。点击配方里的物品可以翻到它的页。
- 左上角的搜索框同时查标题和正文。所有内容从一开始就能看，不用解锁。再次打开手册时，上次的搜索和列表位置都还在。对着东西打开时翻到它的那一行，搜索里没有这一行就清空搜索。

### 多色建材

陶瓦、灰泥、织物和玻璃各有 16 种颜色，另有原色陶瓦和无色玻璃，共 66 种整格方块。生存模式里先烧陶瓦和玻璃、和灰泥、拼布块，再[染色](#颜料和染色)。陶瓦带细小颗粒，灰泥表面平整，织物有交错的经纬纹。织物不能当燃料。

隔着彩色玻璃看出去，景物会染上玻璃的颜色。多层玻璃的滤色相乘，从两侧看同一背景，叠色一致。无色玻璃只显示细边框和高光。玻璃让天空光通过，周围的光线不会染色，墙脚也不会因玻璃产生环境光遮蔽。

玻璃顶上能放火把，底面也能作为藤蔓的附着面。玻璃屋顶能挡雨，雪会积在屋顶上，屋内地面不会新增积雪。切回生存模式后，用镐挖陶瓦和灰泥更快，织物可徒手拆下，打碎玻璃没有掉落物。

### 生命、饱食度与氧气

生存模式下，快捷栏上方左侧的红条是生命值，满值 15 点，每 2.5 点有一道刻度。[营养](#营养)充足时上限更高，条的长度不变，多出来的部分在右端，颜色更亮，条的上方写着当前值和上限。右侧的橙条是饱食度，上限为 1500。视线没入水面时，生命条上方会多出一条蓝色的氧气条。

- **摔落**时，超过 3.5 格的部分每格扣 1 点生命。落进水里不会摔伤。
- 站在燃烧的火塘里或坑窑上会被**烧伤**，每秒扣 2 点生命。火把不会伤人。
- **潜水**时，氧气充足时可以在水下停留 20 秒，耗尽后每秒扣 1 点生命。视线露出水面后每秒恢复 5 点氧气，回满 20 点后蓝条消失。
- **饱食度**在线时每秒消耗 0.5 点，冲刺时每秒消耗 0.75 点。降到 0 后，每 5 秒扣 0.5 点生命。
- **自动回血**需要至少 300 点饱食度。受伤后每秒恢复 0.1 点生命，每恢复 1 点生命额外消耗 30 点饱食度。刚吃过[餐食](#陶锅和餐食)时不额外消耗。

生命值降到 0 后，画面会显示死因。点击“重生”回到[床](#干草床)上，没有床就回到世界出生点，生命值和氧气回满，饱食度恢复到 750，营养不变。如果在重生前退出，再次进入时仍会看到死亡画面。随身物品默认掉在死亡地点，也可以[设置死亡惩罚](#死亡惩罚)保留物品。

### 营养

食物分蛋白、蔬菜、谷物、水果和乳品五类，每类营养 0–100，新玩家从 0 开始。蛋白来自肉、蛋和大豆，乳品来自[挤奶](#养殖)。

- 每吃进 100 点饱食度，对应类别涨 40。[餐食](#陶锅和餐食)按每种食材分到各类。只算实际涨上去的饱食度，肚子快满时吃，营养也涨得少。
- 每类每个游戏日降 5。死亡不会降低营养。
- 每有一类达到 80，生命上限加 2.5 点，五类都够时是 27.5 点。降到 80 以下，上限跟着降，超出的生命会失去。

打开背包，右侧的五条是各类营养，刻度标在 80，下面写着当前的生命上限。

### 采集与进食

浆果丛长在林缘的草地和灰化土上，种类随气候变化。对准挂着果子的浆果丛单击右键，会掉落 2–4 颗浆果。采过的浆果丛会变回绿色，要等到下一年的成熟季才能再采。南半球的月份错开半年。

| 浆果 | 成熟月份（北半球） | 适宜的年均温 |
| --- | --- | --- |
| 野草莓 | 5–6 月 | 4–18 °C |
| 蓝莓 | 7–8 月 | −12–20 °C |
| 越橘 | 8–10 月 | −8–5 °C |
| 西印度樱桃 | 4–10 月 | 17 °C 以上 |

**插条**可以把浆果搬到营地。主手拿石刀挖掉一丛浆果，得到 2 根插条，这一丛就没了。把插条种在土上，准星对准它，快捷栏上方会写明这里的气候合不合适。合适的 10–14 个游戏日后长成浆果丛，到下一个成熟季才结果，不合适的会枯死。不用石刀挖，只有一半的概率掉落 1 根树枝。

在森林里，留意树冠下的泥土、草地和灰化土。牛肝菌有棕色的菌盖和浅色的粗菌柄。对准它单击左键，能采到 1 个，采完不会再长出来。

主手拿石刀割草，每株掉一份**干草**，两格高的草掉两份。不用刀割什么也不掉，最矮的草没有干草。干草用来[盖坑窑](#烧制陶器)。

主手拿石刀割芦苇或香蒲，每株得 1–2 根**芦苇杆**，打上半截和下半截都一样。不用刀割什么也不掉。割过的地方留下短短的茬，过 2–3 个游戏日长回原样，上方被方块占着时不长。芦苇杆用来编[手提篮和芦苇箱](#手提篮和芦苇箱)。

香蒲割完以后，再把地上的茬挖掉，能得到 1 个**香蒲根**，徒手就行，用铲子更快。根可以生吃，也可以[烤熟](#生火烤制与火把)。挖了根，这一株就没了。芦苇没有根。

蒲公英、虞美人、矢车菊、雏菊、帚石楠、兰花和蕨徒手就能采，打掉一株得到一株。可以种回地上，也可以[插进花盆](#储物罐和花盆)。两格高的花和大蕨采不到。

手持食物，**按住右键 1.5 秒**吃掉一个，对应手的格子上会显示进度环。松开右键或更换正在进食的手里的物品会中断进食。用主手进食时换格也会中断，用副手进食时可以切换主手。生存模式下饱食度已满时不能再吃。对准成熟的浆果丛会优先采摘，拿着牛肝菌对准有空位的火塘会优先上架。想吃手里的食物，可以把准星移向空中。

### 食物新鲜度

副手里的食物也会腐烂。快捷栏、副手格和背包里，食物下方的绿条表示新鲜。开始变质后，新鲜度条会逐渐缩短，由黄变红，能恢复的饱食度也按比例减少。变质期结束时，整组食物会变成同样数量的腐烂物，不能再吃。把鼠标移到背包里的食物上，可以查看按当前气温估算的剩余游戏小时数，按它所在的容器和地窖计算。

| 食物 | 类别 | 直接吃的饱食度 | 入锅每份的饱食度 | 20 °C 下的保鲜期 | 20 °C 下的变质期 |
| --- | --- | --- | --- | --- | --- |
| 野草莓 | 水果 | 80 | 120 | 72 游戏小时 | 48 游戏小时 |
| 越橘 | 水果 | 90 | 135 | 72 游戏小时 | 48 游戏小时 |
| 蓝莓 | 水果 | 100 | 150 | 72 游戏小时 | 48 游戏小时 |
| 西印度樱桃 | 水果 | 110 | 160 | 72 游戏小时 | 48 游戏小时 |
| 香蒲根 | 蔬菜 | 80 | 120 | 48 游戏小时 | 24 游戏小时 |
| 烤香蒲根 | 蔬菜 | 140 | 不能入锅 | 48 游戏小时 | 24 游戏小时 |
| 牛肝菌 | 蔬菜 | 120 | 160 | 48 游戏小时 | 48 游戏小时 |
| 烤牛肝菌 | 蔬菜 | 200 | 不能入锅 | 96 游戏小时 | 48 游戏小时 |
| 胡萝卜 | 蔬菜 | 100 | 150 | 120 游戏小时 | 48 游戏小时 |
| 谷粒 | 谷物 | 不能直接吃 | 120 | 480 游戏小时 | 120 游戏小时 |
| 亚麻籽 | 谷物 | 不能直接吃 | 120 | 480 游戏小时 | 120 游戏小时 |
| 玉米 | 谷物 | 不能直接吃 | 130 | 480 游戏小时 | 120 游戏小时 |
| 烤玉米 | 谷物 | 180 | 不能入锅 | 72 游戏小时 | 48 游戏小时 |
| 面粉 | 谷物 | 不能直接吃 | 120 | 240 游戏小时 | 96 游戏小时 |
| 面团 | 谷物 | 只能进烤炉 | 不能入锅 | 24 游戏小时 | 24 游戏小时 |
| 面包 | 谷物 | 300 | 不能入锅 | 96 游戏小时 | 72 游戏小时 |
| 大豆 | 蛋白 | 不能直接吃 | 140 | 480 游戏小时 | 120 游戏小时 |
| 土豆 | 蔬菜 | 不能直接吃 | 140 | 360 游戏小时 | 96 游戏小时 |
| 烤土豆 | 蔬菜 | 190 | 不能入锅 | 72 游戏小时 | 48 游戏小时 |
| 南瓜 | 蔬菜 | 不能直接吃 | 220 | 480 游戏小时 | 96 游戏小时 |
| 甜菜 | 蔬菜 | 60 | 130 | 240 游戏小时 | 72 游戏小时 |
| 腌菜 | 蔬菜 | 110 | 150 | 1296 游戏小时 | 240 游戏小时 |
| 盐腌肉 | 蛋白 | 160 | 200 | 2592 游戏小时 | 240 游戏小时 |
| [餐食](#陶锅和餐食) | 按食材 | 食材之和 | 不能入锅 | 72 游戏小时，果酱 120 | 48 游戏小时 |

气温越高，保鲜期和变质期越短。以 20 °C 为基准，0 °C 及以下的腐烂速度为 0.1 倍，40 °C 及以上为 2.5 倍，中间分段线性变化。随身食物按玩家所在地的气温计算，掉在地上的食物按掉落地点的气温计算。离开后再进入世界或加载区块时，会按那段时间里每个游戏小时的气温补算，和一直待在旁边结果一样。

放在容器里还能更久。几种倍率相乘，最慢是 0.05 倍：

| 放法 | 腐烂速度 |
| --- | --- |
| 随身、箱子、芦苇箱、手提篮 | 按气温 |
| 粮仓 | 再乘 0.75，只收谷粒和种子 |
| 储物罐 | 再乘 0.5 |
| [地窖](#地窖和粮仓)里 | 气温那一项最多算 0.25，外面更冷时按外面的 |
| 封好的[陶罐](#密封陶罐) | 再乘 0.1 |

### 背包与合成

按 E 打开背包，上方是 3×3 合成格和产出格，中间是 30 格背包，下方是快捷栏。产出格右侧是副手格，副手格下面是篮子槽，打开箱子时仍可在原位使用。背上[手提篮](#手提篮和芦苇箱)后，面板左侧多出 12 格，皮革背包是 18 格。背包和箱子界面使用同一套操作。

| 输入 | 动作 |
| --- | --- |
| 左键 / 右键 | 拿起或放下整组 / 拿起一半或放下一个。两种物品不同时互换 |
| 拿着物品按左键拖动 | 把物品平分到划过的格子，松开前显示每格分到的数量 |
| 拿着物品按右键拖动 | 每进入一格放一个 |
| 空手按左键拖动 | 收集划过的同种物品 |
| Shift + 左键，可拖动 | 在背包和快捷栏之间移动整组，篮子的格子也参与。打开箱子时，在箱子和随身物品之间移动 |
| 双击 | 收集同种物品，凑满一组 |
| Shift + 双击 | 移走同一区域里所有同种物品 |
| 滚轮 | 向下滚动送走一个，向上滚动拿回一个 |
| 1–9、0 | 把指向的格子与对应的快捷栏槽位互换。合成产出只能换进空格 |
| X | 把指向的格子与副手互换。合成产出只能换进空的副手 |
| Q / Ctrl + Q | 扔出指向格子里的一个 / 整组物品。指向合成产出时，两者都只合成并扔出一批 |
| 在面板外单击左键 / 右键 | 扔出手上的整组 / 一个物品 |

滚轮、数字键、X 和 Q 需要鼠标上没有拿着物品。副手格和普通格一样支持点击、拖动、双击收集和滚轮操作。Shift 点击副手格时，先补满同类物品，再找空格，两步都先查背包、再查快捷栏，最后查篮子。打开箱子时则只送往箱子。Shift 点击其他格子和自动拾取都不会往副手放入或补充物品。关闭界面时，鼠标上和合成格里的物品会收回背包、快捷栏和篮子，装不下的掉在脚边。

按配方摆好材料，点击产出格取出成品。配方可以整体平移，不能镜像。

### 打制石器

石器要亲手打出来。第一把工具最少需要 2 块石头和 1 根树枝。

1. 手拿石头，对着平整的地面单击右键，放下一块石坯，用掉一块石头。形状面板随即弹出，点选石斧头、石镐头、石铲头、石刀片、石锄头、石锤头或石矛头。
2. 主手再拿一块石头，对准石坯上橙色的格子单击左键，敲掉一格。按住左键每 0.3 秒敲一格，手里的石头不会消耗。
3. 灰色的格子要留下，敲不动。和它们断开的部分会整片脱落，所以沿着轮廓敲一圈最快，只要 20～28 下。
4. 橙色的格子全部去掉后，石器头进入敲最后一下的玩家的背包，装不下就掉在原地。
5. 在合成格里把石器头放在上面、一根树枝放在下面，合成工具。

准星对准石坯时，快捷栏上方显示还剩多少格。一格都没敲过时，可以对准石坯单击右键换一种形状。走开或退出世界后都能回来接着敲，别人也可以帮忙。换成别的东西或空手，按住左键半秒就能拆掉石坯，拿回一整块石头。石坯只能放在有完整顶面的方块上，不能放进水里。

### 捏制陶器

不太冷也不太干的低处草地上，草皮稀疏、露出一块块灰蓝色的地方就是黏土地，往下共 3 格厚。浅水的湖底也有。每格挖出 4 块黏土，徒手就能挖，用铲子更快。

1. 手拿黏土，对着平整的地面单击右键，放下一块黏土坯，用掉一块黏土。形状面板随即弹出，点选要做的生坯。
2. 黑色的细线框是这一层还缺的格子。主手拿着黏土，对准线框按住左键。每 0.1 秒抹一下，补上准星周围 3×3 格里缺的部分。图样以外抹不上去，所以不会捏错。
3. 一层抹满后，线框升到上一层，不用松手，绕着圈抹就行。花盆有 7 层，熟练时 5 秒左右。储物罐有 14 层，20 秒左右。
4. 每 25 格从主手扣一块黏土。连同放下的那块，一叠碗一共要 5 块，花盆 9 块，陶罐 10 块，陶锅 18 块，储物罐 24 块。
5. 最后一层抹满后，生坯进入抹最后一下的玩家的背包，装不下就掉在原地。

准星对准黏土坯时，快捷栏上方显示捏到第几层、这一层还差多少格。一下都没抹过时，可以对准黏土坯单击右键换一种形状。走开或退出世界后都能回来接着捏，别人也可以帮忙。换成别的东西或空手，按住左键半秒就能拆掉黏土坯，用掉的黏土全部拿回。黏土坯和石坯一样，只能放在有完整顶面的方块上，不能放进水里。

### 烧制陶器

生坯要埋在坑里烧 8 游戏小时，默认现实 16 分钟。准星对准生坯或坑窑时，快捷栏上方会写明接下来要什么。

1. 挖一个一格深的坑，底下和四面都要是完整的实心方块，用方块围起来也行。把生坯放进坑里。一个坑烧一件，相邻的两个坑要隔一格。
2. 对准它单击右键，依次盖上 8 份[干草](#采集与进食)、8 根树枝和 4 根原木。每一步都要一次给够。原木不分树种，但要在同一堆里。
3. 拿着点燃的火把单击右键，或者手持弓钻按住右键 3 秒，把坑窑点燃。火把不会消耗。
4. 烧好以后盖料烧光，坑里剩下成品，徒手就能取出来。

雨会浇灭露天的坑窑，已经烧过的时间保留，重新点燃后接着烧。头顶有遮挡就不怕雨，雪也浇不灭。离开以后照常计时。

没点火时拆掉坑窑，盖上的材料全部掉出来。点过火以后材料就没有了。两种情况下生坯都留在坑里，可以重新盖料。

### 储物罐和花盆

储物罐有 12 格，像箱子一样单击右键打开，各种操作也和箱子相同。里面的食物腐烂速度减半，适合存放浆果。箱子格数多，但不能保鲜。

手拿一株花或蕨，对着空花盆单击右键就能插进去，两只手都可以。一个花盆只能插一株，要换就先挖掉花盆。

徒手就能挖起储物罐和花盆。底下的方块被挖掉时，它们会掉落。无论哪种情况，罐子里的物品和盆里的花都会一起掉出来。

### 地窖和粮仓

**地窖**是一间封死的屋子，里面的容器坏得慢。四面、地面和屋顶都要是泥土、岩石、圆石、砖、夯土这类土石和陶，木板、茅草和玻璃不行。门开着关着都算。不能有阳光照进来，从敞开的门照进来的不算。每边最多 32 格。往山坡里挖一间小屋、装一扇门就够了。

- 地窖里气温那一项最多算 0.25 倍。外面比这还冷时，按外面的算，所以冬天放进地窖也不吃亏。
- 一扇门不影响。每多一扇门加 0.05，最多到 0.5。
- 准星对准容器，快捷栏上方写着是不是地窖和现在的腐烂倍率。不算地窖时，写明是哪里漏风、哪里有阳光，或者哪一面是什么方块，以及它的坐标。连通的空间一边超过 32 格又不通露天时，写明太大。显示的倍率是客户端估算的，和实际可能差 0.02 左右。
- 食物每个游戏小时结算一次。

**粮仓**用 6 根芦苇杆、4 块黏土和 5 块木板合成，放在地上就能用。它有 16 格，上面一排只收谷粒，下面一排只收种子，腐烂速度是 0.75 倍。

```text
2杆  2杆  2杆
板   4土  板
板   板   板
```

### 手提篮和芦苇箱

两样都用[芦苇杆](#采集与进食)编成。`杆` 表示一格放 1 根，`2` 和 `3` 表示一格至少放 2 根和 3 根，`空` 表示留空：

```text
手提篮（10 根）    芦苇箱（24 根）
杆 空 杆           3 3 3
杆 空 杆           3 空 3
2  2  2            3 3 3
```

**手提篮**戴在副手格下面的篮子槽里，多出 12 格。换成[皮革背包](#制革)是 18 格。捡到的东西先并入已有的同种物品，再依次放进快捷栏、背包和篮子的空格。随身只能带一个，篮子也不能放进背包、箱子或别的篮子。

- 按 **B** 把篮子连同里面的东西放到地上，右键打开。用快捷栏里的方块能放的地方，篮子都能放。
- 徒手挖起地上的篮子，它就连同里面的东西回到身上。已经背着一个时，里面的东西和空篮子分开掉在地上。底下的方块被挖掉时也一样。
- 空篮子可以用鼠标从槽里拿起来扔掉。装着东西的拿不起来。

**芦苇箱**有 8 格，用法和箱子相同。各种容器各有用处：

| 容器 | 材料 | 格数 | 食物腐烂 |
| --- | --- | --- | --- |
| 箱子 | 8 块木板 | 27 | 和随身一样 |
| 芦苇箱 | 24 根芦苇杆 | 8 | 和随身一样 |
| 储物罐 | 24 块黏土，烧制 | 12 | 减半 |
| 粮仓 | 6 根芦苇杆、4 块黏土、5 块木板 | 16，只收谷粒和种子 | 0.75 倍 |

### 木板和箱子

把一根原木和斧头放进合成格，可以得到 4 块同种木板。橡树、桦树、松树、云杉、金合欢、丛林树、柳树和红树各有自己的木板。合成箱子、木板半砖和树枝时，8 种木板可以混用。

### 早期建材

还没有多少木头时，用这些也能盖房子。它们都是整格方块，徒手就能拆下来带走。

| 方块 | 材料 | 产出 | 能当燃料 |
| --- | --- | --- | --- |
| 茅草块 | 4 干草 | 2 | 0.25 游戏小时 |
| 草捆 | 9 干草，可以拆回干草 | 1 | 0.75 游戏小时 |
| 夯土 | 4 土，加一把铲子。也可以用[石锤](#石锄石锤和石矛)原地夯 | 2 | 否 |
| 泥砖 | 2 土、2 干草 | 2 | 否 |
| 抹灰篱笆 | 4 树枝、2 黏土或泥 | 4 | 否 |

### 门和栅栏

```text
门（1 扇）    树枝栅栏（2 个）    木栅栏（3 个）    栅栏门（1 扇）
板 板         枝 枝 枝            板 枝 板          枝 板 枝
板 板         枝 枝 枝            板 枝 板          枝 板 枝
板 板
```

**门**有两格高，贴在你站的那一侧放下，下面要有完整的顶面。右键开关，手里拿着什么都一样。关着的门挡雨也挡光，门板会碰到人时不会动。放方块或关门时，那一格里的掉落物会被推到旁边。拆掉任何一半都会掉下整扇门。门跨在两个区块的交界上、另一半还没加载时，不能拆也不能开关，也不能挖掉或替换它下面的支撑。支撑自己没了，例如冰化了，先掉下来的一半会给出整扇门，另一半加载后直接消失。如果另一半的存档读不出来，这一半会先留在原地。床也是这样。

**栅栏**相邻时自动连接，也会连上栅栏门和整格的方块。它们高 1 格，走路过不去，跳起来能翻过去。栅栏透气也漏雨，不能当屋顶。如果新伸出的横档会卡住旁边的人，这一格就放不下。

### 干草床

3 份干草铺在上排、3 块木板铺在下排，合成一张床。它占两格，朝你面对的方向伸出去，脚下两格都要平整。

- 右键床，以后死了就在这里重生。床被拆掉、只剩一半或上方被堵住时，回到世界出生点，并提示原因。
- 从 19:00 到次日 5:00，右键床还会躺下睡觉。画面变黑以后直接到早上 6:00。移动、受伤、打开背包、床被拆掉或再按一次右键就会起来，做其他任何操作也一样，时间停在那一刻。

跳过的几个小时和醒着过没有两样：肚子会饿，食物会腐烂，火塘和坑窑照样烧，雨照样会把它们浇灭。一夜大约消耗 620 点饱食度，但不会在睡梦里饿死。

用 8 块木板围成一圈、中间留空，合成一个箱子。对准放好的箱子单击右键打开，界面上方是 27 格箱子，下方是背包和快捷栏。拆掉箱子时，里面的物品全部掉在原地。走远、死亡或箱子被拆时，界面会自动关闭。箱子里的食物按所在位置的气温腐烂。

### 告示牌和脚手架

`板` 是任意木板，`枝` 是树枝，`空` 表示留空：

```text
告示牌（2 块）    脚手架（4 段）
板                枝 空 枝
板                枝 空 枝
枝                枝 空 枝
```

**告示牌**用来标记黏土、浆果丛和营地。它要立在完整的顶面上，有字的一面朝着你。它不挡路，不挡雨，也封不住房间。

- 放下以后直接打开编辑界面，以后右键再改。放下时按住 Shift 就先留空。
- 最多 48 个字符、4 行，换行也算一个字符，可以什么都不写。写满以后就输不进去了。
- Enter 换行。按 Ctrl+Enter 或点击“完成”保存，按 Esc 或点击“取消”放弃修改。
- 走到 24 格以内，就能看到牌面上的字。
- 挖掉告示牌或它脚下的方块，会掉落 1 块空白的告示牌，上面的字就没了。徒手能拆，用斧头更快。

**脚手架**用来爬高，用完能全部收回。第一段要立在完整的顶面上。

- 手拿脚手架，对准这一列的任何一段单击右键，新的一段加在最上面。最上面离得太远就先爬上去，被方块挡住时加不了。
- 走进脚手架，按空格上升，按 Shift 下降，每秒 3 格，都不按就停在原处。最顶上能站人，按 Shift 下来。
- 爬上爬下不会摔伤。掉落途中抓住脚手架，和落到地上一样会受伤。
- 徒手 0.3 秒就能拆掉一段，它上面的全部掉下来，每段得 1 份。拆最下面一段，就能收回整列。
- 脚手架不挡雨，不挡光，也封不住房间。

### 梯子和绳索

S 是树枝，R 是绳子。

```text
梯子（4 段）
S _ S
S R S
```

**梯子**贴着实心的墙放，墙没了就掉。**绳子**直接能放：对准方块的底面或者墙，按右键挂上。对着挂好的绳子再用一根，就接在最下面，爬在绳上也能接，最多 32 段。敲掉一段，它下面的全部掉下来，每段还你一根，牵过动物的旧绳子还是那么旧。背包里一格能放 16 根。

两样都按空格上、按 Shift 下。掉落时抓住它们不会摔伤，脚手架不行。

### 石锄、石锤和石矛

三件都先[从石坯里打出](#打制石器)石锄头、石锤头或石矛头，再在下面放一根树枝合成。

| 工具 | 耐久 | 用途 |
| --- | --- | --- |
| 石锄 | 80 | 对准泥土或草地单击右键，变成耕地 |
| 石锤 | 100 | 对准土单击右键，原地变成夯土 |
| 石矛 | 80 | 刺和投 |

石锄和石锤拿在哪只手里都行，每加工一格消耗 1 点耐久。土上的草和散落的石头不碍事。用它们和石矛挖方块，速度和徒手一样。

- **石锄**能翻贫瘠、低肥、普通和肥沃的泥土和草地，肥力不变。灰化土、苔原土和黏土地翻不了。耕地能种[庄稼](#种田)、插条、花和蕨。它不会自己变回去，挖掉什么也得不到，想把肥土搬走要在翻地以前挖。
- **石锤**能夯泥土、草地、耕地、灰化土和苔原土，1 格土得 1 格夯土，比背包合成省一半的土。黏土地夯不了，上面种着庄稼或插条的土也夯不了。

石矛有两种用法：

- **投**：主手或副手拿着石矛，按住右键 0.6 秒掷出，中途松开就取消。准星对着箱子、门、床和告示牌这类能操作的东西时，右键会先操作它们。矛沿视线飞出，插在落点，打中造成 5 点伤害。
- **刺**：主手拿着石矛，按左键，够得着 3.5 格，每 0.8 秒最多一次，刺中造成 3 点伤害。准星对着方块、中间又没有人时，会改为挖方块。

走近落地的石矛就会捡起来，背包满了它就留在原地，在已加载的区块中累计停留 30 分钟后消失。每投一次消耗 1 点耐久，刺只有刺中才消耗。耐久用到最后一次投出去，矛落地就碎。

石矛能打动物和别的玩家，打不到自己。怎么接近动物见[狩猎](#狩猎)。玩家之间不想互相伤害，可以在新建世界时关掉[玩家互伤](#玩家互伤)，打猎不受影响。

### 狩猎

野外有九种动物，各有各的气候，单独或成群活动。打开[手册](#手册)能查到每一种的习性。

| 动物 | 生命 | 每群 | 出没的地方 | 屠宰得到 |
| --- | --- | --- | --- | --- |
| 兔 | 3 | 2–4 | 草地和疏林，除了极冷和很干的地方 | 生肉 2、生皮 1、骨头 1 |
| 鸡 | 4 | 3–5 | 温暖湿润的地方 | 生肉 2、羽毛 3、骨头 1 |
| 猪 | 12 | 3–5 | 树林 | 生肉 8、脂肪 4、生皮 2、骨头 2 |
| 鹿 | 14 | 3–6 | 林缘和树林 | 生肉 8、生皮 3、骨头 3、脂肪 1，公鹿还有鹿角 2 |
| 羊 | 10 | 3–6 | 凉爽的草地 | 生肉 6、生皮 2、脂肪 2、骨头 2 |
| 山羊 | 10 | 3–5 | 冷的、偏干的地方 | 生肉 5、生皮 2、脂肪 1、骨头 2 |
| 牛 | 20 | 3–5 | 温暖开阔的草地 | 生肉 16、生皮 5、脂肪 5、骨头 4 |
| 狼 | 10 | 2–4 | 温带和寒带，出生点 96 格以内没有窝 | 生皮 2、骨头 2 |
| 熊 | 30 | 1–2 | 凉爽的密林，出生点 96 格以内没有窝 | 生肉 14、脂肪 8、生皮 5、骨头 4 |

**接近。** 一头动物发现你，整群都会抬头，2 秒后一起逃，鹿跑得比你快。按住 Shift 蹲着走，视距降到三分之一。从背后接近、隔着墙、趁夜里也更不容易被发现，跑着去最显眼。鹿能看见 22 格外走来的人，蹲着可以摸到 8 格。动物还没发现你时，第一击伤害翻倍：投中两矛就能放倒一头鹿，被发现以后要三矛。受了重伤的动物跑不快，值得去追。

**弓和箭。** 弓用 3 根树枝和 2 份亚麻纤维，4 支箭用一根树枝、一块石头和一片羽毛。背包里有箭，按住右键拉弓，松开射出。拉满要 1.2 秒，拉得越久越准、越远、越狠，满弓 4 点伤害。边走边射准头差一半。射中的箭有三分之一会折断，别的都能捡回来。

**屠宰。** 尸体在原地留 24 游戏小时。主手拿石刀，对准它按住右键 2.5 秒。东西按体重算，秋天最肥，冬末只剩六成，幼崽减半。脂肪可以下锅或封罐，骨头和鹿角能磨成给耕地加磷的骨粉。

**生肉。** 生吃有一半的可能中毒：2 游戏小时里掉 4 点生命，饿得快一倍，也不回血。放上火塘或烤炉烤熟就没事。

**陷阱。** 芦苇篮陷阱（6 芦苇杆、2 树枝）和笼子陷阱（再加 4 树枝、2 亚麻纤维）能活捉兔和鸡。拿蔬菜、谷物或种子对准空陷阱按住右键放饵。篮子困 12 游戏小时，之后猎物挣脱，篮子也坏了。笼子困 48 小时，不会坏。空着两手右键能把猎物抱起来，兔挣扎 60 秒后逃走，鸡 90 秒。抱着的时候什么都拿不了，右键放下，对准空陷阱就放进去。在两格深的坑上铺**落穴盖**（4 树枝、4 干草做 2 块），猪、鹿和狼踩上去就掉进坑里，人也会。

**猎场会空。** 一群动物打掉一头，大约一周补回来。打到只剩一头要三周多，杀光要一个多月。

**狼。** 狼在夜里（19 点到 5 点）找 12 格内没有同伴的人，先在 10 格外绕圈低吼 6 秒，再轮流扑上来，一口 2 点。它们不靠近火塘、火把和窑 8 格以内，跳不上两格高的地方，也过不了栅栏和关着的门。全速跑能甩掉。狼嚎在 250 格内听得见，声音从狼群真正的方向传来，听见就绕开走。世界的第一夜狼只叫，不过来。

**熊。** 走近到 14 格，它站起来低吼，带着幼崽时 21 格。4 秒内退开就没事，不退或者近到 7 格，它就冲过来，一口 5 点，白天也一样。全速跑比它快，它追不上几秒就放弃，走路逃不掉。它也怕火。12 月到 2 月它在窝边睡觉，走到 4 格以内或打它才醒。

兔子会啃够得着的庄稼，围一圈栅栏就能挡住。创造模式下动物不理你。

### 养殖

羊、山羊、牛、猪、兔和鸡能养在圈里，生小的，出蛋、奶和羊毛。用栅栏围一块地，每头留 4 格以上，放上食槽。旁边没有淡水就再放一个水槽。

P 是木板，S 是树枝，G 是干草或秸秆，F 是亚麻纤维。食槽加 4 块黏土合成水槽。

```text
食槽     鸡窝     绳子
P . P    G . G    F
P S P    G G G    F
                  F
```

**带回家。** 兔和鸡用陷阱捉，抱回来。大的用绳子：对准它按住右键 1 秒，它就跟着你走，再按一次放开。绳子也能用 6 根芦苇杆做，可用 60 次。它沿着你走过的格子跟来，过得了栅栏门。散养的动物不怕手里拿着绳子的人，所以进圈和挤奶时拿着它。野生的要蹲着靠近，90 秒后会挣脱，从第 2 代起就不挣扎了。也可以就地在它们外面围一圈栅栏，里面放食槽，过一个游戏小时就归你。

**喂。** 拿 8 份干草或秸秆，或者 2 份谷物、根菜、油饼，对准食槽按住右键加一层，最多 8 层，一层是 8 份草料。鸡和猪只吃谷物类。鸡和兔每天吃 1 份，羊和山羊 2 份，猪 3 份，牛 4 份，幼崽减半。除了 12 月到 2 月，会吃草的在每头 8 格以上的草地上只吃一半。水槽用装水的陶锅加，露天的会自己接雨水。

动物饿不死，但会瘦到一半，不出蛋和奶，不长毛，也不怀胎。冬天 27 天，10 只鸡、4 头猪和 4 只羊要 810 份，羊吃干草，鸡和猪吃谷物。槽是一层一层吃的，至少要备 224 份干草和 168 份谷物。低于 −5 °C 时，还要有站得下所有动物的屋顶。吃剩的粪便挖起来是粪肥，给耕地加氮和钾各 15，也能堆肥。

**生小的。** 一公一母都成年、都吃饱喝足就行。幼崽比母亲高一代。

| | 妊娠 | 每胎 | 长大 | 产出 |
| --- | --- | --- | --- | --- |
| 鸡 | 孵 3 天 | 3–5 | 6 天 | 每 1–2 天一枚蛋 |
| 兔 | 4 天 | 3–6 | 8 天 | |
| 猪 | 10 天 | 4–8 | 18 天 | |
| 羊 | 12 天 | 1–2 | 20 天 | 生产后 21 天，每天约 2 碗奶 |
| 山羊 | 12 天 | 1–2 | 20 天 | 生产后 21 天，每天约 3 碗奶 |
| 牛 | 14 天 | 1 | 27 天 | 生产后 27 天，每天约 6 碗奶 |

蛋下在鸡窝里，空手右键一次取一枚。窝里攒到 3 枚、圈里有公鸡，母鸡就会坐上去孵。挤奶拿空碗对准按住右键 2 秒，喝完碗还在。

**剪毛。** 拿铜剪刀对准成年的羊按住右键 3 秒，得 2–4 份羊毛。副手拿着绳子，它就不跑。只能剪自己的：圈里出生的，或者正牵着的。剪完就秃了，一般的羊 9 天长回来，准星对准它，写着还要几天。“奶和毛”的星越多，剪得越多，长得越快，最快 4 天半。饿着、渴着、受冻、生病的日子不长毛。剪毛不影响挤奶和怀胎。羊毛怎么用见[纺织](#纺织)。

**一代比一代温顺。** 刚抓来的见人就跑，挤奶和剪毛会踢人。第 1 代起空着两手右键可以抚摸，第 3 代不再踢，也一击就倒，第 5 代起背着篮子能抱走幼崽，第 10 代见人不逃。准星对准动物，写着它是第几代、多肥、缺什么。

**选种。** 准星对准动物，名字下面列出它的性状，每项一到五颗星：产蛋、产奶和产毛、生长、性情、耐寒、抗病。幼崽取父母的平均，再有一点运气，所以把星多的一公一母留在圈里，三代以后鸡下的蛋多出两成左右。父母和子女、同一对父母生的，是近亲。近亲的幼崽每项都差一成，得病也多一倍，名字下面写着“近亲所生”。

**生病。** 每头不到 4 格地、粪便铺满八分之一的地，或者圈里已经有病的，都会让动物得病。病了停产、变瘦，但不会死。把粪便挖掉，挤就扩圈或分圈，喂饱喝足，3 天就好。

### 养蜂

温暖多雨的树林里，有的树在最低的叶子下面挂着野蜂窝，走近听得见嗡嗡声。

S 是秸秆，F 是亚麻纤维，G 是干草或秸秆，T 是树枝。

```text
蜂箱     稻草人
. S .    . G .
S F S    T G T
S S S    . T .
```

1. 把蜂箱放在野蜂窝或别的蜂群 8 格以内，周围 8 格种上花。至少 5 朵，附近每多一群蜂再加 3 朵。
2. 等 6 天，蜂分群住进来。再过 12 天攒满蜜，箱口流出蜜来。花多一倍，时间减半。
3. 空着主手右键取 2 份蜜脾，蜂和蜂箱都还在。

取蜜和拆蜂窝会被蜇 2 点，在蜂箱 6 格以内立一个稻草人，蜂就去蜇它。0 °C 以下蜂不出来，−10 °C 以下这一次攒的蜜就没了。

手拿蜜脾对准榨油机按住右键，2 份压出 2 份蜂蜜和 1 份蜂蜡。蜂蜜不会坏，能代替糖做果酱、放进粥里。蜂蜡能给陶罐封口。

### 钓鱼

3 根树枝竖放一列，右边放 1 份亚麻纤维和 1 根骨头，合成鱼竿，能钓 40 次。

1. 主手拿鱼竿，副手可以拿饵。对准 8 格以内的水面按一下右键抛竿，副手里的饵少一份，挂到钩上。
2. 等。看得见的鱼会游过来，没有的话就等看不见的鱼群。
3. 浮漂猛地沉下去、溅起水花时，1 秒内再按一下右键收竿。慢了鱼就跑了，饵也被吃掉，钩还在水里。没咬钩就收竿，饵会还给你。走开 12 格或换掉手里的竿，线就断了。

| 饵 | 快慢 | 钓到什么 |
|---|---|---|
| 空钩 | 很慢 | 多半是小鱼，没有大鱼 |
| 谷粒 | 一般 | 小鱼和中鱼 |
| 面团 | 最快 | 多半是中鱼，偶尔有大鱼 |
| 生肉、小鱼 | 较快 | 多半是大鱼，没有小鱼 |

看不见的鱼群那里有 5% 的机会钓上树枝、芦苇、骨头或亚麻纤维。小鱼不能直接吃，能入锅，也能当饵。中鱼就是生鱼。大鱼和石刀放在一起，切成 3 份生鱼。

水面越大鱼越多，小水坑里没有。同一片水钓得越多越难钓，钓空了要换个地方，约两周才恢复。冷天慢一倍，湖面结冰要先凿开。生鱼和生肉一样会吃坏肚子，烤熟补 200 饱食度，也能入锅。4 条生鱼、2 份盐和一个陶罐做 4 份盐腌鱼，放得过一个冬天。

### 种田

草地上成片长着**野生作物**：凉爽湿润处的野胡萝卜，干草原和较干处的野谷物和向日葵，温和湿润处的野亚麻和大豆，凉爽处的甜菜和土豆，不太冷处的玉米和南瓜。对准成熟的一株单击右键，得 1–3 粒种子，有时还有一份收成。它退回幼苗，6 天后又能采。挖掉的收成一样，但不会再长。没人采的熟 9 天，再当 6 天幼苗，每一株的时间都错开。

1. 用石锄把离水不远的泥土或草地翻成耕地。
2. 手拿种子，对准空耕地单击右键，一格一粒。按住右键扫过去，经过的空耕地会连着种。
3. 对准成熟的庄稼单击右键收获。左键随时能挖，第 5 阶段有大约三分之一的收成，再早只有机会拿回种子。

准星对准耕地或庄稼时，屏幕下方显示肥力、水分、长到第几阶段和三种[养分](#养分和轮作)，不长的时候写出原因。

| 作物 | 天数 | 适宜气温 | 每格收成 |
| --- | --- | --- | --- |
| 胡萝卜 | 9 | 2–30 °C | 2–4 根胡萝卜 |
| 谷物 | 18 | 2–32 °C | 2–4 个麦穗 |
| 亚麻 | 18 | 2–30 °C | 2–4 份亚麻纤维 |
| 大豆 | 12 | 5–32 °C | 2–3 份大豆，本身就是种子 |
| 土豆 | 12 | 2–28 °C | 2–4 个土豆，本身就是薯种 |
| 甜菜 | 12 | 2–28 °C | 2–3 个甜菜 |
| 向日葵 | 15 | 5–32 °C | 3–5 份葵花籽，本身就是种子 |
| 南瓜 | 15 | 10–35 °C | 1–2 个南瓜 |
| 玉米 | 18 | 10–35 °C | 2–3 根玉米 |

表里是水肥都合适时的数。成熟的一株还会退种子，在哪种土上都一样：平均谷物、胡萝卜和亚麻 1.35 粒，甜菜、玉米、大豆和向日葵 1.5 粒，南瓜 2.35 粒，土豆 1 个。麦穗要在合成格里脱粒：2 个麦穗得 2 份谷粒和 1 份秸秆。胡萝卜和甜菜能生吃，其余的要[入锅](#陶锅和餐食)、上火或加工。秸秆和干草一样用。亚麻纤维能编手提篮、做弓钻，也能[纺线织布](#纺织)。

| 肥力 | 速度 | 收成 |
| --- | --- | --- |
| 贫瘠 | 50% | 40% |
| 低肥 | 70% | 60% |
| 普通 | 100% | 100% |
| 肥沃 | 115% | 125% |

- **水分**：同一高度离淡水 1、2、3 格的耕地，水分保持在 75%、50% 和 25%，结冰的湖也算。雨水和浇水把露天的耕地或浇到的耕地补到 100%，之后每小时降 1.5%。低于 30% 时速度减半，低于 10% 就不长。
- **浇水**：手拿陶锅对准淡水单击右键装满（装海水只能用来[制盐](#盐糖和腌制)），再对准耕地或庄稼单击右键，周围 3×3 格一次浇透，锅就空了。
- **盐水**：离盐水 3 格以内不能种，庄稼一小时就枯死。
- **冷热**：气温离开适宜范围就停长，超出 10 °C 会受伤，收成随之变少，累计 48 小时枯死。被雪盖住的庄稼不长。枯死的挖掉得 1 份干草。

离开以后庄稼照样长，回来时按经过的时间补算天气，最多补一年。

### 养分和轮作

每格耕地记着氮、磷、钾，上限看肥力：贫瘠 25，低肥 50，普通 65，肥沃 80。新翻的地是满的。

| 作物 | 一茬用掉 |
| --- | --- |
| 谷物、玉米 | 氮 25 |
| 胡萝卜、土豆、南瓜 | 钾 20 |
| 甜菜 | 钾 12 |
| 向日葵 | 磷 20 |
| 亚麻 | 氮 12、磷 12 |
| 大豆 | 不用，还给土里 15 氮 |

- 低于 20 时，用到它的作物越长越慢，用完时只剩一成速度，但不会枯死，收成也不变。
- 空地每天恢复 1.8 点。种着作物时，它用的那种不恢复，其余减半。10 °C 以下变慢，0 °C 以下停止。
- 第一年可以不管。同一块地连种谷物，从第三茬起明显变慢。换着种就没事，例如谷物、大豆、土豆、休耕，每茬往后挪一块地。

**堆肥**：在堆肥箱里放 8 份腐烂物或油饼，封起来发酵 5–6 天，空手取出 4 份。对准耕地单击右键撒一份，大约四天里慢慢加 20 氮和 20 磷，到上限就先停着，不会浪费。

**草木灰**：火塘和烤炉每烧掉 4 游戏小时的燃料留下 1 份，最多攒 8 份，熄火后空手取。撒一份，这格地的钾上限永久加 5，最多加 20。

### 磨面和烘焙

`枝` 是树枝，`石` 是圆石，`土` 是黏土，`板` 是任意木板，`木` 是任意原木，数字是一格至少要放几个：

```text
石磨       榨油机     烤炉         堆肥箱       盐盘
空 枝      板 木 板   4土 4土 4土  2枝 空 2枝   2土 2土 2土
石 石      板 空 板   4土 空  4土  2枝 空 2枝
石 石      板 碗 板   石  石  石   板  板 板
```

- **石磨**：手拿谷粒或玉米按住右键，每 3 秒把 2 份磨成 2 份面粉，手里还有就接着磨。面粉坏得比谷粒快，现用现磨。
- **榨油机**：手拿大豆、葵花籽或南瓜籽按住右键，每 4 秒把 4 份榨成 1 份油和 1 份油饼。油入锅，每份多 80 饱食度。油饼能堆肥。
- **面团**：4 份面粉和一锅淡水合成 2 份面团，陶锅留下。
- **烤炉**：加柴、点火、放和取都和[火塘](#生火烤制与火把)一样。先烧半个游戏小时预热，之后一次最多烤 12 份，半小时烤好。同样的柴烧两倍的时间，雨浇不灭，但是熄火就凉。面团只能进烤炉。

### 盐、糖和腌制

- **煮盐**：拿空陶锅舀一锅海水，放上火塘煮 1 游戏小时，得 2 份盐。
- **晒盐**：把一锅海水倒进盐盘，2–4 天后空手取出 2 份盐，不用柴。盐盘可以摆在内陆，海水要自己搬。
- **岩盐**：干旱地区的地面零星露出几块岩盐，大约每走 200 格有一处。用镐挖，一块出 1–2 份盐，挖完就没有了。
- **熬糖**：一锅淡水里只放甜菜，一个熬出一份糖。盐和糖都用空手取。
- **腌制**：4 份生肉、2 份盐和一个陶罐，合成 4 份盐腌肉。4 份同一种蔬菜（胡萝卜、甜菜或南瓜这类）、1 份盐和一个陶罐，合成 4 份腌菜。陶罐都留下。盐腌肉在 20 °C 下能放一年。
- **果酱**：两份水果加一份糖，用碗盛是一份，用陶罐盛是一罐 4 份，能放 54 天。

### 生火、烤制与火把

用 3 根树枝（木棍）合成弓钻，再用 4 块石头和 4 根树枝合成火塘。两种临时配方如下，`石` 表示石头，`枝` 表示树枝，`空` 表示留空。

```text
弓钻       火塘
枝 空 空   石 枝 石
空 枝 空   枝 空 枝
空 空 枝   石 枝 石
```

把火塘放在平整的地面上，手持燃料对准火塘单击右键，每次添一份。火塘最多储存 **12 游戏小时**的燃料，添完会超过上限时，手里的物品会保留，也不会放到地上。默认日历下，1 游戏小时等于现实 2 分钟。

| 燃料 | 每份可燃烧的时间 |
| --- | --- |
| 木板 | 1 游戏小时 |
| 任意原木 | 3 游戏小时 |

1. **点火时**，手持弓钻，对准有燃料的火塘**按住右键 3 秒**，对应手的格子上会显示进度环。松手、移开准星或换掉弓钻会中断点火。用主手点火时换格也会中断，用副手点火时可以切换主手。弓钻有 10 点耐久，点火成功消耗 1 点。拿着点燃的火把单击右键也能点火，火把不会消耗。
2. **烤制时**，手持生牛肝菌或香蒲根右键点击火塘，架上最多放 4 个。燃烧累计 0.25 游戏小时（默认现实 30 秒）后，整组烤熟。烤到一半再添生食，已有的进度由所有食物平分，烤炉也一样。准星对准火塘可查看剩余燃料和烤制进度。主手空着时右键取回食物，背包装不下的留在架上。熄火会暂停烤制，重新点燃后继续。食物不会烤焦，烤熟时新鲜度重置，留在架上仍会腐烂。
3. **制作火把**只需拿一根树枝右键点击燃烧的火塘。树枝不能当燃料，火把也没有合成配方。火把插在地上能烧 48 游戏小时。拿在主手或副手时能照亮周围，不消耗燃烧时间。放在背包里不计时，也不照明。挖起燃尽的火把，拿到燃烧的火塘旁右键就能重新点燃。

雨会浇灭露天的火塘和火把，雪不会。火塘保留剩余燃料，火把变成燃尽的火把。想在雨天生火，可以在火塘正上方搭个木板棚。

火塘、烤炉、坑窑、火把、石坯、黏土坯、陶器、石磨、榨油机、堆肥箱、盐盘、散落的树枝和石头、浆果丛、门、床、告示牌和牛肝菌都需要下方有完整的固体顶面。支撑被挖掉或融化时，上面的方块会按各自的规则掉落，坑窑里的生坯也会掉出来。拆掉火塘时，架上的食物或锅也会掉出来，剩余燃料会丢失。

**油灯**放在地上能点 192 游戏小时，比火把亮一点，雨浇不灭，放进水里会灭。一个碗、一份亚麻纤维和一份油（或脂肪）合成一盏。烧完以后，把空灯和油放进合成格，或者拿着油对准它按住右键 1 秒。拿在手里照明不耗油。

### 陶锅和餐食

陶锅和碗都用黏土[捏出来](#捏制陶器)，再进[坑窑](#烧制陶器)烧。陶锅用 18 块黏土。碗一次捏四只叠在一起，用 5 块黏土，烧好后挖起来得到 4 只。

1. 拿空陶锅对着淡水单击右键，装满水。
2. 火塘上没有烤着东西时，拿着装水的陶锅对准它单击右键，把锅放上去。
3. 对着锅单击右键打开界面。前两格放底料，决定做什么，后两格可以加料，也可以空着。每格最多 6 份同一种食材，用到的格子数量要一样，这个数量就是份数。
4. 火烧着就自动开始煮。一份要 1 游戏小时，每多一份加 0.1 小时。火灭了停在原处，点着后接着煮。改动食材会重新计时。离开以后照常计时。
5. 煮好后拿着碗对锅单击右键，每次盛一份。盛完以后锅是空的，要拿下来重新装水。

| 餐食 | 底料 | 加料 |
| --- | --- | --- |
| 炖菜 | 两份蔬菜 | 除水果和糖外都行 |
| 炖菜 | 一份蛋白和一份蔬菜 | 除水果和糖外都行 |
| 汤 | 一份蔬菜和一份谷物 | 除水果和糖外都行 |
| 粥 | 两份谷物 | 都行，也收糖 |
| 粥 | 一份蛋白和一份谷物 | 除水果和糖外都行 |
| 煮果子 | 两份水果 | 水果或谷物 |
| 果酱 | 两份水果 | 一份糖，还可以加水果 |

油能加进果酱和煮果子以外的每一种。

对着有锅的火塘，拿着燃料或点火的东西单击右键仍是添柴和点火。按住 Shift 空手单击右键拿走锅，里面的生食材先退回背包，装不下的掉在地上。锅里还有餐食时拿不走。拆掉火塘时，锅和生食材会掉出来，做好的餐食就没了。

餐食每 4 碗叠一堆，食材和新鲜度都相同才能叠在一起。吃完一碗还回空碗，背包满了就掉在地上。吃完后的 30 游戏分钟里，饱食度和营养都不会下降。餐食一开始就带着最不新鲜的那份食材的变质程度，馊掉以后只剩空碗，留在锅里馊掉就是空锅。

### 密封陶罐

陶罐用 10 块黏土捏，烧法和储物罐一样。手拿空陶罐，对着煮好的锅单击右键，一次最多盛 4 份。在合成格里放装着餐食的陶罐和 1 块黏土，就封好了，腐烂速度降到 0.1 倍，还能放进储物罐和地窖。

手拿陶罐按住右键，一次吃一份，不用碗。吃第一口，封口就破了，剩下的照常腐烂，想接着存就再封一次。吃完留下空陶罐。密封不会让食物变新鲜。

### 体温和衣物

生存模式下，**体感温度**等于气温加上衣物的保暖，湿透时减 10 °C，点着的火塘或烤炉最多加 15 °C。身上变冷或淋湿时，生命条旁边会显示出来。

- 每边不超过 14 格的封闭房间里，气温最低按 5 °C 算。同一间屋里的火塘加满 15 °C。在户外越靠近越暖和，隔 6 格就没有用了。
- 半个游戏小时的大雨淋透全身，下水几分钟就湿透，下雪不会湿。晾干要 1 小时，火边快到四倍。
- 体感低于 0 °C 满 3 个游戏小时，就会**冻伤**：每 10 秒掉 0.5 点生命，速度降到 0.75 倍，也不会自然回血。体感一回到 0 °C 就停止，倒计时也清零。没有中暑。

打开背包，把衣服放进左边的上装格和下装格就穿上了，人物的样子也会跟着变。

| 衣物 | 材料 | 保暖 | 能穿 |
| --- | --- | --- | --- |
| 亚麻上衣 | 4 块亚麻布 | 2 °C | 480 游戏小时 |
| 亚麻裤子 | 4 块亚麻布 | 1 °C | 480 游戏小时 |
| 芦苇蓑衣 | 12 根芦苇杆、4 份干草、1 份亚麻纤维 | 3 °C | 240 游戏小时 |
| 芦苇蓑裙 | 8 根芦苇杆、4 份干草、1 份亚麻纤维 | 2 °C | 240 游戏小时 |
| 生皮衣 | 4 张生皮、1 份亚麻纤维 | 5 °C | 360 游戏小时 |
| 毛布冬衣 | 4 块毛布、1 个毛线 | 7 °C | 600 游戏小时 |
| 毛布长裤 | 4 块毛布、1 个毛线 | 4 °C | 600 游戏小时 |

布要自己[纺线和织](#纺织)。

**护甲和盾**减轻矛、箭、狼和牲畜踢造成的伤害，对摔落、火、寒冷和饥饿没用。木甲放进背包左边的板层格，每次受伤先减 0.5 点，剩下的打八折，能挨 80 下，用 2 块木板补回四分之一。皮甲（6 张皮革、1 根皮带、1 份亚麻线）和棉甲（7 块亚麻布、2 份亚麻线）都高一级，各用自己的料补。棉甲还保暖 3 °C，淋湿了就不暖。木盾按 X 换到副手，正面来的每一下挡掉 1 点，蹲下时挡掉 3 点，能挡 60 下。拿着盾就拿不了火把。

```text
木甲          木盾
2P .  2P      .  2P .
2P 2F 2P      2P 2F 2P
2P 2F 2P      .  2P .
```

护甲分**三层**，一层一格，各磨各的，也各补各的：里层是兽皮背心、皮甲、棉甲，链层是铜鳞甲、青铜锁子甲，板层是木甲、铁板甲、钢板甲。

- 挡多少看等级最高的那件，不相加。链层里面要垫一件里层，铁板甲和钢板甲里面两层都要垫，每缺一层，它的百分比少四分之一。木甲不用垫。
- 走路慢几成、饿得快几成，每层相加。铁板甲、锁子甲和皮甲穿齐，慢 15%，多饿 20%。穿着铁板甲或钢板甲射箭，箭会散开 2 度。
- 挨打磨最外面那件；攻击等级比它高的，里面一件也磨一下。

**金属甲**：周围八格各放两片鳞片或两份环，中间空着。鳞片和环在砧上打，一块锭出 4 份。铁板甲和钢板甲是 6 块板加 1 根皮带，一块锭打一块板，[动力锤](#动力锤)也能打。兽皮背心是 3 张生皮、1 份亚麻线。

| 护甲 | 等级 | 先减 | 再少 | 能挨 |
| --- | --- | --- | --- | --- |
| 兽皮背心 | 1 | 0.5 | 10% | 60 下 |
| 木甲 | 1 | 0.5 | 20% | 80 下 |
| 皮甲 | 2 | 0.5 | 25% | 120 下，走路慢半成，也饿得快半成 |
| 棉甲 | 2 | 1 | 15% | 100 下，走路慢 3% |
| 铜鳞甲 | 3 | 1 | 30% | 160 下，走路慢半成，也饿得快半成 |
| 锡青铜锁子甲 | 4 | 1.5 | 37% | 320 下 |
| 铋青铜锁子甲 | 4 | 1.5 | 35% | 352 下 |
| 黑青铜锁子甲 | 4 | 1.6 | 38% | 352 下 |
| 劣质青铜锁子甲 | 3 | 1.05 | 25% | 224 下 |
| 铁板甲 | 5 | 2 | 45% | 480 下，走路慢 5%，饿得快 15% |
| 钢板甲 | 6 | 2.5 | 50% | 640 下，走路慢 4%，饿得快 13% |

锁子甲都让人走路慢 5%。

攻击也有等级：石矛和牲畜 1，弓和狼 2，铜和劣质青铜武器 3，好青铜的武器和熊 4。攻击比护甲高一级，百分比就少四分之一，最少剩四分之一。穿着甲，每一下还是至少疼 0.5 点，本来就更轻的除外。盾完全挡下的不疼。金属甲旧了在砧上[修](#维修和回收)。

穿着才会磨损。耐久低于一半以后，保暖跟着下降。在合成格里放衣服和材料，每次补回四分之一：亚麻衣物用 1 块亚麻布，毛布衣物用 1 块毛布，蓑衣用 3 根芦苇杆，蓑裙用 2 根，生皮衣用 1 张生皮。

### 纺织

纺车和织布机都是木头做的，不要铜，所以石器时代就能织亚麻布。羊毛要用铜剪刀[剪](#养殖)。

```text
纺车     织布机    毛布冬衣  毛布长裤  亚麻上衣  亚麻裤子
. S .    P S P    C . C    C Y C    L L L    L . L
S F S    P F P    C Y C    C . C    . L .    L . L
P P P    . S .
```

P 是木板，S 是树枝，F 是亚麻纤维，C 是毛布，Y 是毛线，L 是亚麻布。

| 手里拿着 | 对准 | 得到 | 每批 |
| --- | --- | --- | --- |
| 1 份羊毛 | 纺车 | 2 个毛线 | 3 秒 |
| 1 份亚麻纤维 | 纺车 | 2 个亚麻线 | 3 秒 |
| 4 个毛线 | 织布机 | 1 块毛布 | 6 秒 |
| 4 个亚麻线 | 织布机 | 1 块亚麻布 | 6 秒 |

按住右键不放就一批接一批。一整套冬衣要 17 份羊毛，三头普通的羊剪两轮就够。

- **毛毯**：3 块毛布横着放一行。和干草床放在一起，合成**毛毯床**，躺着的时候多保暖 8 °C，没有火的屋子里也不容易冻醒，别的和干草床一样。
- **羊毛地毯**：2 块毛布横着放，得 4 块，铺在平整的地面上，也能染色。
- 有了风车或水车，纺和织都能交给[动力织布机](#动力织布机)。

### 地图和路标

走过的地方会自己画到地图上：周围 128 格以内、已经加载的地都会画。视距小于 4 列时，只画看得到的部分。新盖的房子和挖开的坑，在附近待几秒就会出现。积雪不画，水越深颜色越暗。

- 按 **M** 打开大地图，单人世界会暂停。按住左键拖动，滚轮缩放。左上角的按钮分别开关地形、路标和[探矿](#探矿)三层。
- 按 **N** 开关右上角的小地图。上面是北，箭头是你面朝的方向。
- 在大地图上按右键打一个**路标**，选图标、写名字，可以钉住。图标有家、营地、洞穴、矿、探矿、遗迹、商人和危险 8 种，名字最多 32 个字，一共能放 256 个。点路标可以改和删，点右边的列表，地图就移过去。
- **钉住**的路标超出地图时停在边上，指着方向，写着还有多少格。

地图和路标是每个玩家自己的，死亡不会丢。它们跟着世界目录走，见[存档](#存档)。

### 淘洗

沙子、红沙、砾石和骨土能淘出东西。前三种在标准世界里每块平均出 0.8 粒铜，凑 40 粒大约要 50 块、25 分钟。骨土里没有铜。

1. 一根原木和一把石刀合成**木盘**，石刀磨损 1 点。
2. 主手拿木盘，走进浅水，脚踩到底，站住。
3. 按住右键。盘子空着就自己装一块，先用副手里的，再用快捷栏、背包和篮子里的。一直按着就一块接一块淘下去。

一块料分 8 段，每段 3.75 秒，用掉 1 点饱食度。每一段里，每样东西各碰一次运气：

| 料 | 每段的几率 |
| --- | --- |
| 沙子、红沙、砾石 | 铜粒 10%、石头 12%、燧石 6%、石英碎片 5%、锡粒 0.2%、金粒 0.1% |
| 骨土 | 骨头 20%、亚麻纤维 8%、箭 4% |

走动一步、挨打、换手都会停下，这一段要重来，盘里剩下的料还在。饿伤和冻伤不会打断。在哪片水里淘都一样。燧石能代替石头做箭。铜粒能[熔成铜水](#铸造)，锡粒和金粒能配[青铜](#青铜)，石英碎片能卖给[商人](#商人和聚落)。

### 遗迹和破罐

陆地上大约每 300 格就有一处**遗迹**：残墙、石屋、井、瞭望台、长屋、带院子的房子、石阵和坟地等 14 种。墙用当地的岩石砌成，浅水里只剩下墙，密林里很少见。用石镐能把**风化砖**拆回家，它做不出来。其中三种有**地下室**，从旧木地板旁边的缺口走台阶下去，里面有旧木板、旧桌椅和彩绘储物罐，都能搬走，也都做不出来。

**破罐**一碰就碎，掉出里面的几样东西，每样最多一次。封泥的颜色说明是哪一类：种子、粮食、采集、矿石、工具、农具，年均温不超过 0 °C 的地方还有极地罐。矿石罐一次最多 5 粒铜。矿石罐和工具罐里偶尔有几枚铜币。工具罐极少有一把锡青铜的刀或斧。食物从罐子碎开时才开始变质，工具和衣服剩三到八成耐久。旁边的**骨土**可以拿去淘。

### 商人和聚落

多余的东西可以卖掉，本地没有的料可以买，用的钱是**铜币**。

- **旅行商人的营地**：红白条的帐篷，门口有画着铜币的旗。从出生点出发，到最近一处的中位数约 300 格。每 7 天换一个人来，六种商人轮着来：矿石、农产、布料、日用品、工匠和寻宝人。
- **小聚落**：一顶这样的帐篷，两边是日用品铺子和寻宝人的旧木屋，中位数约 470 格远。
- **村子**：几座房子围着一口井，中位数约 700 格远。矿石、农产、布料、日用品商人和工匠一直住在那里，门口的店招画着他卖什么。地方够平时还有一间客舍，里面的床谁都能睡。
- 右键商人打开交易界面。上面一排他卖，下面一排他收，格子下面写着价钱和这周还剩几份。点一下成交一份，按住 Shift 点能成交几份就成交几份。只认左键。界面上还写着最近的村子在哪个方向。寻宝人说的是附近一座带地下室的遗迹，附近有几座时每次来换一座说，最多四座，地下室里的旧家具和彩绘罐也只有他收。
- 每 7 天换一批货，价钱在标价上下约两成里变，取整数。商人的钱花完就不收了，玩家买东西会让他有钱。
- 食物要有 50% 以上的新鲜，工具和衣服要有 95% 以上的耐久，修过的不收。
- 同一样东西，卖价总比收价高，来回倒卖不赚钱。买齐铜镐和铜锤的 40 粒铜，按标价要 112 个币，还是自己找便宜。铁也一样：工匠一把铁镐标价 260 个币，一块铁锭 95，自己炼一块就算 20 粒矿粒和木炭全靠买，按标价整份买也只要 53。钢工具、铁板、钢板、板甲和铁砧没有人卖。
- 5 枚铜币加凿子得 1 个铜碎块。玩家不能铸币。

房子和帐篷周围 4 格是别人的地方：不能拆、不能放，也不能用里面的东西，创造模式也一样。开门、睡床和交易可以。

### 岩石和矿

地下从上到下大体是砂岩、石灰岩、板岩和很厚的花岗岩，最底下是安山岩和玄武岩。有些地方熔岩流过地面，安山岩和玄武岩反过来盖在最上面。每种矿只长在几种岩石里：

| 岩石 | 里面的矿 |
| --- | --- |
| 砂岩、石灰岩 | 孔雀石、闪锌矿、赤铁矿、铝土矿、褐煤、黑煤、无烟煤 |
| 板岩 | 闪锌矿、辉铋矿、磁铁矿、无烟煤、石英脉 |
| 花岗岩 | 自然铜、锡石、磁铁矿、钛铁矿、石英脉 |
| 安山岩、玄武岩 | 自然铜、辉铋矿、橄榄石、钛铁矿、石英脉 |
| 石英脉 | 锡石、银、金 |

- **含矿小石**躺在地上，徒手一敲就有 1–3 粒，不会再长。它的正下方，离岩石表面不超过 10 格，就有同一种矿。橙红色的是自然铜，绿色的是孔雀石，都出铜粒。出生点 500 格内几乎都有，铜矿田里平均每 200 格遇到一处。
- **品位**有贫、中等、富、丰饶四档，一格矿出 3、4、6、9 粒，锡、银、金是 2、2、3、5 粒。约 2% 的矿带晶体，出两倍。金属矿先挖成矿块，再[砸成矿粒](#采矿)。
- 一处铜矿多半有 20–60 格。
- 石镐挖得动石英脉。金属矿要 2 级镐，也就是[铜镐](#铜工具和武器)。赤铁矿、磁铁矿和褐煤要 3 级，也就是[青铜镐](#青铜)。黑煤和无烟煤要 4 级，也就是[铁镐](#打铁)。铝土矿、橄榄石和钛铁矿不分品位，见[粉碎和耐火砖墙](#粉碎和耐火砖墙)。

### 探矿

**探矿镐**告诉你哪片地里有矿。拿在主手时，屏幕右边写着现在的用法和结果，按 R 换用法。它像镐一样挖得动岩石和矿石，但是挖下来什么也不剩，所以别用它采矿。只有天然的岩石和矿石算数。

- **密度**：挖三块岩石得到一次完整的读数，彼此至少隔 4 格，离第一块不超过 24 格。挖第一块只说有哪几种较多的矿，两块说出级别，三块才有千分比和很少的矿，并且记到地图上。读的是第一块那个地方。
- **节点**：挖一块岩石，数周围 6 格以内真的有多少矿石，分成微量（1–3 格）、少量（4–10）、中等（11–25）、大量（26–50）和极大量。不说方向。采完一处矿，在中间和边上再各用一次，就知道附近还剩不剩。

级别分很低、低、中等、高、很高五档。千分比是在这里挖一千口一格宽的竖井，有几口会碰到这种矿，前提是岩石对。它和矿体出自同一个公式，矿挖走了也不变。

地图上面的“探矿”按钮打开读数的图层，越亮越多，可以只看一种矿，准星移到点上看全部数字。每 32×32 格记一条，最多 2048 条，死亡不丢。

密度读不出贴着地表的薄铜矿和薄锡矿、石英脉和里面的银、金和锡石、硝石、岩盐和硼砂。每个密度样本用掉 1 次耐久，节点用掉 2 次。

### 采矿

- **矿块**：铜镐挖下来的金属矿是矿块，写着品位，叠 64 块。带晶体的一次掉两块。矿块比矿粒省地方，走远路就带着它回家再砸。煤和石英不用砸。
- **砸矿**要铜锤，每块用掉 1 次耐久。放进合成格，按住 Shift 一次砸一叠。或者用**砸矿台**（上面一行 3 块圆石，正中间一根原木）：一手拿矿块，一手拿锤子，对准它按住右键，0.8 秒一块。
- **矿料仓**由 7 块木板和一根树枝合成，有 16 格，上面一排只收矿块，下面一排收矿粒、铜碎块、煤和别的矿料。

挖竖井时别踩着要挖的那格，底下可能是洞。用梯子或绳索上下，每隔几格插火把，井口围上栅栏。矿离家远，就在井边放床、火塘、箱子、砸矿台和矿料仓，当作前哨。

### 洞穴

陆地上平均每 200 格左右就有一个洞口。一半多是能走进去的**斜洞口**，另外的是直上直下的**竖井口**。从斜洞口到第一个洞厅不用爬，很多洞还有一条好走的路通到露出来的矿脉。再往里有岔路、竖井和更深的洞厅，要靠绳子和梯子。

洞里没有天光，带上火把或油灯。深处可能积着淡水。砂岩和石灰岩的洞里有钟乳石和石笋。干燥的墙脚下结着**硝石**，只有洞里有。有的洞厅住着狼或熊，它们怕插在地上的火把。

### 烧木炭

铜要热到 1084°C 才化，柴火只有 900°C，木炭放进锻炉能到 1300°C。

1. 2 根原木和一把斧头合成 4 根**柴火**，用铜锯是 6 根。手里拿 8 根对准地面右键放一堆，再右键往上加，一堆最多 32 根。
2. 把柴火堆埋起来：每一堆的四周、上下都要是泥土、石头、砖一类烧不着的整格方块，或者别的柴火堆。留一个口点火，用火把、油灯或弓钻，连着的一起着，最多 32 堆。
3. 半个游戏小时（现实 1 分钟）以内把口封上。准星会说哪一面还漏气。敞着的时候每小时少出一成，不会一下子烧光。
4. 闷 18 小时最好，13.5–22.5 小时之间至少有八成。不到 12 小时打开还是柴火，太晚会慢慢变成灰。闷着时冒浓烟，好了以后烟变淡。
5. 敲开柴火堆拿木炭。一堆 32 根封得严实出 6 块，四堆以上连在一起每堆 7 块，旁边有空腔的 5 块。

雨淋在窑顶上会烧得慢一些，顶上再盖一层就不怕。

### 铸造

- **锻炉**由 8 块圆石和 4 块黏土合成，只烧木炭和[煤](#煤和耐火砖)，1 块木炭烧半小时。
- **木钳**由 5 根树枝合成，拿在副手，才能夹起烫的东西。
- **坩埚**和**模具**用黏土[捏好](#捏制陶器)再[烧](#烧制陶器)。坩埚装 200 单位，1 粒铜或 1 块铜碎块是 5 单位。

把坩埚放进锻炉，拿着铜粒右键加进去，加炭点火。化开以后用木钳夹出来，主手拿坩埚对准地上的模具，按住右键 1 秒倒进去，多的留在坩埚里。铜水离了火每游戏分钟降 10°C，凝住了就放回去再热，不会损失。没满的模具随时能接着倒，铜砧要 1000 单位，就是分 5 次倒满的。

铜在模具里大约 1 小时变硬，空着手右键取出来。没浇满的取不出来，敲掉模具得到铜碎块。模具能浇 5 次，剩 2 次时看得见裂纹。砧的模具只能用 1 次。

| 模具 | 要多少铜 |
| --- | --- |
| 锭、镐头、锤头、探矿镐头、斧头、铲头、刀片、剑身、锄头 | 100 单位（20 粒） |
| 铃铛 | 50 单位 |
| 砧 | 1000 单位 |

镐、锤和探矿镐三个头一共烧掉 7 块左右木炭，一座两堆的窑就够。

### 锻打

锻打的头装上柄，耐久比铸造的多 50%，干活快 10%。锯、凿、矛头、镰刀、剪刀和蹄铁只能锻打。

1. 把铜锭放进锻炉烧红。副手拿木钳，主手拿热锭，对准**铜砧**右键放上去，选一个形状。
2. 换成铜锤，对准铜按左键。绿框是还缺的地方，紫框是多出来的，绿的填满、紫的清掉就做好了。
3. 按 R 换打法：**重击**把一片压扁，往旁边摊开；**推料**把一格往前推，方向跟着你面朝的方向，右键能再转 90 度；**劈开**切掉一格，切下来的做完以后换成铜碎块。已经到位的铜打不动，所以打不坏。
4. 铜要在 542°C 以上才打得动。锻炉的余火有 750°C，从炉里拿出来大约有 40 秒；用[风箱](#打铁)鼓过风能到 1034°C，有一分半钟。凉了就夹回炉里再烧，打好的部分不会变。

一块锭打一件，蹄铁、鳞片和环是 4 份。打第一下、拼第二块锭以前可以重新选形状，之后只能用凿子凿碎，得 20 块碎块。几块锭拼在一起的不能凿，要先打成形。

### 青铜

铜里掺进别的金属就是青铜。三条路线都到得了青铜砧，附近有什么矿就走哪条。

| 青铜 | 配比 | 一锭最少的料 | 再熔要多热 |
| --- | --- | --- | --- |
| 锡青铜 | 铜 88–92%，锡 8–12% | 铜粒 18、锡粒 2 | 950°C |
| 铋青铜 | 铜 50–70%，锌 20–30%，铋 10–20% | 铜粒 14、锌粒 4、铋粒 2 | 850°C |
| 黑青铜 | 铜 68–84%，银 8–16%，金 8–16% | 铜粒 16、银粒 2、金粒 2 | 1020°C |

- **配料**在锻炉上的坩埚里。右键把手里的一把矿粒全加进去，按住 Shift 右键只加一粒。先加少的，再加铜。配整坩埚（两锭）可以直接用铜加满，只配一锭要先数好铜粒。准星提示写着每种占百分之几、现在算哪种青铜。
- **头一次配**要热到最难化的那种也化开，铜是 1084°C。浇法、模具和锻打都和铜一样。
- **放错了**：坩埚凉着的时候，空手按 Shift + 右键，拿回最后加的那种。
- **劣质青铜**是别的任何配比。它做的工具慢，等级和铜一样。回炉时只当铜算，补够料又是好青铜。
- **想省料**就不配整锭：锡青铜一坩埚放 23 粒铜、2 粒锡，黑青铜放 21 粒铜、银和金各 2 粒，倒剩下的留着下次浇。
- 锡、锌、铋、银、金的矿粒也能各自熔成锭，但是不能锻打。

| | 等级 | 挖掘速度 | 耐久 | 剑和矛刺 | 矛投 |
| --- | --- | --- | --- | --- | --- |
| 锡青铜 | 3 | 6.8 | 800 | 5.2 | 8.3 |
| 铋青铜 | 3 | 6.5 | 880 | 5 | 8 |
| 黑青铜 | 3 | 7.1 | 880 | 5.5 | 8.8 |
| 劣质青铜 | 2 | 4.5 | 560 | 3.5 | 5.6 |

耐久一栏是镐、斧、铲、刀、锤、锄和镰刀的，三种好青铜的别的工具也是铜的两倍起。**青铜砧**要 1000 单位，从头到尾只能倒同一种青铜。铜和青铜在铜砧上就能打，[铁](#打铁)要青铜砧。

### 维修和回收

- **修**：主手拿旧了的金属工具或金属甲，副手拿铜锤以上的锤子，对着空的砧按住右键 2 秒。修铁器要青铜锤和青铜砧。要同一种金属的碎块（铜也能用矿粒）：工具 5 个，剪刀 3 个，金属甲 20 个。
- 每次都修到满，但是上限比新的低 5%，修几次就低几回。锻打的还是锻打的。
- **拆**：和凿子一起放进合成格，得七成碎块，新旧一样。工具 14 块，金属甲 56 块（板甲用了 120 块的料，也只还这么多），砧是 7 块锭。凿子自己拆不了。

### 铜工具和武器

头放在上面，树枝放在下面，和石器一样装柄。表里是铸造的耐久，锻打的再多一半。

| 工具 | 耐久 | 用途 |
| --- | --- | --- |
| 铜镐 | 400 | 2 级，速度 5，挖得动铜、锡、锌、铋、银、金的矿 |
| 铜斧、铜铲、铜刀 | 400 | 速度 5 |
| 铜锤 | 400 | 锻打、夯土，做铜栅栏和铜闸门 |
| 铜锄 | 400 | 一次翻一排 3 格 |
| 铜镰刀 | 400 | 右键收 3×3 的熟庄稼，左键割 3×3 的草 |
| 铜锯 | 300 | 一根原木得 6 块木板，斧头只有 4 块 |
| 铜凿 | 300 | 锭和锻件拆成 20 块碎块，别的见[维修和回收](#维修和回收) |
| 铜剪刀 | 200 | 只能锻打，所以能剪 300 次。不装柄，只用半块锭，另一半变成碎块还给你 |
| 铜剑 | 350 | 刺中 4 点伤害，每 0.5 秒一次，够得着 3 格，不能投 |
| 铜矛 | 350 | 刺 4.5 点，投 7 点 |

探矿镐的用法见[探矿](#探矿)。铜蹄铁和马具现在还派不上用场，先收着。

### 水渠、铃铛和铜栅栏

每一种都在合成格里做，要写铜锤的配方，石锤代替不了。

| 产物 | 材料 |
| --- | --- |
| 水渠 4 段 | 4 块圆石、1 块铜碎块 |
| 铜闸门 | 1 块铜锭、2 块圆石、铜锤 |
| 铜栅栏 4 个 / 铜栅栏门 | 1 块 / 2 块铜锭、铜锤 |
| 铜食槽 / 铜水槽 | 3 块 / 4 块铜锭、铜锤 |
| 马具 | 1 块铜锭、2 张生皮、1 根绳子 |

- **水渠**和耕地一样高，挨着同一高度的淡水就会有水，沿着渠最远流 48 格。渠里的水和湖边的水一样能浇地，但是不能舀，动物也不喝。冬天不结冰。
- **铜闸门**接在渠上，右键开关，关上以后下游就断水。
- **铃铛**按住右键挂在自己养的羊、山羊、牛和猪身上，空着双手按 Shift + 右键取下来。走动时会响，在地图上看得见，没有圈也只在 16 格以内走动，受惊会跑出去，平静后自己走回来。
- **铜栅栏**更结实，和木栅栏互相连接。铜食槽和铜水槽装的是木头的两倍。

### 煤和耐火砖

| 煤 | 深度 | 镐 | 锻炉里一块烧 | 坩埚 | 锭和锻件 | 鼓风以后 |
| --- | --- | --- | --- | --- | --- | --- |
| 褐煤 | 6–32 格 | 青铜 | 0.75 小时 | 1100°C | 600°C | 1000°C |
| 黑煤 | 16–56 格 | 铁 | 1 小时 | 1200°C | 700°C | 1150°C |
| 无烟煤 | 32–80 格 | 铁 | 2.3 小时 | 1200°C | 720°C | 1200°C |
| 木炭 | 自己烧 | – | 半小时 | 1300°C | 750°C | 1232°C |

三种煤都长在砂岩和石灰岩里，无烟煤在板岩里也有。没有煤也能一路走到铁：木炭比它们都热。

煤层紧下面那一层是灰白色的**耐火黏土层**，用铲子挖，一格 4 份耐火黏土。附近没有煤层，就用 4 份黏土和 1 块石英碎片合成 4 份。4 份耐火黏土合成一摞生耐火砖，进坑窑烧成耐火砖。

### 块炼炉

铁要 1482°C 才化，没有坩埚热得到，所以铁不能铸。块炼炉把矿石炼成带渣的铁块。

- **炉子**：2 摞耐火砖中间夹 2 份耐火黏土。**烟囱**：1 份耐火黏土放在 1 摞耐火砖上面。烟囱放在炉子顶上，没有它点不着。
- **装料**：右键倒铁粒，每 20 粒出一个铁块，一炉最多 6 个；每个铁块再加 1 份木炭、黑煤或无烟煤。矿料和燃料各只能放一种。点火以前空手右键全部取回。
- **烧** 10 小时，走开、睡觉、下雨都不要紧。拆了烟囱马上熄，料还在，装回去再点就接着烧。
- **出炉**：副手拿木钳，空着主手右键全部取出。铁块刚出来是 900°C。
- 铁碎块也能当矿料，一样 20 份一个。

### 打铁

- 铁要 3 级的砧和锤子，也就是[青铜](#青铜)的，741°C 以上才打得动。木炭的余火只有 750°C，敲不了两下就凉。**兽皮风箱**（3 张生皮、3 块木板、1 根绳子）面朝锻炉紧挨着放下，右键压几下，余火就升到 1232°C。[小风箱](#制革)压一下顶它两下。它也让坩埚热得快一倍。
- **除渣**：把烧热的铁块放上青铜砧，黑的是渣，用劈开切掉，再把铁赶进绿框里，得一块铁锭。渣没了，铁一点不少。
- **铁器**只能锻打，形状和青铜一样，另有长柄镰。

| | 等级 | 速度 | 耐久 | 其他 |
| --- | --- | --- | --- | --- |
| 镐、斧、铲、刀 | 4 | 8 | 1600 | 铁镐挖得动黑煤和无烟煤 |
| 锤、锄、镰刀、长柄镰 | 4 | – | 1600 | 长柄镰一次收 5×5，要 3 根树枝 |
| 锯、凿、探矿镐 | 4 | 探矿镐 4.8 | 1200 | |
| 剪刀 | 4 | – | 800 | |
| 剑、矛 | 4 | – | 1400 | 剑刺 6，矛刺 6.5、投 10.5 |

铁器都是锻打的，所以实际耐久再多一半，速度再快一成：一把铁镐是 2400 次、8.8。

- **铁砧**是 4 级，分上下两半打，一半 5 锭。先放一块烧红的锭选形状，再把另外 4 块烧红的锭右键一块块加上去，一起打成形。两半和一把 3 级锤子合成铁砧。[打钢](#渗碳炉和钢)非它不可。

### 动力锤

1 个青铜大锤头（浇 100 单位或锻一块锭，劣质青铜不行）、2 根原木、4 块木板和 1 根木轴合成。面朝前放下，锤头伸到前面一格，那里放一座青铜砧；轴从左右两侧接进来。3 kW，4 转/分就能动，10 转/分最合适，每圈砸 3 下，所以直接接在风车主轴上。把烧热的铁块放上砧，十来下就是一块铁锭，掉在砧前面。砧上放一块烧热的铁锭，不用选形状，它就打成一块铁板。它不打工具。前面换成铁砧，也能打[泡钢](#渗碳炉和钢)和钢板。

### 粉碎和耐火砖墙

炼钢的炉子要一连烧好几天，墙要用掺了矿粉的耐火砖砌。

| 矿 | 长在 | 镐 | 粉碎它的锤子 |
| --- | --- | --- | --- |
| 石英碎片 | 石英脉 | 1 级 | 3 级，青铜 |
| 铝土矿 | 砂岩、石灰岩，4–48 格深 | 2 级，铜 | 3 级，青铜 |
| 橄榄石 | 安山岩、玄武岩 | 3 级，青铜 | 4 级，铁 |
| 钛铁矿 | 安山岩、玄武岩、花岗岩，40–112 格深 | 4 级，铁 | 5 级，钢 |

- **手工**：一手拿矿块，一手拿锤子，对准砸矿台按住右键，4 秒一块，出 1 份粉。
- **粉碎机**：机架（4 根原木、2 块木板、1 根木轴、1 座砸矿台）加一副锤头帽合成。锤头帽是一块锭在砧上打的，青铜、铁、钢三种，砸得动什么和同样的锤子一样。3 kW，15 转/分就能动，60 转/分时比手快 4 倍，轴从左右两侧接。上排放矿块，下排出粉，金属矿块也能放。粉碎机加一把 2 级锤子拆回机架和锤头帽。
- **砖**：8 份耐火黏土加矿粉合成一摞生砖，坑窑烧好，敲下来是 4 块耐火砖墙。

| 档 | 矿粉 | 每炼一炉钢，每块烧裂的机会 |
| --- | --- | --- |
| 一档 | 2 份石英粉，或 1 份铝土粉 | 10% |
| 二档 | 1 份铝土粉、1 份橄榄石粉 | 5% |
| 三档 | 1 份铝土粉、1 份钛铁粉 | 0.1% |

烧裂的墙留在原处，敲下来得 1 份耐火黏土，要换一块新的。一档就能炼钢，三档要先有钢锤。

### 渗碳炉和钢

整座炉子长宽高都是 3 格：中间下层是**炉排**（2 块铁锭、1 摞耐火砖），上面是**石棺**（20 块石头和一把凿子），正面是两格高的**炉门**（4 块铁锭和一把锤子），其余 23 格全是耐火砖墙，角上和顶上也要。准星写着缺哪一块，那一格还有橙色的框。

- **装料**：打开门，右键石棺放铁锭，最多 16 块，再放一样多的木炭或焦炭，最后用 1 份耐火黏土封口。没封口不闷。
- **烧**：右键炉排放煤，木炭、焦炭和三种煤都行，最多 30 小时，同一块煤烧的时间是锻炉里的 4 倍。点火，关门，闷 120 小时，也就是 5 天，每天要添一次煤。火灭了添煤再点，接着往下闷。门开着或者墙破了，煤照烧，时间不算。离开和睡觉都照算，雨浇不灭。
- **取**：副手拿木钳，空手右键石棺，取出泡钢。还没好的时候潜行右键能提前打开，料都还给你，时间和封口的黏土白费。
- **焦炭窑**：石棺里不放铁放煤，封口闷 12 小时。褐煤 2 块出 1 块焦炭，黑煤 4 块出 3 块。焦炭是最热的燃料：坩埚里 1340°C，锻炉里一块烧 1.25 小时。
- **钢锭**：泡钢带着渣，和铁块一样打，要 4 级的砧和锤子，也就是铁的，801°C 以上才打得动。刚出炉有 950°C，趁热就能打；凉了再烧，离不开风箱。动力锤也能打，前面要放铁砧。

| | 等级 | 速度 | 耐久 | 其他 |
| --- | --- | --- | --- | --- |
| 镐、斧、铲、刀 | 5 | 10 | 3200 | |
| 锤、锄、镰刀、长柄镰 | 5 | – | 3200 | |
| 锯、凿、探矿镐 | 5 | 探矿镐 6 | 2400 | |
| 剪刀 | 5 | – | 1600 | |
| 剑、矛 | 5 | – | 2800 | 剑刺 7.5，矛刺 8、投 12.5 |

和铁器一样都是锻打的，耐久再多一半，速度再快一成。钢砧 5 级，两半各 5 锭，眼下没有非它不可的用处。钢碎块只能拿来修，回不了炉。

### 淬火和回火

只有铁和钢的工具头、武器头能淬，要在装柄以前。装好以后好处一直都在，维修也不掉。

- **淬火**：在锻炉里鼓风烧到 815–1050°C，用木钳夹出来，对着水或者装着水的木桶右键。光着淬加速度和伤害，裹了泥再淬加耐久。裹泥是合成格里工具头加 1 份耐火黏土。
- **回火**：550–700°C 时从锻炉里夹出来，放着凉透，约 1 小时。留在熄了火的锻炉里凉也一样，看的是熄火那时候多热。下一次淬裂的机会退回一级，速度和伤害少 2%，耐久不少。

| 第几次 | 会裂的机会 | 裹泥：耐久 | 光着：速度和伤害 |
| --- | --- | --- | --- |
| 1 | 5% | +20% | +10% |
| 2 | 10% | +37% | +18% |
| 3 | 15% | +51% | +26% |

一件最多淬三次，两种可以混。裂了只剩一半碎块。褐煤的余火正好 600°C，鼓着风 1000°C，回火和淬火都不会过头。

### 木桶和水桶

**木桶**（6 块木板、2 根绳子）装 50 升液体，另放一种东西。**水桶**（3 块木板、1 根绳子）装 10 升，陶锅 6 升，碗 1 升，都是要么满要么空。对着淡水右键打满；手拿水桶对准木桶右键倒进去或打出来；手拿要泡的东西右键放进去，空手取出来。准星写着里面有什么、能出什么、还差多少。

石灰粉、硼砂和盐放进水里当场化开。别的要封桶：蹲下，空手右键盖上盖子。封着时里面不会坏，睡觉、走远都照样算时间。退出游戏后世界的时间不走，桶也等着。做好了空手右键打开；提前蹲下打开不丢东西，时间白费。没封的桶里奶和肉照样坏。拆桶时液体流光。

| 液体 | 放进去 | 封多久 | 得到 |
| --- | --- | --- | --- |
| 淡水 5 升 | 石灰粉 1 | 当场 | 石灰水 |
| 淡水 10 升 | 硼砂 1 | 当场 | 硼砂液 |
| 淡水 5 升 | 盐 2 | 当场 | 盐水 |
| 淡水 10 升，再来一遍 | 橡树或金合欢原木 1 | 各 1 天 | 弱单宁，强单宁 |
| 淡水 1 升 | 浆果 1 | 10 天 | 果酒 |
| 淡水 2 升 | 蜂蜜 1 | 14 天 | 蜜酒 |
| 奶 3 升 | – | 12 小时 | 黄油 1 |
| 奶 5 升 | 盐 1 | 3 天 | 奶酪 2 |
| 盐水 1 升 | 生肉或生鱼 2 | 3 天 | 腌好的 2 |
| 盐水 1 升 | 能腌的菜 2 | 5 天 | 腌菜 2 |
| 淡水 2 升 | 干草 8 | 7 天 | 青贮 3，算混合饲料 |

出液体的，整桶都要变，东西不够就封不上；出东西的，剩下的液体留着。

**木槽**（5 块木板出 4 格）横着走，**陶管**（6 份黏土一捆，坑窑烧好，拆开 4 根）竖着往下走。木槽挨着淡水或者有水的水渠，出口正下方放一只敞开的空木桶，水每秒流进 2 升，满了自己停。木桶侧面装一个**木龙头**，右键开关，也能当水源。从水源到出口最远 64 格，人走远了不流。

### 制革

一张生皮出一张皮革：兔 1，羊、猪、狼 2，鹿 3，牛和熊 5。每张每次用 2 升。

1. 泡石灰水或硼砂液，封 20 小时，得泡软的皮。
2. **刮皮架**（1 根原木、1 块木板、2 根树枝）：主手拿皮，副手拿刀，按住 3 秒。
3. 泡弱单宁，封 3 天，再泡强单宁，封 4.5 天，就是皮革。
4. 附近没有橡树和金合欢，刮净的皮直接泡硼砂液，封 12 天，一步成革。

1 张皮革裁 2 根**皮带**。**皮革背包**（6 张皮革、2 根皮带）有 18 格，和手提篮只能背一个。**小风箱**（3 张皮革、3 块木板、2 份铜碎块）压一下吹 3 分钟，兽皮的吹 1.5 分钟。

### 风车和机器

| 产物 | 材料 |
| --- | --- |
| 木轴 2 根 | 1 根原木、凿子 |
| 轴承座 | 1 根木轴、2 块木板、2 根树枝 |
| 角齿轮 | 1 根木轴、4 块木板、4 根树枝 |
| 小齿轮 / 大齿轮 | 1 根木轴和 2 块木板 / 1 根木轴、4 根原木和 4 块木板 |
| 离合器 / 刹车 | 1 根木轴、2 张生皮，另加 2 根树枝和 1 块木板 / 1 根树枝和 2 块木板 |
| 风车轮毂 | 1 根木轴、4 根原木、4 份铜碎块 |
| 风车帆 | 4 块亚麻布、4 根树枝、1 根绳子 |
| 动力石磨 | 石磨、1 根木轴、4 块木板、3 根原木 |
| 锯木机 | 任意金属锯片、1 根木轴、4 块木板、2 根原木 |

- **选址**：越高、四周越空、越靠海，风越大。准星对准轮毂会写出风速和最吃亏的原因。同样的风车，山脊上比谷底快得多。12 格以内的风车互相抢风。
- **装帆**：拿着 4 面以上的帆对准轮毂按住右键，一次装 4 面，最多 8 面。空手点一下取下 4 面。帆扫过的地方不能有方块。
- **传动**：轴顺着点中的那一面伸出去，首尾相接才连得上。角齿轮转弯。小齿轮和大齿轮平行、中间隔一格，转速是大齿轮的 5.5 倍，大齿轮那根轴要多扛 5.5 倍的力。横轴连续 4 格以上要放轴承座。变速箱、皮带和铁链见[下一节](#变速箱皮带和天轴)。
- **机器**：石磨和锯木机右键打开，上排放料，下排出成品，没人看着也会做。动力石磨 5 转/分就能磨，60 转/分时比手快 4 倍；锯木机至少 100 转/分，1 根原木出 8 块木板。
- **离合器和刹车**：右键开关。离合器脱开，后面的停下；刹车刹住，整套停下。
- **出事**：轴受力超过 100% 会响会抖，12 秒后先撑不住的一段坏掉，超过 150% 只撑 4 秒，别的不受影响。歇一下不会清零，要慢慢恢复：超过 150% 受一秒，要歇三秒。风速超过 15 米/秒，没刹住的帆 90 秒后被扯走 4 面。
- 只要有一段在没加载的地方，整套就停着，回来接着转，不补算。

### 变速箱、皮带和天轴

| 产物 | 材料 |
| --- | --- |
| 变速箱 | 变速箱壳（4 根原木、4 块木板）、木齿轮组（1 根木轴、5 块木板） |
| 青铜变速箱 | 变速箱壳、青铜齿轮组（1 根木轴、2 块任意青铜锭） |
| 带轮 | 1 根木轴、2 块木板、2 根树枝 |
| 铁链 4 根 | 20 份铁碎块 |
| 吊轴承 | 1 根木轴、2 块木板、2 根树枝 |
| 飞轮 | 1 根木轴、2 块铁锭、4 根原木、2 块木板 |
| 单向离合器 | 1 根木轴、2 份铜碎块、2 张生皮、1 块木板 |
| 风暴刹车 | 刹车、2 份铁碎块、1 根树枝 |
| 往复锯 | 任意金属锯片、1 根木轴、4 块木板、2 根原木 |

- **变速箱**：箱顶箭头指着前面，挡位写的是后面比前面，动力从哪头进都行。木的两挡 1:1、1:3，青铜的多一挡 3:1。右键换挡，要等它自己那根轴慢于 3 转/分，先脱开离合器或刹住。
- **皮带和铁链**：两个带轮平行、对齐，相隔 2 到 8 格，斜着也行，中间没有东西。拿着皮带或铁链右键其中一个，自动接到最近的空带轮，每 4 格一根。空手右键取下。皮带损耗 5%，最多传 2000 N·m，再多就打滑：后面的机器停几台，冒烟、尖叫，不会断。它只管同一转速的那一段，后面再降速，那里的齿轮照样会过载。铁链损耗 2%，传 4500 N·m，再多就断。
- **天轴**：轴走在天花板下面，用吊轴承挂着，和轴承座一样每 4 格要一个。每台机器一个带轮、一个离合器，皮带斜着下来。动力锤直接接在变速箱前面的慢轴上，两台锤加起来超过木齿轮的上限，第二台最好再接一座风车。
- **飞轮**让转速稳，减小动力锤的冲击，风小了还能让干着活的机器再撑一会儿。装在快的轴上效果好得多，代价是起步和刹停更慢。
- **单向离合器**只让力从背面走到正面，哪座风车慢了、刹住了就自己松开，所以两座风车可以带同一间作坊。**风暴刹车**遇到 15 米/秒以上的风自己刹住，小到 12.75 以下再松开。
- **往复锯** 15 转/分就能动，60 转/分时 4 秒锯一根原木，也出 8 块木板。停着时右键动力锤，凸轮错开半拍，两台锤的冲击互相抵消。
- **谁先出事**：皮带打滑，铁链断，齿轮崩齿（5500 N·m，青铜变速箱 5800），最后才断木轴（6000）。只有出事的那一段发红、发抖。齿轮只剩木板，变速箱掉出空壳，木轴捡起来还能用。对着有毛病的传动按 H，手册的《传动诊断》写着眼下卡在哪里、在哪个方向几格。

### 水车、泵和作坊

| 产物 | 材料 |
| --- | --- |
| 水车 | 1 根铁轴、8 块木板 |
| 螺旋压榨机 | 1 根木轴、4 根原木、3 块木板、1 块铁锭 |
| 机械风箱 | 1 根木轴、4 块木板、3 张皮革、5 份铁碎块 |
| 螺旋泵 2 节 | 1 根木轴、6 块木板、5 份铜碎块 |
| 铁轴 4 根 | 2 块铁锭、铁锤 |
| 铁轴承座 / 铁吊轴承 | 1 根铁轴、2 块木板、10 份铁碎块 |
| 铁小齿轮 / 铁大齿轮 | 1 根铁轴、20 份铁碎块 / 1 根铁轴、4 块铁锭、20 份铁碎块 |
| 铁角齿轮 | 1 根铁轴、4 块木板、20 份铁碎块 |
| 铁变速箱 | 变速箱壳、铁齿轮组（1 根铁轴、2 块铁锭） |
| 钢链条 4 根 | 20 份钢碎块 |
| 漏斗 / 溜槽 2 段 | 5 块木板、2 份铜碎块 / 3 块木板 |

- **水车**横着装在轴上，四周一圈要空着。世界里的水不会流，要自己挖渠：
  - 水渠从湖里引出来，渠尾正好停在轮轴正上方（高 2 格）、顺着轮子的方向，水落进水斗，最多 3 kW。在湖边挖个坑，把水车放进坑里就行。
  - 水渠从正下方（低 2 格）穿过去，渠尾有落差，最多 1.5 kW。从湖到渠尾一共不超过 48 格。渠尾前面一格和它下面一格都要空着，不然水是死的。
- **水够不够**：进水口是挨着湖的那格渠，湖面至少 64 格。几座水车用同一个进水口就平分。春天 110%，夏天 75%，秋天 90%，干旱地方最多再打七折。进水口外的湖面到了结冰的时候，水车就停，凿开冰也没有用。渠上的铜闸门就是开关。动别人的渠以前先问一声：上游多一座水车，下游就少一半水。
- **并联**：水车和风车后面各放一个单向离合器，就能推同一根轴，谁停了谁自己松开。带不动的机器自己停，转得慢的先留下。
- **螺旋泵**一节一节往上叠，最多 8 节，每节 0.25 kW，20 转/分就能动，60 转/分最合适。最下面一节挨着水或有水的渠，轴从顶上或底下进。最上面一节旁边接水渠或木槽，那条渠就和挨着湖一样，停转 30 秒以后才干。旁边的水渠和木槽全被闸门关住，泵就歇着。海水不进渠。不接水渠、留一面空着，就把 600 格以内的一潭水抽干，60 转/分时每 4 秒一格。泵抽上来的水推不动水车。
- **螺旋压榨机**做榨油机的一切活，轴从顶上进，4 转/分就能动，15 转/分时比手快 4 倍。压榨机和榨油机都能架在敞开的木桶上，2 份浆果榨 1 升**果汁**流进桶里。果汁一碗 90 饱食度，敞着 96 小时不新鲜，封 5 天变成果酒。
- **机械风箱**面朝锻炉，轴从两侧穿过，15 转/分以上就一直有风。
- **铁传动件**损耗是木头的一半，铁轴撑得住 12000 N·m，铁齿轮 11000，铁变速箱三挡 11600，钢链条 9000。能和木头的混着用。离合器、刹车、飞轮和带轮只有木头的，仍是 6000。
- **漏斗**每秒从正上方的容器取 1 件，往正下方送 1 件，机器只取成品、只放原料，掉在上面的东西也收。**溜槽**朝一个方向送，最多接 16 段，前面没有容器就落到下面一格。它们不挑东西，送不进去就停着，村庄里的箱子不取也不送。不碰炉子、铁砧和木桶。
- **照看**：都是右键一下，不弄也不会坏。

| | 多久 | 影响 | 怎么弄 |
| --- | --- | --- | --- |
| 轴承座、吊轴承 | 12 天 | 损耗多 3 个百分点 | 拿油脂或植物油按住右键，一份管最近的 8 个 |
| 风车帆 | 24 天 | 少 25% 的力 | 拿 1 面帆按住右键 |
| 帆上积雪 | 下满 3 小时 | 少 40% 的力 | 空手右键，天暖自己化 |
| 水车淤积 | 16 天 | 少 40% 的力 | 空手右键 |
| 皮带 | 24 天 | 最多只传 1500 N·m | 拿新皮带右键换下来，2 根旧的加 1 根麻线变回 2 根 |

新建世界时可以关掉“机械磨损”。

### 蜂窝窑、玻璃和水泥

**蜂窝窑**是一座走得进去的砖窑，一次最多烧 17 件：砖垛和瓦垛摞两层，玻璃盘、石灰石和水泥生料不能摞，只放 9 件。正中地上放**窑膛**（5 块砖、1 块铁锭），外圈 5×5 去掉四角、两格高，一面正中装铁炉门，上面盖 3×3 的顶，一共 31 块砖。普通砖和三档耐火砖都行，可以混着砌。准星对准窑膛，会写缺哪一块，并在那里画框。

- 生坯一格一件摆进去，砖垛和瓦垛能摞两层。坑窑能烧的都能烧。
- 窑膛只收三种煤、木炭和焦炭，最多 30 小时，一块烧的时间是锻炉的 2 倍。几种混着烧，按最冷的算。
- 先点火，再把最后两件放在窑膛和门之间，出来关上门，烧 10 小时。门开着、墙有缺口，煤照烧，时间不算；里面的生坯添了或者拿了就从头烧。不够热的原样留着。
- 每烧一窑，每块砖各有机会烧裂：普通砖 20%，一档耐火砖 10%，二档 5%，三档 0.1%。裂了的敲下来换新的。

| 生坯 | 材料 | 要多热 | 得到 |
| --- | --- | --- | --- |
| 生砖垛 | 8 份黏土，2×2 每格 2 份 | 什么煤都行 | 4 块砖 |
| 生瓦垛 | 5 份黏土，上面一行，下面左右各一 | 什么煤都行 | 4 块陶瓦 |
| 石灰石堆 | 4 块石灰石碎块 | 1000 °C | 8 份石灰粉 |
| 玻璃料 | 4 份沙、1 份石灰粉 | 1200 °C，黑煤以上 | 4 块玻璃 |
| 水泥生料 | 4 份石灰粉、4 份黏土 | 1300 °C，木炭或焦炭 | 2 份熟料 |

砖和瓦坑窑也能烧，一次一垛，第一座窑的砖就这么来。

- **玻璃窗**：3 块玻璃做 8 扇，贴在一格的边上，封得住房间，透光。
- **玻璃罐**：3 块玻璃、1 份蜂蜡，6 格，食物坏得只有箱子的四分之一快，和地窖叠加。
- **温室**：长宽高都不超过 14 格的封闭房间，头顶有照得到天的玻璃。天花板全是玻璃时里面多 10 °C，占一半就多 5 °C，最多帮到 20 °C，夏天不会热坏庄稼。实测亚麻一年能长的日子从 67 天变成 100 天，收 3 茬变成 5 茬。雨进不来，要自己浇水。
- **水泥**：熟料用石磨磨。1 份水泥、2 份沙、2 份砾石、1 桶水做 8 块**混凝土**，桶还给你；3 块混凝土做 6 块台阶。
- **路面**：2 块混凝土、1 份砾石做 4 块，在上面走和跑都快 30%。

### 颜料和染色

颜料有十六色。石磨磨花：虞美人红、矢车菊蓝、蒲公英黄、帚石楠紫、兰花品红，一朵一份；赤铁矿块磨红、孔雀石块磨绿，一块 4 份；木炭磨黑。1 份石灰粉合成 2 份白。5 升弱单宁加 1 份石灰粉当场出 4 份棕。别的颜色用两种颜料合成 2 份。

8 块玻璃、陶瓦、白灰泥、白布块或羊毛地毯加 1 份颜料，染成 8 块。白灰泥 4 块要 4 份沙、2 份石灰粉，白布块 1 块要 2 块毛布。布衣、毛布衣、棉甲和皮甲在合成格里加 1 份颜料换颜色，新旧不变，补了也不掉色。

### 动力织布机

4 块木板、1 根木轴、1 台织布机、10 份铁碎块和 1 根皮带合成。1 kW，15 转/分起，60 转/分最快。放进去什么就织什么，能接漏斗：

| 放进去 | 得到 | 手工 |
| --- | --- | --- |
| 2 份亚麻纤维 | 1 块亚麻布 | 纺两次、织一次，12 秒 |
| 2 份羊毛 | 1 块毛布 | 12 秒 |
| 4 根芦苇 | 1 根绳子 | 6 根芦苇 |
| 20 份亚麻线 | 1 面风车帆 | 4 块亚麻布、1 根绳子、4 根树枝 |
| 4 个毛线 | 3 块地毯 | 2 块 |

额定转速下一天（48 分钟）能织 960 块布，手工不停手是 240 块。

### 挖掘与工具

生存模式下，按住左键时，方块上的裂纹会随挖掘进度加深。挖掘秒数等于方块硬度除以工具速度。工具种类匹配才有加速效果，例如用斧头砍木头、用铲子挖土。没有等级要求的方块也可以徒手挖，速度按 1 计算。用匹配的工具挖完一个硬度大于 0 的方块会消耗 1 点耐久。石刀、石铲、石锄和石矛有 80 点，石斧、石镐和石锤有 100 点。剩下不到 15% 时耐久条变红闪动，快捷栏上方也会提示一次。

**砍树**：拿斧头砍野生树的树干或树枝，整棵树一次砍下来，原木和树枝从各个高度往下掉。时间是单格的 √(木头格数 ÷ 1.45) 倍，30 格木头用石斧约 4.5 秒。每格木头照样消耗 1 点耐久，不够时树照样砍下来，斧头用坏。只有世界里自己长出来的树才这样，紧挨着的木屋和柱子不会跟着掉，自己放的原木仍然一格一格砍。只有一个例外：在野生树原来的位置放回同一种原木，又和这棵树连着，就仍算这棵树的一部分，会跟着一起倒。空手也只拆一格。

有等级要求的方块必须使用种类匹配、等级足够的工具。**岩石至少需要 1 级镐**，徒手挖不动。花岗岩的硬度是 6，石镐为 1 级，速度是 3，挖一格需要 2 秒，掉落 2–4 块石头。

## 视角与光照

每次进入世界都从第一人称开始。右下角是主手，左下角只在副手有物品时显示。拿着东西时只画东西，空手才画手臂，手和手臂连成一个方块，不单独画手指。位置、挥动和切换的动作与 Minecraft 相近，对着空处按左键也会挥一下。走路时手上下起伏，转头时略微滞后。拉弓、进食、瞄准石矛和举盾各有姿势。调整世界视野时，手部的垂直视场角保持 70°。按 **F5** 切到背后或正面，镜头最远离眼睛 4 格，遇到墙壁或低顶会自动拉近。空间太窄、头部会挡住画面时，人物暂时隐藏。

人物身材修长，躯干、手臂和腿都分段，肘、腕、膝、踝都会弯。走、跑、潜行、跳跃、落地、踩水、涉水和游泳各有动作，拿东西、拉弓、投矛、钓鱼和进食用上半身，可以和腿的动作同时进行。

第一人称和背后视角都从人物眼睛沿视线选取、挖掘和放置。正面视角仍能移动和转头，隐藏准星和选框，停用世界中的攻击与使用操作。切到正面会中断挖掘、进食、点火和投石矛。

默认垂直视场角为 70°。天空光穿过树叶和水时会逐渐减弱。平滑光照让屋檐下的地面从外向里逐渐变暗，环境光遮蔽（AO）让墙角和树干根部的阴影更明显。

**点燃的火把拿在任一只手里都能照亮周围**，不消耗燃烧时间。两手的光取较亮的一份，亮度不叠加。燃尽的火把和收进背包的火把不会发光。手持光只影响客户端画面，能穿过墙壁，不改变区块光照数据。

燃烧的火塘和坑窑发出 15 级方块光，插在地上的火把发出 14 级方块光。光向四周传播，每经过一格至少减弱 1 级。客户端分别计算天空光和方块光，再用 16×16 的光照贴图混合。封闭的洞穴里即使在白天也很暗，插上火把后，暖色的光会在岩壁上逐渐变暗，亮度随火光轻微闪动。

火塘和坑窑的火焰、火星和烟由粒子组成，随风飘动，屋里没有风。48 格以外逐渐变淡，到 64 格完全消失。

晴天正午，从头顶望向地平线，天空由蓝色渐变为淡蓝色，视距边缘的地形逐渐隐入同色的雾中。日出和日落时，太阳附近的天空会泛起橙红色的光晕。日月的轨迹随纬度和季节变化，星空随时间转动。每个游戏月依次经历新月、上弦月、满月和下弦月。

整个世界吹着同一个风，风向慢慢变化。晴天是微风，下雨时变大，风暴时最强。阵风像波浪一样扫过草地和庄稼，树叶抖动，烟、雨雪和云都顺着风走。屋里的植物不动。

立体云层顺着风向飘动。降水越强，当地的云层越密、越暗，日月和星星也会逐渐隐去。

淡水和海水共用水面动画，每 0.1 秒换一帧。水色随当地年均温度从青灰过渡到碧绿，离海越近越蓝。视线在水里走得越远，看到的就越少：浅水一眼见底，深水不见底，刚没过水面的东西依然清楚。水面比方块顶面低 1/8 格，这个高度差不影响游泳。视线没入水面后，水下雾会限制视野，能见距离从 20 格逐渐增至 56 格，约 30 秒后达到最远。夜里水下更暗，露出水面后立即恢复陆地上的视距。

## 日历、季节与天气

新世界从第 1 年 8 月 1 日或 5 月 1 日的 06:00 开始，由[开局季节](#开局季节)决定。默认现实 48 分钟过一个游戏日，每月 9 天，每年 12 个月，共 108 天。没有玩家在线时，世界时间暂停。

北半球的春、夏、秋、冬分别是 3–5 月、6–8 月、9–11 月和 12–2 月。南半球的季节与北半球相差半年。日出、日落时间随纬度和季节变化，高纬度地区会出现极昼和极夜。温带的橡树和桦树入秋后分别转为橙红和金黄，松树保持常绿。持续寒冷时，草地和树叶会呈现白霜。

气温随纬度、海拔、季节和时刻变化，通常凌晨 4 点最冷，下午 4 点最暖。湿润地区昼夜温差较小。降水强度由世界种子、位置和游戏时间共同决定。一场雨或雪最长下 3 天。平均每两天半有一次连续半天不下，够在露天烧完一窑陶器，别的间歇可能短得多。降水时天空和地形变暗，玩家所在位置低于 0 °C 时下雪，达到 0 °C 时下雨。屋顶、树冠和水面能挡住雨雪。

调试信息中的天气行例如 `第1年 07-01 12:01  夏  18.6°C  雨 0.42`。末尾数字表示降水强度，范围为 0 到 1。没有降水时显示“晴”，当地气候尚未加载时用“—”占位。

### 开局季节

新建世界时选定，建好以后不能改。通过 `--world` 新建时用 [`--season`](#命令行参数) 指定。

| 开局 | 第一天 | 当季的浆果 | 离冬天 |
| --- | --- | --- | --- |
| 夏末（默认） | 8 月 1 日 | 蓝莓，冷一些的地方还有越橘 | 4 个月 |
| 春季 | 5 月 1 日 | 野草莓，蓝莓要等到 7 月 | 7 个月 |

牛肝菌和香蒲根两个季节都有。冬天采不到浆果，夏末开局要早些存粮、盖房子。

出生点选在北半球的温带，年均温 4–18 °C。50 格以内有散落的石头和树枝、走得到的淡水，还有当季的野生食物：浆果、牛肝菌和香蒲根生吃加起来至少 800 点饱食度。找不到样样齐全的地方时，取温带里条件最好的一处，附近完全没有温带陆地才换别的气候。同一个种子换一个季节，出生点可能不同。

### 地图、淘洗、矿藏和探矿的规则

新建世界时选定，存在 `world.json` 的 `rules` 里。

| 规则 | 选项 |
| --- | --- |
| `map` | `full`（默认）；`plain` 没有任何坐标，F3 里也没有；`off` 没有地图和路标，M 和 N 不起作用 |
| `nodes` | `true`（默认）；`false` 时探矿镐只有密度一种用法 |
| `wear` | `true`（默认）；`false` 时轴承、帆、皮带和水车都不用照看，帆上也不积雪 |
| `panning` | `scarce` 淘洗的每样几率减半；`standard`（默认）；`rich` 加倍 |
| `ore` | `scarce` 矿体减半；`standard`（默认）；`rich` 加倍。矿田的位置不变 |

### 积雪与湖冰

降雪会在露天的地面和屋顶上积成厚薄不一的雪层，回暖后逐渐融化。树冠自己不积雪层，但会替下方的地面挡雪，持续寒冷时整个变白。每格可积 1–8 层雪，每层高 1/8 格。你可以踩在雪上，也可以用左键清掉这一格的积雪。**铲掉的雪只有等新的降雪才会重新积起来**，退出再进入世界也不会立即恢复。

持续低温会让淡水湖面逐渐结冰，水边的芦苇会冻在冰里，开春后恢复原样。水里放着台阶或箱子的那一格不会结冰。冰面可以行走，挖开季节性湖冰会露出淡水，天气转暖后湖冰也会融化。海水不会结冰，地形生成的永久冰不随季节融化。

## 存档

Linux 下数据目录默认为 `~/.local/share/voxelith/`，可用 `--data-dir` 更改。所有世界共用一份 `settings.json`。世界列表读取数据目录下的 `saves/<文件夹名>/`，新建时根据世界名生成文件夹名，重名时加编号。通过 `--world` 指定的目录如果在列表之外，再次打开时仍需指定路径。

服务端每 60 秒自动保存，暂停或有玩家离开时也会保存。每次保存先写入 `journal.bin`，再逐个替换文件，中途崩溃时下次打开会自动补完，不会只存下一半。地图不在里面，排在最后一张张写：写不进去时留在内存里，下次保存再试，不妨碍别的文件。退出时仍写不进去的那部分要重新探。区块、动物、掉落物和日志都带校验和，损坏时会说明是哪个文件：损坏的动物、掉落物和地图文件改名保留，世界照常打开；日志损坏时世界打不开，原件不动。关闭窗口或在终端按一次 Ctrl+C 时，客户端会等服务端完成最终保存后再退出。

```text
~/.local/share/voxelith/
├── settings.json                画面、显示和操作设置，已经学会的提示。读不懂时留一份 settings.json.damaged
├── keymap.json                  自定义键位，可选，需要自己创建
└── saves/<文件夹名>/
    ├── world.json               格式版本、名称、最后游玩时间、种子、边界、日历、开局季节、游戏时间、模式、死亡惩罚、玩家互伤、地图、淘洗和矿藏的规则
    ├── session.lock             世界运行期间的独占锁，同一个世界不能同时打开两次
    ├── chunks/<x>_<y>_<z>.bin   区块编辑记录、雪下、水里和花盆里的东西、挂着的绳子还能用几次、浆果采摘和芦苇割下的时刻、掉落物、箱子和储物罐的内容、没做完的石坯和黏土坯、告示牌的文字、火塘、坑窑和火把的状态、保存时间（调色板使用方块代码）
    ├── drops.bin                还没有加载的区块里的掉落物，第一次出现这种掉落物时创建
    ├── wildlife/<x>_<z>.bin     一列地块里的动物：每一头的性别、年龄、代数、父母、性状、体重、妊娠、喂养状态、生命和位置，每一群的存量，水里还有多少鱼，蜂箱攒到哪里
    ├── maps/<name>.<x>.<z>.bin  一个玩家的地图，每个文件是 256×256 格。只删这个目录，地形要重新探，路标还在
    ├── players/<name>.json      文件名一律小写。玩家位置、朝向、生命体征、背包、快捷栏、副手、篮子、衣服、抱着的动物、床的位置、路标、探矿读数、完成的目标和个人模式设置
    └── playlog/<name>.csv       游玩记录，只留在本机
```

`world.json` 的 `rules` 对象保存世界规则，其中 `name` 是显示名称。顶层的 `last_played` 是每次保存时更新的 Unix 时间戳（秒），`total_hours` 是已过去的游戏小时数，`stalls` 记着这一周和各个商人做了几笔买卖，按职业和物品代码记，不合理的条目在读取时丢掉。下面是种子为 1 的新世界示例。

```json
{
  "format_version": 43,
  "last_played": 1797756926,
  "total_hours": 1518.0,
  "rules": {
    "name": "松岭湖畔",
    "seed": 1,
    "border": 29999984,
    "game_mode": "survival",
    "death_penalty": "drop",
    "pvp": true,
    "calendar": {"minutes_per_day": 48.0, "days_per_month": 9},
    "start_season": "late-summer",
    "map": "full",
    "panning": "standard",
    "ore": "standard",
    "nodes": true,
    "wear": true
  },
  "stalls": []
}
```

**仅支持存档格式 43，其他版本无法打开，也不提供迁移。** `rules.start_season` 是 `"late-summer"` 或 `"spring"`，决定新世界的日期和出生点，建好以后不要改。玩家文件中的 `inventory.offhand` 保存副手物品，`inventory.basket` 和 `inventory.bag` 保存篮子和里面的东西，`inventory.garments` 保存穿着的衣服，顶层的 `bed` 是重生的床，没有就是 `null`。`world.json` 里一天的长度必须是 10–120 分钟，一个月 3–30 天，超出范围的世界会显示“无法读取”和原因。`deeds` 记着得到过的每种物品和做到过的事，手册的目标按它打勾。

`playlog/<name>.csv` 记录生存模式下每个玩家的进度，用来调整前期节奏，删掉不影响游戏。它记下第一次得到石刀、石斧、手提篮、烤牛肝菌、储物罐和第一次点着火的时间（是不是第一次以玩家文件的 `deeds` 为准），超过 5 分钟没有新发现的时段，死因，以及每个游戏日饱食度、燃料和工具耐久的进出和装不下东西的次数。

`rules.border` 指定 X 和 Z 轴上正负两个方向的边界，默认距原点 29,999,984 格，至少是 1。玩家的位置在边界外或生命数值不合理时不能进入，提示会写明是哪个文件。区块大小为 32×32×32，方块高度为 Y = 0–383，海平面为 Y = 160。没有存档的区块按需重新生成。区块文件损坏时，那 32×32×32 格显示为空，但挡路、不能编辑，原件不会被覆盖。玩家的身体就在损坏的地方时不能进入。自然积雪和湖面冻融不会单独产生区块存档，玩家铲雪和破冰的记录会随区块保存。

世界目录必须在支持文件锁的磁盘上，否则不能打开、改名或删除。`chunks`、`players`、`wildlife` 和 `maps` 必须是真的目录，不能是链接。

重新加载区块时，服务端按经过的游戏时间补算火塘和烤炉的燃料、烤制和炖煮的进度，以及坑窑和火把的剩余时间，不补算这段时间的雨水影响。耕地和庄稼逐小时补算，雨、雪和气温都算在内，结果和一直留在旁边一样。耕地在玩家改动同一列、庄稼换阶段时以及每 12 个游戏小时存一次，崩溃后从上次的记录接着补算。

客户端和服务端必须使用相同的**协议 v49**，内容包的规则也必须一样：`Welcome` 带着内容包 JSON 的指纹，不同就拒绝进入。指纹算上包的先后，不算翻译、手册、世界生成、贴图、声音、人物动作和只有客户端读的动物模型。`PlaceBlock`、`Interact` 和 `Hold` 的 `slot` 字段，以及 `InventoryAction::Swap` 的 `with` 字段，都用 `HeldSlot` 指明快捷栏格子、副手或背着的篮子，篮子只能用来放置。`PlaceBlock` 和 `Interact` 还用 `expected_item` 携带点击时该格的物品 ID，空手为 `None`。服务端发现物品不符就拒绝操作并同步背包。仅切换选格时，放置仍从原格扣除。雪下的植物和水里的东西通过区块快照 `ChunkData.cells.inner`、单格修改 `BlockChanged` 和批量更新 `BlockBatch` 同步。门和栅栏的每种样子都有自己的方块编号，开关门就是普通的方块变化。选了形状的石坯和黏土坯、砧上的铜、用过的模具和告示牌的文字都记在 `ChunkData.notes` 里。坯之后的每次变化用 `BlankChanged` 发送，砧和模具的变化用 `AnvilChanged` 和 `CastChanged` 发送，敲锤子用 `CraftAction::Strike`，带着打法和方向。告示牌的文字由玩家用 `WriteSign` 提交，服务端检查后用 `SignChanged` 通知。耕地的水分、养分和停长原因记在 `ChunkData.farms` 里，之后每小时有变化的用 `FarmBatch` 发送。区块快照、方块、坯和告示牌文字的变化以及卸载都通过 `TerrainEvent` 按发生顺序发送，风车和传动件按网络和列各有一个复制实体：`ShaftParts` 是部件和齿比，只在有人改动后重发，`ShaftPace` 是转速、受力、风速和机器状态，每秒最多三四次，客户端自己把角度转下去。离开视野的地形按整列卸载，损坏的一层用 `TerrainEvent::Damaged` 说明。客户端来不及处理时，服务端暂缓发送新的地形。

地图由客户端画，服务端存：客户端用 `Survey` 交上一列的图，用 `SheetRequest` 要一张图幅，服务端用 `SheetData` 回复，同一张在路上的几个请求共用一条。`whole` 为假是说现在读不了，客户端隔 2 到 32 秒再问，连第一次最多 6 次。世界规则允许地图时，每个 `Survey` 都有一条 `SurveyReceipt`，只说明处理过了，超出限额或太远的不会收下；`WaypointRequest` 新建、修改或删除路标，服务端用 `WaypointList` 发回全部路标。这些消息暂停时也处理，服务端只收玩家附近的列，每个玩家同时最多读 16 张图幅。进入世界时服务端用 `ReadingList` 发回以前的探矿读数。采样要世界在走：`MiningTarget` 带着探矿镐的用法，每采一个样本，服务端用 `ProspectNews` 告诉本人结果。

客户端用 `Pause` 暂停或恢复单人世界，用 `ViewDistance` 请求调整视距，服务端用 `ViewDistanceConfirmed` 回复实际视距。采摘、收获、浇水、装水、施肥、翻地、夯土以及火塘、烤炉、坑窑、堆肥箱和盐盘的单次右键操作使用 `Interact`，选择坯的形状、每敲一下或抹一下都使用 `Craft`，持续点火、进食、磨面这类加工、淘洗和投石矛使用 `HoldUse`，刺使用 `Stab`。每次按下带一个递增的 `press`，服务端提前结束时用 `WorkStopped` 原样带回。投出的石矛是带 `ItemHeading` 的掉落物，这个组件记录它的朝向。右键门或床也用 `Interact`，右键商人也是，服务端用 `StallView` 告诉这一周还剩几份，用 `WayHint` 补上他指的路：最近的村子，或者一座旧地窖，成交用 `TradeRequest`，写明位置、职业、周、买或卖、物品和最多几份，对不上就拒绝。货和价钱两端各自算出来，不用传。不能动的地方用 `LandTaken` 说明。服务端用 `BedNotice` 说明躺下、醒来或睡不了的原因，客户端用 `Rise` 起床。手册目标的完成情况由服务端判断，进入世界和有新进展时用 `Progress` 发给本人。服务端通过 `FirePit` 同步火塘和烤炉的燃料、炉温、灰和架上食物，火塘上的陶锅和里面的食材，以及坑窑还要烧多久，烧伤的伤害类型为 `Fire`，石矛为 `Spear`，冻伤为 `Cold`，狼为 `Wolf`，生肉中毒为 `Poison`，牲畜踢为 `Kick`。动物是带 `AnimalLook`、`AnimalPose` 和 `AnimalAct` 的实体，能养的还有 `AnimalCare`，写着代数、体重和缺什么。动物、掉落物、火塘和其他玩家，每个客户端只收到自己 6 列以内的。每个客户端每 tick 最多处理 64 个动作和 256 条移动，超出的一律拒绝：动作太多时重发背包，移动太多时发一次位置纠正。`PlayerPose.posture` 报告站立、蹲下、放平游泳和飞行，服务端按它决定碰撞盒和眼睛的高度。放平只在水里开始，离开水后只有头顶站不下时才能保持，屠宰、套绳、挤奶和拉弓用 `HoldUse`，其中 `Release` 是按键抬起、会把箭射出去，`Cancel` 是其他原因的中断，抱起用 `Interact`，放下用带朝向的 `SetDown`，抚摸和抱起幼崽用 `Pat`，都由服务端按位置和视线判定。`AnimalCall` 告诉附近的客户端哪里响起了什么叫声。背包和箱子的操作都使用 `InventoryRequest`，服务端按顺序发送 `InventorySnapshot`，一并返回背包和打开的箱子。客户端只重放 `ack` 尚未确认的请求。

### 切换游戏模式

完全退出游戏后，打开 `world.json`，将 `rules` 对象里的 `game_mode` 改为 `"creative"`（创造）或 `"survival"`（生存），再打开同一个世界。只想切换某个玩家时，修改 `players/<name>.json` 顶层的 `game_mode`。玩家设置优先，改回 `null` 就会跟随世界默认模式。

### 死亡惩罚

完全退出游戏后，打开 `world.json`，修改 `rules` 对象里的 `death_penalty`，再打开世界。这个设置对整个世界生效。

- `"drop"`（默认）会把快捷栏、副手、背包、篮子、合成格和鼠标上拿着的物品全部掉在死亡地点。各组物品不会合并，在已加载的区块中累计停留 30 分钟后消失。
- `"keep"` 会保留全部随身物品，重生后可以继续使用。

### 玩家互伤

新建世界时可以选，默认开。以后要改，就完全退出游戏，打开 `world.json`，把 `rules` 对象里的 `pvp` 改成 `true` 或 `false`，再打开世界。这个设置对整个世界生效。关掉以后，石矛刺到或投中别的玩家都不会造成伤害，矛照样被身体挡住，刺不消耗耐久。

### 指定截图时间

完全退出游戏后，在世界目录的 `world.json` 中修改 `total_hours`，再打开同一个世界。这个值从第 1 年 1 月 1 日 00:00 起算，默认日历下按以下公式计算。

```text
total_hours = ((年 − 1) × 108 + (月 − 1) × 9 + (日 − 1)) × 24 + 小时 + 分钟 / 60
```

例如，第 1 年 7 月 1 日正午填 `1308.0`，同一天 19:45 填 `1315.75`。进入世界后时间会继续走，存档时会写回最新值。想用同一视角对比季节，可以保留同一份 `players/<name>.json`。

## 地形与地图预览

服务端按区块列生成平原、丘陵、台地、山地、湿地和海岸。沿 Z 轴旅行可以跨越不同纬度，气温还会随海拔升高而下降。地表下有沉积岩、变质岩、火成岩和花岗岩基底。海洋和湖泊分别有静态海水和淡水。

海岸外先是沙滩和浅滩，再是缓缓下降的大陆架，大多不到 16 格深，离岸一百多格后海底才陡然落入五十多格深的深海。沙质的海底上分布着成片的礁石，隆起成台阶和沟槽。在年均温 22 °C 以上的海里，礁石由珊瑚礁代替。它沿着大陆架外缘长到水面下两三格，和海岸之间隔着沙底的潟湖，中间有沙沟可以游过去。丘陵和山地伸进海里，就成了浅滩和小岛。

温度、降雨、森林覆盖度、土壤肥力和地貌共同决定地表和植被，相邻生态逐渐过渡。寒冷地区有长着矮灌木和地衣的苔原，也有云杉与松树混生的泰加林。干草原上散布着丛生草和蒿草，沙漠里能见到仙人掌和枯灌木。在炎热地区，稀树草原上的金合欢撑开伞状树冠，湿润的雨林大树上垂着藤蔓。

每棵树都单独长成，同一树种的树干、大枝和叶团也各不相同。橡树高 12–20 格，云杉高 18–27 格，雨林里最高的树能到 31 格。

湿地接近海平面，浅水洼间可以看到泥炭或淤泥。寒冷的泥炭藓沼里长着羊胡子草和矮云杉，温带柳树沼泽的水边有芦苇和香蒲，水面上漂着睡莲。热带的红树林既能长在湿地里，也能沿着浅海扎根。

湖泊从岸边到深处长着不同的植物。芦苇和香蒲站在一格深的水里，热带湖边还有纸莎草。水面上漂着成片的睡莲和开白花的水毛茛。再往下，苦草连成水下草甸，狐尾藻、眼子菜和金鱼藻从湖底一节节长高，轮藻像毯子一样铺在深处。它们随水流轻轻摆动。每一带湖泊的植物都不一样，湖底也有砾石、沙子、淤泥和黏土之分。

海里的沙地上是海草床，温带长着细长的大叶藻，热带铺着低矮的泰来藻。礁石上是海藻。冷海里的巨藻能从 20 格深处长到水面下，连成海藻林，在岸上就能看见金色的树冠，林下是宽大的海带和暗红的红藻。暖海里是金黄的马尾藻，岸边的礁石上铺满墨角藻。水下的植物只在 5 个区块以内显示，更远处早已被水遮住。

珊瑚礁上一半以上的地方长着东西。浅处是成片的鹿角珊瑚和宽大的桌珊瑚，其间有脑珊瑚、莴苣珊瑚、皮革珊瑚和海葵，坡上还有随水摆动的海扇和海鞭，以及管状和桶状的海绵。珊瑚徒手就能采下。把它和礁石一起带回家，就能在自己的水池里造景。海滩和海底的沙子上能捡到扇贝、海螺和蛤蜊的壳，浅海里还有海星。

湿润的温带草地上长着高低错落的草和成片的野花，林下以蕨类为主。低处的草地间夹着黏土地，稀疏的草皮下露出灰蓝色的黏土。草尖能从薄雪中露出，雪融化或被铲掉后，整株植物重新显露。

在仓库根目录运行以下命令，可以预览种子 1 在原点周围的地形，无需启动客户端。

```sh
cargo run --release -p voxelith-worldgen --example map -- --seed 1 --x -2048 --z -2048 --size 4096 --out map.png --legend map.legend.svg
```

`--x` 和 `--z` 指定左上角的方块坐标，`--size` 指定图片边长（像素），可用 `--width` 单独设置宽度。默认每格采样一次，`--step 8` 表示沿两个方向每隔 8 格采样一次。地图按植被下方的地表或水面着色，树根用对应原木的颜色标记。可选的 `--legend` 会按方块代码列出图中采到的地表和树种。

## 开发

提交前的检查写在 `.pre-commit-config.yaml` 里，GitHub Actions 对推送到 `main` 的提交和合并请求跑格式、clippy、全部测试、素材检查、工具脚本的测试和类型检查，以及 `cargo deny`，另在 Windows 上测试 `voxelith-core`。着色器扩展名、基准冒烟测试和 Ruff 只在提交前检查。

- 贴图、模型和声音由 `tools/` 下的脚本生成。`uv run python tools/generate.py --check` 核对素材与脚本是否一致，需要安装 `ffmpeg`。`uv run python tools/generate.py <模块>` 重新生成一部分。
- 改动 `Cargo.toml`、`Cargo.lock` 或 `deny.toml` 时，提交钩子会运行 `cargo deny check`，需要先安装 `cargo-deny`。

## 当前范围

目前只支持本地单人。时代 I（石器和陶器）已完成，时代 II（农业与畜牧）的内容也已做完，时代 III（铜与青铜）的内容也已做完，时代 IV（铁与机械）做到风车、动力石磨、炼铁、动力锤、木桶、制革、变速箱和天轴、炼钢和淬火、水车和作坊网络、窑、板甲和纺织。

- **已有**：打制石器，捏制和烧制陶器，采集、烤制和保存食物，陶锅、餐食和营养，手提篮和容器，火塘和火把，早期建材，门、栅栏和床，告示牌、脚手架、梯子、绳索和油灯，翻地、种田和夯土，地窖、粮仓和密封陶罐，体温和衣物，养分、轮作和堆肥，磨面、烘焙、榨油、制糖、制盐和腌制，石矛和弓，九种动物、狩猎、陷阱、养殖和选种，养蜂和钓鱼，木甲、金属甲和木盾，地图和路标，淘洗，遗迹、地下室和破罐，岩层、矿脉和含矿小石，洞穴，木炭、铸造和锻打，铜工具和武器，水渠和铃铛，剪羊毛和纺织，探矿和采矿，青铜、维修和回收，商人、营地和聚落，风车、传动和机器，煤、块炼炉、铁工具和动力锤，粉碎机、渗碳炉、钢工具和淬火，水车、螺旋泵、压榨机、漏斗和机器的维护，蜂窝窑、玻璃温室、水泥和路面、染色、动力织布机、分层板甲，房间判定，两种开局季节，手册。
- **还没有**：马和畜力、烟熏、蜡烛、河流、多人联机。

客户端使用双精度世界坐标和浮动渲染原点。方块纹理放大时保持像素清楚，只在像素边缘的一个屏幕像素内过渡，植物和树叶是双面卡片拼成的立体模型，远处只画一半卡片，水面半透明。天空颜色和地形亮度随时间和降水变化。尚未加入实时阴影、反射或闪电。

设计背景见[参考项目调研](docs/research/2026-12-18-reference-survey.md)、[M1 地形设计](docs/superpowers/specs/2026-12-18-m1-terrain-design.md)、[M2a 时间、季节与天气设计](docs/superpowers/specs/2026-12-19-m2a-time-weather-design.md)、[M2b 雪与冰设计](docs/superpowers/specs/2026-12-19-m2b-snow-ice-design.md)、[R1 光照与着色设计](docs/superpowers/specs/2026-12-19-r1-lighting-design.md)、[M3a 物品与背包设计](docs/superpowers/specs/2026-12-19-m3a-items-design.md)、[M3b 生命设计](docs/superpowers/specs/2026-12-19-m3b-vitals-design.md)、[M3c1 光与火设计](docs/superpowers/specs/2026-12-19-m3c1-fire-light-design.md)、[U1 菜单、存档与设置设计](docs/superpowers/specs/2026-12-20-u1-menus-settings-design.md)、[多语言设计](docs/superpowers/specs/2026-12-20-i18n-design.md)、[容器与鼠标操作设计](docs/superpowers/specs/2026-12-21-container-interaction-design.md)、[键位表设计](docs/superpowers/specs/2026-12-21-keymap-design.md)、[地表植被设计](docs/superpowers/specs/2026-12-21-ground-vegetation-design.md)、[群系设计](docs/superpowers/specs/2026-12-21-biomes-design.md)、[多色建材设计](docs/superpowers/specs/2026-12-21-colored-blocks-design.md)、[植被与树木设计](docs/superpowers/specs/2026-12-23-flora-design.md)、[湖泊与含水方块设计](docs/superpowers/specs/2026-12-23-lakes-design.md)、[打制石器设计](docs/superpowers/specs/2026-12-24-knapping-design.md)、[黏土和陶器设计](docs/superpowers/specs/2026-12-24-pottery-design.md)、[营地设计](docs/superpowers/specs/2026-12-25-camp-design.md)、[时代 I 验收版设计](docs/superpowers/specs/2026-12-25-era-one-design.md)和[狩猎设计](docs/superpowers/specs/2026-12-26-hunting-design.md)。
