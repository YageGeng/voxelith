//! Anchor held geometry to the arm and its shared light to the traveller's chest.
use super::{Avatar, Side};
use crate::{
    ClientContent, ClientInventory, Motion, animals::Arms,
    interaction::UseProgress, items::Grip, render::RenderOrigin,
    vitals::LocalVitals,
};
use bevy::{prelude::*, render::storage::ShaderBuffer};
use voxelith_core::{Content, ItemDisplay, ItemId};

/// A single render-space position and emission level shared by every terrain pass.
#[derive(Resource)]
pub(crate) struct HeldLight(pub Handle<ShaderBuffer>);

impl HeldLight {
    /// Sample the same interpolated chest in every view, even while input is suspended.
    pub(super) fn update(
        light: Res<'_, Self>,
        buffers: ResMut<'_, Assets<ShaderBuffer>>,
        origin: Res<'_, RenderOrigin>,
        (motion, fixed): (Res<'_, Motion>, Res<'_, Time<Fixed>>),
        (inventory, content): (
            Res<'_, ClientInventory>,
            Res<'_, ClientContent>,
        ),
        (vitals, arms, using): (
            Res<'_, LocalVitals>,
            Res<'_, Arms>,
            Res<'_, UseProgress>,
        ),
    ) {
        // Lighting also runs without the avatar plugin, so read the same two item IDs directly.
        // What a hand has put away shines on nothing.
        let items = Side::ALL.map(|side| {
            side.item(&inventory.inventory)
                .filter(|_| arms.0.is_none() && !using.hides(side))
        });
        let level = Self::emission(items, &content.0);
        // A dark source has no position, so walking empty-handed never triggers an upload.
        let next = if level == 0 || vitals.dead().is_some() {
            Vec4::ZERO
        } else {
            let chest = motion.interpolated(&fixed).position + Avatar::CHEST;
            origin.relative(chest).extend(f32::from(level))
        };
        light.write(buffers, next);
    }

    /// Clear the persistent material binding on disconnect as well as a normal exit.
    pub(super) fn clear(
        light: Res<'_, Self>,
        buffers: ResMut<'_, Assets<ShaderBuffer>>,
    ) {
        light.write(buffers, Vec4::ZERO);
    }

    /// Compare the actual render-space row before requesting a tracked mutable asset.
    fn write(&self, mut buffers: ResMut<'_, Assets<ShaderBuffer>>, next: Vec4) {
        let current = buffers.get(&self.0).expect("installed held light");
        if current.cast_slice::<Vec4>() != Some(&[next]) {
            // Keep the allocation and all material bind groups stable during motion.
            buffers
                .get_mut(&self.0)
                .expect("installed held light")
                .cast_slice_mut::<Vec4>()
                .expect("CPU held light")
                .copy_from_slice(&[next]);
        }
    }

    /// Resolve the brighter block item independently of icon overrides and hand order.
    fn emission(items: [Option<ItemId>; 2], content: &Content) -> u8 {
        items
            .into_iter()
            .flatten()
            .filter_map(|id| content.items.def(id)?.block)
            .filter_map(|id| content.blocks.def(id))
            .map(|block| block.light_emission)
            .max()
            .unwrap_or_default()
    }
}

/// A fixed joint and projection, independent of the currently equipped item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Hand {
    pub side: Side,
    pub first_person: bool,
}

/// Offsets and angles live in arm space so every motion carries the item with the wrist.
#[derive(Clone, Copy)]
struct Placement {
    offset: Vec3,
    angles: Vec3,
}

impl Side {
    /// Anchor every grip to the same point near the end of the block-shaped arm.
    pub(crate) fn palm(self) -> Vec3 {
        Vec3::new(self.sign(), -8.5, 0.) * super::AvatarPart::UNIT
    }
}

impl Hand {
    /// The shader shows hands with this vertical field of view, whatever the world has.
    pub(crate) const LENS: f32 = 70_f32.to_radians();
    const FIRST_PALM: Placement = Placement {
        // The bottom of the model meets the arm's -Z face.
        offset: Vec3::new(-0.01, -0.025, -2. * super::AvatarPart::UNIT),
        angles: Vec3::new(-90., -10., 0.),
    };
    const FIRST_HANDLE: Placement = Placement {
        offset: Vec3::ZERO,
        angles: Vec3::new(-98., -3., 0.),
    };
    // Keep bottom-only geometry beside the hand and clear of the torso.
    const THIRD_PALM: Placement = Placement {
        offset: Vec3::new(0.174, -0.064, -0.073),
        angles: Vec3::new(-12., -27., 0.),
    };
    const THIRD_HANDLE: Placement = Placement {
        offset: Vec3::ZERO,
        angles: Vec3::new(-77., -16., -40.),
    };
    // Place the wooden handle on the inner-front edge of the fist and turn the bow plane
    // toward the camera so the limbs, thin V-string and arrow stay clear of the forearm.
    const FIRST_BOW: Placement = Placement {
        offset: Vec3::new(-0.09, -0.09, -0.10),
        angles: Vec3::new(-114., 22., 12.),
    };
    const THIRD_BOW: Placement = Placement {
        offset: Vec3::ZERO,
        angles: Vec3::new(-90., 0., 0.),
    };

    // Hold a shaft this much higher in first person to show its butt below the hand. A whole
    // pixel of a tool would let the short handle of the knife end inside it.
    const RAISE: f32 = 0.95 / 16. * ItemDisplay::TOOL;

    /// Find the point that the world camera shows where a hand shows this one.
    ///
    /// Both lie in the space of the camera and at the same depth.
    pub(crate) fn in_world(point: Vec3, fov: f32) -> Vec3 {
        let widening = (fov * 0.5).tan() / (Self::LENS * 0.5).tan();
        point * Vec3::new(widening, widening, 1.)
    }

    /// Rotate about the actual shaft centre or place a bottom-aligned model on the palm.
    ///
    /// `size` holds the factors that turn a mesh of one unit into blocks.
    pub(crate) fn grip(
        self,
        grip: Grip,
        anchor: Vec3,
        size: Vec3,
    ) -> Transform {
        let mut raise = 0.;
        let placement = match (self.first_person, grip) {
            (true, Grip::Palm) => Self::FIRST_PALM,
            (true, Grip::Handle) => {
                raise = Self::RAISE;
                Self::FIRST_HANDLE
            },
            (true, Grip::Bow) => Self::FIRST_BOW,
            (false, Grip::Palm) => Self::THIRD_PALM,
            (false, Grip::Handle) => Self::THIRD_HANDLE,
            (false, Grip::Bow) => Self::THIRD_BOW,
        };
        // The cached left mesh is already reflected and wound outwards. Reflect its
        // local anchor and conjugate the rotation, keeping the transform scale positive.
        let sign = self.side.sign();
        let mirror = self.side.mirror();
        let angles = placement.angles * Vec3::new(1., sign, sign);
        let rotation = Quat::from_euler(
            EulerRot::XYZ,
            angles.x.to_radians(),
            angles.y.to_radians(),
            angles.z.to_radians(),
        );
        let anchor = anchor * mirror * size + Vec3::Y * raise;
        Transform::from_translation(
            self.side.palm() + placement.offset * mirror - rotation * anchor,
        )
        .with_rotation(rotation)
        .with_scale(size)
    }
}

#[cfg(test)]
mod tests {
    use super::HeldLight;
    use crate::{
        AppState, ClientInventory, ClientState, InventoryScreen, MenuScreen,
        Motion, Paused, TerrainMaterial, avatar::AvatarSkin,
        render::RenderOrigin, tests::Harness, view::Perspective,
        vitals::LocalVitals,
    };
    use bevy::{
        math::DVec3, prelude::*, render::storage::ShaderBuffer,
        time::TimeUpdateStrategy,
    };
    use std::fs;
    use voxelith_core::{BlockId, BlockPos, DamageCause, Vitals};

    /// Whatever the world lens is, a point of a hand and its place in the world meet on the
    /// screen.
    #[test]
    fn hands_and_the_world_meet_on_the_screen() {
        use super::Hand;
        // Both axes share one focal length.
        let screen = |point: Vec3, fov: f32| {
            point.truncate() / -point.z / (fov * 0.5).tan()
        };
        let tip = Vec3::new(0.33, 0.235, -1.25);
        for degrees in [50_f32, 70., 90., 110.] {
            let fov = degrees.to_radians();
            let place = Hand::in_world(tip, fov);
            assert_eq!(place.z, tip.z);
            let gap = screen(place, fov) - screen(tip, Hand::LENS);
            assert!(gap.length() < 1e-6, "{degrees}: {gap}");
        }
    }

    impl Harness {
        /// Start a real two-handed session before its first presentation tick.
        fn with_held_light() -> Self {
            let mut session = Self::bundled(None);
            session.equip("base:torch");
            let inventory = &mut session
                .0
                .world_mut()
                .resource_mut::<ClientInventory>()
                .inventory;
            inventory.offhand = inventory.hotbar[0].take();
            session.equip("base:stone-pickaxe");
            session.0.insert_resource(AvatarSkin::default()).update();
            session
        }

        /// Read the exact single row that a render extraction would upload.
        fn held_light(&self) -> Vec4 {
            let world = self.0.world();
            let buffer = world
                .resource::<Assets<ShaderBuffer>>()
                .get(&world.resource::<HeldLight>().0)
                .unwrap();
            let [row] = buffer.cast_slice::<Vec4>().unwrap() else {
                panic!("expected one held light row");
            };
            *row
        }
    }

    /// Neither hand has priority, and two torches never add their levels together.
    #[test]
    fn held_light_takes_the_brighter_hand() {
        // The shipped pack has only one luminous block item. Exercise two other emitters
        // so choosing a hand by priority or special-casing the torch cannot pass.
        let root = tempfile::tempdir().unwrap();
        let pack = root.path().join("test");
        fs::create_dir_all(pack.join("blocks")).unwrap();
        fs::create_dir(pack.join("textures")).unwrap();
        fs::write(pack.join("pack.json"), r#"{"id":"test"}"#).unwrap();
        image::RgbaImage::new(2, 2)
            .save(pack.join("textures/lamp.png"))
            .unwrap();
        for (code, level) in [("dim", 4), ("bright", 11)] {
            let block = serde_json::json!({
                "code": code, "solid": true, "textures": {"all": "lamp"},
                "light_emission": level,
            });
            fs::write(
                pack.join(format!("blocks/{code}.json")),
                block.to_string(),
            )
            .unwrap();
        }
        let content = voxelith_core::Content::load(root.path()).unwrap();
        let dim = content.items.id("test:dim");
        let bright = content.items.id("test:bright");
        for (right, left, expected) in
            [(dim, bright, 11), (bright, dim, 11), (dim, dim, 4)]
        {
            assert_eq!(HeldLight::emission([right, left], &content), expected);
        }
    }

    /// Nobody shines with a torch that both arms or a string have put away.
    #[test]
    fn hidden_torches_give_no_light() {
        use crate::{animals::Arms, interaction::UseProgress};
        use voxelith_core::Sex;
        use voxelith_protocol::{AnimalLook, Carrying};
        let mut session = Harness::with_held_light();
        let look = AnimalLook {
            species: "base:rabbit".into(),
            sex: Sex::Male,
            grown: true,
        };
        let load = Arms(Some(Carrying { look, seconds: 9 }));
        for (arms, drawing, expected) in [
            (load, false, 0.),
            (Arms::default(), true, 0.),
            (Arms::default(), false, 14.),
        ] {
            session.0.insert_resource(arms);
            let using = if drawing {
                UseProgress::drawn(&session)
            } else {
                UseProgress::Idle
            };
            session.0.insert_resource(using);
            session.0.update();
            assert_eq!(session.held_light().w, expected, "{drawing}");
        }
    }

    /// Selection follows the real hotbar and ignores unselected torches.
    #[test]
    fn held_light_follows_hotbar_selection() {
        let mut session = Harness::with_held_light();
        assert_eq!(session.held_light().w, 14.);
        session.equip("base:torch");
        session.0.update();
        assert_eq!(session.held_light().w, 14.);
        let inventory = &mut session
            .0
            .world_mut()
            .resource_mut::<ClientInventory>()
            .inventory;
        inventory.hotbar[3] = inventory.offhand.take();
        for (slot, expected) in [(3, 14.), (1, 0.), (0, 14.)] {
            session
                .0
                .world_mut()
                .resource_mut::<ClientInventory>()
                .inventory
                .selected = slot;
            session.0.update();
            assert_eq!(session.held_light().w, expected);
        }
    }

    /// A light attached to the latest fixed pose would lead the body between physics ticks.
    #[test]
    fn held_light_interpolates_with_the_camera() {
        let mut session = Harness::with_held_light();
        let start = Harness::pose().position;
        let chunk = BlockPos::from(start).chunk();
        // Load the air column so a real gravity step can move the traveller.
        session.block(chunk, BlockId::AIR);
        session.0.update();
        let tick = session.0.world().resource::<Time<Fixed>>().timestep();
        session
            .0
            .insert_resource(TimeUpdateStrategy::ManualDuration(
                tick + tick / 2,
            ))
            .update();
        let end = session.0.world().resource::<Motion>().pose.position;
        assert!(end.y < start.y);
        let chest = start.lerp(end, 0.5) + DVec3::Y * 1.2;
        assert!(
            session
                .held_light()
                .abs_diff_eq(chest.as_vec3().extend(14.), 1e-6)
        );
        // Pausing between ticks must not replay the last interval each time
        // the fixed clock wraps. Check both sides of that wrap, then resume.
        session
            .0
            .world_mut()
            .resource_mut::<NextState<MenuScreen>>()
            .set(MenuScreen::Pause);
        session
            .0
            .insert_resource(TimeUpdateStrategy::ManualDuration(tick / 4))
            .update();
        let frozen = session.held_light();
        assert_eq!(frozen.w, 14.);
        for _ in 0..5 {
            session.0.update();
            assert!(session.0.world().resource::<Paused>().0);
            assert_eq!(session.held_light(), frozen);
        }
        session
            .0
            .world_mut()
            .resource_mut::<NextState<MenuScreen>>()
            .set(MenuScreen::None);
        session
            .0
            .insert_resource(TimeUpdateStrategy::ManualDuration(tick * 2))
            .update();
        assert!(session.held_light().y < frozen.y);
    }

    /// Recenter the real world before narrowing the interpolated chest to render precision.
    #[test]
    fn held_light_follows_origin_shifts() {
        let mut session = Harness::with_held_light();
        let position = DVec3::new(29_000_000.125, 160., -28_999_999.25);
        session.0.world_mut().resource_mut::<Motion>().pose.position = position;
        session.0.update();
        assert_eq!(
            session.0.world().resource::<RenderOrigin>().0,
            IVec3::new(29_000_000, 161, -29_000_000)
        );
        assert!(
            session
                .held_light()
                .abs_diff_eq(Vec4::new(0.125, 0.2, 0.75, 14.), 1e-6)
        );
        // Shift just the coordinate frame with the player otherwise completely idle.
        session.0.world_mut().resource_mut::<RenderOrigin>().0.x -= 32;
        session.0.update();
        assert!(
            session
                .held_light()
                .abs_diff_eq(Vec4::new(32.125, 0.2, 0.75, 14.), 1e-6)
        );
    }

    /// Count real extraction events, including a positive control for moving the light.
    #[test]
    fn held_light_is_idle_when_unchanged() {
        let mut session = Harness::with_held_light();
        assert_eq!(session.held_light().w, 14.);
        let world = session.0.world_mut();
        let light = world.resource::<HeldLight>().0.id();
        world
            .resource_mut::<Messages<AssetEvent<TerrainMaterial>>>()
            .clear();
        world
            .resource_mut::<Messages<AssetEvent<ShaderBuffer>>>()
            .clear();
        for (frame, changes) in [0, 0, 1, 0, 1, 0].into_iter().enumerate() {
            let world = session.0.world_mut();
            match frame {
                1 => {
                    world
                        .resource_mut::<ClientInventory>()
                        .inventory
                        .offhand
                        .as_mut()
                        .unwrap()
                        .count += 1
                },
                2 | 5 => {
                    world.resource_mut::<Motion>().pose.position.x += 0.125
                },
                4 => {
                    world.resource_mut::<ClientInventory>().inventory.offhand =
                        None
                },
                _ => {},
            }
            session.0.update();
            let world = session.0.world_mut();
            assert!(
                world
                    .resource::<Messages<AssetEvent<TerrainMaterial>>>()
                    .is_empty()
            );
            // Sky flicker can legitimately update a different buffer in this frame.
            let uploads = world
                .resource_mut::<Messages<AssetEvent<ShaderBuffer>>>()
                .drain()
                .filter(|event| event.is_modified(light))
                .count();
            assert_eq!(uploads, changes, "frame {frame}");
        }
        assert_eq!(session.held_light(), Vec4::ZERO);
    }

    /// A screen or camera switch must neither hide nor relocate the player's light.
    #[test]
    fn held_light_survives_screens() {
        let mut session = Harness::with_held_light();
        let expected = session.held_light();
        assert_eq!(expected.w, 14.);
        let app = &mut session.0;
        Harness::press_key(app, KeyCode::KeyE);
        app.update();
        Harness::release_key(app, KeyCode::KeyE);
        assert_eq!(
            *app.world().resource::<InventoryScreen>(),
            InventoryScreen::Backpack
        );
        assert_eq!(session.held_light(), expected);
        let chest = session.chest_view("base:chest", 1);
        session
            .0
            .world_mut()
            .resource_mut::<ClientInventory>()
            .chest = chest;
        for view in [Perspective::Back, Perspective::Front, Perspective::First]
        {
            session.0.insert_resource(view).update();
            let screen = session.0.world().resource::<InventoryScreen>();
            assert_eq!(*screen, InventoryScreen::Chest);
            assert_eq!(session.held_light(), expected);
        }
        session
            .0
            .world_mut()
            .resource_mut::<ClientInventory>()
            .chest = None;
        session.0.update();
        session
            .0
            .world_mut()
            .resource_mut::<NextState<MenuScreen>>()
            .set(MenuScreen::Pause);
        session.0.update();
        assert!(session.0.world().resource::<Paused>().0);
        assert_eq!(session.held_light(), expected);
        // Swapping away and back while paused catches a stale, input-gated update.
        let mut inventory =
            session.0.world_mut().resource_mut::<ClientInventory>();
        let torch = inventory.inventory.offhand.take();
        session.0.update();
        assert_eq!(session.held_light(), Vec4::ZERO);
        session
            .0
            .world_mut()
            .resource_mut::<ClientInventory>()
            .inventory
            .offhand = torch;
        session.0.update();
        assert_eq!(session.held_light(), expected);
    }

    /// Both a spent torch and a non-block tool must extinguish an existing light.
    #[test]
    fn unlit_torch_gives_no_light() {
        let mut session = Harness::with_held_light();
        assert_eq!(session.held_light().w, 14.);
        session
            .0
            .world_mut()
            .resource_mut::<ClientInventory>()
            .inventory
            .offhand = None;
        session.equip("base:torch-out");
        session.0.update();
        assert_eq!(session.held_light(), Vec4::ZERO);
        session.equip("base:torch");
        session.0.update();
        assert_eq!(session.held_light().w, 14.);
        session.equip("base:stone-axe");
        session.0.update();
        assert_eq!(session.held_light(), Vec4::ZERO);
    }

    /// The app keeps materials across sessions, even when a disconnect leaves the camera alive.
    #[test]
    fn held_light_clears_on_death_and_session_exit() {
        for disconnect in [false, true] {
            let mut session = Harness::with_held_light();
            let expected = session.held_light();
            assert_eq!(expected.w, 14.);
            let mut dead = Vitals::fresh();
            dead.dead = Some(DamageCause::Fall);
            session.0.world_mut().resource_mut::<LocalVitals>().meters =
                Some(dead);
            session.0.update();
            assert_eq!(session.held_light(), Vec4::ZERO);
            session.0.world_mut().resource_mut::<LocalVitals>().meters =
                Some(Vitals::fresh());
            session.0.update();
            assert_eq!(session.held_light(), expected);
            let world = session.0.world_mut();
            if disconnect {
                world.insert_resource(crate::Failure("test disconnect".into()));
                world
                    .resource_mut::<NextState<ClientState>>()
                    .set(ClientState::Failed);
            } else {
                world
                    .resource_mut::<NextState<AppState>>()
                    .set(AppState::MainMenu);
            }
            session.0.update();
            assert_eq!(session.held_light(), Vec4::ZERO);
        }
    }
}
