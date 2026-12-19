use bevy::{
    ecs::system::SystemParam,
    math::DVec3,
    prelude::*,
    window::{CursorGrabMode, CursorOptions},
};
use voxelith_core::{Aabb, BlockId, BlockPos, ItemId, Ray, RayHit};
use voxelith_protocol::{MiningTarget, PlaceBlock, PlayerPose};

use crate::{
    ClientContent, ClientInventory, ClientSet, boot::ClientState,
    chunks::TerrainQuery, player::Motion, render::RenderOrigin,
};

pub struct InteractionPlugin;

impl Plugin for InteractionPlugin {
    /// Target the current camera ray and use the slot selected this frame.
    fn build(&self, app: &mut App) {
        // Motion is sampled before Update. Predict placement before refreshing the HUD.
        let interact = Pointer::interact
            .in_set(ClientSet::Input)
            .after(ClientInventory::hotkeys);
        app.init_resource::<MiningProgress>()
            .add_systems(OnEnter(ClientState::Playing), Cracks::spawn)
            .add_systems(
                Update,
                (interact, Cracks::show.in_set(ClientSet::Present))
                    .run_if(in_state(ClientState::Playing)),
            )
            // A failed session no longer has gameplay systems to release the cursor.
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
    /// Enclose all parts once so the wireframe and crack share world-space bounds.
    fn bounds(boxes: &[Aabb]) -> Option<Aabb> {
        boxes.iter().copied().reduce(|a, b| Aabb {
            min: a.min.min(b.min),
            max: a.max.max(b.max),
        })
    }

    /// Preserve the clearance on thin layers and subtract the origin before narrowing.
    fn transform(
        origin: &RenderOrigin,
        bounds: Aabb,
        clearance: f32,
    ) -> Transform {
        let center = origin.relative((bounds.min + bounds.max) * 0.5);
        let size = (bounds.max - bounds.min).as_vec3() + clearance;
        Transform::from_translation(center).with_scale(size)
    }

    /// Outline the same geometry as the ray, including synthetic border walls.
    fn draw(
        &mut self,
        hit: RayHit,
        terrain: &TerrainQuery<'_>,
    ) -> Option<Aabb> {
        self.boxes.clear();
        terrain.selection_boxes(hit.pos, &mut self.boxes);
        let bounds = Self::bounds(&self.boxes)?;
        self.gizmos
            .cube(Self::transform(&self.origin, bounds, 0.005), Color::BLACK);
        Some(bounds)
    }
}

/// Client-only animation clock. Server block changes remain authoritative.
#[derive(Resource, Default)]
struct MiningProgress {
    bounds: Option<Aabb>,
    elapsed: f32,
    required: Option<f32>,
}

impl MiningProgress {
    /// Clamp late frames to the final texture until the server removes the block.
    fn stage(&self) -> Option<usize> {
        let required = self.required.filter(|seconds| *seconds > 0.)?;
        let stage = (self.elapsed / required * Cracks::STAGES as f32)
            .floor()
            .clamp(0., (Cracks::STAGES - 1) as f32);
        // The lower clamp makes conversion to a texture index nonnegative.
        #[expect(
            clippy::cast_sign_loss,
            reason = "clamped to available stages"
        )]
        Some(stage as usize)
    }
}

/// Remember even identical stacks in different slots to restart server timing.
#[derive(Default, PartialEq)]
struct MiningInput {
    target: Option<(BlockPos, BlockId)>,
    selected: u8,
    held: Option<(ItemId, Option<u16>)>,
}

/// Keep a single overlay and swap only its material as mining advances.
#[derive(Resource)]
pub(crate) struct Cracks(Vec<Handle<StandardMaterial>>);

#[derive(Component)]
struct CrackOverlay;

impl Cracks {
    const STAGES: usize = 10;

    /// Validate all ten cutouts before opening the world, like the environment textures.
    pub(crate) fn install(
        app: &mut App,
        root: &std::path::Path,
    ) -> Result<(), String> {
        let mut stages = Vec::with_capacity(Self::STAGES);
        for stage in 0..Self::STAGES {
            let path = root
                .join(format!("base/textures/misc/destroy_stage_{stage}.png"));
            let pixels = image::open(&path)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            let mut image = Image::from_dynamic(
                pixels,
                true,
                bevy::asset::RenderAssetUsages::RENDER_WORLD,
            );
            image.sampler = bevy::image::ImageSampler::nearest();
            let texture =
                app.world_mut().resource_mut::<Assets<Image>>().add(image);
            stages.push(
                app.world_mut()
                    .resource_mut::<Assets<StandardMaterial>>()
                    .add(StandardMaterial {
                        base_color_texture: Some(texture),
                        alpha_mode: AlphaMode::Mask(0.5),
                        unlit: true,
                        ..default()
                    }),
            );
        }
        app.insert_resource(Self(stages));
        Ok(())
    }

    /// Allocate a unit cube to scale to the hit bounds when visible.
    fn spawn(
        mut commands: Commands<'_, '_>,
        mut meshes: ResMut<'_, Assets<Mesh>>,
    ) {
        commands.spawn((
            CrackOverlay,
            DespawnOnExit(ClientState::Playing),
            Mesh3d(meshes.add(Cuboid::default())),
            MeshMaterial3d::<StandardMaterial>::default(),
            Transform::default(),
            Visibility::Hidden,
        ));
    }

    /// Follow the current floating origin, hiding instant and inaccessible targets.
    fn show(
        cracks: Res<'_, Self>,
        progress: Res<'_, MiningProgress>,
        origin: Res<'_, RenderOrigin>,
        overlay: Single<
            '_,
            '_,
            (
                &mut Transform,
                &mut MeshMaterial3d<StandardMaterial>,
                &mut Visibility,
            ),
            With<CrackOverlay>,
        >,
    ) {
        let (mut transform, mut material, mut visibility) =
            overlay.into_inner();
        let Some((bounds, stage)) = progress.bounds.zip(progress.stage())
        else {
            visibility.set_if_neq(Visibility::Hidden);
            return;
        };
        // Keep the crack inside the outline but above the selected surface.
        transform.set_if_neq(Outline::transform(&origin, bounds, 0.002));
        // Do not dirty the material component between stage transitions.
        let handle = cracks.0.get(stage).expect("bounded crack stage");
        if material.0 != *handle {
            material.0 = handle.clone();
        }
        visibility.set_if_neq(Visibility::Visible);
    }
}

/// Route v5 pointer actions through their separate ordered channels.
#[derive(SystemParam)]
struct InteractionMessages<'w, 's> {
    // Resolve the held stack after keyboard input and owner corrections.
    player: ResMut<'w, ClientInventory>,
    content: Res<'w, ClientContent>,
    previous: Local<'s, MiningInput>,
    progress: ResMut<'w, MiningProgress>,
    time: Res<'w, Time>,
    edits: MessageWriter<'w, PlaceBlock>,
    // Starts and cancellations must share the same ordered channel.
    targets: MessageWriter<'w, MiningTarget>,
}

/// The primary window owns capture and consumes the initial click.
#[derive(SystemParam)]
pub(crate) struct Pointer<'w, 's> {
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
    pub(crate) fn set_capture(&mut self, locked: bool) {
        // Closing a panel in an unfocused window cannot recapture the mouse.
        let locked = locked && self.window.0.focused;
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
        // Holding Escape after closing the inventory must not unlock the pointer again.
        if !self.window.0.focused || self.keys.just_pressed(KeyCode::Escape) {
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

    /// Cast in world space and cancel the previous attempt even on a complete miss.
    fn interact(
        mut pointer: Pointer<'_, '_>,
        motion: Res<'_, Motion>,
        terrain: TerrainQuery<'_>,
        mut outline: Outline<'_, '_>,
        mut interaction: InteractionMessages<'_, '_>,
        screen: Res<'_, crate::InventoryScreen>,
    ) {
        // Cancel mining on open and consume the closing frame before normal capture resumes.
        if screen.open || screen.just_closed {
            interaction.mine(None, &terrain);
            return;
        }
        let captured = pointer.captured();
        let hit = Self::target(
            &motion.pose,
            motion.view_rotation() * DVec3::NEG_Z,
            // Non-solid stones and sticks can be mined through their visible boxes.
            |pos, out| terrain.selection_boxes(pos, out),
        );
        if let Some(hit) = hit {
            interaction.progress.bounds = outline.draw(hit, &terrain);
            if captured && pointer.buttons.just_pressed(MouseButton::Right) {
                interaction.place(hit, &motion.pose, &terrain);
            }
        }
        let target = hit
            .filter(|_| captured && pointer.buttons.pressed(MouseButton::Left))
            .filter(|hit| terrain.bounds.border.contains_block(hit.pos))
            .map(|hit| hit.pos);
        interaction.mine(target, &terrain);
    }
}

impl InteractionMessages<'_, '_> {
    /// Predict only a reachable placement and never mutate the authoritative terrain mirror.
    fn place(
        &mut self,
        hit: RayHit,
        pose: &PlayerPose,
        terrain: &TerrainQuery<'_>,
    ) {
        let pos = if terrain.replaceable(hit.pos) {
            hit.pos
        } else if let Some(next) = hit.pos.0.checked_add(hit.face.normal()) {
            BlockPos(next)
        } else {
            return;
        };
        if pose.can_reach(pos)
            && let Some(slot) = self.player.predict_place(&self.content.0)
        {
            // Selection and placement can reach the server on different ticks.
            self.edits.write(PlaceBlock { pos, slot });
        }
    }

    /// Ignore pickup counts while still restarting on slot, item, durability or block changes.
    fn mine(&mut self, target: Option<BlockPos>, terrain: &TerrainQuery<'_>) {
        let bar = &self.player.inventory;
        let input = MiningInput {
            target: target.and_then(|pos| Some((pos, terrain.block(pos)?))),
            selected: bar.selected,
            held: bar
                .selected_stack()
                .map(|stack| (stack.item, stack.durability)),
        };
        if *self.previous == input {
            if target.is_some() {
                self.progress.elapsed += self.time.delta_secs();
            }
            return;
        }
        if target.is_some() || self.previous.target.is_some() {
            self.targets.write(MiningTarget(target));
        }
        self.progress.elapsed = 0.;
        let content = &self.content.0;
        let held = input.held.and_then(|(item, _)| content.items.def(item));
        self.progress.required = input
            .target
            .and_then(|(_, id)| content.blocks.def(id))
            .and_then(|block| block.mining_seconds(held, self.player.mode));
        *self.previous = input;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use voxelith_core::{ItemStack, ShapeBox};

    /// Exercise real hold transitions as well as the boundaries of the displayed stage.
    #[test]
    fn crack_stage_follows_local_formula() {
        use crate::tests::Harness;
        use bevy::ecs::system::SystemState;
        use voxelith_core::{ChunkPos, GameMode};
        let mut session = Harness::bundled(Some(vec![
            "core:air".into(),
            "base:granite".into(),
        ]));
        session.block(ChunkPos(IVec3::ZERO), BlockId(1));
        session.0.update();
        let world = session.0.world_mut();
        world.init_resource::<MiningProgress>();
        let mut state = SystemState::<(
            InteractionMessages<'_, '_>,
            TerrainQuery<'_>,
        )>::new(world);
        let (mut input, terrain) = state.get_mut(world).unwrap();
        let target = Some(BlockPos(IVec3::new(3, 4, 5)));
        input.mine(target, &terrain);
        assert_eq!(input.progress.stage(), None);
        let pick = ItemStack {
            item: input.content.0.items.id("base:stone-pickaxe").unwrap(),
            count: 1,
            durability: Some(100),
        };
        // A held-stack change must restart the same target even without a new press.
        input.player.inventory.hotbar[0] = Some(pick);
        input.player.inventory.hotbar[1] = Some(pick);
        input.mine(target, &terrain);
        assert_eq!(input.progress.required, Some(2.));
        for (elapsed, stage) in
            [(0., 0), (0.19, 0), (0.2, 1), (1., 5), (1.99, 9), (4., 9)]
        {
            input.progress.elapsed = elapsed;
            assert_eq!(input.progress.stage(), Some(stage));
        }
        input.mine(target, &terrain);
        assert_eq!(input.progress.stage(), Some(9));
        input.player.inventory.selected = 1;
        input.mine(target, &terrain);
        assert_eq!(input.progress.stage(), Some(0));
        input.mine(None, &terrain);
        assert_eq!(input.progress.stage(), None);
        input.player.mode = GameMode::Creative;
        input.mine(target, &terrain);
        assert_eq!(input.progress.required, Some(0.));
        assert_eq!(input.progress.stage(), None);
        // Changing held items replaces the target without a separate stop.
        assert_eq!(world.resource::<Messages<MiningTarget>>().len(), 5);
    }

    /// Tie the request to the slot charged even if the player immediately switches away.
    #[test]
    fn placement_uses_predicted_slot() {
        use crate::tests::Harness;
        use bevy::ecs::system::RunSystemOnce;
        use voxelith_core::{ChunkPos, Face};
        let mut session = Harness::new();
        session.block(ChunkPos(IVec3::ZERO), BlockId(1));
        session.0.update();
        let world = session.0.world_mut();
        world.init_resource::<MiningProgress>();
        let pos = BlockPos(IVec3::new(3, 4, 5));
        world
            .run_system_once(
                move |mut input: InteractionMessages<'_, '_>,
                      terrain: TerrainQuery<'_>| {
                    let stack = Some(ItemStack {
                        item: ItemId(1),
                        count: 1,
                        durability: None,
                    });
                    input.player.inventory.hotbar[0] = stack;
                    input.player.inventory.hotbar[4] = stack;
                    input.player.inventory.selected = 4;
                    let pose = PlayerPose {
                        position: pos.0.as_dvec3() + DVec3::Z * 3.,
                        yaw: 0.,
                        pitch: 0.,
                    };
                    input.place(
                        RayHit {
                            pos,
                            face: Face::Up,
                        },
                        &pose,
                        &terrain,
                    );
                    input.player.inventory.selected = 0;
                    assert_eq!(input.player.inventory.hotbar[0], stack);
                    assert_eq!(input.player.inventory.hotbar[4], None);
                },
            )
            .unwrap();
        let requests: Vec<_> = world
            .resource_mut::<Messages<PlaceBlock>>()
            .drain()
            .collect();
        assert_eq!(
            requests,
            [PlaceBlock {
                pos: BlockPos(pos.0 + IVec3::Y),
                slot: 4
            }]
        );
    }

    /// A replicated pickup changes count without resetting the clock or resending a target.
    #[test]
    fn pickup_into_held_stack_keeps_mining() {
        use crate::tests::Harness;
        use bevy::ecs::system::SystemState;
        use voxelith_core::ChunkPos;
        let mut session = Harness::bundled(Some(vec![
            "core:air".into(),
            "base:planks".into(),
        ]));
        session.block(ChunkPos(IVec3::ZERO), BlockId(1));
        session.0.update();
        let world = session.0.world_mut();
        world.init_resource::<MiningProgress>();
        let mut state = SystemState::<(
            InteractionMessages<'_, '_>,
            TerrainQuery<'_>,
        )>::new(world);
        let (mut input, terrain) = state.get_mut(world).unwrap();
        let target = Some(BlockPos(IVec3::new(3, 4, 5)));
        input.player.inventory.hotbar[0] = Some(ItemStack {
            item: input.content.0.items.id("base:planks").unwrap(),
            count: 1,
            durability: None,
        });
        input.mine(target, &terrain);
        input.progress.elapsed = 1.;
        input.player.inventory.hotbar[0].as_mut().unwrap().count += 1;
        input.mine(target, &terrain);
        assert_eq!(input.progress.stage(), Some(Cracks::STAGES / 2));
        assert_eq!(world.resource::<Messages<MiningTarget>>().len(), 1);
    }

    /// Render the real crack component against slab and snow selection boxes.
    #[test]
    fn crack_matches_partial_shape() {
        use crate::tests::Harness;
        use bevy::ecs::system::RunSystemOnce;
        use voxelith_core::ChunkPos;
        let mut session = Harness::bundled(Some(vec![
            "core:air".into(),
            "base:slab-planks".into(),
            "base:snow-layer-1".into(),
        ]));
        let pos = BlockPos(IVec3::new(3, 4, 5));
        let world = session.0.world_mut();
        world.insert_resource(Cracks(vec![default(); Cracks::STAGES]));
        world.run_system_once(Cracks::spawn).unwrap();
        for (id, height) in [(1, 0.5), (2, 0.125)] {
            session.block(ChunkPos(IVec3::ZERO), BlockId(id));
            session.0.update();
            let world = session.0.world_mut();
            let bounds = world
                .run_system_once(move |terrain: TerrainQuery<'_>| {
                    let mut boxes = Vec::new();
                    terrain.selection_boxes(pos, &mut boxes);
                    Outline::bounds(&boxes)
                })
                .unwrap();
            world.insert_resource(MiningProgress {
                bounds,
                elapsed: 0.5,
                required: Some(1.),
            });
            world.run_system_once(Cracks::show).unwrap();
            let mut overlay = world.query_filtered::<(&Transform, &Visibility), With<CrackOverlay>>();
            let (transform, visibility) = overlay.single(world).unwrap();
            assert_eq!(*visibility, Visibility::Visible);
            assert_eq!(
                transform.translation,
                Vec3::new(3.5, 4. + height / 2., 5.5)
            );
            assert_eq!(transform.scale, Vec3::new(1., height, 1.) + 0.002);
        }
    }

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
