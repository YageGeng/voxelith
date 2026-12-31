//! Ray selection, wireframe geometry and the current interaction target.
use bevy::{ecs::system::SystemParam, math::DVec3, prelude::*};
use voxelith_core::{
    Aabb, BarrelAction, BarrelClick, BarrelStop, BlockId, BlockPos, BlockRole,
    BloomeryAction, BloomeryStop, BloomeryView, Cast, Casting, CellState,
    Chamber, Content, DomeAction, DomeDef, DomeStop, DomeView, Face,
    ForgeAction, ForgeStop, ForgeView, Hearth, HearthView, HeldSlot,
    Individual, Inventory, ItemId, ItemStack, KilnAction, KilnStep, Lighter,
    MasonryFlaw, PileAction, PitAction, PourStop, PowerLand, Process,
    ProcessId, Quench, QuenchStop, Ray, RayHit, Retort, RetortAction,
    RetortSpot, RetortStop, RetortView, ShapeBox, Strap, StrapAction,
    StrapStop, UseAction, WeaponDef,
};
use voxelith_protocol::{AnimalAct, FirePit, PlayerPose};

use super::Pointer;
use crate::{
    ClientClock, ClientContent,
    animals::{Quarry, Sighted},
    barrels::Barrels,
    blanks::{Blanks, LiveBlank},
    casts::Casts,
    chunks::TerrainQuery,
    fires::{ClientFire, Pits},
    render::RenderOrigin,
    shafts::Drivetrain,
    smithing::Anvils,
};

/// Keep world-to-render conversion local to the selection wireframe.
#[derive(SystemParam)]
pub(super) struct Outline<'w, 's> {
    origin: Res<'w, RenderOrigin>,
    gizmos: Gizmos<'w, 's>,
    // Reuse the target's box storage across frames.
    boxes: Local<'s, Vec<Aabb>>,
}

impl Outline<'_, '_> {
    /// Stands out from any rock and any brick.
    const GAP: Color = Color::srgb(1., 0.45, 0.1);

    /// Enclose all parts once so the wireframe and crack share world-space bounds.
    pub(super) fn bounds(boxes: &[Aabb]) -> Option<Aabb> {
        boxes.iter().copied().reduce(|a, b| Aabb {
            min: a.min.min(b.min),
            max: a.max.max(b.max),
        })
    }

    /// Preserve the clearance on thin layers and subtract the origin before narrowing.
    pub(super) fn transform(
        origin: &RenderOrigin,
        bounds: Aabb,
        clearance: f32,
    ) -> Transform {
        let center = origin.relative((bounds.min + bounds.max) * 0.5);
        let size = (bounds.max - bounds.min).as_vec3() + clearance;
        Transform::from_translation(center).with_scale(size)
    }

    /// Outline the same geometry as the ray, including synthetic border walls.
    ///
    /// The reach of the next stroke on a blank gets the outline to itself.
    pub(super) fn draw(
        &mut self,
        hit: RayHit,
        stroke: Option<ShapeBox>,
        terrain: &TerrainQuery<'_>,
    ) -> Option<Aabb> {
        self.boxes.clear();
        terrain.selection_boxes(hit.pos, &mut self.boxes);
        let bounds = Self::bounds(&self.boxes)?;
        let framed = stroke.map_or(bounds, |stroke| stroke.to_aabb(hit.pos));
        self.gizmos
            .cube(Self::transform(&self.origin, framed, 0.), Color::BLACK);
        Some(bounds)
    }

    /// Mark the cell in which a furnace still lacks a block of its walls.
    pub(super) fn gap(&mut self, aim: &Aim) {
        let (Aim::Retort {
            grate,
            flaw: Some(MasonryFlaw::Wall(step)),
            ..
        }
        | Aim::Dome {
            hearth: grate,
            flaw: Some(MasonryFlaw::Wall(step)),
            ..
        }) = *aim
        else {
            return;
        };
        let cell = ShapeBox::FULL.to_aabb(BlockPos(grate.0 + step));
        let frame = Self::transform(&self.origin, cell, -0.02);
        self.gizmos.cube(frame, Self::GAP);
    }
}

/// Share the current ray with the HUD even while no button is down.
#[derive(Resource, Default, Clone, Copy, PartialEq)]
pub(crate) enum Aim {
    #[default]
    Other,
    Ripe(BlockPos),
    /// A cutting, which grows or withers by itself.
    Cutting {
        pos: BlockPos,
        block: BlockId,
    },
    /// A fire pit or an oven.
    Pit {
        pos: BlockPos,
        kind: Hearth,
        lit: bool,
        replica: Option<FirePit>,
    },
    /// A furnace for steel, by its grate or by the casket above that.
    Retort {
        grate: BlockPos,
        spot: RetortSpot,
        lit: bool,
        replica: Option<FirePit>,
        /// What is wrong with the walls and the door, as far as the client sees them.
        flaw: Option<MasonryFlaw>,
    },
    /// The hearth of a walled kiln.
    Dome {
        hearth: BlockPos,
        lit: bool,
        replica: Option<FirePit>,
        /// What is wrong with the walls and the door, as far as the client sees them.
        flaw: Option<MasonryFlaw>,
        chamber: Chamber,
    },
    /// Something to work at, or that is busy with what is in there.
    Station {
        pos: BlockPos,
        block: BlockId,
    },
    /// A raw piece of pottery or a kiln, and what it needs next.
    Kiln {
        pos: BlockPos,
        block: BlockId,
        step: KilnStep,
    },
    /// A pile of firewood, cold or burning.
    Pile {
        pos: BlockPos,
        block: BlockId,
        /// Something else is under the crosshair, which only covers the pile.
        buried: bool,
    },
    /// A mould with or without metal in it.
    Mould {
        pos: BlockPos,
        block: BlockId,
    },
    /// Bellows, and what keeps them from blowing into a forge.
    Bellows {
        pos: BlockPos,
        block: BlockId,
        flaw: Option<&'static str>,
    },
    /// A barrel with or without anything in it.
    Barrel {
        pos: BlockPos,
        block: BlockId,
    },
    /// Something with slots.
    Container {
        pos: BlockPos,
        block: BlockId,
    },
    /// Either half of something that opens and closes, or of a bed.
    Fixture(BlockPos),
    /// A shaft or a gear, which hands do nothing with.
    Shaft(BlockPos),
    /// A gearbox or some cams, which only change while they stand still.
    Lever(BlockPos),
    /// A pulley with or without a strap.
    Pulley(BlockPos),
    /// A home of bees that has nothing to take yet.
    Hive {
        pos: BlockPos,
        block: BlockId,
    },
    /// A trap that has fallen shut, with whatever sits in it.
    Trap {
        pos: BlockPos,
        block: BlockId,
    },
    /// An animal in front of every solid block, and whether an arm reaches it.
    Animal {
        sighted: Sighted,
        near: bool,
    },
    /// Something to write on.
    Sign {
        pos: BlockPos,
        block: BlockId,
    },
    /// Either half of the place of a trader.
    Trader {
        pos: BlockPos,
        block: BlockId,
    },
    /// Any part of a column that grows at the top and falls from the bottom.
    Column(BlockId),
    /// Any part of a rope that grows at the bottom and falls from the top.
    Rope(BlockId),
    /// Farmland, seen from the soil itself or from the plant on it.
    Field {
        /// The one of the two that is under the crosshair.
        pos: BlockPos,
        soil: BlockPos,
        block: BlockId,
        above: CellState,
        /// A pot of water reaches the soil from here.
        watered: bool,
    },
    /// A crop that nobody sowed, called by the name of its ripe form.
    Wild {
        pos: BlockPos,
        name: BlockId,
        ripe: bool,
    },
    /// A pot with whatever stands in it.
    Pot {
        pos: BlockPos,
        cell: CellState,
    },
    Blank {
        pos: BlockPos,
        live: LiveBlank,
    },
    /// An anvil with whatever lies on it.
    Anvil {
        pos: BlockPos,
        block: BlockId,
        stack: Option<ItemStack>,
    },
    /// A block that some tool turns into another, and what stands on it.
    Workable {
        pos: BlockPos,
        block: BlockId,
        above: CellState,
    },
}

impl Aim {
    /// Find the animal here that a hand can reach.
    pub(super) fn sighted(&self) -> Option<Sighted> {
        match self {
            Self::Animal {
                sighted,
                near: true,
            } => Some(*sighted),
            _ => None,
        }
    }

    /// Find the animal here on which this can be done, as the server will.
    pub(super) fn subject(&self, action: UseAction) -> Option<Entity> {
        let dead = matches!(action, UseAction::Butcher(_));
        let animal = self.sighted().filter(|it| it.dead == dead)?;
        let willing = match action {
            UseAction::Milk(_) => animal.care.is_some_and(|care| care.milk),
            UseAction::Shear(_) => {
                !animal.taken && animal.care.is_some_and(|care| care.shear)
            },
            UseAction::Hang(_) => animal.care.is_some_and(|care| {
                !care.bell && Individual::is_owned(care.generation, care.led)
            }),
            _ => true,
        };
        willing.then_some(animal.entity)
    }
}

/// Resolve what the crosshair points at from terrain and replicated pits.
#[derive(SystemParam)]
pub(super) struct Targeting<'w, 's> {
    pub(super) content: Res<'w, ClientContent>,
    fire: Res<'w, ClientFire>,
    pub(super) aim: ResMut<'w, Aim>,
    pits: Pits<'w, 's>,
    pub(super) blanks: Res<'w, Blanks>,
    anvils: Res<'w, Anvils>,
    /// Tells how much heat is left in hot metal.
    pub(super) clock: Res<'w, ClientClock>,
    casts: Res<'w, Casts>,
    barrels: Res<'w, Barrels>,
    /// What is beside the target.
    land: TerrainQuery<'w>,
    pub(super) train: Drivetrain<'w, 's>,
    pub(super) quarry: Quarry<'w, 's>,
}

impl Pointer<'_, '_> {
    /// Stop at the first surface even when its centre is outside edit reach.
    pub(super) fn target(
        pose: &PlayerPose,
        dir: DVec3,
        boxes: impl Fn(BlockPos, &mut Vec<Aabb>) -> BlockPos,
    ) -> Option<RayHit> {
        pose.ray(dir)
            // Charge reach and edits against the pad's owner, not its supporting water.
            .cast(boxes)
            .filter(|hit| pose.can_reach(hit.pos))
    }

    /// Find the surface of the water under the crosshair, which any other block hides.
    pub(super) fn water(
        pose: &PlayerPose,
        terrain: &TerrainQuery<'_>,
    ) -> Option<BlockPos> {
        let hit = Self::target(pose, pose.look(), |pos, out| {
            if terrain.fluid(pos) {
                out.push(ShapeBox::FULL.to_aabb(pos));
                pos
            } else {
                terrain.selection_boxes(pos, out)
            }
        });
        hit.map(|hit| hit.pos).filter(|&pos| terrain.fluid(pos))
    }
}

/// The land around as shafts see it.
struct Yard<'a, 'w, 's> {
    terrain: &'a TerrainQuery<'w>,
    train: &'a Drivetrain<'w, 's>,
}

impl PowerLand for Yard<'_, '_, '_> {
    /// Read a cell.
    fn block(&self, pos: BlockPos) -> Option<BlockId> {
        Some(self.terrain.cell(pos)?.block)
    }

    /// Ask the pulley itself.
    fn strap(&self, pos: BlockPos) -> Option<Strap> {
        self.train.strap(pos)
    }
}

impl Targeting<'_, '_> {
    /// Ask what a block is there for, as the server does.
    pub(super) fn role(&self, block: BlockId) -> BlockRole {
        self.content.0.role(block)
    }

    /// Resolve the ray once for both held-use validation and the selection label.
    pub(super) fn update(
        &mut self,
        hit: Option<RayHit>,
        terrain: &TerrainQuery<'_>,
    ) {
        let target = hit.and_then(|hit| {
            let pos = hit.pos;
            let block = terrain.target(pos)?;
            let role = self.role(block);
            if role == BlockRole::Berries {
                return Some(Aim::Ripe(pos));
            }
            // Whatever grows on farmland belongs to it.
            if let Some(aim) = self.field(pos, block, terrain) {
                return Some(aim);
            }
            match role {
                BlockRole::Berries | BlockRole::Harvest | BlockRole::Field => {
                    None
                },
                BlockRole::Plain => {
                    let turns = self.content.0.power.part(block).is_some();
                    turns.then_some(Aim::Shaft(pos))
                },
                BlockRole::Cutting => Some(Aim::Cutting { pos, block }),
                BlockRole::Hive => Some(Aim::Hive { pos, block }),
                BlockRole::Station => Some(Aim::Station { pos, block }),
                BlockRole::Container => Some(Aim::Container { pos, block }),
                BlockRole::Door | BlockRole::Bed => Some(Aim::Fixture(pos)),
                BlockRole::Lever => Some(Aim::Lever(pos)),
                BlockRole::Pulley => Some(Aim::Pulley(pos)),
                BlockRole::Trap(_) => Some(Aim::Trap { pos, block }),
                BlockRole::Sign => Some(Aim::Sign { pos, block }),
                BlockRole::Trader => Some(Aim::Trader { pos, block }),
                BlockRole::Column => Some(Aim::Column(block)),
                BlockRole::Rope => Some(Aim::Rope(block)),
                BlockRole::Pot => {
                    let cell = terrain.cell(pos)?;
                    Some(Aim::Pot { pos, cell })
                },
                BlockRole::Ground => {
                    let above = CellState::above(pos, |at| terrain.cell(at))?;
                    Some(Aim::Workable { pos, block, above })
                },
                BlockRole::Blank => {
                    let live = *self.blanks.get(pos)?;
                    Some(Aim::Blank { pos, live })
                },
                BlockRole::Anvil => {
                    let stack = self.anvils.get(pos).copied();
                    Some(Aim::Anvil { pos, block, stack })
                },
                BlockRole::Hearth(Hearth::Retort, _) => {
                    self.furnace(pos, RetortSpot::Grate, terrain)
                },
                BlockRole::Hearth(Hearth::Dome, lit) => {
                    let def = self.fire.content.dome?;
                    let blocks = &self.content.0.blocks;
                    let block = |at| Some(terrain.cell(at)?.block);
                    let replica = self.pits.at(pos);
                    let inside = replica.and_then(|it| it.dome);
                    let heat = inside.map_or(0, |it| it.heat);
                    let flaw = def.flaw(pos, blocks, block);
                    Some(Aim::Dome {
                        hearth: pos,
                        lit,
                        replica,
                        flaw: flaw
                            .map_or(Some(MasonryFlaw::Unknown), Result::err),
                        chamber: DomeDef::chamber(pos, heat, blocks, block),
                    })
                },
                BlockRole::Casket => {
                    let grate = BlockPos(pos.0 - IVec3::Y);
                    self.furnace(grate, RetortSpot::Casket, terrain)
                },
                BlockRole::Hearth(kind, lit) => {
                    let replica = self.pits.at(pos);
                    Some(Aim::Pit {
                        pos,
                        kind,
                        lit,
                        replica,
                    })
                },
                BlockRole::Pile => {
                    let buried = false;
                    Some(Aim::Pile { pos, block, buried })
                },
                BlockRole::Mould => Some(Aim::Mould { pos, block }),
                BlockRole::Barrel => Some(Aim::Barrel { pos, block }),
                BlockRole::Bellows => {
                    let ahead = self.content.0.blocks.def(block)?.facing()?;
                    let ahead = Face::from(ahead).normal();
                    let forge = terrain.target(BlockPos(pos.0 + ahead));
                    let flaw = match forge.map(|it| self.role(it)) {
                        Some(BlockRole::Hearth(Hearth::Forge, true)) => None,
                        Some(BlockRole::Hearth(Hearth::Forge, false)) => {
                            Some("bellows.cold")
                        },
                        _ => Some("bellows.stray"),
                    };
                    Some(Aim::Bellows { pos, block, flaw })
                },
                BlockRole::Kiln => {
                    let Content { kiln, blocks, .. } = &*self.content.0;
                    let kiln = kiln.as_ref()?;
                    let step = kiln.step(pos, blocks, |at| terrain.cell(at))?;
                    // Nobody digs a pit for what stands in a walled kiln. Only the label
                    // changes with that, because nothing can be done to it without a pit.
                    let raw = blocks.def(block).and_then(|def| def.fires());
                    let step = match raw {
                        Some((_, needs))
                            if matches!(step, KilnStep::Pit)
                                && self.is_housed(pos, terrain) =>
                        {
                            KilnStep::Dome(needs)
                        },
                        _ => step,
                    };
                    Some(Aim::Kiln { pos, block, step })
                },
            }
        });
        // Nobody sees the kiln itself any more, so its cover tells about it.
        let covers = matches!(target, None | Some(Aim::Workable { .. }));
        let kiln = hit.filter(|_| covers);
        let kiln = kiln.and_then(|hit| self.kiln_below(hit.pos, terrain));
        self.aim.set_if_neq(kiln.or(target).unwrap_or_default());
    }

    /// Find a burning pile right behind a block that covers it.
    fn kiln_below(
        &self,
        cover: BlockPos,
        terrain: &TerrainQuery<'_>,
    ) -> Option<Aim> {
        let block = self.fire.content.charring?.lit;
        // Most people look down at the roof of their kiln.
        let sides = [Face::Down].into_iter().chain(Face::ALL);
        let mut sides = sides.map(|side| BlockPos(cover.0 + side.normal()));
        let pos = sides.find(|&at| terrain.target(at) == Some(block))?;
        Some(Aim::Pile {
            pos,
            block,
            buried: true,
        })
    }

    /// Tell whether a cell is in the chamber around the hearth of a walled kiln.
    fn is_housed(&self, pos: BlockPos, terrain: &TerrainQuery<'_>) -> bool {
        self.fire.content.dome.is_some_and(|def| {
            DomeDef::hearths_around(pos).any(|hearth| {
                let there = terrain.cell(hearth).map(|it| it.block);
                there.is_some_and(|it| def.is_hearth(it))
                    && DomeDef::chamber_around(hearth).any(|at| at == pos)
            })
        })
    }

    /// Decide what a hand does at the hearth of the aimed kiln, or why it does nothing, as the
    /// server will.
    pub(super) fn dome_action(
        &self,
        stack: Option<&ItemStack>,
    ) -> Option<(BlockPos, Result<DomeAction, DomeStop>)> {
        let Aim::Dome {
            hearth,
            lit,
            replica,
            flaw,
            chamber,
        } = *self.aim
        else {
            return None;
        };
        let pit = replica?;
        // The minutes of the fuel travel on their own.
        let mut inside = pit.dome?;
        inside.fuel_hours = f32::from(pit.fuel_minutes) / 60.;
        let view = DomeView::builder()
            .lit(lit)
            .inside(&inside)
            .chamber(chamber)
            .flaw(flaw)
            .build();
        let fire = &self.fire.content;
        let action = fire.work_dome(view, stack, &self.content.0)?;
        Some((hearth, action))
    }

    /// Look at the furnace for steel around a grate.
    fn furnace(
        &self,
        grate: BlockPos,
        spot: RetortSpot,
        terrain: &TerrainQuery<'_>,
    ) -> Option<Aim> {
        let def = self.fire.content.retort?;
        let block = |at| Some(terrain.cell(at)?.block);
        let BlockRole::Hearth(Hearth::Retort, lit) = self.role(block(grate)?)
        else {
            return None;
        };
        let blocks = &self.content.0.blocks;
        let flaw = def.flaw(grate, blocks, block);
        Some(Aim::Retort {
            grate,
            spot,
            lit,
            replica: self.pits.at(grate),
            flaw: flaw.map_or(Some(MasonryFlaw::Unknown), Result::err),
        })
    }

    /// Decide what a hand does at the aimed furnace for steel, or why it does nothing, as the
    /// server will. The place is that of the block under the crosshair.
    pub(super) fn retort_action(
        &self,
        stack: Option<&ItemStack>,
        (tongs, careful): (bool, bool),
    ) -> Option<(BlockPos, Result<RetortAction, RetortStop>)> {
        let Aim::Retort {
            grate,
            spot,
            lit,
            replica,
            flaw,
        } = *self.aim
        else {
            return None;
        };
        let pit = replica?;
        let def = self.fire.content.retort?;
        // The minutes of the fuel travel on their own.
        let inside = Retort {
            fuel_hours: f32::from(pit.fuel_minutes) / 60.,
            ..pit.retort?
        };
        let hours = self.clock.now().total_hours;
        let view = RetortView::builder()
            .spot(spot)
            .lit(lit)
            .inside(&inside)
            .degrees(inside.degrees(&def, lit, hours))
            .flaw(flaw)
            .careful(careful)
            .build();
        let content = &self.content.0;
        let action =
            self.fire.content.work_retort(view, stack, tongs, content)?;
        let pos = match spot {
            RetortSpot::Grate => grate,
            RetortSpot::Casket => BlockPos(grate.0 + IVec3::Y),
        };
        Some((pos, action))
    }

    /// Decide what water does to a stack, as the server will.
    pub(super) fn quench(
        &self,
        stack: &ItemStack,
    ) -> Option<Result<Quench, QuenchStop>> {
        let hours = self.clock.now().total_hours;
        self.content.0.quench(stack, hours)
    }

    /// Decide what a hand does at the aimed forge, or why it does nothing, as the server will.
    pub(super) fn forge_action(
        &self,
        stack: Option<&ItemStack>,
        tongs: bool,
    ) -> Option<(BlockPos, Result<ForgeAction, ForgeStop>)> {
        let Aim::Pit {
            pos,
            kind: Hearth::Forge,
            lit,
            replica,
        } = *self.aim
        else {
            return None;
        };
        // Without its replica nobody knows what lies in there.
        let pit = replica?;
        let forge = pit.forge?;
        let view = ForgeView::builder()
            .lit(lit)
            .fuel(f32::from(pit.fuel_minutes) / 60.)
            .work(forge.work.as_ref())
            .degrees(forge.degrees)
            .build();
        let content = &self.content.0;
        let action =
            self.fire.content.work_forge(view, stack, tongs, content)?;
        Some((pos, action))
    }

    /// Decide what a hand does at the aimed furnace, or why it does nothing, as the server
    /// will.
    pub(super) fn bloomery_action(
        &self,
        stack: Option<&ItemStack>,
        tongs: bool,
    ) -> Option<(BlockPos, Result<BloomeryAction, BloomeryStop>)> {
        let Aim::Pit {
            pos,
            kind: Hearth::Bloomery,
            lit,
            replica,
        } = *self.aim
        else {
            return None;
        };
        let pit = replica?;
        let inside = pit.bloomery?;
        let hours = self.clock.now().total_hours;
        let def = self.fire.content.bloomery?;
        let view = BloomeryView::builder()
            .lit(lit)
            .chimney(pit.chimney)
            .inside(&inside)
            .degrees(inside.degrees(&def, hours))
            .build();
        let content = &self.content.0;
        let action = self
            .fire
            .content
            .work_bloomery(view, stack, tongs, content)?;
        Some((pos, action))
    }

    /// Decide what a stack does to the aimed pile, as the server will.
    pub(super) fn pile_action(
        &self,
        stack: Option<&ItemStack>,
    ) -> Option<(BlockPos, PileAction)> {
        let Aim::Pile {
            pos,
            block,
            buried: false,
        } = *self.aim
        else {
            return None;
        };
        let fires = &self.fire.content;
        let items = &self.content.0.items;
        let action = fires.charring?.choose(block, stack, fires, items)?;
        Some((pos, action))
    }

    /// Name the wood that takes a whole bundle to lay down.
    pub(super) fn firewood(&self) -> Option<ItemId> {
        Some(self.fire.content.charring?.firewood)
    }

    /// Look into the aimed mould.
    pub(super) fn mould(&self) -> Option<(BlockPos, &Casting, Cast)> {
        let Aim::Mould { pos, block } = *self.aim else {
            return None;
        };
        let casting = self.content.0.castings.get(block)?;
        Some((pos, casting, self.casts.at(pos, casting)))
    }

    /// Decide what a hand does at the aimed barrel, or why it does nothing, as the server will.
    pub(super) fn barrel_action(
        &self,
        held: Option<&ItemStack>,
        careful: bool,
    ) -> Option<(BlockPos, Result<BarrelAction, BarrelStop>)> {
        let Aim::Barrel { pos, block } = *self.aim else {
            return None;
        };
        let content = &self.content.0;
        let holds = content.blocks.def(block)?.barrel()?;
        let click = BarrelClick {
            held,
            careful,
            hours: self.clock.now().total_hours,
        };
        let action = self.barrels.at(pos).work(holds, click, content)?;
        Some((pos, action))
    }

    /// Decide what a hand does at a pulley, or why it does nothing, as the server will.
    pub(super) fn strap_action(
        &self,
        held: Option<&ItemStack>,
        pos: BlockPos,
        terrain: &TerrainQuery<'_>,
    ) -> Option<Result<StrapAction, StrapStop>> {
        let yard = Yard {
            terrain,
            train: &self.train,
        };
        Strap::click(held, pos, &self.content.0, &yard)
    }

    /// Tell whether a finished piece can come out of the aimed mould.
    pub(super) fn finished(&self) -> Option<BlockPos> {
        let (pos, casting, cast) = self.mould()?;
        let hours = self.clock.now().total_hours;
        let piece = casting.finished(&cast, hours, &self.content.0);
        piece.is_ok().then_some(pos)
    }

    /// Tell where the crucible in this hand would pour its metal, or why it does not.
    pub(super) fn pouring(
        &self,
        slot: HeldSlot,
        inventory: &Inventory,
    ) -> Option<Result<BlockPos, PourStop>> {
        let (pos, casting, cast) = self.mould()?;
        let hours = self.clock.now().total_hours;
        let hand = (inventory, slot);
        let flows = casting.pouring(&cast, hand, hours, &self.content.0)?;
        Some(flows.map(|_| pos))
    }

    /// Find an animal under the crosshair that no solid block hides, as the server will.
    ///
    /// Grass in front of it hides nothing, or nobody could find what they shot. A ripe crop
    /// or anything else that is there for a click does, if the crosshair hits it first.
    pub(super) fn animal(
        &self,
        hit: Option<RayHit>,
        pose: &PlayerPose,
        terrain: &TerrainQuery<'_>,
    ) -> Option<Aim> {
        let sight = pose.ray(pose.look());
        let animals = &self.content.0.animals;
        // A trap hides what sits in it, and has a label of its own.
        let (max_dist, sighted) =
            self.quarry
                .nearest(animals, &sight, |act| act != AnimalAct::Held)?;
        let way = Ray { max_dist, ..sight };
        let wall = way.cast(|pos, out| {
            terrain.collision_boxes(pos, out);
            pos
        });
        let busy = hit
            .and_then(|hit| terrain.target(hit.pos))
            .is_some_and(|block| self.role(block).takes_clicks());
        // The same ray stops at the block again only if that is nearer than the animal.
        let first = busy
            && way
                .cast(|pos, out| terrain.selection_boxes(pos, out))
                .is_some();
        let near = max_dist <= WeaponDef::REACH;
        let hidden = wall.is_some() || first;
        (!hidden).then_some(Aim::Animal { sighted, near })
    }

    /// Recognize farmland with whatever grows on it, and the crops of the wild.
    fn field(
        &self,
        pos: BlockPos,
        id: BlockId,
        terrain: &TerrainQuery<'_>,
    ) -> Option<Aim> {
        let blocks = &self.content.0.blocks;
        let def = blocks.def(id)?;
        if let Some(wild) = def.crop().and_then(|crop| crop.wild)
            && [wild.ripe, wild.young].contains(&id)
        {
            return Some(Aim::Wild {
                pos,
                name: wild.ripe,
                ripe: wild.ripe == id,
            });
        }
        let soil = if def.fertility().is_some() {
            pos
        } else if def.shape.is_plant() {
            BlockPos(pos.0 - IVec3::Y)
        } else {
            return None;
        };
        let block = terrain.target(soil)?;
        blocks.def(block)?.fertility()?;
        Some(Aim::Field {
            pos,
            soil,
            block,
            above: CellState::above(soil, |at| terrain.cell(at))?,
            watered: blocks.watered(pos, |at| terrain.cell(at)).is_some(),
        })
    }

    /// Translate the latest replica into the same inputs used by the server.
    pub(super) fn pit_action(
        &self,
        stack: Option<&ItemStack>,
    ) -> Option<(BlockPos, PitAction)> {
        let Aim::Pit {
            pos,
            kind,
            lit,
            replica,
        } = *self.aim
        else {
            return None;
        };
        // Whatever is there for metal follows rules of its own.
        if matches!(
            kind,
            Hearth::Forge | Hearth::Bloomery | Hearth::Retort | Hearth::Dome
        ) {
            return None;
        }
        let pit = replica.as_ref();
        let view = HearthView::builder()
            .kind(kind)
            .lit(lit)
            .fuel(pit.map_or(0., |pit| f32::from(pit.fuel_minutes) / 60.))
            .top(pit.and_then(|pit| pit.top.as_ref()))
            .ash(pit.map_or(0, |pit| pit.ash))
            .build();
        let items = &self.content.0.items;
        let action = self.fire.content.choose(view, stack, items)?;
        // A missing replica cannot confirm space over the fire. Fuel and sticks need none.
        if replica.is_none()
            && matches!(action, PitAction::PutRack(_) | PitAction::PutPot(_))
        {
            return None;
        }
        Some((pos, action))
    }

    /// Decide what a stack does to the aimed piece or kiln, as the server will.
    pub(super) fn kiln_action(
        &self,
        stack: Option<&ItemStack>,
    ) -> Option<(BlockPos, KilnAction)> {
        let Aim::Kiln { pos, step, .. } = *self.aim else {
            return None;
        };
        let items = &self.content.0.items;
        Some((pos, step.choose(stack, &self.fire.content, items)?))
    }

    /// Find what a stack or an empty hand is good for at the aimed station.
    pub(super) fn process(
        &self,
        stack: Option<&ItemStack>,
    ) -> Option<(BlockPos, &Process)> {
        let Aim::Station { pos, block, .. } = *self.aim else {
            return None;
        };
        let Content {
            processing, items, ..
        } = &*self.content.0;
        Some((pos, processing.find(block, stack, items)?))
    }

    /// Tell whether the hand can go on with another batch at the station it works at.
    /// Another station in the same place is another work.
    pub(super) fn can_process(
        &self,
        pos: BlockPos,
        begun: ProcessId,
        (stack, other): (&ItemStack, Option<&ItemStack>),
    ) -> bool {
        let items = &self.content.0.items;
        self.process(Some(stack)).is_some_and(|(at, process)| {
            (at, process.id) == (pos, begun)
                && process.is_fed_by(Some(stack))
                && process.is_wielded(other, items)
                && self.catches(pos, (process, stack))
        })
    }

    /// Tell whether whatever is liquid in one batch finds a barrel below the station.
    pub(super) fn catches(
        &self,
        station: BlockPos,
        (process, stack): (&Process, &ItemStack),
    ) -> bool {
        let content = &self.content.0;
        let tub = self.barrels.below(station, &self.land, content);
        process.is_caught(tub, Some(stack), content)
    }

    /// Find what a stack would light under the crosshair, and with what. This is the only place
    /// that knows every kind of hearth, pile and kiln.
    pub(super) fn lighter(
        &self,
        stack: Option<&ItemStack>,
    ) -> Option<(BlockPos, Lighter)> {
        // Every kind only answers for its own aim, and nobody lights anything with tongs.
        let forge = self.forge_action(stack, false);
        let forge = forge.and_then(|(pos, action)| match action.ok()? {
            ForgeAction::Light(lighter) => Some((pos, lighter)),
            _ => None,
        });
        let furnace = || {
            let (pos, action) = self.bloomery_action(stack, false)?;
            match action.ok()? {
                BloomeryAction::Light(lighter) => Some((pos, lighter)),
                _ => None,
            }
        };
        let retort = || {
            let (pos, action) = self.retort_action(stack, (false, false))?;
            match action.ok()? {
                RetortAction::Light(lighter) => Some((pos, lighter)),
                _ => None,
            }
        };
        let dome = || match self.dome_action(stack)? {
            (pos, Ok(DomeAction::Light(lighter))) => Some((pos, lighter)),
            _ => None,
        };
        let pit = || match self.pit_action(stack)? {
            (pos, PitAction::Light(lighter)) => Some((pos, lighter)),
            _ => None,
        };
        let pile = || match self.pile_action(stack)? {
            (pos, PileAction::Light(lighter)) => Some((pos, lighter)),
            _ => None,
        };
        let kiln = || match self.kiln_action(stack)? {
            (pos, KilnAction::Light(lighter)) => Some((pos, lighter)),
            _ => None,
        };
        let hearth = forge.or_else(furnace).or_else(retort).or_else(dome);
        hearth.or_else(pit).or_else(pile).or_else(kiln)
    }

    /// Tell whether a drill can still light the pit or the kiln it was put to.
    pub(super) fn can_ignite(&self, pos: BlockPos, drill: &ItemStack) -> bool {
        let lit = self.lighter(Some(drill));
        matches!(lit, Some((at, Lighter::Drill(_))) if at == pos)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use voxelith_core::{HeldSlot::Hotbar, ShapeBox};
    use voxelith_protocol::{MiningTarget, PlaceBlock};

    /// A target beyond camera reach remains editable from the player's unshifted eye.
    #[test]
    fn picking_ignores_the_camera() {
        use crate::{
            tests::Harness,
            view::{Perspective, WorldCamera},
        };
        use bevy::ecs::system::RunSystemOnce;
        for (view, z) in [(Perspective::First, 11.5), (Perspective::Back, 15.5)]
        {
            let Harness(mut app, _peer) = Harness::aiming_with("base:planks");
            app.insert_resource(view);
            app.update();
            let world = app.world_mut();
            world.run_system_once(Pointer::interact).unwrap();
            let pos = BlockPos(IVec3::new(9, 4, 5));
            assert_eq!(
                world
                    .resource_mut::<Messages<MiningTarget>>()
                    .drain()
                    .collect::<Vec<_>>(),
                [MiningTarget::from(Some(pos))]
            );
            assert_eq!(
                world
                    .resource_mut::<Messages<PlaceBlock>>()
                    .drain()
                    .collect::<Vec<_>>(),
                [PlaceBlock::builder()
                    .pos(BlockPos(pos.0 + IVec3::Z))
                    .face(voxelith_core::Face::South)
                    .slot(Hotbar(0))
                    .expected_item(
                        world
                            .resource::<ClientContent>()
                            .0
                            .items
                            .id("base:planks")
                    )
                    .build()]
            );
            let camera = world
                .query_filtered::<&Transform, With<WorldCamera>>()
                .single(world)
                .unwrap();
            assert!((camera.translation.z - z).abs() < 1e-5);
        }
    }

    /// Every step of firing is told apart by the same ray that finds its cell.
    #[test]
    fn firing_shows_its_next_step() {
        use bevy::ecs::system::SystemState;
        use voxelith_core::Face;
        let mut session = crate::tests::Harness::click_scene();
        let world = session.0.world_mut();
        let content = Arc::clone(&world.resource::<ClientContent>().0);
        let kiln = content.kiln.clone().unwrap();
        let [grass, sticks, logs] = kiln.stages[..] else {
            panic!("three stages");
        };
        let raw = content.blocks.id("base:flowerpot-raw").unwrap();
        let mut state =
            SystemState::<(Targeting<'_, '_>, TerrainQuery<'_>)>::new(world);
        for (x, block, step) in [
            (15, raw, KilnStep::Pit),
            (17, raw, KilnStep::Cover(grass)),
            (19, grass.block, KilnStep::Cover(sticks)),
            (20, sticks.block, KilnStep::Cover(logs)),
            (21, logs.block, KilnStep::Fire),
            (22, kiln.lit, KilnStep::Wait),
        ] {
            let pos = BlockPos(IVec3::new(x, 4, 5));
            let face = Face::Up;
            let (mut target, terrain) = state.get_mut(world).unwrap();
            target.update(Some(RayHit { pos, face }), &terrain);
            assert!(*target.aim == Aim::Kiln { pos, block, step }, "x={x}");
            // Nothing else in the row takes part in firing.
            let stone = BlockPos(IVec3::new(16, 4, 5));
            target.update(Some(RayHit { pos: stone, face }), &terrain);
            assert!(*target.aim == Aim::Other);
        }
        // Beside the hearth of a walled kiln nobody needs a pit, but whoever has one can use it.
        let hearth = BlockPos(IVec3::new(16, 3, 4));
        let there = content.fire.as_ref().unwrap().dome.unwrap().cold;
        world.write_message(crate::tests::Harness::edit(
            hearth,
            voxelith_core::CellState::from(there),
        ));
        session.0.update();
        let world = session.0.world_mut();
        let mut state =
            SystemState::<(Targeting<'_, '_>, TerrainQuery<'_>)>::new(world);
        for (x, step) in [(15, KilnStep::Dome(0)), (17, KilnStep::Cover(grass))]
        {
            let pos = BlockPos(IVec3::new(x, 4, 5));
            let face = Face::Up;
            let (mut target, terrain) = state.get_mut(world).unwrap();
            target.update(Some(RayHit { pos, face }), &terrain);
            let block = raw;
            assert!(*target.aim == Aim::Kiln { pos, block, step }, "x={x}");
        }
    }

    /// The highest soil of the world takes a tool, with nothing but air above it.
    #[test]
    fn the_highest_soil_can_be_worked() {
        use crate::tests::Harness;
        use bevy::ecs::system::SystemState;
        use voxelith_core::{CellState, Face, WORLD_HEIGHT};
        let mut session = Harness::click_scene();
        let content =
            Arc::clone(&session.0.world().resource::<ClientContent>().0);
        let block = content.blocks.id("base:soil-low").unwrap();
        let pos = BlockPos(IVec3::new(7, WORLD_HEIGHT - 1, 9));
        session.block(pos.chunk(), BlockId::AIR);
        let world = session.0.world_mut();
        world.write_message(Harness::edit(pos, CellState::from(block)));
        session.0.update();
        let world = session.0.world_mut();
        let mut state =
            SystemState::<(Targeting<'_, '_>, TerrainQuery<'_>)>::new(world);
        let (mut target, terrain) = state.get_mut(world).unwrap();
        let face = Face::Up;
        target.update(Some(RayHit { pos, face }), &terrain);
        let above = BlockId::AIR.into();
        assert!(*target.aim == Aim::Workable { pos, block, above });
    }

    /// Every ripe bush can be picked, whatever its berries are.
    #[test]
    fn all_ripe_bushes_can_be_picked() {
        use crate::tests::Harness;
        use bevy::ecs::system::SystemState;
        use voxelith_core::{CellState, Face};
        let mut session = Harness::click_scene();
        let content =
            Arc::clone(&session.0.world().resource::<ClientContent>().0);
        let pos = BlockPos(IVec3::new(7, 7, 9));
        let mut bushes = 0;
        for (id, def) in content.blocks.iter() {
            let Some(berry) = def.berry() else { continue };
            bushes += 1;
            let world = session.0.world_mut();
            world.write_message(Harness::edit(pos, CellState::from(id)));
            session.0.update();
            let world = session.0.world_mut();
            let mut state =
                SystemState::<(Targeting<'_, '_>, TerrainQuery<'_>)>::new(
                    world,
                );
            let (mut target, terrain) = state.get_mut(world).unwrap();
            let face = Face::Up;
            target.update(Some(RayHit { pos, face }), &terrain);
            let expected = if berry.ripe == id {
                Aim::Ripe(pos)
            } else {
                Aim::Other
            };
            assert!(*target.aim == expected, "{}", def.code);
        }
        assert_eq!(bushes, 8);
    }

    /// A face can be inside the ray limit while its centre is already too far.
    #[test]
    fn client_reach_matches_server_rule() {
        let pos = BlockPos(IVec3::new(29_000_000, 10, 0));
        for (distance, allowed) in [(8., true), (8.25, false)] {
            let pose = PlayerPose::builder()
                .position(
                    pos.0.as_dvec3() + DVec3::splat(0.5)
                        - DVec3::X * distance
                        - DVec3::Y * PlayerPose::EYE_HEIGHT,
                )
                .yaw(0.)
                .pitch(0.)
                .build();
            let hit = Pointer::target(&pose, DVec3::X, |cell, out| {
                if cell == pos {
                    out.push(ShapeBox::FULL.to_aabb(pos));
                }
                // This ordinary cube stays in its storage cell.
                cell
            });
            assert_eq!(hit.map(|h| h.pos), allowed.then_some(pos));
        }
    }

    /// Offset parts must share one tight wireframe even far from world zero.
    #[test]
    fn selection_outline_matches_shape_bounds() {
        let origin = RenderOrigin(IVec3::new(29_000_000, 64, -29_000_000));
        let pos = BlockPos(origin.0 + IVec3::new(-2, 1, 3));
        let boxes = [
            ShapeBox {
                min: [2, 0, 4],
                max: [8, 2, 12],
            },
            ShapeBox {
                min: [8, 2, 2],
                max: [14, 8, 10],
            },
        ]
        .map(|part| part.to_aabb(pos));
        let outline = Outline::transform(
            &origin,
            Outline::bounds(&boxes).unwrap(),
            0.005,
        );
        assert_eq!(outline.translation, Vec3::new(-1.5, 1.25, 3.4375));
        assert_eq!(outline.scale, Vec3::new(0.75, 0.5, 0.625) + 0.005);
        let cube =
            Outline::transform(&origin, ShapeBox::FULL.to_aabb(pos), 0.005);
        assert_eq!(cube.scale, Vec3::splat(1.005));
    }
}
