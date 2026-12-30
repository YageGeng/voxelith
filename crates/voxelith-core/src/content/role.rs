//! Tell what a block is there for, so that both ends of a session agree on every click.
use super::{
    Content, ContentError, Furniture, StoreKind, Trap,
    pack::{PackBook, PackLoader},
};
use crate::{BlockId, FireContent, Hearth, Task};

/// What a right click on a block is about, before anybody looks at the hands.
///
/// The server and the clients match on it without a wildcard, so a new kind of block does
/// not compile until both of them know what to do with it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BlockRole {
    /// A bush whose berries are ripe.
    Berries,
    /// A ripe crop, on farmland as well as in the wild.
    Harvest,
    /// A trap that has fallen shut.
    Trap(Trap),
    /// Either half of a bed.
    Bed,
    Sign,
    /// Either half of the place of a trader.
    Trader,
    /// Either half of something that opens and closes.
    Door,
    /// A fire pit, an oven, a forge or a furnace, and whether it burns.
    Hearth(Hearth, bool),
    /// Something to work at, or that is busy with what is in there.
    Station,
    /// Something with slots.
    Container,
    /// A pot for plants, with or without one.
    Pot,
    /// A piece of stone or clay that somebody can shape.
    Blank,
    /// A raw piece of pottery, or a kiln around one.
    Kiln,
    /// Holds the metal that somebody forges.
    Anvil,
    /// Blows into the forge in front of it.
    Bellows,
    /// Firewood in a pile, cold or burning.
    Pile,
    /// A mould on the ground, with or without metal in it.
    Mould,
    /// Farmland, which some tools change as well.
    Field,
    /// A block that some tool turns into another.
    Ground,
    /// A home of bees that has nothing to take yet.
    Hive,
    /// A cutting, which grows or withers by itself.
    Cutting,
    /// Any part of a column that grows at the top.
    Column,
    /// Any part of a rope that grows at the bottom.
    Rope,
    /// Nothing but a place for other blocks.
    Plain,
}

impl BlockRole {
    /// Tell whether players click on the block for its own sake.
    ///
    /// Such a block keeps the click from an animal farther away. Grass and growing crops
    /// do not, or nobody could reach the animals between them.
    pub fn takes_clicks(self) -> bool {
        match self {
            Self::Berries
            | Self::Harvest
            | Self::Trap(_)
            | Self::Bed
            | Self::Sign
            | Self::Trader
            | Self::Door
            | Self::Hearth(..)
            | Self::Station
            | Self::Container
            | Self::Pot
            | Self::Blank
            | Self::Anvil
            | Self::Bellows
            | Self::Kiln
            | Self::Pile
            | Self::Mould => true,
            Self::Field
            | Self::Ground
            | Self::Hive
            | Self::Cutting
            | Self::Column
            | Self::Rope
            | Self::Plain => false,
        }
    }

    /// Tell whether no wall may be between the block and the hands of a player.
    ///
    /// Nobody reaches through one into the coals, for hot metal or for an animal. All other
    /// blocks only have to be near, as long as nothing else is said about them: either half
    /// of a trader will do, and some work at a station needs a free sight in its own file.
    pub fn needs_sight(self) -> bool {
        match self {
            Self::Hearth(Hearth::Forge | Hearth::Bloomery, _)
            | Self::Pile
            | Self::Mould
            | Self::Anvil
            | Self::Trap(_) => true,
            Self::Hearth(Hearth::Pit | Hearth::Oven, _)
            | Self::Berries
            | Self::Harvest
            | Self::Bed
            | Self::Sign
            | Self::Trader
            | Self::Door
            | Self::Station
            | Self::Container
            | Self::Pot
            | Self::Blank
            | Self::Bellows
            | Self::Kiln
            | Self::Field
            | Self::Ground
            | Self::Hive
            | Self::Cutting
            | Self::Column
            | Self::Rope
            | Self::Plain => false,
        }
    }
}

impl Content {
    /// Recognize the bellows of a forge, whichever way they look.
    fn is_bellows(&self, block: BlockId) -> bool {
        let kind = |it| self.blocks.kind(it);
        let forge = self.fire.as_ref().and_then(|fires| fires.forge);
        let bellows = forge.and_then(|forge| forge.bellows);
        bellows.is_some_and(|it| kind(it) == kind(block))
    }

    /// Find out what a block is there for. The first role counts if several would fit.
    pub fn role(&self, block: BlockId) -> BlockRole {
        let Some(def) = self.blocks.def(block) else {
            return BlockRole::Plain;
        };
        if def.berry().is_some_and(|berry| berry.ripe == block) {
            return BlockRole::Berries;
        }
        if def.crop().is_some_and(|crop| {
            crop.is_ripe(block)
                || crop.wild.is_some_and(|wild| wild.ripe == block)
        }) {
            return BlockRole::Harvest;
        }
        if let Some(trap) = self.traps.of(block)
            && trap.shut == block
        {
            return BlockRole::Trap(*trap);
        }
        match def.furniture() {
            Some(Furniture::Bed) => return BlockRole::Bed,
            Some(Furniture::Sign) => return BlockRole::Sign,
            Some(Furniture::Trader) => return BlockRole::Trader,
            None => {},
        }
        if def.toggles().is_some() {
            return BlockRole::Door;
        }
        if let Some((kind, lit)) =
            self.fire.as_ref().and_then(|fires| fires.hearth(block))
        {
            return BlockRole::Hearth(kind, lit);
        }
        let charring = self.fire.as_ref().and_then(|fires| fires.charring);
        if charring.is_some_and(|it| it.is_pile(block)) {
            return BlockRole::Pile;
        }
        if self.castings.get(block).is_some() {
            return BlockRole::Mould;
        }
        // Only these change by themselves within the sight of players.
        if let Some(growth) = def.timed()
            && self.blocks.is_timed(block)
        {
            return if growth.is_cutting() {
                BlockRole::Cutting
            } else {
                BlockRole::Station
            };
        }
        if let Some(bees) = &self.bees
            && (bees.stage(block).is_some() || bees.is_colony(block))
            && block != bees.full
        {
            return BlockRole::Hive;
        }
        // Hands only fill and empty a machine, whatever it does with that. A hammer has nothing
        // for them.
        if let Some(machine) = self.power.machine(block) {
            return match machine.task {
                Task::Batches { .. } => BlockRole::Container,
                Task::Beats { .. } => BlockRole::Plain,
            };
        }
        // A full trough and an empty nest have nothing for the hands, but a name.
        let store = self.stables.at(block).next();
        if self.processing.at(block).next().is_some()
            || store.is_some_and(|(kind, _)| kind != StoreKind::Dung)
        {
            return BlockRole::Station;
        }
        if def.container.is_some() {
            return BlockRole::Container;
        }
        if def.stacks() {
            return BlockRole::Column;
        }
        if def.is_rope() {
            return BlockRole::Rope;
        }
        if def.soil().is_some() {
            return BlockRole::Pot;
        }
        if def.fertility().is_some() {
            return BlockRole::Field;
        }
        if !def.worked().is_empty() {
            return BlockRole::Ground;
        }
        if def.work().is_some() {
            return BlockRole::Blank;
        }
        if def.anvil().is_some() {
            return BlockRole::Anvil;
        }
        let raw = def.craft.as_ref().and_then(|craft| craft.fires_into);
        if def.is_kiln() || raw.is_some() {
            return BlockRole::Kiln;
        }
        if self.is_bellows(block) {
            return BlockRole::Bellows;
        }
        BlockRole::Plain
    }

    /// Refuse bellows that hands need for something else. Only all books together tell.
    pub(super) fn check_bellows(
        &self,
        packs: &[PackLoader],
    ) -> Result<(), ContentError> {
        let mut bellows =
            self.blocks.iter().filter(|(id, _)| self.is_bellows(*id));
        let taken =
            bellows.find(|(id, _)| self.role(*id) != BlockRole::Bellows);
        let Some((_, def)) = taken else {
            return Ok(());
        };
        // There is only one file about fires, or none would have been read.
        let files = PackLoader::files(packs, <Option<FireContent>>::DIRECTORY)?;
        let file = files.into_iter().next().expect("the file of the bellows");
        let reason = format!("{} has another use", def.code);
        Err(file.invalid("forge.bellows", reason))
    }
}
