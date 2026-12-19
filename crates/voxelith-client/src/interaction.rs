use bevy::{
    ecs::system::SystemParam,
    math::DVec3,
    prelude::*,
    window::{CursorGrabMode, CursorOptions},
};
use voxelith_core::{Aabb, BlockPos, Ray, RayHit};
use voxelith_protocol::{EditAction, EditBlock, PlayerPose};

use crate::{
    boot::ClientState, chunks::TerrainQuery, hud::Hotbar, player::Motion,
    render::RenderOrigin,
};

pub struct InteractionPlugin;

impl Plugin for InteractionPlugin {
    /// Target the current camera ray and use the slot selected this frame.
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            Pointer::interact
                // Camera and hotbar updates both finish during presentation.
                .after(crate::ClientSet::Present)
                .run_if(in_state(ClientState::Playing)),
        )
        // The failure screen has no gameplay input system to release a locked pointer.
        .add_systems(OnExit(ClientState::Playing), Pointer::release);
    }
}

/// Keep world-to-render conversion local to the selection wireframe.
#[derive(SystemParam)]
struct Outline<'w, 's> {
    origin: Res<'w, RenderOrigin>,
    gizmos: Gizmos<'w, 's>,
    // Reuse the target's box storage across frames.
    boxes: Local<'s, Vec<Aabb>>,
}

impl Outline<'_, '_> {
    /// Enclose all parts in world precision before shifting to the render frame.
    fn transform(origin: &RenderOrigin, boxes: &[Aabb]) -> Option<Transform> {
        let bounds = boxes.iter().copied().reduce(|a, b| Aabb {
            min: a.min.min(b.min),
            max: a.max.max(b.max),
        })?;
        let center = origin.relative((bounds.min + bounds.max) * 0.5);
        // Keep the original clearance on each axis even for thin snow layers.
        let size = (bounds.max - bounds.min).as_vec3() + 0.005;
        Some(Transform::from_translation(center).with_scale(size))
    }

    /// Outline the same geometry as the ray, including synthetic border walls.
    fn draw(&mut self, hit: RayHit, terrain: &TerrainQuery<'_>) {
        self.boxes.clear();
        terrain.collision_boxes(hit.pos, &mut self.boxes);
        if let Some(transform) = Self::transform(&self.origin, &self.boxes) {
            self.gizmos.cube(transform, Color::BLACK);
        }
    }
}

/// The primary window owns capture and consumes the initial click.
#[derive(SystemParam)]
struct Pointer<'w, 's> {
    window: Single<'w, 's, (&'static Window, &'static mut CursorOptions)>,
    buttons: Res<'w, ButtonInput<MouseButton>>,
    keys: Res<'w, ButtonInput<KeyCode>>,
}

impl Pointer<'_, '_> {
    /// Stop at the first surface even when its centre is outside edit reach.
    fn target(
        pose: &PlayerPose,
        dir: DVec3,
        boxes: impl Fn(BlockPos, &mut Vec<Aabb>),
    ) -> Option<RayHit> {
        Ray {
            origin: pose.eye(),
            dir,
            max_dist: PlayerPose::REACH,
        }
        .cast(boxes)
        .filter(|hit| pose.can_reach(hit.pos))
    }

    /// Notify the window backend only when a capture setting actually changes.
    fn set_capture(&mut self, locked: bool) {
        let cursor = &mut self.window.1;
        let mode = if locked {
            CursorGrabMode::Locked
        } else {
            CursorGrabMode::None
        };
        if cursor.grab_mode != mode {
            cursor.grab_mode = mode;
        }
        if cursor.visible == locked {
            cursor.visible = !locked;
        }
    }

    /// Return the pointer to the window manager when play ends unexpectedly.
    fn release(mut pointer: Pointer<'_, '_>) {
        pointer.set_capture(false);
    }

    /// Release on focus loss and never edit with the click used to grab.
    fn captured(&mut self) -> bool {
        if !self.window.0.focused || self.keys.pressed(KeyCode::Escape) {
            self.set_capture(false);
        } else if self.window.1.grab_mode == CursorGrabMode::Locked {
            return true;
        } else if self
            .buttons
            .any_just_pressed([MouseButton::Left, MouseButton::Right])
        {
            self.set_capture(true);
        }
        false
    }

    /// Target the first solid surface without changing the local mirror.
    fn interact(
        mut pointer: Pointer<'_, '_>,
        motion: Res<'_, Motion>,
        terrain: TerrainQuery<'_>,
        hotbar: Res<'_, Hotbar>,
        // Keep the render frame paired with the outline it positions.
        mut outline: Outline<'_, '_>,
        mut edits: MessageWriter<'_, EditBlock>,
    ) {
        let captured = pointer.captured();
        // Cast in world space so an origin shift cannot change the targeted cell.
        let Some(hit) = Self::target(
            &motion.pose,
            motion.view_rotation() * DVec3::NEG_Z,
            |pos, out| terrain.collision_boxes(pos, out),
        ) else {
            return;
        };
        // A hit identifies the cell, while its shape determines the outline.
        outline.draw(hit, &terrain);
        if !captured {
            return;
        }
        if pointer.buttons.just_pressed(MouseButton::Left) {
            edits.write(EditBlock {
                pos: hit.pos,
                action: EditAction::Break,
            });
        } else if pointer.buttons.just_pressed(MouseButton::Right)
            && let Some(block) = hotbar.selected()
        {
            // Replaceable shapes occupy the placement cell themselves.
            let pos = if terrain.replaceable(hit.pos) {
                hit.pos
            } else if let Some(next) = hit.pos.0.checked_add(hit.face.normal())
            {
                BlockPos(next)
            } else {
                return;
            };
            // Placement may address a different centre than the highlighted block.
            if !motion.pose.can_reach(pos) {
                return;
            }
            edits.write(EditBlock {
                pos,
                action: EditAction::Place(block),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use voxelith_core::ShapeBox;

    /// Repeated focus loss and held Escape must leave Bevy change detection quiet.
    #[test]
    fn cursor_release_only_writes_once() {
        use bevy::ecs::system::SystemState;
        let mut world = World::new();
        world.init_resource::<ButtonInput<MouseButton>>();
        world.init_resource::<ButtonInput<KeyCode>>();
        let id = world
            .spawn((Window::default(), CursorOptions::default()))
            .id();
        let mut state = SystemState::<Pointer<'_, '_>>::new(&mut world);
        for focused in [false, true] {
            world.get_mut::<Window>(id).unwrap().focused = focused;
            if focused {
                world
                    .resource_mut::<ButtonInput<KeyCode>>()
                    .press(KeyCode::Escape);
            }
            state.get_mut(&mut world).unwrap().set_capture(true);
            assert!(!state.get_mut(&mut world).unwrap().captured());
            let cursor = world.get::<CursorOptions>(id).unwrap();
            assert!(cursor.visible);
            assert_eq!(cursor.grab_mode, CursorGrabMode::None);
            world.clear_trackers();
            assert!(!state.get_mut(&mut world).unwrap().captured());
            assert!(
                !world
                    .entity(id)
                    .get_ref::<CursorOptions>()
                    .unwrap()
                    .is_changed()
            );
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
        let outline = Outline::transform(&origin, &boxes).unwrap();
        assert_eq!(outline.translation, Vec3::new(-1.5, 1.25, 3.4375));
        assert_eq!(outline.scale, Vec3::new(0.75, 0.5, 0.625) + 0.005);
        let cube = Outline::transform(&origin, &[ShapeBox::FULL.to_aabb(pos)])
            .unwrap();
        assert_eq!(cube.scale, Vec3::splat(1.005));
    }
}
