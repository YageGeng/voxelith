use crate::session::SessionResources;
use bevy::{
    ecs::system::SystemParam,
    math::DVec3,
    prelude::*,
    window::{CursorGrabMode, CursorOptions},
};
use voxelith_core::{
    Aabb, BlockId, BlockPos, Content, FireContent, FireState, FoodDef,
    GameMode, InventoryAction, ItemId, ItemStack, PitAction, Ray, RayHit,
    Vitals,
};
use voxelith_protocol::{
    FirePit, Hold, HoldUse, Interact, InventoryRequest, MiningTarget,
    PlaceBlock, PlayerPose,
};

use crate::{
    ClientContent, ClientInventory, ClientSet, ClientState,
    chunks::TerrainQuery,
    input::{Action, Input},
    items::PitIndex,
    player::Motion,
    render::RenderOrigin,
};

pub struct InteractionPlugin;

impl Plugin for InteractionPlugin {
    /// Target the current camera ray and use the slot selected this frame.
    fn build(&self, app: &mut App) {
        // Motion is sampled before Update. Predict placement before refreshing the HUD.
        // Run even when death gates the input set so active holds send their stops.
        let interact = Pointer::interact
            .run_if(crate::Paused::active)
            .after(ClientSet::Input)
            .before(ClientSet::Present);
        // Interaction owns the ray result even in clients without a HUD.
        // A new world must never inherit a previous mining or use target.
        app.session_resource::<Aim>()
            .session_resource::<MiningProgress>()
            .session_resource::<UseProgress>()
            .add_systems(OnEnter(ClientState::Playing), Cracks::spawn)
            // Gameplay input is gated on pause, so release both channels at the transition.
            .add_systems(
                OnEnter(crate::MenuScreen::Pause),
                Pointer::cancel.run_if(in_state(ClientState::Playing)),
            )
            .add_systems(
                Update,
                (interact, (Cracks::show, UseProgress::show).in_set(ClientSet::Present))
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
#[derive(Resource, Default, typed_builder::TypedBuilder)]
struct MiningProgress {
    // The previous target must expire together with this world's animation.
    #[builder(default)]
    previous: MiningInput,
    #[builder(default)]
    bounds: Option<Aabb>,
    elapsed: f32,
    #[builder(default, setter(strip_option))]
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
            // Keep this root scoped to its world, including the saving screen.
            DespawnOnExit(crate::AppState::Session),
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

/// Track only the locally predicted hold, never consume a stack before the server does.
#[derive(Resource, Default)]
pub(crate) struct UseProgress {
    held: Option<(Hold, ItemStack)>,
    elapsed: f32,
}

#[derive(Component)]
struct UseRing;

impl UseProgress {
    /// Use the server's timing for the active kind of hold.
    fn duration(hold: Hold) -> f32 {
        if hold.target.is_some() {
            FireState::IGNITE_DURATION.as_secs_f32()
        } else {
            FoodDef::BITE_DURATION.as_secs_f32()
        }
    }

    /// Allocate the four gradient stops once per HUD, then slide the middle pair.
    fn gradient() -> BorderGradient {
        let shade = Color::srgba(0., 0., 0., 0.6);
        ConicGradient::new(
            UiPosition::CENTER,
            vec![
                AngularColorStop::new(Color::WHITE, 0.),
                AngularColorStop::new(Color::WHITE, 0.),
                AngularColorStop::new(shade, 0.),
                AngularColorStop::new(shade, std::f32::consts::TAU),
            ],
        )
        .into()
    }

    /// Position the ring above slot children, which are rebuilt on inventory corrections.
    pub(crate) fn spawn(bar: &mut ChildSpawnerCommands<'_>) {
        bar.spawn((
            UseRing,
            ZIndex(1),
            Self::gradient(),
            Node {
                position_type: PositionType::Absolute,
                display: Display::None,
                width: px(crate::ui::Slot::SIZE),
                height: px(crate::ui::Slot::SIZE),
                border: UiRect::all(px(3)),
                border_radius: BorderRadius::MAX,
                ..default()
            },
        ));
    }

    /// Move a hard conic color stop clockwise as the held action progresses.
    fn show(
        progress: Res<'_, Self>,
        ring: Single<'_, '_, (&mut Node, &mut BorderGradient), With<UseRing>>,
    ) {
        use crate::ui::Slot;
        let (mut ring, mut border) = ring.into_inner();
        let Some((hold, _)) = progress.held else {
            if ring.display != Display::None {
                ring.display = Display::None;
            }
            return;
        };
        // Only the gradient animates between changes to the active slot.
        let left = px(f32::from(hold.slot) * (Slot::SIZE + Slot::GAP));
        if ring.display != Display::Flex || ring.left != left {
            ring.display = Display::Flex;
            ring.left = left;
        }
        let angle =
            std::f32::consts::TAU * progress.elapsed / Self::duration(hold);
        // Reuse the stop buffer without touching layout or repainting a paused ring.
        if let [Gradient::Conic(gradient)] =
            border.bypass_change_detection().0.as_mut_slice()
            && let [_, white, shade, _] = gradient.stops.as_mut_slice()
            && white.angle != Some(angle)
        {
            white.angle = Some(angle);
            shade.angle = Some(angle);
            border.set_changed();
        }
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
    Chest(BlockPos),
}

/// Cache fire IDs only after the Welcome tables have been applied.
#[derive(Resource)]
pub(crate) struct ClientFire(pub(crate) FireContent);

/// Cache the negotiated harvest target, absent in packs without blueberries.
#[derive(Resource)]
pub(crate) struct RipeBush(Option<BlockId>);

impl RipeBush {
    const CODE: &str = "base:berry-bush-blueberry-ripe";
}

impl From<&Content> for RipeBush {
    /// Resolve the block once per handshake, after applying the server's block order.
    fn from(content: &Content) -> Self {
        Self(content.blocks.id(Self::CODE))
    }
}

/// Resolve what the crosshair points at from terrain and replicated pits.
#[derive(SystemParam)]
struct Targeting<'w, 's> {
    content: Res<'w, ClientContent>,
    ripe: Res<'w, RipeBush>,
    fire: Res<'w, ClientFire>,
    aim: ResMut<'w, Aim>,
    index: Res<'w, PitIndex>,
    pits: Query<'w, 's, &'static FirePit>,
}

/// The one effect of a new right click, decided before anything is sent.
enum RightClick {
    Interact(Interact),
    // Ignition and eating continue until the button or the stack changes.
    Hold(Hold, ItemStack),
    Place(BlockPos),
    OpenChest(BlockPos),
}

/// Turn pointer input into predictions and requests to the server.
#[derive(SystemParam)]
struct Interaction<'w, 's> {
    target: Targeting<'w, 's>,
    // Resolve the held stack after keyboard input and owner corrections.
    player: ResMut<'w, ClientInventory>,
    progress: ResMut<'w, MiningProgress>,
    time: Res<'w, Time>,
    edits: MessageWriter<'w, PlaceBlock>,
    // Food holds are independent of the mining target and can start on a miss.
    local: Res<'w, crate::vitals::LocalVitals>,
    use_progress: ResMut<'w, UseProgress>,
    uses: MessageWriter<'w, HoldUse>,
    interactions: MessageWriter<'w, Interact>,
    requests: MessageWriter<'w, InventoryRequest>,
    // Starts and cancellations must share the same ordered channel.
    targets: MessageWriter<'w, MiningTarget>,
}

/// The primary window owns capture and consumes the initial click.
#[derive(SystemParam)]
pub(crate) struct Pointer<'w, 's> {
    window: Single<'w, 's, (&'static Window, &'static mut CursorOptions)>,
    buttons: Res<'w, ButtonInput<MouseButton>>,
}

impl Pointer<'_, '_> {
    /// Stop at the first surface even when its centre is outside edit reach.
    fn target(
        pose: &PlayerPose,
        dir: DVec3,
        boxes: impl Fn(BlockPos, &mut Vec<Aabb>) -> BlockPos,
    ) -> Option<RayHit> {
        Ray {
            origin: pose.eye(),
            dir,
            max_dist: PlayerPose::REACH,
        }
        // Charge reach and edits against the pad's owner, not its supporting water.
        .cast_with_owner(boxes)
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
        // Escape is routed by the menu before gameplay systems run.
        if !self.window.0.focused {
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

    /// End active holds even when a remote server ignores pause requests.
    fn cancel(
        mut mining: ResMut<'_, MiningProgress>,
        mut using: ResMut<'_, UseProgress>,
        mut targets: MessageWriter<'_, MiningTarget>,
        mut uses: MessageWriter<'_, HoldUse>,
    ) {
        if mining.previous.target.is_some() {
            *mining = default();
            targets.write(MiningTarget(None));
        }
        if using.held.is_some() {
            *using = default();
            uses.write(HoldUse(None));
        }
    }

    /// Cast in world space and cancel the previous attempt even on a complete miss.
    fn interact(
        mut pointer: Pointer<'_, '_>,
        motion: Res<'_, Motion>,
        terrain: TerrainQuery<'_>,
        mut outline: Outline<'_, '_>,
        mut interaction: Interaction<'_, '_>,
        (screen, input): (Res<'_, crate::InventoryScreen>, Res<'_, Input>),
    ) {
        // Cancel mining on open and consume the closing frame before normal capture resumes.
        if screen.open
            || screen.just_closed
            || interaction.local.dead().is_some()
        {
            interaction.target.aim.set_if_neq(Aim::Other);
            interaction.hold(true);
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
        }
        interaction.target.update(hit, &terrain);
        // Route only a new press. A harvest must never turn into eating as the bush changes.
        let using = [Action::Use, Action::UseItem];
        let held = using.iter().any(|action| input.pressed(*action));
        // End the previous hold even if a release and a new press share one frame.
        interaction.hold(
            !captured
                || !held
                || using.iter().any(|action| input.just_released(*action)),
        );
        let started = using.into_iter().find(|a| input.just_pressed(*a));
        if let Some(action) = started.filter(|_| captured) {
            interaction.right_click(hit, &motion.pose, &terrain, action, held);
        }
        let target = hit
            .filter(|_| captured && input.pressed(Action::Attack))
            .filter(|hit| terrain.bounds.border.contains_block(hit.pos))
            .map(|hit| hit.pos);
        interaction.mine(target, &terrain);
    }
}

impl Targeting<'_, '_> {
    /// Resolve the ray once for both held-use validation and the selection label.
    fn update(&mut self, hit: Option<RayHit>, terrain: &TerrainQuery<'_>) {
        let target = hit.and_then(|hit| {
            let pos = hit.pos;
            let id = terrain.block(pos)?;
            if Some(id) == self.ripe.0 {
                return Some(Aim::Ripe(pos));
            }
            if self.content.0.blocks.def(id).is_some_and(|b| b.container) {
                return Some(Aim::Chest(pos));
            }
            let lit = self.fire.0.pit_lit(id)?;
            // Terrain and entity replication can arrive in different frames.
            let replica = self
                .index
                .0
                .get(&pos)
                .and_then(|&entity| self.pits.get(entity).ok())
                .copied();
            Some(Aim::Pit { pos, lit, replica })
        });
        self.aim.set_if_neq(target.unwrap_or_default());
    }

    /// Translate the latest replica into the same inputs used by the server.
    fn pit_action(
        &self,
        stack: Option<&ItemStack>,
    ) -> Option<(BlockPos, PitAction)> {
        let Aim::Pit { pos, lit, replica } = *self.aim else {
            return None;
        };
        let action = self.fire.0.choose(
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
}

impl Interaction<'_, '_> {
    /// Reserve bush and pit interactions before falling back to placement or eating.
    fn decide(
        &self,
        hit: Option<RayHit>,
        terrain: &TerrainQuery<'_>,
        using: Action,
        held: bool,
    ) -> Option<RightClick> {
        let bar = &self.player.inventory;
        let slot = bar.selected;
        let stack = bar.selected_stack().copied();
        if let Aim::Ripe(pos) = *self.target.aim {
            return Some(RightClick::Interact(Interact { pos, slot }));
        }
        if let Some((pos, action)) = self.target.pit_action(stack.as_ref()) {
            let PitAction::Ignite(drill) = action else {
                return Some(RightClick::Interact(Interact { pos, slot }));
            };
            let hold = Hold {
                slot,
                target: Some(pos),
            };
            return held.then_some(RightClick::Hold(hold, drill));
        }
        if let Aim::Chest(pos) = *self.target.aim
            && using != Action::UseItem
        {
            return Some(RightClick::OpenChest(pos));
        }
        let stack = stack?;
        let def = self.target.content.0.items.def(stack.item)?;
        if let Some(hit) = hit
            && def.block.is_some()
        {
            let pos = if terrain.replaceable(hit.pos) {
                hit.pos
            } else {
                BlockPos(hit.pos.0.checked_add(hit.face.normal())?)
            };
            return Some(RightClick::Place(pos));
        }
        (held && def.food.is_some() && self.can_eat())
            .then_some(RightClick::Hold(Hold { slot, target: None }, stack))
    }

    /// Send the decision and predict only a reachable placement.
    fn right_click(
        &mut self,
        hit: Option<RayHit>,
        pose: &PlayerPose,
        terrain: &TerrainQuery<'_>,
        using: Action,
        held: bool,
    ) {
        let Some(action) = self.decide(hit, terrain, using, held) else {
            return;
        };
        match action {
            RightClick::Interact(request) => {
                self.interactions.write(request);
            },
            RightClick::OpenChest(pos) => {
                // The screen waits for the snapshot that carries the contents.
                let request = self.player.act(
                    InventoryAction::OpenChest(pos),
                    &self.target.content.0,
                );
                self.requests.write(request);
            },
            RightClick::Hold(hold, stack) => {
                // Keep the original hand for cancellation without predicting
                // inventory changes.
                self.use_progress.held = Some((hold, stack));
                self.use_progress.elapsed = 0.;
                self.uses.write(HoldUse(Some(hold)));
            },
            RightClick::Place(pos) => {
                if pose.can_reach(pos)
                    && let Some(slot) =
                        self.player.predict_place(&self.target.content.0)
                {
                    // Selection and placement can reach the server on different ticks.
                    self.edits.write(PlaceBlock { pos, slot });
                }
            },
        }
    }

    /// Suppress prediction for full survival players while still allowing creative eating.
    fn can_eat(&self) -> bool {
        self.player.mode == GameMode::Creative
            || self
                .local
                .meters
                .is_none_or(|v| v.satiety < Vitals::MAX_SATIETY)
    }

    /// Stop on invalid input and cycle the ring only for repeated bites.
    fn hold(&mut self, released: bool) {
        let Some((hold, original)) = self.use_progress.held else {
            return;
        };
        let bar = &self.player.inventory;
        let valid = match hold.target {
            // Bite count and freshness can change without replacing the food.
            None => {
                self.can_eat()
                    && bar
                        .selected_stack()
                        .is_some_and(|s| s.item == original.item)
            },
            Some(target) => {
                bar.selected_stack() == Some(&original)
                    && matches!(self.target.pit_action(Some(&original)), Some((pos, PitAction::Ignite(_))) if pos == target)
            },
        };
        if released || bar.selected != hold.slot || !valid {
            self.use_progress.held = None;
            self.uses.write(HoldUse(None));
        } else {
            let elapsed = self.use_progress.elapsed + self.time.delta_secs();
            let duration = UseProgress::duration(hold);
            // Ignition is a single action even if the server response is delayed.
            self.use_progress.elapsed = if hold.target.is_some() {
                elapsed.min(duration)
            } else {
                elapsed % duration
            };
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
        if self.progress.previous == input {
            if target.is_some() {
                self.progress.elapsed += self.time.delta_secs();
            }
            return;
        }
        if target.is_some() || self.progress.previous.target.is_some() {
            self.targets.write(MiningTarget(target));
        }
        self.progress.elapsed = 0.;
        let content = &self.target.content.0;
        let held = input.held.and_then(|(item, _)| content.items.def(item));
        self.progress.required = input
            .target
            .and_then(|(_, id)| content.blocks.def(id))
            .and_then(|block| block.mining_seconds(held, self.player.mode));
        self.progress.previous = input;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use voxelith_core::{ItemStack, ShapeBox};

    impl crate::tests::Harness {
        /// Stream adjacent targets and independently replicate each rack state.
        fn click_scene() -> Self {
            use voxelith_core::{ChunkPos, LocalIndex};
            let mut session = Self::bundled(None);
            let chunk = ChunkPos(IVec3::ZERO);
            session.block(chunk, BlockId::AIR);
            let world = session.0.world_mut();
            let content = &world.resource::<ClientContent>().0;
            let changes = [
                "berry-bush-blueberry-ripe",
                "fire-pit",
                "fire-pit-lit",
                "fire-pit",
                "fire-pit",
                "fire-pit",
                "granite",
                "chest",
            ]
            .into_iter()
            .enumerate()
            .map(|(i, code)| {
                (
                    LocalIndex::new(3 + i as u8, 4, 5),
                    content.blocks.id(&format!("base:{code}")).unwrap().into(),
                )
            })
            .collect();
            let raw = content.items.id("base:bolete").unwrap();
            let cooked = content.items.id("base:roasted-bolete").unwrap();
            let racks = [
                (120, None),
                (720, ItemStack::fresh(raw, 3, content)),
                (0, None),
                (60, ItemStack::fresh(raw, 4, content)),
                (60, ItemStack::fresh(cooked, 1, content)),
            ];
            world.write_message(voxelith_protocol::TerrainEvent::Batch(
                voxelith_protocol::BlockBatch { chunk, changes },
            ));
            for (i, (fuel_minutes, stack)) in racks.into_iter().enumerate() {
                world.spawn(FirePit {
                    pos: BlockPos(IVec3::new(4 + i as i32, 4, 5)),
                    fuel_minutes,
                    rack: stack.map(|s| (s, 30)),
                });
            }
            session.0.update();
            session
                .0
                .init_resource::<Aim>()
                .init_resource::<MiningProgress>()
                .init_resource::<UseProgress>();
            session
        }
    }

    /// Entering the pause page cancels both holds without waiting for another input frame.
    #[test]
    fn pause_cancels_active_holds() {
        let mut app = App::new();
        app.add_plugins((bevy::state::app::StatesPlugin, InteractionPlugin))
            .insert_state(ClientState::Playing)
            .add_message::<MiningTarget>()
            .add_message::<HoldUse>()
            .init_resource::<MiningProgress>()
            .init_resource::<UseProgress>();
        let world = app.world_mut();
        world.resource_mut::<MiningProgress>().previous.target =
            Some((BlockPos(IVec3::ZERO), BlockId(1)));
        world.resource_mut::<UseProgress>().held = Some((
            Hold {
                slot: 0,
                target: None,
            },
            ItemStack::builder().item(ItemId(1)).count(1).build(),
        ));
        // Returning from settings crosses the same boundary without starting new holds.
        for _ in 0..2 {
            world.run_schedule(OnEnter(crate::MenuScreen::Pause));
        }
        assert!(world.resource::<MiningProgress>().previous.target.is_none());
        assert!(world.resource::<UseProgress>().held.is_none());
        assert_eq!(
            world
                .resource_mut::<Messages<MiningTarget>>()
                .drain()
                .collect::<Vec<_>>(),
            [MiningTarget(None)]
        );
        assert_eq!(
            world
                .resource_mut::<Messages<HoldUse>>()
                .drain()
                .collect::<Vec<_>>(),
            [HoldUse(None)]
        );
    }

    /// Every click writes exactly one prioritized request or leaves all channels empty.
    #[test]
    fn right_click_routes_by_priority() {
        use crate::tests::Harness;
        use bevy::ecs::system::SystemState;
        use voxelith_core::Face;
        #[derive(Debug, PartialEq)]
        enum Effect {
            Instant,
            Ignite,
            Place,
            Eat,
            Open,
            Nothing,
        }
        use Effect::*;
        let mut session = Harness::click_scene();
        let world = session.0.world_mut();
        let mut state =
            SystemState::<(Interaction<'_, '_>, TerrainQuery<'_>)>::new(world);
        // X coordinates index the adjacent targets in click_scene.
        for (x, code, expected) in [
            (3, "", Instant),
            (3, "planks", Instant),
            (3, "blueberry", Instant),
            (4, "bow-drill", Ignite),
            (5, "bow-drill", Nothing),
            (6, "bow-drill", Nothing),
            (4, "planks", Instant),
            (5, "log-oak", Instant),
            (5, "stick", Instant),
            (5, "torch-out", Instant),
            (4, "stick", Nothing),
            (4, "bolete", Instant),
            (5, "bolete", Instant),
            (7, "bolete", Eat),
            (8, "bolete", Eat),
            (5, "", Instant),
            (4, "", Nothing),
            (4, "torch-out", Place),
            (9, "planks", Place),
            (4, "blueberry", Eat),
            (9, "blueberry", Eat),
            (9, "", Nothing),
            (10, "", Open),
            (10, "planks", Open),
            (10, "blueberry", Open),
        ] {
            let pos = BlockPos(IVec3::new(x, 4, 5));
            let hit = Some(RayHit {
                pos,
                face: Face::Up,
            });
            let pose = PlayerPose {
                position: pos.0.as_dvec3() + DVec3::Z * 3.,
                ..Harness::POSE
            };
            let (mut input, terrain) = state.get_mut(world).unwrap();
            let content = &input.target.content.0;
            let stack = (!code.is_empty()).then(|| {
                ItemStack::fresh(
                    content.items.id(&format!("base:{code}")).unwrap(),
                    1,
                    content,
                )
                .unwrap()
            });
            input.player.inventory.selected = 2;
            input.player.inventory.hotbar[2] = stack;
            input.use_progress.held = None;
            input.target.update(hit, &terrain);
            input.right_click(hit, &pose, &terrain, Action::Use, true);
            let mut actions = Vec::new();
            for message in world.resource_mut::<Messages<Interact>>().drain() {
                assert_eq!(message, Interact { pos, slot: 2 });
                actions.push(Instant);
            }
            for message in world.resource_mut::<Messages<PlaceBlock>>().drain()
            {
                assert_eq!(
                    message,
                    PlaceBlock {
                        pos: BlockPos(pos.0 + IVec3::Y),
                        slot: 2
                    }
                );
                actions.push(Place);
            }
            for message in world.resource_mut::<Messages<HoldUse>>().drain() {
                let hold = message.0.unwrap();
                assert_eq!(hold.slot, 2);
                if let Some(target) = hold.target {
                    assert_eq!(target, pos);
                    actions.push(Ignite);
                } else {
                    actions.push(Eat);
                }
            }
            for message in
                world.resource_mut::<Messages<InventoryRequest>>().drain()
            {
                assert_eq!(message.action, InventoryAction::OpenChest(pos));
                actions.push(Open);
            }
            let want = (expected != Nothing).then_some(expected);
            assert_eq!(actions, want.as_slice(), "x={x}, hand={code}");
        }
    }

    /// The second use action skips the chest, so a block can be placed against it.
    #[test]
    fn use_item_places_against_chest() {
        use crate::tests::Harness;
        use bevy::ecs::system::SystemState;
        let mut session = Harness::click_scene();
        let world = session.0.world_mut();
        let mut state =
            SystemState::<(Interaction<'_, '_>, TerrainQuery<'_>)>::new(world);
        let (mut input, terrain) = state.get_mut(world).unwrap();
        let pos = BlockPos(IVec3::new(10, 4, 5));
        let hit = Some(RayHit {
            pos,
            face: voxelith_core::Face::Up,
        });
        let pose = PlayerPose {
            position: pos.0.as_dvec3() + DVec3::Z * 3.,
            ..Harness::POSE
        };
        let content = &input.target.content.0;
        let planks = content.items.id("base:planks").unwrap();
        input.player.inventory.hotbar[0] = ItemStack::fresh(planks, 1, content);
        input.target.update(hit, &terrain);
        input.right_click(hit, &pose, &terrain, Action::UseItem, true);
        assert_eq!(
            world.resource_mut::<Messages<PlaceBlock>>().drain().count(),
            1
        );
        assert!(world.resource::<Messages<InventoryRequest>>().is_empty());
    }

    /// A delayed block update must neither wrap the ignition ring nor resend the start.
    #[test]
    fn ignite_hold_sends_once() {
        use crate::tests::Harness;
        use bevy::ecs::system::SystemState;
        use voxelith_core::Face;
        let mut session = Harness::click_scene();
        let world = session.0.world_mut();
        world
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_secs(1));
        let mut state =
            SystemState::<(Interaction<'_, '_>, TerrainQuery<'_>)>::new(world);
        let (mut input, terrain) = state.get_mut(world).unwrap();
        let pos = BlockPos(IVec3::new(4, 4, 5));
        let hit = Some(RayHit {
            pos,
            face: Face::Up,
        });
        let drill = input.target.content.0.items.id("base:bow-drill").unwrap();
        input.player.inventory.hotbar[0] =
            ItemStack::fresh(drill, 1, &input.target.content.0);
        input.target.update(hit, &terrain);
        input.right_click(hit, &Harness::POSE, &terrain, Action::Use, true);
        for second in 1..=4u8 {
            input.hold(false);
            assert!(
                (input.use_progress.elapsed - f32::from(second.min(3))).abs()
                    < f32::EPSILON
            );
        }
        input.hold(true);
        input.hold(true);
        assert!(input.use_progress.held.is_none());
        assert_eq!(
            world
                .resource_mut::<Messages<HoldUse>>()
                .drain()
                .collect::<Vec<_>>(),
            [
                HoldUse(Some(Hold {
                    slot: 0,
                    target: Some(pos)
                })),
                HoldUse(None)
            ]
        );
    }

    /// Stop the hold once when the ray, drill, fuel or server block changes.
    #[test]
    fn ignition_cancels_without_a_release() {
        use crate::tests::Harness;
        use bevy::ecs::system::SystemState;
        use voxelith_core::Face;
        let mut session = Harness::click_scene();
        let world = session.0.world_mut();
        let mut state =
            SystemState::<(Interaction<'_, '_>, TerrainQuery<'_>)>::new(world);
        let pos = BlockPos(IVec3::new(4, 4, 5));
        let hit = Some(RayHit {
            pos,
            face: Face::Up,
        });
        let content = &world.resource::<ClientContent>().0;
        let drill = ItemStack::fresh(
            content.items.id("base:bow-drill").unwrap(),
            1,
            content,
        )
        .unwrap();
        // An exhausted drill cannot begin a hold even on a fueled pit.
        let (mut input, terrain) = state.get_mut(world).unwrap();
        let mut exhausted = drill;
        exhausted.durability = Some(0);
        input.player.inventory.hotbar[0] = Some(exhausted);
        input.target.update(hit, &terrain);
        input.right_click(hit, &Harness::POSE, &terrain, Action::Use, true);
        assert!(input.use_progress.held.is_none());
        assert!(world.resource::<Messages<HoldUse>>().is_empty());
        for (target, durability, lit, fuel) in [
            (None, drill.durability, false, 120),
            (hit, Some(9), false, 120),
            (hit, drill.durability, true, 120),
            (hit, drill.durability, false, 0),
        ] {
            let (mut input, terrain) = state.get_mut(world).unwrap();
            input.player.inventory.hotbar[0] = Some(drill);
            input.target.update(hit, &terrain);
            input.right_click(hit, &Harness::POSE, &terrain, Action::Use, true);
            input.target.update(target, &terrain);
            if let Aim::Pit {
                lit: burning,
                replica: Some(pit),
                ..
            } = &mut *input.target.aim
            {
                *burning = lit;
                pit.fuel_minutes = fuel;
            }
            input.player.inventory.hotbar[0]
                .as_mut()
                .unwrap()
                .durability = durability;
            input.hold(false);
            input.hold(false);
            assert!(input.use_progress.held.is_none());
            assert_eq!(
                world
                    .resource_mut::<Messages<HoldUse>>()
                    .drain()
                    .collect::<Vec<_>>(),
                [
                    HoldUse(Some(Hold {
                        slot: 0,
                        target: Some(pos)
                    })),
                    HoldUse(None)
                ]
            );
        }
    }

    /// Route a single press once, then cancel food on slot changes and releases.
    #[test]
    fn right_click_priority() {
        use crate::tests::Harness;
        use bevy::ecs::system::SystemState;
        use voxelith_core::Face;
        let mut session = Harness::click_scene();
        let world = session.0.world_mut();
        let mut state =
            SystemState::<(Interaction<'_, '_>, TerrainQuery<'_>)>::new(world);
        let (mut input, terrain) = state.get_mut(world).unwrap();
        let pos = BlockPos(IVec3::new(3, 4, 5));
        let pose = PlayerPose {
            position: pos.0.as_dvec3() + DVec3::Z * 3.,
            yaw: 0.,
            pitch: 0.,
        };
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
        input.target.update(Some(bush), &terrain);
        input.right_click(Some(bush), &pose, &terrain, Action::Use, false);
        input.target.update(Some(other), &terrain);
        input.right_click(Some(other), &pose, &terrain, Action::Use, false);
        input.player.inventory.selected = 1;
        input.target.update(Some(bush), &terrain);
        input.right_click(Some(bush), &pose, &terrain, Action::Use, true);
        input.target.update(Some(other), &terrain);
        input.right_click(Some(other), &pose, &terrain, Action::Use, false);
        assert!(input.use_progress.held.is_none());
        input.target.update(Some(other), &terrain);
        input.right_click(Some(other), &pose, &terrain, Action::Use, true);
        input.player.inventory.selected = 2;
        input.hold(false);
        input.target.update(None, &terrain);
        input.right_click(None, &pose, &terrain, Action::Use, true);
        input.hold(true);
        assert_eq!(
            world
                .resource_mut::<Messages<Interact>>()
                .drain()
                .collect::<Vec<_>>(),
            [Interact { pos, slot: 0 }, Interact { pos, slot: 1 }]
        );
        assert_eq!(
            world
                .resource_mut::<Messages<PlaceBlock>>()
                .drain()
                .collect::<Vec<_>>(),
            [PlaceBlock {
                pos: BlockPos(other.pos.0 + IVec3::Y),
                slot: 0
            }]
        );
        assert_eq!(
            world
                .resource_mut::<Messages<HoldUse>>()
                .drain()
                .map(|m| m.0)
                .collect::<Vec<_>>(),
            [
                Some(Hold {
                    slot: 1,
                    target: None
                }),
                None,
                Some(Hold {
                    slot: 2,
                    target: None
                }),
                None
            ]
        );
    }

    /// Repeated bites advance only the local ring until a single release stops the server.
    #[test]
    fn continuous_eating_sends_only_edges() {
        use crate::tests::Harness;
        use bevy::ecs::system::SystemState;
        let mut session = Harness::bundled(None);
        session.0.update();
        let world = session.0.world_mut();
        world.init_resource::<Aim>();
        world.init_resource::<MiningProgress>();
        world.init_resource::<UseProgress>();
        world
            .resource_mut::<Time>()
            .advance_by(FoodDef::BITE_DURATION / 4);
        let mut state =
            SystemState::<(Interaction<'_, '_>, TerrainQuery<'_>)>::new(world);
        let (mut input, terrain) = state.get_mut(world).unwrap();
        let item = input.target.content.0.items.id("base:blueberry").unwrap();
        input.player.inventory.hotbar[0] =
            ItemStack::fresh(item, 5, &input.target.content.0);
        input.right_click(None, &Harness::POSE, &terrain, Action::Use, true);
        for frame in 1..=13u8 {
            input.hold(false);
            let expected = FoodDef::BITE_DURATION.as_secs_f32()
                * f32::from(frame % 4)
                / 4.;
            assert!(
                (input.use_progress.elapsed - expected).abs() < f32::EPSILON
            );
        }
        input.hold(true);
        input.hold(true);
        assert_eq!(
            world
                .resource_mut::<Messages<HoldUse>>()
                .drain()
                .map(|m| m.0)
                .collect::<Vec<_>>(),
            [
                Some(Hold {
                    slot: 0,
                    target: None
                }),
                None
            ]
        );
    }

    /// Advancing a bite should repaint the gradient without invalidating slot layout.
    #[test]
    fn eating_animation_keeps_layout_clean() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        let ring = world
            .spawn((UseRing, Node::default(), UseProgress::gradient()))
            .id();
        world.insert_resource(UseProgress {
            held: Some((
                Hold {
                    slot: 2,
                    target: None,
                },
                ItemStack::builder().item(ItemId(1)).count(1).build(),
            )),
            elapsed: 0.,
        });
        world.run_system_once(UseProgress::show).unwrap();
        assert_eq!(world.get::<Node>(ring).unwrap().display, Display::Flex);
        world.clear_trackers();
        world.resource_mut::<UseProgress>().elapsed = 0.5;
        world.run_system_once(UseProgress::show).unwrap();
        let ring = world.entity(ring);
        assert!(!ring.get_ref::<Node>().unwrap().is_changed());
        assert!(ring.get_ref::<BorderGradient>().unwrap().is_changed());
    }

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
        world.init_resource::<Aim>();
        world.init_resource::<MiningProgress>();
        world.init_resource::<UseProgress>();
        let mut state =
            SystemState::<(Interaction<'_, '_>, TerrainQuery<'_>)>::new(world);
        let (mut input, terrain) = state.get_mut(world).unwrap();
        let target = Some(BlockPos(IVec3::new(3, 4, 5)));
        input.mine(target, &terrain);
        assert_eq!(input.progress.stage(), None);
        // Use stack defaults so non-food fixtures carry no spoilage.
        let pick = ItemStack::builder()
            .item(
                input
                    .target
                    .content
                    .0
                    .items
                    .id("base:stone-pickaxe")
                    .unwrap(),
            )
            .count(1)
            .durability(Some(100))
            .build();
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
        world.init_resource::<Aim>();
        world.init_resource::<MiningProgress>();
        world.init_resource::<UseProgress>();
        let pos = BlockPos(IVec3::new(3, 4, 5));
        world
            .run_system_once(
                move |mut input: Interaction<'_, '_>,
                      terrain: TerrainQuery<'_>| {
                    let stack = Some(
                        ItemStack::builder().item(ItemId(1)).count(1).build(),
                    );
                    input.player.inventory.hotbar[0] = stack;
                    input.player.inventory.hotbar[4] = stack;
                    input.player.inventory.selected = 4;
                    let pose = PlayerPose {
                        position: pos.0.as_dvec3() + DVec3::Z * 3.,
                        yaw: 0.,
                        pitch: 0.,
                    };
                    let hit = RayHit {
                        pos,
                        face: Face::Up,
                    };
                    input.right_click(
                        Some(hit),
                        &pose,
                        &terrain,
                        Action::Use,
                        true,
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
        world.init_resource::<Aim>();
        world.init_resource::<MiningProgress>();
        world.init_resource::<UseProgress>();
        let mut state =
            SystemState::<(Interaction<'_, '_>, TerrainQuery<'_>)>::new(world);
        let (mut input, terrain) = state.get_mut(world).unwrap();
        let target = Some(BlockPos(IVec3::new(3, 4, 5)));
        input.player.inventory.hotbar[0] = Some(
            ItemStack::builder()
                .item(input.target.content.0.items.id("base:planks").unwrap())
                .count(1)
                .build(),
        );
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
            world.insert_resource(
                MiningProgress::builder()
                    .bounds(bounds)
                    .elapsed(0.5)
                    .required(1.)
                    .build(),
            );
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

    /// Repeated focus loss must leave Bevy change detection quiet.
    #[test]
    fn cursor_release_only_writes_once() {
        use bevy::ecs::system::SystemState;
        let mut world = World::new();
        world.init_resource::<ButtonInput<MouseButton>>();
        let id = world
            .spawn((Window::default(), CursorOptions::default()))
            .id();
        let mut state = SystemState::<Pointer<'_, '_>>::new(&mut world);
        for focused in [false, true] {
            world.get_mut::<Window>(id).unwrap().focused = focused;
            state.get_mut(&mut world).unwrap().set_capture(true);
            assert_eq!(state.get_mut(&mut world).unwrap().captured(), focused);
            let cursor = world.get::<CursorOptions>(id).unwrap();
            assert_ne!(cursor.visible, focused);
            assert_eq!(cursor.grab_mode == CursorGrabMode::Locked, focused);
            world.clear_trackers();
            assert_eq!(state.get_mut(&mut world).unwrap().captured(), focused);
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
