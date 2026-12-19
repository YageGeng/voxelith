use bevy::{
    ecs::system::SystemParam,
    math::DVec3,
    prelude::*,
    window::{CursorGrabMode, CursorOptions},
};
use voxelith_core::{BlockPos, Ray, RayHit};
use voxelith_protocol::{EditAction, EditBlock};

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
                .after(crate::climate::ClientSet::Present)
                .run_if(in_state(ClientState::Playing)),
        );
    }
}

/// Keep world-to-render conversion local to the selection wireframe.
#[derive(SystemParam)]
pub struct Outline<'w, 's> {
    origin: Res<'w, RenderOrigin>,
    gizmos: Gizmos<'w, 's>,
}

impl Outline<'_, '_> {
    /// Draw the selected block relative to this frame's floating origin.
    fn draw(&mut self, hit: RayHit) {
        // Expand slightly to keep the lines clear of coplanar terrain faces.
        self.gizmos.cube(
            Transform::from_translation(
                self.origin
                    .relative(hit.pos.0.as_dvec3() + DVec3::splat(0.5)),
            )
            .with_scale(Vec3::splat(1.005)),
            Color::BLACK,
        );
    }
}

/// The primary window owns capture and consumes the initial click.
#[derive(SystemParam)]
pub struct Pointer<'w, 's> {
    window: Single<'w, 's, (&'static Window, &'static mut CursorOptions)>,
    buttons: Res<'w, ButtonInput<MouseButton>>,
    keys: Res<'w, ButtonInput<KeyCode>>,
}

impl Pointer<'_, '_> {
    const REACH: f64 = 8.;

    /// Release on focus loss and never edit with the click used to grab.
    fn captured(&mut self) -> bool {
        let (window, cursor) = &mut *self.window;
        if !window.focused || self.keys.pressed(KeyCode::Escape) {
            cursor.grab_mode = CursorGrabMode::None;
            cursor.visible = true;
        } else if cursor.grab_mode == CursorGrabMode::Locked {
            return true;
        } else if self
            .buttons
            .any_just_pressed([MouseButton::Left, MouseButton::Right])
        {
            cursor.grab_mode = CursorGrabMode::Locked;
            cursor.visible = false;
        }
        false
    }

    /// Outline the first solid cell and send edits without changing the mirror.
    pub fn interact(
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
        let ray = Ray {
            origin: motion.pose.eye(),
            dir: motion.view_rotation() * DVec3::NEG_Z,
            max_dist: Self::REACH,
        };
        let Some(hit) = ray.cast(|pos| terrain.solid(pos)) else {
            return;
        };
        outline.draw(hit);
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
            && let Some(pos) = hit.pos.0.checked_add(hit.face.normal())
        {
            edits.write(EditBlock {
                pos: BlockPos(pos),
                action: EditAction::Place(block),
            });
        }
    }
}
