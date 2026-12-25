//! Ray selection, wireframe geometry and the current interaction target.
use bevy::{ecs::system::SystemParam, math::DVec3, prelude::*};
use voxelith_core::{
    Aabb, BlockId, BlockPos, BlockRegistry, CellState, Content, ItemStack,
    KilnAction, KilnStep, Lighter, PitAction, RayHit, ShapeBox,
};
use voxelith_protocol::{FirePit, PlayerPose};

use super::Pointer;
use crate::{
    ClientContent,
    blanks::{Blanks, LiveBlank},
    chunks::TerrainQuery,
    fires::{ClientFire, PitIndex},
    render::RenderOrigin,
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
    Pit {
        pos: BlockPos,
        lit: bool,
        replica: Option<FirePit>,
    },
    /// A raw piece of pottery or a kiln, and what it needs next.
    Kiln {
        pos: BlockPos,
        block: BlockId,
        step: KilnStep,
        // It knows how long the kiln still burns.
        replica: Option<FirePit>,
    },
    Chest(BlockPos),
    /// A pot with whatever stands in it.
    Pot {
        pos: BlockPos,
        cell: CellState,
    },
    Blank {
        pos: BlockPos,
        live: LiveBlank,
    },
}

/// Cache the negotiated harvest target, absent in packs without blueberries.
#[derive(Resource)]
pub(crate) struct RipeBush(Option<BlockId>);

impl From<&Content> for RipeBush {
    /// Resolve the block once per handshake, after applying the server's block order.
    fn from(content: &Content) -> Self {
        Self(content.blocks.id(BlockRegistry::RIPE_BUSH))
    }
}

/// Resolve what the crosshair points at from terrain and replicated pits.
#[derive(SystemParam)]
pub(super) struct Targeting<'w, 's> {
    pub(super) content: Res<'w, ClientContent>,
    ripe: Res<'w, RipeBush>,
    fire: Res<'w, ClientFire>,
    pub(super) aim: ResMut<'w, Aim>,
    index: Res<'w, PitIndex>,
    pits: Query<'w, 's, &'static FirePit>,
    pub(super) blanks: Res<'w, Blanks>,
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
            if Some(id) == self.ripe.0 {
                return Some(Aim::Ripe(pos));
            }
            let def = self.content.0.blocks.def(id)?;
            if def.container.is_some() {
                return Some(Aim::Chest(pos));
            }
            if def.soil.is_some() {
                let cell = terrain.cell(pos)?;
                return Some(Aim::Pot { pos, cell });
            }
            if let Some(live) = self.blanks.get(pos) {
                return Some(Aim::Blank { pos, live });
            }
            // Terrain and entity replication can arrive in different frames.
            let replica = || {
                let entity = *self.index.0.get(&pos)?;
                self.pits.get(entity).ok().copied()
            };
            if let Some(lit) = self.fire.content.pit_lit(id) {
                let replica = replica();
                return Some(Aim::Pit { pos, lit, replica });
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

    /// Translate the latest replica into the same inputs used by the server.
    pub(super) fn pit_action(
        &self,
        stack: Option<&ItemStack>,
    ) -> Option<(BlockPos, PitAction)> {
        let Aim::Pit { pos, lit, replica } = *self.aim else {
            return None;
        };
        let action = self.fire.content.choose(
            lit,
            replica.map_or(0., |pit| f32::from(pit.fuel_minutes) / 60.),
            replica
                .as_ref()
                .and_then(|pit| pit.rack.as_ref())
                .map(|(stack, _)| stack),
            stack,
            &self.content.0.items,
        )?;
        // A missing replica cannot confirm space for food. Fuel and sticks need no rack.
        if replica.is_none() && matches!(action, PitAction::PutRack(_)) {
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
            let replica = minutes.map(|fuel_minutes| FirePit {
                pos,
                fuel_minutes,
                rack: None,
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

    /// A face can be inside the ray limit while its centre is already too far.
    #[test]
    fn client_reach_matches_server_rule() {
        let pos = BlockPos(IVec3::new(29_000_000, 10, 0));
        for (distance, allowed) in [(8., true), (8.25, false)] {
            let pose = PlayerPose {
                position: pos.0.as_dvec3() + DVec3::splat(0.5)
                    - DVec3::X * distance
                    - DVec3::Y * PlayerPose::EYE_HEIGHT,
                yaw: 0.,
                pitch: 0.,
            };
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
