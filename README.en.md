# Voxelith

[简体中文](README.md)

Voxelith is a single-player voxel game built with Rust and Bevy. Explore a world generated from a seed, gather materials, and build in survival or creative mode. Daylight, seasons, and weather change as you play.

## Run

With stable Rust, a graphical desktop, and a working graphics driver, run this command from the repository root.

```sh
cargo run --release -p voxelith-client
```

Choose **Singleplayer** to create or open a world. To skip the menu, append `-- --world saves/demo --seed 1`. The seed only applies when creating a world. Press F3 in game to see your coordinates, the date, and local weather.

## Terrain and vegetation

Plains, hills, plateaus, mountains, and coasts vary with the seed. Latitude and elevation affect the temperature. Freshwater lakes can freeze in winter.

Grasses and wildflowers fill wet temperate meadows, and ferns dominate the forest floor. Tall grass pokes through shallow snow. Plants reappear when the snow melts or you dig it away.

## Saves and protocol

On Linux, worlds live under `~/.local/share/voxelith/saves/` by default. Use `--data-dir` to change the data directory.

**Save format 10** records plants buried under snow. The game can still open worlds in formats 8 and 9. These worlds have no records of plants under snow and upgrade the next time you save. Older game versions cannot open the upgraded world. Formats 7 and earlier are unsupported.

The built-in server uses **protocol v11** to synchronize buried plants through `ChunkData.buried` in chunk snapshots and `CellState` in `BlockBatch` updates.
