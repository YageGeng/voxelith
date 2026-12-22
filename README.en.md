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

Plains, hills, plateaus, mountains, wetlands, and coasts vary with the seed. Latitude and elevation affect the temperature. Freshwater lakes can freeze in winter.

Ecosystems blend as temperature, rainfall, forest cover, soil fertility, and terrain change. Dwarf shrubs and lichens grow on tundra, while spruce and pine share the taiga. Look for bunchgrass and sagebrush on the steppe, cacti and dead bushes in deserts, umbrella-shaped acacias on the savanna, and vines hanging from giant rainforest trees.

Shallow pools dot low-lying wetlands. Cottongrass and dwarf spruce grow in cold peat bogs. Reeds, cattails, and lily pads surround temperate willow swamps. Mangroves take root in tropical wetlands and shallow coastal waters.

Grasses and wildflowers fill wet temperate meadows, and ferns dominate the forest floor. In the taiga, look for blueberries at forest edges and boletes on podzol beneath the canopy. Tall grass pokes through shallow snow. Plants reappear when the snow melts or you dig it away.

Craft a log with an axe to get four matching planks. Oak, birch, pine, spruce, acacia, jungle, willow, and mangrove each have their own planks. Mix any of the eight kinds when crafting chests, plank slabs, or sticks.

To preview the terrain without opening the game, run the map example from the repository root. It colors the ground and water beneath vegetation and marks roots by log type. The optional SVG legend lists the block codes sampled in the image.

```sh
cargo run --release -p voxelith-worldgen --example map -- --seed 1 --x -2048 --z -2048 --size 4096 --out map.png --legend map.legend.svg
```

## Saves and protocol

On Linux, worlds live under `~/.local/share/voxelith/saves/` by default. Use `--data-dir` to change the data directory.

**Save format 10** records plants buried under snow. The game can still open worlds in formats 8 and 9. These worlds have no records of plants under snow and upgrade the next time you save. Older game versions cannot open the upgraded world. Formats 7 and earlier are unsupported.

The built-in server uses **protocol v11** to synchronize buried plants through `ChunkData.buried` in chunk snapshots and `CellState` in `BlockBatch` updates.
