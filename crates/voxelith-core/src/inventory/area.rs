//! The one description of all slot areas. Every walk over cells derives from it.
use std::slice;

use typed_builder::TypedBuilder;

use super::{Inventory, InventoryData, ItemStack, SlotRef};
use crate::Content;

/// A group of cells that share all their rules.
///
/// Collecting and closing visit the areas in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Area {
    Cursor,
    Chest,
    Craft,
    Backpack,
    Hotbar,
    BasketCell,
    Offhand,
    Basket,
    /// The clothes on the body, one cell for each [`crate::GarmentSlot`].
    Garment,
    /// It has no cells, because the recipe computes the stack.
    CraftOutput,
}

/// What the screens may do with one area.
#[derive(TypedBuilder)]
pub(super) struct AreaRule {
    /// Name one of the cells for a request. The cursor cannot be named.
    #[builder(default, setter(strip_option))]
    pub slot: Option<fn(u8) -> SlotRef>,
    /// Stacks sent away go here in this order while no chest is open.
    #[builder(default)]
    pub closed: &'static [Area],
    /// The same with an open chest.
    #[builder(default)]
    pub open: &'static [Area],
    /// An open chest covers these cells.
    #[builder(setter(strip_bool))]
    pub covered: bool,
    /// A double click draws matching items from here.
    #[builder(setter(strip_bool))]
    pub collects: bool,
    /// Closing the screen sends everything away from here.
    #[builder(setter(strip_bool))]
    pub returns: bool,
    /// A trader takes what lies here. What a player wears, holds or has put down on a screen
    /// is not for sale.
    #[builder(setter(strip_bool))]
    pub sells: bool,
}

impl Area {
    /// Count the areas that have cells, which are all but the crafting output.
    pub const STORED: usize = 9;

    /// The table itself. A new area needs one entry here to compile.
    ///
    /// Destinations are only named for the screens on which the area is in reach.
    pub fn rule(self) -> AreaRule {
        let rule = AreaRule::builder();
        match self {
            Self::Cursor => rule
                .closed(&[Self::Backpack, Self::Hotbar, Self::BasketCell])
                .returns()
                .build(),
            Self::Chest => rule
                .slot(SlotRef::Chest)
                .open(&[Self::Hotbar, Self::Backpack, Self::BasketCell])
                .collects()
                .build(),
            Self::Craft => rule
                .slot(SlotRef::Craft)
                .closed(&[Self::Backpack, Self::Hotbar, Self::BasketCell])
                .covered()
                .collects()
                .returns()
                .build(),
            // Clothes go straight onto the body.
            Self::Backpack => rule
                .slot(SlotRef::Backpack)
                .closed(&[Self::Garment, Self::Hotbar])
                .open(&[Self::Chest])
                .collects()
                .sells()
                .build(),
            Self::Hotbar => rule
                .slot(SlotRef::Hotbar)
                .closed(&[Self::Garment, Self::Backpack, Self::BasketCell])
                .open(&[Self::Chest])
                .collects()
                .sells()
                .build(),
            Self::BasketCell => rule
                .slot(SlotRef::BasketCell)
                .closed(&[Self::Garment, Self::Backpack, Self::Hotbar])
                .open(&[Self::Chest])
                .collects()
                .sells()
                .build(),
            // It sends items away but never receives any on its own.
            Self::Offhand => rule
                .slot(|_| SlotRef::Offhand)
                .closed(&[Self::Backpack, Self::Hotbar, Self::BasketCell])
                .open(&[Self::Chest])
                .collects()
                .build(),
            // Nothing else can hold a basket, so it goes nowhere.
            Self::Basket => rule.slot(|_| SlotRef::Basket).build(),
            Self::Garment => rule
                .slot(SlotRef::Garment)
                .closed(&[Self::Backpack, Self::Hotbar, Self::BasketCell])
                .open(&[Self::Chest])
                .build(),
            // Pickups are stored in the same order as crafted batches.
            Self::CraftOutput => rule
                .slot(|_| SlotRef::CraftOutput)
                .closed(&[Self::Hotbar, Self::Backpack, Self::BasketCell])
                .build(),
        }
    }
}

impl SlotRef {
    /// Split a network slot into its area and the unchecked index in there.
    pub(super) fn place(self) -> (Area, u8) {
        match self {
            Self::Hotbar(i) => (Area::Hotbar, i),
            Self::Backpack(i) => (Area::Backpack, i),
            Self::Craft(i) => (Area::Craft, i),
            Self::CraftOutput => (Area::CraftOutput, 0),
            Self::Chest(i) => (Area::Chest, i),
            Self::Offhand => (Area::Offhand, 0),
            Self::Basket => (Area::Basket, 0),
            Self::BasketCell(i) => (Area::BasketCell, i),
            Self::Garment(i) => (Area::Garment, i),
        }
    }
}

/// Pair each area with its cells, shared or mutable like the inventory itself.
///
/// There is no `..`, so a new field does not compile before it gets an area.
macro_rules! areas {
    ($inventory:expr, $chest:expr, $single:path) => {{
        let InventoryData {
            hotbar,
            backpack,
            craft,
            cursor,
            // Not a stack, so `map_stacks` has to carry it over.
            selected: _,
            offhand,
            basket,
            bag,
            garments,
        } = $inventory;
        [
            (Area::Hotbar, hotbar),
            (Area::Backpack, backpack),
            (Area::Craft, craft),
            (Area::Cursor, $single(cursor)),
            (Area::Offhand, $single(offhand)),
            (Area::Basket, $single(basket)),
            (Area::BasketCell, bag),
            (Area::Garment, garments),
            (Area::Chest, $chest),
        ]
    }};
}

/// The cells of every area that has any.
pub(super) type Cells<'a, S> = [(Area, &'a mut [Option<S>]); Area::STORED];

impl<S> InventoryData<S> {
    /// Lend all cells by area, together with those of a chest.
    pub(super) fn areas_mut<'a>(
        &'a mut self,
        chest: &'a mut [Option<S>],
    ) -> Cells<'a, S> {
        areas!(self, chest, slice::from_mut)
    }

    /// Age and drop every stack, including the off-hand and transient slots.
    pub fn slots_mut(&mut self) -> impl Iterator<Item = &mut Option<S>> {
        self.areas_mut(&mut [])
            .into_iter()
            .flat_map(|(_, slots)| slots)
    }

    /// Look at all cells by area, in the same order.
    fn areas(&self) -> [(Area, &[Option<S>]); Area::STORED] {
        areas!(self, &[], slice::from_ref)
    }

    /// Look at every stack a player carries, in the same order.
    pub fn stacks(&self) -> impl Iterator<Item = &S> {
        let areas = self.areas().into_iter();
        areas.flat_map(|(_, slots)| slots).flatten()
    }
}

impl Area {
    /// Tell how many cells of this area a trader looks into, if the basket has so many.
    fn for_sale(self, basket: usize) -> usize {
        match self {
            _ if !self.rule().sells => 0,
            Self::BasketCell => basket,
            _ => usize::MAX,
        }
    }
}

impl Inventory {
    /// Count the matching things in the bags that can be sold.
    pub(crate) fn count_wares(
        &self,
        content: &Content,
        wanted: impl Fn(&ItemStack) -> bool,
    ) -> u32 {
        let basket = self.basket_room(content);
        let areas = self.areas().into_iter();
        let cells = areas
            .flat_map(|(area, slots)| slots.iter().take(area.for_sale(basket)));
        let wares = cells.flatten().filter(|it| wanted(it));
        wares.map(|it| u32::from(it.count)).sum()
    }

    /// Take so many of the matching things out of the bags, or nothing at all if there are
    /// too few of them.
    pub(crate) fn spend(
        &mut self,
        count: u32,
        content: &Content,
        wanted: impl Fn(&ItemStack) -> bool,
    ) -> bool {
        if self.count_wares(content, &wanted) < count {
            return false;
        }
        let basket = self.basket_room(content);
        let areas = self.areas_mut(&mut []).into_iter();
        let cells = areas.flat_map(|(area, slots)| {
            slots.iter_mut().take(area.for_sale(basket))
        });
        ItemStack::draw(cells, count, wanted) == 0
    }

    /// Count the cells that the basket on the back adds.
    fn basket_room(&self, content: &Content) -> usize {
        self.bag_layout(content).map_or(0, |it| it.slots.into())
    }
}

impl ItemStack {
    /// Take so many of the matching things out of these cells, one cell after the other, and
    /// return how many are missing.
    pub(crate) fn draw<'a>(
        cells: impl Iterator<Item = &'a mut Option<Self>>,
        mut count: u32,
        wanted: impl Fn(&Self) -> bool,
    ) -> u32 {
        for cell in cells {
            if count == 0 {
                break;
            }
            let Some(stack) = cell.filter(&wanted) else {
                continue;
            };
            let taken = count.min(stack.count.into());
            count -= taken;
            let left = stack.count - taken as u16;
            *cell = (left > 0).then_some(Self {
                count: left,
                ..stack
            });
        }
        count
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::{BTreeMap, BTreeSet},
        path::Path,
        ptr,
        sync::LazyLock,
    };

    use super::*;
    use crate::{
        BlockRegistry, ChestSlots, ClickButton, ContainerMenu, Content,
        GameMode, Inventory, InventoryAction, ItemStack,
    };

    /// One inventory next to one chest, on either screen.
    #[derive(TypedBuilder)]
    struct Bench {
        content: Content,
        open: bool,
        #[builder(default)]
        inventory: Inventory,
        #[builder(default)]
        chest: ChestSlots,
    }

    impl Bench {
        /// Set up each screen, with and without a basket on the back.
        fn all() -> impl Iterator<Item = Self> {
            static PACK: LazyLock<Content> = LazyLock::new(|| {
                Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT))
                    .expect("base content")
            });
            [(false, false), (false, true), (true, false), (true, true)]
                .into_iter()
                .map(|(open, worn)| {
                    let mut bench = Self::builder()
                        .content(PACK.clone())
                        .open(open)
                        .build();
                    if worn {
                        bench.inventory.basket = bench.stack("basket", 1);
                    }
                    bench
                })
        }

        /// Make a fresh stack of a bundled item.
        fn stack(&self, code: &str, count: u16) -> Option<ItemStack> {
            let item = self.content.items.id(&format!("base:{code}"))?;
            ItemStack::fresh(item, count, &self.content)
        }

        /// Open the screen under test.
        fn menu(&mut self) -> ContainerMenu<'_> {
            ContainerMenu::builder()
                .inventory(&mut self.inventory)
                .chest(self.open.then_some(&mut self.chest.0[..]))
                .content(&self.content)
                .build()
        }

        /// Put stones into the hand and into one area, even where the screen hides it.
        ///
        /// Sticks can take up all other cells.
        fn fill(&mut self, area: Area, full: bool) {
            let [stones, held] = [7, 5].map(|count| self.stack("stone", count));
            let sticks = self.stack("stick", 64);
            for (other, slots) in self.inventory.areas_mut(&mut self.chest.0) {
                if matches!(other, Area::Basket | Area::Garment) {
                    continue;
                }
                if full {
                    slots.fill(sticks);
                }
                if other == area {
                    slots[0] = stones;
                }
            }
            self.inventory.cursor = held;
        }

        /// Count the items of each kind in all cells, whether in reach or not.
        fn count(&mut self, thrown: &[ItemStack]) -> BTreeMap<u16, u32> {
            let mut counts = BTreeMap::new();
            let cells = self.inventory.slots_mut().chain(&mut self.chest.0);
            for stack in cells.flat_map(|slot| *slot).chain(thrown.to_vec()) {
                *counts.entry(stack.item.0).or_default() +=
                    u32::from(stack.count);
            }
            counts
        }

        /// Apply an action and require that every item is still somewhere.
        fn conserve(&mut self, action: &InventoryAction) {
            let before = self.count(&[]);
            let result = self.menu().apply(action, GameMode::Survival);
            let thrown = result.unwrap_or_else(|err| {
                panic!("{action:?} is refused: {err}");
            });
            assert_eq!(self.count(&thrown), before);
            if *action == InventoryAction::Close {
                assert_eq!(self.inventory.cursor, None);
                assert_eq!(self.inventory.craft, [None; 9]);
            }
        }

        /// Send the first cell of an area away, which holds seven stones or the basket.
        fn send(&mut self, area: Area, name: fn(u8) -> SlotRef, full: bool) {
            let action = InventoryAction::Click {
                slot: name(0),
                button: ClickButton::Left,
                shift: true,
            };
            let worn = self.inventory.basket;
            let packed = self.inventory.bag[0].is_some();
            // Whatever the screen hides refuses, and so does a basket in use.
            let refused = match area {
                Area::Chest => !self.open,
                Area::Craft => self.open,
                Area::BasketCell => worn.is_none(),
                Area::Basket => worn.is_some() && packed,
                _ => false,
            };
            if refused {
                let before = (self.inventory.clone(), self.chest);
                let result = self.menu().apply(&action, GameMode::Survival);
                assert!(result.is_err(), "{area:?}");
                assert_eq!((self.inventory.clone(), self.chest), before);
                return;
            }
            self.conserve(&action);
            assert_eq!(self.inventory.basket, worn);
            if matches!(area, Area::Basket | Area::Garment) {
                return;
            }
            // Written out instead of read from the table, which is under test here.
            let goal = match (self.open, area) {
                _ if full => area,
                (true, Area::Chest) => Area::Hotbar,
                (true, _) => Area::Chest,
                (false, Area::Backpack) => Area::Hotbar,
                (false, _) => Area::Backpack,
            };
            let stones = self.stack("stone", 7);
            for (other, slots) in self.inventory.areas_mut(&mut self.chest.0) {
                let count = slots.iter().filter(|slot| **slot == stones);
                assert_eq!(
                    count.count(),
                    usize::from(other == goal),
                    "{area:?} to {goal:?}, looking at {other:?}"
                );
            }
        }
    }

    /// Each area is lent once, and each slot in reach is a cell of its own.
    #[test]
    fn slots_name_distinct_cells() {
        // The upper half, backpack, hotbar, off-hand, basket and clothes, then the bag.
        let expected = [54, 54 + 12, 72, 72 + 12];
        for (mut bench, expected) in Bench::all().zip(expected) {
            let mut menu = bench.menu();
            let lent = menu.cells().map(|(area, slots)| (area, slots.len()));
            assert_eq!(BTreeSet::from(lent.map(|it| it.0)).len(), Area::STORED);
            let mut cells = BTreeSet::new();
            for (area, count) in lent {
                let Some(name) = area.rule().slot else {
                    assert_eq!(area, Area::Cursor);
                    continue;
                };
                for index in 0..count as u8 {
                    let slot = name(index);
                    assert_eq!(slot.place(), (area, index));
                    let cell = menu.cell(slot).expect("cell in reach");
                    assert!(cells.insert(ptr::from_ref(cell)), "{slot:?}");
                }
            }
            assert_eq!(cells.len(), expected);
        }
    }

    /// Collecting, closing and quick moves neither lose nor duplicate a stack.
    #[test]
    fn every_area_conserves_its_items() {
        for mut bench in Bench::all() {
            let empty = (bench.inventory.clone(), bench.chest);
            for area in bench.menu().cells().map(|(area, _)| area) {
                // Without any room, the stacks stay or get thrown.
                for full in [false, true] {
                    let actions =
                        [InventoryAction::Collect, InventoryAction::Close];
                    for action in actions {
                        (bench.inventory, bench.chest) = empty.clone();
                        bench.fill(area, full);
                        bench.conserve(&action);
                    }
                    if let Some(name) = area.rule().slot {
                        (bench.inventory, bench.chest) = empty.clone();
                        bench.fill(area, full);
                        bench.send(area, name, full);
                    }
                }
            }
        }
    }
}
