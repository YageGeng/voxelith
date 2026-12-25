//! Offer the shapes that a blank on the ground can still take.
use bevy::prelude::*;
use voxelith_core::BlockPos;

use super::{InventoryScreen, InventoryView, Slot};
use crate::{ClientContent, Motion, blanks::Blanks, interaction::Pointer};

/// Ask for the shapes of a blank, which can still be on its way to the ground.
#[derive(Message, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ChooseShape(pub(crate) BlockPos);

/// The row that lists the shapes of the open blank.
#[derive(Component)]
pub(super) struct ShapeRow;

impl InventoryScreen {
    /// Seconds to wait for a new blank, longer than any answer of a playable server.
    const PATIENCE: f32 = 1.;

    /// Open the shapes of a blank on request, and close them once there is no choice left.
    pub(super) fn track_blank(
        mut view: InventoryView<'_, '_>,
        mut requests: MessageReader<'_, '_, ChooseShape>,
        (blanks, motion, time): (
            Res<'_, Blanks>,
            Res<'_, Motion>,
            Res<'_, Time>,
        ),
        mut pointer: Pointer<'_, '_>,
        mut wanted: Local<'_, Option<(BlockPos, f32)>>,
    ) {
        if let Some(&ChooseShape(pos)) = requests.read().last() {
            *wanted = Some((pos, Self::PATIENCE));
        }
        // Somebody may have struck, mined or finished it, and the player may have been moved.
        let has_choice = |pos| {
            motion.pose.can_reach(pos)
                && blanks.get(pos).is_some_and(|blank| blank.is_whole())
        };
        let next = match (*view.screen, wanted.take()) {
            (Self::Shapes(pos), _) if !has_choice(pos) => Self::JustClosed,
            (Self::Closed, Some((pos, _))) if has_choice(pos) => {
                Self::Shapes(pos)
            },
            // It has not arrived yet, or the server refused it.
            (Self::Closed, Some((pos, patience)))
                if patience > 0. && blanks.get(pos).is_none() =>
            {
                *wanted = Some((pos, patience - time.delta_secs()));
                return;
            },
            _ => return,
        };
        view.show(next, &mut pointer);
    }

    /// List the shapes of the open blank, which depend on its kind.
    pub(super) fn show_shapes(
        mut commands: Commands<'_, '_>,
        screen: Res<'_, Self>,
        (blanks, content): (Res<'_, Blanks>, Res<'_, ClientContent>),
        row: Single<'_, '_, (Entity, Has<Children>), With<ShapeRow>>,
    ) {
        let (row, filled) = *row;
        let blank = match *screen {
            Self::Shapes(pos) => blanks.get(pos),
            _ => None,
        };
        let slots = blank.map(|blank| {
            let patterns = content.0.patterns.of(blank.block);
            patterns.map(|pattern| Slot::Shape(pattern.output))
        });
        Slot::fill(commands.entity(row), filled, slots);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        super::{Section, Tooltip},
        *,
    };
    use crate::{blanks::LiveBlank, tests::Harness, ui::Displayed};
    use bevy::{
        input::ButtonState,
        time::TimeUpdateStrategy,
        ui::RelativeCursorPosition,
        window::{CursorGrabMode, CursorOptions},
    };
    use std::time::Duration;
    use voxelith_core::{BlockId, ChunkStorage, GameMode, ItemId};
    use voxelith_protocol::{
        BlankChanged, BlockChanged, Knap, KnapAction, TerrainEvent,
    };

    impl Harness {
        const BLANK: BlockPos = BlockPos(IVec3::new(-2, 169, 33));

        /// Stream a whole blank within reach of a focused player who has seen no screen yet.
        fn beside_a_blank() -> Self {
            let mut session = Self::bundled(None);
            session
                .0
                .world_mut()
                .insert_resource(crate::i18n::Lang::bundled());
            session.focus();
            let chunk = Self::BLANK.chunk();
            session.send_layer(chunk, ChunkStorage::Uniform(BlockId::AIR));
            session.put(Self::BLANK, "base:stone-blank");
            assert_eq!(session.screen(), InventoryScreen::Closed);
            session
        }

        /// Change one block of the streamed layer.
        fn put(&mut self, pos: BlockPos, code: &str) {
            let world = self.0.world_mut();
            let content = &world.resource::<ClientContent>().0;
            let cell = content.blocks.id(code).unwrap().into();
            let change = BlockChanged { pos, cell };
            world.write_message(TerrainEvent::Edit(change));
            self.0.update();
        }

        /// Report the progress on the blank, which starts with a chosen shape.
        fn work(&mut self, struck: bool) {
            let world = self.0.world_mut();
            let content = &world.resource::<ClientContent>().0;
            let blank = LiveBlank::axe(content, struck).work.unwrap();
            world.write_message(TerrainEvent::Blank(BlankChanged {
                pos: Self::BLANK,
                blank,
            }));
            self.0.update();
        }

        /// Ask for the shapes of a blank, as either mouse button does.
        fn ask(&mut self, pos: BlockPos) {
            self.0.world_mut().write_message(ChooseShape(pos));
            self.0.update();
        }

        /// Read the current screen.
        fn screen(&self) -> InventoryScreen {
            *self.0.world().resource::<InventoryScreen>()
        }

        /// List the offered pieces in the order of the row, each with its icon.
        fn shapes(&mut self) -> Vec<ItemId> {
            let world = self.0.world_mut();
            let row = world
                .query_filtered::<Option<&Children>, With<ShapeRow>>()
                .single(world)
                .unwrap();
            let slots: Vec<_> = row.into_iter().flatten().copied().collect();
            slots
                .into_iter()
                .map(|slot| {
                    let Some(&Slot::Shape(item)) = world.get::<Slot>(slot)
                    else {
                        panic!("foreign slot between the shapes");
                    };
                    let shown = world.get::<Displayed>(slot).unwrap().0;
                    assert_eq!(shown.unwrap().item, item);
                    assert!(world.get::<Children>(slot).is_some());
                    item
                })
                .collect()
        }

        /// Drain the steps that this client asked for.
        fn steps(&mut self) -> Vec<Knap> {
            let world = self.0.world_mut();
            world.resource_mut::<Messages<Knap>>().drain().collect()
        }
    }

    /// The panel lists every shape of the blank and nothing of the player.
    #[test]
    fn shapes_take_over_the_panel() {
        let mut session = Harness::beside_a_blank();
        session.player().mode = GameMode::Creative;
        session.ask(Harness::BLANK);
        assert_eq!(session.screen(), InventoryScreen::Shapes(Harness::BLANK));
        let content = &session.0.world().resource::<ClientContent>().0;
        let expected = [
            "base:stone-axe-head",
            "base:stone-knife-blade",
            "base:stone-pickaxe-head",
            "base:stone-shovel-head",
        ]
        .map(|code| content.items.id(code).unwrap());
        assert_eq!(session.shapes(), expected);
        session.assert_catalog(false);
        let world = session.0.world_mut();
        for (section, node) in world.query::<(&Section, &Node)>().iter(world) {
            let shown = *section == Section::Shapes;
            assert_eq!(node.display == Display::Flex, shown);
        }
        let cursor = world.query::<&CursorOptions>().single(world).unwrap();
        assert!(cursor.visible);
        // Hovering a shape names it, like any other slot.
        let mut slots = world.query::<(&Slot, &mut RelativeCursorPosition)>();
        for (slot, mut position) in slots.iter_mut(world) {
            position.cursor_over = *slot == Slot::Shape(expected[1]);
        }
        let mut window = world.query::<&mut Window>().single_mut(world);
        window
            .as_mut()
            .unwrap()
            .set_cursor_position(Some(Vec2::splat(50.)));
        session.0.update();
        let world = session.0.world_mut();
        let mut tooltip = world.query_filtered::<&Text, With<Tooltip>>();
        assert_eq!(tooltip.single(world).unwrap().0, "石刀片");
        // The ordinary inventory is complete again afterwards.
        session.tap(KeyCode::KeyE);
        assert!(session.shapes().is_empty());
        session.0.update();
        session.tap(KeyCode::KeyE);
        assert_eq!(session.screen(), InventoryScreen::Backpack);
        session.assert_catalog(true);
        let world = session.0.world_mut();
        for (section, node) in world.query::<(&Section, &Node)>().iter(world) {
            let shown = matches!(section, Section::Craft | Section::Storage);
            assert_eq!(node.display == Display::Flex, shown);
        }
    }

    /// Only a whole blank within reach offers a choice, and only from the world.
    #[test]
    fn shapes_open_for_a_whole_blank_only() {
        let mut session = Harness::beside_a_blank();
        let air = BlockPos(Harness::BLANK.0 + IVec3::X);
        session.ask(air);
        assert_eq!(session.screen(), InventoryScreen::Closed);
        let far = BlockPos(Harness::BLANK.0 - IVec3::X * 12);
        session.put(far, "base:stone-blank");
        session.ask(far);
        assert_eq!(session.screen(), InventoryScreen::Closed);
        // A shape alone still leaves the choice, the first strike does not.
        session.work(false);
        session.ask(Harness::BLANK);
        assert_eq!(session.screen(), InventoryScreen::Shapes(Harness::BLANK));
        session.tap(KeyCode::Escape);
        session.0.update();
        session.work(true);
        session.ask(Harness::BLANK);
        assert_eq!(session.screen(), InventoryScreen::Closed);
        // A blank that arrives late must not push another screen away.
        session.put(Harness::BLANK, "core:air");
        session.put(Harness::BLANK, "base:stone-blank");
        session.tap(KeyCode::KeyE);
        session.ask(Harness::BLANK);
        assert_eq!(session.screen(), InventoryScreen::Backpack);
        session.tap(KeyCode::KeyE);
        session.0.update();
        session.0.update();
        assert_eq!(session.screen(), InventoryScreen::Closed);
    }

    /// A request can run ahead of its blank, but not of one that the server refused.
    #[test]
    fn a_request_waits_for_its_blank() {
        let mut session = Harness::beside_a_blank();
        let frame = Duration::from_millis(90);
        session
            .0
            .insert_resource(TimeUpdateStrategy::ManualDuration(frame));
        for (frames, expected) in [
            (3, InventoryScreen::Shapes(Harness::BLANK)),
            (12, InventoryScreen::Closed),
        ] {
            session.put(Harness::BLANK, "core:air");
            session.ask(Harness::BLANK);
            for _ in 0..frames {
                session.0.update();
                assert_eq!(session.screen(), InventoryScreen::Closed);
            }
            session.put(Harness::BLANK, "base:stone-blank");
            session.0.update();
            assert_eq!(session.screen(), expected, "{frames}");
            if expected != InventoryScreen::Closed {
                // One request opens the panel once.
                session.tap(KeyCode::Escape);
                session.0.update();
                session.0.update();
                assert_eq!(session.screen(), InventoryScreen::Closed);
            }
        }
    }

    /// A complete click on one shape is the only way to choose, and it ends the screen.
    #[test]
    fn a_click_chooses_a_shape() {
        use MouseButton::{Left, Right};
        let mut session = Harness::beside_a_blank();
        // The button that opens the panel is still down when the shapes appear.
        session.button(Left, ButtonState::Pressed);
        session.ask(Harness::BLANK);
        session.0.update();
        let shapes = session.shapes();
        let [first, second] =
            [shapes[0], shapes[1]].map(|item| Harness::at(Slot::Shape(item)));
        session.layout_inventory();
        session.drag(first);
        session.release(Left);
        let open = InventoryScreen::Shapes(Harness::BLANK);
        assert_eq!(session.screen(), open);
        for (button, down, up) in [
            (Right, first, first),
            (Left, first, second),
            (Left, first, Harness::FRAME),
            (Left, Harness::OUTSIDE, first),
            (Left, Harness::OUTSIDE, Harness::OUTSIDE),
        ] {
            session.press(button, down);
            session.drag(up);
            session.release(button);
            assert_eq!(session.screen(), open, "{button:?} {down} {up}");
        }
        assert!(session.steps().is_empty());
        session.press(Left, second);
        assert_eq!(session.screen(), open);
        assert!(session.steps().is_empty());
        session.release(Left);
        assert_eq!(session.screen(), InventoryScreen::JustClosed);
        assert_eq!(
            session.steps(),
            [Knap {
                pos: Harness::BLANK,
                action: KnapAction::Choose(shapes[1]),
            }]
        );
        session.0.update();
        assert_eq!(session.screen(), InventoryScreen::Closed);
        assert!(session.shapes().is_empty());
        let world = session.0.world_mut();
        let cursor = world.query::<&CursorOptions>().single(world).unwrap();
        assert_eq!(cursor.grab_mode, CursorGrabMode::Locked);
        // The inventory took no part in any of this.
        assert!(session.actions().is_empty());
        for key in [KeyCode::KeyE, KeyCode::Escape] {
            session.ask(Harness::BLANK);
            session.0.update();
            session.tap(key);
            assert_eq!(session.screen(), InventoryScreen::JustClosed);
            session.0.update();
        }
        assert!(session.steps().is_empty() && session.actions().is_empty());
    }

    /// A notch is a whole click, so players without a left button can choose too.
    #[test]
    fn a_bound_wheel_chooses_a_shape() {
        let mut session = Harness::beside_a_blank();
        crate::input::Input::bind(
            &mut session.0,
            r#"[{"context": "inventory", "bindings": {"wheel_up": "slot_primary"}}]"#,
        );
        session.ask(Harness::BLANK);
        session.0.update();
        let shape = session.shapes()[2];
        session.layout_inventory();
        session.drag(Harness::at(Slot::Shape(shape)));
        session.scroll(1.);
        assert_eq!(session.screen(), InventoryScreen::JustClosed);
        let [Knap { action, .. }] = session.steps()[..] else {
            panic!("one choice");
        };
        assert_eq!(action, KnapAction::Choose(shape));
    }

    /// Nothing is left to choose once the blank is struck, gone, out of reach or the player dead.
    #[test]
    fn shapes_close_with_the_choice() {
        let open = InventoryScreen::Shapes(Harness::BLANK);
        for (event, expected) in [
            ("chosen", open),
            ("struck", InventoryScreen::JustClosed),
            ("mined", InventoryScreen::JustClosed),
            ("moved", InventoryScreen::JustClosed),
            ("dead", InventoryScreen::Closed),
        ] {
            let mut session = Harness::beside_a_blank();
            session.ask(Harness::BLANK);
            session.0.update();
            assert_eq!(session.screen(), open);
            match event {
                "chosen" => session.work(false),
                "struck" => session.work(true),
                "mined" => session.put(Harness::BLANK, "core:air"),
                "moved" => {
                    let world = session.0.world_mut();
                    world.resource_mut::<Motion>().pose.position.x += 30.;
                    session.0.update();
                },
                _ => {
                    let mut dead = voxelith_core::Vitals::fresh();
                    dead.health = 0.;
                    dead.dead = Some(voxelith_core::DamageCause::Fall);
                    let world = session.0.world_mut();
                    world.spawn((
                        voxelith_protocol::PlayerName("Player".into()),
                        voxelith_protocol::ReplicatedVitals(dead),
                    ));
                    session.0.update();
                },
            }
            assert_eq!(session.screen(), expected, "{event}");
            session.0.update();
            let settled = match expected {
                InventoryScreen::JustClosed => InventoryScreen::Closed,
                other => other,
            };
            assert_eq!(session.screen(), settled, "{event}");
            assert_eq!(session.shapes().is_empty(), settled != open);
            assert!(session.steps().is_empty() && session.actions().is_empty());
        }
    }
}
