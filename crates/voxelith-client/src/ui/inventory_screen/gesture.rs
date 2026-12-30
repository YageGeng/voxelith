//! Turn clicks and drags over an open container into inventory actions.
//!
//! The state machine only reads the predicted cells. Its caller sends the actions, so every
//! gesture shares prediction and server validation with single clicks.
use std::time::Duration;

use typed_builder::TypedBuilder;
use voxelith_core::{
    ClickButton, Content, InventoryAction, ItemId, ItemStack, SlotRef,
    TradeSide,
};

use crate::{ClientInventory, inventory::Actions};

/// What lies under the pointer when a button changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pointed {
    Cell(SlotRef),
    Creative(ItemId),
    /// A shape for the open blank.
    Shape(ItemId),
    /// A line in the list of a trader.
    Offer(TradeSide, ItemId),
    /// The panel around its slots, where clicks do nothing.
    Frame,
    /// Beyond the panel, where a click throws the carried stack.
    Outside,
}

impl Pointed {
    /// Creative entries take presses only, so drags pass over them.
    pub(super) fn cell(self) -> Option<SlotRef> {
        match self {
            Self::Cell(slot) => Some(slot),
            _ => None,
        }
    }
}

/// The predicted contents that decide what a gesture may touch.
pub(super) struct Cells<'a> {
    player: &'a ClientInventory,
    content: &'a Content,
}

impl<'a> From<&'a Actions<'_>> for Cells<'a> {
    /// Look at the state after every action sent so far.
    fn from(actions: &'a Actions<'_>) -> Self {
        Self {
            player: &actions.player,
            content: &actions.content.0,
        }
    }
}

impl Cells<'_> {
    /// Read one cell.
    fn stack(&self, slot: SlotRef) -> Option<ItemStack> {
        self.player.stack(slot, self.content)
    }

    /// Read the carried stack.
    fn held(&self) -> Option<ItemStack> {
        self.player.inventory.cursor
    }

    /// Report whether carried items can go into this cell without an exchange.
    fn accepts(&self, slot: SlotRef) -> bool {
        slot != SlotRef::CraftOutput
            && self.held().is_some_and(|held| {
                self.stack(slot).is_none_or(|s| s.compatible(&held))
            })
    }

    /// With a stack in hand, sweeps touch only its own kind.
    fn sweeps(&self, slot: SlotRef) -> bool {
        self.held().is_none_or(|held| {
            self.stack(slot).is_some_and(|s| s.compatible(&held))
        })
    }
}

/// What the held button does to the cells it enters.
#[derive(Debug, Default, PartialEq, Eq)]
enum Gesture {
    #[default]
    Idle,
    /// Left with an empty hand gathers onto the picked stack. With Shift, whole stacks move away.
    Sweep { quick: bool },
    /// Left while carrying: split over the painted cells on release.
    Spread {
        origin: Pointed,
        slots: Vec<SlotRef>,
    },
    /// Right while carrying: one item per cell. A release that never left is a click.
    Drip { origin: Pointed, left: bool },
}

/// A press that a second one on the same cell turns into a double click.
#[derive(Clone, Copy, Debug, PartialEq, Eq, TypedBuilder)]
struct Press {
    slot: SlotRef,
    button: ClickButton,
    at: Duration,
    /// The item sent away by a Shift click, whose siblings follow on the second press.
    #[builder(default)]
    moved: Option<ItemId>,
    /// The carried stack went into an empty cell, and the second press takes it back.
    #[builder(default)]
    placed: bool,
}

#[derive(Debug, Default)]
pub(super) struct MenuMouse {
    gesture: Gesture,
    over: Option<SlotRef>,
    last: Option<Press>,
}

impl MenuMouse {
    const DOUBLE_CLICK: Duration = Duration::from_millis(250);

    /// Report whether pointer motion matters at the moment.
    pub(super) fn is_idle(&self) -> bool {
        self.gesture == Gesture::Idle
    }

    /// Drop the held gesture without acting, as when the window loses focus.
    pub(super) fn cancel(&mut self) {
        *self = Self::default();
    }

    /// Expose the cells a release would split over, to preview their counts.
    pub(super) fn painted(&self) -> Option<&[SlotRef]> {
        match &self.gesture {
            Gesture::Spread { slots, .. } if slots.len() > 1 => Some(slots),
            _ => None,
        }
    }

    /// Start a gesture and return what the press itself does.
    ///
    /// Stacks are picked up at once, while putting them down waits for the release.
    pub(super) fn press(
        &mut self,
        cells: &Cells<'_>,
        button: ClickButton,
        pointed: Pointed,
        quick: bool,
        at: Duration,
    ) -> Vec<InventoryAction> {
        if let Pointed::Creative(item) = pointed {
            return vec![InventoryAction::CreativePick(item)];
        }
        let carrying = cells.held().is_some();
        self.gesture = match (button, carrying) {
            // Beyond the panel Shift changes nothing about a throw.
            (ClickButton::Left, true)
                if !quick || pointed == Pointed::Outside =>
            {
                Gesture::Spread {
                    origin: pointed,
                    slots: Vec::new(),
                }
            },
            (ClickButton::Left, _) => Gesture::Sweep { quick },
            (ClickButton::Right, true) => Gesture::Drip {
                origin: pointed,
                left: false,
            },
            (ClickButton::Right, false) => Gesture::Idle,
        };
        self.over = pointed.cell();
        let repeat = self.last.take().filter(|last| {
            Some(last.slot) == self.over
                && last.button == button
                && at.saturating_sub(last.at) < Self::DOUBLE_CLICK
        });
        let Some(slot) = self.over else {
            return Vec::new();
        };
        let stack = cells.stack(slot);
        let mut press =
            Press::builder().slot(slot).button(button).at(at).build();
        let click = |shift| InventoryAction::Click {
            slot,
            button,
            shift,
        };
        let actions = if button == ClickButton::Left && quick {
            if let Some(item) = repeat.and_then(|last| last.moved) {
                return vec![InventoryAction::QuickMoveAll { slot, item }];
            }
            if !cells.sweeps(slot) {
                return Vec::new();
            }
            // Repeated clicks on the output keep crafting instead.
            press.moved = stack
                .filter(|_| slot != SlotRef::CraftOutput)
                .map(|stack| stack.item);
            vec![click(true)]
        } else if !carrying {
            if repeat.is_some_and(|last| last.placed) {
                self.gesture = Gesture::Idle;
                return vec![click(false), InventoryAction::Collect];
            }
            vec![click(false)]
        } else {
            let empty = stack.is_none() && slot != SlotRef::CraftOutput;
            if button == ClickButton::Left {
                if empty && repeat.is_some() {
                    self.gesture = Gesture::Idle;
                    return vec![InventoryAction::Collect];
                }
                press.placed = empty;
                self.paint(cells, slot);
            }
            Vec::new()
        };
        self.last = Some(press);
        actions
    }

    /// Finish the gesture. One that never dragged is a plain click.
    pub(super) fn release(
        &mut self,
        pointed: Pointed,
    ) -> Option<InventoryAction> {
        let (origin, clicked, button) = match std::mem::take(&mut self.gesture)
        {
            Gesture::Spread { slots, .. } if slots.len() > 1 => {
                return Some(InventoryAction::Spread(slots));
            },
            Gesture::Spread { origin, slots } => {
                let painted = slots.first().copied().map(Pointed::Cell);
                (origin, painted.unwrap_or(pointed), ClickButton::Left)
            },
            Gesture::Drip {
                origin,
                left: false,
            } => {
                let cell = origin.cell().map(Pointed::Cell);
                (origin, cell.unwrap_or(pointed), ClickButton::Right)
            },
            _ => return None,
        };
        match clicked {
            Pointed::Cell(slot) => Some(InventoryAction::Click {
                slot,
                button,
                shift: false,
            }),
            // Only a click that also began beyond the panel may throw.
            Pointed::Outside if origin == Pointed::Outside => {
                Some(InventoryAction::DropCursor {
                    all: button == ClickButton::Left,
                })
            },
            _ => None,
        }
    }

    /// Act once on each cell the held button enters, and again when it comes back.
    pub(super) fn moved(
        &mut self,
        cells: &Cells<'_>,
        slot: Option<SlotRef>,
    ) -> Vec<InventoryAction> {
        if slot == self.over || self.is_idle() {
            return Vec::new();
        }
        self.over = slot;
        // A drag is not the first half of a double click.
        self.last = None;
        match &mut self.gesture {
            Gesture::Idle => Vec::new(),
            Gesture::Spread { .. } => {
                if let Some(slot) = slot {
                    self.paint(cells, slot);
                }
                Vec::new()
            },
            Gesture::Drip { origin, left } => {
                let first = origin.cell().filter(|_| !*left);
                *left = true;
                first
                    .into_iter()
                    .chain(slot)
                    .filter(|slot| cells.accepts(*slot))
                    .map(InventoryAction::Drip)
                    .collect()
            },
            Gesture::Sweep { quick } => slot
                .filter(|slot| {
                    cells.stack(*slot).is_some()
                        && cells.sweeps(*slot)
                        && (*quick || cells.held().is_some())
                })
                .map(|slot| {
                    if *quick {
                        InventoryAction::Click {
                            slot,
                            button: ClickButton::Left,
                            shift: true,
                        }
                    } else {
                        InventoryAction::Gather(slot)
                    }
                })
                .into_iter()
                .collect(),
        }
    }

    /// Record a new cell that can take a share, up to one cell per carried item.
    fn paint(&mut self, cells: &Cells<'_>, slot: SlotRef) {
        if let Gesture::Spread { slots, .. } = &mut self.gesture
            && cells.accepts(slot)
            && cells.held().is_some_and(|h| slots.len() < h.count.into())
            && !slots.contains(&slot)
        {
            slots.push(slot);
        }
    }
}
