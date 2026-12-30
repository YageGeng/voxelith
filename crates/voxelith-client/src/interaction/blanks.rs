//! Work on the aimed blank or on the metal on an anvil with the attack key, once it has a
//! shape.
use voxelith_core::{BlockPos, HammerBlow, Ray, ShapeBox, Work};
use voxelith_protocol::{Craft, CraftAction};

use super::{Aim, Interaction, Swing};
use crate::ui::OpenScreen;

/// What the attack key does until its release, decided by its press.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Hold {
    /// Mine anything except a blank that the main hand can work on.
    #[default]
    Mine,
    /// Work on blanks and leave everything else alone.
    Work,
    /// Take this blank apart and go no further, not even to the next one.
    Dismantle(BlockPos),
}

/// The hold on the attack key as far as blanks are concerned.
#[derive(Default)]
pub(super) struct Strokes {
    hold: Hold,
    /// Seconds until a held key does the next stroke.
    rest: f32,
}

impl Strokes {
    /// Seconds between two dabs of clay, which are quicker than strikes with a stone.
    const DAB: f32 = 0.1;
}

/// The work that a stroke at the crosshair would do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Stroke {
    /// What to ask the server for.
    pub(super) action: CraftAction,
    /// Everything that the stroke reaches.
    pub(super) bounds: ShapeBox,
}

impl Interaction<'_, '_> {
    /// Find the stroke along this ray, if the main hand can do it and there is work left.
    pub(super) fn aimed_stroke(&self, ray: &Ray) -> Option<Stroke> {
        let Aim::Blank { pos, live } = *self.target.aim else {
            return None;
        };
        let content = &self.target.content.0;
        let (blank, pattern) = live.pattern(content)?;
        if !self.player.inventory.can_work(content, pattern.work) {
            return None;
        }
        let at = pattern.aimed(&blank, ray, pos)?;
        pattern.shape(blank, at).map(|_| Stroke {
            action: CraftAction::Shape(at.0, at.1),
            bounds: pattern.stroke(&blank, at),
        })
    }

    /// Find the piece under the crosshair that players work on, whether it already has a
    /// shape, and the seconds between two strokes if the main hand can do them.
    fn aimed_piece(&self) -> Option<(BlockPos, bool, Option<f32>)> {
        let content = &self.target.content.0;
        let inventory = &self.player.inventory;
        if let Aim::Blank { pos, live } = *self.target.aim {
            let work = content.blocks.work(live.block);
            let work = work.filter(|&it| inventory.can_work(content, it));
            let pace = work.map(|work| match work {
                Work::Knapping => Swing::STROKE,
                Work::Clay => Strokes::DAB,
            });
            return Some((pos, live.progress.is_some(), pace));
        }
        let (pos, piece) = self.aimed_metal()?;
        let (_, anvil) = self.aimed_anvil()?;
        let hammer =
            inventory.can_forge(inventory.main_hand(), content, piece.metal);
        // Nothing can be done on an anvil that is too soft.
        let works = hammer && anvil.piece().is_ok();
        let pace = works.then_some(HammerBlow::INTERVAL.as_secs_f32());
        Some((pos, piece.shape.is_some(), pace))
    }

    /// Spend the attack key on the aimed piece and tell whether it must not mine.
    ///
    /// A hold that began on a blank never reaches the ground, neither when the aim slips
    /// nor when the blank is finished or gone. Without any work to do there, it waits.
    pub(super) fn craft(
        &mut self,
        stroke: Option<Stroke>,
        held: bool,
        pressed: bool,
    ) -> bool {
        let piece = self.aimed_piece();
        // The server counts the time between blows on metal, so clicks are no faster there.
        let paced = matches!(*self.target.aim, Aim::Anvil { .. });
        let strokes = &mut *self.pressed.strokes;
        strokes.rest = (strokes.rest - self.time.delta_secs()).max(0.);
        if !held {
            strokes.hold = Hold::Mine;
            return false;
        }
        if pressed {
            if !paced {
                strokes.rest = 0.;
            }
            strokes.hold = match piece {
                None => Hold::Mine,
                Some((.., Some(_))) => Hold::Work,
                Some((pos, _, None)) => Hold::Dismantle(pos),
            };
        }
        // A stone strikes stone, clay goes onto clay and a hammer hits metal. Anything else
        // takes the piece apart by mining.
        let Some((pos, shaped, Some(pace))) = piece else {
            return match strokes.hold {
                Hold::Mine => false,
                Hold::Work => true,
                Hold::Dismantle(first) => {
                    piece.is_none_or(|(pos, ..)| pos != first)
                },
            };
        };
        if !shaped {
            if pressed {
                self.requests.screens.write(OpenScreen(pos));
            }
        } else if let Some(Stroke { action, .. }) = stroke
            && strokes.hold == Hold::Work
            && strokes.rest <= 0.
        {
            strokes.rest = pace;
            self.requests.crafts.write(Craft { pos, action });
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::{
        ClientContent, ClientInventory, InventoryScreen, Motion,
        blanks::{Blanks, LiveBlank},
        chunks::TerrainQuery,
        input::Input,
        interaction::{Interaction, MiningProgress, Pointer, UseProgress},
        tests::Harness,
        ui::Slot,
    };
    use bevy::{
        ecs::system::SystemState, input::ButtonState, math::DVec3, prelude::*,
        time::TimeUpdateStrategy,
    };
    use std::time::Duration;
    use typed_builder::TypedBuilder;
    use voxelith_core::{
        Blank, BlockId, CELL_COUNT, ChunkPos, ChunkStorage, Content, GameMode,
        ItemStack, LocalIndex, Pattern,
    };
    use voxelith_protocol::{
        ChunkData, MiningTarget, PlayerPose, TerrainEvent,
    };

    /// What the crosshair rests on during a hold.
    #[derive(Clone, Copy, Debug)]
    enum Under {
        Ground,
        /// A blank without a shape.
        Whole,
        /// Another blank beside the first one.
        Next,
        /// A place of the blank without any work to do.
        Shape,
        /// A voxel to strike off, or one that still misses its clay.
        Voxel(u8, u8),
    }

    /// A hand above a blank, driven without a window.
    struct Hand {
        session: Harness,
        state: SystemState<Interaction<'static, 'static>>,
        blank: LiveBlank,
    }

    impl Hand {
        const POS: BlockPos = BlockPos(IVec3::new(7, 160, -9));

        /// Hold the right thing over a shape that nobody has worked on yet.
        fn new(work: Work) -> Self {
            let mut session = Harness::click_scene();
            let world = session.0.world_mut();
            let content = &world.resource::<ClientContent>().0;
            let (blank, code) = match work {
                Work::Knapping => {
                    (LiveBlank::axe(content, false), "base:stone")
                },
                Work::Clay => (LiveBlank::pot(content, 0, &[]), "base:clay"),
            };
            let state = SystemState::new(world);
            let mut hand = Self {
                session,
                state,
                blank,
            };
            hand.take(Some(code));
            hand
        }

        /// Change the main hand.
        fn take(&mut self, code: Option<&str>) {
            let world = self.session.0.world_mut();
            let content = &world.resource::<ClientContent>().0;
            let stack = code.and_then(|code| {
                let item = content.items.id(code).unwrap();
                ItemStack::fresh(item, 1, content)
            });
            world.resource_mut::<ClientInventory>().inventory.hotbar[0] = stack;
        }

        /// Pass one frame with the attack key in this state. Returns the stroke, whether the
        /// shapes were offered, and whether the key must not mine.
        fn frame(
            &mut self,
            millis: u64,
            under: Under,
            held: bool,
            pressed: bool,
        ) -> (Option<(u8, u8)>, bool, bool) {
            let world = self.session.0.world_mut();
            world
                .resource_mut::<Time>()
                .advance_by(Duration::from_millis(millis));
            let mut live = self.blank;
            if matches!(under, Under::Whole) {
                live.progress = None;
            }
            let beside = i32::from(matches!(under, Under::Next));
            let pos = BlockPos(Self::POS.0 + IVec3::X * beside);
            let stroke = match under {
                Under::Voxel(x, z) => Some(Stroke {
                    action: CraftAction::Shape(x, z),
                    bounds: ShapeBox::FULL,
                }),
                _ => None,
            };
            world.insert_resource(match under {
                Under::Ground => Aim::Other,
                _ => Aim::Blank { pos, live },
            });
            let mut input = self.state.get_mut(world).unwrap();
            let blocked = input.craft(stroke, held, pressed);
            let strokes: Vec<_> =
                world.resource_mut::<Messages<Craft>>().drain().collect();
            assert!(strokes.len() <= 1);
            let stroke = strokes.first().map(|step| {
                assert_eq!(step.pos, pos);
                match step.action {
                    CraftAction::Shape(x, z) => (x, z),
                    other => panic!("{other:?} without the panel"),
                }
            });
            let offers: Vec<_> = world
                .resource_mut::<Messages<OpenScreen>>()
                .drain()
                .collect();
            assert!(offers.iter().all(|offer| offer.0 == pos));
            assert!(offers.len() <= 1);
            (stroke, !offers.is_empty(), blocked)
        }
    }

    /// Clicks strike at once, a hold strikes with every stroke and waits where it cannot.
    #[test]
    fn a_hold_strikes_at_the_pace_of_the_arm() {
        use Under::{Ground, Shape, Voxel};
        let mut hand = Hand::new(Work::Knapping);
        for (millis, under, held, pressed, strike, blocked) in [
            (16, Voxel(3, 3), true, true, Some((3, 3)), true),
            (140, Voxel(4, 3), true, false, None, true),
            (140, Voxel(4, 3), true, false, None, true),
            (40, Voxel(4, 3), true, false, Some((4, 3)), true),
            // The stroke is long over when the aim leaves the shape again.
            (400, Shape, true, false, None, true),
            (16, Voxel(5, 3), true, false, Some((5, 3)), true),
            (16, Voxel(6, 3), true, false, None, true),
            // Beside the plate the key does nothing, neither mining nor striking.
            (400, Ground, true, false, None, true),
            (16, Voxel(6, 3), true, false, Some((6, 3)), true),
            // Clicks do not wait for the stroke.
            (16, Voxel(7, 3), false, false, None, false),
            (16, Voxel(7, 3), true, true, Some((7, 3)), true),
            (16, Voxel(8, 3), false, false, None, false),
            (16, Voxel(8, 3), true, true, Some((8, 3)), true),
            (16, Ground, false, false, None, false),
            // The next press on the ground mines as always.
            (16, Ground, true, true, None, false),
        ] {
            let result = hand.frame(millis, under, held, pressed);
            assert_eq!(result, (strike, false, blocked), "{under:?}");
        }
    }

    /// Dabs of clay are quicker, and a hold goes on from one layer to the next.
    #[test]
    fn a_hold_dabs_without_waiting_for_the_arm() {
        use Under::{Ground, Shape, Voxel};
        let mut hand = Hand::new(Work::Clay);
        for (millis, under, held, pressed, dab, blocked) in [
            (16, Voxel(5, 5), true, true, Some((5, 5)), true),
            (60, Voxel(7, 5), true, false, None, true),
            (60, Voxel(8, 5), true, false, Some((8, 5)), true),
            (60, Voxel(8, 6), true, false, None, true),
            // Nothing is missing around the crosshair until the next layer begins.
            (400, Shape, true, false, None, true),
            (16, Voxel(8, 6), true, false, Some((8, 6)), true),
            // The last dab leaves only the ground, which stays as it is.
            (400, Ground, true, false, None, true),
            (400, Ground, true, false, None, true),
            (16, Ground, false, false, None, false),
            // A click dabs at once.
            (16, Voxel(5, 5), true, true, Some((5, 5)), true),
            (16, Voxel(5, 5), false, false, None, false),
            (16, Voxel(6, 5), true, true, Some((6, 5)), true),
        ] {
            let result = hand.frame(millis, under, held, pressed);
            assert_eq!(result, (dab, false, blocked), "{under:?}");
        }
    }

    /// Only a press on the blank starts the work, and only the right hand protects it.
    #[test]
    fn the_press_decides_what_a_hold_does() {
        use Under::{Ground, Next, Shape, Voxel, Whole};
        for (work, other) in
            [(Work::Knapping, "base:clay"), (Work::Clay, "base:stone")]
        {
            let mut hand = Hand::new(work);
            // Mining pauses over a blank but never turns into strokes.
            assert_eq!(
                hand.frame(16, Ground, true, true),
                (None, false, false)
            );
            for under in [Voxel(3, 3), Shape, Whole] {
                assert_eq!(
                    hand.frame(400, under, true, false),
                    (None, false, true)
                );
            }
            assert_eq!(
                hand.frame(16, Ground, true, false),
                (None, false, false)
            );
            hand.frame(16, Ground, false, false);
            // A blank without a shape offers the choice once per press.
            assert_eq!(hand.frame(16, Whole, true, true), (None, true, true));
            for under in [Whole, Ground] {
                assert_eq!(
                    hand.frame(400, under, true, false),
                    (None, false, true)
                );
            }
            hand.frame(16, Ground, false, false);
            // Losing the material ends the work but does not hand the blank to the pick.
            hand.frame(16, Voxel(3, 3), true, true);
            for held in [Some("base:stick"), Some(other), None] {
                hand.take(held);
                assert_eq!(
                    hand.frame(400, Shape, true, false),
                    (None, false, true)
                );
            }
            hand.frame(16, Shape, false, false);
            // Anything else in the hand takes the blank apart, and then the hold is over.
            for held in [
                None,
                Some("base:stick"),
                Some("base:stone-pickaxe"),
                Some(other),
            ] {
                hand.take(held);
                for under in [Whole, Shape] {
                    let mines = (None, false, false);
                    let rests = (None, false, true);
                    assert_eq!(hand.frame(16, under, true, true), mines);
                    assert_eq!(hand.frame(400, under, true, false), mines);
                    assert_eq!(hand.frame(100, Ground, true, false), rests);
                    // The blank behind the first one stays whole, too.
                    assert_eq!(hand.frame(100, Next, true, false), rests);
                    assert_eq!(hand.frame(400, Ground, true, false), rests);
                    assert_eq!(hand.frame(16, Ground, false, false), mines);
                    assert_eq!(hand.frame(16, Next, true, true), mines);
                    assert_eq!(hand.frame(16, Next, false, false), mines);
                    assert_eq!(hand.frame(16, Ground, true, true), mines);
                    hand.frame(16, Ground, false, false);
                }
            }
        }
    }

    /// The panel takes the input while the key is still down, and hands it back unchanged.
    #[test]
    fn a_hold_survives_the_panel() {
        let mut session = Harness::click_scene();
        Harness::capture(&mut session.0);
        let world = session.0.world_mut();
        world.init_resource::<ButtonInput<MouseButton>>();
        let content = &world.resource::<ClientContent>().0;
        let stone = content.items.id("base:stone").unwrap();
        let stack = ItemStack::fresh(stone, 1, content);
        world.resource_mut::<ClientInventory>().inventory.hotbar[0] = stack;
        // The scene has a whole blank at 11 and granite at 9, both in reach from above.
        let [blank, granite] = [11, 9].map(|x| BlockPos(IVec3::new(x, 4, 5)));
        let mut frame = |screen, target: BlockPos, edge| {
            if let Some(state) = edge {
                Input::mouse(&mut session.0, MouseButton::Left, state);
            }
            let world = session.0.world_mut();
            world.insert_resource(screen);
            world.resource_mut::<Motion>().pose = PlayerPose::builder()
                .position(target.0.as_dvec3() + DVec3::new(0.5, 2., 0.5))
                .yaw(0.)
                .pitch(-std::f32::consts::FRAC_PI_2)
                .build();
            session.0.update();
            let world = session.0.world_mut();
            world.run_system_cached(Pointer::interact).unwrap();
            let mut offers = world.resource_mut::<Messages<OpenScreen>>();
            let offers = offers.drain().count();
            let mut targets = world.resource_mut::<Messages<MiningTarget>>();
            (offers, targets.drain().find_map(|target| target.pos))
        };
        let (closed, open) =
            (InventoryScreen::Closed, InventoryScreen::Shapes(blank));
        let (pressed, released) =
            (Some(ButtonState::Pressed), Some(ButtonState::Released));
        assert_eq!(frame(closed, blank, pressed), (1, None));
        assert_eq!(frame(open, blank, None), (0, None));
        // The old press leaves the ground alone, and only a new one mines.
        assert_eq!(frame(closed, granite, None), (0, None));
        assert_eq!(frame(closed, granite, released), (0, None));
        assert_eq!(frame(closed, granite, pressed), (0, Some(granite)));
    }

    /// A click on the ground beside a blank names its cell, which is no new one.
    #[test]
    fn a_click_beside_a_blank_offers_nothing() {
        use crate::input::Action;
        use voxelith_core::{Face, RayHit};
        use voxelith_protocol::PlaceBlock;
        let mut session = Harness::click_scene();
        let world = session.0.world_mut();
        let mut state =
            SystemState::<(Interaction<'_, '_>, TerrainQuery<'_>)>::new(world);
        // The scene has blanks without a shape at 11 and 13, and nothing at 15.
        for (code, x, offered) in [
            ("base:stone", 11, false),
            ("base:stone", 15, true),
            ("base:clay", 13, false),
            ("base:clay", 15, true),
        ] {
            let (mut input, terrain) = state.get_mut(world).unwrap();
            let content = &input.target.content.0;
            let item = content.items.id(code).unwrap();
            let stack = ItemStack::fresh(item, 2, content);
            input.player.inventory.hotbar[0] = stack;
            input.player.inventory.selected = 0;
            let ground = BlockPos(IVec3::new(x, 3, 5));
            let hit = Some(RayHit {
                pos: ground,
                face: Face::Up,
            });
            let pose = PlayerPose::builder()
                .position(ground.0.as_dvec3() + DVec3::Z * 2.)
                .yaw(0.)
                .pitch(0.)
                .build();
            input.target.update(hit, &terrain);
            input.right_click(hit, &pose, &terrain, Action::Use, None);
            let cell = BlockPos(ground.0 + IVec3::Y);
            let mut placed = world.resource_mut::<Messages<PlaceBlock>>();
            let placed: Vec<_> = placed.drain().map(|p| p.pos).collect();
            assert_eq!(placed, [cell]);
            let mut offers = world.resource_mut::<Messages<OpenScreen>>();
            let offers: Vec<_> = offers.drain().collect();
            let expected = [OpenScreen(cell)];
            assert_eq!(offers, if offered { &expected[..] } else { &[] });
        }
    }

    /// A blank alone in the world, with a player who can look at it from anywhere.
    #[derive(TypedBuilder)]
    struct Sight {
        session: Harness,
        state:
            SystemState<(Interaction<'static, 'static>, TerrainQuery<'static>)>,
        pos: BlockPos,
        blank: Blank,
        pattern: Pattern,
    }

    impl Sight {
        /// Corners of chunks on both sides of the origin and close to the border.
        const CELLS: [(IVec3, LocalIndex); 3] = [
            (IVec3::new(-1, 5, -1), LocalIndex(0)),
            (IVec3::new(0, 5, -1), LocalIndex(CELL_COUNT as u16 - 1)),
            (IVec3::new(900_000, 4, -900_000), LocalIndex(31)),
        ];

        /// Stream the layer around this cell with some work on its blank.
        fn new(
            (chunk, index): (IVec3, LocalIndex),
            live: impl Fn(&Content) -> LiveBlank,
        ) -> Self {
            // Chunks around the origin would be too far away for the mesh queue.
            let mut session = Harness::bundled(None);
            session
                .0
                .init_resource::<Aim>()
                .init_resource::<MiningProgress>()
                .init_resource::<UseProgress>();
            let world = session.0.world_mut();
            world.resource_mut::<crate::chunks::WorldBounds>().border =
                voxelith_core::WorldBorder(29_000_000);
            let content = &world.resource::<ClientContent>().0;
            let live = live(content);
            let (blank, pattern) = live.pattern(content).unwrap();
            let pattern = pattern.clone();
            let chunk = ChunkPos(chunk);
            let pos = chunk.block(index);
            // The mesh queue sorts its work by the distance from the player.
            world.resource_mut::<Motion>().pose.position = pos.0.as_dvec3();
            let mut cells = ChunkStorage::Uniform(BlockId::AIR);
            cells.set(index, live.block);
            world.write_message(TerrainEvent::Data(
                ChunkData::builder()
                    .pos(chunk)
                    .cells(cells.into())
                    .notes(
                        [(index, voxelith_core::CellNote::Blank(blank))].into(),
                    )
                    .build(),
            ));
            session.0.update();
            Self::builder()
                .state(SystemState::new(session.0.world_mut()))
                .session(session)
                .pos(pos)
                .blank(blank)
                .pattern(pattern)
                .build()
        }

        /// Look at a point with an item in the hand. Both ends count voxels of the cell.
        fn look(
            &mut self,
            eye: DVec3,
            point: DVec3,
            code: Option<&str>,
        ) -> (Aim, Option<Stroke>) {
            let world = self.session.0.world_mut();
            let content = &world.resource::<ClientContent>().0;
            let stack = code.and_then(|code| {
                let item = content.items.id(code).unwrap();
                ItemStack::fresh(item, 1, content)
            });
            world.resource_mut::<ClientInventory>().inventory.hotbar[0] = stack;
            let corner = self.pos.0.as_dvec3();
            let pose = PlayerPose::builder()
                .position(
                    corner + eye / 16. - DVec3::Y * PlayerPose::EYE_HEIGHT,
                )
                .yaw(0.)
                .pitch(0.)
                .build();
            let dir = (point - eye).normalize();
            let (mut input, terrain) = self.state.get_mut(world).unwrap();
            let hit = Pointer::target(&pose, dir, |at, out| {
                terrain.selection_boxes(at, out)
            });
            input.target.update(hit, &terrain);
            (*input.target.aim, input.aimed_stroke(&pose.ray(dir)))
        }

        /// Check that the crosshair rests on the blank with all of its work.
        fn assert_blank(&self, aim: Aim) {
            let Aim::Blank { pos, live } = aim else {
                panic!("no blank under the crosshair");
            };
            assert_eq!((pos, live.progress), (self.pos, Some(self.blank)));
        }
    }

    /// The crosshair finds each voxel in every corner of the world, and gaps still belong to the plate.
    #[test]
    fn aim_names_the_voxel_under_the_crosshair() {
        for cell in Sight::CELLS {
            let mut sight = Sight::new(cell, |content| {
                let names = ["base:stone-blank", "base:stone-axe-head"];
                let strikes = [(3, 3), (4, 3), (12, 12)];
                LiveBlank::shaped(content, names, 0, &strikes)
            });
            let todo = sight.pattern.todo(&sight.blank);
            for (x, z) in Pattern::WHOLE.voxels() {
                let point =
                    DVec3::new(f64::from(x) + 0.5, 1., f64::from(z) + 0.5);
                let eye = point + DVec3::new(-20.8, 32.3, 14.4);
                let (aim, stroke) = sight.look(eye, point, Some("base:stone"));
                sight.assert_blank(aim);
                // The outline covers this voxel alone.
                let bounds = ShapeBox::from([x, 0, z]);
                let action = CraftAction::Shape(x, z);
                let expected = Stroke { action, bounds };
                assert_eq!(stroke, todo.has(x, z).then_some(expected));
                // Any other hand aims at the blank as a whole.
                for code in [None, Some("base:clay")] {
                    let (aim, stroke) = sight.look(eye, point, code);
                    sight.assert_blank(aim);
                    assert_eq!(stroke, None);
                }
            }
            // The aim falls through as soon as somebody finishes or mines the blank.
            let gone = Harness::edit(sight.pos, BlockId::AIR);
            sight.session.0.world_mut().write_message(gone);
            sight.session.0.update();
            let below = DVec3::new(8., 0., 8.);
            let (aim, stroke) = sight.look(below + DVec3::Y * 32., below, None);
            assert!(aim == Aim::Other && stroke.is_none());
        }
    }

    /// Clay lands on top of the last finished layer, however high that has grown.
    #[test]
    fn aim_follows_the_layer_in_work() {
        let names = ["base:clay-lump", "base:storage-vessel-raw"];
        for (cell, layers) in Sight::CELLS.into_iter().zip([0, 5, 13]) {
            let mut sight = Sight::new(cell, |content| {
                LiveBlank::shaped(content, names, layers, &[])
            });
            let pattern = sight.pattern.clone();
            let todo = pattern.todo(&sight.blank);
            let floor = f64::from(layers);
            let ShapeBox { min, max } = pattern.bounds(&sight.blank);
            let places = (min[2]..max[2])
                .flat_map(|z| (min[0]..max[0]).map(move |x| (x, z)));
            for (x, z) in places {
                let point =
                    DVec3::new(f64::from(x) + 0.5, floor, f64::from(z) + 0.5);
                let eye = point + DVec3::new(-11., 25., 9.);
                let (aim, stroke) = sight.look(eye, point, Some("base:clay"));
                sight.assert_blank(aim);
                // A dab also reaches the missing voxels beside the crosshair.
                let near = todo
                    .voxels()
                    .any(|(a, b)| a.abs_diff(x) <= 1 && b.abs_diff(z) <= 1);
                let expected = Stroke {
                    action: CraftAction::Shape(x, z),
                    bounds: pattern.stroke(&sight.blank, (x, z)),
                };
                assert_eq!(stroke, near.then_some(expected), "{x} {z}");
                // Any other hand aims at the lump as a whole.
                let (aim, stroke) = sight.look(eye, point, Some("base:stone"));
                sight.assert_blank(aim);
                assert_eq!(stroke, None);
            }
            // From the side, the crosshair meets everything up to the layer in work.
            for (height, solid) in
                [(0.5, true), (0.5 + floor, true), (1.5 + floor, false)]
            {
                let point = DVec3::new(8., height, 8.);
                let eye = point - DVec3::X * 40.;
                let (aim, stroke) = sight.look(eye, point, Some("base:clay"));
                if solid {
                    sight.assert_blank(aim);
                } else {
                    assert!(aim == Aim::Other && stroke.is_none());
                }
            }
        }
    }

    /// From the material to a finished piece, on a real server and without a blow to the ground.
    #[test]
    fn one_hold_finishes_a_piece() {
        use voxelith_server::{ChunkMap, PlayerInventory};
        for (names, count, corner, strokes, pace) in [
            // Every shape gives this corner up, so no click on it may leak.
            (
                ["base:stone", "base:stone-blank", "base:stone-knife-blade"],
                2,
                (3, 3),
                18..=28,
                6..=8,
            ),
            // The pot takes exactly this clay, so the last dab empties the hand.
            (
                ["base:clay", "base:clay-lump", "base:flowerpot-raw"],
                9,
                (8, 8),
                45..=65,
                2..=4,
            ),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let (mut app, mut server, pos) =
                Harness::action_scene(dir.path(), None);
            app.insert_resource(TimeUpdateStrategy::ManualDuration(
                Duration::from_millis(50),
            ));
            let content =
                Arc::clone(&app.world().resource::<ClientContent>().0);
            let [material, block, output] = names;
            let [material, output] =
                [material, output].map(|code| content.items.id(code).unwrap());
            let block = content.blocks.id(block).unwrap();
            let pattern = content.patterns.get(block, output).unwrap();
            let stack = ItemStack::fresh(material, count, &content);
            let mut players =
                server.world_mut().query::<&mut PlayerInventory>();
            let mut owner = players.single_mut(server.world_mut()).unwrap();
            owner.mode = GameMode::Survival;
            owner.inventory.hotbar[0] = stack;
            let mut local = app.world_mut().resource_mut::<ClientInventory>();
            local.mode = GameMode::Survival;
            local.inventory.hotbar[0] = stack;

            let mut mined = Vec::new();
            let mut step = |app: &mut App,
                            server: &mut App,
                            (x, z): (u8, u8)| {
                // Stand upright and look straight down on the voxel.
                let at = DVec3::new(f64::from(x) + 0.5, 8., f64::from(z) + 0.5);
                let pose = PlayerPose::builder()
                    .position(pos.0.as_dvec3() + at / 16.)
                    .yaw(0.)
                    .pitch(-std::f32::consts::FRAC_PI_2)
                    .build();
                app.world_mut().resource_mut::<Motion>().pose = pose;
                // Both peers agree on the pose, so no correction disturbs the aim.
                let world = server.world_mut();
                *world.query::<&mut PlayerPose>().single_mut(world).unwrap() =
                    pose;
                app.update();
                let mut targets =
                    app.world_mut().resource_mut::<Messages<MiningTarget>>();
                mined.extend(targets.drain().filter_map(|target| target.pos));
                server.update();
            };
            let middle = (8, 8);
            Input::mouse(&mut app, MouseButton::Right, ButtonState::Pressed);
            step(&mut app, &mut server, corner);
            Input::mouse(&mut app, MouseButton::Right, ButtonState::Released);
            for _ in 0..4 {
                step(&mut app, &mut server, corner);
            }
            // The shapes appear on their own once the material lies on the ground.
            let screen = |app: &App| *app.world().resource::<InventoryScreen>();
            assert_eq!(screen(&app), InventoryScreen::Shapes(pos));
            let mut session = Harness(app, None);
            session.layout_inventory();
            let shape = Harness::at(Slot::Shape(output));
            session.press(MouseButton::Left, shape);
            session.release(MouseButton::Left);
            let Harness(mut app, _) = session;
            for _ in 0..12 {
                step(&mut app, &mut server, corner);
            }
            assert_eq!(screen(&app), InventoryScreen::Closed);

            let live =
                |app: &App| app.world().resource::<Blanks>().get(pos).copied();
            assert_eq!(live(&app).unwrap().progress, Some(pattern.start()));
            let mut frames = 0;
            let mut done = 0;
            Input::mouse(&mut app, MouseButton::Left, ButtonState::Pressed);
            while let Some(blank) = live(&app) {
                let work = blank.progress.unwrap();
                let todo = pattern.todo(&work);
                let next = match pattern.work {
                    // Any waste beside the shape will do, and the rest falls with it.
                    Work::Knapping => {
                        let kept = |x: u8, z: u8| {
                            work.voxels.has(x, z) && !todo.has(x, z)
                        };
                        todo.voxels().find(|&(x, z)| {
                            kept(x - 1, z)
                                || kept(x + 1, z)
                                || kept(x, z - 1)
                                || kept(x, z + 1)
                        })
                    },
                    // Aim where a dab does the most.
                    Work::Clay => todo.voxels().max_by_key(|&(x, z)| {
                        let near = todo.voxels().filter(|&(a, b)| {
                            a.abs_diff(x) <= 1 && b.abs_diff(z) <= 1
                        });
                        near.count()
                    }),
                };
                step(&mut app, &mut server, next.unwrap());
                done += usize::from(live(&app) != Some(blank));
                frames += 1;
                assert!(frames < 400, "stuck after {done} strokes");
            }
            assert!(strokes.contains(&done), "{done}");
            // Frames last 50 ms, so this is the pace of either craft.
            assert!(frames >= pace.start() * (done - 1), "{frames} frames");
            assert!(frames <= pace.end() * done, "{frames} frames");
            // The button is still down, and the aim now rests on the bare ground.
            for _ in 0..30 {
                step(&mut app, &mut server, middle);
            }
            assert_eq!(
                server.world().resource::<ChunkMap>().block(pos),
                Some(BlockId::AIR)
            );
            let piece = ItemStack::fresh(output, 1, &content);
            let expected = match pattern.work {
                Work::Knapping => {
                    [ItemStack::fresh(material, 1, &content), piece]
                },
                Work::Clay => [piece, None],
            };
            for inventory in [
                &players.single(server.world()).unwrap().inventory,
                &app.world().resource::<ClientInventory>().inventory,
            ] {
                assert_eq!(inventory.hotbar[..2], expected);
            }
            Input::mouse(&mut app, MouseButton::Left, ButtonState::Released);
            step(&mut app, &mut server, middle);
            Input::mouse(&mut app, MouseButton::Left, ButtonState::Pressed);
            step(&mut app, &mut server, middle);
            // Only this last press reached for the ground.
            assert_eq!(mined, [BlockPos(pos.0 - IVec3::Y)]);
        }
    }
}
