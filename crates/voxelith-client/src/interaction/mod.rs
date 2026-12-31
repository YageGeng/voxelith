//! Route captured world input after prediction and before presentation.
mod actions;
mod blanks;
mod click;
mod held_use;
mod mining;
mod placing;
mod smithing;
mod stab;
mod targeting;

use bevy::{
    ecs::system::SystemParam,
    math::DVec3,
    prelude::*,
    window::{CursorGrabMode, CursorOptions},
};
use voxelith_core::{BlockId, HeldSlot, RayHit};
use voxelith_protocol::{
    Craft, FellingTime, HoldUse, Interact, InventoryRequest, LineRequest,
    MiningTarget, Pat, PlaceBlock, PlayerPose, Rise, SetDown, WorkStopped,
};

use crate::{
    ClientInventory, ClientSet, ClientState,
    animals::Arms,
    chunks::TerrainQuery,
    fishing::OwnLine,
    hud::Notice,
    input::{Action, Input},
    player::Motion,
    prospecting::Prospecting,
    session::SessionResources,
    sleep::Bed,
    smithing::Hammering,
    ui::OpenScreen,
    view::Perspective,
};
use actions::Whiff;
pub(crate) use actions::{HandActions, Swing};
use blanks::{Stroke, Strokes};
pub(crate) use held_use::{ActiveUse, UseProgress};
pub(crate) use mining::Cracks;
use mining::MiningProgress;
use placing::Sowing;
use stab::Fight;
pub(crate) use targeting::Aim;
use targeting::{Outline, Targeting};

pub(crate) struct InteractionPlugin;

/// What the pointer aims at, mines and uses, for the hands, the HUD and predictions.
pub(crate) struct InteractionState;

impl Plugin for InteractionState {
    /// A new world must never inherit a target, and a client without a pointer has none.
    fn build(&self, app: &mut App) {
        app.session_resource::<Aim>()
            .session_resource::<MiningProgress>()
            .session_resource::<UseProgress>()
            .add_message::<Whiff>();
    }
}

impl Plugin for InteractionPlugin {
    /// Resolve the eye ray after hotbar and off-hand input so clicks use the updated hands.
    fn build(&self, app: &mut App) {
        // Motion is sampled before Update. Predict placement before refreshing the HUD.
        // Run even when death gates the input set so active holds send their stops.
        let interact = Pointer::interact
            .run_if(not(crate::Paused::is_paused))
            .after(ClientSet::Input)
            .before(ClientSet::Present);
        // The frame of a block often lies in one plane with the walls beside it.
        let config = GizmoConfig {
            depth_bias: -0.002,
            ..default()
        };
        app.insert_gizmo_config(DefaultGizmoConfigGroup, config)
            .add_systems(OnEnter(ClientState::Playing), Cracks::spawn)
            // Gameplay input is gated on pause, so release both channels at the transition.
            .add_systems(
                OnEnter(crate::MenuScreen::Pause),
                Pointer::cancel.run_if(in_state(ClientState::Playing)),
            )
            .add_systems(OnEnter(crate::MenuScreen::Handbook), Pointer::cancel)
            .add_systems(OnEnter(crate::MenuScreen::Map), Pointer::cancel)
            .add_systems(
                Update,
                (
                    interact.run_if(in_state(ClientState::Playing)),
                    (Cracks::show, UseProgress::show)
                        .in_set(ClientSet::Present),
                ),
            )
            // A failed session no longer has gameplay systems to release the cursor.
            .add_systems(OnExit(ClientState::Playing), Pointer::release);
    }
}

/// Turn pointer input into predictions and requests to the server.
#[derive(SystemParam)]
struct Interaction<'w, 's> {
    target: Targeting<'w, 's>,
    // Resolve the held stack after keyboard input and owner corrections.
    player: ResMut<'w, ClientInventory>,
    progress: ResMut<'w, MiningProgress>,
    time: Res<'w, Time>,
    local: Res<'w, crate::vitals::LocalVitals>,
    pressed: Pressed<'w, 's>,
    requests: Requests<'w>,
    fight: Fight<'w, 's>,
    bed: Res<'w, Bed>,
    arms: Res<'w, Arms>,
    /// The line in the water, which the next click pulls in.
    line: Res<'w, OwnLine>,
    notice: ResMut<'w, Notice>,
    hammering: ResMut<'w, Hammering>,
    prospecting: ResMut<'w, Prospecting>,
}

/// What the buttons that stay down have begun, each until its button comes up.
#[derive(SystemParam)]
struct Pressed<'w, 's> {
    // Food holds are independent of the mining target and can start on a miss.
    active: ActiveUse<'w>,
    stops: MessageReader<'w, 's, WorkStopped>,
    /// Counts the holds, whose last one is the only that a stop can mean.
    number: Local<'s, u32>,
    /// How long a whole tree takes, once the server has recognized one.
    fellings: MessageReader<'w, 's, FellingTime>,
    /// The animal that a hand works on.
    animal: Local<'s, Option<Entity>>,
    /// Where the player stood when the last hold began.
    place: Local<'s, Option<DVec3>>,
    sowing: Local<'s, Option<Sowing>>,
    strokes: Local<'s, Strokes>,
}

/// Everything that a click can ask for.
#[derive(SystemParam)]
struct Requests<'w> {
    edits: MessageWriter<'w, PlaceBlock>,
    interactions: MessageWriter<'w, Interact>,
    inventory: MessageWriter<'w, InventoryRequest>,
    // Starts and cancellations must share the same ordered channel.
    targets: MessageWriter<'w, MiningTarget>,
    crafts: MessageWriter<'w, Craft>,
    rises: MessageWriter<'w, Rise>,
    set_downs: MessageWriter<'w, SetDown>,
    pats: MessageWriter<'w, Pat>,
    lines: MessageWriter<'w, LineRequest>,
    /// These two stay on the client.
    screens: MessageWriter<'w, OpenScreen>,
    whiffs: MessageWriter<'w, Whiff>,
}

/// The primary window owns capture and consumes the initial click.
#[derive(SystemParam)]
pub(crate) struct Pointer<'w, 's> {
    window: Single<'w, 's, (&'static Window, &'static mut CursorOptions)>,
    buttons: Res<'w, ButtonInput<MouseButton>>,
    // Only a click that grabs the pointer consumes input across frames.
    grabbing: Local<'s, bool>,
}

impl Pointer<'_, '_> {
    /// Find the block under the crosshair, whether or not anything can be done to it.
    pub(crate) fn aimed(
        motion: &Motion,
        terrain: &TerrainQuery<'_>,
    ) -> Option<BlockId> {
        let look = motion.pose.look();
        let boxes = |pos, out: &mut _| terrain.selection_boxes(pos, out);
        let hit = Self::target(&motion.pose, look, boxes)?;
        terrain.target(hit.pos)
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
        let buttons = [MouseButton::Left, MouseButton::Right];
        // Escape is routed by the menu before gameplay systems run.
        if !self.window.0.focused {
            self.set_capture(false);
        } else if self.window.1.grab_mode == CursorGrabMode::Locked {
            if *self.grabbing && !self.buttons.any_pressed(buttons) {
                *self.grabbing = false;
            }
            return !*self.grabbing;
        } else if self.buttons.any_just_pressed(buttons) {
            self.set_capture(true);
            // A short tap can already be released on the capture frame.
            *self.grabbing = self.buttons.any_pressed(buttons);
        }
        false
    }

    /// End active holds even when a remote server ignores pause requests.
    fn cancel(
        mut mining: ResMut<'_, MiningProgress>,
        mut active: ActiveUse<'_>,
        mut targets: MessageWriter<'_, MiningTarget>,
    ) {
        if mining.previous.is_some() {
            *mining = default();
            targets.write(MiningTarget::from(None));
        }
        // Pause uses the same cancellation path as replacing a held item.
        active.stop(HoldUse::Cancel);
    }

    /// Cast in world space and cancel the previous attempt even on a complete miss.
    fn interact(
        mut pointer: Pointer<'_, '_>,
        motion: Res<'_, Motion>,
        terrain: TerrainQuery<'_>,
        mut outline: Outline<'_, '_>,
        mut interaction: Interaction<'_, '_>,
        (screen, input, view): (
            Res<'_, crate::InventoryScreen>,
            Res<'_, Input>,
            Res<'_, Perspective>,
        ),
    ) {
        // Only overlays release capture. A front view still needs mouse look, but must
        // stop both channels before drawing a selection or accepting a new press.
        // The key that closed a container still belongs to it for this frame.
        let blocked = *screen != crate::InventoryScreen::Closed
            || interaction.local.dead().is_some();
        let captured = !blocked && pointer.captured();
        let front = *view == Perspective::Front;
        let pose = &motion.pose;
        if captured
            && !front
            && [Action::Use, Action::UseItem]
                .into_iter()
                .any(|action| input.just_pressed(action))
        {
            interaction.let_go(pose);
        }
        if blocked || front || interaction.is_occupied() {
            interaction.rest(&terrain);
            return;
        }
        // Non-solid stones and sticks can be mined through their visible boxes.
        let hit = Self::target(pose, pose.look(), |pos, out| {
            terrain.selection_boxes(pos, out)
        });
        match interaction.target.animal(hit, pose, &terrain) {
            Some(animal) => {
                interaction.target.aim.set_if_neq(animal);
            },
            None => interaction.target.update(hit, &terrain),
        }
        if captured && input.just_pressed(Action::SwitchMode) {
            interaction.switch_mode();
        }
        let sight = pose.ray(pose.look());
        let stroke = interaction
            .aimed_stroke(&sight)
            .or_else(|| interaction.aimed_blow(&sight, pose));
        if let Some(hit) = hit {
            let reach = stroke.map(|stroke| stroke.bounds);
            interaction.progress.bounds = outline.draw(hit, reach, &terrain);
            outline.gap(&interaction.target.aim);
        }
        interaction.follow_use(&input, captured, hit, pose, &terrain);
        let down = |key| captured && input.key_down(key);
        interaction.sweep(down, pose, &terrain);
        if captured
            && input.just_pressed(Action::PlaceBasket)
            && !matches!(*interaction.target.aim, Aim::Animal { .. })
            && let Some(hit) = hit
        {
            interaction.place(hit, HeldSlot::Basket, pose, &terrain);
        }
        let attack = Attack {
            struck: captured && input.just_pressed(Action::Attack),
            held: captured && input.pressed(Action::Attack),
        };
        interaction.attack(attack, stroke, hit, pose, &terrain);
    }
}

/// The attack key in one frame. A tap can begin and end within it.
#[derive(Clone, Copy)]
struct Attack {
    struck: bool,
    held: bool,
}

impl Interaction<'_, '_> {
    /// Tell whether the hands are out of reach for everything: they do nothing in the dark,
    /// and neither do they around an animal.
    fn is_occupied(&self) -> bool {
        self.bed.lying || self.arms.0.is_some()
    }

    /// Get up from the bed or put the carried animal down, which another click asks for.
    fn let_go(&mut self, pose: &PlayerPose) {
        if self.bed.lying {
            self.requests.rises.write(Rise);
        } else if self.arms.0.is_some() {
            tracing::debug!("asking to set the animal down");
            let PlayerPose { yaw, pitch, .. } = *pose;
            self.requests.set_downs.write(SetDown { yaw, pitch });
        }
    }

    /// End everything that a button has begun, and aim at nothing.
    fn rest(&mut self, terrain: &TerrainQuery<'_>) {
        self.target.aim.set_if_neq(Aim::Other);
        self.hold(Some(HoldUse::Cancel));
        *self.pressed.sowing = None;
        self.mine(None, terrain);
    }

    /// Go on with a held use or end it, and turn a new press into a click.
    fn follow_use(
        &mut self,
        input: &Input,
        captured: bool,
        hit: Option<RayHit>,
        pose: &PlayerPose,
        terrain: &TerrainQuery<'_>,
    ) {
        // A second binding cannot interrupt a bite or inherit it on release.
        let owner = self.pressed.active.progress.press();
        let owner = owner.map(|press| press.key);
        let released = owner.is_some_and(|key| {
            !input.key_down(key) || input.just_released(key)
        });
        let still = self.keeps_still(pose, terrain);
        // Keys that another window has taken away shoot nothing.
        self.hold(if captured && still && !input.lost_keys() {
            released.then_some(HoldUse::Release)
        } else {
            Some(HoldUse::Cancel)
        });
        if captured
            && self.pressed.active.progress.press().is_none()
            && let Some((action, key)) = [Action::Use, Action::UseItem]
                .into_iter()
                .find_map(|action| {
                    input.just_pressed_key(action).map(|key| (action, key))
                })
            && owner.is_none_or(|original| key == original)
        {
            let held = input.key_down(key).then_some(key);
            self.right_click(hit, pose, terrain, action, held);
        }
    }

    /// Spend the attack key on a blank, hot metal, a fight or the aimed block, or on thin air.
    fn attack(
        &mut self,
        Attack { struck, held }: Attack,
        stroke: Option<Stroke>,
        hit: Option<RayHit>,
        pose: &PlayerPose,
        terrain: &TerrainQuery<'_>,
    ) {
        let working = self.craft(stroke, struck || held, struck);
        let fighting =
            !working && held && self.stab(pose, hit.is_some(), terrain);
        let target = hit
            .filter(|_| held && !working && !fighting)
            .filter(|hit| terrain.bounds.border.contains_block(hit.pos))
            .map(|hit| hit.pos);
        if struck && !working && !fighting && target.is_none() {
            self.requests.whiffs.write(Whiff);
        }
        self.mine(target, terrain);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ClientContent, blanks::LiveBlank, tests::Harness};
    use bevy::math::DVec3;
    use std::sync::Arc;
    use voxelith_core::{
        BlockId, BlockPos, FireState, HeldSlot::Hotbar, Inventory, ItemId,
        ItemStack, PitTop, Rack, UseAction,
    };
    use voxelith_protocol::{BlankChanged, FirePit, TerrainEvent};

    impl crate::tests::Harness {
        /// Stream adjacent targets and independently replicate each rack state.
        pub(super) fn click_scene() -> Self {
            use voxelith_core::{CellState, ChunkPos, LocalIndex};
            let mut session = Self::bundled(None);
            let chunk = ChunkPos(IVec3::ZERO);
            session.block(chunk, BlockId::AIR);
            let world = session.0.world_mut();
            let content = &world.resource::<ClientContent>().0;
            let row = [
                "berry-bush-blueberry-ripe",
                "fire-pit",
                "fire-pit-lit",
                "fire-pit",
                "fire-pit",
                "fire-pit",
                "granite",
                "chest",
                // The second blank has lost a voxel.
                "stone-blank",
                "stone-blank",
                // The second lump has a dab of clay on it.
                "clay-lump",
                "clay-lump",
                // The first raw pot has nothing below it. The second lies in a pit.
                "flowerpot-raw",
                "granite",
                "flowerpot-raw",
                "granite",
                "kiln-grass",
                "kiln-sticks",
                "kiln-logs",
                "kiln-lit",
                "kiln-logs",
                // The second pot has a flower.
                "flowerpot",
                "flowerpot",
                "door-east",
                "hay-bed-head",
                // Something grows on the second soil.
                "soil-medium",
                "soil-medium",
                "sign",
                "quern",
            ];
            let pit = [(3, 5), (4, 4), (4, 6)].map(|(y, z)| (17, y, z));
            let row = (3..).zip(row).map(|(x, code)| ((x, 4, 5), code));
            let pit = pit.map(|cell| (cell, "granite"));
            let id = |code| content.blocks.id(&format!("base:{code}")).unwrap();
            let changes = row
                .chain(pit)
                .chain([((29, 5, 5), "strawberry-cutting")])
                .map(|((x, y, z), code)| {
                    let inner = if code.starts_with("kiln-") {
                        Some("flowerpot-raw")
                    } else {
                        (x == 25).then_some("flower-poppy")
                    };
                    let cell = CellState {
                        block: id(code),
                        inner: inner.map(id),
                    };
                    (LocalIndex::new(x, y, z), cell)
                })
                .collect();
            let raw = content.items.id("base:bolete").unwrap();
            let cooked = content.items.id("base:roasted-bolete").unwrap();
            let racks = [
                (4, 120, None),
                (5, 720, ItemStack::fresh(raw, 3, content)),
                (6, 0, None),
                (7, 60, ItemStack::fresh(raw, 4, content)),
                (8, 60, ItemStack::fresh(cooked, 1, content)),
                // Both kilns have burned for a while.
                (21, 312, None),
                (22, 312, None),
            ];
            let blanks = [
                (12, LiveBlank::axe(content, true)),
                (14, LiveBlank::pot(content, 0, &[(7, 7)])),
            ];
            world.write_message(TerrainEvent::Batch(
                voxelith_protocol::BlockBatch { chunk, changes },
            ));
            for (x, live) in blanks {
                world.write_message(TerrainEvent::Blank(BlankChanged {
                    pos: BlockPos(IVec3::new(x, 4, 5)),
                    blank: live.progress.unwrap(),
                }));
            }
            for (x, fuel_minutes, stack) in racks {
                world.spawn(
                    FirePit::builder()
                        .pos(BlockPos(IVec3::new(x, 4, 5)))
                        .fuel_minutes(fuel_minutes)
                        .top(stack.map(|stack| {
                            PitTop::Rack(Rack {
                                stack,
                                cooked_hours: 0.15,
                            })
                        }))
                        .build(),
                );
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

    /// What the clicks of one gesture on a field have asked the server for.
    #[derive(Debug, PartialEq)]
    pub(super) enum FieldEffect {
        Use(IVec3),
        /// The same by the other hand.
        Other(IVec3),
        Put(IVec3),
        /// A line goes out, or comes back.
        Line(LineRequest),
    }

    impl Harness {
        pub(super) const FIELD: IVec3 = IVec3::new(4, 4, 5);

        /// Lay out farmland in a row, some of it with crops, and a pond at the end.
        pub(super) fn field_scene(item: &str) -> Self {
            use voxelith_core::{CellState, ChunkPos, LocalIndex};
            use voxelith_protocol::{BlockBatch, TerrainEvent};
            let mut session = Self::bundled(None);
            let chunk = ChunkPos(IVec3::ZERO);
            session.block(chunk, BlockId::AIR);
            Self::capture(&mut session.0);
            let world = session.0.world_mut();
            let content = &world.resource::<ClientContent>().0;
            let id = |code| content.blocks.id(&format!("base:{code}")).unwrap();
            let changes = [
                ((4, 4, 5), "farmland-low"),
                ((5, 4, 5), "farmland-low"),
                ((6, 4, 5), "farmland-low"),
                ((6, 5, 5), "crop-carrot-3"),
                ((7, 4, 5), "farmland-low"),
                ((7, 5, 5), "crop-carrot-6"),
                ((8, 4, 5), "granite"),
                ((8, 5, 5), "wild-carrot"),
                ((9, 4, 5), "granite"),
                ((9, 5, 5), "wild-carrot-young"),
                ((10, 3, 5), "granite"),
                ((10, 4, 5), "water-fresh"),
                ((11, 4, 5), "farmland-low"),
                ((12, 3, 5), "granite"),
                ((12, 4, 5), "water-salt"),
                ((13, 4, 5), "farmland-low"),
                ((13, 5, 5), "crop-dead"),
            ];
            let changes = changes.map(|((x, y, z), code)| {
                (LocalIndex::new(x, y, z), CellState::from(id(code)))
            });
            let changes = changes.to_vec();
            let item = content.items.id(&format!("base:{item}")).unwrap();
            // A pot does not stack.
            let count = content.items.def(item).unwrap().max_stack.min(8);
            let stack = ItemStack::fresh(item, count, content);
            world.resource_mut::<ClientInventory>().inventory.hotbar[0] = stack;
            let batch = BlockBatch { chunk, changes };
            world.write_message(TerrainEvent::Batch(batch));
            session.0.update();
            session
                .0
                .init_resource::<Aim>()
                .init_resource::<MiningProgress>()
                .init_resource::<UseProgress>();
            session
        }

        /// Do the same as [`Self::frame_above`] close over the cell.
        pub(super) fn field_frame(
            &mut self,
            button: Option<bool>,
            target: IVec3,
        ) -> Vec<FieldEffect> {
            // Straight above the middle of the cell.
            let eye = target.as_dvec3() + DVec3::new(0.5, 1.5, 0.5);
            self.frame_above(button, eye)
        }

        /// Look straight down from some place, see [`Self::field_look`].
        pub(super) fn frame_above(
            &mut self,
            button: Option<bool>,
            place: DVec3,
        ) -> Vec<FieldEffect> {
            let down = -std::f32::consts::FRAC_PI_2;
            let pose = PlayerPose::builder().position(place);
            self.field_look(button, pose.yaw(0.).pitch(down).build())
        }

        /// Change the right button, look along this pose, and collect the requests.
        pub(super) fn field_look(
            &mut self,
            button: Option<bool>,
            pose: PlayerPose,
        ) -> Vec<FieldEffect> {
            use crate::player::Motion;
            use bevy::{
                input::{ButtonState, mouse::MouseButtonInput},
                window::WindowEvent,
            };
            let world = self.0.world_mut();
            if let Some(down) = button {
                world.write_message(WindowEvent::from(MouseButtonInput {
                    button: MouseButton::Right,
                    state: if down {
                        ButtonState::Pressed
                    } else {
                        ButtonState::Released
                    },
                    window: Entity::PLACEHOLDER,
                }));
            }
            self.0.update();
            let world = self.0.world_mut();
            world.resource_mut::<Motion>().pose = pose;
            world.run_system_cached(Pointer::interact).unwrap();
            let mut effects = Vec::new();
            for request in world.resource_mut::<Messages<Interact>>().drain() {
                effects.push(if request.slot == HeldSlot::Offhand {
                    FieldEffect::Other(request.pos.0)
                } else {
                    assert_eq!(request.slot, Hotbar(0));
                    FieldEffect::Use(request.pos.0)
                });
            }
            for request in world.resource_mut::<Messages<PlaceBlock>>().drain()
            {
                assert_eq!(request.slot, Hotbar(0));
                effects.push(FieldEffect::Put(request.pos.0));
            }
            for request in world.resource_mut::<Messages<LineRequest>>().drain()
            {
                effects.push(FieldEffect::Line(request));
            }
            effects
        }
    }

    impl crate::tests::Harness {
        /// Give headless pointer tests a focused window and CPU-only selection gizmos.
        pub(crate) fn capture(app: &mut App) {
            use bevy::gizmos::gizmos::GizmoStorage;
            let world = app.world_mut();
            // Supply the selection gizmo's CPU storage without starting a renderer.
            world.init_resource::<GizmoStorage<DefaultGizmoConfigGroup, ()>>();
            world
                .get_resource_or_init::<GizmoConfigStore>()
                .insert(GizmoConfig::default(), DefaultGizmoConfigGroup);
            let (mut window, mut cursor) = world
                .query::<(&mut Window, &mut CursorOptions)>()
                .single_mut(world)
                .unwrap();
            window.focused = true;
            cursor.grab_mode = CursorGrabMode::Locked;
        }

        /// Aim both real mouse buttons at granite six blocks from the eye, ten from the back view.
        pub(super) fn aiming_with(item: &str) -> Self {
            use bevy::{
                input::{ButtonState, mouse::MouseButtonInput},
                window::WindowEvent,
            };
            let mut session = Self::click_scene();
            Self::capture(&mut session.0);
            let world = session.0.world_mut();
            world.resource_mut::<Motion>().pose = PlayerPose::builder()
                .position(DVec3::new(9.5, 3., 11.5))
                .yaw(0.)
                .pitch(0.)
                .build();
            let content = &world.resource::<ClientContent>().0;
            let stack =
                ItemStack::fresh(content.items.id(item).unwrap(), 4, content);
            world.resource_mut::<ClientInventory>().inventory.hotbar[0] = stack;
            for button in [MouseButton::Left, MouseButton::Right] {
                world.write_message(WindowEvent::from(MouseButtonInput {
                    button,
                    state: ButtonState::Pressed,
                    window: Entity::PLACEHOLDER,
                }));
            }
            session
        }
    }

    /// A capture press cannot edit blocks until both buttons have been released.
    #[test]
    fn capturing_click_stays_inert_until_release() {
        use crate::tests::Harness;
        use MouseButton::{Left, Right};
        use bevy::{
            input::{
                ButtonState::{self, Pressed, Released},
                mouse::MouseButtonInput,
            },
            window::WindowEvent,
        };
        let Harness(mut app, _peer) = Harness::aiming_with("base:planks");
        let world = app.world_mut();
        let mut cursor = world.query::<&mut CursorOptions>();
        cursor.single_mut(world).unwrap().grab_mode = CursorGrabMode::None;
        // The headless harness queues both presses without Bevy's input plugin.
        let mut buttons = world.resource_mut::<ButtonInput<MouseButton>>();
        buttons.press(Left);
        buttons.press(Right);
        let mut frame = |changes: &[(MouseButton, ButtonState)]| {
            for &(button, state) in changes {
                let world = app.world_mut();
                let mut buttons =
                    world.resource_mut::<ButtonInput<MouseButton>>();
                if state.is_pressed() {
                    buttons.press(button);
                } else {
                    buttons.release(button);
                }
                world.write_message(WindowEvent::from(MouseButtonInput {
                    button,
                    state,
                    window: Entity::PLACEHOLDER,
                }));
            }
            app.update();
            let world = app.world_mut();
            // Keep the same interaction system across the entire gesture.
            world.run_system_cached(Pointer::interact).unwrap();
            world.resource_mut::<ButtonInput<MouseButton>>().clear();
            assert_eq!(
                cursor.single(world).unwrap().grab_mode,
                CursorGrabMode::Locked
            );
            assert!(world.resource::<Messages<PlaceBlock>>().is_empty());
            world
                .resource_mut::<Messages<MiningTarget>>()
                .drain()
                .collect::<Vec<_>>()
        };
        assert!(frame(&[]).is_empty(), "capture");
        assert!(frame(&[]).is_empty(), "held capture");
        // Re-pressing either button while the other stays down cannot start an edit.
        assert!(frame(&[(Left, Released)]).is_empty());
        assert!(frame(&[(Left, Pressed)]).is_empty());
        assert!(frame(&[(Right, Released)]).is_empty());
        assert!(frame(&[(Right, Pressed)]).is_empty());
        assert!(frame(&[(Left, Released), (Right, Released)]).is_empty());
        assert_eq!(
            frame(&[(Left, Pressed)]),
            [MiningTarget::from(Some(BlockPos(IVec3::new(9, 4, 5))))]
        );
    }

    /// Whoever lies in bed can only get up: a click neither builds nor mines.
    #[test]
    fn a_click_in_bed_gets_up() {
        use crate::tests::Harness;
        use bevy::ecs::system::RunSystemOnce;
        use voxelith_protocol::BedNotice;
        for lying in [true, false] {
            let Harness(mut app, _peer) = Harness::aiming_with("base:planks");
            if lying {
                app.world_mut().write_message(BedNotice::Lying);
            }
            app.update();
            let world = app.world_mut();
            world.run_system_once(Pointer::interact).unwrap();
            assert_eq!(
                [
                    world.resource::<Messages<Rise>>().len(),
                    world.resource::<Messages<PlaceBlock>>().len(),
                    world.resource::<Messages<MiningTarget>>().len(),
                ],
                if lying { [1, 0, 0] } else { [0, 1, 1] }
            );
        }
    }

    /// Front view blocks both new clicks and sends exactly one stop per active channel.
    #[test]
    fn front_view_sends_no_actions() {
        use crate::{tests::Harness, view::Perspective};
        use bevy::ecs::system::RunSystemOnce;
        let Harness(mut app, _peer) = Harness::aiming_with("base:blueberry");
        app.insert_resource(Perspective::Back);
        app.update();
        let world = app.world_mut();
        world.run_system_once(Pointer::interact).unwrap();
        assert!(world.resource::<UseProgress>().press().is_some());
        assert!(world.resource::<MiningProgress>().previous.is_some());
        world.resource_mut::<Messages<MiningTarget>>().clear();
        world.resource_mut::<Messages<HoldUse>>().clear();
        Harness::press_key(&mut app, KeyCode::F5);
        app.update();
        let world = app.world_mut();
        for _ in 0..2 {
            world.run_system_once(Pointer::interact).unwrap();
        }
        assert_eq!(
            world
                .resource_mut::<Messages<MiningTarget>>()
                .drain()
                .collect::<Vec<_>>(),
            [MiningTarget::from(None)]
        );
        assert_eq!(
            world
                .resource_mut::<Messages<HoldUse>>()
                .drain()
                .collect::<Vec<_>>(),
            [HoldUse::Cancel]
        );
        assert_eq!(*world.resource::<UseProgress>(), UseProgress::Idle);
        assert!(world.resource::<MiningProgress>().previous.is_none());

        let Harness(mut app, _peer) = Harness::aiming_with("base:planks");
        app.insert_resource(Perspective::Front);
        app.update();
        let world = app.world_mut();
        world.run_system_once(Pointer::interact).unwrap();
        assert!(world.resource::<Messages<MiningTarget>>().is_empty());
        assert!(world.resource::<Messages<PlaceBlock>>().is_empty());
        assert!(world.resource::<Messages<HoldUse>>().is_empty());
        assert!(world.resource::<Messages<Interact>>().is_empty());
        assert_eq!(
            world.resource::<ClientInventory>().inventory.hotbar[0]
                .unwrap()
                .count,
            4
        );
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
        world.resource_mut::<MiningProgress>().previous = Some(
            mining::MiningInput::builder()
                .pos(BlockPos(IVec3::ZERO))
                .block(BlockId(1))
                .tool(Inventory::default().mining_tool())
                .build(),
        );
        *world.resource_mut::<UseProgress>() = UseProgress::Running(
            held_use::UsePress {
                slot: Hotbar(0),
                action: UseAction::Eat(ItemId(1)),
                // Pause must release a remapped keyboard binding too.
                key: KeyCode::KeyG.into(),
            },
            0.,
        );
        // Returning from settings crosses the same boundary without starting new holds.
        for _ in 0..2 {
            world.run_schedule(OnEnter(crate::MenuScreen::Pause));
        }
        assert!(world.resource::<MiningProgress>().previous.is_none());
        assert_eq!(*world.resource::<UseProgress>(), UseProgress::Idle);
        assert_eq!(
            world
                .resource_mut::<Messages<MiningTarget>>()
                .drain()
                .collect::<Vec<_>>(),
            [MiningTarget::from(None)]
        );
        assert_eq!(
            world
                .resource_mut::<Messages<HoldUse>>()
                .drain()
                .collect::<Vec<_>>(),
            [HoldUse::Cancel]
        );
    }

    impl crate::tests::Harness {
        /// Drive a real peer with a fixed clock until both sides have the placement target.
        pub(crate) fn placement_scene(
            dir: &std::path::Path,
        ) -> (App, App, BlockPos) {
            use crate::ClientChunks;
            use bevy::time::TimeUpdateStrategy;
            use std::{
                path::Path,
                time::{Duration, Instant},
            };
            use voxelith_core::BlockRegistry;
            use voxelith_server::{
                ServerConfig, ServerPlugin, WorldRules, WorldSave,
            };
            let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
            let content = Self::pack();
            let Self(mut app, peer) =
                Self::connect_in(Self::stores(), Arc::clone(&content));
            let mut server = ServerConfig::builder()
                .world_dir(dir.to_owned())
                .creation(Some(WorldRules::for_directory(dir, 0)))
                .content_root(root.to_owned())
                .content(content)
                .view_radius(1)
                .build()
                .build_app(peer.unwrap())
                .unwrap();
            server.insert_resource(TimeUpdateStrategy::ManualDuration(
                ServerPlugin::TICK,
            ));
            server.finish();
            server.cleanup();
            let position = server.world().resource::<WorldSave>().spawn();
            let pos =
                BlockPos(position.floor().as_ivec3() + IVec3::new(2, 2, 0));
            let support = BlockPos(pos.0 - IVec3::Y);
            let start = Instant::now();
            while !app.world().get_resource::<ClientChunks>().is_some_and(
                |chunks| {
                    chunks.snapshot(pos.chunk()).is_some()
                        && chunks.snapshot(support.chunk()).is_some()
                },
            ) {
                assert!(
                    start.elapsed() < Duration::from_secs(15),
                    "spawn terrain"
                );
                server.update();
                app.update();
            }
            app.init_resource::<Aim>()
                .init_resource::<MiningProgress>()
                .init_resource::<UseProgress>();
            (app, server, pos)
        }
    }

    impl crate::tests::Harness {
        /// Use the real pointer and transport while advancing the client and server separately.
        pub(super) fn action_scene(
            dir: &std::path::Path,
            fuel: Option<f32>,
        ) -> (App, App, BlockPos) {
            use voxelith_server::ChunkMap;
            let (mut app, mut server, pos) = Self::placement_scene(dir);
            let blocks = &app.world().resource::<ClientContent>().0.blocks;
            let support = BlockPos(pos.0 - IVec3::Y);
            assert!(ChunkMap::set_block(
                server.world_mut(),
                support,
                blocks.id("base:granite").unwrap()
            ));
            let target = if fuel.is_some() {
                blocks.id("base:fire-pit").unwrap()
            } else {
                BlockId::AIR
            };
            assert!(ChunkMap::set_block(server.world_mut(), pos, target));
            if let Some(fuel_hours) = fuel {
                server
                    .world_mut()
                    .resource_mut::<ChunkMap>()
                    .0
                    .get_mut(&pos.chunk())
                    .unwrap()
                    .fires
                    .insert(
                        pos.local(),
                        FireState::Pit(voxelith_core::Coals {
                            ash: 0.,
                            fuel_hours,
                            top: None,
                        }),
                    );
            }
            // Aim down through one of the pit's logs or at the same support with no pit.
            server.update();
            app.update();
            Self::capture(&mut app);
            app.world_mut().resource_mut::<Motion>().pose =
                PlayerPose::builder()
                    .position(pos.0.as_dvec3() + DVec3::new(0.25, 0.5, 0.25))
                    .yaw(0.)
                    .pitch(-std::f32::consts::FRAC_PI_2)
                    .build();
            app.add_systems(
                Update,
                Pointer::interact
                    .after(ClientSet::Input)
                    .before(ClientSet::Present),
            );
            (app, server, pos)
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
}
