//! What a player has achieved so far. The handbook ticks its goals off by it.
use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

/// Something that a player does without getting an item for it.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum Feat {
    /// Lit a fire pit or an oven.
    Fire,
    /// Stood under a roof in the dark.
    Roof,
    /// Slept in a bed until the morning.
    Sleep,
    /// Put food where it keeps longer.
    Preserve,
    /// Planted a crop on farmland.
    Sow,
    /// Took a ripe crop off its farmland. Wild plants do not count.
    Harvest,
    /// Ate a meal out of a bowl.
    Meal,
    /// Put food into a container in a cellar.
    Cellar,
    /// Put on clothes for the whole body.
    Dress,
    /// Spread compost or ash on farmland.
    Feed,
    /// Sowed something on used soil that does not take what is missing there.
    Rotate,
    /// Hit an animal that had not noticed anybody.
    Ambush,
    /// Cut up a carcass.
    Butcher,
    /// Lifted a live animal out of a trap.
    Capture,
    /// Tied an animal to a rope.
    Lead,
    /// Was near when an animal in a pen had young.
    Birth,
    /// Milked an animal.
    Milk,
    /// Stopped a blow with a shield.
    Block,
    /// Caught a fish.
    Fish,
    /// Was near when an animal had young of the third generation.
    Lineage,
    /// Lived through a whole winter.
    Winter,
    /// Sowed something in the spring after that.
    Resow,
    /// Ate well enough of three groups of food at once.
    Balance,
    /// Washed something in a pan.
    Pan,
    /// Put a waypoint on the map.
    Mark,
    /// Hammered an ingot into something on an anvil.
    Forge,
    /// Opened a pile of firewood with charcoal in it.
    Char,
    /// Took the first piece out of a mould.
    Cast,
    /// Poured a blend of metals that has become a good alloy.
    Alloy,
    /// Repaired something on an anvil.
    Mend,
    /// Put an anvil down that is hard enough for iron.
    Anvil,
    /// Put on armor of metal.
    Armor,
    /// Took all the samples for a reading of the land.
    Prospect,
    /// Found ore around a single sample.
    Probe,
    /// Bought something from a trader or sold something to one.
    Trade,
    /// Was near when a mill ground something without any hands.
    Grind,
    /// Was near when a mill sawed a log.
    Saw,
    /// Lit a furnace with ore in it.
    Smelt,
    /// Took the first blooms out of a furnace.
    Bloom,
    /// Hammered a bloom into an ingot by hand.
    Refine,
    /// Was near when a helve hammer did that.
    Helve,
    /// Pushed the bellows of a burning forge down.
    Blow,
    /// Opened a barrel when whatever was in it was done.
    Seal,
    /// Was near when liquid ran into a barrel by itself.
    Flow,
    /// Hung a belt or a chain around two pulleys.
    Belt,
    /// Was near when two kinds of machines worked on one network.
    Workshop,
    /// Was near when a mill crushed something without any hands.
    Crush,
    /// Took the first steel or coke out of a furnace of refractory bricks.
    Bake,
    /// Hardened something in water that did not crack.
    Quench,
    /// Hammered an ingot of steel.
    Steel,
    /// Was near when water turned a wheel.
    Wheel,
    /// Was near when a mill squeezed something.
    Press,
    /// Was near when a mill blew into a forge.
    Draft,
    /// Was near when a pump lifted water.
    Pump,
    /// Greased, mended or cleaned a part of a mill.
    Tend,
    /// Was near when a hopper passed something on.
    Haul,
    /// Was near when a mill wove something.
    Weave,
    /// Was near when a walled kiln had fired its load.
    Kiln,
    /// Took a ripe crop off a field below glass.
    Glass,
    /// Wore armor in all three layers, with plates of metal on top.
    Plate,
    /// Dug coal out of a seam.
    Coal,
}

/// Everything that a player has done for the first time in survival mode.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Deeds {
    /// Every kind of item that the player ever had, by its code.
    pub items: BTreeSet<String>,
    pub feats: BTreeSet<Feat>,
}
