# Superpowers 文档索引

本文件是 `specs/` 与 `plans/` 下每份文档的状态索引。状态取值：`现行`、`部分现行`、`已被取代`、`已废弃`、`历史`。

## Specs

| 文件 | 状态 | 说明 |
|---|---|---|
| [specs/2026-12-18-m0-foundation-design.md](specs/2026-12-18-m0-foundation-design.md) | 部分现行 | M0 地基：crate 划分、区块存储、内容包、协议、服务端权威、朴素渲染。平地生成器、f32 坐标、只按 `solid` 剔除面、world.json 格式 1 已被 [M1 地形设计](specs/2026-12-18-m1-terrain-design.md) 取代；视觉约束、只按朝向给顶点固定亮度的"光照"已被 [R1 光照设计](specs/2026-12-19-r1-lighting-design.md) 取代；`pack.json` 的 `version` 字段和方块的 `behaviors` 字段已删除（2026-12-19 全局 review）；M3 生存路线图已于 2026-12-21 废弃 |
| [specs/2026-12-18-m1-terrain-design.md](specs/2026-12-18-m1-terrain-design.md) | 部分现行 | M1 无限地形：区域地图、纬度气候、3D 密度地貌、岩层、地表层、静态水、树、世界边界、f64 坐标、浮动原点、三层渲染。world.json 格式 2、`Welcome.spawn`、`Latitude` 所在 crate 已被 [M2a 设计](specs/2026-12-19-m2a-time-weather-design.md) 取代；面剔除规则（邻居须为不透明且整格）由 [M2b 设计](specs/2026-12-19-m2b-snow-ice-design.md) 更新；视觉约束、无光照材质与顶点颜色明暗已被 [R1 光照设计](specs/2026-12-19-r1-lighting-design.md) 取代；水下全屏色调已被 [R2 设计](specs/2026-12-19-r2-sky-water-design.md) 的水下雾取代；密度八度改为 8 个、噪声通道重新编号（2026-12-19 全局 review，生成结果改变） |
| [specs/2026-12-19-m2a-time-weather-design.md](specs/2026-12-19-m2a-time-weather-design.md) | 部分现行 | M2a 时间与天气：共享 climate crate、日历、太阳、运行时温度、确定性降水、气候同步、天空与亮度、季节和霜冻上色、降水面片、HUD。world.json 格式 3 和协议 v3 已被 [M2b 设计](specs/2026-12-19-m2b-snow-ice-design.md) 取代；地形材质亮度系数（夜间与降雨变暗）和 `vertex_color = face_shade × tint` 已被 [R1 光照设计](specs/2026-12-19-r1-lighting-design.md) 的光照贴图取代；天空清屏色已被 [R2 设计](specs/2026-12-19-r2-sky-water-design.md) 的天空穹顶与雾色取代 |
| [specs/2026-12-19-m2b-snow-ice-design.md](specs/2026-12-19-m2b-snow-ice-design.md) | 部分现行 | M2b 雪与冰：方块形状系统（盒子、碰撞、射线、自动跨步）、确定性积雪潜力实体化为真实雪层、季节湖冰、环境变化不弄脏区块、玩家抵消量、BlockBatch、协议 v4、存档格式 4；存档格式 4、协议 v4 和 `EditAction::Break` 已被 [M3a 设计](specs/2026-12-19-m3a-items-design.md) 取代 |
| [specs/2026-12-19-r1-lighting-design.md](specs/2026-12-19-r1-lighting-design.md) | 部分现行 | R1 光照与着色（对标 MC）：客户端天空光引擎（voxelith-light）、平滑光照与 AO、光照贴图片元着色器、方向阴影、70° 视场角、随机旋转、草侧面覆盖层、F3 调试信息；只计算天空光的限制和 16 项光照贴图已被 [M3c1 光与火设计](specs/2026-12-19-m3c1-fire-light-design.md) 取代 |
| [specs/2026-12-19-r2-sky-water-design.md](specs/2026-12-19-r2-sky-water-design.md) | 现行 | R2 天空与水（对标 MC）：天空穹顶与日出日落光晕、逐像素匹配穹顶颜色的距离雾、日月星（随纬度季节）、随天气变化云量的立体云、按温度上色的动画水与流体层、水面降低、水下雾 |
| [specs/2026-12-19-m3a-items-design.md](specs/2026-12-19-m3a-items-design.md) | 部分现行 | M3a 物品与背包：物品/配方数据、方块硬度与掉落、工具等级、服务端计时挖掘、掉落物实体、快捷栏 10 + 背包 30 + 3×3 合成、生存/创造模式、地面散落物、存档格式 5、协议 v5；存档格式 5 和协议 v5 已被 [M3b 设计](specs/2026-12-19-m3b-vitals-design.md) 取代；背包鼠标操作已被 [容器与鼠标操作设计](specs/2026-12-21-container-interaction-design.md) 取代；M3 路线图已于 2026-12-21 废弃，未实现的体温、潮湿和衣物暂不继续 |
| [specs/2026-12-19-m3b-vitals-design.md](specs/2026-12-19-m3b-vitals-design.md) | 部分现行 | M3b 生命：同步生命值/饱食度/氧气和死因、摔落与溺水与饥饿伤害、死亡与重生（death_penalty 配置）、进食、按温度腐烂、蓝莓丛季节成熟与采摘、牛肝菌；存档格式 6、协议 v6、`Harvest` 和 `UseItem` 已被 [M3c1 光与火设计](specs/2026-12-19-m3c1-fire-light-design.md) 取代 |
| [specs/2026-12-19-m3c1-fire-light-design.md](specs/2026-12-19-m3c1-fire-light-design.md) | 部分现行 | M3c1 光与火（参考 MC、voxel-horizon、Veloren）：客户端方块光（高 4 位、16×16 光照贴图、闪烁）、通用动画贴图、每盒贴图、火塘燃料/烤制/雨水浇灭/烧伤、火把燃尽、支撑掉落、弓钻点火、`Interact`/`HoldUse`。存档格式 7 和协议 v7 已被 [U1 菜单、存档与设置设计](specs/2026-12-20-u1-menus-settings-design.md) 中的存档格式 8 和协议 v8 取代；后续的 M3c2 体温已于 2026-12-21 废弃 |
| [specs/2026-12-20-u1-menus-settings-design.md](specs/2026-12-20-u1-menus-settings-design.md) | 部分现行 | U1 菜单、存档与设置：主菜单、世界列表（新建/重命名/删除，name 与 last_played）、单人暂停（pausable 服务器、Pause 消息）、设置（视距/视野角/亮度/全屏/垂直同步/界面缩放/灵敏度/反转 Y，settings.json）、AppState 会话状态机与清理、系统字体渲染、存档格式 8、协议 v8；写死的中文界面文字、默认世界名和“不做语言切换”已被 [多语言设计](specs/2026-12-20-i18n-design.md) 取代；协议 v8 和逐文件保存已被 [存档批次与地形事件设计](specs/2026-12-21-save-journal-terrain-events-design.md) 取代；存档格式 8 已被 [容器与鼠标操作设计](specs/2026-12-21-container-interaction-design.md) 的格式 9 取代 |
| [specs/2026-12-20-i18n-design.md](specs/2026-12-20-i18n-design.md) | 现行 | 多语言：界面文字 `assets/lang/` 与内容包方块、物品名 `lang/` 分开存放、中英文、跟随系统或在设置中切换语言、`settings.json` 的 `language` |
| [specs/2026-12-21-save-journal-terrain-events-design.md](specs/2026-12-21-save-journal-terrain-events-design.md) | 部分现行 | 存档批次与地形事件：同一时刻的区块、玩家和世界时间先写日志再替换文件，崩溃后自动补完；世界独占锁；校验通过后才创建世界；区块快照、修改、卸载和气候合并为一个有序的 `TerrainEvent`。协议 v9 已被 [容器与鼠标操作设计](specs/2026-12-21-container-interaction-design.md) 的协议 v10 取代 |
| [specs/2026-12-21-container-interaction-design.md](specs/2026-12-21-container-interaction-design.md) | 部分现行 | 容器与鼠标操作：MC 原版点击、平分、双击和悬停快捷键，Mouse Tweaks 的拖动与滚轮，27 格箱子；协议 v10、存档格式 9（仍可读取格式 8）。已实现；键位和生效条件以 [键位表设计](specs/2026-12-21-keymap-design.md) 为准 |
| [specs/2026-12-21-keymap-design.md](specs/2026-12-21-keymap-design.md) | 现行 | 键位表：命名动作、带条件的绑定（参考 Zed）、`assets/keymap.json` 默认键位和玩家的 `keymap.json`、帮助文字显示当前键位。已实现 |

## Plans

| 文件 | 状态 | 说明 |
|---|---|---|
| [plans/2026-12-18-m0-foundation.md](plans/2026-12-18-m0-foundation.md) | 历史 | M0 地基的 8 个实施任务，已于 2026-12-18 全部完成；执行中途按 AGENTS 第 14 条调整了接口，当前行为以代码和 M0 spec 为准 |
| [plans/2026-12-18-m1-terrain.md](plans/2026-12-18-m1-terrain.md) | 历史 | M1 无限地形的 9 个实施任务，已于 2026-12-18 全部完成。执行中途：去掉了兼容性内容（项目接受破坏性改动）；海洋改用连续噪声、地貌改用 Voronoi 分区，并加入平原；`Welcome` 增加 `border` 字段。当前行为以代码和 M1 spec 为准 |
| [plans/2026-12-19-m2a-time-weather.md](plans/2026-12-19-m2a-time-weather.md) | 历史 | M2a 的 7 个实施任务，已于 2026-12-19 完成。执行过程中有三处调整：湿润地区的降水比例增加了 85% 的上限；`ColumnClimateData` 移到 climate crate，避免协议依赖 worldgen；上色用的灰度贴图提高了亮度。当前行为以代码和 M2a spec 为准 |
| [plans/2026-12-19-m2b-snow-ice.md](plans/2026-12-19-m2b-snow-ice.md) | 历史 | M2b 的 7 个实施任务（core 形状与碰撞、网格与选中框、内容、自动跨步、环境模型、服务端环境与协议 v4/存档 v4、截图与 README），已全部完成 |
| [plans/2026-12-19-r1-lighting.md](plans/2026-12-19-r1-lighting.md) | 历史 | R1 的 7 个实施任务（内容字段、voxelith-light 引擎、网格平滑光照与 AO、客户端光照管线与服务端发送顺序、地形材质与光照贴图和 FOV、F3 调试信息、MC 对比验收），已全部完成。着色器文件为 `.wesl`（Bevy 0.20.1 用 WESL 导入标准材质模块）；验收中森林夜昼比为 0.196，略低于目标 0.20，原因是天空像素仍用旧清屏色（排除天空后为 0.212），待 R2 天空实现后复测 |
| [plans/2026-12-19-r2-sky-water.md](plans/2026-12-19-r2-sky-water.md) | 历史 | R2 的 5 个实施任务（内容与贴图、天空/雾/日月星、水的流体层、云、MC 对比验收）已全部完成。验收后追加一轮 MC 对齐修复：雾色按视距向天空色混合、水下视觉适应曲线、水下隐藏天体与云；补上雨天日月淡出。结果见 R2 spec §7 |
| [plans/2026-12-19-m3a-items.md](plans/2026-12-19-m3a-items.md) | 历史 | M3a 的 8 个实施任务（内容数据、core 背包/合成/挖掘逻辑、worldgen 散落物、协议 v5 与服务端背包挖掘、服务端掉落物、客户端预测与渲染、客户端界面、验收）已全部完成。执行中有两处修正：散落物不作为积雪的支撑面（spec §2.4 已改）；准星可以选中无碰撞的散落物 |
| [plans/2026-12-19-m3b-vitals.md](plans/2026-12-19-m3b-vitals.md) | 历史 | M3b 的 8 个实施任务（core 食物与腐烂、core 生命规则、worldgen 浆果丛与蘑菇、服务端浆果成熟与采摘、服务端生命/伤害/死亡/重生、服务端进食与腐烂结算、客户端界面与输入、验收）已全部完成；验收中修复了无碰撞的采集物无法被准星选中的问题 |
| [plans/2026-12-19-m3c1-fire-light.md](plans/2026-12-19-m3c1-fire-light.md) | 历史 | M3c1 的 7 个实施任务（core 内容/火状态/存档格式 7、光照引擎方块光通道、网格/动画帧条/光照贴图、服务端火模拟/支撑/烧伤、协议 v7 交互、客户端右键与火塘显示、验收），已全部完成。计时测试按规格采用 1 游戏小时等于现实 120 秒（计划误写为 60 秒），燃料上限测试按每根原木增加 3 小时调整。新增 `no_item`（燃烧的火塘没有物品，方块与物品 ID 不再一一对应，改查注册表）和逐盒 `no_collision`（火焰面片），core 引入 `image` 校验动画帧条。添柴超限时拒绝操作，不再尝试放置方块。扩充 HUD 中文字体子集。验收时内联光照写入，修复无光源列点亮耗时超标，并补测天空光与方块光独立更新。验收后补充 `item_texture` 物品图标，火塘射线和选框排除装饰火焰 |
| [plans/2026-12-20-u1-menus-settings.md](plans/2026-12-20-u1-menus-settings.md) | 历史 | U1 的 6 个实施任务（服务端创建参数/世界目录/存档格式 8/协议 v8 视距与暂停、客户端设置与数据目录、会话状态机与暂停、菜单界面、系统字体、验收）已全部完成。因 Replicon 的同类型双向消息共用队列，视距请求用 `ViewDistance`，回复用 `ViewDistanceConfirmed`。种子移入 `WorldCreation`，删除 `ServerConfig.seed`。按用户决定改用系统字体，取消 GB2312 字体子集工具。中文输入仅通过注入 IME 预编辑和提交事件验证，未验证真实候选窗。已在隔离的虚拟 KWin 会话中验收 12 张截图，并核对重进前后的玩家位置、朝向和背包 |
