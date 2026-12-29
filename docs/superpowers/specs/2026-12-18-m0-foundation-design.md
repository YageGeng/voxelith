# M0 地基设计

走和跑的速度由[人模动作设计第 6 节](2026-12-29-figure-motion-design.md#6-移动)取代。

状态：部分现行（2026-12-18）。平地生成器、f32 坐标、面剔除规则和 world.json 格式已被 [M1 地形设计](2026-12-18-m1-terrain-design.md) 取代。视觉约束和按朝向给顶点固定亮度的做法已被 [R1 光照设计](2026-12-19-r1-lighting-design.md) 取代。内容包 `pack.json` 的 `version` 字段和方块的 `behaviors` 字段已在 2026-12-19 的全局 review 中删除，现以代码为准。 §1 阶段列表中的 M3 生存路线图已于 2026-12-21 废弃：已实现的物品、生命、光与火保留，体温、潮湿和衣物暂不继续。
第 8 节的快捷栏、准星和左右键规则以[人物模型与副手设计第 3 节](2026-12-22-avatar-offhand-design.md#3-视角)和[人物模型与副手设计第 5 节](2026-12-22-avatar-offhand-design.md#5-副手)为准，现为 10 格快捷栏和独立副手。第 6、7 节的协议 v1 和存档格式 1 仅适用于当时的版本。第 7 节的区块发送上限已被[全仓审查修复设计第 3 节](2026-12-28-repository-fixes-design.md#3-会话和地形流)取代，现在按字节计算。当前存档格式和协议版本见[存档说明](../../../README.md#存档)。
调研背景：[docs/research/2026-12-18-reference-survey.md](../../research/2026-12-18-reference-survey.md)

## 1. 目标

搭起之后各阶段（M1 无限地形、M2 气候季节天气、M3 生存、M4 雕刻与手工艺、M5 联机、M6+ 农业/冶金）都要依赖的骨架，并且从第一天起就是**服务端权威、数据驱动**。

M0 完成后：玩家运行 `cargo run --release -p voxelith-client`，进入一个平坦的无限世界。可以第一人称走动、跳跃、飞行，可以破坏方块，也可以从快捷栏选方块放置。退出再进，编辑还在。单人模式也是"独立线程里的服务端 App + 客户端 App"，两者之间只通过协议消息通信。

### 不在 M0 范围内

地形生成（平地除外）、光照数值、天空与雾、物品和背包（快捷栏直接选方块类型，相当于创造模式）、生命值等生存数值、雕刻、QUIC 与专用服务器可执行文件、标题和设置菜单、音频、其他玩家的模型渲染、网络压缩。

**视觉约束（长期有效，直到有专门的视觉阶段）**：不做阴影、环境光遮蔽、彩色光、水面反射/折射、体积效果、远景 LOD、自定义着色器。

## 2. 架构总览

```
voxelith-core      纯 Rust：坐标、方块 ID、区块存储、内容包与注册表、区块存档编码
voxelith-mesh      纯 Rust：区块 → 网格数据（面剔除）
voxelith-protocol  Bevy（仅 ECS/App）+ bevy_replicon：消息、复制组件、通道、进程内后端
voxelith-server    Bevy 无头：权威世界、区块流式下发、编辑校验、存档
voxelith-client    Bevy 完整版：二进制 `voxelith-client`，渲染、输入、玩家移动、UI；单人模式时启动服务端线程
```

依赖方向：`core ← mesh`；`core ← protocol ← server`；`core, mesh, protocol ← client`；`client → server`（只为单人模式启动内置服务端）。

规则：
- `voxelith-core` 和 `voxelith-mesh` **不依赖 Bevy**，可以独立测试和做基准测试（延续 VH 和 Veloren 的做法）。
- **客户端不运行地形生成**，只接收服务端发来的区块。这一条长期有效：VH 就是因为客户端为远景 LOD 采样地形生成，每次改地形都要连带提升协议和存档版本。
- 服务端不依赖渲染相关的 Bevy 特性。

## 3. 世界与区块（voxelith-core）

- 坐标：`BlockPos(IVec3)`、`ChunkPos(IVec3)`、区块内本地索引 `LocalIndex(u16)`，取值 0..32768，布局为 `x + z*32 + y*1024`。`glam` 只用作数学类型。
- 区块是 32³ 的立方体。世界**水平无限、垂直有限**：Y ∈ [0, 384)，即 12 层区块。超出 Y 范围的查询返回空气，编辑一律拒绝。
- `BlockId(u16)`：运行时的数字 ID，0 永远是 `core:air`。
- 区块存储：
  ```rust
  enum ChunkStorage {
      Uniform(BlockId),
      Paletted { palette: Vec<BlockId>, bits: u8, words: Vec<u64> },
  }
  ```
  - `bits` 取 4、8 或 16。调色板满了就扩宽位数，**不做收缩**（`ponytail:` 注释标明，等内存成为问题再加）。
  - 对 Uniform 区块写入一个不同的值时，自动转成 Paletted。
- `Chunk` 结构体包含 `storage` 和 `dirty: bool`（只要被玩家编辑过就为真，决定是否需要存盘）。

**为后续阶段预留，但 M0 不实现**：区块内的方块实体稀疏表（M4 的雕刻和手工艺会用到）。

## 4. 内容包与注册表（voxelith-core）

借鉴 VS：内容由数据文件定义，逻辑由 Rust 实现的"行为"按名字组合。

目录结构：
```
assets/content/<pack-id>/
  pack.json                 {"id": "base", "version": "0.1.0"}
  blocks/*.json             每个文件一个方块类型
  textures/block/*.png      32×32 PNG
```

方块 JSON（M0 的字段）：
```json
{
  "code": "grass",
  "solid": true,
  "textures": { "all": "block/dirt", "up": "block/grass_top", "sides": "block/grass_side" },
  "behaviors": []
}
```
- 完整 code 是 `<pack-id>:<code>`，例如 `base:grass`。
- 贴图解析优先级：具体某一面（`up`/`down`/`north`/`south`/`east`/`west`）> `sides`（只作用于四个水平面）> `all`。缺失或找不到文件都算加载错误。
- `behaviors` 是一组行为名。M0 的行为注册表为空，所以写了任何名字都会报"未知行为"。这条校验从 M0 就生效，保证内容包里不会出现悄悄被忽略的字段。
- 未知的 JSON 字段一律报错（`#[serde(deny_unknown_fields)]`），并用 `serde_path_to_error` 指出出错的文件和键。
- 注册表：所有包加载完后，方块按完整 code 排序，依次分配从 1 开始的 `BlockId`（0 是空气）。
- **以服务端为准的 ID 表**：客户端连接时，服务端在欢迎消息里下发 `Vec<String>`，按 ID 顺序列出每个 code。客户端用这张表把 ID 映射到本地内容；有找不到的 code 就拒绝进入，并显示缺了哪些。M5 联机时不再需要额外的内容摘要握手。

M0 内容包 `base` 提供以下方块：`stone`、`cobblestone`、`dirt`、`grass`、`sand`、`gravel`、`planks`、`log`（顶面和侧面贴图不同）、`bricks`。贴图由 `tools/` 下的一个小脚本生成 32×32 的带噪声占位图并提交入库；脚本本身也入库，方便以后重新生成。

## 5. 网格构建（voxelith-mesh）

- 输入：目标区块，加上 6 个相邻区块（只读）；还有一个函数，用来查询"BlockId + 面"对应的图集 UV 矩形和该方块是否为实心。
- 算法：逐格做面剔除。实心方块只在邻格不是实心时才出面，跨区块边界时读相邻区块的数据。**不做贪心合并**（`ponytail:` 注释标明，等顶点数成为瓶颈再合并）。
- 输出：`positions`、`normals`、`uvs`、`colors`、`indices`。`colors` 只按面朝向给固定亮度：上 1.0、南北 0.8、东西 0.7、下 0.5。这是 M0 唯一的"光照"。
- 相邻区块还没加载时，当作空气处理，边界面照常生成；等相邻区块到达后，再重建边界区块的网格。

## 6. 协议（voxelith-protocol）

使用 `bevy_replicon` 0.45。M0 写一个进程内后端 `LocalTransport`：两个 App 之间用通道搬运 `ServerMessages`/`ClientMessages` 的字节，并负责建立和断开"已连接客户端"实体。到了 M5，再加 QUIC 后端（候选 `bevy_replicon_quinnet`）。

常量 `PROTOCOL_VERSION: u32 = 1`。

客户端 → 服务端：
- `Hello { protocol_version, player_name, view_radius }`：版本不一致时，服务端先发送 `Rejected` 说明原因，再断开连接。服务端取 `min(view_radius, 配置值)`（最小为 1）作为该客户端的视距，并在 `Welcome` 里返回。
- `PlayerMove { position: Vec3, yaw: f32, pitch: f32 }`：进入游戏后先发一次，之后只在位姿变化时发送，走不可靠通道。
- `EditBlock { pos: BlockPos, action: Break | Place(BlockId) }`：可靠通道。

服务端 → 客户端：
- `Welcome { block_codes: Vec<String>, spawn: Vec3, view_radius: u32 }`
- `ChunkData { pos: ChunkPos, storage: ChunkStorage }`：可靠通道。M0 不压缩（`ponytail:` 注释标明，M5 联机时加压缩）。
- `ChunkUnload { pos: ChunkPos }`
- `BlockChanged { pos: BlockPos, block: BlockId }`
- `Correction { position: Vec3 }`：位置被服务端否决时发送。

复制实体：每个玩家一个实体，带 `PlayerName` 和 `PlayerPose { position, yaw, pitch }`。玩家身体尺寸作为 `PlayerPose` 的关联项供两端共用：`EYE_HEIGHT`、`bounds_at(feet)`、`eye()`。M0 客户端不渲染其他玩家，但复制本身从 M0 就要通，留给 M5 直接使用。

## 7. 服务端（voxelith-server）

- 无头 Bevy App（只启用 `ScheduleRunnerPlugin`，不含渲染特性），固定 tick 20 Hz。对外提供 `ServerPlugin` 和 `ServerConfig { world_dir, seed, view_radius }`（字段超过 3 个，按 AGENTS 规则用 typed-builder）。单人模式下由客户端在独立线程里启动。
- **世界状态**：`ChunkMap` 资源（`HashMap<ChunkPos, Chunk>`）。
- **地形**：`FlatGenerator`：y < 60 为 stone，60..63 为 dirt，y = 63 为 grass，其余为空气。只有这一个实现，**不做生成器 trait**（M1 会直接替换掉它）。区块生成放在 `AsyncComputeTaskPool` 上异步执行。
- **兴趣管理**：
  - 每个客户端的兴趣集是"以玩家所在区块为中心、水平 Chebyshev 半径 R 以内的所有区块列 × 全部 12 层"。R 默认 8，客户端请求的值以服务端配置为上限。
  - 区块按离玩家由近到远发送，每个客户端每 tick 最多发 128 个（原定 32 个时，初次加载需要 5.5 秒，改为 128 个后约 1.4 秒）。
  - 离开 R+1 的区块发送 `ChunkUnload`（多留一圈避免来回抖动）。
  - 当没有任何客户端关心某个区块时，服务端把它从内存卸载；卸载前如果 dirty，就先存盘。
- **移动**：采用客户端权威加服务端粗校验，这和"可信的小型合作"定位一致，也省去了预测和回滚。
  - Δt 定义为服务端连续收到两条 `PlayerMove` 的时间间隔，最小按一个 tick（50 ms）计。
  - 以下任一情况视为不合法，服务端回发 `Correction`，并保留上一个合法位置：
    - 水平位移超过 `20 × Δt + 1` 格（飞行速度的 2 倍，再加 1 格余量）。
    - 向上位移超过 `20 × Δt + 1` 格。
    - 玩家 AABB 与实心方块相交。
  - 不限制向下的位移，因为下落速度可以超过飞行速度。
  - 校验通过就更新 `PlayerPose`。
- **编辑校验**，以下条件依次检查，任一不满足就拒绝。拒绝时只记一条 `debug` 日志，客户端的状态本来就以服务端为准，所以不需要回滚。
  1. 目标所在区块已加载。
  2. 目标在 Y 范围内。
  3. 目标到玩家眼睛的距离不超过 8 格。
  4. Break：目标不是空气。Place：目标是空气，BlockId 合法且不是空气，并且放下后的方块不与任何玩家的 AABB 相交。

  通过后：写入方块，标记 dirty，并向所有已加载该区块的客户端广播 `BlockChanged`。
- **存档**（世界目录）：
  ```
  world.json                         {"format_version":1,"generator":{"kind":"flat","version":1},"seed":<i64>}
  chunks/<x>_<y>_<z>.bin             只存 dirty 区块：postcard 编码 { palette: Vec<String code>, storage }
  players/<name>.json                {"position":[x,y,z],"yaw":..,"pitch":..}
  ```
  - 写入一律"先写 `.tmp` 再原子重命名"。
  - 加载区块时，如果有存档文件就读文件，否则走生成。
  - 存档里调色板存的是方块 **code**，读档时映射回当前注册表。遇到未知 code，就拒绝打开世界并给出报错，不能悄悄替换成空气。
  - `world.json` 里的 `format_version` 或 `generator.version` 与当前程序不一致时，拒绝打开世界并说明原因。
  - 每 60 秒自动保存一次；正常退出时保存一次（玩家退出时也保存该玩家的数据）。
  - 卸载和自动保存时，先把快照放进写盘队列，再由 `IoTaskPool` 上唯一的串行写盘任务落盘，不阻塞 20 Hz 的 tick。同一区块以最新快照为准；区块在写盘完成前被重新请求时，从队列里的快照恢复，不读磁盘上的旧文件；写入失败时快照留在队列里等待重试。退出时先等待正在进行的写盘完成，再同步写完剩下的数据。
  - 每个 dirty 区块存成一个文件（`ponytail:` 注释标明，文件数成为问题时再改成 region 文件）。
- **日志**：服务端启动和停止、客户端连接和断开、存档成功和失败、世界打开失败，都用 `tracing::info!` 或 `tracing::error!` 记录；被拒绝的编辑用 `tracing::debug!`。按 AGENTS 第 10、11 条：调用时写全路径，用普通格式化参数。

## 8. 客户端（voxelith-client）

- 命令行（clap）：
  - `--world <DIR>`，默认 `saves/default`
  - `--seed <i64>`，默认 0，只在新建世界时生效
  - `--name <NAME>`，默认 `Player`
  - `--view-radius <N>`，默认 8
- **启动流程**：加载内容包 → 打包贴图图集 → 在独立线程启动服务端 App → 用 `LocalTransport` 连接 → 收到 `Welcome` 后建立 ID 映射 → 进入游戏。
  - 世界打开失败或 ID 表不匹配时，在屏幕上显示错误文字，按 Esc 退出。
- **区块镜像**：`ClientChunks` 资源。收到 `ChunkData` 或 `BlockChanged` 时，标记需要重建网格的区块：本区块，以及编辑位置位于边界时对应的相邻区块。网格构建在 `AsyncComputeTaskPool` 上执行，构建完成后替换该区块实体的 `Mesh3d`。
- **渲染**：
  - 只有一个共享的 `StandardMaterial`：`unlit = true`，`base_color_texture` 用图集，采样器是 nearest，不生成 mipmap。
  - 顶点颜色乘以贴图得到面朝向的明暗。
  - 天空用 `ClearColor` 的纯色。
  - 不加任何灯光、阴影或雾，不写自定义着色器。
- **玩家**：
  - 碰撞盒 AABB 0.6×1.8×0.6，眼高 1.62。
  - 地面行走 4.3 格/秒，按住冲刺 8.0 格/秒（试玩后由 5.6 上调），重力 32 格/秒²，起跳速度 9 格/秒。
  - 按 F 切换飞行，飞行速度 10 格/秒；飞行时空格上升、Shift 下降。
  - 碰撞按 X、Y、Z 三个轴分别扫掠。
  - 移动逻辑在 `FixedUpdate`（60 Hz）里执行，位姿变化时发送 `PlayerMove`。
  - 收到 `Correction` 就把玩家传送到给定位置。
  - 自己的区块还没收到时冻结移动，防止玩家掉出世界。
- **交互**：
  - 用 DDA 体素射线检测，射程 8 格。
  - 选中的方块用 Bevy gizmo 画立方体线框。
  - 左键破坏，右键在命中面的外侧放置。客户端不做预测，完全以 `BlockChanged` 为准。
- **快捷栏**：9 格，默认依次放 `base` 包里除空气外的前 9 种方块。数字键 1–9 或鼠标滚轮切换。屏幕底部用 Bevy UI 文字显示当前选中的方块名。
- **HUD**：屏幕中心一个准星；左上角显示调试文字（FPS、坐标、所在区块、已加载区块数）。
- **光标**：点击窗口锁定光标，按 Esc 释放。关闭窗口时先通知服务端保存，等服务端线程退出后再关闭进程，最多等 10 秒。超时则记一条 `tracing::error!`。

## 9. 依赖

根 `Cargo.toml` 按 AGENTS 第 8、9 条重写：删掉从 VH 复制过来的 crate 和依赖，只保留 M0 实际用到的。

- 内部 crate：上面那 5 个。
- 引擎：`bevy` 0.20.1（workspace 层面为 `default-features = false`；客户端在本地加上渲染、窗口、UI、gizmo、PNG 等所需特性）、`bevy_replicon` 0.45。
- 数学：`glam` 0.33，版本跟 Bevy 保持一致。
- 序列化：`serde`、`serde_json`、`serde_path_to_error`、`postcard`。
- 基础设施：`clap`、`thiserror`、`tracing`、`typed-builder`、`image`（图集打包；若 Bevy 已经引入，则复用同一版本）。

## 10. 测试与验收

内联的 `#[cfg(test)] mod tests` 或 crate 的 `tests/` 目录（遵守 AGENTS 第 7 条）：
- **core**：
  - 调色板读写往返，覆盖 1 → 17 → 300 种方块时的位宽扩展。
  - Uniform 转 Paletted。
  - 区块存档编码往返，包括 code 映射以及遇到未知 code 时报错。
  - 内容加载的各种错误：重复 code、找不到贴图、未知行为、未知字段。
- **mesh**：
  - 单个方块生成 6 个面。
  - 两个相邻方块生成 10 个面。
  - 跨区块边界时，有邻居则剔除面，无邻居则保留面。
- **server**（`crates/voxelith-server/tests/`）：在无头服务端 App 上，用 `LocalTransport` 接一个测试客户端，验证以下内容：
  - 连接后能收到 `Welcome`，并收到出生点周围的区块。
  - 合法的放置和破坏能收到 `BlockChanged`。
  - 越界、超出射程、放进玩家身体里的编辑会被拒绝。
  - 协议版本不一致时连接被断开。
  - 保存后重新打开世界，编辑还在，且没被编辑过的区块不会写盘。
  - 位移超过上限时收到 `Correction`。

**验收标准**：
- `cargo fmt --check` 通过。
- `cargo clippy --workspace --tests --examples -- -Dwarnings` 通过。
- `cargo test --workspace` 通过。
- 手动运行 `cargo run --release -p voxelith-client` 能走动、放置和破坏方块；退出再进，编辑还在。
- 根目录 `README.md` 写明运行方式和 M0 的能力边界。
