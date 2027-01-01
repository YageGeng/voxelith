# Voxelith

[简体中文](README.md)

Voxelith is a single-player voxel game built with Rust and Bevy. Explore a world generated from a seed, gather materials, and build in survival or creative mode. Daylight, seasons, and weather change as you play. A slowly turning wind moves grass, leaves, smoke, rain, and clouds, and it blows hardest in storms.

## Run

With stable Rust, a graphical desktop, and a working graphics driver, run this command from the repository root. Building on Linux also needs `pkg-config` and the ALSA development files: `libasound2-dev` on Debian and Ubuntu, `alsa-lib-devel` on Fedora, `alsa-lib` on Arch.

```sh
cargo run --release -p voxelith-client
```

Choose **Singleplayer** to create or open a world. To skip the menu, append `-- --world saves/demo --seed 1`. The seed only applies when creating a world, and so does `--season spring` or `--season late-summer`. Press F3 in game to see your coordinates, the date, and local weather.

## Starting season

You choose the season when you create a world and cannot change it later.

| Season | First day | Ripe berries | Winter comes in |
| --- | --- | --- | --- |
| Late summer (default) | August 1 | Blueberries, and lingonberries in colder places | 4 months |
| Spring | May 1 | Wild strawberries. Blueberries follow in July | 7 months |

Both start at 6:00, and a month has 9 days by default. Boletes and cattail roots are there in either season, but no berries ripen in winter.

Worlds begin in the temperate north, where the yearly mean is 4 to 18 °C. Within 50 blocks there are loose stones and sticks, fresh water that you can walk to, and wild food in season worth at least 800 points of satiety when eaten raw. If no place near the origin has it all, the game takes the best temperate one, and leaves that climate only if there is no temperate land at all. The same seed can have another spawn in the other season.

## Controls and camera

| Default key | Action |
| --- | --- |
| Mouse | Look around. The first click captures the pointer |
| W, A, S, D | Move forward, left, back, or right. Hold Ctrl to sprint |
| Space | Jump, climb up a scaffold, ascend in flight, or rise in water until your head is out |
| Ctrl + W in deep water | Swim with your body stretched out, wherever you look |
| F / Shift | Toggle flight / descend in flight, in water, or on a scaffold |
| Hold Shift on the ground | [Sneak](#hunting). You are slow and hard to notice |
| F3 / F11 | Toggle debug information / borderless fullscreen |
| F4 | Outline the room around you. Red marks the opening of a draft, yellow each window that lets sunlight in |
| F5 | Cycle through first person, third person from behind, and third person from the front |
| 1–9, 0 / mouse wheel | Select a hotbar slot (0 selects the tenth) or cycle through the hotbar |
| B | Put down the basket on your back with everything in it |
| X | Swap the selected stack with the off-hand |
| R | Change how the [hammer](#forging) strikes or the [prospecting pick](#prospecting) works |
| Left mouse button | Hold to mine. With a stone in your main hand, [strike a stone blank](#making-stone-tools). With clay, [mold a clay lump](#molding-pottery). With a copper hammer, [forge the metal on an anvil](#forging). With a sickle, cut the plants in a square of 3×3. With a spear and no block in the way, [stab](#working-soil-and-throwing-spears) |
| Right mouse button | Interact or place a block. Hold to eat, to throw a spear, to draw a bow, to butcher, to bait a trap, to pour metal, to hang a bell on an animal, or to light a fire pit or a kiln with a bow drill |
| Shift + right-click | Skip chests, storage vessels, doors, beds, signs, stone blanks, and clay lumps and try the usual hand actions |
| E | Toggle the inventory or close a chest or storage vessel |
| M | Open or close the [large map](#map-and-waypoints) |
| N | Show or hide the small map in the upper right corner |
| H | Open or close the [handbook](#handbook) at whatever you point at |
| Esc | Close the current screen, pause, or resume |
| Q / Ctrl+Q | Drop one item or the whole selected stack while in the world |

You walk 4.317, sprint 5.612, and sneak 1.295 blocks per second, as in Minecraft. Upright in water you make 2.2. Hold sprint and forward in water of two blocks or more to swim at 3.918 blocks per second. A swimmer is only 0.6 blocks high and goes wherever you look, also up and down. Near the surface you float with your eyes above the water unless you look down by more than 12 degrees or hold Shift. You stand up again once you let go of either key or leave the water. Below a low ceiling you stay flat and crawl. Swimming makes you as hungry as sprinting.

To rebind **F4**, **F5**, **X**, **B**, **M**, **N**, or **R**, use `toggle_rooms`, `toggle_perspective`, `swap_offhand`, `place_basket`, `open_map`, `toggle_minimap`, or `switch_mode` in `keymap.json` in the data directory, then restart the game. See the [default bindings](assets/keymap.json).

Each world session starts in first person. Your main hand is at the lower right. The left hand appears only when it holds something. Like in Minecraft only an empty hand shows the arm, which ends in a simple block without individual fingers. Items rest, swing, and swap much like there, also when you hit the open air. They bob while you walk and trail a little behind when you turn. Drawing a bow, eating, aiming a spear, and raising a shield have poses of their own. The hands keep a 70° vertical field of view even if you change the world camera's field of view. In third person the camera moves up to four blocks from your eyes. Walls and low ceilings pull it closer. If your head would fill the view, the character temporarily disappears.

Your character is slender, and its trunk, arms, and legs bend at every joint. Each way to move has its own motion, and the arms can draw a bow, fish, throw, or eat at the same time.

In first person and from behind, selection, mining, and placement follow your character's line of sight from eye level. In front view you can still move and look around. The crosshair and selection outline disappear, and attack and use actions are disabled in the world. Switching to front view cancels mining, eating, ignition, and the aim of a spear.

## Using the off-hand

Any item can go in the off-hand. The slot sits to the right of the crafting output and stays in place when you open a chest. It appears to the left of the hotbar only while equipped. With an empty cursor, hover over a slot and press **X** to swap it with the off-hand or a number key to swap it with that hotbar slot. Crafting output requires an empty destination.

The off-hand slot supports clicking, dragging, double-click collection, and scrolling. Shift-click it to top up matching stacks before using empty slots. Both steps check your backpack first, then the hotbar, then your [basket](#weaving-baskets-and-reed-chests). With a chest open, Shift-click sends the items only to the chest. Shift-clicking other slots and picking up drops never fill or top up the off-hand.

With an empty cursor, Q or Ctrl+Q drops one item or the whole stack from the slot under the pointer. Over the crafting output, either key combination crafts and drops one batch. Food spoils in the off-hand as usual. The off-hand follows the world's death penalty, so its contents drop on death by default.

Right-clicking a ripe berry bush, a chest, a storage vessel, a door, a gate, a bed, a sign, a stone blank, or a clay lump takes priority. Shift + right-click skips all of these except the bush. The main hand then tries fire pit and kiln actions, planting into a flowerpot, working soil, placement, eating, and throwing a spear in that order. If none applies, the equipped off-hand gets the same choices. With an axe in your main hand you can place a torch from your off-hand. With planks selected, a failed placement still uses up that click. Only an empty main hand can take food from the rack.

An animal under the crosshair takes the right click for itself: you can butcher, tie, milk, or stroke it, eat what you hold, or use a spear or a bow. Chests, doors, and troughs behind it stay shut, and no block goes there either, until it moves or you look past it. Anything nearer than the animal still works, such as a ripe crop in front of it. Grass and growing crops do not get in the way.

Hold right-click for 1.5 seconds to eat or 3 seconds to light a fueled fire pit with a bow drill. A lit torch lights a pit with a single click and is not used up. After a hotbar change, a main-hand action waits for the server to confirm the selection. The off-hand can start immediately. Releasing the initiating button while waiting cancels the request. The progress ring appears on the slot in use. Releasing that button or replacing the item interrupts the action. Other bindings for the same action cannot take over or cancel the hold. Switching hotbar slots interrupts a main-hand action but leaves an off-hand action running. Mining, stabbing, and dropping items with Q in the world use only the main hand. Mining wears down the main-hand tool. Ignition wears down the bow drill in the hand that used it.

**A lit torch in either hand lights your surroundings without using up its burn time.** The brighter hand determines the light level. Two torches do not stack. A spent torch or a torch in your backpack gives no light. Held light is a client-side effect that can pass through walls and leaves chunk lighting unchanged.

## Making stone tools

Stone tools are struck by hand. The first one takes at least two stones and a stick.

1. Hold a stone and right-click flat ground to lay it down as a blank. A panel with the shapes opens at once. Pick the head of an axe, a pickaxe, a shovel, a hoe, a hammer, or a spear, or the blade of a knife.
2. Hold another stone in your main hand and left-click the orange cells to strike them off. Keep the button down to strike every 0.3 seconds. The stone in your hand never wears out.
3. The gray cells stay and cannot be struck off. Whatever loses contact with them falls off in one piece, so the quickest way is once around the outline, 20 to 28 strikes.
4. When no orange cell is left, the head goes to whoever struck last. It drops on the spot if their inventory is full.
5. Craft the head above a stick to get the tool.

Strike the trunk or a branch of a wild tree with an axe to bring the whole tree down at once. Its logs and sticks fall from every height. That takes √(logs ÷ 1.45) times as long as one block, about 4.5 seconds for 30 logs with a stone axe, and each log costs one use. If the axe has fewer uses left it breaks, but the tree still comes down. Only trees that the world has grown fall like this. Logs that you have placed come off one by one, and a hut beside a tree stays. There is one exception: the same kind of log put back where the tree had it, and touching the rest, counts as part of the tree and falls with it. Without an axe you take single blocks.

Knives, shovels, hoes, and spears last for 80 uses, axes, pickaxes, and hammers for 100. Below 15 percent the bar turns red and pulses, and a message tells you once.

Aim at a blank to see how many cells are left. Until the first strike, right-click it to choose another shape. You can leave at any time and come back later, even after closing the world, and other players can help. Hold left-click with anything but a stone for half a second to take the blank apart and get the whole stone back. A blank needs a block with a full top face below it and cannot lie in water.

Placing a block on loose stones, sticks, or shells pushes them out as items. A block cannot replace another one of its own kind.

## Working soil and throwing spears

Hoes, hammers, and spears are [struck from a stone](#making-stone-tools) like the other tools. As mining tools they are no better than your hand.

A **hoe** turns poor, lean, common, and rich soil into farmland with one right-click, with or without grass on it. The soil keeps its quality. Farmland takes [crops](#growing-crops), cuttings, flowers, and ferns. It never turns back by itself, and digging it up gives you nothing, so move rich soil before you till it. Podzol, tundra soil, and clay soil cannot be tilled.

A **hammer** rams soil, farmland, podzol, and tundra soil into rammed earth on the spot. One block of soil makes one block, twice as much as crafting. It does not work on clay soil or below a crop or a cutting.

Both work from either hand and lose one use per block. Grass and loose stones on the soil are no obstacle.

A **spear** can be thrown or used to stab:

- **Throw**: hold right-click for 0.6 seconds with the spear in either hand. Release early to cancel. If you aim at something to use, such as a chest, a door, a bed, or a sign, the click goes there instead. The spear flies along your line of sight and sticks where it lands. It takes 5 points of health.
- **Stab**: left-click with the spear in your main hand. It reaches 3.5 blocks, works every 0.8 seconds, and takes 3 points. If you aim at a block with nobody in front of it, you mine instead.

Walk up to a spear to take it back. With a full inventory it stays where it is and disappears after 30 minutes in a loaded chunk. Every throw costs one use, a stab only if it hurts somebody. A spear thrown with its last use breaks where it lands. Spears hurt animals and other players, never yourself. Turn off "Player combat" when you create a world, and they stop at other players without hurting them.

## Hunting

Nine kinds of animals live in the wild, each in its own climate. The [handbook](#handbook) has a page about them.

| Animal | Health | Herd | Where | What a knife gets |
| --- | --- | --- | --- | --- |
| Rabbit | 3 | 2–4 | Grassland and light forest, unless it is very cold or dry | 2 raw meat, 1 raw hide, 1 bone |
| Chicken | 4 | 3–5 | Warm and humid land | 2 raw meat, 3 feathers, 1 bone |
| Pig | 12 | 3–5 | Forest | 8 raw meat, 4 fat, 2 raw hides, 2 bones |
| Deer | 14 | 3–6 | Forest and its edges | 8 raw meat, 3 raw hides, 3 bones, 1 fat, and 2 antlers from a male |
| Sheep | 10 | 3–6 | Cool grassland | 6 raw meat, 2 raw hides, 2 fat, 2 bones |
| Goat | 10 | 3–5 | Cold and rather dry land | 5 raw meat, 2 raw hides, 1 fat, 2 bones |
| Cattle | 20 | 3–5 | Warm and open grassland | 16 raw meat, 5 raw hides, 5 fat, 4 bones |
| Wolf | 10 | 2–4 | Temperate and cold land, never within 96 blocks of the spawn | 2 raw hides, 2 bones |
| Bear | 30 | 1–2 | Dense and cool forest, never within 96 blocks of the spawn | 14 raw meat, 8 fat, 5 raw hides, 4 bones |

**Getting close.** When one animal notices you, the whole herd looks up and runs 2 seconds later. Deer outrun you. Hold Shift to sneak, and animals notice you at a third of the distance. It also helps to come from behind, to stay behind a wall, and to hunt at night. Running is the worst. A deer sees somebody walk up from 22 blocks away, but you can sneak within 8. The first hit on an animal that has not noticed you does double damage, so two spears bring down a deer, or three once it knows about you. Badly wounded animals are slow, so follow them.

**Bow and arrows.** A bow takes 3 sticks and 2 flax fibers. A stick, a stone, and a feather make 4 arrows. With arrows in your inventory, hold right-click to draw and release to shoot. A full draw takes 1.2 seconds. The longer you draw, the farther, straighter, and harder the arrow flies, up to 4 points. Your aim is half as good while you walk. A third of the arrows that hit break. Pick up the others.

**Butchering.** A carcass stays for 24 game hours. Hold right-click on it with a stone knife for 2.5 seconds. The yield follows the weight: animals are fattest in autumn and down to 60 percent at the end of winter, and young ones give half. Fat goes into a pot or seals a crock. Bones and antlers grind into bone meal, which feeds phosphorus to farmland.

**Raw meat** makes you sick half of the time. Over 2 game hours you lose 4 points of health, get hungry twice as fast, and do not heal. Roast it first.

**Traps.** Basket traps (6 reeds, 2 sticks) and cage traps (4 sticks and 2 flax fibers more) catch rabbits and chickens alive. Hold right-click with a vegetable, grain, or seeds to bait one. A basket holds its catch for 12 game hours and then breaks. A cage holds it for 48 hours and stays whole. Right-click with both hands empty to pick the animal up. A rabbit struggles free after 60 seconds, a chicken after 90. Your hands are full while you carry it. Right-click puts it down, or into an empty trap. **Pitfall covers** (4 sticks and 4 dry grass make 2) go over a pit 2 blocks deep. Pigs, deer, and wolves fall in, and so do you.

**Herds run out.** One animal of a herd is back after about a week. A herd down to its last one takes more than three weeks, and an empty place more than a month.

**Wolves** hunt at night, from 19:00 to 5:00, whoever has nobody else within 12 blocks. They circle and growl for 6 seconds, then take turns to bite for 2 points each. They stay 8 blocks away from fire pits, torches, and kilns, cannot jump 2 blocks up, and get through no fence or closed door. You can outrun them. Howls carry 250 blocks and come from where the pack really is, so walk around it. In the first night of a world they only howl.

**Bears** stand up and growl when you come within 14 blocks, or 21 with cubs around. Walk away within 4 seconds and nothing happens. If you stay, or come closer than 7 blocks, the bear charges by day and by night, and each bite takes 5 points. You can outrun it, and it gives up after some seconds, but nobody walks away from it. Bears stay away from fire as well. From December to February they sleep, and only wake up if you come within 4 blocks or hit them.

Rabbits eat crops that they can reach. A fence keeps them out. Animals ignore you in creative mode.

## Raising animals

Sheep, goats, cattle, pigs, rabbits, and chickens breed in a pen and give eggs, milk, and wool. Fence in some ground with at least 4 blocks for each of them, and add a trough. Without fresh water beside the pen, add a water trough as well.

P is any planks, S a stick, G dry grass or straw, and F a flax fiber. A trough and 4 clay make a water trough.

```text
trough   nest box   rope
P . P    G . G      F
P S P    G G G      F
                    F
```

**Bring them home.** Catch rabbits and chickens in traps and carry them. For the others, hold right-click on one with a rope for a second, and it follows you. Do it again to let go. Six reeds make a rope as well, which is good for 60 animals. It follows in your steps, also through a gate. Animals that were caught once are not afraid of anybody with a rope in the hand, so hold one in the pen and while you milk. Sneak up on wild ones. They get away after 90 seconds, but from the second generation on they no longer fight. Or build a fence around a wild herd and put a trough inside: after an hour of game time it is yours.

**Feed them.** Hold right-click on a trough with 8 dry grass or straw, or with 2 pieces of grain, roots, or oil cake, to add one of up to 8 layers. A layer has 8 portions. Chickens and pigs only eat grain and roots. A day takes 1 portion for a chicken or a rabbit, 2 for a sheep or a goat, 3 for a pig, and 4 for cattle, and young ones eat half. Except from December to February, grazing animals only need half of that with 8 blocks of grass for each. Pots of water fill a water trough, and so does rain.

Nobody starves to death. But hungry animals lose up to half of their weight and give no eggs, no milk, and no young, and their wool stops growing. In the 27 days of winter, 10 chickens, 4 pigs, and 4 sheep need 810 portions, dry grass for the sheep and grain for the others. They empty the troughs layer by layer, so store at least 224 dry grass and 168 grain. Below −5 °C they also need a roof with room for all of them. Dig up their dung for manure, which adds 15 nitrogen and 15 potassium to farmland or goes into a compost bin.

**Young ones** come by themselves if a grown male and a grown female have enough to eat and drink. They are one generation above their mother.

| | Takes | Young | Grown up in | Gives |
| --- | --- | --- | --- | --- |
| Chicken | 3 days on the nest | 3–5 | 6 days | An egg every day or two |
| Rabbit | 4 days | 3–6 | 8 days | |
| Pig | 10 days | 4–8 | 18 days | |
| Sheep | 12 days | 1–2 | 20 days | About 2 bowls of milk a day for 21 days after a birth |
| Goat | 12 days | 1–2 | 20 days | About 3 bowls a day for 21 days |
| Cattle | 14 days | 1 | 27 days | About 6 bowls a day for 27 days |

Hens lay into the nest box, and an empty hand takes out one egg at a time. With 3 eggs in the nest and a rooster in the pen, a hen sits down to hatch them. To milk an animal, hold right-click on it with empty bowls for 2 seconds. You keep the bowl after drinking.

**Shear them.** Hold right-click on a grown sheep with copper shears for 3 seconds to get 2 to 4 wool. It does not run from a rope in your off-hand. It has to be yours: born in a pen, or on your rope. Then it is bald, and the wool of an average sheep is back after 9 days. Aim at it to see how many are left. With more stars for milk and wool you get more of it, and sooner, after 4 and a half days at best. Nothing grows while a sheep is hungry, thirsty, freezing, or ill. Milk and young do not suffer. See [Spinning and weaving](#spinning-and-weaving).

**Each generation is tamer.** The first ones run from you and kick when you milk or shear them. From generation 1 on you can stroke them with both hands empty. From generation 3 on they never kick and fall at one blow, from generation 5 on you can lift the young with a basket on your back, and generation 10 runs from nobody. Aim at an animal to see its generation, its weight, and what it lacks.

**Choose the parents.** Below the name of an animal you see its traits with one to five stars each: eggs, milk, and wool, growth, temper, hardiness, and resistance. The young get the average of both parents and a little luck. Keep the male and the female with the most stars, and after three generations hens lay about a fifth more eggs. Parents and children, and children of the same two parents, are close relatives. Their young are a tenth worse in everything and fall ill twice as often, and the panel says so.

**Illness** comes with less than 4 blocks for each animal, with dung on an eighth of the ground, and from ill animals in the same pen. Ill animals give nothing and get thinner, but never die of it. Dig up the dung, make room, and feed them well, and they recover in 3 days.

## Keeping bees

In warm and rainy woods, some trees have a nest of wild bees below their lowest leaves. You hear it hum when you come close.

S is straw, F a flax fiber, G dry grass or straw, and T a stick.

```text
skep     straw man
. S .    . G .
S F S    T G T
S S S    . T .
```

1. Put the skep within 8 blocks of a wild nest or another colony, and plant flowers within 8 blocks: at least 5, and 3 more for each other colony nearby.
2. After 6 days a swarm moves in. After 12 more days the skep is full, and honey runs out of the hole. Twice as many flowers take half of the time.
3. Right-click with an empty main hand to take 2 honeycombs. The skep and the bees stay.

Bees sting for 2 points when you take honey or break their home, unless a straw man stands within 6 blocks of it. Below 0 °C they stay inside, and below −10 °C they lose what they have gathered for the next harvest.

Hold right-click on an oil press with honeycombs: 2 of them give 2 honey and 1 beeswax. Honey never spoils, makes jam in place of sugar, and goes into porridge. Beeswax seals a crock.

## Fishing

Three sticks in one column with a flax fiber and a bone to the right make a fishing rod, which is good for 40 catches.

1. Hold the rod in your main hand, and a bait in the off-hand if you have one. Right-click water within 8 blocks to cast. One piece of the bait goes on the hook.
2. Wait. A fish in sight swims over. Without one, you wait for the shoal that nobody sees.
3. When the float goes under with a splash, right-click again within a second. Any later, and the fish and the bait are gone, but the hook stays in the water. If you reel in without a bite, you get the bait back. Walking 12 blocks away or putting the rod down breaks the line.

| Bait | Speed | Catch |
|---|---|---|
| None | Very slow | Mostly minnows, never a big fish |
| Grain | Average | Minnows and raw fish |
| Dough | Fastest | Mostly raw fish, now and then a big one |
| Raw meat, minnow | Fast | Mostly big fish, never a minnow |

One catch in twenty from the unseen shoal is a stick, a reed, a bone, or flax fiber. A minnow goes into a pot or on the hook, but nobody eats it raw. Craft a big fish with a knife to cut it into 3 raw fish.

Larger water has more fish, and a puddle has none. The more you take from one place, the longer the next one takes. Empty water needs about two weeks to recover, so move on. In the cold it takes twice as long, and on a frozen lake you break a hole into the ice first. Raw fish makes you sick like raw meat. Roasted it gives 200 satiety, and it goes into a pot as well. Four raw fish, 2 salt, and a crock make 4 salted fish, which last through a winter.

## Growing crops

**Wild crops** grow in patches in the grass: carrots where it is cool and moist, grain and sunflowers on steppes and drier meadows, flax and soybeans where it is mild and moist, beets and potatoes where it is cool, and corn and pumpkins wherever it is not too cold. Right-click a ripe plant for 1–3 seeds and sometimes a piece of the harvest. It turns into a young plant and is ripe again after 6 days. Digging it up gives you the same, but nothing grows back. Left alone, a plant is ripe for 9 days and young for 6, each at its own time.

1. Till soil near fresh water with a hoe.
2. Hold seeds and right-click empty farmland, one seed for each block. Hold the button and sweep over the field to sow a row.
3. Right-click a ripe crop to harvest it. You can also dig a crop up at any time. In stage 5 it gives about a third of the harvest, and before that at most its seed.

While you aim at farmland or a crop, the bottom of the screen shows the fertility, the moisture, the stage, and the three [nutrients](#rotating-crops). If the crop does not grow, it tells you why.

| Crop | Days | Temperature | Harvest from each block |
| --- | --- | --- | --- |
| Carrots | 9 | 2–30 °C | 2–4 carrots |
| Grain | 18 | 2–32 °C | 2–4 ears of grain |
| Flax | 18 | 2–30 °C | 2–4 flax fibers |
| Soybeans | 12 | 5–32 °C | 2–3 soybeans, which are the seeds |
| Potatoes | 12 | 2–28 °C | 2–4 potatoes, which are the seeds |
| Beets | 12 | 2–28 °C | 2–3 beets |
| Sunflowers | 15 | 5–32 °C | 3–5 seeds |
| Pumpkins | 15 | 10–35 °C | 1–2 pumpkins |
| Corn | 18 | 10–35 °C | 2–3 ears of corn |

These numbers hold for good soil with enough water. A ripe plant also returns seeds, and equally many on any soil. The average is 1.35 for grain, carrots and flax, 1.5 for beets, corn, soybeans and sunflowers, 2.35 for pumpkins, and one tuber for potatoes. Thresh grain in the crafting grid: 2 ears give 2 grain and 1 straw. Carrots and beets can be eaten raw. The rest needs a [pot](#cooking-meals), a fire, or a [machine](#milling-and-baking). Straw does the same jobs as dry grass. Flax fibers make a basket or a bow drill.

| Fertility | Speed | Harvest |
| --- | --- | --- |
| Poor | 50% | 40% |
| Lean | 70% | 60% |
| Common | 100% | 100% |
| Rich | 115% | 125% |

- **Moisture**: farmland 1, 2, or 3 blocks from fresh water at the same height stays at 75, 50, or 25 percent. A frozen lake counts, too. Rain under the open sky and a pot of water bring it to 100 percent, and it loses 1.5 points per hour after that. Below 30 percent a crop grows at half the speed, and below 10 percent not at all.
- **Watering**: hold a cooking pot and right-click fresh water to fill it. Sea water is only good for [salt](#salt-sugar-and-preserves). Then right-click farmland or a crop to soak the 3×3 blocks around it, which empties the pot.
- **Salt water**: within 3 blocks of it, a crop dies in an hour.
- **Heat and cold**: outside its range a crop stops growing. More than 10 °C beyond the range it takes damage, which costs a part of the harvest and kills it after 48 hours in total. It does not grow under snow. A dead crop gives you one dry grass.

Crops keep growing while you are away. When you return, the game works out the weather of up to one year.

## Rotating crops

Every block of farmland holds nitrogen, phosphorus, and potassium. The most it can hold depends on its fertility: 25 in poor soil, 50 in lean, 65 in common, and 80 in rich soil. New farmland is full.

| Crop | One harvest takes |
| --- | --- |
| Grain, corn | 25 nitrogen |
| Carrots, potatoes, pumpkins | 20 potassium |
| Beets | 12 potassium |
| Sunflowers | 20 phosphorus |
| Flax | 12 nitrogen, 12 phosphorus |
| Soybeans | nothing, and they give back 15 nitrogen |

- Below 20, a crop that takes this nutrient grows more and more slowly, down to a tenth of its speed. It never dies of that, and the harvest stays the same.
- Empty land gains 1.8 of each a day. Under a crop, what it takes does not come back, and the others do at half the speed. Below 10 °C this slows down, and it stops at 0 °C.
- You can ignore all of it in the first year. Grain after grain on the same block slows down from the third harvest. Changing crops avoids that, such as grain, soybeans, potatoes, and a rest, each one field further every time.

**Compost**: put 8 rot or oil cakes into a compost bin. It ferments for 5–6 days, and an empty hand takes out 4 compost. Right-click farmland to spread one. Over about four days it adds 20 nitrogen and 20 phosphorus. At the limit of the soil the rest waits, so nothing is wasted.

**Wood ash**: a fire pit or an oven leaves one portion for every 4 hours of fuel, up to 8. Take it with an empty hand when the fire is out. Each portion raises the limit of potassium of one block by 5 for good, up to 20.

## Milling and baking

S is a stick, C a cobblestone, L any log, P any planks, Y a piece of clay, and B a bowl. A number tells how many go into the slot.

```text
quern    oil press    oven         compost bin    salt pan
. S      P L P        4Y 4Y 4Y     2S .  2S       2Y 2Y 2Y
C C      P . P        4Y .  4Y     2S .  2S
C C      P B P        C  C  C      P  P  P
```

- **Quern**: hold right-click with grain or corn. Every 3 seconds, 2 of them become 2 flour, for as long as the hand has enough. Flour spoils faster than grain, so mill what you need.
- **Oil press**: hold right-click with soybeans, sunflower seeds, or pumpkin seeds. Every 4 seconds, 4 of them become 1 oil and 1 oil cake. Oil in a pot adds 80 satiety to each portion. Oil cakes go into the compost.
- **Dough**: 4 flour and a pot of fresh water make 2 dough and give the pot back.
- **Oven**: feed, light, fill, and empty it like a fire pit. It heats up for half an hour of game time, and then bakes up to 12 pieces in half an hour. The same fuel burns twice as long. Rain does not put it out, but without fire it is cold at once. Dough only bakes in an oven, and each piece becomes a loaf of 300 satiety.

## Salt, sugar, and preserves

- **Boiling salt**: fill an empty pot with sea water and set it on a fire pit. After an hour of game time it leaves 2 salt.
- **Drying salt**: pour a pot of sea water into a salt pan. After 2–4 days, an empty hand takes out 2 salt. This needs no fuel and works anywhere, but you have to carry the water.
- **Rock salt**: a few blocks stick out of the ground in dry country, about one place every 200 blocks. A pickaxe gets 1–2 salt out of each block. They never grow back.
- **Sugar**: a pot of fresh water with nothing but beets boils down to one sugar for each beet. Take salt and sugar out with an empty hand.
- **Curing**: 4 raw meat, 2 salt, and a crock make 4 salted meat. 4 vegetables of one kind, 1 salt, and a crock make 4 pickles. The crock comes back. Salted meat keeps for a year at 20 °C.
- **Jam**: two fruits and one sugar. A crock holds 4 portions, which keep for 54 days.

## Map and waypoints

The land within 128 blocks of you draws itself onto a map once it is loaded. A view distance below 4 columns shows less. A new house or a pit appears after a few seconds nearby. Snow is left out, and deeper water is darker.

- **M** opens the large map and pauses a singleplayer world. Drag it with the left button and zoom with the wheel. The buttons at the top switch the land, the waypoints, and the [readings](#prospecting) of your prospecting pick.
- **N** shows or hides the small map. North is up, and the arrow looks the way you do.
- Right-click the large map to set a **waypoint** with one of 8 icons and a name of up to 32 letters. You can have 256. Click one to change, pin, or delete it, and click its entry in the list to move the map there.
- A **pinned** waypoint beyond the edge stays at the edge, in its direction and with its distance.

Every player has a map of their own and keeps it after death. It is part of the world folder.

When you create a world, you choose its rules in `world.json`: `map` is `full` (default), `plain` (no coordinates anywhere, not even with F3), or `off` (no map and no waypoints). `panning` is `scarce` (half the chances below), `standard` (default), or `rich` (twice as much). `ore` has the same three choices for the number of lodes, and the fields of ore stay where they are.

## Panning

Sand, red sand, gravel, and bony soil hold small things. One block of the first three gives 0.8 copper nuggets on average, so 40 nuggets take about 50 blocks and 25 minutes.

1. Craft a **wooden pan** from a log and a stone knife, which wears by one use.
2. Hold it in your main hand, walk into shallow water until your feet touch the ground, and stand still.
3. Hold the right button. An empty pan takes a block from your off-hand, then from the hotbar, the backpack, and the basket. Keep holding to wash one block after the other.

A block takes 8 rounds of 3.75 seconds, and each costs one point of satiety. In every round, each thing has a chance of its own:

| Load | Chances in each round |
| --- | --- |
| Sand, red sand, gravel | Copper nugget 10%, stone 12%, flint 6%, quartz shard 5%, tin nugget 0.2%, gold nugget 0.1% |
| Bony soil | Bone 20%, flax fiber 8%, arrow 4% |

A step, a blow, or another item in your hand ends the round, but the rest stays in the pan. Damage from hunger and cold does not. All water is the same. Flint makes arrows in place of a stone. [Copper nuggets melt](#casting). Tin and gold nuggets go into [bronze](#bronze). Quartz shards sell to a [trader](#traders-and-villages).

## Ruins and cracked vessels

On land there is a **ruin** about every 300 blocks. There are 14 kinds, from the corner of a wall to a house with a yard. The walls are of the local rock. In shallow water only they are left, and dense forests hardly have any. A stone pickaxe takes the **worn bricks** home, which nobody can make. Three kinds have a **cellar**. Look for the gap beside a floor of old gray planks, where stairs lead down. The old planks, tables, chairs, and painted vessels in there can be taken home as well, and nobody can make those either.

A **cracked vessel** breaks at a touch and drops a few things of its kind, none of them twice. The color of its seal tells which: seeds, grain, gathered goods, ore, tools, farm goods, or, where the yearly mean is 0 °C or less, arctic goods. An ore vessel holds 5 copper nuggets at most. Food starts to spoil when the vessel breaks, and tools and clothes have 30 to 80 percent of their use left. Vessels with ore or tools now and then hold a few copper coins, and once in a long while one with tools holds a knife or an axe of tin bronze. The **bony soil** beside them can be panned.

## Traders and villages

Sell what you have too much of, and buy what your land lacks. Everything is paid in **copper coins**.

- **Camps** of travelling traders have a tent with red and white stripes and a banner with a coin. Half of all worlds have one within 300 blocks of the spawn. Every 7 days somebody else is there: six kinds of traders take turns, for ore, farm goods, cloth, and general goods, a smith, and a relic hunter.
- **Hamlets** are camps that have lasted: the tent, a store, and the hut of a relic hunter. Half of all worlds have one within 470 blocks.
- **Villages** are a few houses around a well, half of the time within 700 blocks. The traders for ore, farm goods, cloth, and general goods live there for good, and so does a smith. A sign beside each door shows what is for sale. Where the land is level enough, there is a guest house with beds for anybody.
- Right-click a trader. The upper row is for sale and the lower one is wanted, with the price and what is left of it this week below each slot. Left-click to trade once, and Shift-click to trade as often as possible. The screen also tells where the nearest village is. A relic hunter tells the way to an old house with a cellar instead, another one at each visit if there are several nearby, and is the only one who buys the old furniture and painted vessels from there.
- Goods change every 7 days, and prices move by about a fifth around the usual one, in whole coins. A trader only has so many coins, and gets more when you buy something.
- Food has to be at least 50 percent fresh, and tools and clothes need 95 percent of their life. Nobody takes anything that was mended.
- Buying always costs more than selling brings. The 40 copper nuggets for a pickaxe and a hammer usually cost 112 coins, so it is cheaper to find them. The same goes for iron: a smith asks 260 coins for a pickaxe and 95 for an ingot, while the ore and charcoal for one ingot cost 53 at the usual prices even if you buy all of it. Nobody sells steel tools, plates, plate armor, or anvils.
- 5 coins and a chisel make 1 copper bit. Players cannot make coins.

The land up to 4 blocks around the houses and tents belongs to the people there. Nobody can break, place, or use anything on it, not even in creative mode, except for doors, beds, and trade.

## Making charcoal

Copper melts at 1084 °C, and burning wood only reaches 900 °C. In a forge, charcoal gets as hot as 1300 °C.

1. Craft 2 logs and an axe into 4 **firewood**, or 6 with a copper saw. Hold 8 and right-click the ground for a pile, and again to raise it, up to 32.
2. Bury the piles. Soil, stone, bricks, or another pile has to cover every side, the top, and the bottom. Leave one opening and light the pile with a torch, a lamp, or a bow drill. All piles that touch burn together, up to 32 of them.
3. Close the opening within half an hour of game time, one real minute. The crosshair tells which side still leaks. An open kiln loses a tenth for each hour, but never all at once.
4. It is best after 18 hours, and gives at least 80 percent between 13.5 and 22.5. Before 12 hours it is still firewood, and later it slowly turns to ash. The thick smoke turns pale when it is done.
5. Break the piles. A full one gives 6 charcoal, 7 in a kiln of four or more, and 5 with empty space beside it.

Rain on the roof slows the kiln down unless something covers it.

## Casting

- A **forge** takes 8 cobblestone and 4 clay. It burns charcoal and [coal](#coal-and-fire-bricks) only, and a piece of charcoal lasts half an hour.
- **Wooden tongs** take 5 sticks. Hold them in your off-hand to grip hot things.
- [Mold](#molding-pottery) and [fire](#firing-pottery) a **crucible** and the **molds**. A crucible holds 200 units. A copper nugget or a copper bit has 5.

Put the crucible into the forge, right-click it with nuggets, add charcoal, and light it. Take the crucible out with the tongs once the copper is molten, aim at a mold on the ground, and hold right-click for a second to pour. The rest stays in the crucible. Away from the fire, metal loses 10 °C in each minute of game time. If it goes hard, heat it again. Nothing is lost. You can go on filling a mold at any time, and that is how the 1000 units of an anvil get in there, in five turns.

After about an hour the copper is hard. Right-click with an empty hand to take it out. Break a mold that is not full to get bits. A mold can be filled 5 times and shows cracks for the last two, but the one of an anvil only once.

| Mold | Copper |
| --- | --- |
| Ingot, pickaxe, hammer, prospecting pick, axe, shovel, knife, sword, hoe | 100 units, or 20 nuggets |
| Bell | 50 units |
| Anvil | 1000 units |

A pickaxe, a hammer, and a prospecting pick take about 7 charcoal, less than one kiln of two piles gives.

## Forging

A tool with a forged head lasts 50 percent longer and works 10 percent faster than a cast one. Saws, chisels, spears, sickles, shears, and horseshoes can only be forged.

1. Heat an ingot in the forge. With tongs in your off-hand, right-click a **copper anvil** with it and choose a shape.
2. Strike the metal with a copper hammer. Green frames are missing, and purple ones are too much.
3. Press R to change the way you strike. **Flatten** presses an area down, so that the metal flows to the sides. **Push** moves a voxel ahead, the way you face, and a right-click turns that by 90 degrees. **Split** cuts one off, and you get it back as bits in the end. Metal that is where it belongs does not move, so you cannot spoil the work.
4. A hammer only moves copper above 542 °C. On the coals of a forge it reaches 750 °C, which lasts for about 40 seconds. With [bellows](#working-iron) it gets to 1034 °C and lasts a minute and a half. Heat it again when it is cold. The shape stays as it is.

An ingot makes one piece, or 4 horseshoes, scales, or rings. You can choose another shape until the first blow or the second ingot. After that, only a chisel helps, which turns it into 20 bits. It does not break up several ingots that have joined, so finish those first.

## Bronze

Copper with other metals in it is bronze. Each of the three kinds leads to a bronze anvil, so take the one whose ores are close.

| Bronze | Shares | Least for one ingot | Melts again at |
| --- | --- | --- | --- |
| Tin bronze | Copper 88–92%, tin 8–12% | 18 copper and 2 tin nuggets | 950 °C |
| Bismuth bronze | Copper 50–70%, zinc 20–30%, bismuth 10–20% | 14 copper, 4 zinc, and 2 bismuth nuggets | 850 °C |
| Black bronze | Copper 68–84%, silver 8–16%, gold 8–16% | 16 copper, 2 silver, and 2 gold nuggets | 1020 °C |

- **Mix** it in a crucible in the forge. A right-click adds all the nuggets in your hand, and with Shift a single one. Begin with the metals that you need less of, and add the copper last. For a whole crucible of two ingots, fill it up with copper, but for a single ingot count the copper first. The label tells the share of each metal and which bronze it makes.
- **The first time** it has to get as hot as the hardest of its metals needs, 1084 °C for copper. Molds, pouring, and forging work as with copper.
- **Took too much?** Shift and right-click a cold crucible with an empty hand to take back what you added last.
- **Poor bronze** is every other mixture. Its tools are slow and no harder than copper. When it melts again it only counts as copper, so add what is missing.
- **To save metal**, forget about whole ingots: 23 copper and 2 tin nuggets, or 21 copper, 2 silver, and 2 gold ones, make 125 units. The rest stays in the crucible.
- Nuggets of tin, zinc, bismuth, silver, and gold melt into ingots of their own, but nobody can forge those.

| | Tier | Speed | Uses | Stab of a sword or spear | Throw |
| --- | --- | --- | --- | --- | --- |
| Tin bronze | 3 | 6.8 | 800 | 5.2 | 8.3 |
| Bismuth bronze | 3 | 6.5 | 880 | 5 | 8 |
| Black bronze | 3 | 7.1 | 880 | 5.5 | 8.8 |
| Poor bronze | 2 | 4.5 | 560 | 3.5 | 5.6 |

The uses are those of pickaxes, axes, shovels, knives, hammers, hoes, and sickles. All other tools of good bronze last at least twice as long as those of copper, too. A **bronze anvil** takes 1000 units of one and the same bronze. A copper anvil is hard enough for copper and bronze. [Iron](#working-iron) takes a bronze one.

## Repairs and scrap

- **Repair**: hold a worn tool or armor of metal in your main hand and a hammer of copper or bronze in the other one, aim at an empty anvil, and hold right-click for 2 seconds. Iron needs a bronze hammer and a bronze anvil. A repair takes bits of the same metal, or copper nuggets for copper: 5 for a tool, 3 for shears, and 20 for armor.
- It is as good as it gets then, which is 5 percent of a new one less each time. What was forged stays forged.
- **Take apart**: put it into the crafting grid with a chisel to get 70 percent back, new or worn. A tool gives 14 bits, armor 56 (also of plates, which take 120), and an anvil 7 ingots. No chisel takes a chisel apart.

## Copper tools and weapons

Put the head on top of a stick, as with stone. These are the uses of cast tools. Forged ones last half as long again.

| Tool | Uses | Good for |
| --- | --- | --- |
| Copper pickaxe | 400 | Tier 2, speed 5. Breaks the ores of copper, tin, zinc, bismuth, silver, and gold |
| Copper axe, shovel, knife | 400 | Speed 5 |
| Copper hammer | 400 | Forging, ramming earth, copper fences, and gates |
| Copper hoe | 400 | Tills a row of 3 blocks |
| Copper sickle | 400 | Right-click harvests ripe crops and left-click cuts grass, 3×3 blocks at a time |
| Copper saw | 300 | 6 planks from a log instead of 4 |
| Copper chisel | 300 | Turns an ingot or a workpiece into 20 bits, and see [repairs and scrap](#repairs-and-scrap) for the rest |
| Copper shears | 200 | Take the wool off sheep. They are always forged, which makes 300 uses. They need no handle and only half an ingot. The rest comes back as bits |
| Copper sword | 350 | Stabs for 4 points every 0.5 seconds, within 3 blocks. Nobody throws it |
| Copper spear | 350 | Stabs for 4.5 points, and hits for 7 when thrown |

The prospecting pick has [a section of its own](#prospecting). Horseshoes and horse tack have no use yet.

## Channels, bells, and copper fences

A stone hammer does not do for these recipes.

| Product | Made of |
| --- | --- |
| Water channel (4) | 4 cobblestone, 1 copper bit |
| Sluice gate | 1 ingot, 2 cobblestone, copper hammer |
| Copper fence (4) / gate | 1 / 2 ingots, copper hammer |
| Copper trough / water trough | 3 / 4 ingots, copper hammer |
| Horse tack | 1 ingot, 2 raw hides, 1 rope |

- A **water channel** is as high as farmland. Beside fresh water of the same height it fills, and leads it up to 48 blocks away. It waters fields like a lake, but you cannot draw from it, and animals do not drink there. It never freezes.
- Right-click a **sluice gate** to open or close it. A closed one keeps the water from everything behind it.
- Hold right-click to hang a **bell** on a sheep, goat, cow, or pig of your own, and take it back with Shift + right-click and empty hands. It rings on the way, shows on the map, and keeps the animal within 16 blocks even without a pen. A frightened one runs off, but comes back once it calms down.
- **Copper fences** are harder than wooden ones and join them. Copper troughs hold twice as much.

## Coal and fire bricks

| Coal | Depth | Pickaxe | A piece in a forge | Crucible | Ingots | With bellows |
| --- | --- | --- | --- | --- | --- | --- |
| Lignite | 6–32 blocks | Bronze | 0.75 h | 1100 °C | 600 °C | 1000 °C |
| Black coal | 16–56 | Iron | 1 h | 1200 °C | 700 °C | 1150 °C |
| Anthracite | 32–80 | Iron | 2.3 h | 1200 °C | 720 °C | 1200 °C |
| Charcoal | Burn it yourself | – | 0.5 h | 1300 °C | 750 °C | 1232 °C |

All coal is in sandstone and limestone, and anthracite in slate as well. You can get to iron without any, because charcoal is hotter than all of them.

Right below a seam lies the pale **fire clay bed**. Dig it with a shovel for 4 fire clay a block, or craft 4 out of 4 clay and a quartz shard. Four fire clay make a stack of raw fire bricks, which a pit kiln fires.

## Bloomery

Iron melts at 1482 °C, and no crucible gets that hot, so nobody can cast it. A bloomery turns the ore into blooms full of slag.

- The **bloomery** takes 2 stacks of fire bricks with 2 fire clay between them, and its **chimney** a fire clay above one stack. Put the chimney on top, or it does not light.
- **Load it** with right-clicks: 20 iron nuggets for each bloom, up to 6 blooms, and one piece of charcoal, black coal, or anthracite for each. There can only be one kind of ore and one kind of fuel. Until you light it, an empty hand takes everything back.
- It **burns** for 10 hours, also while you are away or asleep, and in the rain. Without its chimney it goes out, but nothing is lost, and it goes on once you have repaired and lit it.
- **Take the blooms out** with tongs in your off-hand and an empty main hand. They begin at 900 °C.
- Iron bits are as good as nuggets, 20 for each bloom.

## Working iron

- Iron takes an anvil and a hammer of tier 3, which means [bronze](#bronze), and more than 741 °C. The coals only reach 750 °C with charcoal, which is gone after a blow or two. Put **hide bellows** (3 raw hides, 3 planks, and a rope) down right beside the forge while you look at it, and right-click them a few times to get up to 1232 °C. A crucible heats up twice as fast, too.
- **Get the slag out**: put a hot bloom on a bronze anvil. The black voxels are slag. Cut them off with Split, and bring the iron into the green frame to get an ingot. You never lose any iron.
- **Tools** of iron can only be forged, in the shapes of bronze and as a scythe.

| | Tier | Speed | Uses | |
| --- | --- | --- | --- | --- |
| Pickaxe, axe, shovel, knife | 4 | 8 | 1600 | The pickaxe breaks black coal and anthracite |
| Hammer, hoe, sickle, scythe | 4 | – | 1600 | The scythe reaps 5×5 crops and takes 3 sticks |
| Saw, chisel, prospecting pick | 4 | 4.8 for the prospecting pick | 1200 | |
| Shears | 4 | – | 800 | |
| Sword, spear | 4 | – | 1400 | The sword deals 6, the spear 6.5, or 10.5 when thrown |

All of them are forged, so they really last half as long again and work a tenth faster: 2400 uses and a speed of 8.8 for a pickaxe.

- An **iron anvil** of tier 4 is made of two halves with 5 ingots each. Put a glowing ingot down, choose the half, add four more glowing ingots with right-clicks, and hammer all of it into shape. Both halves and a hammer of tier 3 make the anvil. [Steel](#steel) needs it.

## Helve hammer

It takes a helve head of bronze (100 units in a mold, or a forged ingot, but no poor bronze), 2 logs, 4 planks, and an axle. The hammer reaches over the block ahead of you, where a bronze anvil belongs. The axle comes in from the left or the right. It needs 3 kW, begins at 4 rpm, and is at its best at 10 rpm with 3 blows a turn, so put it right on the main shaft of a windmill. Lay a hot bloom on the anvil, and after some ten blows there is an ingot. Lay a hot iron ingot down without choosing a shape, and it becomes a plate. It makes no tools. With an iron anvil it also works on [blister steel](#steel) and steel plates.

## Crushing and refractory walls

A furnace for steel burns for days, so its walls take refractory bricks with ground minerals in them.

| Mineral | Found in | Pickaxe | Hammer that crushes it |
| --- | --- | --- | --- |
| Quartz shard | Quartz veins | Tier 1 | Tier 3, bronze |
| Bauxite | Sandstone and limestone, 4 to 48 blocks deep | Tier 2, copper | Tier 3, bronze |
| Olivine | Andesite and basalt | Tier 3, bronze | Tier 4, iron |
| Ilmenite | Andesite, basalt, and granite, 40 to 112 blocks deep | Tier 4, iron | Tier 5, steel |

- **By hand**, hold a chunk in one hand and a hammer in the other, aim at a crushing stone, and hold right-click. Each chunk takes 4 seconds and gives one powder.
- A **crusher** is a frame (4 logs, 2 planks, an axle, and a crushing stone) with a pair of caps, which you forge out of one ingot. Caps of bronze, iron, and steel crush what a hammer of the same metal does. It takes 3 kW, begins at 15 rpm, and is 4 times as fast as a hand at 60 rpm. The axle comes in from either side. Chunks go into the upper row, powder comes out in the lower one, and chunks of metal ore work as well. A crusher and a hammer of tier 2 give the frame and the caps back.
- **Bricks**: 8 fire clay and some powder make a stack of raw bricks. Fire it in a pit kiln and break it to get 4 refractory walls.

| Grade | Powder | Chance of each block to crack when you make steel |
| --- | --- | --- |
| 1 | 2 quartz, or 1 bauxite | 10% |
| 2 | 1 bauxite and 1 olivine | 5% |
| 3 | 1 bauxite and 1 ilmenite | 0.1% |

A cracked wall stays where it is. Break it for one fire clay, and put a new one there. Grade 1 is enough for steel, and grade 3 takes a steel hammer first.

## Steel

The whole furnace is 3 blocks long, wide, and high. A **fire grate** (2 iron ingots and a stack of fire bricks) is in the middle of the bottom, a **stone casket** (20 stones and a chisel) on top of it, and a **furnace door** (4 iron ingots and a hammer) in front of both. The other 23 cells are refractory walls, also the corners and the top. The crosshair tells which one is missing, and an orange frame shows it.

- **Load it**: open the door and right-click the casket with up to 16 iron ingots, then with as much charcoal or coke, and at last with one fire clay to close it.
- **Burn it**: right-click the grate with charcoal, coke, or any coal, for 30 hours at most. A piece lasts 4 times as long as in a forge. Light it and shut the door. It takes 120 hours, which is 5 days, so add coal every day. If the fire goes out, add coal, light it, and it goes on. While the door is open or a wall is missing, the coal burns, but the time does not count. It goes on while you are away or asleep, and rain does not put it out.
- **Empty it** with tongs in the off-hand and an empty main hand. Sneak and right-click to open it early, which gives everything back but the time and the clay.
- **Coke**: with coal instead of iron in the casket, the same furnace is a coke oven. After 12 hours 2 lignite make 1 coke, and 4 black coal make 3. Coke is the hottest fuel, 1340°C around a crucible, and lasts 1.25 hours in a forge.
- **Ingots**: blister steel is full of slag like an iron bloom, and takes an anvil and a hammer of tier 4, which means iron ones, and at least 801°C. It leaves the casket with 950°C, so whoever is quick works it at once. Heating it again takes bellows. A helve hammer works on it as well, with an iron anvil in front of it.

| | Tier | Speed | Uses | Also |
| --- | --- | --- | --- | --- |
| Pickaxe, axe, shovel, knife | 5 | 10 | 3200 | |
| Hammer, hoe, sickle, scythe | 5 | – | 3200 | |
| Saw, chisel, prospecting pick | 5 | pick 6 | 2400 | |
| Shears | 5 | – | 1600 | |
| Sword, spear | 5 | – | 2800 | The sword deals 7.5, the spear 8 in the hand and 12.5 when thrown |

All of it is forged, which adds half of the uses and a tenth of the speed. The steel anvil has tier 5 and two halves of 5 ingots, and nothing needs it yet. Steel bits are only good for repairs.

## Quenching and tempering

Only heads and blades of iron and steel can be hardened, before they get a stick. The tool keeps the gains, also after repairs.

- **Quench**: blow in a forge until the head has 815 to 1050°C, take it out with tongs, and right-click water or a barrel of water. A bare head gains speed and damage, and one under clay gains uses. Combine a head with one fire clay in the crafting grid to coat it.
- **Temper**: take it out of the forge at 550 to 700°C and let it get cold, which takes about an hour. It can also cool down in a forge that has gone out, where the heat at that moment counts. The next risk is one step lower. That costs 2% of speed and damage, but no uses.

| Time | Risk to crack | Under clay: uses | Bare: speed and damage |
| --- | --- | --- | --- |
| 1 | 5% | +20% | +10% |
| 2 | 10% | +37% | +18% |
| 3 | 15% | +51% | +26% |

Each piece takes three quenches at most, in any mix. Half of the bits are left of one that cracks. The coals of lignite get to 600°C, and to 1000°C with bellows, which is just right for both.

## Barrels and buckets

A **barrel** (6 planks and 2 ropes) holds 50 liters and one kind of thing in them. A **bucket** (3 planks and a rope) holds 10 liters, a cooking pot 6, and a bowl 1, and all of them are either full or empty. Right-click fresh water to fill a bucket or a pot, and a barrel to empty it into there or to fill it again. Right-click with what you want to soak, and with an empty hand to take it out. The label tells what is in there, what comes of it, and what is missing.

Lime, borax, and salt mix with water at once. Everything else needs the lid: sneak and right-click with an empty hand. Nothing goes bad below it, and the time goes on while you sleep or walk away. It stands still with the rest of the world while the game is closed. Open it with an empty hand when it is done. You can sneak to open it earlier, which only wastes the time. In an open barrel, milk and meat do go bad. If you break a barrel, the liquid is gone.

| Liquid | With | Closed for | Makes |
| --- | --- | --- | --- |
| 5 l of water | 1 lime | at once | Limewater |
| 10 l of water | 1 borax | at once | Borax solution |
| 5 l of water | 2 salt | at once | Brine |
| 10 l of water, and again | 1 oak or acacia log | 1 day each | Weak and then strong tannin |
| 1 l of water | 1 berry | 10 days | Fruit wine |
| 2 l of water | 1 honey | 14 days | Mead |
| 3 l of milk | – | 12 hours | 1 butter |
| 5 l of milk | 1 salt | 3 days | 2 cheese |
| 1 l of brine | 2 raw meat or fish | 3 days | 2 salted ones |
| 1 l of brine | 2 vegetables to pickle | 5 days | 2 pickles |
| 2 l of water | 8 dry grass | 7 days | 3 silage, which is mash |

A liquid turns as a whole, so there has to be enough for all of it. Anything else leaves the rest of the liquid.

**Gutters** (4 out of 5 planks) lead sideways, and **clay pipes** (a bundle of 4 out of 6 clay, fired in a pit kiln) straight down. Begin right beside fresh water or a full channel, and put an open, empty barrel right below the end: 2 liters run in every second until it is full. A **tap** on the side of a barrel makes that a source as well. The way can be 64 blocks long, and nothing runs while nobody is near.

## Tanning

Each raw hide gives one leather: a rabbit has 1, sheep, pigs, and wolves 2, a deer 3, a cow or a bear 5. Every soak takes 2 liters a hide.

1. Close raw hides into limewater or borax solution for 20 hours.
2. Scrape them on a **scraping beam** (a log, a plank, and 2 sticks), with a knife in the off-hand, for 3 seconds each.
3. Close them into weak tannin for 3 days, and then into strong tannin for 4.5 days.
4. Without oak and acacia, close scraped hides into borax solution for 12 days instead.

One leather makes 2 **belts**. A **leather backpack** (6 leather and 2 belts) has 18 slots, but only one basket or backpack fits on your back. **Small bellows** (3 leather, 3 planks, and 2 copper bits) blow for 3 minutes with every push, and hide bellows for 1.5. **Leather armor** (6 leather, a belt, and a linen thread) and a **gambeson** (7 linen cloth and 2 linen thread) are one level above wooden armor. The gambeson also keeps you 3 °C warmer while it is dry.

## Windmills and machines

| Product | Made of |
| --- | --- |
| Axle (2) | 1 log, chisel |
| Axle stand | 1 axle, 2 planks, 2 sticks |
| Angle gear | 1 axle, 4 planks, 4 sticks |
| Pinion / large gear | 1 axle and 2 planks / 1 axle, 4 logs, and 4 planks |
| Clutch / brake | 1 axle and 2 raw hides, with 2 sticks and 1 plank / 1 stick and 2 planks |
| Windmill hub | 1 axle, 4 logs, 4 copper bits |
| Windmill sail | 4 linen cloth, 4 sticks, 1 rope |
| Millstone | quern, 1 axle, 4 planks, 3 logs |
| Sawmill | any metal saw blade, 1 axle, 4 planks, 2 logs |

- **Where to build**: the higher, the more open, and the nearer to the sea, the more wind. Aim at the hub to read the wind and what costs it the most. Mills within 12 blocks take the wind from each other.
- **Sails**: hold at least 4, aim at the hub, and hold right-click to put up 4 at a time, 8 at most. An empty hand takes 4 down. Nothing may stand where they sweep.
- **Shafts** go on from the side that you click on and only join end to end. Angle gears turn corners. A pinion parallel to a large gear, with one block in between, turns 5.5 times as fast, and the shaft of the large gear carries 5.5 times the load. More than 4 level axles in a row need a stand. For gearboxes, belts, and chains see [below](#gearboxes-belts-and-line-shafts).
- A **millstone** and a **sawmill** open with right-click, with material in the upper row and products in the lower one, and work without anybody around. A millstone grinds from 5 rpm on and 4 times as fast as a hand at 60 rpm. A sawmill needs 100 rpm and cuts 8 planks from a log.
- Right-click a **clutch** to rest what is behind it, and a **brake** to stop everything.
- **Trouble**: above 100% load a shaft creaks and trembles, and after 12 seconds, or 4 above 150%, the part that has borne the most breaks, and nothing else. A short rest does not save it: it takes as long to recover, and three times as long after more than 150%. Above 15 m/s a mill without a brake loses 4 sails after 90 seconds.
- As long as any part lies in land that is not loaded, everything rests. It goes on when you are back, without making up for the time.

## Gearboxes, belts, and line shafts

| Product | Made of |
| --- | --- |
| Gearbox | gearbox case (4 logs, 4 planks), set of wooden gears (1 axle, 5 planks) |
| Bronze gearbox | gearbox case, set of bronze gears (1 axle, 2 bronze ingots of any kind) |
| Pulley | 1 axle, 2 planks, 2 sticks |
| Iron chain (4) | 20 iron bits |
| Shaft hanger | 1 axle, 2 planks, 2 sticks |
| Flywheel | 1 axle, 2 iron ingots, 4 logs, 2 planks |
| Freewheel | 1 axle, 2 copper bits, 2 raw hides, 1 plank |
| Storm brake | brake, 2 iron bits, 1 stick |
| Frame saw | any metal saw blade, 1 axle, 4 planks, 2 logs |

- The arrow on a **gearbox** points to its front. A gear tells the back against the front, and power can come in at either end. A wooden one has the gears 1:1 and 1:3, and a bronze one 3:1 as well. Right-click to shift, but only while its own shaft is slower than 3 rpm: open a clutch or set a brake first.
- **Belts and chains** go around two parallel pulleys in line with each other, 2 to 8 blocks apart, also at a slant, with nothing in between. Right-click one of them with a belt or a chain, and it goes to the nearest free pulley. It takes one for every 4 blocks. An empty hand takes it off. A belt loses 5% and passes on 2000 N·m. Above that it slips: some machines behind it rest, and it smokes and squeals, but it never breaks. It only saves shafts as fast as its own, not gears where they slow down again behind it. A chain loses 2% and breaks above 4500 N·m.
- A **line shaft** runs below the ceiling on shaft hangers, one every 4 blocks like the stands on the ground. Every machine gets a pulley, a belt, and a clutch. A helve hammer belongs on the slow shaft before the gearbox. Two of them together are too much for wooden gears, so a second one is best served by a second windmill.
- A **flywheel** steadies the speed, takes the jerks of a helve hammer, and keeps machines at work for a while when the wind drops. It does far more on a fast shaft, and makes every start and stop slower.
- A **freewheel** only passes power on from its back to its front, and lets go by itself of a mill that is slower or held. So two mills can drive one workshop. A **storm brake** sets itself above 15 m/s and comes loose below 12.75.
- A **frame saw** begins at 15 rpm, takes 4 seconds a log at 60 rpm, and also cuts 8 planks. Right-click a helve hammer at rest to move its cams by half a stroke, and the jerks of two hammers make up for each other.
- **What gives way first**: a belt slips, a chain breaks, a gear loses its teeth (5500 N·m, or 5800 in a bronze gearbox), and an axle breaks at last (6000). Only the part in danger trembles and turns red. Of a gear some planks are left, a gearbox leaves its case, and an axle can be used again. Press H while you aim at a network in trouble to read what holds it up and where.

## Water wheels, pumps, and workshops

| Product | Made of |
| --- | --- |
| Water wheel | 1 iron axle, 8 planks |
| Screw press | 1 axle, 4 logs, 3 planks, 1 iron ingot |
| Mill bellows | 1 axle, 4 planks, 3 leather, 5 iron bits |
| Screw pump (2) | 1 axle, 6 planks, 5 copper bits |
| Iron axle (4) | 2 iron ingots, iron hammer |
| Iron bearing / iron shaft hanger | 1 iron axle, 2 planks, 10 iron bits |
| Iron pinion / large iron gear | 1 iron axle and 20 iron bits / 1 iron axle, 4 iron ingots, and 20 iron bits |
| Iron angle gear | 1 iron axle, 4 planks, 20 iron bits |
| Iron gearbox | gearbox case, iron gears (1 iron axle, 2 iron ingots) |
| Steel chain (4) | 20 steel bits |
| Hopper / chute (2) | 5 planks and 2 copper bits / 3 planks |

- A **water wheel** sits on a level shaft and needs free space all around. Water in this world does not flow by itself, so dig a channel:
  - Lead it out of a lake and end it right above the shaft, 2 blocks up and in the direction of the wheel. The water falls into the buckets and gives up to 3 kW. A pit beside the lake is enough for that.
  - Or lead it through right below, 2 blocks down, to an end with a drop. That gives up to 1.5 kW. The block in front of the end and the one below that have to be free, or the water stands still. From the lake to that end it can be 48 blocks long.
- **Enough water**: the inlet is the block of the channel beside the lake, which needs 64 blocks of open water. Wheels behind the same inlet share it. There is 110% in spring, 75% in summer, 90% in autumn, and in dry land as little as 70% of that. When the lake freezes at the inlet the wheel stops, and breaking the ice does not help. A sluice gate turns it on and off. Ask before you touch the channel of somebody else: another wheel upstream takes half of the water.
- **Together**: with a freewheel behind the wheel and one behind the windmill both push the same shaft, and whichever stops lets go. Machines that are too much stop by themselves, and those that need the least speed stay.
- Stack a **screw pump** up to 8 parts high, each of which takes 0.25 kW. It begins at 20 rpm and is at its best at 60. The lowest part stands beside water or a full channel, or above it, and the shaft comes in at the top or from below. A channel or a gutter beside the top fills as if it began at a lake, and only runs dry 30 seconds after the pump stops. If every way out beside the top is shut, the pump rests. Sea water stays out of channels. Without a channel, and with one side open, it empties a pool of up to 600 blocks, one every 4 seconds at 60 rpm. Water from a pump turns no wheel.
- A **screw press** does everything that the oil press does, with its shaft at the top, from 4 rpm on and 4 times as fast as a hand at 15. Both presses can stand on an open barrel, into which 2 berries give 1 liter of **juice**. A bowl of it has 90 satiety. It stays fresh for 96 hours in the open and is fruit wine after 5 days below a lid.
- **Mill bellows** face a forge, with the shaft from side to side, and blow without a break above 15 rpm.
- **Iron parts** lose half as much as wooden ones. An iron axle bears 12000 N·m, iron gears 11000, an iron gearbox with three gears 11600, and a steel chain 9000. They fit together with wood. Clutches, brakes, flywheels, and pulleys only come in wood and bear 6000.
- A **hopper** takes 1 thing a second out of the container above and passes 1 on to the one below. It empties the products of a machine and fills in material, and catches what falls onto it. A **chute** leads things one way, up to 16 of them in a row, and lets them fall below where there is no container ahead. They do not sort, wait when there is no room, and leave fires, anvils, barrels, and the boxes of villages alone.
- **Care** is one click each, and nothing ever breaks without it:

| | After | Effect | What to do |
| --- | --- | --- | --- |
| Axle stand, shaft hanger | 12 days | loses 3 points more | hold right-click with fat or oil, one lump does the nearest 8 |
| Sails | 24 days | 25% less power | hold right-click with 1 sail |
| Snow on the sails | 3 hours of snow | 40% less power | right-click with an empty hand, or wait for a thaw |
| Water wheel | 16 days | 40% less power | right-click with an empty hand |
| Belt | 24 days | passes on 1500 N·m | right-click with new belts; 2 worn ones and 1 linen thread make 2 again |

You can turn off "Mills need care" when you create a world.

## Beehive kiln, glass, and cement

A **beehive kiln** is a brick house that you walk into, and fires up to 17 pieces at once: stacks of bricks and tiles go two high, while trays of glass and heaps of limestone and cement meal do not stack, so that 9 fit. Put its **hearth** (5 bricks, 1 iron ingot) on the ground. Around it goes a wall of 5×5 without the corners, two blocks high, with an iron furnace door in the middle of one side, and a roof of 3×3 on top: 31 bricks in all. Plain bricks and all three grades of refractory bricks fit together. Aim at the hearth to see which brick is missing.

- Set one raw piece down in each block. Stacks of bricks and tiles go two high. Whatever a pit fires, the kiln fires too.
- The hearth takes lignite, black coal, anthracite, charcoal, and coke, up to 30 hours. Coal lasts twice as long as in a forge. In a mixture the coolest one counts.
- Light it, set the last two pieces down between the hearth and the door, step out, and shut the door. It takes 10 hours. With an open door or a gap in the wall the time does not count, and if you add or take a raw piece it begins anew. What is not hot enough stays as it is.
- After each firing every brick can crack: 20% of plain ones, 10%, 5%, and 0.1% of the three refractory grades. Replace the cracked ones.

| Raw piece | Made of | Heat | You get |
| --- | --- | --- | --- |
| Raw brick stack | 8 clay, 2×2 with 2 in each cell | any coal | 4 bricks |
| Raw tile stack | 5 clay, a row and one below each end | any coal | 4 terracotta |
| Limestone heap | 4 limestone chunks | 1000 °C | 8 lime |
| Glass batch | 4 sand, 1 lime | 1200 °C, black coal or better | 4 glass |
| Cement meal | 4 lime, 4 clay | 1300 °C, charcoal or coke | 2 clinker |

A pit fires bricks and tiles as well, one stack at a time, which is where the bricks of the first kiln come from.

- 3 glass make 8 **windows**, which stand at one side of a block, close a room, and let the light in.
- 3 glass and 1 beeswax make a **glass jar** with 6 slots, in which food spoils a quarter as fast as in a chest. A cellar helps on top of that.
- A **greenhouse** is a closed room of at most 14 blocks each way with glass overhead that sees the sky. With nothing but glass in the ceiling it is 10 °C warmer inside, with half of it 5 °C, and never above 20 °C, so no summer is too hot. Flax grew on 100 instead of 67 days of a year in our test, for 5 harvests instead of 3. Rain stays out, so water it yourself.
- Grind clinker into **cement** at a quern. One cement, 2 sand, 2 gravel, and a bucket of water make 8 **concrete**, and you get the bucket back. 3 concrete make 6 slabs.
- 2 concrete and 1 gravel make 4 **pavement**, on which everybody walks and runs 30% faster.

## Dyes

There are dyes in sixteen colors. Grind flowers at a quern: poppies for red, cornflowers for blue, dandelions for yellow, heather for purple, and orchids for magenta, one from each. Hematite chunks give 4 red, malachite chunks 4 green, and charcoal gives 2 black. One lime makes 2 white. One lime in 5 liters of weak tannin gives 4 brown at once. For all other colors, craft two dyes together to get 2.

8 glass, terracotta, white plaster, white cloth, or wool carpets and 1 dye make 8 dyed ones. 4 sand and 2 lime make 4 white plaster, and 2 wool cloth 1 white cloth. Linen and wool clothes, gambesons, and leather armor change their color with 1 dye in the crafting grid. They stay as worn as they were, and keep the color when you mend them.

## Power loom

Craft it from 4 planks, an axle, a loom, 10 iron bits, and a belt. It takes 1 kW and at least 15 rpm, and is fastest at 60. The material decides what it weaves, and hoppers can fill and empty it:

| Material | Product | By hand |
| --- | --- | --- |
| 2 flax fiber | 1 linen cloth | spin twice and weave once, 12 seconds |
| 2 wool | 1 wool cloth | 12 seconds |
| 4 reeds | 1 rope | 6 reeds |
| 20 linen thread | 1 windmill sail | 4 linen cloth, 1 rope, 4 sticks |
| 4 yarn | 3 carpets | 2 of them |

At its rated speed it weaves 960 cloth in a day of 48 minutes. Hands that never rest make 240.

## Rocks, ores, and caves

From top to bottom there are sandstone, limestone, slate, and a lot of granite, with andesite and basalt at the very bottom. Where lava once ran over the land, these two lie on top instead. Each ore grows only in some rocks:

| Rock | Ores |
| --- | --- |
| Sandstone, limestone | Malachite, sphalerite, hematite, bauxite, lignite, black coal, anthracite |
| Slate | Sphalerite, bismuthinite, magnetite, anthracite, quartz veins |
| Granite | Native copper, cassiterite, magnetite, ilmenite, quartz veins |
| Andesite, basalt | Native copper, bismuthinite, olivine, ilmenite, quartz veins |
| Quartz veins | Cassiterite, silver, gold |

- **Stones with ore** lie on the ground and give 1 to 3 nuggets at a touch, once. Right below them, at most 10 blocks deep in the rock, is the same ore. Orange means native copper and green malachite, and both give copper nuggets. Nearly every spawn has some within 500 blocks, and on a copper field there is a group about every 200 blocks.
- The four **grades** give 3, 4, 6, and 9 nuggets a block, and 2, 2, 3, and 5 of tin, silver, and gold. About 2 percent of the blocks have crystals and give twice as much. Metal ores drop chunks, which have to be [crushed](#mining). Most lodes of copper have 20 to 60 blocks.
- A stone pickaxe breaks quartz. Metal ores need a pickaxe of tier 2, which means a [copper one](#copper-tools-and-weapons). Hematite, magnetite, and lignite take a [bronze one](#bronze), and black coal and anthracite an [iron one](#working-iron). Bauxite, olivine, and ilmenite have no grades, see [below](#crushing-and-refractory-walls).

On land there is a **cave** about every 200 blocks. You can walk into more than half of them, and the others begin with a shaft. The way to the first hall needs no climbing, and in many caves an easy passage leads to a lode that lies open. Beyond that you need ropes and ladders. There is no daylight, some caves have fresh water at the bottom, and wolves or bears live in some halls. They fear a torch on the ground. Stalactites hang in sandstone and limestone, and **saltpeter** at the foot of dry walls is found nowhere else.

## Prospecting

A **prospecting pick** tells where the ore is. While it is in your main hand, the right side of the screen shows how it works and what it has found, and R switches between its two uses. It breaks rock and ore like a pickaxe, but nothing drops, so do not mine with it. Only natural rock and ore count.

- **Density**: three blocks of rock make a complete reading. They have to be at least 4 blocks apart and within 24 blocks of the first one. One only names the plentiful ores, two add how plentiful they are, and three give numbers, show the rare ores, and put the reading onto your map. It is about the place of the first block.
- **Node**: one block of rock counts the ore that is really there within 6 blocks: a trace (1–3), a little (4–10), some (11–25), much (26–50), or plenty. It tells no direction. Use it again in the middle and at the edges of a hole to see whether any ore is left nearby.

The number behind an ore says how many out of a thousand shafts, one block wide, would meet it here if the rock is right. It comes from the same formula as the lodes, and it stays the same when you have dug them out.

"Prospecting" above the large map shows the readings, brighter where there is more. Choose an ore to see only that one, and point at a dot for all numbers. Each 32 by 32 blocks have one reading, and there is room for 2048. You keep them when you die.

Density does not show the thin copper and tin right below the soil, quartz veins with the silver, gold, and cassiterite in them, saltpeter, rock salt, or borax. A sample for density wears the pick once, and a node twice.

## Mining

- Metal ores drop **chunks** that stack to 64, and two of them if they have crystals. Chunks take less room than nuggets, so carry them home. Coal and quartz need no crushing.
- **Crushing** takes a copper hammer and wears it once for each chunk. Use the crafting grid, or a **crushing stone** made of three cobblestone in the top row and a log in the middle. Hold the chunks in one hand and the hammer in the other, and hold right-click for 0.8 seconds a chunk.
- An **ore bin** takes 7 planks and a stick. The upper row of its 16 slots is for chunks, and the lower one for nuggets, copper bits, coal, and other minerals.

Do not stand on the block that you dig out of a shaft, because there may be a cave below. Climb on ladders or ropes, place a torch every few blocks, and put a fence around the top. Far from home, a bed, a fire pit, a chest, a crushing stone, and an ore bin make an outpost.

## Molding pottery

Clay lies in low grassland that is neither too cold nor too dry. Where blue-gray patches show through thin turf, the ground is clay three blocks deep. Shallow lakes have it on their beds, too. Each block gives four pieces. You can dig it by hand, but a shovel is faster.

1. Hold clay and right-click flat ground to lay down a lump, which uses up one piece. A panel with the shapes opens at once. Pick a raw flowerpot, crock, storage vessel, cooking pot, or stack of bowls.
2. Thin black frames show the cells that this layer still lacks. With clay in your main hand, hold left-click on them. Every 0.1 seconds, a dab fills whatever is missing in the 3×3 cells around the crosshair. Clay never goes beyond the shape, so you cannot spoil it.
3. When a layer is full, the frames rise to the next one. Keep the button down and follow the rim. With some practice, the 7 layers of a pot take about 5 seconds and the 14 layers of a vessel about 20.
4. Every 25 cells take one piece of clay from your main hand. Together with the first piece, a stack of bowls needs 5, a flowerpot 9, a crock 10, a cooking pot 18, and a vessel 24.
5. The raw piece goes to whoever fills the last layer. It drops on the spot if their inventory is full.

Aim at a lump to see which layer is in work and how many cells it lacks. Until the first dab, right-click it to choose another shape. You can leave at any time and come back later, even after closing the world, and other players can help. Hold left-click with anything but clay for half a second to take the lump apart and get all of its clay back. Like a stone blank, a lump needs a block with a full top face below it and cannot lie in water.

## Firing pottery

A raw piece has to burn in a pit for 8 hours of game time, 16 minutes with the default calendar. Aim at the piece or its kiln to see what it needs next.

1. Dig a pit one block deep. Its floor and all four sides must be full, solid blocks, and walls of placed blocks work as well. Put the raw piece inside. Each pit fires one piece, so leave a block between two pits.
2. Right-click it with 8 dry grass, then with 8 sticks, then with 4 logs. Each step takes its whole share at once. Any kind of log works, but all four must come from one stack.
3. Light the kiln with a click of a lit torch, or hold right-click with a bow drill for 3 seconds. The torch is not used up.
4. When the time is over, the cover is gone and the finished piece stands in the pit. You can pick it up by hand.

Cut grass with a stone knife in your main hand to get **dry grass**: one from each plant and two from tall grass of two blocks. The shortest grass has none, and without a knife nothing drops.

Rain puts out a kiln under the open sky. It keeps the hours it has burned and goes on once you light it again. No spell of rain or snow lasts longer than 3 days. Every two and a half days on average it stays dry for half a day, which is enough for a whole firing. Other pauses can be much shorter. A roof keeps the rain off, and snow does no harm. The kiln goes on burning while you are away.

Take a kiln apart before the first fire to get all of its cover back. After that the cover is lost. The raw piece stays in the pit either way, ready for a new cover. Standing on a burning kiln hurts as much as standing in a fire pit.

## Using storage vessels and flowerpots

Right-click a storage vessel to open its 12 slots, which work like those of a chest. Food inside spoils at half the usual speed, and the tooltip shows the longer time. A chest holds more but does not keep food fresh.

Pick dandelions, poppies, cornflowers, daisies, heather, orchids, and ferns by hand. Each gives itself back, ready to go into the ground again or into a pot. Flowers of two blocks and large ferns cannot be picked. Right-click an empty flowerpot with one of the seven plants in either hand to put it in. A pot holds a single plant, so dig the pot up to change it.

You can dig up both by hand, and they fall when the block below them goes. Either way, everything inside comes out with them.

## Cooking meals

Mold a cooking pot and bowls from clay and [fire them](#firing-pottery). Four bowls are molded and fired as one stack, which gives all four when you pick it up.

1. Right-click fresh water with the empty pot to fill it.
2. Right-click a fire pit with the filled pot to set it down. The pit must not have food on its rack.
3. Right-click the pot to open it. The first two slots hold the base, which decides the meal. The last two take extras and can stay empty. A slot takes up to 6 pieces of one ingredient. All slots in use must hold the same number, and each piece makes one portion.
4. A lit fire starts the cooking by itself. One portion takes an hour of game time, and each further one 0.1 hours. When the fire goes out, the meal waits for the next one. Any change to the ingredients starts the time again. The pot goes on cooking while you are away.
5. Right-click the finished meal with a bowl to take one portion at a time. Take the empty pot off the fire to fill it with water again.

| Meal | Base | Extras |
| --- | --- | --- |
| Stew | two vegetables | anything but fruit and sugar |
| Stew | a protein and a vegetable | anything but fruit and sugar |
| Soup | a vegetable and a grain | anything but fruit and sugar |
| Porridge | two grains | anything, also sugar |
| Porridge | a protein and a grain | anything but fruit and sugar |
| Compote | two fruits | fruit or grain |
| Jam | two fruits | one sugar, and more fruit |

Oil goes into all of them but compote and jam.

With fuel or a lighter in your hand, a click still feeds or lights the fire. Shift + right-click with an empty hand takes the pot off. Raw ingredients go back into your inventory, and what does not fit falls down. A pot with a meal in it stays on the fire. Breaking the pit drops the pot and raw ingredients, but a finished meal is lost.

A meal gives the sum of its ingredients, and each of them gives about half as much again as when eaten raw. Roasted food cannot go into the pot. Meals stack to 4 when they hold the same ingredients and are equally fresh. You get the bowl back after eating. For 30 minutes of game time after a meal, neither your satiety nor your nutrition goes down. A meal begins as stale as the worst of its ingredients. It stays fresh for 72 hours at 20 °C, or 120 for jam, and goes bad within another 48, which leaves only the bowl.

| Ingredient | Group | Eaten raw | Per portion of a meal |
| --- | --- | --- | --- |
| Wild strawberry | fruit | 80 | 120 |
| Lingonberry | fruit | 90 | 135 |
| Blueberry | fruit | 100 | 150 |
| Acerola | fruit | 110 | 160 |
| Cattail root | vegetable | 80 | 120 |
| Bolete | vegetable | 120 | 160 |
| Carrot | vegetable | 100 | 150 |
| Grain | grain | only cooked | 120 |
| Flax seeds | grain | only cooked | 120 |
| Corn | grain | only cooked | 130 |
| Flour | grain | only cooked | 120 |
| Soybeans | protein | only cooked | 140 |
| Potato | vegetable | only cooked | 140 |
| Pumpkin | vegetable | only cooked | 220 |
| Beet | vegetable | 60 | 130 |
| Pickles | vegetable | 110 | 150 |
| Salted meat | protein | 160 | 200 |

A roasted potato gives 190, roasted corn 180, and a loaf of bread 300. Raw food that joins a batch halfway shares the progress so far with it, on a fire pit as well.

## Eating well

Food belongs to five groups: protein, vegetables, grain, fruit, and dairy. Protein comes from meat, eggs, and soybeans, and dairy from [milk](#raising-animals). Every group has a level from 0 to 100, which begins at 0 and survives death.

- Every 100 points of satiety raise the level of their group by 40. A meal counts for each of its ingredients. Only the satiety that you really gain counts, so eating with a full stomach is a waste.
- Every level goes down by 5 a day.
- Each group at 80 or more adds 2.5 to your 15 points of health, up to 27.5 with all five. When a level falls below 80, you lose the extra health with it.

The inventory shows the five levels, a mark at 80, and your current limit. The health bar keeps its length. Its bright end is the extra health, and the numbers above it appear once your limit is higher than 15.

## Keeping food

Heat makes food spoil faster: 0.1 times as fast at 0 °C and below, 1 at 20 °C, and 2.5 at 40 °C and above. What you store it in multiplies with that, down to 0.05. While you are away, food ages by the weather of each hour that passes, just as if you had stayed.

A **cellar** is a closed room whose walls, floor, and ceiling are earth, stone, or pottery. Planks, thatch, and glass do not work. Its doors count whether they are open or shut. No sunlight gets in, apart from what falls through an open door, and it is at most 32 blocks each way. Dig a small room into a hillside, hang a door, and put a container inside.

- In a cellar the temperature counts for 0.25 at most. When it is colder outside, the weather counts, so a cellar is never worse in winter.
- One door does no harm. Every other one adds 0.05, up to 0.5.
- Aim at a container to see whether it stands in a cellar and how fast food spoils there. If it does not, the line names the gap, the window, or the block that is no wall, and its position. A space that is longer than 32 blocks in any direction and has no way to the open sky is called too large. The speed shown is an estimate that can be off by about 0.02.
- Food ages once an hour of game time.

A **granary** has 16 slots, the upper row for grain and the lower one for seeds, and food in it spoils at 0.75 times the usual speed. R is 2 reeds, C is 4 clay, and P is a plank.

```text
R R R
P C P
P P P
```

A **crock** keeps meals through the winter. Mold it from 10 clay, fire it, and right-click a finished pot with it to take up to 4 portions. Put the filled crock and 1 clay into the crafting grid to seal it. The meal then spoils at 0.1 times the usual speed, also in a vessel or a cellar. Hold right-click with the crock to eat a portion without a bowl. The first bite breaks the seal, and you can seal it again. Sealing does not make old food fresh.

## Staying warm

In survival mode you feel the air temperature plus the warmth of your clothes, 10 °C less when you are soaked, and up to 15 °C more beside a burning fire pit or oven. The numbers show next to your health as soon as you get cool or wet.

- In a closed room of up to 14 blocks each way, the air counts as 5 °C at least, and a fire pit gives all of its 15 °C. Outdoors its warmth fades to nothing over 6 blocks.
- Heavy rain soaks you in half an hour of game time and water within minutes. Snow does not. You dry in an hour, up to four times as fast by a fire.
- After 3 hours below 0 °C you **freeze**. You lose half a point of health every 10 seconds, move at 0.75 times your speed, and do not heal. It stops as soon as you feel 0 °C again, and the 3 hours start over. There is no heatstroke.

Put clothes into the first two slots on the left of your backpack.

| Clothes | Made of | Warmth | Wear out in |
| --- | --- | --- | --- |
| Flax shirt | 4 linen cloth | 2 °C | 480 game hours |
| Flax trousers | 4 linen cloth | 1 °C | 480 game hours |
| Reed coat | 12 reeds, 4 dry grass, 1 flax fiber | 3 °C | 240 game hours |
| Reed leggings | 8 reeds, 4 dry grass, 1 flax fiber | 2 °C | 240 game hours |
| Hide coat | 4 raw hides, 1 flax fiber | 5 °C | 360 game hours |
| Wool coat | 4 wool cloth, 1 yarn | 7 °C | 600 game hours |
| Wool trousers | 4 wool cloth, 1 yarn | 4 °C | 600 game hours |

**Armor and shields** help against spears, arrows, wolves, and kicks, but not against falls, fire, cold, or hunger. Wooden armor goes into the slot for plates. It takes 0.5 off every hit and then a fifth of the rest, lasts for 80 hits, and gets a quarter back with 2 planks. Press X to take a shield into the off-hand. It takes 1 point off each hit from the front, or 3 while you sneak, and lasts for 60. You cannot hold a torch at the same time.

```text
armor         shield
2P .  2P      .  2P .
2P 2F 2P      2P 2F 2P
2P 2F 2P      .  2P .
```

There are **three layers** of armor, each with a slot of its own that wears down and is mended by itself: a lining (hide vest, leather armor, or gambeson), mail (copper scales or bronze chains), and plates (wood, iron, or steel).

- Only the piece of the highest level stops anything. Mail needs a lining below it, and iron and steel plates need both. For each layer that is missing, their share shrinks by a quarter. Wood needs nothing.
- Weight adds up. In iron plates over chains over leather you walk 15% slower and get hungry 20% faster. Arrows stray by 2 degrees when you wear plates of metal.
- A hit wears down the outermost piece, and the next one as well if its level is higher than that of the first.

**Metal armor** takes two scales or rings in each of the eight outer cells. An ingot on an anvil makes 4 of them. Iron and steel plate armor takes 6 plates and a belt, with one plate from each ingot, which a [helve hammer](#helve-hammer) makes as well. A hide vest is 3 raw hides and a linen thread.

| Armor | Level | First | Then | Hits |
| --- | --- | --- | --- | --- |
| Hide vest | 1 | 0.5 | 10% | 60 |
| Wood | 1 | 0.5 | 20% | 80 |
| Leather | 2 | 0.5 | 25% | 120, 5% slower and 5% hungrier |
| Gambeson | 2 | 1 | 15% | 100, 3% slower |
| Copper scales | 3 | 1 | 30% | 160, 5% slower and 5% hungrier |
| Tin bronze chains | 4 | 1.5 | 37% | 320 |
| Bismuth bronze chains | 4 | 1.5 | 35% | 352 |
| Black bronze chains | 4 | 1.6 | 38% | 352 |
| Poor bronze chains | 3 | 1.05 | 25% | 224 |
| Iron plates | 5 | 2 | 45% | 480, 5% slower and 15% hungrier |
| Steel plates | 6 | 2.5 | 50% | 640, 4% slower and 13% hungrier |

All chains make you 5% slower.

Blows have levels as well: 1 for stone spears and kicks, 2 for bows and wolves, 3 for copper and poor bronze, and 4 for good bronze and bears. For each level above that of the armor, a quarter of the share is gone, but never the last quarter. A hit still takes at least 0.5, or all that it had if that is less. Whatever a shield stops completely takes nothing. [Repair](#repairs-and-scrap) metal armor on an anvil.

Clothes only wear while you have them on. Below half of their durability they get less warm. To mend them by a quarter, craft them together with a piece of the same cloth, 3 reeds for the reed coat, 2 reeds for the leggings, or a raw hide for the hide coat.

## Spinning and weaving

The spinning wheel and the loom are made of wood, so you can weave linen before you have any copper. Wool takes [copper shears](#raising-animals).

```text
wheel    loom     coat     trousers  shirt    trousers
. S .    P S P    C . C    C Y C     L L L    L . L
S F S    P F P    C Y C    C . C     . L .    L . L
P P P    . S .
```

P is a plank, S a stick, F a flax fiber, C wool cloth, Y yarn, and L linen cloth.

| In your hand | Aim at | You get | Time |
| --- | --- | --- | --- |
| 1 wool | Wheel | 2 yarn | 3 seconds |
| 1 flax fiber | Wheel | 2 linen thread | 3 seconds |
| 4 yarn | Loom | 1 wool cloth | 6 seconds |
| 4 linen thread | Loom | 1 linen cloth | 6 seconds |

Keep right-click down to go on. A coat and trousers take 17 wool, which three average sheep give in two rounds.

- Three wool cloth in a row make a **blanket**. With a hay bed it becomes a **blanket bed**, which keeps you 8 °C warmer while you lie in it.
- Two wool cloth in a row make four pieces of **carpet** for level ground, which takes dye.
- With a windmill or a water wheel, a [power loom](#power-loom) does both.

## Weaving baskets and reed chests

Cut reeds or cattails with a stone knife in your main hand to get one or two **reeds** from each plant, whichever half you hit. Without a knife nothing drops. The cut leaves a stub that grows back in two to three days of game time, once there is room above it.

Dig out the stub of a cattail to get a **cattail root**, by hand or faster with a shovel. It restores 80 points of satiety, or 140 after roasting on a fire pit, and starts to rot after 48 hours. The plant does not grow back without its root. Reeds have none.

`R` takes one reed, `2` and `3` need at least that many in the cell, and `.` stays empty:

```text
Basket (10 reeds)    Reed chest (24 reeds)
R . R                3 3 3
R . R                3 . 3
2 2 2                3 3 3
```

A **basket** goes into the slot below the off-hand and adds 12 slots to the left of the panel. Items first join stacks of their kind, then take empty slots in the hotbar, the backpack, and last the basket. You can carry only one, and it does not fit into the backpack, a chest, or another basket.

- Press **B** to put it down with everything in it. Right-click opens it.
- Dig it up by hand to take it back along with its contents. If you already carry one, the contents and the empty basket drop separately. The same happens when the block below goes.
- Lift an empty basket out of its slot with the mouse to throw it away. A loaded one stays put.

A **reed chest** works like a chest:

| Container | Made of | Slots | Food spoils |
| --- | --- | --- | --- |
| Chest | 8 planks | 27 | as fast as in your bag |
| Reed chest | 24 reeds | 8 | as fast as in your bag |
| Storage vessel | 24 clay, fired | 12 | half as fast |
| Granary | 6 reeds, 4 clay, 5 planks | 16, for grain and seeds only | 0.75 times as fast |

## Picking berries

Right-click a bush with fruit to get two to four berries. Each bush bears once a year, and the months shift by half a year in the south.

| Berry | Satiety | Ripe in the north | Yearly mean |
| --- | --- | --- | --- |
| Wild strawberry | 80 | May to June | 4 to 18 °C |
| Blueberry | 100 | July to August | −12 to 20 °C |
| Lingonberry | 90 | August to October | −8 to 5 °C |
| Acerola | 110 | April to October | 17 °C and more |

To bring berries home, dig up a bush with a stone knife in your main hand. You get two **cuttings** and lose the bush. Plant a cutting in soil and aim at it to read whether the climate suits it. If it does, it grows into a bush within 10 to 14 days of game time and bears fruit from its next season on. If not, it withers. Chance plays no part.

## Building a camp

These blocks need little or no wood, and you can take all of them back by hand:

| Block | Made of | Yields | Burns for |
| --- | --- | --- | --- |
| Thatch | 4 dry grass | 2 | 0.25 hours |
| Straw bale | 9 dry grass, and back again | 1 | 0.75 hours |
| Rammed earth | 4 soil, with a shovel, or on the spot with a [hammer](#working-soil-and-throwing-spears) | 2 | – |
| Mud bricks | 2 soil, 2 dry grass | 2 | – |
| Wattle and daub | 4 sticks, 2 clay or mud | 4 | – |

`P` is a plank, `S` a stick, and `G` dry grass:

```text
Door (1)    Stick fence (2)    Plank fence (3)    Gate (1)    Hay bed (1)
P P         S S S              P S P              S P S       G G G
P P         S S S              P S P              S P S       P P P
P P
```

A **door** is two blocks high and stands on your side of the cell. Right-click it to open or close it, whatever you hold. Closed, it keeps out rain and light. It never moves into anyone who stands in its way, and items in the cell slide aside. Breaking either half gives you the whole door.

**Fences** join their neighbors, gates, and full blocks. They stop everyone who walks but not a jump. Rain falls through them, so they make no roof. You cannot place one if a new rail would end up inside somebody. While the other half of a door or a bed has yet to load, you can neither break nor use it, nor dig away or replace the ground below it. If the ground goes by itself, such as melting ice, the first half to fall gives you the whole item, and the other one vanishes once it loads. If the save file of the other half cannot be read, this half stays where it is.

A **hay bed** takes two blocks along your line of sight and needs level ground. Right-click it to return there after death. If the bed is gone, incomplete, or blocked, you return to the world spawn and read why. From 19:00 to 5:00 you also lie down: the screen turns dark and the morning comes at 6:00. Moving, getting hurt, opening your inventory, losing the bed, another click, or anything else you do gets you up, and the clock stays where it is.

A night in bed costs as much as a night awake. You get hungry, about 620 points, food spoils, fires burn down, and rain puts them out. You cannot starve in your sleep, though.

```text
Sign (2)    Scaffold (4)
P           S . S
P           S . S
S           S . S
```

A **sign** marks clay, berries, or your camp. It needs a full top face below it and shows its front to you. People, air, and rain pass it. The editor opens as soon as you put the sign down, unless you hold Shift, and again with a right-click. A text has up to 48 characters in 4 lines, and each line break counts as one. Enter starts a new line, Ctrl+Enter or **Done** keeps the text, and Esc or **Cancel** forgets your changes. You can read a sign from up to 24 blocks away. Breaking it or the block below gives you an empty sign, and the text is gone.

A **scaffold** takes you up and comes back complete. Its first part needs a full top face below it. Right-click any part with another one to add it on top of the column. If the top is out of reach, climb up first. If a block is in the way, nothing happens. Inside, Space goes up and Shift goes down at 3 blocks per second, and you stay where you are without either. You can stand on the top. Climbing never hurts, but grabbing a scaffold in a fall hurts as much as the ground. Break a part by hand and everything above it falls, one item for each, so the lowest part brings the whole column back. A scaffold keeps out neither rain nor light.

A **ladder** leans on a solid wall and falls without it. Four of them take 4 sticks and a rope in the middle. A **rope** hangs from the underside of a block or on a wall. Use another rope on it to lengthen it at its lower end, also while you hold on to it, up to 32 parts. Knock one off and everything below it falls, one rope for each, as worn as it was. Space and Shift take you up and down. Grabbing a ladder or a rope in a fall saves you from harm, unlike a scaffold.

An **oil lamp** burns for 192 game hours on the ground, a little brighter than a torch, and rain does not put it out. Water does. Craft it from a bowl, a flax fiber, and oil or fat. Fill an empty one with oil or fat in the crafting grid, or hold right-click on it for a second.

A **room** is closed on all sides and at most 14 blocks long, wide, and high. Full blocks, glass, doors, and the bottom of slabs close it, and a door counts whether it is open or shut. Fences, fence gates, signs, and scaffolds do not. A [cellar](#keeping-food) has rules of its own and can be up to 32 blocks each way. F3 describes the space around you, and F4 outlines it. Rooms keep you [warm](#staying-warm), and cellars keep food fresh.

## Handbook

Press **H** to open the handbook. It opens the page about the block you aim at or the item under the mouse, or else the goals of the first day. A guide about things that the server does not have stays hidden. H, E, or Esc closes it. A singleplayer world pauses while you read.

- 90 **guides** lead from the first day to farming, keeping food, the winter, the processing of crops, hunting, raising animals, bees, fishing, the map, panning, rocks, ruins, traders, caves, prospecting, mining, charcoal, casting, forging, copper tools, bronze, repairs, channels, windmills, coal and fire bricks, the bloomery, iron, the helve hammer, crushing, steel, quenching, gearboxes and belts, water wheels, pumps, presses, iron shafts, hoppers, the care of a workshop, beehive kilns, glass and greenhouses, cement and roads, dyes, power looms, barrels, tanning, and brewing. "What Is Wrong with My Shafts" examines the network nearby. "The Second Spring" lists what it takes to be settled in this age, and "Finding Copper" tells where the next one begins. The first one compares the two starting seasons. "The Age of Copper and Bronze" lists what this age takes. Forty-one of them list goals. They are ticked off by themselves, without a deadline or a reward.
- The guide "How Long Food Keeps" has a table with the days that each food lasts in a chest, a granary, a storage vessel, and a cellar.
- **Item pages** come from the game data. They show how to get an item, what it is for, and which guides mention it. Click an item in a recipe to open its page.
- The search field looks through titles and texts. Everything is open from the start. The handbook remembers the last search and the place in the list. If you open it at a page that the search leaves out, the search ends.

To use another key, bind `open_handbook` in `keymap.json`.

## Hints

In survival mode, a small card in the lower right corner suggests what to do next, one at a time: lay down and strike a stone, weave a basket, light a fire before dark, build a roof over it, and keep food in a vessel. Each hint disappears for good once you have done it, in every world. Turn hints off or reset them in the settings.

## Building in creative mode

Press **E** to open your inventory. The block catalog on the right lists blocks by code in an 8-column grid. Hover over it to scroll one row per wheel notch. If the list is too long to fit, a scrollbar appears on the right. Drag the thumb to scroll or click the track above or below it to move one page. Click a block to pick up a full stack, then place it in your hotbar. The catalog is also available when you open a chest. Whatever you place, eat, sow, spread on a field, burn or process stays in your hand. Thrown spears and arrows still leave it.

If the creative inventory would extend beyond the window, the game temporarily scales down the entire UI, including menus and the hotbar. The slider and saved setting keep your chosen scale, which returns automatically when the window is large enough.

The hotbar, inventory, chests, crafting grid, cursor, and creative catalog show 3D block icons by default. Tools, food, torches, spent torches, and fire pits keep their flat icons. Held items, drops, and food on a fire pit use 3D models. Flat pictures without a model and plants built from cards are 2 pixels thick there, so they stay visible from the side. Everything is as large in the hand as on the ground. Slabs stay half as tall as full blocks, and glass keeps its frame and tint.

Terracotta, plaster, cloth, and glass each come in 16 colors. Plain terracotta and clear glass bring the total to **66 full blocks**. In survival mode, fire terracotta and glass, mix plaster, craft cloth, and then [dye them](#dyes). Terracotta has a fine grain, plaster has a smooth finish, and cloth has a woven texture. Cloth cannot fuel a fire.

Colored glass tints the view through it. When you look through several glass blocks, their colors multiply. Reversing the order of the blocks gives the same tint. Clear glass shows only a thin border and highlights. Glass lets skylight through without tinting nearby blocks or darkening the floor along the wall.

Glass supports torches on top and provides a surface for vines to attach to underneath. A glass roof keeps out rain and collects snow on top, keeping new snow off the floor. If you switch to survival mode, a pickaxe speeds up mining terracotta and plaster. You can remove cloth by hand. Glass drops nothing when broken.

## Building in water

Slabs, chests, shells, loose stones, ladders, and ropes can share a block with water. The water stays when you place them and when you remove them. Corals only live in water, on top of reef rock. Any other block pushes the water out, and other blocks that need support, such as torches, cannot be placed in water. An oil lamp goes out there. When you dig out a block next to water, the gap fills up if there is water above it or on at least two sides. Water never flows any farther.

The farther your view passes through water, the less you see: shallow water is clear, deep water hides its bed, and things just below the surface stay visible. Lakes are greenish, and the water turns blue toward the open sea. Under water you can see 20 blocks far at first and up to 56 once your eyes have adapted. Rain stops at the surface.

## Terrain and vegetation

Plains, hills, plateaus, mountains, wetlands, and coasts vary with the seed. Latitude and elevation affect the temperature. Beaches and shallows lead down to a gentle shelf, mostly less than 16 blocks deep, before the sea floor drops to more than fifty. Patches of rock rise from its sand in steps and gullies. Where the yearly mean is 22 °C or more, coral reefs take their place: they follow the outer edge of the shelf, reach up to two or three blocks below the surface, and leave a sandy lagoon near the coast. Hills become shoals and islets. Freshwater lakes can freeze in winter, with the reeds at their shore locked in the ice. Snow settles on open ground and roofs. Tree crowns keep it off the ground below them and turn white in lasting frost.

Ecosystems blend as temperature, rainfall, forest cover, soil fertility, and terrain change. Dwarf shrubs and lichens grow on tundra, while spruce and pine share the taiga. Look for bunchgrass and sagebrush on the steppe, cacti and dead bushes in deserts, umbrella-shaped acacias on the savanna, and vines hanging from giant rainforest trees.

Every tree grows on its own, so no two of a kind share their trunk, limbs, or crown. Oaks stand 12 to 20 blocks tall, spruces 18 to 27, and the tallest rainforest trees reach 31.

Shallow pools dot low-lying wetlands. Cottongrass and dwarf spruce grow in cold peat bogs. Reeds, cattails, and lily pads surround temperate willow swamps. Mangroves take root in tropical wetlands and shallow coastal waters.

Lakes change from the shore to the depths. Reeds and cattails stand in shallow water, joined by papyrus in the tropics. Lily pads and white water crowfoot float on the surface. Below, tape grass forms meadows, stems of milfoil, pondweed, and hornwort rise from the bed, and stonewort carpets the deeper parts. All of them sway in the current. Each region has its own mix of plants, on beds of gravel, sand, mud, and clay.

In the sea, meadows cover the sand: slender eelgrass in temperate water, low turtle grass in the tropics. Seaweed holds on to the rocks. Giant kelp grows from up to 20 blocks of depth to just below the surface and forms forests in cold seas, above broad sugar kelp and dark red algae. You can see its golden crowns from the shore. Golden sargassum takes its place in warm water, and bladderwrack carpets the rocks near the shore. Plants under water show only within five chunks, because the water hides them beyond.

More than half of a reef is overgrown. Thickets of staghorn coral and wide table corals fill the shallows, between brain, lettuce, and leather corals and anemones. Sea fans and sea whips sway on the slopes, next to tube and barrel sponges. You can pick corals by hand. Take some reef rock along to grow them in a pool at home. Look for scallop, conch, and cockle shells on beaches and on the sand below, and for starfish in shallow seas.

Grasses and wildflowers fill wet temperate meadows, and ferns dominate the forest floor. Patches of clay lie between them in the lowlands, blue-gray under thin turf. In the taiga, look for berries at forest edges and boletes on podzol beneath the canopy. Tall grass pokes through shallow snow. Plants reappear when the snow melts or you dig it away.

Craft a log with an axe to get four matching planks. Oak, birch, pine, spruce, acacia, jungle, willow, and mangrove each have their own planks. Mix any of the eight kinds when crafting chests, plank slabs, or sticks.

To preview the terrain without opening the game, run the map example from the repository root. It colors the ground and water beneath vegetation and marks roots by log type. The optional SVG legend lists the block codes sampled in the image.

```sh
cargo run --release -p voxelith-worldgen --example map -- --seed 1 --x -2048 --z -2048 --size 4096 --out map.png --legend map.legend.svg
```

## Block variants in content packs

A block file in `blocks/*.json` can define several blocks with a top-level `variants` array. For example, [colored terracotta](assets/content/base/blocks/terracotta-colors.json) uses `terracotta-{variant}` for both the block code and its drop, and `block/terracotta_{variant}` for the texture. The `red` entry produces `terracotta-red` with texture `block/terracotta_red`.

If the blocks differ in more than their names, `variants` is an object instead. Each name lists the fields that change, such as `"2": {"shape.plant[4]": 7}` for the [flax](assets/content/base/blocks/crop-flax.json). A field is given by its full path, with positions in lists counted from 0, and the position after the last one adds a value. Everything else follows the template.

A list `rocks` repeats all of that for each rock, whose name replaces `{rock}` in the `code` and elsewhere. [Native copper](assets/content/base/blocks/ore-native-copper.json) has 8 looks in 3 rocks, which makes 24 blocks.

IDs of packs, every `code`, and the names of content files consist of lowercase letters, digits, underscores, and hyphens. A directory of content holds nothing but `.json` files, and `worldgen/` only its nine files, of which `ruins.json`, `settlements.json`, `ores.json`, and `caves.json` are optional. Misspelled names are errors, while files that begin with a dot do not count.

`variants` must not be empty, and its names must be unique and match `[a-z0-9-]+`. Use `variants` and the literal `{variant}` placeholder in `code` together. The loader validates the block definition, replaces every literal `{variant}` in the source for each name, then validates each result. Apart from these paths, field names cannot contain placeholders. A generated code that matches an existing block code is an error. Item files expand `variants` as well, but no `rocks`, like the [chunks of native copper](assets/content/base/items/chunk-native-copper.json). Recipe and language files do not. Give each block and item its own translation.

For non-fluid blocks, `"render": "translucent"` applies a single-sided multiplicative color filter, as in [colored glass](assets/content/base/blocks/glass-colors.json). Blocks with `"fluid": true` use the fluid layer, which keeps double-sided alpha blending for water.

Omit `item_texture` to let the client generate a 3D icon from the block model at startup. Set `item_texture` for a flat icon as in the [torch definition](assets/content/base/blocks/torch.json). Held and dropped blocks always use their block shape.

Standalone items use `texture` for their icon. In `items/*.json`, add `model` and `textures` together using the same syntax as a block's `shape` and `textures`. An item's `model.boxes` must contain at least one box. Hands, drops, and fire pits share this model. When it is absent, they extrude the icon to a thickness of 2 pixels (1/16 block). Items and blocks default to a `palm` grip. Set `grip` to `handle` for a tool like the [stone axe](assets/content/base/items/stone-axe.json). Its shaft passes through the hand at 3/16 of the model cell height, with the working end pointing along +Y. With `places`, a right-click lays down another block while the item keeps its own look, as for the [stone](assets/content/base/items/stone.json).

An item has the same size in a hand, on the ground, and on a rack. Items with a handle measure 0.9 of their model, the longest edge of a block is 0.3 blocks, and that of everything else 0.45. Items and blocks can change that with `display_size`: one number for the longest edge or three for all edges, in blocks from 0.05 to 2. `display_scale` fine-tunes the places `held`, `dropped`, and `resting` with factors from 0.25 to 4, which default to 1. A bow cannot have either field and always measures 0.9 of its model. Bows and rods are longer than a block, so `cards` draw whatever reaches beyond it. Food that is too wide for the oven shrinks a little.

## Groups in block files

Most fields stand at the top level of a block file. Those that only few blocks need form four groups. Each group is a nested object, and a block leaves out the ones that it does not need:

| Group | Fields |
| --- | --- |
| `plant` | `cut_into`, `regrows`, `berry`, `picked_into`, `tips` |
| `container` | `slots`, `spoilage`, `sections`, `carried` |
| `state` | `facing`, `upright`, `partner`, `toggles`, `connects`, `arms`, `ends`, `fills`, `furniture`, `bedding` |
| `craft` | `work`, `fires_into`, `fires_at`, `worked`, `soil`, `fertility`, `anvil`, `barrel`, `duct`, `bellows`, `conveys` |

A raw piece has `craft.fires_into`, and both kinds of kilns fire it. With `craft.fires_at`, the degrees that it takes at least, only a beehive kiln does. `pace` at the top level of a solid block tells how many times as fast everybody walks on it, like [pavement](assets/content/base/blocks/pavement.json).

A block that changes by itself but is no plant has `becomes` at the top level, with the same fields as `plant.regrows`, like the [fermenting compost bin](assets/content/base/blocks/compost-bin-full.json).

The [door](assets/content/base/blocks/door.json), for example, has `"state": {"facing": true, "toggles": "door-open"}`. The loader rejects these fields at the top level. Below, `state.facing` means `facing` inside `state`. Error messages name fields the same way.

## Knapping patterns in content packs

Each file in `knapping/*.json` defines a shape to strike out of a blank, like the [axe head](assets/content/base/knapping/stone-axe-head.json). `pattern` has 10 rows of 10 characters: `#` stays, `.` goes, and the first row faces north. The `#` cells must form one piece that shares edges, not just corners. `output` is the finished item, and a blank can have only one pattern for each item. `blank` names a block with `"craft": {"work": "knapping"}` and `"no_item": true`, such as the [stone blank](assets/content/base/blocks/stone-blank.json). Its shape is fixed and opaque, so it cannot have a `shape` or `render`. Every item with the tag `hammerstone` can strike.

## Clay patterns in content packs

Each file in `clayforming/*.json` defines a shape to mold from clay, like the [raw flowerpot](assets/content/base/clayforming/flowerpot.json). `layers` lists 1 to 16 layers from the bottom up. The `rows` of a layer form a square picture in the middle of the block, with an even width of 2 to 16: `#` is clay, `.` is not, and the first row faces north. `repeat` stacks a layer several times. From the second layer on, every part that holds together by its edges must rest on the layer below with at least one cell. `output` is the finished item, and 25 cells take one piece of clay. `blank` names a block with `"craft": {"work": "clay"}` and `"no_item": true`, such as the [clay lump](assets/content/base/blocks/clay-lump.json). Its `boxes` must leave a part of the cell free and show the lump until a player chooses a shape. Every item with the tag `clay` can be used for molding.

A finished block takes its form from the pattern with `"shape": {"pattern": "flowerpot"}`, as in the [block of the raw flowerpot](assets/content/base/blocks/flowerpot-raw.json). Players collide with its bounding box and aim at it. After a change to a pattern, half-finished pieces in old saves follow the new one.

## Kilns in content packs

[`kilns/pit.json`](assets/content/base/kilns/pit.json) tells how to cover a kiln and how long it burns. All packs together can have only one such file. `stages` lists the steps in order: `item` is the material, `count` the number that one click takes, at most a full stack, and `block` shows the result. The last step may name a `tag` in place of `item` and then takes every item with that tag. The earlier steps cannot take tools or food, because a kiln that is taken apart returns them as new ones. `lit` is the block that burns and `hours` the game time it takes. These blocks must all be different and have `"no_item": true`, and no item may name one of them in `places`. A raw piece names its finished block with `craft.fires_into`, as in the [raw storage vessel](assets/content/base/blocks/storage-vessel-raw.json).

## Fires in content packs

[`hearths/fire.json`](assets/content/base/hearths/fire.json) names the blocks and items of every fire and tells how long each one takes. All packs together can have only one such file, and no world opens without it. All times are hours of game time, and no block may appear twice.

| Field | Meaning |
| --- | --- |
| `pit`, `oven` | `cold` and `lit` are the two blocks, `batch` the most food that fits, and `cook_hours` the time until it is done. A `lit` block has no `state`, and no item may place it. Fuel counts in hours of a fire pit, so only an oven can have a `fuel_rate`, the fuel that an hour takes (1 by default), and `preheat_hours`, the time until it is hot. `degrees`, from 100 to 3000, only tells players which metals melt over it |
| `fuel_hours` | The most fuel that a pit or an oven holds |
| `ash` | Every `hours` leave one `item`, up to `most` of them, at most 255 |
| `torch` | `lit` and `spent` name the blocks and the items alike, `hours` how long a torch burns, and `stick` the item that becomes a torch over a fire |
| `lamp` | An oil lamp, like a torch but without `stick`. Rain does not put out a `rainproof` one |
| `forge` | `cold` and `lit` as above. `batch` is the most ingots that fit, and `fuel_hours` the most fuel. How hot it gets is up to the coal |
| `bloomery` | `cold` and `lit` as above, the `chimney` that has to stand on it, the most blooms in a `batch`, the `hours` that it burns, the degrees that the fuel `needs`, and the `degrees` of the blooms |
| `retort` | The furnace for steel: `cold` and `lit` of its grate, the `casket` on it, the lower half of a `door` that opens, the grades of its `walls`, each with the chance that it `breaks` and what it is when `cracked`, what closes the casket (`seal`), and the tag of everything that is `carbon`. Up to four `charges` have an `input` and an `output` for each batch, the `carbon` for it, the `hours`, how much it is `wear` for the walls, and whether it still `glows`. The rest is the largest `batch`, the most coal in `fuel_hours`, how many times as long as in a forge coal lasts (`draft`), and `needs` and `degrees` as above |
| `dome` | The beehive kiln: `cold` and `lit` of its hearth, `door`, `walls`, `fuel_hours`, and `draft` as above, which may be the same door and bricks, and the `hours` of one firing |
| `charcoal` | `piles` lists the piles of firewood from low to high, `lit` is the burning one, `firewood` the fuel, and `item` the charcoal that comes of it |
| `pot` | `filled` is the pot of water that goes onto a pit, and `empty` the one without, which `liquids/` has to fill. A pot takes `hours`, and `portion_hours` more for each portion after the first |
| `pot.brine` | `pot` is the one with sea water, which leaves `count` pieces of `salt` after `hours` |

`oven`, `lamp`, `forge`, `charcoal`, `bloomery`, `retort`, `dome`, `pot`, `pot.brine`, and `ash.item` can be left out, and then there is no such thing. An item with `coal` burns in forges and bloomeries: for so many `hours` in a forge, where it `burns` around a crucible and `rests` below ingots with so many degrees, or `blown` with bellows, like [charcoal](assets/content/base/items/charcoal.json).

## Metals, molds, and forging in content packs

| Directory | What a file describes |
| --- | --- |
| `metals/` | A metal, like [copper](assets/content/base/metals/copper.json). `ingot`, `bits`, and `billet` are its forms, `melts` its melting point, and `anvil` the tier that an anvil and a hammer need, which some anvil must have. `smelts` lists what a crucible takes and the units in each piece. An ingot has 100. A metal that no crucible melts has a `bloom` with its `item` and the `ores` that a bloomery takes, each of which counts like a bit, as for [iron](assets/content/base/metals/iron.json). Without `ores`, it only comes out of a furnace for steel, as for [steel](assets/content/base/metals/steel.json). Heads with the tag `hardens` can be quenched. A metal that nobody can forge has no `billet` and no `anvil`, like [tin](assets/content/base/metals/tin.json). `alloy` lists two to four pure metals with the least and the most percent of each, like [tin bronze](assets/content/base/metals/tin-bronze.json). Only one metal can have `spoils`: every other blend becomes it, and it only counts as the named metal when it melts again, like [poor bronze](assets/content/base/metals/poor-bronze.json). A pack with several metals needs one with `spoils`, and the bits of all of them have to be of one size |
| `casting/` | A mold, like the one of a [pickaxe](assets/content/base/casting/pickaxe.json). `mould` is the block. Its hollow is every gap in its [clay pattern](#clay-patterns-in-content-packs) that clay surrounds, layer by layer. A gap that reaches the edge does not count. `outputs` names the piece for each metal, `units` the metal it takes, from 1 to 10000, and `uses` how often the mold can be filled |
| `smithing/` | A shape to forge, like an [axe head](assets/content/base/smithing/axe-head.json). `outputs` names the piece of each metal. `layers` has up to 3 layers from the bottom up, each with 8 rows of 16 characters, where `#` is metal. They rest on the layer below and form one piece. `ingots` is how many it takes, from 1 to 6 and 1 by default, with 42 voxels each, like the [top of an anvil](assets/content/base/smithing/anvil-top.json). `count` is how many come of it, 1 by default. With `helve` a helve hammer makes it as well, if it takes exactly the metal of one ingot, like a [plate](assets/content/base/smithing/plate.json) |
| `traders/` | A trader, like the one for [ore](assets/content/base/traders/ore.json). `posts` names the blocks in whose place this trader stands. Such a block has `state.furniture` set to `trader`, a facing, and an upper half. If several traders share a block, they take turns week by week. `skin` is the whole sheet of the figure, `holds` what is in the hand, `coin` the item that serves as money, which has to come in stacks of 50 or more without spoiling or wearing down, and `purse` the least and the most coins at the beginning of a week. `knows` is the way that this trader tells: `village`, the default, for the nearest village, or `cellar` for an old house with a cellar nearby, another one at each visit. `sells` and `buys` each have `all` wares and the number `shown` in a week, 9 at most. `all` needs at least as many, 64 at most, and names each item once. A ware has an `item`, a `count` for one lot, a `price` for that, the least and the most `lots` in a week, and a `weight` for the draw. Tools for sale that can only be forged have the `quality` `forged`. `buys` cannot have one, because traders take any quality. Prices vary by up to 20% each week, before they are rounded to whole coins |

A crucible is an item with `crucible`, like [this one](assets/content/base/items/crucible.json). Items with the tag `tongs` grip hot things from the off-hand. A block with `craft.anvil` is an anvil of that tier. Its shape needs a flat top of 16 by 8 pixels, no higher than 13. `craft.bellows` makes bellows of a block with a facing, which blow for `puff` minutes with every push and for `lungs` minutes at most, like [these](assets/content/base/blocks/small-bellows.json).

## Doors, fences, and beds in content packs

Every look of a door or a fence is a block of its own. The loader makes them from one file, like the [door](assets/content/base/blocks/door.json) or the [plank fence](assets/content/base/blocks/fence-planks.json).

| Field | Meaning |
| --- | --- |
| `state.facing` | With `true`, the block faces the way its player looks. The file shows it facing north |
| `state.partner` | The other half as `block`, placed `at` the top (`up`) or ahead (`front`). Both come and go together |
| `state.toggles` | The block that a right-click turns it into. That one names the way back |
| `state.connects`, `state.arms` | Blocks of one group join each other and full sides. `arms` is the part that reaches north. Without it, a block only lets others join. `ends` is the opposite: the part that closes the north side where nothing joins |
| `state.fills` | What a channel becomes with water in it, like the [water channel](assets/content/base/blocks/water-channel.json) |
| `"porous": true` | Air and rain get through, so it is no roof and closes no room. If only one look of a block that opens is porous, rooms always go by the other one, so the open look of a door needs this |
| `state.furniture` | With `"bed"`, players sleep here and return after death. The `partner` must be at the `front` and needs no `furniture` |
| `state.bedding` | Optional, on the foot of a bed. How many degrees warmer it is to lie in it, as in the [blanket bed](assets/content/base/blocks/wool-bed.json) |
| `insulation` | How well it keeps the warmth in, 0 to 1. F3 shows the mean of the room, but it has no effect yet |

Only the look that faces north or joins nothing can have an item.

## Tools, signs, scaffolds, and weapons in content packs

All fields but the last three belong to blocks, like [lean soil](assets/content/base/blocks/soil-low.json), the [sign](assets/content/base/blocks/sign.json), and the [scaffold](assets/content/base/blocks/scaffold.json). `weapon` belongs to items, like the [spear](assets/content/base/items/stone-spear.json).

| Field | Meaning |
| --- | --- |
| `craft.worked` | What a right-click with each kind of tool makes of the block, such as `{"hoe": "farmland-low", "hammer": "rammed-earth"}`. It costs the tool one use |
| `state.furniture` | With `"sign"`, players can write on it. It also needs `"facing": true`. No block is both a bed and a sign |
| `"climbable": true` | Players inside do not fall, climb up and down, and stand on the top. It also needs `"solid": false` |
| `"support": "stack"` | It rests on a full top face or on its own kind. A right-click with the same block adds to the top of the column. Without support, everything above falls |
| `"support": "wall"` | It leans on a full side behind it, also that of a closed door, and needs `"facing": true`. See the [ladder](assets/content/base/blocks/ladder.json) |
| `"support": "hang"` | It hangs from a full bottom face, from its own kind, or on a wall. A right-click with another one adds to the lower end of the column, up to 32. See the [rope](assets/content/base/blocks/rope-hanging.json) |
| `"support": {"above": [...]}` | It hangs from a full bottom face or from one of these blocks. See the [stalactite](assets/content/base/blocks/stalactite.json) |
| `"ore_trace": true` | Whoever picks it up for the first time gets the hint to set an ore waypoint |
| `weapon` | The damage, such as `{"stab": 3.0, "throw": 5.0, "level": 1}`. Both numbers must be positive. Above the level of an armor, more gets through it. All three are required. The item also needs `tool`, because weapons wear down |
| `sword` | A weapon that nobody throws, such as `{"stab": 4.0, "reach": 3.0, "seconds": 0.5, "level": 3}`. `seconds` is the shortest time between two stabs |
| `tool.sweep` | How many blocks a hoe tills in a row, or the edge of the square that a sickle cuts: 1, 3, or 5 |

`craft.worked` uses the names of `tool.kind`. The block and its result must be two different solid, full blocks without a facing, a partner, `toggles`, `support`, a container, or the `soil` of a flowerpot, and neither can be a blank. The work is refused if whatever stands on top could not stay there, unless a new block could replace it anyway, like grass.

Text always appears in the same place: on the south side of the look that faces north, from X 1 to 15 and Y 6.5 to 14.5 in sixteenths of a block, right in front of Z = 9. The loader does not check this, so put the board of your own sign there.

`tool.kind` also accepts `hoe`, `hammer`, `spear`, `sword`, `saw`, `chisel`, `sickle`, `shears`, and `prospector`. A recipe can ask for a `tier` next to the `tool`. A block cannot name these as its `tool`, but a prospector breaks what asks for a `pickaxe`, and a sickle what asks for a `knife`. `crushes` on an item says what one piece gives, such as `{"item": "copper-nugget", "count": 3}`. `contains` tells how many bits of metal a new one takes, such as `{"item": "copper-bits", "count": 20}`. A repair on an anvil takes a quarter of them, and a chisel gets 70% back.

## Berries in content packs

The green bush describes its berry under `plant.berry`, like the [wild strawberry](assets/content/base/blocks/berry-bush-strawberry.json): the `ripe` block, the `fruit` and its `count`, the `months` of a northern harvest, and the `habitat` with the range of the yearly mean and the least rain. World generation, seasons, and cuttings all read it. The ripe bush points back with `plant.picked_into`. A cutting names under `plant.regrows` what it grows `into`, after how many `days`, and what it `withers_into` in the wrong climate, like the [acerola cutting](assets/content/base/blocks/acerola-cutting.json).

`outcrops` in [`worldgen/blocklayers.json`](assets/content/base/worldgen/blocklayers.json) lists minerals that stick out of dry ground here and there, like [rock salt](assets/content/base/blocks/rock-salt.json) and borax. With `crust` they only cover the ground. `min_temp` and `max_rain` limit the climate. Each square with a side of `spacing` holds at most one outcrop, with the probability `chance`. `size` gives the fewest and the most blocks, up to 8, or up to 4 with `crust`.

`camp` in [`worldgen/blocklayers.json`](assets/content/base/worldgen/blocklayers.json) names the blocks that count as clay and as reeds. Near every spawn there is a place with at least four of these within 32 blocks: fresh water, clay, reeds, food, and trees.

## Rocks, ores, and caves in content packs

[`worldgen/rockstrata.json`](assets/content/base/worldgen/rockstrata.json) lays beds of rock from the top down and from the bottom up, and `base_rock` fills the rest. A bed is as thick as its noise from 0 to 1 times `amplitude`, plus `offset`, and `groups` limits the sum for each kind. With an `offset` far below zero a bed only occurs in a few places. That is how basalt and andesite get to the surface.

[`worldgen/ores.json`](assets/content/base/worldgen/ores.json) lists the ores:

| Field | Meaning |
| --- | --- |
| `code`, `block` | The name, and the beginning of the codes of its blocks. The fields depend on nothing but the name, so a new ore moves no other one |
| `hosts` | The rocks that can hold it, with the best grade in each: `poor`, `medium`, `rich`, or `bountiful` |
| `grades`, `deepening` | The shares of the four grades, and how much they improve with the depth, from 0 to 1 |
| `patch`, `cover` | The size of its fields in blocks, and their share of the world |
| `stones` | What lies on the ground above it |
| `floor` | Optional. What the rock right below a lode becomes, like the fire clay below coal |
| `lodes` | How it forms lodes. `place` is `outcrop` in the topmost rock, `shallow` below the ground, `sea_level` below the sea level, or `any` depth. `shape` is a `disc` with a radius or a `vein` with a length. `height` is the thickness and `fill` the share of ore. Each square of `spacing` blocks, 12288 at most, holds at most one, with the probability `chance` in the middle of a field. An ore can have 16 of these |
| `silent` | Optional. With `true` the density of a prospecting pick does not show it. An ore with a lode at `any` depth needs `true` |
| `massive` | Optional. With `true` there is no block with crystals. Only for ores without grades, whose `hosts` are a list |
| `child` | It grows in the lodes of the ore `of`, at a certain `depth` |

Ores at the front of the list come first, also when caves look for a lode to lay open. `crystals` is the share of blocks with crystals. Apart from `outcrop`, all lodes are drawn against `Generator::ore_density`, the only formula for the fields.

[`worldgen/caves.json`](assets/content/base/worldgen/caves.json) shapes the caves. Each square of `spacing` columns holds at most one system with the probability `chance`. `shafts`, `water`, and `dens` are the shares of systems that begin with a shaft, have ground water, and are home to wolves or bears. `halls` and `depth` limit their size, `dripstone` tells how much of it each rock has, and `crust` is the saltpeter.

These commands count the ores and the caves of some worlds, and `--out` draws the caves from above and from the side:

```sh
cargo run --release -p voxelith-worldgen --example ores -- --seeds 100
cargo run --release -p voxelith-worldgen --example caves -- --seed 8 --radius 700 --out caves
```

## Crops and farmland in content packs

`"craft": {"fertility": "low"}` turns a solid block into farmland, like [lean farmland](assets/content/base/blocks/farmland-low.json). The fertility is `poor`, `low`, `medium`, or `high`.

Each file in `crops/*.json` describes one crop, like the [carrot](assets/content/base/crops/carrot.json):

| Field | Meaning |
| --- | --- |
| `days` | Game days from the seed to the harvest if soil, water, and weather are right, at least 0.24 |
| `temperature` | The lowest and the highest temperature at which it grows. It slows down within 5 °C of either end and takes damage more than 10 °C beyond |
| `stages` | Six blocks from the seedling to the ripe plant. Farmland must be their only `support`, and each has its own `drops` |
| `dead` | Optional. What is left of a crop that died, `base:crop-dead` by default. Several crops can share it, but it cannot be a stage of any crop |
| `seed` | The item that sows it. It must have the first stage in `places`. Fertility never changes the number of seeds |
| `needs` | Optional. What one harvest takes out of common soil, such as `{"nitrogen": 25}`, up to 100 each of `nitrogen`, `phosphorus`, and `potassium`. A negative number gives something back |
| `wild` | Optional. `ripe` and `young` are the wild forms, and `days` tells how long each of them lasts, `[9, 6]` by default |

All of these blocks are plants without an item. No block belongs to two crops. The flower patches in [`worldgen/vegetation.json`](assets/content/base/worldgen/vegetation.json) decide where wild crops grow, with `max_rain` as an optional upper limit of the rainfall.

An item with `fertilizer` can be spread on farmland, like [compost](assets/content/base/items/compost.json) and [wood ash](assets/content/base/items/ash.json). `feed` lists the nitrogen, phosphorus, and potassium that it slowly gives, and `ash` raises the limit of potassium.

## Animals, traps, and bows in content packs

Each file in `animals/` defines one species, like the [deer](assets/content/base/animals/deer.json).

| Field | Meaning |
| --- | --- |
| `health`, `size`, `speed` | Its health, the width and height of a grown one, and how many blocks it walks and runs per second |
| `sight` | From how far it notices somebody who walks up in front of it |
| `herd`, `spacing`, `chance` | The size of a herd. Each square with a side of `spacing` columns has at most one, with the probability `chance` |
| `habitat`, `forest` | The range of the yearly mean, the least rain, and the range of the forest cover |
| `mature_days` | How many days it takes to grow up |
| `yields` | What a knife gets out of a grown one at full weight. `only` limits a line to `male` or `female` |
| `night_vision` | Optional. `true` if it sees as far at night as by day |
| `predator` | Optional. Makes it bite players, by the fields below |
| `fights_back` | Optional, with a `predator`. `true` if it goes for whoever hits it instead of running away |
| `shuns_fire` | Optional. It stays this many blocks away from any flame |
| `carnivore` | Optional. `true` if it has nothing to do with grass |
| `eats_bait` | Optional. `true` if it goes after the bait of traps |
| `light` | Optional. `true` if it walks over pitfall covers without breaking them |
| `carried_seconds` | Optional. It can be lifted out of a trap, and struggles free after so many seconds |
| `eats_crops` | Optional. `true` if it eats what grows on farmland |
| `husbandry` | Optional. Lets it live in a pen, by the fields below |
| `model` | A file under `models/`, like the [model of the deer](assets/content/base/models/animal/deer.json) |
| `sounds` | The `.ogg` files under `sounds/` for `idle`, `alarm`, `hurt`, `death`, `growl`, and `howl`. One of them is picked at random. Only mono files have a direction |

`predator` tells how it attacks players, like the [wolf](assets/content/base/animals/wolf.json) and the [bear](assets/content/base/animals/bear.json).

| Field | Meaning |
| --- | --- |
| `damage`, `level`, `seconds` | The damage of a bite, how well it gets through armor (2 for wolves, 4 for bears), and the time between two |
| `patience` | It gives up after so many seconds without a bite |
| `rests` | For how many hours it then leaves everybody alone |
| `habit` | One of the two below, with distances in blocks and times in seconds |
| `habit.prowl` | Hunts in a pack at night. It `searches` this far for players without `company` this near, `stalks` them for some time on a `ring` around them, and gives up when even the nearest of the pack is farther away than `follows` |
| `habit.territory` | Lives alone and defends its place by day and night. It `warns` within so many blocks, `waits` for so long, `charges` whoever is nearer, and `follows` them so far. With `sleeps` it lies down in winter |

The language files of the pack can tell more to whoever it kills, under `death.` with the pack and the species, such as `death.base.wolf`. Without that, only its name is shown.

`husbandry` holds the rules for life in a pen, like those of [cattle](assets/content/base/animals/cow.json) and [chickens](assets/content/base/animals/chicken.json).

| Field | Meaning |
| --- | --- |
| `feeds` | What it eats out of a trough: `hay`, `mash` (grain and roots), or both |
| `appetite` | The portions that a grown one eats in a day. Dry grass counts 1 and grain 4 |
| `grazes` | Optional. `true` if it only needs half on grass, except from December to February |
| `breeds_after` | The portions that a female eats before she can have young |
| `gestation_days`, `litter`, `nursing_days` | How long it takes, how many there are, and how long she then looks after them |
| `milk` | Optional. The empty `vessel`, the `filled` one, and the average `count` of a milking |
| `laying` | Optional. The `item` and the average `hours` between two. Such a species hatches its young on a nest |
| `wool` | Optional. The `item`, the `count` from the poorest in the wild and from the best, and the average `days` until it is back, as for [sheep](assets/content/base/animals/sheep.json) |
| `kick` | Optional. The damage when a wild one kicks whoever milks or shears it |
| `led` | Optional. `true` if it can be led on a rope |
| `cub_seconds` | How many seconds a young one stays in somebody's arms |

Files in `stables/` link blocks from empty to full, like the [trough with hay](assets/content/base/stables/hay.json). `holds` is `hay`, `mash`, `water`, `eggs`, or `dung`, and `levels` lists the blocks in order, of which dung has only one. `portions` tells how many portions one level is worth, and `hay`, `mash`, and `water` need it. The same empty trough can begin several of them. How players fill or empty them is a matter of [processing](#processing-in-content-packs).

Files in `traps/` link blocks to a trap, like the [basket trap](assets/content/base/traps/basket.json): `empty`, `baited`, and `shut` are its three forms, `hours` tells how long it holds, and `breaks` whether nothing is left of it afterwards. A file with only `cover` names the [cover of a pit](assets/content/base/traps/pit.json). A block belongs to only one trap. Items with the tag `bait` work as bait.

A file in `bees/`, like the one of the [skep](assets/content/base/bees/skep.json), names the forms of a hive (`empty`, `settled`, and `full`), the `wild` nest, the `flower_tag`, and the `decoy` that takes the stings. Every block with that tag counts as a flower. A crop has it on the stage that blooms. `reach` is how far bees fly for flowers and other colonies, on the level and up, and `decoy_reach` how far a decoy works. `swarm_days` and `honey_days` are the days until a swarm moves in and until the hive is full with just enough flowers, and `sting` is the damage of one attack. All packs together have at most one. `nests` in `worldgen/trees.json` tells how many trees have a wild nest, and in what climate.

An item with `angling` is a [fishing rod](assets/content/base/items/fishing-rod.json), and its tool kind is `rod`. `seconds` is the average time in water full of fish with a bait of speed 1. `fish` names the items for the small, medium, and large catch, which have to be the same for every rod, and `bare` holds the speed of an empty hook and its shares of the three sizes. `junk` holds the chance of something else and the shares of each item. `float` is the model of the float. Items with `bait` go on the hook, with the same fields as `bare`, like [grain](assets/content/base/items/grain.json).

An item with `bow` shoots, like the [simple bow](assets/content/base/items/simple-bow.json). `arrows` is the tag of what it shoots. `damage`, `speed`, and `spread` each give the value of the shortest and of the full draw, `level` how well an arrow gets through armor (2 for the simple bow), `seconds` the time for a full one, and `drawn` the models in the hand from slack to full.

## Processing in content packs

Each file in `processing/*.json` describes one thing to do at a block, like [milling](assets/content/base/processing/flour-grain.json) or [taking compost](assets/content/base/processing/compost-take.json).

| Field | Meaning |
| --- | --- |
| `station` | The block to work at |
| `chain` | Instead of `station` and `becomes`: a list of blocks, each of which turns into the next one, like a [trough](assets/content/base/processing/trough-hay.json) |
| `input`, `seconds` | What one batch takes from the hand, and how long to hold the button, 0.1 to 60 seconds. Without both, an empty hand takes something out with one click |
| `outputs` | What the player gets, if anything. A liquid runs into the open barrel right below the station. There can only be one, and no more than a barrel holds |
| `becomes` | Optional. What the block turns into. An empty hand needs it |
| `tool` | Optional. What the other hand has to hold, as in a recipe, such as `{"tool": "hammer", "tier": 2}`. Each batch wears it once. As in recipes, some tool must fit, and nothing that stacks can be one, such as a rope |
| `crushes` | Optional. With `true` the output is what the input itself `crushes` into, like [ore](assets/content/base/processing/crush-ore.json). A recipe can say so too and then has no `output`. With `salvages`, a recipe stands for one of each item with `contains`, next to a single tool, and there has to be such an item, like [this](assets/content/base/recipes/salvage.json). With `coats`, the first of the `ingredients` is a group of heads and the second one the clay, like [this](assets/content/base/recipes/clay-coat.json). Recipes can have `variants` as well, with the placeholder in the output |
| `exposed` | Optional. With `true` nobody gets there through a wall, like a trough or a nest |

Two of them cannot take the same item at the same block. Steps that take days belong into `becomes` of the block in between, like the [fermenting compost bin](assets/content/base/blocks/compost-bin-full.json).

A recipe can have a `byproduct` that comes along with its output, like [threshing](assets/content/base/recipes/threshing.json). Food made of food is never fresher than the worst of its ingredients.

## Liquids and barrels in content packs

`craft.barrel` makes a solid block a barrel of so many liters, 50 at most. Such a block has no other use, and joins no neighbours. `craft.duct` lets liquid through: a `gutter` leads sideways, a `pipe` down, and a `tap` or an `open-tap` belongs to the barrel that it faces. `craft.conveys` is `hopper` for a block with a `container` without sections, or `chute` for one with a facing and without a container.

A liquid is an item with the tag `liquid`, one piece for each liter, with a `max_stack` of 50 or more. Its icon is the surface in a barrel. With `food` it goes bad and becomes another liquid. Files in `liquids/` tell how to carry it, like [water](assets/content/base/liquids/water.json): `liquid` is that item, `source` an optional block that fills vessels and yields no other liquid, `waters` tells that a field takes it, and `vessels` lists the item of each one `empty` and `full` and its `liters`, which are the same for every liquid.

Files in `steeping/` describe one use of a barrel each, like [leather](assets/content/base/steeping/leather.json): the liters of `liquid` and the pieces of `goods` in one batch, the `hours` below the lid, and the `output`. Without `hours` both mix at once, and `goods` is optional with a time. If the output is a liquid, it takes the place of all of the old one, so its liters have to be the same. No two files can want the same goods in the same liquid.

## Shafts and machines in content packs

Each file in `power/*.json` describes one part that turns, like the [axle](assets/content/base/power/axle.json), the [windmill](assets/content/base/power/windmill-rotor-4.json), or the [millstone](assets/content/base/power/millstone.json).

| Field | Meaning |
| --- | --- |
| `blocks` | The blocks that are this part. A block with a facing counts in all four directions |
| `part` | `axle`, `bearing`, `bevel`, `large-gear`, `pinion`, `clutch`, `clutch-open`, `brake`, `brake-set`, `storm-brake`, `storm-brake-set`, `gearbox`, `freewheel`, `freewheel-loose`, `flywheel`, `pulley`, `windmill`, `water-wheel`, or `machine`. How they join is up to the game |
| `shaft` | Optional. Where the shaft leaves: `front` (or above without a facing), `up`, or `side` for both sides |
| `loss` | Optional. The share of the power that gets lost here, below 0.5. Gears only lose it between their teeth |
| `limit` | Optional. The most torque in N·m |
| `next` | The block that it turns into: the next gear of a box, the other place of the cams of a hammer, the top of a pump with water, or the other look of a clutch or a brake that moves by itself. They have to lead back to the first one |
| `ratio` / `mass` | For a `gearbox`: how many times as fast its front turns / for a `flywheel`: how many times the weight of the rest it adds |
| `scrap` | Optional. What is left when it breaks, instead of the block |
| `slide` | Optional. A `model` that a crank moves up and down, and how far from the middle in pixels (`reach`). With `pair`, another one stands across from it the other way around, and goes down while this one goes up |
| `model` | Optional. What turns inside, only the northern half for a gearbox, drawn with a shaft from north to south, with up to 400 cards between −64 and 80 |
| `water_wheel` | For a `water-wheel`: its power with water from above and from below (`over_kw`, `under_kw`) at `rated_rpm`. `stream` is the model of the water that falls from the channel |
| `wears` | Optional. The block that it becomes (`into`) after so many `days` without any care: another look of the same part that faces as many ways. A file in `processing/` tells how hands bring it back |
| `snows` | Optional. The block with snow on it, which a thaw turns back |
| `windmill` | For a `windmill`: its `sails`, the `sail_kw` of each at `rated_wind` in m/s and `rated_rpm` |
| `machine` | For a `machine`: its `labor`, `grind`, `saw`, `crush`, `press`, `weave`, `hammer`, `blow` (into the forge ahead), or `lift` (a part of a pump, with `pours` where the water comes out), of which the last two take nothing more than their numbers, and which decides the sound and the goal of the handbook, `kw`, `rated_rpm`, `least_rpm`, the `station` where hands do the same (or the machine itself), of which it does everything that needs no other hand and leaves the block as it is (with a `tool` it also does what takes that one), and how many times as fast as a hand it is (`pace`). Its block needs a `container` with two sections, material above and products below. A hammer has a `tier` and `cams` instead of a `station` and a `pace`: the anvil tier of the hardest metal that it beats, and its blows in one turn, with an optional `phase`, the share of a stroke by which its cams are ahead. It works on the anvil ahead of its block and needs an `arm` |
| `arm` | Only for a hammer. Its arm and head at the moment of the blow, looking north, within the limits of `model` |

A block with `state.upright` can also stand on end, as the block that this names, which has neither an item nor a facing. Such a block follows the side that you click on, like the [axle](assets/content/base/blocks/axle.json).

Files in `straps/` tell which items go around pulleys, like the [belt](assets/content/base/straps/leather-belt.json): the `item`, its `loss`, the most torque in N·m (`limit`), whether it `slips` above that instead of breaking, optionally how it `wears` (after `days`, `into` another strap), and two models, a `strand` of one block and the `ring` around a pulley. The smoke of a belt that slips is in the `particles` of the upright pulley.

## Pans, vessels, and ruins in content packs

An item with `pan` is an empty pan: `seconds` and `satiety` are the time and cost of a round, and `loads` names the full pan that each material makes, like the [wooden pan](assets/content/base/items/wooden-pan.json). An item with `panful` is a full one: `stretches` counts its rounds, `leaves` is the empty pan, and `finds` holds the chance of everything in it, like the [pan of gravel](assets/content/base/items/wooden-pan-gravel.json).

A block with `loot` drops a few of its `entries` by weight when it breaks, none of them twice, like the [cracked vessels](assets/content/base/blocks/cracked-vessel.json). `draws` is the smallest and the largest number, up to 4 of at most 16 entries. Every line of `drops`, in contrast, is rolled on its own.

[`worldgen/ruins.json`](assets/content/base/worldgen/ruins.json) decides where ruins stand and what they look like. There is at most one in each square of `spacing` blocks, and `chance` tells how often there is one at all. The limits are 12288 for `spacing`, 256 plans, and 64 layers in each. Each of the `plans` has a `weight` and a picture in letters for each layer, with a legend for local rock, worn bricks, a mix of both, vessels, water, or a certain block. That block has to stand on rock and cannot be a liquid or one half of a pair such as a door. Buried layers take rock, bricks, water, full solid blocks, and `hollow` cells for a cellar, where vessels and furniture may stand on a wall below them. A new ruin only takes a new plan. A mistake stops the game at startup and names the layer and the cell.

[`worldgen/settlements.json`](assets/content/base/worldgen/settlements.json) draws the places where people still live. The `houses` are pictures in letters as well, but each house is level: `.` leaves the land as it is, a space clears the cell, and every other letter stands for a `block` with the `facing` that it has in a house that is not turned. `buried` counts the layers in the ground, of which the uppermost is the floor, and `foundation` fills the gap to lower ground. Draw both halves of doors and beds. The `kinds` have at most one place in each square of `spacing` blocks with this `chance`, look at up to `tries` spots, and with `known` traders tell the way there. Their `lots` name the house, its place `at`, and its `turn` in quarters, and an `optional` one is left out on uneven ground. Later kinds stay at least 96 blocks away from earlier ones. The limits are 12288 for `spacing`, 64 houses, 256 kinds, and 64 lots in each.

## Containers and flowerpots in content packs

`"container": {"slots": 12, "spoilage": 0.5}` turns a block into a container, like the [storage vessel](assets/content/base/blocks/storage-vessel.json). `slots` is a multiple of 3 up to 27, shown in three rows, or a multiple of 2 up to 18, shown in two. The block gives the screen its title. `spoilage` multiplies the speed at which food inside spoils. It is 1 by default. The product with the temperature, the cellar, and so on never drops below 0.05, so 0 is as slow as it gets, not forever. With `"sections": ["grain-store", "seed-store"]`, each of two rows only takes items with its tag, like the [granary](assets/content/base/blocks/granary.json). Containers with `carried` cannot have sections. `"cellar_wall": true` makes a full, solid block of earth, stone, or pottery a wall for cellars. `ground` marks natural land: `pasture` is soil that feeds animals in a pen, and on `barren` land, like sand and gravel, wild animals can live, but those that eat grass stay thin. Without it, the ground counts as the work of players, like rammed earth and farmland. With `"carried": true` in the same group, players can take the block on their back with everything in it, like the [basket](assets/content/base/blocks/basket.json). It then has at most 18 slots and needs an item.

`"craft": {"soil": 6}` makes a block a flowerpot with soil at that height in pixels, like the [flowerpot](assets/content/base/blocks/flowerpot.json). It takes every plant with the tag `potted`, such as the [fern](assets/content/base/blocks/fern.json). Such a plant must be a single block that grows on land, with a 3D model, an item, and no light of its own. In a pot, in the hand, and on the ground it shrinks to a small bunch.

Snow layers and lake ice need `"buries": true` to close over plants, like the [lake ice](assets/content/base/blocks/lake-ice.json). Such a block cannot be a container. World generation refuses snow and lake ice without it.

## Food and meals in content packs

An item with `food` can be eaten, like the [carrot](assets/content/base/items/carrot.json) or the [grain](assets/content/base/items/grain.json).

| Field | Meaning |
| --- | --- |
| `satiety` | What a fresh piece restores when eaten as it is. Meals and food with `cook_only` leave it out, and all other food needs it |
| `category` | `protein`, `vegetable`, `grain`, `fruit`, or `dairy`. Only meals leave it out |
| `stew` | The satiety of each portion in a cooking pot. Without it, the food is no ingredient of a meal, and only `boils_into` still lets it into a pot |
| `cook_only` | `true` if it cannot be eaten as it is |
| `fresh_hours`, `rot_hours` | How long it stays fresh at 20 °C, and how long it then takes to rot, in hours of game time |
| `rots_into` | What is left of it. A meal names its bowl here, which also comes back after eating |
| `sickness` | Whether it can poison when eaten raw, such as `{"chance": 0.5, "hours": 2}` on [raw meat](assets/content/base/items/raw-meat.json) |
| `keeps` | How fast this very item spoils, 1 by default. It multiplies with its container, like the [sealed crock](assets/content/base/items/crock-sealed.json) |
| `leaves` | The empty vessel that comes back after eating, like the bowl of [milk](assets/content/base/items/milk-bowl.json). Such food cannot go into a pot, and meals do without it |
| `opens_into` | The meal that the first bite makes of it, which cannot be sealed itself and has to leave the same vessel. A meal with `keeps` below 1 needs this |

Some fields stand beside `food` on the item. `cooks_into` is what a fire pit or an oven makes of it, `bakes_into` what only an oven makes, and `boils_into` what is left when nothing else is in the pot, like the [beet](assets/content/base/items/beet.json). `seasoning` adds satiety to each portion without a group, like [oil](assets/content/base/items/oil.json).

What holds a meal says so with `holds`, such as `{"meal": "crock-meal", "portions": 4}` on the [crock](assets/content/base/items/crock.json).

An item with `garment` can be worn, like the [flax shirt](assets/content/base/items/flax-shirt.json). `slot` is `upper` or `lower`, `warmth` the degrees that a new one adds, `hours` how long it lasts, and `texture` the picture over the skin of the player. With `lining`, `mail`, or `plate` as its `slot`, like the [wooden armor](assets/content/base/items/wooden-armor.json), it has `blows` and `armor` in place of `hours`: `flat` comes off every hit first, and then the `share` of the rest. For each `level` that a blow is above that of the armor, a quarter of the share is gone, but never all of it, and every blow takes at least 0.5. `slows`, `hunger`, and `sways` are optional and tell what it costs to wear it, the last one in degrees for arrows. `needs` is how many layers belong below it, like for [iron plates](assets/content/base/items/iron-plate-armor.json) and [copper scales](assets/content/base/items/copper-scale-armor.json). Armor can have `warmth` as well, and with `soaks` it is gone when the wearer is wet, like that of the [gambeson](assets/content/base/items/gambeson.json). Only armor with the tag `metal-armor` counts for the goal `armor`. Clothes with `dyeable` take the color of an item with `dye` in a recipe with `dyes`, like [this one](assets/content/base/recipes/dyeing.json). A shield is a tool of the kind `shield` with `shield`, which tells how much it stops while it is `lowered` and `raised`, like the [wooden shield](assets/content/base/items/wooden-shield.json).

Each file in `meals/` defines one meal, like the [porridge](assets/content/base/meals/porridge.json). `base` lists the groups for the first two slots in any order, `extras` the groups that the last two accept, and `output` the item that comes out. `seasonings` lists the seasonings that the last two slots accept as well, each by its name or as `{"tag": "fat"}` for all seasonings with that tag. Every seasoning needs at least one meal that accepts it. A meal with `requires` needs that seasoning, like [jam](assets/content/base/meals/jam.json), and `preserve` names what a crock holds of it, whose `rots_into` must be a vessel with `holds`, so that players get it back. Meals come out of a pot only: no recipe, station, fire, or pot that boils dry can make one. Two meals with the same `base` must differ in `requires`. The ingredients decide what a meal restores. Its name is the text `meal.<pack>.<code>`, with `{items}` for the ingredients. `ingredient.<pack>.<code>` can give an ingredient a shorter name there.

## Handbook guides in content packs

The game writes the item pages by itself. Guides are files in `handbook/`, like the [first day](assets/content/base/handbook/first-day.json).

| Field | Meaning |
| --- | --- |
| `code`, `order` | The name of the guide and its place in the list |
| `icon`, `image` | The item shown in the list, and an optional picture |
| `about` | The items and blocks it explains. `{"tag": "roasted"}` stands for all items with that tag |
| `goals` | Optional goals. `obtain` lists what the player must have had. `feat` is `fire` (light a fire pit or an oven, not a kiln), `roof` (be under a roof in the dark), `sleep` (sleep until morning), `preserve` (put food into a container that keeps it longer), `sow` (sow a seed), `harvest` (harvest a crop that somebody sowed), `meal` (eat a meal), `cellar` (put food into a container in a cellar), `dress` (put on clothes), `feed` (spread fertilizer), `rotate` (sow a crop on used soil that spares what is missing), `ambush` (hit an animal from hiding), `butcher`, `capture` (lift an animal out of a trap), `lead` (tie one to a rope), `birth` (be near when an animal in a pen has young), `milk`, `block` (stop a blow with a shield), `pan` (finish a round of panning), `mark` (set a waypoint), `forge` (forge a piece), `char` (open a kiln with charcoal), `cast` (take a piece out of a mold), `alloy` (pour a good alloy), `mend` (repair something on an anvil), `anvil` (put down an anvil of tier 3), `armor` (put on metal armor), `prospect` (take three samples), `probe` (find ore as a node), or `grind` (be within 64 blocks of a machine that grinds), `saw` (the same for one that saws), `smelt` (light a bloomery), `bloom` (take blooms out), `refine` (hammer a bloom into an ingot by hand), `helve` (be within 64 blocks of a helve hammer that finishes an ingot), `blow` (blow into a burning forge), `seal` (open a barrel that is done), `flow` (be within 16 blocks when a liquid runs into a barrel), `belt` (hang up a belt or a chain), `crush` (be near when a crusher does some work), `bake` (take something out of a casket), `steel` (hammer an ingot of steel, also with a helve hammer), `quench` (harden something that does not crack), `workshop` (be within 64 blocks when two kinds of machines work on one network), `wheel`, `press`, `draft`, `pump` (the same when water turns a wheel, a machine presses something, mill bellows blow into a forge, or a pump lifts water), `tend` (grease, mend, or clean a part, or replace a worn belt), `haul` (be within 16 blocks when a hopper passes something on), `weave` and `kiln` (be within 64 blocks when a machine weaves something or a beehive kiln is done), `glass` (harvest a crop below glass), `plate` (wear all three layers of armor with metal plates on top), `coal` (dig coal out of the rock), or `trade` (strike a bargain) |
| `diagnosis` | Optional. With `true` the guide begins with what is wrong with the shafts nearby, and the handbook key opens it while the player aims at a network in trouble |
| `table` | Optional. The stores to compare in a table that the game works out for all food, like [this one](assets/content/base/handbook/keeping.json) |

The language files in `lang/` hold the texts under `guide.<pack>.<code>.title`, `.text`, and `.goal.<goal>`. Lines that start with `# ` are headings. Write numbers and keys as placeholders, such as `{bolete.satiety}`, `{kiln.hours}`, or `{key.use}`, and the game fills in the current values. [`GuideWriter`](crates/voxelith-core/src/content/handbook/text.rs) explains all of them.

In the base pack, a guide must mention every item, and survival players must be able to get it unless it has the tag `creative`. A test and the `handbook` pre-commit hook list every missing item or text along with the file to edit. Other packs only get a warning in the log.

## Motions of the character in content packs

Every file in `motions/` is one motion of the character, like [walking](assets/content/base/motions/walk.json) or [drawing a bow](assets/content/base/motions/draw-bow.json). It plays while everything under `when` holds, and several can play at once. A higher `layer` covers a lower one, but only the joints that it names, so the legs go on walking below a drawn bow. One of `seconds`, `stride`, or `follows` moves a motion on: by time, by blocks on the way, or by the progress of an action. `tracks` holds the keyframes of each joint, with angles in degrees and shifts in the unit of the skeleton, which is 0.045 blocks. With `twin`, a file only describes the joints of the right side, `_r`, and the left side mirrors them.

The names of the joints are in the [skeleton](assets/content/base/models/traveler.json). A later pack replaces motions of the same name and can add new ones. Motions only change the picture, so both ends may have different ones. A mistake stops the game at startup and names the file and the field.

## Flames and smoke in content packs

`particles` lists the flames, sparks, and smoke that rise from a block, as in the [burning kiln](assets/content/base/blocks/kiln-lit.json). A block can have up to 4 kinds and 200 particles at a time, counted as `rate` times the longest `life`. For now, only burning fire pits, kilns, and ovens show them, along with a pot that cooks on a pit, whose steam is in the file of the [filled pot](assets/content/base/blocks/cooking-pot-water.json).

| Field | Meaning |
| --- | --- |
| `texture` | Required. Square frames of 16, 32, or 64 pixels with a transparent border. A strip, written as `{"strip": "..."}`, plays once in the life of a particle |
| `box` | The space where particles appear, in sixteenths of a block |
| `rate`, `life` | How many appear per second, and their shortest and longest life in seconds |
| `speed` | The slowest and the fastest start along X, Y, and Z in blocks per second |
| `size`, `colors` | 1 to 8 widths in blocks and colors (`#rrggbbaa`) that a particle passes through from its first moment to its last |
| `accel`, `drag` | A steady push, and the share of its speed that a particle loses per second |
| `sway`, `gather` | How strongly gusts move all particles of a fire together, and how strongly its middle attracts them |
| `turn` | How many degrees a new particle may be turned to either side |
| `add` | 0 covers what lies behind like paint, 1 only adds light |
| `lit` | `true` for particles that show the light around them, like smoke. Others shine by themselves |

## Plants and trees in content packs

A plant declares its selection box with `"shape": {"plant": [...]}`, six integers in sixteenths of a block, and lists interchangeable models under `models`, as in [tall grass](assets/content/base/blocks/grass-tall.json). Models live in the pack's `models/` directory and consist of textured, two-sided cards. The [flora design](docs/superpowers/specs/2026-12-23-flora-design.md#21-文件) (in Chinese) describes their fields. A full block with `models` appears as a cluster of twigs, as in [leaves](assets/content/base/blocks/leaves.json).

The `water` field tells whether a block can share its place with water. Blocks with `"holds"` work on land and in water, like [slabs](assets/content/base/blocks/slab-planks.json). Blocks with `"needs"` only exist in water, like [milfoil](assets/content/base/blocks/water-stems.json). Without the field, a block replaces the water. Full and glowing blocks cannot have it, nor can those with support from `above`, but a `hang` like that of the rope can. Water plants that stack into stems list the models of their top under `plant.tips`, one for each entry in `models`.

`wind` tells how plants and leaves move. `none` stands still, `weak` suits bushes and low crops, `normal` grass, flowers, and grain, and `tall` long stalks like reeds. `leaves` tremble on the spot, as crowns and vines do, and `aquatic` plants follow the current. By default, land plants are `normal`, leaves are `leaves`, plants that need water are `aquatic`, and everything else stands still. Values that do not suit the block are errors. Hard corals say `"wind": "none"`. The [design](docs/superpowers/specs/2026-12-27-wind-display-design.md#31-内容字段) lists how far each mode moves.

The `aquatic` lists in [`worldgen/vegetation.json`](assets/content/base/worldgen/vegetation.json) place water plants by depth, temperature, and region. The first match wins. A `depth` of 0 means a shore level with the water. A solid water block, like the [pedestal](assets/content/base/blocks/reef-pedestal.json) of a reef, gets another plant on its top by the same rules. `lakebed` and `oceanbed` in [`worldgen/blocklayers.json`](assets/content/base/worldgen/blocklayers.json) set the materials of the beds. `oceanbed.rocks` raises patches of rock from the sea floor by up to `height` blocks. `oceanbed.reef` replaces them with coral reefs above a yearly mean of `min_temp`. Its `cover` is the share of the outer shelf that reefs take, and `crest` is how many blocks of water stay free above them. `scatter.shells` lists the shells on beaches and on the sea floor, with the ground they lie on. `deposits` turn patches of grassland into another ground, such as [clay soil](assets/content/base/blocks/clay-soil-grass.json): `top` replaces the turf, `block` the soil below it, and `thickness` counts the layers of both. `max_rise` limits the height above the sea, `min_temp` and `min_rain` the yearly climate. `patch` and `cover` set the size of the patches and their share. The first match wins.

The [colormap of water](assets/content/base/colormaps/water.json) lists the colors of lakes under `temperature_stops` and those of the open sea under `sea_stops`. Water fades from one to the other on its way to the sea. The `fog` field of a fluid names the colormap of the haze below its surface. Without it, the haze is white. The alpha of a fluid's texture tells how much about six blocks of it hide when seen from above, so an opaque texture hides everything below its surface.

[`worldgen/trees.json`](assets/content/base/worldgen/trees.json) defines every tree species and its form. Change the height, limbs, or leaf pads and restart the game to see the new trees in newly generated chunks. A trunk has at most 96 blocks and whorls are at least 0.25 blocks apart. Trees that are too large or would never end are errors.

## Development

`.pre-commit-config.yaml` lists the checks of every commit. GitHub Actions runs the formatter, clippy, all tests, the asset check, the tests and types of the tools, and `cargo deny`, and tests `voxelith-core` on Windows. The shader extensions, the benchmark smoke test, and Ruff only run before a commit. `uv run python tools/generate.py --check` compares textures, models, and sounds with the scripts in `tools/` and needs `ffmpeg`. Changes to `Cargo.toml`, `Cargo.lock`, or `deny.toml` need `cargo-deny`.

## Saves and protocol

On Linux, worlds live under `~/.local/share/voxelith/saves/` by default. Use `--data-dir` to change the data directory. A player name has 1 to 32 letters from a to z, digits, underscores, or hyphens. Capital letters make no difference. A world needs a drive that can lock files, and its folders `chunks`, `players`, `wildlife`, and `maps` cannot be links.

Every save goes to a journal first, so a crash never leaves half of one. Maps follow one by one after it. If one cannot be written, it waits in memory for the next save and holds nothing else up. What is still missing when you quit has to be explored again. Drops on land that is not loaded are in `drops.bin`. All of these files have checksums. Damaged files of animals, drops, and maps are kept under another name, and the world still opens. A damaged chunk appears as a gap that stops you and that nobody can edit, and its file stays as it is. You cannot enter while your body is inside of the gap, or with a position outside of the border.

**Only saves in format 43 can be opened.** The game does not migrate other versions. In `world.json`, the `rules` object contains the world name, seed, border, calendar, `game_mode`, `death_penalty`, `pvp`, `start_season`, `map`, `panning`, `ore`, `nodes`, without which prospecting picks only read the density, and `wear`, without which no part of a mill needs any care. With `pvp` set to `false`, players cannot hurt each other. `start_season` is `late-summer` or `spring`. It sets the first day and the spawn of a new world, so leave it alone afterwards. Chunk files also keep the text on signs and how worn a hanging rope is. Files in `wildlife/` hold the animals of a column with their sex, age, generation, traits, weight, pregnancy, care, health, and place. Files in `maps/` hold the map of one player, 256 by 256 blocks in each. If you delete them, the land has to be explored again, but the waypoints stay, because they are in the player file. A day must take 10 to 120 minutes and a month 3 to 30 days, or the world shows up as unreadable with the reason. The `last_played` timestamp, `total_hours`, and `stalls`, the deals of this week with every trader by profession and item code, stay at the top level. Player files store the off-hand item in `inventory.offhand`, and the basket and its contents in `inventory.basket` and `inventory.bag`. `inventory.garments` holds the clothes that are worn. `bed` is the bed to return to. `deeds` lists every item the player has had and every feat, and decides which goals the handbook ticks off. In survival mode, `playlog/<name>.csv` in the world folder records when you first get key items, long waits, deaths, and the daily flow of satiety, fuel, and tool wear. It never leaves your computer, and you can delete it.

The server records farmland when a player changes something in its column, when a crop reaches a new stage, and every 12 game hours. After a crash it works out the hours since that record again.

The client and built-in server must both use **protocol v49** and the same rules in their content packs. `Welcome` carries a fingerprint of the JSON files, except for translations, the handbook, the motions of the character, world generation, and the animal models that only the client reads, and a different one is refused. The order of the packs counts. The `slot` field in `PlaceBlock`, `Interact`, and `Hold`, and the `with` field in `InventoryAction::Swap`, use `HeldSlot` to identify a hotbar slot, the off-hand, or the basket, which can only be placed. `PlaceBlock` and `Interact` also carry `expected_item`, the item ID in that slot at click time or `None` for an empty hand. On a mismatch the server rejects the action and sends an inventory snapshot. A selection change alone still charges the original slot for a successful placement. The server sends `InventorySnapshot` messages in order, each covering the inventory and any open chest. The client replays only requests that `ack` has yet to confirm. The server synchronizes plants under snow and everything inside water through `ChunkData.cells.inner` in chunk snapshots and `CellState` in `BlockChanged` and `BlockBatch` updates. Unfinished blanks, the metal on anvils and in moulds, and the text on signs travel in `ChunkData.notes`. Blanks change with `BlankChanged`, and players shape them with `Craft`. Signs change with `SignChanged`, and players send it with `WriteSign`. A click on a trader brings a `StallView`, followed by a `WayHint` with the way that this trader tells, to the nearest village or to an old cellar, and `TradeRequest` strikes a bargain. It names the place, the profession, the week, the side, the item, and the most lots, and is refused if any of that is out of date. Both ends work out the goods and prices by themselves, so only the number of deals travels. `LandTaken` tells that nobody may change anything here. `HoldUse` also throws a spear, washes a pan, and works at a quern or a press, each press has a number that `WorkStopped` brings back if the server ends it early, `Stab` stabs with it, and `ItemHeading` tells where a thrown one points. Doors, beds, and work on soil use `Interact` as well. `BedNotice` tells a player who lies down, wakes up, or cannot sleep, and `Rise` gets out of bed. Animals are entities with `AnimalLook`, `AnimalPose`, and `AnimalAct`, those that people can keep also with `AnimalCare`, and each client hears only of those within 6 columns. The same goes for drops, fires, and other players. The server handles at most 64 actions and 256 moves of a client per tick, and refuses the rest. Too many actions bring the inventory again, and too many moves bring one correction of the position. `PlayerPose.posture` reports a crouch, `HoldUse` draws a bow, butchers, ties a rope, and milks, where `Release` means that the button went up and shoots while `Cancel` only ends the action, `Interact` picks an animal up, `SetDown` puts it down, and `Pat` strokes it. The server judges all of these by position and line of sight. Shafts have a replicated entity for each network and column: `ShaftParts` holds the parts and their ratios and only changes after an edit, `ShaftPace` the speed, the load, the wind, and the state of the machines, at most three or four times a second, and the client turns the angle on by itself. `AnimalCall` tells nearby clients which sound comes from where. The client draws the map and the server keeps it: `Survey` hands in one column near the player, `SurveyReceipt` only tells that it has been looked at, in worlds with a map, because one that is too far away or too many is dropped, `SheetRequest` asks for a sheet that `SheetData` brings, once for all requests on the way, where `whole` is false if nobody can read it right now and the client asks again after 2 to 32 seconds, 6 times with the first one, `WaypointRequest` adds, changes, or removes a waypoint, and `WaypointList` sends all of them back. All of that goes on during a pause. `ReadingList` brings the earlier readings of a prospecting pick on arrival. Taking samples needs a running world: `MiningTarget` says how the pick works, and `ProspectNews` tells the player what each sample has shown.
