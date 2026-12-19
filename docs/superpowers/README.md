# Superpowers 文档索引

本文件是 `specs/` 与 `plans/` 下每份文档的状态索引。状态取值：`现行`、`部分现行`、`已被取代`、`已废弃`、`历史`。

## Specs

| 文件 | 状态 | 说明 |
|---|---|---|
| [specs/2026-12-18-m0-foundation-design.md](specs/2026-12-18-m0-foundation-design.md) | 部分现行 | M0 地基：crate 划分、区块存储、内容包、协议、服务端权威、朴素渲染。平地生成器、f32 坐标、只按 `solid` 剔除面、world.json 格式 1 已被 [M1 地形设计](specs/2026-12-18-m1-terrain-design.md) 取代 |
| [specs/2026-12-18-m1-terrain-design.md](specs/2026-12-18-m1-terrain-design.md) | 现行 | M1 无限地形：区域地图、纬度气候、3D 密度地貌、岩层、地表层、静态水、树、世界边界、f64 坐标、浮动原点、三层渲染 |

## Plans

| 文件 | 状态 | 说明 |
|---|---|---|
| [plans/2026-12-18-m0-foundation.md](plans/2026-12-18-m0-foundation.md) | 历史 | M0 地基的 8 个实施任务，已于 2026-12-18 全部完成；执行中途按 AGENTS 第 14 条调整了接口，当前行为以代码和 M0 spec 为准 |
| [plans/2026-12-18-m1-terrain.md](plans/2026-12-18-m1-terrain.md) | 历史 | M1 无限地形的 9 个实施任务，已于 2026-12-18 全部完成。执行中途：去掉了兼容性内容（项目接受破坏性改动）；海洋改用连续噪声、地貌改用 Voronoi 分区，并加入平原；`Welcome` 增加 `border` 字段。当前行为以代码和 M1 spec 为准 |
