//! Choose one hand and dispatch one action for each right click.
use bevy::math::IVec3;
use voxelith_core::{
    Angling, BlockDef, BlockId, BlockPos, BlockRegistry, BlockRole, Content,
    DomeStop, Face, HeldSlot, Individual, InventoryAction, KilnAction, Lighter,
    MasonryFlaw, PileAction, PitTop, Pot, PowerPart, RayHit, RetortStop,
    UseAction,
};
use voxelith_protocol::{FirePit, Interact, LineRequest, Pat, PlayerPose};

use super::{Aim, Interaction, Pointer, UseProgress, held_use::UsePress};
use crate::{
    chunks::TerrainQuery,
    input::{Action, Key},
    ui::OpenScreen,
};

/// The one effect of a new right click, decided before anything is sent.
pub(super) enum RightClick {
    Interact(Interact),
    // Ignition, eating, butchering, aiming and washing continue until the button or the stack
    // changes.
    Hold(HeldSlot, UseAction),
    // Resolve the adjacent cell only after committing to a hand.
    Place {
        hit: RayHit,
        slot: HeldSlot,
    },
    OpenChest(BlockPos),
    /// Stroke the animal right ahead, or lift it. Or else take its bell.
    Pat {
        bell: bool,
    },
    /// Throw the line of the rod in the main hand, or pull it in.
    Cast,
    Reel,
    /// Ask for the shapes of a blank or the text of a sign.
    Open(BlockPos),
    /// Lay metal on an anvil, and ask for its shapes as soon as it is there.
    Forge(Interact),
    /// Point the pushes of the hammer another way.
    Turn,
}

/// What one candidate makes of a right click.
pub(super) enum Verdict {
    /// Do this, and ask nobody else.
    Act(RightClick),
    /// End the click without any effect, also for the other hand. Some reasons are worth a
    /// remark, which goes by its text key.
    Stop(Option<&'static str>),
    /// Leave the click to the next candidate.
    Pass,
}

impl From<Option<RightClick>> for Verdict {
    /// Whoever finds nothing to do leaves the click to the next one.
    fn from(action: Option<RightClick>) -> Self {
        action.map_or(Self::Pass, Self::Act)
    }
}

impl Verdict {
    /// Ask the next candidate, unless this one has settled the click.
    fn or_else(self, next: impl FnOnce() -> Self) -> Self {
        match self {
            Self::Pass => next(),
            settled => settled,
        }
    }

    /// Ask one hand after the other, until one of them settles the click.
    fn of_hands(
        hands: impl IntoIterator<Item = HeldSlot>,
        ask: impl Fn(HeldSlot) -> Self,
    ) -> Self {
        hands
            .into_iter()
            .fold(Self::Pass, |verdict, slot| verdict.or_else(|| ask(slot)))
    }
}

/// The land under the crosshair at the moment of a click.
pub(super) struct Glance<'a, 'w> {
    hit: Option<RayHit>,
    pub(super) pose: &'a PlayerPose,
    pub(super) terrain: &'a TerrainQuery<'w>,
}

impl Glance<'_, '_> {
    /// Find the water that an empty pot reaches.
    fn water(&self) -> Option<BlockPos> {
        Pointer::water(self.pose, self.terrain)
    }

    /// Find the rope on which the player hangs, if another part of it is in the hand. That
    /// one goes to its end, wherever the player looks.
    fn own_rope(
        &self,
        block: BlockId,
        blocks: &BlockRegistry,
    ) -> Option<RayHit> {
        blocks.def(block).filter(|def| def.is_rope())?;
        // A body that hangs between two cells touches three of them.
        let feet = BlockPos::from(self.pose.position);
        let height = self.pose.bounds().max.y;
        let mut body = (0..)
            .map(|y| BlockPos(feet.0 + IVec3::Y * y))
            .take_while(|cell| f64::from(cell.0.y) < height);
        let part = body.find(|&pos| {
            let part = self.terrain.target(pos);
            part.is_some_and(|it| blocks.kind(it) == blocks.kind(block))
        });
        let face = Face::Down;
        part.map(|pos| RayHit { pos, face })
    }

    /// Tell whether a line falls into open water, by the rule of the server.
    fn is_fishable(&self, blocks: &BlockRegistry) -> bool {
        let sight = self.pose.ray(self.pose.look());
        let block = |at| Some(self.terrain.cell(at)?.block);
        Angling::aim(sight, blocks, block).is_some()
    }
}

impl Interaction<'_, '_> {
    /// Settle a click. This is the only place that knows who comes before whom: the line in
    /// the water, an animal, what the block does for any hand, and then each hand in turn
    /// with the block, with water, with a block of its own, and with what it does anywhere.
    fn decide(&self, glance: &Glance<'_, '_>, using: Action) -> Verdict {
        // Shift-use bypasses chests, doors, beds and signs, not a harvest or a fire pit.
        let plain = using != Action::UseItem;
        // An animal hides the block and the water behind it, also where no arm reaches it.
        let hidden = matches!(*self.target.aim, Aim::Animal { .. });
        let land = glance;
        let glance = (!hidden).then_some(glance);
        self.reel()
            .or_else(|| self.tend(plain))
            .or_else(|| self.use_target(plain, land.terrain))
            .or_else(|| {
                Verdict::of_hands(self.player.inventory.hands(), |slot| {
                    self.use_block(slot)
                        .or_else(|| self.scoop(slot, glance))
                        .or_else(|| self.quench(slot, glance))
                        .or_else(|| self.put_down(slot, glance))
                        .or_else(|| self.angle(slot, glance))
                        .or_else(|| self.wash(slot, land))
                        .or_else(|| self.use_anywhere(slot))
                })
            })
    }

    /// Pull in the line. Whoever waits for a bite cannot look for a free spot to click on
    /// first.
    fn reel(&self) -> Verdict {
        let items = &self.target.content.0.items;
        let rod = self.player.inventory.rod(items);
        let out = self.line.0.is_some() && rod.is_some();
        out.then_some(RightClick::Reel).into()
    }

    /// Work on the animal right ahead with either hand, or stroke it with both. Shift-use
    /// takes the bell off its neck instead.
    fn tend(&self, plain: bool) -> Verdict {
        let Some(animal) = self.target.aim.sighted() else {
            return Verdict::Pass;
        };
        let inventory = &self.player.inventory;
        let tame = animal
            .care
            .is_some_and(|care| care.generation >= Individual::STROKED);
        let bell = !plain && animal.care.is_some_and(|care| care.bell);
        let free = !animal.dead && inventory.is_empty_handed();
        Verdict::of_hands(inventory.hands(), |slot| self.handle(slot).into())
            .or_else(|| {
                let pat = RightClick::Pat { bell };
                (free && (bell || tame)).then_some(pat).into()
            })
    }

    /// Do what the aimed block is there for, whatever the hands hold.
    fn use_target(&self, plain: bool, terrain: &TerrainQuery<'_>) -> Verdict {
        let inventory = &self.player.inventory;
        let main = inventory.main_hand();
        // These need no item, so an empty main hand can do them as well.
        let interact = |pos| Verdict::Act(self.interact(pos, main));
        // No wildcard here, so that a new kind of target has to choose.
        match *self.target.aim {
            Aim::Ripe(pos)
            | Aim::Wild {
                pos, ripe: true, ..
            } => interact(pos),
            // Aiming at the soil itself still waters what is ripe already.
            Aim::Field {
                pos, soil, above, ..
            } if pos != soil
                && self.target.role(above.occupant()) == BlockRole::Harvest =>
            {
                interact(pos)
            },
            Aim::Fixture(pos) if plain => interact(pos),
            // Nobody puts anything down on a trader.
            Aim::Trader { pos, .. } => interact(pos),
            // It takes both hands to lift the animal out. The label tells as much.
            Aim::Trap { pos, .. } if plain => {
                if inventory.is_empty_handed() {
                    interact(pos)
                } else {
                    Verdict::Stop(None)
                }
            },
            Aim::Container { pos, .. } if plain => {
                Verdict::Act(RightClick::OpenChest(pos))
            },
            Aim::Sign { pos, .. } if plain => {
                Verdict::Act(RightClick::Open(pos))
            },
            // Fuel, fire and bowls go to the pit first. Anything else opens the pot.
            Aim::Pit {
                pos,
                replica:
                    Some(FirePit {
                        top: Some(PitTop::Pot(pot)),
                        ..
                    }),
                ..
            } if plain => {
                let empty = |slot| inventory.held(slot).is_none();
                // There is nothing to arrange in what boils down or has done so.
                let closed = matches!(pot, Pot::Brine { .. } | Pot::Dry(_));
                let takes = matches!(pot, Pot::Dry(_)) && empty(main);
                let hands = inventory.hands().into_iter();
                let hands =
                    hands.filter(|&slot| !empty(slot) || takes && slot == main);
                Verdict::of_hands(hands, |slot| self.use_pit(slot)).or_else(
                    || {
                        if closed {
                            Verdict::Stop(None)
                        } else {
                            Verdict::Act(RightClick::OpenChest(pos))
                        }
                    },
                )
            },
            // A blank keeps the click to itself even when its shape is settled.
            Aim::Blank { pos, live } if plain => {
                if live.is_open(&self.target.content.0) {
                    Verdict::Act(RightClick::Open(pos))
                } else {
                    Verdict::Stop(None)
                }
            },
            Aim::Anvil { pos, block, stack } if plain => {
                self.use_anvil(pos, block, stack)
            },
            // Sneaking is for the lid, which only an empty hand touches.
            Aim::Barrel { .. } => {
                Verdict::of_hands(inventory.hands(), |slot| {
                    self.use_barrel(slot, !plain)
                })
            },
            // Sneaking opens the casket before its time.
            Aim::Retort { .. } => {
                Verdict::of_hands(inventory.hands(), |slot| {
                    self.use_retort(slot, !plain)
                })
            },
            Aim::Dome { .. } => {
                Verdict::of_hands(inventory.hands(), |slot| self.use_dome(slot))
            },
            Aim::Bellows { pos, flaw, .. } if plain => match flaw {
                None => interact(pos),
                Some(reason) => Verdict::Stop(Some(reason)),
            },
            Aim::Lever(pos) if plain => {
                // A gear only slides into another one while both of them rest.
                let turns = self.target.train.at(pos);
                if turns.is_some_and(|it| it.rpm >= PowerPart::SHIFT) {
                    Verdict::Stop(Some("power.turning"))
                } else {
                    interact(pos)
                }
            },
            Aim::Pulley(pos) if plain => {
                Verdict::of_hands(inventory.hands(), |slot| {
                    self.use_pulley(pos, slot, terrain)
                })
            },
            Aim::Other
            | Aim::Lever(_)
            | Aim::Pulley(_)
            | Aim::Anvil { .. }
            | Aim::Bellows { .. }
            | Aim::Wild { .. }
            | Aim::Field { .. }
            | Aim::Fixture(_)
            | Aim::Trap { .. }
            | Aim::Container { .. }
            | Aim::Sign { .. }
            | Aim::Pit { .. }
            | Aim::Blank { .. }
            | Aim::Kiln { .. }
            | Aim::Pile { .. }
            | Aim::Mould { .. }
            | Aim::Station { .. }
            | Aim::Pot { .. }
            | Aim::Workable { .. }
            | Aim::Cutting { .. }
            | Aim::Hive { .. }
            | Aim::Column(_)
            | Aim::Rope(_)
            | Aim::Shaft(_)
            | Aim::Animal { .. } => Verdict::Pass,
        }
    }

    /// Cut up, tie or milk the aimed animal if this hand has something for it.
    fn handle(&self, slot: HeldSlot) -> Option<RightClick> {
        let content = &self.target.content.0;
        let held = self.player.inventory.held(slot)?;
        let action = UseAction::handling(held, content)?;
        let species = self.target.aim.sighted()?.species;
        let def = content.animals.def(species)?;
        if !def.takes(action) {
            return None;
        }
        self.target.aim.subject(action)?;
        Some(RightClick::Hold(slot, action))
    }

    /// Name a block to the server together with whatever this hand holds.
    pub(super) fn request(&self, pos: BlockPos, slot: HeldSlot) -> Interact {
        let held = self.player.inventory.held(slot);
        Interact::builder()
            .pos(pos)
            .slot(slot)
            .expected_item(held.map(|stack| stack.item))
            .build()
    }

    /// Ask the server to do something to a block with whatever this hand holds.
    pub(super) fn interact(&self, pos: BlockPos, slot: HeldSlot) -> RightClick {
        RightClick::Interact(self.request(pos, slot))
    }

    /// Begin to drill a fire in whatever hearth, pile or kiln is under the crosshair.
    fn drill(&self, slot: HeldSlot) -> Verdict {
        let lit = self.target.lighter(self.player.inventory.held(slot));
        let Some((pos, Lighter::Drill(drill))) = lit else {
            return Verdict::Pass;
        };
        Verdict::Act(RightClick::Hold(slot, UseAction::Ignite { pos, drill }))
    }

    /// Tend the aimed pit with this hand, if its stack is good for anything there.
    fn use_pit(&self, slot: HeldSlot) -> Verdict {
        self.drill(slot).or_else(|| self.tend_pit(slot))
    }

    /// Do at once what this hand is good for at the aimed pit.
    fn tend_pit(&self, slot: HeldSlot) -> Verdict {
        let stack = self.player.inventory.held(slot);
        let tongs = self
            .player
            .inventory
            .has_tongs(&self.target.content.0.items);
        if let Some((pos, action)) = self.target.forge_action(stack, tongs) {
            return match action {
                Ok(_) => Verdict::Act(self.interact(pos, slot)),
                Err(stop) => Verdict::Stop(Some(stop.key())),
            };
        }
        if let Some((pos, action)) = self.target.bloomery_action(stack, tongs) {
            return match action {
                Ok(_) => Verdict::Act(self.interact(pos, slot)),
                Err(stop) => Verdict::Stop(Some(stop.key())),
            };
        }
        // A withdrawal explicitly names the empty hand used for this click.
        let action = self.target.pit_action(stack);
        action.map(|(pos, _)| self.interact(pos, slot)).into()
    }

    /// Pour, draw, soak or handle the lid at the aimed barrel, if this hand is good for that.
    fn use_barrel(&self, slot: HeldSlot, careful: bool) -> Verdict {
        let held = self.player.inventory.held(slot);
        if slot == HeldSlot::Offhand && held.is_none() {
            return Verdict::Pass;
        }
        match self.target.barrel_action(held, careful) {
            None => Verdict::Pass,
            Some((pos, Ok(_))) => Verdict::Act(self.interact(pos, slot)),
            Some((_, Err(stop))) => Verdict::Stop(Some(stop.key())),
        }
    }

    /// Stoke, light, load or empty the aimed furnace for steel, if this hand is good for that.
    fn use_retort(&self, slot: HeldSlot, careful: bool) -> Verdict {
        let inventory = &self.player.inventory;
        let held = inventory.held(slot);
        if slot == HeldSlot::Offhand && held.is_none() {
            return Verdict::Pass;
        }
        self.drill(slot).or_else(|| {
            let tongs = inventory.has_tongs(&self.target.content.0.items);
            match self.target.retort_action(held, (tongs, careful)) {
                None => Verdict::Pass,
                Some((pos, Ok(_))) => Verdict::Act(self.interact(pos, slot)),
                // The label tells which brick is missing and where, as no notice can.
                Some((_, Err(RetortStop::Flaw(MasonryFlaw::Wall(_))))) => {
                    Verdict::Stop(None)
                },
                Some((_, Err(stop))) => Verdict::Stop(Some(stop.key())),
            }
        })
    }

    /// Stoke or light the hearth of the aimed kiln, if this hand is good for that.
    fn use_dome(&self, slot: HeldSlot) -> Verdict {
        self.drill(slot).or_else(|| {
            let held = self.player.inventory.held(slot);
            match self.target.dome_action(held) {
                None => Verdict::Pass,
                Some((pos, Ok(_))) => Verdict::Act(self.interact(pos, slot)),
                // The label tells which brick is missing and where, as no notice can.
                Some((_, Err(DomeStop::Flaw(MasonryFlaw::Wall(_))))) => {
                    Verdict::Stop(None)
                },
                Some((_, Err(stop))) => Verdict::Stop(Some(stop.key())),
            }
        })
    }

    /// Dip glowing steel into the water under the crosshair, or tell why that does nothing.
    fn quench(
        &self,
        slot: HeldSlot,
        glance: Option<&Glance<'_, '_>>,
    ) -> Verdict {
        let held = self.player.inventory.held(slot);
        let Some(dip) = held.and_then(|stack| self.target.quench(stack)) else {
            return Verdict::Pass;
        };
        match glance.and_then(Glance::water) {
            None => Verdict::Pass,
            Some(pos) => match dip {
                Ok(_) => Verdict::Act(self.interact(pos, slot)),
                Err(stop) => Verdict::Stop(Some(stop.key())),
            },
        }
    }

    /// Hang a strap around the aimed pulley, or take one down.
    fn use_pulley(
        &self,
        pos: BlockPos,
        slot: HeldSlot,
        terrain: &TerrainQuery<'_>,
    ) -> Verdict {
        let held = self.player.inventory.held(slot);
        if slot == HeldSlot::Offhand && held.is_none() {
            return Verdict::Pass;
        }
        match self.target.strap_action(held, pos, terrain) {
            None => Verdict::Pass,
            Some(Ok(_)) => Verdict::Act(self.interact(pos, slot)),
            Some(Err(stop)) => Verdict::Stop(Some(stop.key())),
        }
    }

    /// Do to the aimed block what this hand is good for there, or leave the hand to its
    /// other uses.
    fn use_block(&self, slot: HeldSlot) -> Verdict {
        let stack = self.player.inventory.held(slot);
        // Only an empty main hand may take food from a rack.
        if slot == HeldSlot::Offhand && stack.is_none() {
            return Verdict::Pass;
        }
        let Content { items, blocks, .. } = &*self.target.content.0;
        // Tools change farmland and other ground alike, unlike the plant above it.
        let work = |pos, block, above| {
            let tool = stack?.usable_tool(items)?;
            blocks.worked(block, tool, above)?;
            Some(self.interact(pos, slot))
        };
        match *self.target.aim {
            Aim::Pit { .. } => self.use_pit(slot),
            Aim::Kiln { .. } => self.drill(slot).or_else(|| {
                match self.target.kiln_action(stack) {
                    None => Verdict::Pass,
                    Some((
                        pos,
                        KilnAction::Cover(_) | KilnAction::Light(_),
                    )) => Verdict::Act(self.interact(pos, slot)),
                    // Three logs must not land on the kiln as a block.
                    Some((_, KilnAction::TooFew)) => Verdict::Stop(None),
                }
            }),
            Aim::Pile { .. } => self.drill(slot).or_else(|| {
                match self.target.pile_action(stack) {
                    None => Verdict::Pass,
                    Some((pos, PileAction::Add(_) | PileAction::Light(_))) => {
                        Verdict::Act(self.interact(pos, slot))
                    },
                    Some((_, PileAction::TooFew)) => {
                        Verdict::Stop(Some("pile.too_few"))
                    },
                }
            }),
            Aim::Mould { .. } => {
                let inventory = &self.player.inventory;
                match self.target.pouring(slot, inventory) {
                    Some(Ok(pos)) => {
                        let Some(&crucible) = stack else {
                            return Verdict::Pass;
                        };
                        let pour = UseAction::Pour { pos, crucible };
                        Verdict::Act(RightClick::Hold(slot, pour))
                    },
                    Some(Err(stop)) => Verdict::Stop(Some(stop.key())),
                    // Only an empty hand takes the piece out.
                    None if stack.is_none() => {
                        let ready = self.target.finished();
                        ready.map(|pos| self.interact(pos, slot)).into()
                    },
                    None => Verdict::Pass,
                }
            },
            Aim::Station { .. } => {
                let Some((pos, process)) = self.target.process(stack) else {
                    return Verdict::Pass;
                };
                let bags = &self.player.inventory;
                let other = bags.held(bags.other_hand(slot));
                match stack {
                    None => Verdict::Act(self.interact(pos, slot)),
                    Some(_) if !process.is_wielded(other, items) => {
                        Verdict::Stop(Some("station.tool"))
                    },
                    Some(stack)
                        if process.is_fed_by(Some(stack))
                            && !self.target.catches(pos, (process, stack)) =>
                    {
                        Verdict::Stop(Some("press.tub"))
                    },
                    Some(stack) if process.is_fed_by(Some(stack)) => {
                        let hold = process.hold(pos, stack.item);
                        Verdict::Act(RightClick::Hold(slot, hold))
                    },
                    Some(_) => Verdict::Stop(Some("station.too_little")),
                }
            },
            Aim::Field {
                pos,
                soil,
                block,
                above,
                watered,
            } => {
                let liquids = &self.target.content.0.liquids;
                let spreads = stack.is_some_and(|stack| {
                    let full = liquids.full(stack.item);
                    items
                        .def(stack.item)
                        .is_some_and(|def| def.fertilizer.is_some())
                        || full.is_some_and(|full| full.waters)
                });
                if spreads && watered {
                    return Verdict::Act(self.interact(pos, slot));
                }
                // Farmland is still something to work on.
                (pos == soil)
                    .then(|| work(pos, block, above))
                    .flatten()
                    .into()
            },
            Aim::Workable { pos, block, above } => {
                work(pos, block, above).into()
            },
            Aim::Pot { pos, cell } => {
                let plant = stack
                    .and_then(|stack| items.def(stack.item)?.block)
                    .filter(|&plant| {
                        blocks.def(plant).is_some_and(BlockDef::is_potted)
                    });
                match plant {
                    None => Verdict::Pass,
                    Some(plant) if blocks.planted(cell, plant).is_some() => {
                        Verdict::Act(self.interact(pos, slot))
                    },
                    // A second plant must not end up beside the pot that is already taken.
                    Some(_) => Verdict::Stop(None),
                }
            },
            // Shift-use gets here with what else a click would have opened.
            Aim::Other
            | Aim::Ripe(_)
            | Aim::Wild { .. }
            | Aim::Fixture(_)
            | Aim::Trap { .. }
            | Aim::Container { .. }
            | Aim::Sign { .. }
            | Aim::Trader { .. }
            | Aim::Blank { .. }
            | Aim::Anvil { .. }
            | Aim::Bellows { .. }
            | Aim::Barrel { .. }
            | Aim::Retort { .. }
            | Aim::Dome { .. }
            | Aim::Cutting { .. }
            | Aim::Hive { .. }
            | Aim::Column(_)
            | Aim::Rope(_)
            | Aim::Shaft(_)
            | Aim::Lever(_)
            | Aim::Pulley(_)
            | Aim::Animal { .. } => Verdict::Pass,
        }
    }

    /// Fill an empty pot or bucket with the water under the crosshair. The server tells fresh water
    /// from the sea.
    fn scoop(
        &self,
        slot: HeldSlot,
        glance: Option<&Glance<'_, '_>>,
    ) -> Verdict {
        let held = self.player.inventory.held(slot);
        let liquids = &self.target.content.0.liquids;
        let fills = held.is_some_and(|stack| liquids.is_dipped(stack.item));
        let water = glance.filter(|_| fills).and_then(Glance::water);
        water.map(|pos| self.interact(pos, slot)).into()
    }

    /// Put a block down on whatever is under the crosshair.
    fn put_down(
        &self,
        slot: HeldSlot,
        glance: Option<&Glance<'_, '_>>,
    ) -> Verdict {
        let blocks = &self.target.content.0.blocks;
        let held = self.player.inventory.held(slot);
        let content = &self.target.content.0;
        let block = held.and_then(|stack| content.lays(stack));
        let logs = self.target.firewood();
        if block.is_none()
            && glance.is_some_and(|glance| glance.hit.is_some())
            && held.is_some_and(|stack| Some(stack.item) == logs)
        {
            return Verdict::Stop(Some("pile.too_few"));
        }
        let block = block.map(|(block, _)| block);
        let hit = glance.zip(block).and_then(|(glance, block)| {
            glance.own_rope(block, blocks).or(glance.hit)
        });
        hit.map(|hit| RightClick::Place { hit, slot }).into()
    }

    /// Throw the line of a rod in the main hand, and keep the bait in the other one.
    fn angle(
        &self,
        slot: HeldSlot,
        glance: Option<&Glance<'_, '_>>,
    ) -> Verdict {
        let inventory = &self.player.inventory;
        let Content { items, blocks, .. } = &*self.target.content.0;
        if inventory.rod(items).is_none() {
            return Verdict::Pass;
        }
        if slot != HeldSlot::Offhand {
            let open = glance.is_some_and(|glance| glance.is_fishable(blocks));
            return open.then_some(RightClick::Cast).into();
        }
        // Whoever misses the water does not mean to eat the bait.
        if inventory.bait(items).is_some() {
            Verdict::Stop(None)
        } else {
            Verdict::Pass
        }
    }

    /// Wash the pan in the main hand, wherever the player looks. The other hand only takes
    /// part with what goes into the pan.
    fn wash(&self, slot: HeldSlot, land: &Glance<'_, '_>) -> Verdict {
        let content = &self.target.content.0;
        let inventory = &self.player.inventory;
        let main = inventory.main_hand();
        let pan = inventory.held(main).filter(|_| slot == main);
        let action =
            pan.and_then(|pan| UseAction::bare(pan, self.can_eat(), content));
        let Some(action @ UseAction::Pan { pan, .. }) = action else {
            return Verdict::Pass;
        };
        if land.terrain.can_pan(land.pose) {
            return if inventory.feeds(action, &content.items) {
                Verdict::Act(RightClick::Hold(slot, action))
            } else {
                Verdict::Stop(Some("pan.empty"))
            };
        }
        // A torch in the other hand still goes onto the wall, but nobody who misses the water
        // means to put the sand down.
        let other = inventory.offhand.filter(|other| {
            let pan = content.items.pan(pan.item);
            pan.is_none_or(|(_, pan)| pan.filled(other.item).is_none())
        });
        if other.is_some() {
            Verdict::Pass
        } else {
            Verdict::Stop(Some("pan.dry"))
        }
    }

    /// Eat, throw or shoot, which needs no block.
    fn use_anywhere(&self, slot: HeldSlot) -> Verdict {
        let content = &self.target.content.0;
        let inventory = &self.player.inventory;
        let action = inventory
            .held(slot)
            .and_then(|stack| UseAction::bare(stack, self.can_eat(), content))
            // Any animal in reach has had its turn, and so has a pan in the main hand.
            .filter(|action| {
                !action.needs_animal()
                    && !matches!(action, UseAction::Pan { .. })
            });
        match action {
            None => Verdict::Pass,
            Some(action) if inventory.feeds(action, &content.items) => {
                Verdict::Act(RightClick::Hold(slot, action))
            },
            // The server draws no empty string either.
            Some(_) => Verdict::Stop(Some("bow.no_arrows")),
        }
    }

    /// Send the decision and predict only a reachable placement.
    pub(super) fn right_click(
        &mut self,
        hit: Option<RayHit>,
        pose: &PlayerPose,
        terrain: &TerrainQuery<'_>,
        using: Action,
        held: Option<Key>,
    ) {
        let glance = Glance { hit, pose, terrain };
        let action = match self.decide(&glance, using) {
            Verdict::Act(action) => action,
            Verdict::Stop(Some(reason)) => return self.notice.say(reason),
            Verdict::Stop(None) | Verdict::Pass => return,
        };
        match action {
            RightClick::Interact(mut request) => {
                request.careful = using == Action::UseItem;
                self.requests.interactions.write(request);
            },
            RightClick::OpenChest(pos) => {
                // The screen waits for the snapshot that carries the contents.
                let request = self.player.act(
                    InventoryAction::OpenChest(pos),
                    &self.target.content.0,
                );
                self.requests.inventory.write(request);
            },
            RightClick::Cast => {
                let bags = &self.player.inventory;
                let items = &self.target.content.0.items;
                let Some(&rod) = bags.rod(items) else {
                    return;
                };
                let cast = LineRequest::Cast {
                    yaw: pose.yaw,
                    pitch: pose.pitch,
                    slot: bags.main_hand(),
                    rod,
                    bait: bags.bait(items),
                };
                self.requests.lines.write(cast);
            },
            RightClick::Reel => {
                self.requests.lines.write(LineRequest::Reel);
            },
            RightClick::Pat { bell } => {
                let PlayerPose { yaw, pitch, .. } = *pose;
                self.requests.pats.write(Pat { yaw, pitch, bell });
            },
            RightClick::Open(pos) => {
                self.requests.screens.write(OpenScreen(pos));
            },
            RightClick::Forge(request) => {
                self.requests.interactions.write(request);
                self.requests.screens.write(OpenScreen(request.pos));
            },
            RightClick::Turn => self.hammering.turn(),
            RightClick::Hold(slot, action) => {
                // A tap released within this frame cannot become a click with the other hand.
                if let Some(key) = held {
                    *self.pressed.place = Some(pose.position);
                    let number = self.pressed.number.wrapping_add(1);
                    *self.pressed.number = number;
                    *self.pressed.active.progress =
                        UseProgress::Waiting(UsePress { slot, action, key });
                    let active = &mut self.pressed.active;
                    active.start_when_ready(&self.player, number);
                }
            },
            RightClick::Place { hit, slot } => {
                self.put(hit, slot, glance, using, held);
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::super::{Interaction, tests::FieldEffect};
    use super::*;
    use crate::{ClientContent, ClientInventory, input::Input, tests::Harness};
    use bevy::{ecs::system::SystemState, math::DVec3, prelude::*};
    use voxelith_core::{
        BlockId, Face, FireState, GameMode, HeldSlot::Hotbar, Inventory,
        ItemStack, Pot, ToolKind, Vitals,
    };
    use voxelith_protocol::{
        FirePit, Hold, HoldUse, InventoryRequest, PlaceBlock,
    };

    /// Include the hand in the observed effect so the priority tables also reject double sends.
    #[derive(Debug, PartialEq)]
    enum ClickEffect {
        Instant(HeldSlot),
        Place(HeldSlot),
        Eat(HeldSlot),
        Ignite(HeldSlot),
        Work(HeldSlot),
        Throw(HeldSlot),
        Cut(HeldSlot),
        Open,
        Shape,
    }

    impl crate::tests::Harness {
        /// Aim at one fixture cell and inspect every output channel for this press.
        fn click_effects(
            &mut self,
            x: i32,
            [right, left]: [&str; 2],
            action: Action,
            full: bool,
        ) -> Vec<ClickEffect> {
            use crate::vitals::LocalVitals;
            use ClickEffect::*;
            let world = self.0.world_mut();
            let mut state = SystemState::<(
                Interaction<'_, '_>,
                TerrainQuery<'_>,
            )>::new(world);
            world.resource_mut::<LocalVitals>().meters = Some(if full {
                Vitals::fresh()
            } else {
                Vitals::fresh().respawned()
            });
            let pos = BlockPos(IVec3::new(x, 4, 5));
            let hit = (x != 0).then_some(RayHit {
                pos,
                face: Face::Up,
            });
            let mut pose = Self::pose();
            pose.position = pos.0.as_dvec3() + DVec3::Z * 3.;
            let (mut input, terrain) = state.get_mut(world).unwrap();
            input.player.mode = GameMode::Survival;
            let content = &input.target.content.0;
            // One unit, unless a number stands before the name.
            let stack = |name: &str| {
                if name.is_empty() {
                    return None;
                }
                let (count, name) = name.split_once(' ').unwrap_or(("1", name));
                let item = content.items.id(&format!("base:{name}")).unwrap();
                ItemStack::fresh(item, count.parse().unwrap(), content)
            };
            input.player.inventory.selected = 2;
            input.player.inventory.hotbar[2] = stack(right);
            input.player.inventory.offhand = stack(left);
            *input.pressed.active.progress = UseProgress::Idle;
            match input.target.animal(hit, &pose, &terrain) {
                Some(animal) => *input.target.aim = animal,
                None => input.target.update(hit, &terrain),
            }
            input.right_click(
                hit,
                &pose,
                &terrain,
                action,
                Some(MouseButton::Right.into()),
            );
            let aimed =
                input.pressed.active.progress.press().map(|it| it.action);

            let mut effects = Vec::new();
            for request in world.resource_mut::<Messages<Interact>>().drain() {
                assert_eq!(request.pos, pos);
                // The key decides, since the body crouches only with its next move.
                assert_eq!(request.careful, action == Action::UseItem);
                effects.push(Instant(request.slot));
            }
            for request in world.resource_mut::<Messages<PlaceBlock>>().drain()
            {
                assert_eq!(request.pos, BlockPos(pos.0 + IVec3::Y));
                effects.push(Place(request.slot));
            }
            for request in world.resource_mut::<Messages<HoldUse>>().drain() {
                let HoldUse::Start(hold) = request else {
                    panic!("{request:?} without a hold");
                };
                let throws = matches!(aimed, Some(UseAction::Throw(_)));
                let works = matches!(aimed, Some(UseAction::Process { .. }));
                effects.push(if let Some(target) = hold.target {
                    assert_eq!(target, pos);
                    if works {
                        Work(hold.slot)
                    } else {
                        Ignite(hold.slot)
                    }
                } else if throws {
                    Throw(hold.slot)
                } else if matches!(aimed, Some(UseAction::Butcher(_))) {
                    Cut(hold.slot)
                } else {
                    Eat(hold.slot)
                });
            }
            for request in
                world.resource_mut::<Messages<InventoryRequest>>().drain()
            {
                assert_eq!(request.action, InventoryAction::OpenChest(pos));
                effects.push(Open);
            }
            for offer in world.resource_mut::<Messages<OpenScreen>>().drain() {
                // A stone that was laid down in this very click has its offer as well.
                if effects.is_empty() {
                    assert_eq!(offer, OpenScreen(pos));
                    effects.push(Shape);
                } else {
                    assert_eq!(offer.0, BlockPos(pos.0 + IVec3::Y));
                }
            }
            effects
        }
    }

    /// Wood, coal and metal each go where they belong, and whatever is too hot or too cold
    /// stays where it is.
    #[test]
    fn metalwork_answers_the_hands() {
        use ClickEffect::*;
        use voxelith_core::{Cast, Hot, Load, Melt, Smoulder};
        use voxelith_protocol::{CastChanged, ForgeWork, TerrainEvent};
        let main = Hotbar(2);
        let both = HeldSlot::Offhand;
        let mut session = Harness::click_scene();
        let content =
            Arc::clone(&session.0.world().resource::<ClientContent>().0);
        let at = |x| BlockPos(IVec3::new(x, 4, 5));
        let world = session.0.world_mut();
        for (x, code) in [
            (3, "firewood-pile-1"),
            (4, "firewood-pile-4"),
            (5, "firewood-pile-lit"),
            (6, "forge"),
            (7, "forge-lit"),
            (8, "mould-axe"),
            (9, "mould-axe"),
        ] {
            let block = content.blocks.id(&format!("base:{code}")).unwrap();
            world.write_message(Harness::edit(at(x), block));
        }
        let metal = content.items.id("base:copper-ingot").unwrap();
        let ingot = ItemStack::fresh(metal, 1, &content);
        // The rows of the scene have pits of their own, which make room.
        let old: Vec<_> = world
            .query::<(Entity, &FirePit)>()
            .iter(world)
            .filter(|(_, pit)| (3..=9).contains(&pit.pos.0.x))
            .map(|(entity, _)| entity)
            .collect();
        for pit in old {
            world.despawn(pit);
        }
        for (x, work, degrees) in [(6, None, 20), (7, ingot, 900)] {
            let forge = ForgeWork::builder().work(work).degrees(degrees);
            let forge = Some(forge.build());
            let pit = FirePit::builder().pos(at(x)).fuel_minutes(60);
            world.spawn(pit.forge(forge).build());
        }
        let pile = Some(Smoulder::builder().logs(32).build());
        let pit = FirePit::builder().pos(at(5)).fuel_minutes(0);
        world.spawn(pit.pile(pile).build());
        // The last mould is full, and has been cold for long.
        let cast = Cast {
            uses: 5,
            melt: Some(Melt { metal, units: 100 }),
            hot: Some(Hot::new(100, 0.)),
        };
        let news = TerrainEvent::Cast(CastChanged { pos: at(9), cast });
        world.write_message(news);
        session.0.update();
        for (x, hands, expected) in [
            (3, ["8 firewood", ""], Some(Instant(main))),
            (3, ["7 firewood", ""], None),
            (3, ["torch", ""], Some(Instant(main))),
            (3, ["", "bow-drill"], Some(Ignite(both))),
            (3, ["granite", ""], Some(Place(main))),
            // A full or a burning pile gets another one on top.
            (4, ["8 firewood", ""], Some(Place(main))),
            (5, ["8 firewood", ""], Some(Place(main))),
            (5, ["7 firewood", ""], None),
            (5, ["torch", ""], Some(Place(main))),
            (6, ["charcoal", ""], Some(Instant(main))),
            (6, ["firewood", ""], None),
            (6, ["crucible", "wooden-tongs"], Some(Instant(main))),
            (6, ["bow-drill", ""], Some(Ignite(main))),
            (6, ["", "torch"], Some(Instant(both))),
            (7, ["", ""], None),
            (7, ["", "wooden-tongs"], Some(Instant(main))),
            (7, ["crucible", ""], None),
            // Without metal nothing flows, and no crucible ends up on the mould.
            (8, ["crucible", "wooden-tongs"], None),
            (8, ["", ""], None),
            (9, ["", ""], Some(Instant(main))),
        ] {
            let effects = session.click_effects(x, hands, Action::Use, true);
            let expected = Vec::from_iter(expected);
            assert_eq!(effects, expected, "{hands:?} at {x}");
        }
        // Liquid copper runs out of the main hand, and only with tongs in the other one.
        let full = |degrees| ItemStack {
            hot: Some(Hot::new(degrees, 1e6)),
            load: Some(Load::Melt(Melt { metal, units: 50 }.into())),
            ..ItemStack::fresh(
                content.items.id("base:crucible").unwrap(),
                1,
                &content,
            )
            .unwrap()
        };
        let tongs = content.items.id("base:wooden-tongs").unwrap();
        let tongs = ItemStack::fresh(tongs, 1, &content);
        let hit = Some(RayHit {
            pos: at(8),
            face: Face::Up,
        });
        let mut pose = Harness::pose();
        pose.position = at(8).0.as_dvec3() + DVec3::Z * 3.;
        let world = session.0.world_mut();
        let mut state =
            SystemState::<(Interaction<'_, '_>, TerrainQuery<'_>)>::new(world);
        for (stack, offhand, pours) in [
            (full(1200), tongs, true),
            (full(1200), None, false),
            (full(900), tongs, false),
        ] {
            let (mut input, terrain) = state.get_mut(world).unwrap();
            input.player.inventory.hotbar[2] = Some(stack);
            input.player.inventory.offhand = offhand;
            *input.pressed.active.progress = UseProgress::Idle;
            input.target.update(hit, &terrain);
            let button = Some(MouseButton::Right.into());
            input.right_click(hit, &pose, &terrain, Action::Use, button);
            let press = input.pressed.active.progress.press();
            let pour = UseAction::Pour {
                pos: at(8),
                crucible: stack,
            };
            let expected = pours.then_some(pour);
            assert_eq!(press.map(|it| it.action), expected);
        }
    }

    /// A pot opens for everything that is of no use to the fire or to its meal.
    #[test]
    fn a_pot_takes_the_click() {
        use ClickEffect::*;
        let main = Hotbar(2);
        let both = HeldSlot::Offhand;
        let mut session = crate::tests::Harness::click_scene();
        let content =
            Arc::clone(&session.0.world().resource::<ClientContent>().0);
        let meal = ItemStack::builder()
            .item(content.items.id("base:meal-stew").unwrap())
            .count(2)
            .build();
        let salt = content.items.id("base:salt").unwrap();
        let salt = ItemStack::builder().item(salt).count(2).build();
        let (brine, dry) = (Pot::Brine { cooked_hours: 1. }, Pot::Dry(salt));
        for (pot, hands, action, expected) in [
            (Pot::WATER, ["", ""], Action::Use, Some(Open)),
            (Pot::WATER, ["carrot", ""], Action::Use, Some(Open)),
            (Pot::WATER, ["bolete", ""], Action::Use, Some(Open)),
            (Pot::WATER, ["bowl", ""], Action::Use, Some(Open)),
            (Pot::WATER, ["granite", ""], Action::Use, Some(Open)),
            // The fire comes first, from either hand.
            (Pot::WATER, ["planks", ""], Action::Use, Some(Instant(main))),
            (
                Pot::WATER,
                ["bow-drill", ""],
                Action::Use,
                Some(Ignite(main)),
            ),
            (Pot::WATER, ["", "planks"], Action::Use, Some(Instant(both))),
            (
                Pot::Meal(meal),
                ["bowl", ""],
                Action::Use,
                Some(Instant(main)),
            ),
            (
                Pot::Meal(meal),
                ["carrot", "bowl"],
                Action::Use,
                Some(Instant(both)),
            ),
            (Pot::Meal(meal), ["", ""], Action::Use, Some(Open)),
            (Pot::Empty, ["bowl", ""], Action::Use, Some(Open)),
            // There is nothing to arrange while water boils down, or in what is left of it.
            (brine, ["", ""], Action::Use, None),
            (brine, ["carrot", ""], Action::Use, None),
            (brine, ["planks", ""], Action::Use, Some(Instant(main))),
            (dry, ["", ""], Action::Use, Some(Instant(main))),
            (dry, ["carrot", ""], Action::Use, None),
            // Nothing for the other hand to do there either, except for the fire.
            (brine, ["", "bolete"], Action::Use, None),
            (brine, ["carrot", "granite"], Action::Use, None),
            (
                brine,
                ["carrot", "planks"],
                Action::Use,
                Some(Instant(both)),
            ),
            (dry, ["", "bolete"], Action::Use, Some(Instant(main))),
            (dry, ["carrot", "granite"], Action::Use, None),
            (
                dry,
                ["granite", "carrot"],
                Action::UseItem,
                Some(Place(main)),
            ),
            // Shift goes past the screen, to take the pot or to use the stack.
            (Pot::WATER, ["", ""], Action::UseItem, Some(Instant(main))),
            (
                Pot::WATER,
                ["granite", ""],
                Action::UseItem,
                Some(Place(main)),
            ),
        ] {
            let world = session.0.world_mut();
            let mut pits = world.query::<&mut FirePit>();
            // The cold pit at 4 has fuel in it.
            let mut pit = pits
                .iter_mut(world)
                .find(|pit| pit.pos.0.x == 4)
                .expect("pit");
            pit.top = Some(PitTop::Pot(pot));
            let effects = session.click_effects(4, hands, action, false);
            assert_eq!(
                effects,
                Vec::from_iter(expected),
                "{pot:?} {hands:?} {action:?}"
            );
        }
    }

    /// Preserve the full single-hand priority table through the shared dispatch path.
    #[test]
    fn right_click_routes_by_priority() {
        use ClickEffect::*;
        let main = Hotbar(2);
        let mut session = crate::tests::Harness::click_scene();
        // The notice stays on the screen for a while.
        let mut told = false;
        // X coordinates index the adjacent targets in click_scene.
        for (x, code, expected) in [
            (3, "", Some(Instant(main))),
            (3, "planks", Some(Instant(main))),
            (3, "blueberry", Some(Instant(main))),
            (4, "bow-drill", Some(Ignite(main))),
            (5, "bow-drill", None),
            (6, "bow-drill", None),
            (4, "planks", Some(Instant(main))),
            (5, "log-oak", Some(Instant(main))),
            (5, "stick", Some(Instant(main))),
            (5, "torch-out", Some(Instant(main))),
            (4, "stick", None),
            (4, "bolete", Some(Instant(main))),
            (5, "bolete", Some(Instant(main))),
            (7, "bolete", Some(Eat(main))),
            (8, "bolete", Some(Eat(main))),
            (5, "", Some(Instant(main))),
            (4, "", None),
            (4, "torch-out", Some(Place(main))),
            (9, "planks", Some(Place(main))),
            (4, "blueberry", Some(Eat(main))),
            (9, "blueberry", Some(Eat(main))),
            // Grain waits for a pot, however hungry the player is.
            (9, "grain", None),
            (9, "flax-seeds", Some(Place(main))),
            (4, "cooking-pot-water", Some(Instant(main))),
            (5, "cooking-pot-water", Some(Place(main))),
            (9, "", None),
            (10, "", Some(Open)),
            (10, "planks", Some(Open)),
            (10, "blueberry", Some(Open)),
            // A stone lies down on anything but a blank, which takes the click itself.
            (9, "stone", Some(Place(main))),
            (10, "stone", Some(Open)),
            (11, "", Some(Shape)),
            (11, "stone", Some(Shape)),
            (11, "planks", Some(Shape)),
            (11, "blueberry", Some(Shape)),
            (12, "", None),
            (12, "stone", None),
            (12, "planks", None),
            (12, "blueberry", None),
            // So does a piece of clay with the lumps at 13 and 14.
            (9, "clay", Some(Place(main))),
            (10, "clay", Some(Open)),
            (11, "clay", Some(Shape)),
            (13, "", Some(Shape)),
            (13, "clay", Some(Shape)),
            (13, "stone", Some(Shape)),
            (13, "planks", Some(Shape)),
            (14, "", None),
            (14, "clay", None),
            (14, "blueberry", None),
            // A door opens whatever the hand holds.
            (26, "", Some(Instant(main))),
            (26, "planks", Some(Instant(main))),
            (26, "blueberry", Some(Instant(main))),
            (26, "stone", Some(Instant(main))),
            // So does either half of a bed.
            (27, "planks", Some(Instant(main))),
            // Tools work the soil as long as whatever grows on it can stay.
            (28, "stone-hoe", Some(Instant(main))),
            (28, "stone-hammer", Some(Instant(main))),
            (28, "stone-shovel", None),
            (28, "planks", Some(Place(main))),
            (29, "stone-hoe", Some(Instant(main))),
            (29, "stone-hammer", None),
            (9, "stone-hoe", None),
            // A spear flies unless the click opens something.
            (0, "stone-spear", Some(Throw(main))),
            (9, "stone-spear", Some(Throw(main))),
            (28, "stone-spear", Some(Throw(main))),
            (10, "stone-spear", Some(Open)),
            (26, "stone-spear", Some(Instant(main))),
            // A sign asks for its text.
            (30, "", Some(Shape)),
            (30, "planks", Some(Shape)),
            (30, "sign", Some(Shape)),
            (30, "stone-spear", Some(Shape)),
            (30, "blueberry", Some(Shape)),
            // A quern grinds whole batches and takes nothing else.
            (31, "", None),
            (31, "2 grain", Some(Work(main))),
            (31, "grain", None),
            (31, "planks", Some(Place(main))),
            (31, "blueberry", Some(Eat(main))),
        ] {
            let effects =
                session.click_effects(x, [code, ""], Action::Use, false);
            assert_eq!(effects, expected.as_slice(), "x={x}, hand={code}");
            // Only a batch that is too small says why nothing happens.
            let notice =
                session.0.world().resource::<crate::hud::Notice>().key();
            let small = (x, code) == (31, "grain");
            assert_eq!(notice.is_some(), small || told, "x={x}, hand={code}");
            told |= small;
        }
    }

    /// Check the single outgoing action, including a miss, full hunger and shift-use.
    #[test]
    fn right_click_falls_back_to_the_offhand() {
        use Action::{Use, UseItem};
        use ClickEffect::*;
        use voxelith_core::HeldSlot::Offhand;
        let main = Hotbar(2);
        let mut session = crate::tests::Harness::click_scene();
        // Zero misses. Other x coordinates name the real targets and racks in click_scene.
        for (x, right, left, action, full, expected) in [
            (3, "", "torch", Use, false, Some(Instant(main))),
            (3, "planks", "bolete", UseItem, false, Some(Instant(main))),
            (10, "torch", "bolete", Use, false, Some(Open)),
            (
                10,
                "stone-axe",
                "torch",
                UseItem,
                false,
                Some(Place(Offhand)),
            ),
            // Keep the original shift-click case with an empty off-hand alongside dual wielding.
            (10, "planks", "", UseItem, false, Some(Place(main))),
            (10, "planks", "torch", UseItem, false, Some(Place(main))),
            (5, "", "stick", Use, false, Some(Instant(main))),
            (5, "stone-axe", "", Use, false, None),
            (5, "stick", "planks", Use, false, Some(Instant(main))),
            (4, "bow-drill", "torch", Use, false, Some(Ignite(main))),
            (4, "", "bow-drill", Use, false, Some(Ignite(Offhand))),
            (4, "stone-axe", "planks", Use, false, Some(Instant(Offhand))),
            (5, "stone-axe", "stick", Use, false, Some(Instant(Offhand))),
            (4, "", "bolete", Use, true, Some(Instant(Offhand))),
            (7, "stone-axe", "bolete", Use, false, Some(Eat(Offhand))),
            (6, "bow-drill", "torch", Use, false, Some(Place(Offhand))),
            (9, "", "granite", Use, false, Some(Place(Offhand))),
            (9, "torch", "granite", Use, false, Some(Place(main))),
            (9, "blueberry", "torch", Use, false, Some(Eat(main))),
            (9, "blueberry", "torch", Use, true, Some(Place(Offhand))),
            (9, "stone-axe", "bolete", Use, true, None),
            (0, "torch", "bolete", Use, false, Some(Eat(Offhand))),
            (0, "torch", "granite", Use, false, None),
            // Shift passes the blank like a chest.
            (11, "planks", "", UseItem, false, Some(Place(main))),
            (12, "blueberry", "", UseItem, false, Some(Eat(main))),
            (12, "", "bolete", UseItem, false, Some(Eat(Offhand))),
            (13, "clay", "", UseItem, false, Some(Place(main))),
            (14, "planks", "", UseItem, false, Some(Place(main))),
            (14, "", "bolete", UseItem, false, Some(Eat(Offhand))),
            (26, "planks", "", UseItem, false, Some(Place(main))),
            (26, "", "bolete", UseItem, false, Some(Eat(Offhand))),
            (26, "", "torch", Use, false, Some(Instant(main))),
            (9, "stone-axe", "stone", Use, false, Some(Place(Offhand))),
            (28, "stick", "stone-hoe", Use, false, Some(Instant(Offhand))),
            (0, "", "stone-spear", Use, false, Some(Throw(Offhand))),
            (0, "stone-spear", "bolete", Use, false, Some(Throw(main))),
            // Shift leaves the text of a sign alone.
            (30, "planks", "", UseItem, false, Some(Place(main))),
            (30, "", "", UseItem, false, None),
            (30, "", "bolete", UseItem, false, Some(Eat(Offhand))),
            (0, "", "", Use, false, None),
        ] {
            let effects = session.click_effects(x, [right, left], action, full);
            assert_eq!(
                effects,
                expected.as_slice(),
                "{x} {right}/{left} {action:?} full={full}"
            );
        }
    }

    /// Whoever keeps the click to itself keeps it from both hands, whichever holds what, and
    /// whoever has nothing to do with it leaves it to the next one.
    #[test]
    fn a_settled_click_stops_there() {
        use Action::{Use, UseItem};
        use ClickEffect::*;
        let main = Hotbar(2);
        let other = HeldSlot::Offhand;
        let mut session = Harness::click_scene();
        for (x, hands, action, expected) in [
            // Work has begun on both blanks, so there is nothing left to choose.
            (12, ["", ""], Use, None),
            (12, ["", "planks"], Use, None),
            (12, ["blueberry", "planks"], Use, None),
            (12, ["", "planks"], UseItem, Some(Place(other))),
            (12, ["planks", "blueberry"], UseItem, Some(Place(main))),
            (14, ["", "blueberry"], Use, None),
            (14, ["blueberry", "planks"], UseItem, Some(Eat(main))),
            // Too little for a batch ends the click, but only from the hand that comes first.
            (31, ["grain", "blueberry"], Use, None),
            (31, ["blueberry", "grain"], Use, Some(Eat(main))),
            (31, ["stick", "2 grain"], Use, Some(Work(other))),
            (31, ["stick", "grain"], Use, None),
            // So does a bow without an arrow.
            (9, ["simple-bow", "planks"], Use, None),
            (9, ["planks", "simple-bow"], Use, Some(Place(main))),
            (9, ["stick", "simple-bow"], UseItem, None),
            // A second plant ends it, and anything else goes past the pot.
            (25, ["fern", "blueberry"], Use, None),
            (25, ["stick", "blueberry"], Use, Some(Eat(other))),
        ] {
            let effects = session.click_effects(x, hands, action, false);
            let case = format!("{hands:?} {action:?} at {x}");
            assert_eq!(effects, Vec::from_iter(expected), "{case}");
        }
    }

    /// The label tells which brick a furnace lacks, so no notice without the place covers it.
    #[test]
    fn a_missing_brick_leaves_its_label() {
        use voxelith_core::{
            CellState, ChunkPos, LocalIndex, MasonryFlaw, Retort,
        };
        use voxelith_protocol::{BlockBatch, TerrainEvent};
        let mut session = Harness::click_scene();
        let world = session.0.world_mut();
        let content = &world.resource::<ClientContent>().0;
        let put = |(x, y, z), code: &str| {
            let id = content.blocks.id(&format!("base:{code}")).unwrap();
            (LocalIndex::new(x, y, z), CellState::from(id))
        };
        let changes = vec![
            put((1, 4, 5), "fire-grate"),
            put((1, 5, 5), "casket"),
            put((1, 4, 4), "furnace-door"),
            put((1, 5, 4), "furnace-door-upper"),
        ];
        let stack = |code: &str| {
            let item = content.items.id(&format!("base:{code}")).unwrap();
            ItemStack::fresh(item, 1, content)
        };
        let inside = Retort::builder()
            .goods(stack("iron-ingot"))
            .carbon(stack("charcoal"))
            .sealed(true);
        let pit = FirePit::builder()
            .pos(BlockPos(IVec3::new(1, 4, 5)))
            .fuel_minutes(60)
            .retort(Some(inside.build()))
            .build();
        world.spawn(pit);
        world.write_message(TerrainEvent::Batch(BlockBatch {
            chunk: ChunkPos(IVec3::ZERO),
            changes,
        }));
        session.0.update();
        let hands = ["torch", ""];
        let effects = session.click_effects(1, hands, Action::Use, false);
        assert_eq!(effects, []);
        let world = session.0.world();
        assert!(matches!(
            *world.resource::<Aim>(),
            Aim::Retort {
                flaw: Some(MasonryFlaw::Wall(_)),
                ..
            }
        ));
        assert_eq!(world.resource::<crate::hud::Notice>().key(), None);
    }

    /// An animal ahead takes a knife from either hand, and keeps the chest behind it shut. What
    /// needs no block still works past it.
    #[test]
    fn both_hands_meet_an_animal_first() {
        use Action::{Use, UseItem};
        use ClickEffect::*;
        use voxelith_core::Sex;
        use voxelith_protocol::{AnimalAct, AnimalLook, AnimalPose};
        let main = Hotbar(2);
        let other = HeldSlot::Offhand;
        for (act, cases) in [
            (
                AnimalAct::Dead,
                &[
                    (["stone-knife", ""], Use, Some(Cut(main))),
                    (["", "stone-knife"], Use, Some(Cut(other))),
                    (["planks", "stone-knife"], UseItem, Some(Cut(other))),
                    (["blueberry", "stone-knife"], Use, Some(Cut(other))),
                    (["planks", "planks"], Use, None),
                    (["", ""], Use, None),
                ][..],
            ),
            (
                AnimalAct::Idle,
                &[
                    (["stone-knife", ""], Use, None),
                    (["planks", "stone-knife"], UseItem, None),
                    (["planks", "blueberry"], Use, Some(Eat(other))),
                    (["planks", "blueberry"], UseItem, Some(Eat(other))),
                    (["blueberry", "stone-spear"], Use, Some(Eat(main))),
                    (["planks", "stone-spear"], Use, Some(Throw(other))),
                ],
            ),
        ] {
            let mut session = Harness::click_scene();
            let look = AnimalLook::builder()
                .species("base:rabbit".into())
                .sex(Sex::Male)
                .grown(true)
                .build();
            // Right before the eyes of whoever clicks on the chest.
            let mut eyes = Harness::pose();
            eyes.position = DVec3::new(10., 4., 8.);
            let position = eyes.eye() + eyes.look() * 1.5 - DVec3::Y * 0.2;
            let pose = AnimalPose { position, yaw: 0. };
            session.0.world_mut().spawn((look, pose, act));
            session.0.update();
            for (hands, action, expected) in cases {
                let effects = session.click_effects(10, *hands, *action, false);
                let aim = *session.0.world().resource::<Aim>();
                let case = format!("{hands:?} {action:?} at {act:?}");
                assert!(aim.sighted().is_some(), "{case}");
                assert_eq!(effects.first(), expected.as_ref(), "{case}");
                assert!(effects.len() <= 1, "{case}");
            }
        }
    }

    /// Two empty hands stroke a tame animal, and take its bell with the other click. A bell in
    /// the hand only goes to one that belongs to somebody and has none yet.
    #[test]
    fn bells_come_and_go_by_hand() {
        use Action::{Use, UseItem};
        use voxelith_core::Sex;
        use voxelith_protocol::{
            AnimalAct, AnimalCare, AnimalLook, AnimalPose,
        };
        let bell = "copper-bell";
        for (generation, led, has, held, action, pat, hangs) in [
            (3, false, false, "", Use, Some(false), false),
            (3, false, false, "", UseItem, Some(false), false),
            (3, false, true, "", Use, Some(false), false),
            (3, false, true, "", UseItem, Some(true), false),
            // Nobody strokes this one, but the bell on it still comes off.
            (0, true, true, "", Use, None, false),
            (0, true, true, "", UseItem, Some(true), false),
            (3, false, true, "stick", UseItem, None, false),
            (3, false, false, bell, Use, None, true),
            (0, true, false, bell, Use, None, true),
            (0, false, false, bell, Use, None, false),
            (3, false, true, bell, Use, None, false),
        ] {
            let mut session = Harness::click_scene();
            let care = AnimalCare::builder()
                .generation(generation)
                .weight(100)
                .kept(true)
                .fed(true)
                .watered(true)
                .expecting(false)
                .milk(false)
                .led(led)
                .bell(has);
            let look = AnimalLook::builder()
                .species("base:sheep".into())
                .sex(Sex::Male)
                .grown(true)
                .build();
            let mut eyes = Harness::pose();
            eyes.position = DVec3::new(10., 4., 8.);
            let position = eyes.eye() + eyes.look() * 1.5 - DVec3::Y * 0.4;
            let pose = AnimalPose { position, yaw: 0. };
            let world = session.0.world_mut();
            world.spawn((look, pose, AnimalAct::Idle, care.build()));
            session.0.update();
            session.click_effects(10, [held, ""], action, false);
            let world = session.0.world_mut();
            let mut pats = world.resource_mut::<Messages<Pat>>();
            let pats: Vec<_> = pats.drain().map(|it| it.bell).collect();
            let case = format!("{generation} {led} {has} {held} {action:?}");
            assert_eq!(pats, Vec::from_iter(pat), "{case}");
            let progress = world.resource::<UseProgress>().press();
            let bells = |it: UsePress| matches!(it.action, UseAction::Hang(_));
            assert_eq!(progress.is_some_and(bells), hangs, "{case}");
        }
    }

    /// Each hand looks for water by its own rule: a rod for the open surface, an empty pot for
    /// any side. Neither takes what the other one has found.
    #[test]
    fn each_hand_finds_its_own_water() {
        use FieldEffect::{Line, Other, Use};
        let water = IVec3::new(10, 4, 5);
        for (hands, above, beside) in [
            (["fishing-rod", ""], "line", ""),
            (["fishing-rod", "cooking-pot"], "line", "other"),
            (["cooking-pot", "fishing-rod"], "main", "main"),
            (["cooking-pot", ""], "main", "main"),
            (["stick", "cooking-pot"], "other", "other"),
            // The bait stays on its way to the hook, also where no line can go.
            (["fishing-rod", "raw-meat"], "line", ""),
            (["stick", "fishing-rod"], "", ""),
        ] {
            for (from_above, expected) in [(true, above), (false, beside)] {
                let mut session = Harness::field_scene(hands[0]);
                let stack = Some(hands[1]).filter(|name| !name.is_empty());
                let stack = stack
                    .and_then(|name| session.stack(&format!("base:{name}"), 1));
                session.player().mode = GameMode::Survival;
                session.player().inventory.offhand = stack;
                let sent = if from_above {
                    session.field_frame(Some(true), water)
                } else {
                    // Level through the middle of the south side.
                    let eye = water.as_dvec3() + DVec3::new(0.5, 0.5, 2.5);
                    let feet = eye - DVec3::Y * PlayerPose::EYE_HEIGHT;
                    let pose = PlayerPose::builder().position(feet);
                    let pose = pose.yaw(0.).pitch(0.).build();
                    session.field_look(Some(true), pose)
                };
                let case = format!("{hands:?}, from above: {from_above}");
                let found = match sent[..] {
                    [] => "",
                    [Line(LineRequest::Cast { .. })] => "line",
                    [Use(pos)] if pos == water => "main",
                    [Other(pos)] if pos == water => "other",
                    _ => panic!("{case}: {sent:?}"),
                };
                assert_eq!(found, expected, "{case}");
                let world = session.0.world_mut();
                let mut holds = world.resource_mut::<Messages<HoldUse>>();
                assert_eq!(holds.drain().count(), 0, "{case}");
            }
        }
    }

    /// Each step of a kiln takes its own material, and nothing else changes its meaning.
    #[test]
    fn right_click_builds_and_lights_kilns() {
        use Action::{Use, UseItem};
        use ClickEffect::*;
        use voxelith_core::HeldSlot::Offhand;
        let main = Hotbar(2);
        let mut session = crate::tests::Harness::click_scene();
        for (x, right, left, action, expected) in [
            // The pot at 15 lies in the open, so its material does nothing yet.
            (15, "8 dry-grass", "", Use, None),
            (15, "4 log-oak", "", Use, Some(Place(main))),
            (15, "torch", "", Use, Some(Place(main))),
            (17, "8 dry-grass", "", Use, Some(Instant(main))),
            (17, "64 dry-grass", "", UseItem, Some(Instant(main))),
            (17, "", "8 dry-grass", Use, Some(Instant(Offhand))),
            (17, "stone-axe", "8 dry-grass", Use, Some(Instant(Offhand))),
            // Too little ends the click, whatever the other hand could do.
            (17, "7 dry-grass", "torch", Use, None),
            (17, "7 dry-grass", "8 dry-grass", Use, None),
            // Later materials keep their usual meaning until it is their turn.
            (17, "8 stick", "", Use, None),
            (17, "4 log-oak", "", Use, Some(Place(main))),
            (19, "8 dry-grass", "", Use, None),
            (19, "8 stick", "", Use, Some(Instant(main))),
            (19, "7 stick", "planks", Use, None),
            (19, "torch", "", Use, Some(Place(main))),
            (20, "4 log-oak", "", Use, Some(Instant(main))),
            (20, "4 log-birch", "", UseItem, Some(Instant(main))),
            (20, "3 log-oak", "", Use, None),
            (20, "3 log-oak", "torch", Use, None),
            (20, "4 planks", "", Use, Some(Place(main))),
            (21, "torch", "", Use, Some(Instant(main))),
            (21, "4 log-oak", "torch", Use, Some(Place(main))),
            (21, "stone-axe", "torch", Use, Some(Instant(Offhand))),
            (21, "torch-out", "", Use, Some(Place(main))),
            (21, "bow-drill", "", Use, Some(Ignite(main))),
            (21, "", "bow-drill", Use, Some(Ignite(Offhand))),
            (21, "", "", Use, None),
            (22, "bow-drill", "", Use, None),
            (22, "torch", "", Use, Some(Place(main))),
            (22, "8 stick", "", Use, None),
            (22, "blueberry", "", Use, Some(Eat(main))),
            // A torch lights a pit with fuel and stands beside an empty one.
            (4, "torch", "", Use, Some(Instant(main))),
            (7, "stone-axe", "torch", Use, Some(Instant(Offhand))),
            (6, "torch", "", Use, Some(Place(main))),
        ] {
            let effects =
                session.click_effects(x, [right, left], action, false);
            assert_eq!(
                effects,
                expected.as_slice(),
                "{x} {right}/{left} {action:?}"
            );
        }
    }

    /// A pot takes one plant for it, and a second one ends up nowhere.
    #[test]
    fn right_click_plants_into_pots() {
        use Action::{Use, UseItem};
        use ClickEffect::*;
        use voxelith_core::HeldSlot::Offhand;
        let main = Hotbar(2);
        let mut session = crate::tests::Harness::click_scene();
        for (x, right, left, action, expected) in [
            (24, "flower-poppy", "", Use, Some(Instant(main))),
            (24, "fern", "", UseItem, Some(Instant(main))),
            (24, "", "flower-daisy", Use, Some(Instant(Offhand))),
            (24, "stone-axe", "fern", Use, Some(Instant(Offhand))),
            (24, "fern", "flower-daisy", Use, Some(Instant(main))),
            // Everything else keeps its usual meaning.
            (24, "planks", "fern", Use, Some(Place(main))),
            (24, "bolete", "", Use, Some(Eat(main))),
            (24, "", "", Use, None),
            (25, "flower-daisy", "", Use, None),
            (25, "", "fern", Use, None),
            (25, "fern", "planks", Use, None),
            (25, "planks", "fern", Use, Some(Place(main))),
            // Other blocks let a flower stand on them.
            (9, "fern", "", Use, Some(Place(main))),
        ] {
            let effects =
                session.click_effects(x, [right, left], action, false);
            assert_eq!(
                effects,
                expected.as_slice(),
                "{x} {right}/{left} {action:?}"
            );
        }
    }

    /// Cover a pot and light it with real clicks, until both sides show the same fire.
    #[test]
    fn a_kiln_grows_on_a_real_server() {
        use crate::{ClientChunks, player::Motion};
        use bevy::{input::ButtonState, time::TimeUpdateStrategy};
        use std::time::Duration;
        use voxelith_core::{CellState, KilnStep};
        use voxelith_server::{ChunkMap, PlayerInventory};
        for (lighter, worn) in
            [("base:torch", None), ("base:bow-drill", Some(9))]
        {
            let dir = tempfile::tempdir().unwrap();
            let (mut app, mut server, pos) =
                Harness::action_scene(dir.path(), None);
            app.insert_resource(TimeUpdateStrategy::ManualDuration(
                Duration::from_millis(50),
            ));
            let content =
                Arc::clone(&app.world().resource::<ClientContent>().0);
            let block = |code: &str| content.blocks.id(code).unwrap();
            let raw = block("base:flowerpot-raw");
            for side in [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z] {
                let wall = BlockPos(pos.0 + side);
                let granite = block("base:granite");
                assert!(ChunkMap::set_block(server.world_mut(), wall, granite));
            }
            assert!(ChunkMap::set_block(server.world_mut(), pos, raw));
            // The new world starts in the rain, which a roof far above keeps off.
            let roof = BlockPos(pos.0 + IVec3::Y * 9);
            let granite = block("base:granite");
            assert!(ChunkMap::set_block(server.world_mut(), roof, granite));
            let mut inventory = Inventory::default();
            for (slot, (code, count)) in [
                ("base:dry-grass", 8),
                ("base:stick", 8),
                ("base:log-willow", 5),
                (lighter, 1),
            ]
            .into_iter()
            .enumerate()
            {
                let item = content.items.id(code).unwrap();
                inventory.hotbar[slot] =
                    ItemStack::fresh(item, count, &content);
            }
            let mut players =
                server.world_mut().query::<&mut PlayerInventory>();
            let mut owner = players.single_mut(server.world_mut()).unwrap();
            owner.mode = GameMode::Survival;
            owner.inventory = inventory.clone();
            let mut local = app.world_mut().resource_mut::<ClientInventory>();
            local.mode = GameMode::Survival;
            local.inventory = inventory;

            // Hover over the pit, because nobody may stand where a stage goes.
            let pose = PlayerPose::builder()
                .position(pos.0.as_dvec3() + DVec3::new(0.5, 1., 0.5))
                .yaw(0.)
                .pitch(-std::f32::consts::FRAC_PI_2)
                .build();
            let step = |app: &mut App, server: &mut App| {
                app.world_mut().resource_mut::<Motion>().pose = pose;
                let world = server.world_mut();
                *world.query::<&mut PlayerPose>().single_mut(world).unwrap() =
                    pose;
                app.update();
                server.update();
            };
            let stages = ["grass", "sticks", "logs", "lit"];
            let keys = [
                KeyCode::Digit1,
                KeyCode::Digit2,
                KeyCode::Digit3,
                KeyCode::Digit4,
            ];
            for (stage, key) in stages.into_iter().zip(keys) {
                Harness::press_key(&mut app, key);
                step(&mut app, &mut server);
                Harness::release_key(&mut app, key);
                Input::right(&mut app, ButtonState::Pressed);
                // Only the drill needs the button for three seconds.
                for _ in 0..70 {
                    step(&mut app, &mut server);
                }
                Input::right(&mut app, ButtonState::Released);
                step(&mut app, &mut server);
                let cell = CellState {
                    block: block(&format!("base:kiln-{stage}")),
                    inner: Some(raw),
                };
                let chunks = server.world().resource::<ChunkMap>();
                assert_eq!(chunks.cell(pos), Some(cell), "{stage}");
                let chunks = app.world().resource::<ClientChunks>();
                let cells = chunks.snapshot(pos.chunk()).unwrap();
                assert_eq!(cells.cell(pos.local()), cell, "{stage}");
            }
            let mut left = Inventory::default();
            let logs = content.items.id("base:log-willow").unwrap();
            let tool = content.items.id(lighter).unwrap();
            left.selected = 3;
            left.hotbar[2] = ItemStack::fresh(logs, 1, &content);
            left.hotbar[3] = ItemStack::fresh(tool, 1, &content);
            if let Some(worn) = worn {
                left.hotbar[3].as_mut().unwrap().durability = Some(worn);
            }
            for inventory in [
                &players.single(server.world()).unwrap().inventory,
                &app.world().resource::<ClientInventory>().inventory,
            ] {
                assert_eq!(*inventory, left);
            }
            // The burning kiln now tells how long it takes.
            let aim = *app.world().resource::<Aim>();
            let step = KilnStep::Wait;
            assert!(matches!(aim, Aim::Kiln { step: at, .. } if at == step));
            let world = app.world_mut();
            let mut fires = world.query::<&FirePit>();
            let fire = fires.single(world).unwrap();
            assert!((479..=480).contains(&fire.fuel_minutes));
            assert_eq!(fire.top, None);
        }
    }

    impl crate::tests::Harness {
        /// Check both tick boundaries with a real click in one frame and X in the next.
        fn swap_after_click(pit: bool) {
            use crate::ClientChunks;
            use bevy::input::ButtonState;
            use voxelith_server::{ChunkMap, PlayerInventory};
            for separate in [true, false] {
                let dir = tempfile::tempdir().unwrap();
                let (mut app, mut server, pos) =
                    Self::action_scene(dir.path(), pit.then_some(0.));
                let content = &app.world().resource::<ClientContent>().0;
                let [main, other] = if pit {
                    ["base:log-oak", "base:bolete"]
                } else {
                    ["base:planks", "base:granite"]
                }
                .map(|code| {
                    ItemStack::fresh(
                        content.items.id(code).unwrap(),
                        2,
                        content,
                    )
                    .unwrap()
                });
                let block = if pit {
                    content.blocks.id("base:fire-pit").unwrap()
                } else if separate {
                    content.blocks.id("base:planks").unwrap()
                } else {
                    BlockId::AIR
                };
                let mut inventory =
                    Inventory::builder().offhand(Some(other)).build();
                inventory.hotbar[0] = Some(main);
                let mut players =
                    server.world_mut().query::<&mut PlayerInventory>();
                let mut owner = players.single_mut(server.world_mut()).unwrap();
                owner.inventory = inventory.clone();
                owner.mode = GameMode::Survival;
                let mut local =
                    app.world_mut().resource_mut::<ClientInventory>();
                local.inventory = inventory;
                local.mode = GameMode::Survival;

                Input::right(&mut app, ButtonState::Pressed);
                app.update();
                // Only placement predicts spending a unit before the server replies.
                assert_eq!(
                    app.world().resource::<ClientInventory>().inventory.hotbar
                        [0]
                    .unwrap()
                    .count,
                    if pit { 2 } else { 1 }
                );
                if separate {
                    server.update();
                }
                Input::right(&mut app, ButtonState::Released);
                Self::press_key(&mut app, KeyCode::KeyX);
                app.update();
                server.update();
                app.update();

                let chunks = server.world().resource::<ChunkMap>();
                assert_eq!(chunks.block(pos), Some(block));
                assert_eq!(
                    app.world()
                        .resource::<ClientChunks>()
                        .snapshot(pos.chunk())
                        .unwrap()
                        .get(pos.local()),
                    block
                );
                if pit {
                    assert_eq!(
                        chunks.0[&pos.chunk()].fires[&pos.local()],
                        FireState::Pit(voxelith_core::Coals {
                            ash: 0.,
                            fuel_hours: if separate { 3. } else { 0. },
                            top: None
                        })
                    );
                    let world = app.world_mut();
                    let replica = world
                        .query::<&FirePit>()
                        .iter(world)
                        .find(|p| p.pos == pos)
                        .unwrap();
                    assert_eq!(
                        (replica.fuel_minutes, replica.top),
                        (if separate { 180 } else { 0 }, None)
                    );
                }
                let mut expected = main;
                expected.count = if separate { 1 } else { 2 };
                for actual in [
                    &players.single(server.world()).unwrap().inventory,
                    &app.world().resource::<ClientInventory>().inventory,
                ] {
                    assert_eq!(actual.hotbar[0], Some(other));
                    assert_eq!(actual.offhand, Some(expected));
                }
            }
        }
    }

    /// Swapping granite into the clicked slot cannot replace a pending plank placement.
    #[test]
    fn placement_before_swap_respects_the_clicked_item() {
        crate::tests::Harness::swap_after_click(false);
    }

    /// Swapping food into the clicked slot cannot turn a fuel click into a rack transfer.
    #[test]
    fn fuel_before_swap_respects_the_clicked_item() {
        crate::tests::Harness::swap_after_click(true);
    }

    /// Route a single press once, then cancel food on slot changes and releases.
    #[test]
    fn right_click_priority() {
        let mut session = Harness::click_scene();
        let world = session.0.world_mut();
        let mut state =
            SystemState::<(Interaction<'_, '_>, TerrainQuery<'_>)>::new(world);
        let (mut input, terrain) = state.get_mut(world).unwrap();
        let pos = BlockPos(IVec3::new(3, 4, 5));
        let pose = PlayerPose::builder()
            .position(pos.0.as_dvec3() + DVec3::Z * 3.)
            .yaw(0.)
            .pitch(0.)
            .build();
        let bush = RayHit {
            pos,
            face: Face::Up,
        };
        let other = RayHit {
            pos: BlockPos(pos.0 + 6 * IVec3::X),
            face: Face::Up,
        };
        for (index, code) in ["base:planks", "base:blueberry", "base:blueberry"]
            .into_iter()
            .enumerate()
        {
            let item = input.target.content.0.items.id(code).unwrap();
            input.player.inventory.hotbar[index] =
                Some(ItemStack::builder().item(item).count(2).build());
        }
        let planks = input.target.content.0.items.id("base:planks");
        let berries = input.target.content.0.items.id("base:blueberry");
        input.target.update(Some(bush), &terrain);
        input.right_click(Some(bush), &pose, &terrain, Action::Use, None);
        input.target.update(Some(other), &terrain);
        input.right_click(Some(other), &pose, &terrain, Action::Use, None);
        input.player.inventory.selected = 1;
        input.target.update(Some(bush), &terrain);
        input.right_click(
            Some(bush),
            &pose,
            &terrain,
            Action::Use,
            Some(MouseButton::Right.into()),
        );
        input.target.update(Some(other), &terrain);
        input.right_click(Some(other), &pose, &terrain, Action::Use, None);
        assert_eq!(*input.pressed.active.progress, UseProgress::Idle);
        input.target.update(Some(other), &terrain);
        input.right_click(
            Some(other),
            &pose,
            &terrain,
            Action::Use,
            Some(MouseButton::Right.into()),
        );
        input.player.inventory.selected = 2;
        input.hold(None);
        input.target.update(None, &terrain);
        input.right_click(
            None,
            &pose,
            &terrain,
            Action::Use,
            Some(MouseButton::Right.into()),
        );
        input.hold(Some(HoldUse::Release));
        assert_eq!(
            world
                .resource_mut::<Messages<Interact>>()
                .drain()
                .collect::<Vec<_>>(),
            [
                Interact::builder()
                    .pos(pos)
                    .slot(Hotbar(0))
                    .expected_item(planks)
                    .build(),
                Interact::builder()
                    .pos(pos)
                    .slot(Hotbar(1))
                    .expected_item(berries)
                    .build()
            ]
        );
        assert_eq!(
            world
                .resource_mut::<Messages<PlaceBlock>>()
                .drain()
                .collect::<Vec<_>>(),
            [PlaceBlock::builder()
                .pos(BlockPos(other.pos.0 + IVec3::Y))
                .face(Face::Up)
                .slot(Hotbar(0))
                .expected_item(planks)
                .build()]
        );
        assert_eq!(
            world
                .resource_mut::<Messages<HoldUse>>()
                .drain()
                .collect::<Vec<_>>(),
            [
                HoldUse::Start(Hold {
                    slot: Hotbar(1),
                    target: None,
                    press: 1
                }),
                HoldUse::Cancel,
                HoldUse::Start(Hold {
                    slot: Hotbar(2),
                    target: None,
                    press: 2
                }),
                HoldUse::Release
            ]
        );
    }

    /// Harvesting needs nothing in the hand. Pots know water and fields from everything else.
    #[test]
    fn clicks_on_fields_find_their_target() {
        use FieldEffect::{Put, Use};
        let at = |x, y| IVec3::new(x, y, 5);
        for (item, target, expected) in [
            ("stick", at(6, 5), None),
            ("stick", at(7, 5), Some(Use(at(7, 5)))),
            ("stick", at(8, 5), Some(Use(at(8, 5)))),
            ("stick", at(9, 5), None),
            ("stick", at(10, 4), None),
            ("cooking-pot", at(10, 4), Some(Use(at(10, 4)))),
            // Salt water is good for salt.
            ("cooking-pot", at(12, 4), Some(Use(at(12, 4)))),
            // It is low enough to stand on the field below the player.
            ("cooking-pot", at(4, 4), Some(Put(at(4, 5)))),
            ("cooking-pot-water", at(10, 4), Some(Put(at(10, 4)))),
            ("cooking-pot-water", at(4, 4), Some(Use(at(4, 4)))),
            ("cooking-pot-water", at(6, 5), Some(Use(at(6, 5)))),
            // A wild plant is no field, so the pot takes its place as on any grass.
            ("cooking-pot-water", at(9, 5), Some(Put(at(9, 5)))),
            // Neither is what the crop has left behind. The pot takes its place, too.
            ("cooking-pot-water", at(13, 5), Some(Put(at(13, 5)))),
            // The hammer still takes farmland for ground.
            ("stone-hammer", at(4, 4), Some(Use(at(4, 4)))),
            ("stone-hammer", at(6, 5), None),
            // Fertilizer goes onto the field, also past the crop, but nowhere else.
            ("compost", at(4, 4), Some(Use(at(4, 4)))),
            ("compost", at(6, 5), Some(Use(at(6, 5)))),
            ("ash", at(4, 4), Some(Use(at(4, 4)))),
            ("compost", at(9, 5), None),
        ] {
            let mut session = Harness::field_scene(item);
            let found = session.field_frame(Some(true), target);
            assert_eq!(found, Vec::from_iter(expected), "{item} at {target}");
        }
    }

    /// A bow needs an arrow, a knife a carcass, and arms with an animal only put it down.
    #[test]
    fn hunters_use_their_hands() {
        use crate::{animals::Arms, hud::Notice, inventory::Actions};
        use bevy::ecs::system::SystemState;
        use voxelith_core::Sex;
        use voxelith_protocol::{
            AnimalAct, AnimalLook, AnimalPose, Carrying, HoldUse,
            InventoryRequest, SetDown,
        };
        let look = AnimalLook::builder()
            .species("base:rabbit".into())
            .sex(Sex::Male)
            .grown(true)
            .build();
        // The dead rabbit lies on the granite, and grass grows nowhere around.
        let ground = IVec3::new(4, 4, 5);
        for (item, arrows, act, starts, notice) in [
            ("simple-bow", 0, AnimalAct::Idle, false, true),
            ("simple-bow", 1, AnimalAct::Idle, true, false),
            ("stone-knife", 0, AnimalAct::Dead, true, false),
            ("stone-knife", 0, AnimalAct::Idle, false, false),
            ("planks", 0, AnimalAct::Dead, false, false),
        ] {
            let mut session = crate::tests::Harness::field_scene(item);
            let world = session.0.world_mut();
            let content = &world.resource::<ClientContent>().0;
            let arrow = content.items.id("base:arrow").unwrap();
            let arrow = ItemStack::fresh(arrow, 1, content);
            if arrows > 0 {
                let mut player = world.resource_mut::<ClientInventory>();
                player.inventory.backpack[0] = arrow;
            }
            let position = ground.as_dvec3() + DVec3::new(0.5, 1., 0.5);
            let pose = AnimalPose { position, yaw: 0. };
            world.spawn((look.clone(), pose, act));
            session.field_frame(Some(true), ground + IVec3::Y);
            let world = session.0.world_mut();
            let sent: Vec<_> =
                world.resource_mut::<Messages<HoldUse>>().drain().collect();
            let started = sent.iter().any(|it| matches!(it, HoldUse::Start(_)));
            assert_eq!(started, starts, "{item} at {act:?}");
            let told = world.resource::<Notice>().key().is_some();
            assert_eq!(told, notice, "{item} at {act:?}");
        }
        let mut session = crate::tests::Harness::field_scene("simple-bow");
        session
            .0
            .insert_resource(Arms(Some(Carrying { look, seconds: 9 })));
        assert_eq!(session.field_frame(Some(true), ground), []);
        assert_eq!(session.field_frame(None, ground), []);
        let world = session.0.world_mut();
        // Holding the button asks only once.
        assert_eq!(
            world.resource_mut::<Messages<SetDown>>().drain().count(),
            1
        );
        assert_eq!(
            world.resource_mut::<Messages<HoldUse>>().drain().count(),
            0
        );
        // The pack stays shut for both arms, but another slot may be chosen.
        let mut state = SystemState::<Actions<'_>>::new(world);
        let mut actions = state.get_mut(world).unwrap();
        actions.send(InventoryAction::Drop { all: true });
        actions.send(InventoryAction::Select(3));
        let player = world.resource::<ClientInventory>();
        assert!(player.inventory.hotbar[0].is_some());
        assert_eq!(player.inventory.selected, 3);
        let mut sent = world.resource_mut::<Messages<InventoryRequest>>();
        assert_eq!(sent.drain().count(), 1);
    }

    /// An animal under the crosshair hides all blocks and water behind it from both hands,
    /// also where no arm reaches the animal. Food, bows and spears need none of them.
    #[test]
    fn an_animal_hides_what_is_behind_it() {
        use voxelith_core::{CellState, ChunkPos, LocalIndex, Sex};
        use voxelith_protocol::{
            AnimalAct, AnimalLook, AnimalPose, BlockBatch, TerrainEvent,
        };
        let field = Harness::FIELD;
        // The block under the crosshair, the hand, and whether that needs the block.
        for (block, target, item, needs_block) in [
            ("chest", field, "planks", true),
            ("chest", field, "", true),
            ("door-east", field, "planks", true),
            ("door-east", field, "", true),
            ("hay-bed-head", field, "", true),
            ("trough", field, "dry-grass", true),
            ("granite", field, "planks", true),
            ("fire-pit", field, "log-willow", true),
            ("", IVec3::new(7, 5, 5), "", true),
            ("", IVec3::new(4, 4, 5), "carrot-seeds", true),
            ("", IVec3::new(4, 4, 5), "compost", true),
            ("", IVec3::new(4, 4, 5), "cooking-pot-water", true),
            ("", IVec3::new(10, 4, 5), "cooking-pot", true),
            ("", IVec3::new(10, 4, 5), "fishing-rod", true),
            ("granite", field, "blueberry", false),
            ("granite", field, "simple-bow", false),
            ("granite", field, "stone-spear", false),
        ] {
            // Without an animal, and with one within and beyond the reach of an arm.
            for (height, animal) in [(1.5, false), (1.5, true), (4., true)] {
                let hand = if item.is_empty() { "stick" } else { item };
                let mut session = Harness::field_scene(hand);
                let world = session.0.world_mut();
                let content = Arc::clone(&world.resource::<ClientContent>().0);
                // A door fills only one side of its cell.
                let mut spot = target.as_dvec3() + DVec3::new(0.5, 0., 0.5);
                if !block.is_empty() {
                    let code = format!("base:{block}");
                    let block = content.blocks.id(&code).unwrap();
                    let shape = &content.blocks.def(block).unwrap().shape;
                    let part = shape.collision_boxes().next().unwrap();
                    let part = part.to_aabb(BlockPos(target));
                    spot = ((part.min + part.max) / 2.).with_y(spot.y);
                    let at = LocalIndex::new(4, 4, 5);
                    let chunk = ChunkPos(IVec3::ZERO);
                    let changes = vec![(at, CellState::from(block))];
                    let batch = BlockBatch { chunk, changes };
                    world.write_message(TerrainEvent::Batch(batch));
                }
                let mut player = world.resource_mut::<ClientInventory>();
                if item.is_empty() {
                    player.inventory.hotbar[0] = None;
                }
                let arrow = content.items.id("base:arrow").unwrap();
                let arrow = ItemStack::fresh(arrow, 1, &content);
                player.inventory.backpack[0] = arrow;
                if animal {
                    let look = AnimalLook::builder()
                        .species("base:chicken".into())
                        .sex(Sex::Female)
                        .grown(true)
                        .build();
                    let position = spot + DVec3::Y;
                    let pose = AnimalPose { position, yaw: 0. };
                    world.spawn((look, pose, AnimalAct::Idle));
                }
                let eye = spot + DVec3::Y * height;
                let asked = session.frame_above(Some(true), eye).len();
                let world = session.0.world_mut();
                let opened = world
                    .resource_mut::<Messages<InventoryRequest>>()
                    .drain()
                    .count();
                let started = world
                    .resource_mut::<Messages<HoldUse>>()
                    .drain()
                    .filter(|it| matches!(it, HoldUse::Start(_)))
                    .count();
                let case = format!("{item} at {block} {target}, {height} up");
                let aim = *world.resource::<Aim>();
                assert_eq!(
                    matches!(aim, Aim::Animal { .. }),
                    animal,
                    "{case}: {:?}",
                    aim.sighted()
                );
                assert_eq!(aim.sighted().is_some(), animal && height < 2.);
                assert_eq!(
                    asked + opened + started > 0,
                    !animal || !needs_block,
                    "{case}, animal: {animal}"
                );
            }
        }
    }

    /// A rod throws its line only at water. Once that is out, every click pulls it in, whatever
    /// is under the crosshair, and only the rod does either.
    #[test]
    fn a_rod_casts_and_reels_by_clicks() {
        use voxelith_core::Plenty;
        use voxelith_protocol::{Angler, Hook, PlayerName};
        let water = IVec3::new(10, 4, 5);
        let ripe = IVec3::new(7, 5, 5);
        let mut session = Harness::field_scene("fishing-rod");
        let world = session.0.world_mut();
        let content = &world.resource::<ClientContent>().0;
        let dough = content.items.id("base:dough").unwrap();
        let stack = ItemStack::fresh(dough, 2, content);
        let mut player = world.resource_mut::<ClientInventory>();
        player.inventory.offhand = stack;
        let held = player.inventory.hotbar[0];
        let click = |session: &mut Harness, at: IVec3| {
            let sent = session.field_frame(Some(true), at);
            assert_eq!(session.field_frame(None, at), [], "one per click");
            session.field_frame(Some(false), at);
            sent
        };
        let sent = click(&mut session, water);
        let cast = LineRequest::Cast {
            yaw: 0.,
            pitch: -std::f32::consts::FRAC_PI_2,
            slot: Hotbar(0),
            rod: held.unwrap(),
            bait: Some(dough),
        };
        assert_eq!(sent, [FieldEffect::Line(cast)]);
        let world = session.0.world_mut();
        world.resource_mut::<ClientInventory>().inventory.offhand = None;
        assert_eq!(click(&mut session, Harness::FIELD), []);
        let line = Angler::builder()
            .float(water.as_dvec3())
            .plenty(Plenty::Many)
            .hook(Hook::Bare)
            .build();
        let own = PlayerName("Player".into());
        let own = session.0.world_mut().spawn((own, line)).id();
        for at in [water, Harness::FIELD, ripe] {
            let reel = FieldEffect::Line(LineRequest::Reel);
            assert_eq!(click(&mut session, at), [reel], "{at}");
        }
        // Something else in the hand has nothing to do with the line.
        let world = session.0.world_mut();
        let mut player = world.resource_mut::<ClientInventory>();
        let rod = player.inventory.hotbar[0].take();
        assert_eq!(click(&mut session, ripe), [FieldEffect::Use(ripe)]);
        // Neither has a rod in the other hand.
        let world = session.0.world_mut();
        world.despawn(own);
        let mut player = world.resource_mut::<ClientInventory>();
        player.inventory.offhand = rod;
        assert_eq!(click(&mut session, water), []);
    }

    /// Whoever misses the water with a rod does not eat the raw meat on the way to the hook.
    #[test]
    fn nobody_eats_the_bait_beside_a_rod() {
        for (main, eats) in [("fishing-rod", false), ("stick", true)] {
            let mut session = Harness::field_scene(main);
            let world = session.0.world_mut();
            let content = &world.resource::<ClientContent>().0;
            let meat = content.items.id("base:raw-meat").unwrap();
            let meat = ItemStack::fresh(meat, 2, content);
            let mut player = world.resource_mut::<ClientInventory>();
            player.inventory.offhand = meat;
            player.mode = GameMode::Survival;
            session.field_frame(Some(true), Harness::FIELD);
            let world = session.0.world_mut();
            let mut sent = world.resource_mut::<Messages<HoldUse>>();
            let bites = sent
                .drain()
                .filter(|it| matches!(it, HoldUse::Start(_)))
                .count();
            assert_eq!(bites, usize::from(eats), "{main}");
        }
    }

    /// Whatever is nearer than the animal and there for a click still gets it. Grass and
    /// growing crops leave the animal to the hands, and what is behind it stays hidden.
    #[test]
    fn an_animal_hides_nothing_in_front_of_it() {
        use voxelith_core::{CellState, ChunkPos, LocalIndex, Sex};
        use voxelith_protocol::{
            AnimalAct, AnimalLook, AnimalPose, BlockBatch, TerrainEvent,
        };
        // The block in the field, the hand, and whether the block takes the click.
        for (block, item, takes) in [
            ("crop-carrot-6", "", true),
            ("crop-carrot-6", "stone-spear", true),
            ("wild-carrot", "", true),
            ("berry-bush-blueberry-ripe", "", true),
            ("door", "", true),
            ("sign", "", true),
            ("crop-carrot-3", "", false),
            ("wild-carrot-young", "", false),
            ("grass-short", "", false),
        ] {
            // Behind the block, in front of it, and nowhere.
            for z in [Some(4.), Some(6.4), None] {
                let mut session = Harness::field_scene("stick");
                let world = session.0.world_mut();
                let content = Arc::clone(&world.resource::<ClientContent>().0);
                let block = content.blocks.id(&format!("base:{block}"));
                let batch = BlockBatch {
                    chunk: ChunkPos(IVec3::ZERO),
                    changes: vec![(
                        LocalIndex::new(7, 5, 5),
                        CellState::from(block.unwrap()),
                    )],
                };
                world.write_message(TerrainEvent::Batch(batch));
                let item = content.items.id(&format!("base:{item}"));
                let stack =
                    item.and_then(|item| ItemStack::fresh(item, 1, &content));
                world.resource_mut::<ClientInventory>().inventory.hotbar[0] =
                    stack;
                if let Some(z) = z {
                    let look = AnimalLook::builder()
                        .species("base:chicken".into())
                        .sex(Sex::Female)
                        .grown(true)
                        .build();
                    let position = DVec3::new(7.5, 5., z);
                    let pose = AnimalPose { position, yaw: 0. };
                    world.spawn((look, pose, AnimalAct::Idle));
                }
                // Look level through the middle of the plant.
                let eye = DVec3::new(7.5, 5.3, 7.3);
                let pose = PlayerPose::builder()
                    .position(eye - DVec3::Y * PlayerPose::EYE_HEIGHT)
                    .yaw(0.)
                    .pitch(0.)
                    .build();
                let asked = session.field_look(Some(true), pose);
                let world = session.0.world_mut();
                let opened = world.resource_mut::<Messages<OpenScreen>>();
                let used = asked.len() + opened.len();
                let aim = *world.resource::<Aim>();
                let case = format!("{block:?}, {stack:?}, animal at {z:?}");
                let first = takes && z.is_none_or(|z| z < 5.);
                assert_eq!(used > 0, first, "{case}");
                assert_eq!(
                    matches!(aim, Aim::Animal { .. }),
                    z.is_some() && !first,
                    "{case}"
                );
            }
        }
    }

    /// Everything that a click at a block could change on the server.
    type Traces = (Vec<Option<BlockId>>, Inventory);

    impl Harness {
        /// Read what a click at this cell could change.
        fn traces(server: &mut App, pos: BlockPos) -> Traces {
            use voxelith_server::{ChunkMap, PlayerInventory};
            let world = server.world_mut();
            let mut players = world.query::<&PlayerInventory>();
            let mut inventory =
                players.single(world).unwrap().inventory.clone();
            // Food ages all the time.
            for stack in inventory.hotbar.iter_mut().flatten() {
                stack.spoil = None;
            }
            let chunks = world.resource::<ChunkMap>();
            let cells = [IVec3::ZERO, IVec3::Y, IVec3::NEG_Y];
            let cells = cells.map(|side| chunks.block(BlockPos(pos.0 + side)));
            (cells.into(), inventory)
        }

        /// Put one block and one stack in place on the server, and wait for the client.
        fn stage(
            (app, server): (&mut App, &mut App),
            pos: BlockPos,
            block: BlockId,
            held: Option<ItemStack>,
        ) {
            use voxelith_core::CellState;
            use voxelith_server::{
                ChunkMap, ItemBody, PlayerInventory, PlayerVitals,
            };
            let content =
                Arc::clone(&app.world().resource::<ClientContent>().0);
            let blocks = &content.blocks;
            let id = |code: &str| blocks.id(&format!("base:{code}")).unwrap();
            let def = blocks.def(block).unwrap();
            let raw = content.kiln.is_some()
                && def.craft.as_ref().is_some_and(|it| it.fires_into.is_some());
            let world = server.world_mut();
            let mut bodies = world.query_filtered::<Entity, With<ItemBody>>();
            let bodies: Vec<_> = bodies.iter(world).collect();
            for body in bodies {
                world.despawn(body);
            }
            // Nothing but air first, so that no fire and no farm remembers the last case.
            let side = if raw { id("granite") } else { BlockId::AIR };
            let sides = [IVec3::X, IVec3::NEG_X, IVec3::Z, IVec3::NEG_Z];
            let support = if def.shape.is_plant() {
                id("farmland-low")
            } else {
                id("granite")
            };
            let half = def.partner();
            let cell = CellState {
                block,
                inner: def.is_kiln().then(|| id("flowerpot-raw")),
            };
            let cells = [IVec3::Y, IVec3::ZERO, IVec3::NEG_Y]
                .map(|at| (at, BlockId::AIR.into()))
                .into_iter()
                .chain(sides.map(|at| (at, side.into())))
                .chain([(IVec3::NEG_Y, support.into()), (IVec3::ZERO, cell)])
                .chain(half.map(|it| (it.side.normal(), it.block.into())));
            // Without its chimney a furnace goes out by itself.
            let furnace = content.fire.unwrap().bloomery.unwrap();
            let furnace = [furnace.cold, furnace.lit]
                .contains(&block)
                .then_some((IVec3::Y, furnace.chimney.into()));
            // Half of the other furnace is enough to click on.
            let retort = content.fire.unwrap().retort.unwrap();
            let grate = [retort.cold, retort.lit].contains(&block);
            let casket = grate.then_some((IVec3::Y, retort.casket.into()));
            let below = (block == retort.casket)
                .then_some((IVec3::NEG_Y, retort.cold.into()));
            let cells = cells.chain(furnace).chain(casket).chain(below);
            // A roof, because the rain would put the fires out in the middle of a case.
            let roof = (IVec3::Y * 5, id("granite").into());
            for (at, cell) in cells.chain([roof]) {
                let at = BlockPos(pos.0 + at);
                assert!(ChunkMap::set_block(world, at, cell));
            }
            // Every fire has fuel, so that a cold one can be lit.
            let mut chunks = world.resource_mut::<ChunkMap>();
            let chunk = chunks.0.get_mut(&pos.chunk()).unwrap();
            let own = if block == retort.casket {
                BlockPos(pos.0 + IVec3::NEG_Y)
            } else {
                pos
            };
            match chunk.fires.get_mut(&own.local()) {
                Some(FireState::Retort(inside)) => {
                    let stack = |code: &str, count| {
                        let item = content.items.id(&format!("base:{code}"));
                        ItemStack::fresh(item.unwrap(), count, &content)
                    };
                    inside.fuel_hours = 3.;
                    inside.goods = stack("iron-ingot", 5);
                    inside.carbon = stack("charcoal", 5);
                    inside.sealed = block == retort.lit;
                },
                Some(FireState::Bloomery(inside)) => {
                    let stack = |code: &str, count| {
                        let item = content.items.id(&format!("base:{code}"));
                        ItemStack::fresh(item.unwrap(), count, &content)
                    };
                    let lit = content.fire.unwrap().is_lit(block);
                    inside.hours_left = if lit == Some(true) { 3. } else { 0. };
                    inside.ore = stack("iron-nugget", 20);
                    inside.coal = stack("charcoal", 1);
                },
                Some(fire) => {
                    if let Some(coals) = fire.coals_mut() {
                        coals.fuel_hours = 3.;
                    }
                },
                None => {},
            }
            let mut inventory = Inventory::default();
            inventory.hotbar[0] = held;
            let mut players =
                world.query::<(&mut PlayerInventory, &mut PlayerVitals)>();
            let (mut owner, mut life) = players.single_mut(world).unwrap();
            owner.mode = GameMode::Survival;
            owner.inventory = inventory.clone();
            life.vitals = Vitals::fresh();
            server.update();
            app.update();
            let mut local = app.world_mut().resource_mut::<ClientInventory>();
            local.mode = GameMode::Survival;
            local.inventory = inventory;
        }
    }

    /// Click with every kind of thing at every kind of block. The server has to do what the
    /// client asks for, and must not have anything to do that the client leaves out.
    #[test]
    fn both_ends_agree_on_every_kind_of_block() {
        use std::collections::BTreeMap;
        use voxelith_core::{BlockDef, Ingredient, WaterUse};
        use voxelith_protocol::{BedNotice, StallView};
        use voxelith_server::ServerPlugin;
        let dir = tempfile::tempdir().unwrap();
        let (mut app, mut server, pos) = Harness::placement_scene(dir.path());
        let content = Arc::clone(&app.world().resource::<ClientContent>().0);
        // One block for each role, and for each station and each stage with other rules.
        let form = |id, def: &BlockDef| {
            if def.is_kiln() || def.fluid {
                return def.code.clone();
            }
            let grows = def.crop().map(|crop| crop.stage(id).is_some());
            format!("{} {grows:?}", def.shape.is_plant())
        };
        let mut kinds = BTreeMap::new();
        for (id, def) in content.blocks.iter().skip(1) {
            if def.water == WaterUse::Needs {
                continue;
            }
            let works = content.processing.at(id).map(|it| it.id);
            let works: Vec<_> = works.collect();
            let role = content.role(id);
            let kind = format!("{role:?} {works:?} {}", form(id, def));
            kinds.entry(kind).or_insert(id);
        }
        let items = [
            "",
            "4 stick",
            "32 stick",
            "torch",
            "bow-drill",
            "compost",
            "ash",
            "cooking-pot",
            "cooking-pot-water",
            "stone-hammer",
            "stone-hoe",
            "stone-knife",
            "1 dry-grass",
            "32 dry-grass",
            "1 grain",
            "32 grain",
            "flower-poppy",
            "16 log-willow",
            "planks",
            "4 bolete",
            "honeycomb",
            "bowl",
        ];
        let mut state =
            SystemState::<(Interaction<'_, '_>, TerrainQuery<'_>)>::new(
                app.world_mut(),
            );
        let slot = Hotbar(0);
        let key = Some(MouseButton::Right.into());
        // Straight above the cell.
        let pose = PlayerPose::builder()
            .position(pos.0.as_dvec3() + DVec3::new(0.5, 0.5, 0.5))
            .yaw(0.)
            .pitch(-std::f32::consts::FRAC_PI_2)
            .build();
        let mut odd = Vec::new();
        let (mut clicks, mut holds) = (0, 0);
        for (kind, &block) in &kinds {
            let def = content.blocks.def(block).unwrap();
            for name in items {
                let (count, code) = name.split_once(' ').unwrap_or(("1", name));
                let item = content.items.id(&format!("base:{code}"));
                assert_eq!(item.is_none(), name.is_empty(), "{name}");
                let held = item.and_then(|item| {
                    ItemStack::fresh(item, count.parse().unwrap(), &content)
                });
                Harness::stage((&mut app, &mut server), pos, block, held);
                let world = app.world_mut();
                // The request of the last case can still be there.
                world.resource_mut::<Messages<Interact>>().clear();
                let (mut input, terrain) = state.get_mut(world).unwrap();
                let face = Face::Up;
                let hit = (!def.fluid).then_some(RayHit { pos, face });
                *input.pressed.active.progress = UseProgress::Idle;
                input.target.update(hit, &terrain);
                input.right_click(hit, &pose, &terrain, Action::Use, key);
                let press = input.pressed.active.progress.press();
                let hold = press.is_some_and(|press| {
                    let target = press.action.target();
                    assert!(target.is_none_or(|at| at == pos));
                    target.is_some()
                });
                *input.pressed.active.progress = UseProgress::Idle;
                let sent: Vec<_> = world
                    .resource_mut::<Messages<Interact>>()
                    .drain()
                    .collect();
                assert!(sent.iter().all(|it| it.pos == pos && it.slot == slot));
                let click = !sent.is_empty();
                // Placing, opening and biting are other requests.
                world.resource_mut::<Messages<PlaceBlock>>().clear();
                world.resource_mut::<Messages<InventoryRequest>>().clear();
                world.resource_mut::<Messages<HoldUse>>().clear();
                world.resource_mut::<Messages<BedNotice>>().clear();
                world.resource_mut::<Messages<StallView>>().clear();
                // Ask the server for the click whether or not the client would.
                let before = Harness::traces(&mut server, pos);
                world.write_message(
                    Interact::builder()
                        .pos(pos)
                        .slot(slot)
                        .expected_item(item)
                        .build(),
                );
                app.update();
                server.update();
                app.update();
                // By day a bed only answers.
                let mut told =
                    app.world_mut().resource_mut::<Messages<BedNotice>>();
                let told = told.drain().count() > 0;
                // A trader only shows the goods.
                let mut shown =
                    app.world_mut().resource_mut::<Messages<StallView>>();
                let told = told || shown.drain().count() > 0;
                let done = told || Harness::traces(&mut server, pos) != before;
                let case = format!("{name:?} at {} ({kind})", def.code);
                if done != click {
                    odd.push(format!("click: client {click}, {case}"));
                }
                clicks += usize::from(click && done);
                // Only these have anything to go on with at a block.
                let feeds = held.is_some_and(|held| {
                    held.usable_tool(&content.items)
                        == Some(ToolKind::Firestarter)
                        || content.processing.at(block).any(|it| {
                            it.input.is_some_and(|input| {
                                let input: Ingredient = input.item;
                                input.accepts(held, &content.items)
                            })
                        })
                });
                assert!(feeds || !hold, "{case}");
                if !feeds {
                    continue;
                }
                Harness::stage((&mut app, &mut server), pos, block, held);
                let before = Harness::traces(&mut server, pos);
                let target = Some(pos);
                let start = HoldUse::Start(Hold {
                    slot,
                    target,
                    press: 1,
                });
                app.world_mut().write_message(start);
                app.update();
                // Any longer, and plants would grow meanwhile.
                let longest = content.processing.at(block);
                let longest = longest.map(|it| it.duration).max();
                let longest =
                    longest.unwrap_or_default().max(FireState::IGNITE_DURATION);
                let ticks = longest.as_nanos() / ServerPlugin::TICK.as_nanos();
                let done = (0..ticks + 2).any(|_| {
                    server.update();
                    Harness::traces(&mut server, pos) != before
                });
                app.world_mut().write_message(HoldUse::Cancel);
                if done != hold {
                    odd.push(format!("hold: client {hold}, {case}"));
                }
                holds += usize::from(hold && done);
            }
        }
        assert!(odd.is_empty(), "{odd:#?}");
        // The table is no proof if nothing of it has happened.
        assert!(kinds.len() >= 40, "{}", kinds.len());
        assert!(clicks >= 60 && holds >= 10, "{clicks} and {holds}");
    }
}
