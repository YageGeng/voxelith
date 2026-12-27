//! Ray selection, wireframe geometry and the current interaction target.
use bevy::{ecs::system::SystemParam, math::DVec3, prelude::*};
use voxelith_core::{
    Aabb, BlockId, BlockPos, CellState, Climate, Content, CookingPot,
    Furniture, Hearth, HearthView, ItemStack, KilnAction, KilnStep, Lighter,
    Meadow, PitAction, Process, Ray, RayHit, Regrowth, ShapeBox, StoreKind,
    UseAction, WeaponDef,
};
use voxelith_protocol::{AnimalAct, FarmView, FirePit, PlayerPose};

use super::Pointer;
use crate::{
    ClientContent,
    animals::{Quarry, Sighted},
    blanks::{Blanks, LiveBlank},
    chunks::{Farms, Tended, TerrainQuery},
    climate::{ClientClimate, ClientClock},
    fires::{ClientFire, PitIndex},
    render::RenderOrigin,
    rooms::{Keeping, Larder},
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
}

/// Share the current ray with the HUD even while no button is down.
#[derive(Resource, Default, Clone, Copy, PartialEq)]
pub(crate) enum Aim {
    #[default]
    Other,
    Ripe(BlockPos),
    /// A cutting, how it likes the place, and the days until that shows.
    Cutting {
        block: BlockId,
        climate: Climate,
        days: u32,
    },
    /// A fire pit or an oven.
    Pit {
        pos: BlockPos,
        kind: Hearth,
        lit: bool,
        replica: Option<FirePit>,
    },
    /// Something to work at, and the days until it is done with what is in there.
    Station {
        pos: BlockPos,
        block: BlockId,
        days: Option<u32>,
    },
    /// A raw piece of pottery or a kiln, and what it needs next.
    Kiln {
        pos: BlockPos,
        block: BlockId,
        step: KilnStep,
        // It knows how long the kiln still burns.
        replica: Option<FirePit>,
    },
    /// Something with slots, and how long food keeps in there.
    Container {
        pos: BlockPos,
        block: BlockId,
        // The climate can arrive after the terrain.
        keeping: Option<Keeping>,
    },
    /// Either half of something that opens and closes, or of a bed.
    Fixture(BlockPos),
    /// A home of bees that has nothing to take yet.
    Hive {
        pos: BlockPos,
        block: BlockId,
        /// What the bees find around it, once all of that has arrived.
        meadow: Option<Meadow>,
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
    /// Any part of a column that grows at the top and falls from the bottom.
    Column(BlockId),
    /// Farmland, seen from the soil itself or from the plant on it.
    Field {
        /// The one of the two that is under the crosshair.
        pos: BlockPos,
        soil: BlockPos,
        block: BlockId,
        above: CellState,
        // The soil and its record can arrive in different frames.
        view: Option<FarmView>,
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
            _ => true,
        };
        willing.then_some(animal.entity)
    }
}

/// Resolve what the crosshair points at from terrain and replicated pits.
#[derive(SystemParam)]
pub(super) struct Targeting<'w, 's> {
    pub(super) content: Res<'w, ClientContent>,
    clock: Res<'w, ClientClock>,
    climate: Res<'w, ClientClimate>,
    tended: Res<'w, Tended>,
    farms: Res<'w, Farms>,
    fire: Res<'w, ClientFire>,
    larder: Larder<'w>,
    pub(super) aim: ResMut<'w, Aim>,
    index: Res<'w, PitIndex>,
    pits: Query<'w, 's, &'static FirePit>,
    pub(super) blanks: Res<'w, Blanks>,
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

impl Targeting<'_, '_> {
    /// Resolve the ray once for both held-use validation and the selection label.
    pub(super) fn update(
        &mut self,
        hit: Option<RayHit>,
        terrain: &TerrainQuery<'_>,
    ) {
        let target = hit.and_then(|hit| {
            let pos = hit.pos;
            let id = terrain.target(pos)?;
            let def = self.content.0.blocks.def(id)?;
            if def.berry().is_some_and(|berry| berry.ripe == id) {
                return Some(Aim::Ripe(pos));
            }
            if let Some(aim) = self.field(pos, id, terrain) {
                return Some(aim);
            }
            if let Some(growth) = def.regrows()
                && self.content.0.blocks.is_timed(id)
            {
                let days = self.days_left(pos, growth)?;
                return if growth.is_cutting() {
                    self.cutting(pos, id, growth, days)
                } else {
                    let (block, days) = (id, Some(days));
                    Some(Aim::Station { pos, block, days })
                };
            }
            if let Some(bees) = &self.content.0.bees
                && (bees.stage(id).is_some() || bees.is_colony(id))
                && id != bees.full
            {
                let meadow = bees.survey(pos, |at| terrain.layer(at));
                let block = id;
                return Some(Aim::Hive { pos, block, meadow });
            }
            // A full trough and an empty nest have a name as well.
            let store = self.content.0.stables.at(id).next();
            if self.content.0.processing.at(id).next().is_some()
                || store.is_some_and(|(kind, _)| kind != StoreKind::Dung)
            {
                let (block, days) = (id, None);
                return Some(Aim::Station { pos, block, days });
            }
            if let Some(container) = def.container {
                let keeping = self.larder.keeping(pos, container.spoilage);
                let block = id;
                return Some(Aim::Container {
                    pos,
                    block,
                    keeping,
                });
            }
            if def.toggles().is_some()
                || def.furniture() == Some(Furniture::Bed)
            {
                return Some(Aim::Fixture(pos));
            }
            let trap = self.content.0.traps.of(id);
            if trap.is_some_and(|trap| trap.shut == id) {
                return Some(Aim::Trap { pos, block: id });
            }
            if def.furniture() == Some(Furniture::Sign) {
                return Some(Aim::Sign { pos, block: id });
            }
            if def.stacks() {
                return Some(Aim::Column(id));
            }
            if def.soil().is_some() {
                let cell = terrain.cell(pos)?;
                return Some(Aim::Pot { pos, cell });
            }
            if !def.worked().is_empty() {
                let above = CellState::above(pos, |at| terrain.cell(at))?;
                let block = id;
                return Some(Aim::Workable { pos, block, above });
            }
            if let Some(live) = self.blanks.get(pos) {
                return Some(Aim::Blank { pos, live });
            }
            // Terrain and entity replication can arrive in different frames.
            let replica = || {
                let entity = *self.index.0.get(&pos)?;
                self.pits.get(entity).ok().copied()
            };
            if let Some((kind, lit)) = self.fire.content.hearth(id) {
                return Some(Aim::Pit {
                    pos,
                    kind,
                    lit,
                    replica: replica(),
                });
            }
            let Content { kiln, blocks, .. } = &self.content.0;
            let step =
                kiln.as_ref()?.step(pos, blocks, |at| terrain.cell(at))?;
            Some(Aim::Kiln {
                pos,
                block: id,
                step,
                replica: replica(),
            })
        });
        self.aim.set_if_neq(target.unwrap_or_default());
    }

    /// Find an animal under the crosshair that no solid block hides, as the server will.
    ///
    /// Grass in front of it hides nothing, or nobody could find what they shot.
    pub(super) fn animal(
        &self,
        pose: &PlayerPose,
        terrain: &TerrainQuery<'_>,
    ) -> Option<Aim> {
        let sight = pose.ray(pose.look());
        let animals = &self.content.0.animals;
        // A trap hides what sits in it, and has a label of its own.
        let (max_dist, sighted) =
            self.quarry
                .nearest(animals, &sight, |act| act != AnimalAct::Held)?;
        let wall = Ray { max_dist, ..sight }.cast(|pos, out| {
            terrain.collision_boxes(pos, out);
            pos
        });
        let near = max_dist <= WeaponDef::REACH;
        wall.is_none().then_some(Aim::Animal { sighted, near })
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
            view: self.farms.at(soil),
            watered: blocks.watered(pos, |at| terrain.cell(at)).is_some(),
        })
    }

    /// Count the days until a plant or a filled bin is due.
    fn days_left(&self, pos: BlockPos, growth: Regrowth) -> Option<u32> {
        let planted = self.tended.at(pos)?;
        let left = growth.due(pos, planted) - self.clock.now().total_hours;
        // The server looks after plants once an hour, so the last day never ends early.
        #[expect(clippy::cast_sign_loss, reason = "at least one day is left")]
        let days = (left / 24.).ceil().max(1.) as u32;
        Some(days)
    }

    /// Foretell what becomes of a cutting by the rules of the server.
    fn cutting(
        &self,
        pos: BlockPos,
        block: BlockId,
        growth: Regrowth,
        days: u32,
    ) -> Option<Aim> {
        let (mean, rain) = self.climate.annual_at(pos)?;
        Some(Aim::Cutting {
            block,
            climate: growth.climate(&self.content.0.blocks, mean, rain),
            days,
        })
    }

    /// Look up the pot, which a set of packs can do without.
    pub(super) fn pot(&self) -> Option<CookingPot> {
        self.fire.content.pot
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
        } = &self.content.0;
        Some((pos, processing.find(block, stack, items)?))
    }

    /// Tell whether the hand can go on with another batch at the station it works at.
    pub(super) fn can_process(&self, pos: BlockPos, stack: &ItemStack) -> bool {
        self.process(Some(stack)).is_some_and(|(at, process)| {
            let input = process.input;
            at == pos && input.is_some_and(|input| stack.count >= input.count)
        })
    }

    /// Tell whether a drill can still light the pit or the kiln it was put to.
    pub(super) fn can_ignite(&self, pos: BlockPos, drill: &ItemStack) -> bool {
        let held = Some(drill);
        matches!(
            (self.pit_action(held), self.kiln_action(held)),
            (Some((at, PitAction::Light(Lighter::Drill(_)))), _)
            | (_, Some((at, KilnAction::Light(Lighter::Drill(_)))))
                if at == pos
        )
    }
}

#[cfg(test)]
mod tests {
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
                [MiningTarget(Some(pos))]
            );
            assert_eq!(
                world
                    .resource_mut::<Messages<PlaceBlock>>()
                    .drain()
                    .collect::<Vec<_>>(),
                [PlaceBlock {
                    pos: BlockPos(pos.0 + IVec3::Z),
                    slot: Hotbar(0),
                    expected_item: world
                        .resource::<ClientContent>()
                        .0
                        .items
                        .id("base:planks"),
                }]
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
        let content = world.resource::<ClientContent>().0.clone();
        let kiln = content.kiln.clone().unwrap();
        let [grass, sticks, logs] = kiln.stages[..] else {
            panic!("three stages");
        };
        let raw = content.blocks.id("base:flowerpot-raw").unwrap();
        let mut state =
            SystemState::<(Targeting<'_, '_>, TerrainQuery<'_>)>::new(world);
        for (x, block, step, minutes) in [
            (15, raw, KilnStep::Pit, None),
            (17, raw, KilnStep::Cover(grass), None),
            (19, grass.block, KilnStep::Cover(sticks), None),
            (20, sticks.block, KilnStep::Cover(logs), None),
            (21, logs.block, KilnStep::Fire, Some(312)),
            (22, kiln.lit, KilnStep::Wait, Some(312)),
        ] {
            let pos = BlockPos(IVec3::new(x, 4, 5));
            let face = Face::Up;
            let (mut target, terrain) = state.get_mut(world).unwrap();
            target.update(Some(RayHit { pos, face }), &terrain);
            let replica = minutes.map(|fuel_minutes| {
                FirePit::builder()
                    .pos(pos)
                    .fuel_minutes(fuel_minutes)
                    .build()
            });
            let expected = Aim::Kiln {
                pos,
                block,
                step,
                replica,
            };
            assert!(*target.aim == expected, "x={x}");
            // Nothing else in the row takes part in firing.
            let stone = BlockPos(IVec3::new(16, 4, 5));
            target.update(Some(RayHit { pos: stone, face }), &terrain);
            assert!(*target.aim == Aim::Other);
        }
    }

    /// The crosshair foretells a cutting from the replicated hour and the local climate.
    #[test]
    fn cuttings_foretell_their_end() {
        use crate::tests::Harness;
        use bevy::ecs::system::SystemState;
        use voxelith_core::{CellState, Climate, Face};
        use voxelith_protocol::{PlantTended, TerrainEvent};
        let mut session = Harness::click_scene();
        let content = session.0.world().resource::<ClientContent>().0.clone();
        let block = content.blocks.id("base:strawberry-cutting").unwrap();
        let growth = content.blocks.def(block).unwrap().regrows().unwrap();
        let pos = BlockPos(IVec3::new(7, 7, 9));
        let hit = RayHit {
            pos,
            face: Face::Up,
        };
        // The map counts in half degrees and in shares of 255.
        for (half_degrees, rain, climate) in [
            (20, 200, Climate::Suitable),
            (-20, 200, Climate::TooCold),
            (60, 200, Climate::TooHot),
            (20, 40, Climate::TooDry),
        ] {
            let grid = Harness::climate_of(IVec2::ZERO, half_degrees, rain, 0);
            let world = session.0.world_mut();
            world.write_message(TerrainEvent::Climate(grid));
            world.write_message(Harness::edit(pos, CellState::from(block)));
            session.0.update();
            for hour in [None, Some(12), Some(0)] {
                let world = session.0.world_mut();
                if let Some(hour) = hour {
                    let news = PlantTended { pos, hour };
                    world.write_message(TerrainEvent::Tended(news));
                }
                session.0.update();
                let world = session.0.world_mut();
                let now = world.resource::<ClientClock>().now().total_hours;
                let mut state = SystemState::<(
                    Targeting<'_, '_>,
                    TerrainQuery<'_>,
                )>::new(world);
                let (mut target, terrain) = state.get_mut(world).unwrap();
                target.update(Some(hit), &terrain);
                let Some(hour) = target.tended.at(pos) else {
                    // Without its hour nobody can tell the day.
                    assert!(*target.aim == Aim::Other);
                    continue;
                };
                let left = (growth.due(pos, hour) - now) / 24.;
                assert!((9. ..=14.).contains(&left), "{left}");
                #[expect(clippy::cast_sign_loss, reason = "checked above")]
                let days = left.ceil() as u32;
                let expected = Aim::Cutting {
                    block,
                    climate,
                    days,
                };
                assert!(*target.aim == expected, "{climate:?}");
            }
        }
        // Snow around the cutting changes nothing, but its bush counts no days.
        let snow = content.blocks.id("base:snow-layer-1").unwrap();
        let bush = content.blocks.id("base:berry-bush-strawberry").unwrap();
        let snowed = CellState {
            block: snow,
            inner: Some(content.blocks.id("base:grass-short").unwrap()),
        };
        let other = BlockPos(pos.0 + IVec3::X);
        for (at, cell, kept) in [
            (other, snowed, true),
            (pos, CellState::from(block), true),
            (pos, CellState::from(bush), false),
        ] {
            session.0.world_mut().write_message(Harness::edit(at, cell));
            session.0.update();
            let tended = session.0.world().resource::<Tended>();
            assert_eq!(tended.at(pos).is_some(), kept, "{cell:?}");
            // A layer without any cutting takes up no room.
            assert_eq!(tended.0.is_empty(), !kept, "{cell:?}");
        }
    }

    /// The highest soil of the world takes a tool, with nothing but air above it.
    #[test]
    fn the_highest_soil_can_be_worked() {
        use crate::tests::Harness;
        use bevy::ecs::system::SystemState;
        use voxelith_core::{CellState, Face, WORLD_HEIGHT};
        let mut session = Harness::click_scene();
        let content = session.0.world().resource::<ClientContent>().0.clone();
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
        let content = session.0.world().resource::<ClientContent>().0.clone();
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
