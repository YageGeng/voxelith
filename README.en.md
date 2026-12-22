# Voxelith

[简体中文](README.md)

Voxelith is a single-player voxel game built with Rust and Bevy. Explore a world generated from a seed, gather materials, and build in survival or creative mode. Daylight, seasons, and weather change as you play.

## Run

With stable Rust, a graphical desktop, and a working graphics driver, run this command from the repository root.

```sh
cargo run --release -p voxelith-client
```

Choose **Singleplayer** to create or open a world. To skip the menu, append `-- --world saves/demo --seed 1`. The seed only applies when creating a world. Press F3 in game to see your coordinates, the date, and local weather.

## Building in creative mode

Press **E** to open your inventory. The block catalog on the right lists blocks by code in an 8-column grid. Hover over it to scroll one row per wheel notch. If the list is too long to fit, a scrollbar appears on the right. Drag the thumb to scroll or click the track above or below it to move one page. Click a block to pick up a full stack, then place it in your hotbar. The catalog is also available when you open a chest.

If the creative inventory would extend beyond the window, the game temporarily scales down the entire UI, including menus and the hotbar. The slider and saved setting keep your chosen scale, which returns automatically when the window is large enough.

The hotbar, inventory, chests, crafting grid, cursor, and creative catalog show 3D icons shaped like the blocks you place. Dropped blocks use quarter-scale models, so slabs stay half as tall as full blocks and glass keeps its frame and tint. Tools, food, torches, spent torches, and fire pits still use flat sprites.

Terracotta, plaster, cloth, and glass each come in 16 colors. Plain terracotta and clear glass bring the total to **66 full blocks**. These blocks are currently available only from the creative catalog and have no crafting recipes. Terracotta has a fine grain, plaster has a smooth finish, and cloth has a woven texture. Cloth cannot fuel a fire.

Colored glass tints the view through it. When you look through several glass blocks, their colors multiply. Reversing the order of the blocks gives the same tint. Clear glass shows only a thin border and highlights. Glass lets skylight through without tinting nearby blocks or darkening the floor along the wall.

Glass supports torches on top and provides a surface for vines to attach to underneath. A glass roof keeps out rain and collects snow on top, keeping new snow off the floor. If you switch to survival mode, a pickaxe speeds up mining terracotta and plaster. You can remove cloth by hand. Glass drops nothing when broken.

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

## Block variants in content packs

A block file in `blocks/*.json` can define several blocks with a top-level `variants` array. For example, [colored terracotta](assets/content/base/blocks/terracotta-colors.json) uses `terracotta-{variant}` for both the block code and its drop, and `block/terracotta_{variant}` for the texture. The `red` entry produces `terracotta-red` with texture `block/terracotta_red`.

The array must be nonempty and contain unique names matching `[a-z0-9-]+`. Use `variants` and the literal `{variant}` placeholder in `code` together. The loader validates the block definition, replaces every literal `{variant}` in the source for each name, then validates each result. Field names cannot contain placeholders. A generated code that matches an existing block code is an error. Item, recipe, and language files do not expand variants. Give each block its own translation.

For non-fluid blocks, `"render": "translucent"` applies a single-sided multiplicative color filter, as in [colored glass](assets/content/base/blocks/glass-colors.json). Blocks with `"fluid": true` use the fluid layer, which keeps double-sided alpha blending for water.

Omit `item_texture` to let the client generate a 3D icon from the block model at startup. Dropped items use the same model. For a flat sprite in both the inventory and the world, set `"item_texture": "item/torch"` as in the [torch definition](assets/content/base/blocks/torch.json).

## Saves and protocol

On Linux, worlds live under `~/.local/share/voxelith/saves/` by default. Use `--data-dir` to change the data directory.

**Save format 10** records plants buried under snow. The game can still open worlds in formats 8 and 9. These worlds have no records of plants under snow and upgrade the next time you save. Older game versions cannot open the upgraded world. Formats 7 and earlier are unsupported.

The built-in server uses **protocol v11** to synchronize buried plants through `ChunkData.buried` in chunk snapshots and `CellState` in `BlockBatch` updates.
