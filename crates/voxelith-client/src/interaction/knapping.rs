//! Work on the aimed blank with the attack key, once it has a shape.
use voxelith_core::{Pattern, Ray};
use voxelith_protocol::{Knap, KnapAction};

use super::{Aim, Interaction, Swing};
use crate::ui::ChooseShape;

/// What the attack key does until its release, decided by its press.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Hold {
    /// Mine anything except a blank below a hammerstone.
    #[default]
    Mine,
    /// Strike blanks and leave everything else alone.
    Strike,
    /// Take a blank apart and go no further.
    Dismantle,
}

/// The hold on the attack key as far as blanks are concerned.
#[derive(Default)]
pub(super) struct Strikes {
    hold: Hold,
    /// Seconds until a held key strikes again.
    rest: f32,
}

impl Interaction<'_, '_> {
    /// Find the voxel that a strike along this ray takes off, if the main hand can strike.
    pub(super) fn strikable(&self, ray: &Ray) -> Option<(u8, u8)> {
        let Aim::Blank { pos, live } = *self.target.aim else {
            return None;
        };
        let content = &self.target.content.0;
        let blank = live
            .work
            .filter(|_| self.player.inventory.holds_hammer(content))?;
        let pattern = content.patterns.get(live.block, blank.output)?;
        Pattern::aimed(ray, pos)
            .filter(|&voxel| pattern.is_waste(&blank.voxels, voxel))
    }

    /// Spend the attack key on the aimed blank and tell whether it must not mine.
    ///
    /// A hold that began on a blank never reaches the ground, neither when the aim slips
    /// nor when the blank is finished or gone. Without a strikable voxel, strikes wait.
    pub(super) fn knap(
        &mut self,
        voxel: Option<(u8, u8)>,
        held: bool,
        pressed: bool,
    ) -> bool {
        let hammer = self.player.inventory.holds_hammer(&self.target.content.0);
        let blank = match *self.target.aim {
            Aim::Blank { pos, live } => Some((pos, live)),
            _ => None,
        };
        let strikes = &mut *self.strikes;
        if !held {
            strikes.hold = Hold::Mine;
            return false;
        }
        strikes.rest -= self.time.delta_secs();
        if pressed {
            strikes.rest = 0.;
            strikes.hold = match blank {
                None => Hold::Mine,
                Some(_) if hammer => Hold::Strike,
                Some(_) => Hold::Dismantle,
            };
        }
        // Only a hammerstone strikes. Anything else takes the blank apart by mining.
        let Some((pos, live)) = blank.filter(|_| hammer) else {
            return match strikes.hold {
                Hold::Mine => false,
                Hold::Strike => true,
                Hold::Dismantle => blank.is_none(),
            };
        };
        if live.work.is_none() {
            if pressed {
                self.choices.write(ChooseShape(pos));
            }
        } else if let Some((x, z)) = voxel
            && strikes.hold == Hold::Strike
            && strikes.rest <= 0.
        {
            strikes.rest = Swing::STROKE;
            let action = KnapAction::Strike(x, z);
            self.knaps.write(Knap { pos, action });
        }
        true
    }
}

#[cfg(test)]
mod tests {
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
    use voxelith_core::{
        Blank, BlockId, BlockPos, CELL_COUNT, ChunkPos, ChunkStorage, GameMode,
        ItemStack, LocalIndex, Pattern, VoxelLayer,
    };
    use voxelith_protocol::{
        BlockChanged, ChunkData, MiningTarget, PlayerPose, TerrainEvent,
    };

    /// What the crosshair rests on during a hold.
    #[derive(Clone, Copy, Debug)]
    enum Under {
        Ground,
        /// A blank without a shape.
        Whole,
        /// A voxel that has to stay, or a gap.
        Shape,
        Waste(u8, u8),
    }

    /// A hand above a blank, driven without a window.
    struct Hand {
        session: Harness,
        state: SystemState<Interaction<'static, 'static>>,
        blank: LiveBlank,
    }

    impl Hand {
        const POS: BlockPos = BlockPos(IVec3::new(7, 160, -9));

        /// Hold a stone over an axe that nobody has struck yet.
        fn new() -> Self {
            let mut session = Harness::click_scene();
            let world = session.0.world_mut();
            let content = &world.resource::<ClientContent>().0;
            let blank = LiveBlank::axe(content, false);
            let state = SystemState::new(world);
            let mut hand = Self {
                session,
                state,
                blank,
            };
            hand.take(Some("base:stone"));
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

        /// Pass one frame with the attack key in this state. Returns the strike, whether the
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
            let live = LiveBlank {
                work: self
                    .blank
                    .work
                    .filter(|_| !matches!(under, Under::Whole)),
                ..self.blank
            };
            let pos = Self::POS;
            let voxel = match under {
                Under::Waste(x, z) => Some((x, z)),
                _ => None,
            };
            world.insert_resource(match under {
                Under::Ground => Aim::Other,
                _ => Aim::Blank { pos, live },
            });
            let mut input = self.state.get_mut(world).unwrap();
            let blocked = input.knap(voxel, held, pressed);
            let strikes: Vec<_> =
                world.resource_mut::<Messages<Knap>>().drain().collect();
            assert!(strikes.len() <= 1);
            let strike = strikes.first().map(|step| {
                assert_eq!(step.pos, pos);
                match step.action {
                    KnapAction::Strike(x, z) => (x, z),
                    KnapAction::Choose(_) => panic!("the panel chooses"),
                }
            });
            let offers: Vec<_> = world
                .resource_mut::<Messages<ChooseShape>>()
                .drain()
                .collect();
            assert!(offers.iter().all(|offer| offer.0 == pos));
            assert!(offers.len() <= 1);
            (strike, !offers.is_empty(), blocked)
        }
    }

    /// Clicks strike at once, a hold strikes with every stroke and waits where it cannot.
    #[test]
    fn a_hold_strikes_at_the_pace_of_the_arm() {
        use Under::{Ground, Shape, Waste};
        let mut hand = Hand::new();
        for (millis, under, held, pressed, strike, blocked) in [
            (16, Waste(3, 3), true, true, Some((3, 3)), true),
            (140, Waste(4, 3), true, false, None, true),
            (140, Waste(4, 3), true, false, None, true),
            (40, Waste(4, 3), true, false, Some((4, 3)), true),
            // The stroke is long over when the aim leaves the shape again.
            (400, Shape, true, false, None, true),
            (16, Waste(5, 3), true, false, Some((5, 3)), true),
            (16, Waste(6, 3), true, false, None, true),
            // Beside the plate the key does nothing, neither mining nor striking.
            (400, Ground, true, false, None, true),
            (16, Waste(6, 3), true, false, Some((6, 3)), true),
            // Clicks do not wait for the stroke.
            (16, Waste(7, 3), false, false, None, false),
            (16, Waste(7, 3), true, true, Some((7, 3)), true),
            (16, Waste(8, 3), false, false, None, false),
            (16, Waste(8, 3), true, true, Some((8, 3)), true),
            (16, Ground, false, false, None, false),
            // The next press on the ground mines as always.
            (16, Ground, true, true, None, false),
        ] {
            let result = hand.frame(millis, under, held, pressed);
            assert_eq!(result, (strike, false, blocked), "{under:?}");
        }
    }

    /// Only a press on the blank starts the work, and only a hammerstone protects it.
    #[test]
    fn the_press_decides_what_a_hold_does() {
        use Under::{Ground, Shape, Waste, Whole};
        let mut hand = Hand::new();
        // Mining pauses over a blank but never turns into strikes.
        assert_eq!(hand.frame(16, Ground, true, true), (None, false, false));
        for under in [Waste(3, 3), Shape, Whole] {
            assert_eq!(
                hand.frame(400, under, true, false),
                (None, false, true)
            );
        }
        assert_eq!(hand.frame(16, Ground, true, false), (None, false, false));
        hand.frame(16, Ground, false, false);
        // A blank without a shape offers the choice once per press.
        assert_eq!(hand.frame(16, Whole, true, true), (None, true, true));
        assert_eq!(hand.frame(400, Whole, true, false), (None, false, true));
        assert_eq!(hand.frame(400, Ground, true, false), (None, false, true));
        hand.frame(16, Ground, false, false);
        // Losing the stone ends the strikes but does not hand the blank to the pick.
        hand.frame(16, Waste(3, 3), true, true);
        hand.take(Some("base:stick"));
        assert_eq!(hand.frame(400, Shape, true, false), (None, false, true));
        hand.frame(16, Shape, false, false);
        // Anything else in the hand takes the blank apart, and then the hold is over.
        for held in [None, Some("base:stick"), Some("base:stone-pickaxe")] {
            hand.take(held);
            for under in [Whole, Shape] {
                let mines = (None, false, false);
                let rests = (None, false, true);
                assert_eq!(hand.frame(16, under, true, true), mines);
                assert_eq!(hand.frame(400, under, true, false), mines);
                assert_eq!(hand.frame(100, Ground, true, false), rests);
                assert_eq!(hand.frame(400, Ground, true, false), rests);
                assert_eq!(hand.frame(16, Ground, false, false), mines);
                assert_eq!(hand.frame(16, Ground, true, true), mines);
                hand.frame(16, Ground, false, false);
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
            world.resource_mut::<Motion>().pose = PlayerPose {
                position: target.0.as_dvec3() + DVec3::new(0.5, 2., 0.5),
                yaw: 0.,
                pitch: -std::f32::consts::FRAC_PI_2,
            };
            session.0.update();
            let world = session.0.world_mut();
            world.run_system_cached(Pointer::interact).unwrap();
            let mut offers = world.resource_mut::<Messages<ChooseShape>>();
            let offers = offers.drain().count();
            let mut targets = world.resource_mut::<Messages<MiningTarget>>();
            (offers, targets.drain().find_map(|target| target.0))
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

    /// A click on the ground beside the plate names the cell of the blank, which is no new one.
    #[test]
    fn a_click_beside_a_blank_offers_nothing() {
        use crate::input::Action;
        use voxelith_core::{Face, RayHit};
        use voxelith_protocol::PlaceBlock;
        let mut session = Harness::click_scene();
        let world = session.0.world_mut();
        let mut state =
            SystemState::<(Interaction<'_, '_>, TerrainQuery<'_>)>::new(world);
        // The scene has a whole blank at 11 and nothing at 13.
        for (x, offered) in [(11, false), (13, true)] {
            let (mut input, terrain) = state.get_mut(world).unwrap();
            let content = &input.target.content.0;
            let stone = content.items.id("base:stone").unwrap();
            let stack = ItemStack::fresh(stone, 2, content);
            input.player.inventory.hotbar[0] = stack;
            input.player.inventory.selected = 0;
            let ground = BlockPos(IVec3::new(x, 3, 5));
            let hit = Some(RayHit {
                pos: ground,
                face: Face::Up,
            });
            let pose = PlayerPose {
                position: ground.0.as_dvec3() + DVec3::Z * 2.,
                yaw: 0.,
                pitch: 0.,
            };
            input.target.update(hit, &terrain);
            input.right_click(hit, &pose, &terrain, Action::Use, None);
            let cell = BlockPos(ground.0 + IVec3::Y);
            let mut placed = world.resource_mut::<Messages<PlaceBlock>>();
            let placed: Vec<_> = placed.drain().map(|p| p.pos).collect();
            assert_eq!(placed, [cell]);
            let mut offers = world.resource_mut::<Messages<ChooseShape>>();
            let offers: Vec<_> = offers.drain().collect();
            let expected = [ChooseShape(cell)];
            assert_eq!(offers, if offered { &expected[..] } else { &[] });
        }
    }

    /// The crosshair finds each voxel in every corner of the world, and gaps still belong to the plate.
    #[test]
    fn aim_names_the_voxel_under_the_crosshair() {
        for (chunk, index) in [
            (IVec3::new(-1, 5, -1), LocalIndex(0)),
            (IVec3::new(0, 5, -1), LocalIndex(CELL_COUNT as u16 - 1)),
            (IVec3::new(900_000, 4, -900_000), LocalIndex(31)),
        ] {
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
            let block = content.blocks.id("base:stone-blank").unwrap();
            let output = content.items.id("base:stone-axe-head").unwrap();
            let pattern = *content.patterns.get(block, output).unwrap();
            let mut voxels = Pattern::WHOLE;
            for voxel in [(3, 3), (4, 3), (12, 12)] {
                voxels = pattern.strike(voxels, voxel).unwrap();
            }
            let chunk = ChunkPos(chunk);
            let pos = chunk.block(index);
            // The mesh queue sorts its work by the distance from the player.
            world.resource_mut::<Motion>().pose.position = pos.0.as_dvec3();
            let mut cells = ChunkStorage::Uniform(BlockId::AIR);
            cells.set(index, block);
            let blank = Blank { output, voxels };
            world.write_message(TerrainEvent::Data(ChunkData {
                pos: chunk,
                cells: cells.into(),
                blanks: [(index, blank)].into_iter().collect(),
            }));
            session.0.update();
            let world = session.0.world_mut();
            let mut state = SystemState::<(
                Interaction<'_, '_>,
                TerrainQuery<'_>,
            )>::new(world);
            let content = &world.resource::<ClientContent>().0;
            let stone = content.items.id("base:stone").unwrap();
            let stone = ItemStack::fresh(stone, 1, content);
            for (x, z) in Pattern::WHOLE.voxels() {
                let point = DVec3::new(f64::from(x), 1., f64::from(z));
                let point =
                    pos.0.as_dvec3() + (point + DVec3::new(0.5, 0., 0.5)) / 16.;
                let pose = PlayerPose {
                    position: point + DVec3::new(-1.3, 0.4, 0.9),
                    yaw: 0.,
                    pitch: 0.,
                };
                let dir = (point - pose.eye()).normalize();
                let (mut input, terrain) = state.get_mut(world).unwrap();
                let hit = Pointer::target(&pose, dir, |at, out| {
                    terrain.selection_boxes(at, out)
                });
                assert_eq!(hit.map(|hit| hit.pos), Some(pos), "{x} {z}");
                input.target.update(hit, &terrain);
                let Aim::Blank { pos: at, live } = *input.target.aim else {
                    panic!("no blank under the crosshair");
                };
                assert_eq!((at, live.work), (pos, Some(blank)));
                input.player.inventory.hotbar[0] = stone;
                let voxel = input.strikable(&pose.ray(dir));
                let waste = pattern.is_waste(&voxels, (x, z));
                assert_eq!(voxel, waste.then_some((x, z)));
                // The outline covers this voxel, in world coordinates.
                let part = VoxelLayer::part((x, z)).to_aabb(pos);
                assert_eq!(part.max - part.min, DVec3::splat(0.0625));
                assert!(point.cmpge(part.min).all());
                assert!(point.cmple(part.max).all());
                // A hand without a hammerstone aims at the blank as a whole.
                input.player.inventory.hotbar[0] = None;
                assert_eq!(input.strikable(&pose.ray(dir)), None);
            }
            // The aim falls through as soon as somebody finishes or mines the blank.
            world.write_message(TerrainEvent::Edit(BlockChanged {
                pos,
                cell: BlockId::AIR.into(),
            }));
            session.0.update();
            let world = session.0.world_mut();
            let eye = pos.0.as_dvec3() + DVec3::new(0.5, 2., 0.5);
            let pose = PlayerPose {
                position: eye - DVec3::Y * PlayerPose::EYE_HEIGHT,
                yaw: 0.,
                pitch: 0.,
            };
            let (mut input, terrain) = state.get_mut(world).unwrap();
            let hit = Pointer::target(&pose, DVec3::NEG_Y, |at, out| {
                terrain.selection_boxes(at, out)
            });
            assert_eq!(hit, None);
            input.target.update(hit, &terrain);
            assert!(*input.target.aim == Aim::Other);
        }
    }

    /// From one stone to the head of a knife, on a real server and without a blow to the ground.
    #[test]
    fn a_hold_along_the_rim_makes_a_head() {
        use voxelith_server::{ChunkMap, PlayerInventory};
        let dir = tempfile::tempdir().unwrap();
        let (mut app, mut server, pos) =
            Harness::action_scene(dir.path(), None);
        app.insert_resource(TimeUpdateStrategy::ManualDuration(
            Duration::from_millis(50),
        ));
        let content = app.world().resource::<ClientContent>().0.clone();
        let item = |code: &str| content.items.id(code).unwrap();
        let stones = ItemStack::fresh(item("base:stone"), 2, &content);
        let mut players = server.world_mut().query::<&mut PlayerInventory>();
        let mut owner = players.single_mut(server.world_mut()).unwrap();
        owner.mode = GameMode::Survival;
        owner.inventory.hotbar[0] = stones;
        let mut local = app.world_mut().resource_mut::<ClientInventory>();
        local.mode = GameMode::Survival;
        local.inventory.hotbar[0] = stones;

        let mut mined = Vec::new();
        let mut step = |app: &mut App, server: &mut App, (x, z): (u8, u8)| {
            // Stand upright and look straight down on the voxel.
            let at = DVec3::new(f64::from(x) + 0.5, 8., f64::from(z) + 0.5);
            let pose = PlayerPose {
                position: pos.0.as_dvec3() + at / 16.,
                yaw: 0.,
                pitch: -std::f32::consts::FRAC_PI_2,
            };
            app.world_mut().resource_mut::<Motion>().pose = pose;
            // Both peers agree on the pose, so no correction disturbs the aim.
            let world = server.world_mut();
            *world.query::<&mut PlayerPose>().single_mut(world).unwrap() = pose;
            app.update();
            let mut targets =
                app.world_mut().resource_mut::<Messages<MiningTarget>>();
            mined.extend(targets.drain().filter_map(|target| target.0));
            server.update();
        };
        let middle = (8, 8);
        // Keep the crosshair on a voxel that every shape gives up, so that no click may leak.
        let corner = (3, 3);
        Input::mouse(&mut app, MouseButton::Right, ButtonState::Pressed);
        step(&mut app, &mut server, corner);
        Input::mouse(&mut app, MouseButton::Right, ButtonState::Released);
        for _ in 0..4 {
            step(&mut app, &mut server, corner);
        }
        // The shapes appear on their own once the stone lies on the ground.
        let screen = |app: &App| *app.world().resource::<InventoryScreen>();
        assert_eq!(screen(&app), InventoryScreen::Shapes(pos));
        let output = item("base:stone-knife-blade");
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

        let block = content.blocks.id("base:stone-blank").unwrap();
        let pattern = *content.patterns.get(block, output).unwrap();
        let live = |app: &App| app.world().resource::<Blanks>().get(pos);
        let voxels = Pattern::WHOLE;
        assert_eq!(live(&app).unwrap().work, Some(Blank { output, voxels }));
        let mut frames = 0;
        let mut strikes = 0;
        Input::mouse(&mut app, MouseButton::Left, ButtonState::Pressed);
        while let Some(blank) = live(&app) {
            let voxels = blank.work.unwrap().voxels;
            // Any waste beside the shape will do, and the rest falls with it.
            let kept = |x: u8, z: u8| {
                voxels.has(x, z) && !pattern.is_waste(&voxels, (x, z))
            };
            let next = voxels.voxels().find(|&(x, z)| {
                !kept(x, z)
                    && (kept(x - 1, z)
                        || kept(x + 1, z)
                        || kept(x, z - 1)
                        || kept(x, z + 1))
            });
            step(&mut app, &mut server, next.unwrap());
            strikes += usize::from(live(&app) != Some(blank));
            frames += 1;
            assert!(frames < 400, "stuck after {strikes} strikes");
        }
        assert!((18..=28).contains(&strikes), "{strikes}");
        // Six frames of 50 ms are one stroke of the arm.
        assert!(frames >= 6 * (strikes - 1), "{frames} frames");
        assert!(frames <= 8 * strikes, "{frames} frames");
        // The button is still down, and the aim now rests on the bare ground.
        for _ in 0..30 {
            step(&mut app, &mut server, middle);
        }
        assert_eq!(
            server.world().resource::<ChunkMap>().block(pos),
            Some(BlockId::AIR)
        );
        for inventory in [
            &players.single(server.world()).unwrap().inventory,
            &app.world().resource::<ClientInventory>().inventory,
        ] {
            let slots = &inventory.hotbar;
            assert_eq!(
                slots[0],
                ItemStack::fresh(item("base:stone"), 1, &content)
            );
            assert_eq!(slots[1], ItemStack::fresh(output, 1, &content));
        }
        Input::mouse(&mut app, MouseButton::Left, ButtonState::Released);
        step(&mut app, &mut server, middle);
        Input::mouse(&mut app, MouseButton::Left, ButtonState::Pressed);
        step(&mut app, &mut server, middle);
        // Only this last press reached for the ground.
        assert_eq!(mined, [BlockPos(pos.0 - IVec3::Y)]);
    }
}
