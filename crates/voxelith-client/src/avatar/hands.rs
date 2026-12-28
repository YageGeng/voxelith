//! The world camera owns the first-person sleeves and their projected items.
use std::f32::consts::{PI, TAU};

use bevy::{
    camera::visibility::NoFrustumCulling, mesh::MeshTag, prelude::*,
    render::batching::NoAutomaticBatching,
};
use typed_builder::TypedBuilder;

use super::{
    Avatar, AvatarInput, AvatarItems, AvatarPart, AvatarSkin, Grasp, Hand,
    HandInput, LocalAvatar, Side, pose::AvatarPose,
};
use crate::{
    ClientState, WorldCamera, items::ItemLook, view::Perspective,
    vitals::LocalVitals,
};

/// Each wrist swaps the visible item at the bottom of its own equip stroke.
#[derive(Component)]
// The world frustum may be narrower than the hand projection. Both sleeves share a
// material, but even with the off-hand visible there are at most two. Skipping
// automatic batching avoids preparing a separate multidraw set for them each frame.
#[require(NoFrustumCulling, NoAutomaticBatching)]
#[derive(TypedBuilder)]
pub(super) struct Arm {
    side: Side,
    #[builder(default)]
    item: Option<ItemLook>,
    #[builder(default)]
    remaining: f32,
    /// Where the string of the bow in the other hand is, from the palm of that hand and in
    /// the space of a right arm. Only a hand that draws needs it.
    #[builder(default)]
    nock: Vec3,
}

impl Arm {
    const EQUIP: f32 = 0.15;
    // Leave room below the lowered hand for the exposed butt of a handle.
    const REST: Vec3 = Vec3::new(0.58, -0.467, -1.115);
    // At 1080 logical pixels both shafts clear the HUD horizontally. At the
    // smallest layout the exposed ends need to clear the survival tracks vertically.
    const FULL_HEIGHT: f32 = 1080.;
    const MAX_LIFT: f32 = 0.28;

    /// Parent both arms directly to the world eye and remove their whole subtrees when hidden.
    pub(super) fn sync(
        mut commands: Commands<'_, '_>,
        (view, vitals): (Res<'_, Perspective>, Res<'_, LocalVitals>),
        (skin, body): (
            Res<'_, AvatarSkin>,
            Query<'_, '_, (&AvatarPart, &Mesh3d)>,
        ),
        input: Single<'_, '_, &AvatarInput, With<LocalAvatar>>,
        camera: Single<'_, '_, Entity, With<WorldCamera>>,
        arms: Query<'_, '_, Entity, With<Self>>,
    ) {
        if *view != Perspective::First || vitals.dead().is_some() {
            for arm in &arms {
                commands.entity(arm).despawn();
            }
            return;
        }
        if !arms.is_empty() {
            return;
        }
        // Re-enter the view with the current item even if F5 interrupted an equip.
        for side in Side::ALL {
            // The sleeve shares its mesh with the same arm of the body.
            let sleeve = body
                .iter()
                .find(|(part, _)| **part == AvatarPart::Arm(side))
                .map(|(_, mesh)| mesh.clone());
            commands.spawn((
                ChildOf(*camera),
                DespawnOnExit(ClientState::Playing),
                Self::builder()
                    .side(side)
                    .item(side.select(input.hands).item)
                    .build(),
                Visibility::Hidden,
                sleeve.unwrap_or_default(),
                MeshTag::default(),
                MeshMaterial3d(skin.hand.clone()),
            ));
        }
    }

    /// Lower the outgoing item, exchange it below the screen and raise the replacement.
    fn equip(&mut self, item: Option<ItemLook>, dt: f32) -> f32 {
        // A second selection on the way up reverses from the current height.
        // A bow that bends stays in the hand.
        let kind = |look: Option<ItemLook>| look.map(|look| look.item);
        if kind(self.item) != kind(item) && self.remaining <= Self::EQUIP * 0.5
        {
            self.remaining = Self::EQUIP - self.remaining;
        }
        self.remaining = (self.remaining - dt).max(0.);
        if self.remaining <= Self::EQUIP * 0.5 {
            self.item = item;
        }
        (PI * self.remaining / Self::EQUIP).sin().max(0.)
    }

    /// Turn a right arm inward and up by these degrees from pointing straight ahead.
    fn turned(angles: Vec2) -> Quat {
        Quat::from_rotation_y(angles.x.to_radians())
            * Quat::from_rotation_x((90. + angles.y).to_radians())
    }

    /// Hold the bow a little beside the crosshair, and bring the drawing palm to the nock.
    ///
    /// Returns the share of the way, the place of the palm, and how far the arm turns
    /// inward and up in degrees.
    fn draw(&self, raise: f32, string: bool) -> (f32, Vec3, Vec2) {
        /// The bow palm sits right of the crosshair and close enough to hide the sleeve end.
        const BOW: Vec3 = Vec3::new(0.36, -0.18, -0.98);
        /// How far the arm with the bow turns inward and up, in degrees.
        const TURN: Vec2 = Vec2::new(34., 24.);
        /// The string lies on the fingers and not in the middle of the palm.
        const FINGERS: Vec3 = Vec3::new(-0.033, -0.047, -0.018);
        let side = self.side.sign();
        if !string {
            return (raise, BOW * Vec3::new(side, 1., 1.), TURN);
        }
        // Bring the drawing arm in from the bow's outer edge so the two sleeves never cross.
        let nock = BOW + Self::turned(TURN) * self.nock + FINGERS;
        (raise, nock * Vec3::new(-side, 1., 1.), Vec2::new(-32., 14.))
    }

    /// Keep a fixed palm-to-item grip as walking, equipping and using an item overlap.
    fn pose(&self, step: f32, lower: f32, input: HandInput) -> Transform {
        let side = self.side.sign();
        // A bite takes precedence over a stroke, matching the body pose.
        let (swing, eating) = match input.grasp {
            Some(Grasp::Bite(t)) => {
                (0., (t * 6.).min(1.) * (1. + 0.07 * (t * TAU * 4.).sin()))
            },
            Some(_) => (0., 0.),
            None => ((input.swing * PI).sin().max(0.), 0.),
        };
        let mut palm = Self::REST;
        palm.x = side * (palm.x - 0.10 * swing - 0.099 * eating) + 0.028 * step;
        // Even the tallest tool head must clear the bottom edge during a moving swap.
        palm.y +=
            0.018 * step.abs() - 1.5 * lower + 0.045 * swing + 0.065 * eating;
        // Draw the wrist inward as it rolls so the shoulder stays beyond the right
        // or left edge, even at full extension on a 16:9 display.
        palm.z += 0.065 * swing + 0.16 * eating;
        if self.item.is_none() {
            palm.y += 0.057;
        }
        // Raising the wrist by itself keeps the shoulder below the screen.
        let (mut inward, mut raised) = (30_f32.to_radians(), 0.);
        let reach = match input.grasp {
            Some(Grasp::Draw { raise, pull }) => {
                Some(self.draw(raise, pull.is_some()))
            },
            Some(Grasp::Carry) => Some((
                1.,
                Vec3::new(side * 0.36, -0.42, -1.),
                Vec2::new(18., 15.),
            )),
            Some(Grasp::Guard) => Some((
                1.,
                Vec3::new(side * 0.24, -0.4, -0.95),
                Vec2::new(4., 4.),
            )),
            _ => None,
        };
        if let Some((share, goal, angles)) = reach {
            palm = palm.lerp(goal - Vec3::Y * 1.5 * lower, share);
            inward = inward.lerp(angles.x.to_radians(), share);
            raised = angles.y.to_radians() * share;
        }
        let rotation =
            Quat::from_rotation_z(side * (0.245 * swing + 0.71 * eating))
                * Quat::from_rotation_y(side * (inward + 0.16 * swing))
                * Quat::from_rotation_x(90_f32.to_radians() + raised);
        // Rotate around the palm instead of the off-screen shoulder to keep the grip solid.
        Transform::from_translation(palm - rotation * self.side.palm())
            .with_rotation(rotation)
    }
}

/// Keep first-person arm writes disjoint from the body and its six joints.
pub(super) type ViewArms<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut Arm,
        &'static mut Transform,
        &'static mut Visibility,
        &'static mut MeshTag,
    ),
    (Without<Avatar>, Without<AvatarPart>),
>;

impl AvatarItems<'_, '_> {
    /// Move the palm in camera space, sharing the body's stride, chest light and action phases.
    pub(super) fn animate_hands(
        &mut self,
        arms: &mut ViewArms<'_, '_>,
        input: &AvatarInput,
        pose: &AvatarPose,
        level: u8,
        dt: f32,
    ) {
        let step = if input.grounded && !input.flying {
            (Side::Right.select(pose.legs) * Vec3::Y).z
        } else {
            0.
        };
        // Scale both wrists together, independently of world FOV and which item is equipped.
        let lift = self.camera.logical_viewport_size().map_or(0., |size| {
            let height = size.y / self.ui_scale.0;
            let range = Arm::FULL_HEIGHT - crate::Settings::MIN_UI_SIZE.y;
            Arm::MAX_LIFT * ((Arm::FULL_HEIGHT - height) / range).clamp(0., 1.)
        });
        for (entity, mut arm, mut transform, mut visibility, mut light) in arms
        {
            let side = arm.side;
            let sample = side.select(input.hands);
            let item = sample.item;
            // Check before borrowing Arm mutably so an idle wrist stays clean in Bevy.
            let lower = if arm.item != item || arm.remaining > 0. {
                arm.equip(item, dt)
            } else {
                0.
            };
            // Parent all layers to the same unscaled, animated wrist.
            let hand = Hand {
                side,
                first_person: true,
            };
            self.items.display(entity, arm.item, level, Some(hand));
            // The left hand only comes up empty to help the right one.
            let helps =
                matches!(sample.grasp, Some(Grasp::Draw { .. } | Grasp::Carry));
            if side == Side::Left && arm.item.is_none() && !helps {
                visibility.set_if_neq(Visibility::Hidden);
                continue;
            }
            visibility.set_if_neq(Visibility::Inherited);
            light.set_if_neq(MeshTag::new(level.into()));
            if let Some(Grasp::Draw {
                pull: Some(pull), ..
            }) = sample.grasp
                && let Some(bow) = side.other().select(input.hands).item
                && let Some(nock) = self.items.nock(bow.item, pull)
            {
                arm.nock = nock;
            }
            let mut wrist = arm.pose(step, lower, sample);
            // The empty sleeve already sits higher. Keep the bottom of the equip stroke
            // fixed so even a large HUD cannot reveal the exchange below the frame.
            // The hand on a string rises together with the bow.
            let draws = matches!(sample.grasp, Some(Grasp::Draw { .. }));
            if arm.item.is_some() || draws {
                wrist.translation.y += lift * (1. - lower);
            }
            transform.set_if_neq(wrist);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        AppState, ClientContent, ClientInventory, Motion, Settings,
        SkyViewPlugin, TerrainMaterial, WorldCamera,
        avatar::{AvatarPart, AvatarSkin, Grasp, HandInput, Side},
        boot::Environment,
        render::Terrain,
        sky::SkyLayer,
        tests::Harness,
        view::Perspective,
        vitals::LocalVitals,
    };
    use bevy::{
        camera::visibility::NoFrustumCulling,
        ecs::system::RunSystemOnce,
        math::DVec3,
        mesh::MeshTag,
        prelude::*,
        render::{batching::NoAutomaticBatching, view::NoIndirectDrawing},
        time::TimeUpdateStrategy,
        ui::DefaultUiCamera,
    };
    use std::{path::Path, time::Duration};
    use voxelith_core::{
        BlockId, BlockPos, BlockRegistry, ChunkPos, DamageCause, ItemStack,
        Vitals,
    };
    use voxelith_protocol::{BlockChanged, TerrainEvent};

    impl Harness {
        /// Equip the negotiated stack through the same inventory read by the local avatar.
        pub(crate) fn equip(&mut self, code: &str) {
            let world = self.0.world_mut();
            let content = &world.resource::<ClientContent>().0;
            let item = content.items.id(code).unwrap();
            let stack = ItemStack::fresh(item, 1, content).unwrap();
            world.resource_mut::<ClientInventory>().inventory.hotbar[0] =
                Some(stack);
        }

        /// The camera's world frustum must not discard the visible right sleeve.
        pub(crate) fn view_arm(&mut self) -> Entity {
            let world = self.0.world_mut();
            let mut meshes = world.query_filtered::<(Entity, &ChildOf, &Visibility), With<Mesh3d>>();
            let mut arms = meshes.iter(world).filter(|(_, parent, visible)| {
                world.get::<WorldCamera>(parent.parent()).is_some()
                    && **visible != Visibility::Hidden
            });
            let (arm, ..) = arms
                .next()
                .expect("visible right sleeve on the world camera");
            assert!(arms.next().is_none(), "empty left hand");
            assert!(world.get::<NoFrustumCulling>(arm).is_some());
            // A camera-local sleeve is unique and must not enter the chunk batch builder.
            assert!(world.get::<NoAutomaticBatching>(arm).is_some());
            arm
        }

        /// Measure a rendered layer's actual vertices relative to its arm joint.
        fn grip_vertices(
            &self,
            layer: Entity,
        ) -> impl Iterator<Item = Vec3> + '_ {
            let mesh = Terrain::unpack(self.layer_mesh(layer));
            let grip = self.0.world().get::<Transform>(layer).unwrap();
            mesh.positions
                .into_iter()
                .map(|p| grip.transform_point(p.into()))
        }

        /// Resolve both equipped layers through the actual wrist hierarchy.
        fn paired_layers(&mut self, first: bool) -> [Entity; 2] {
            use super::Arm;
            let world = self.0.world_mut();
            let mut joints =
                world.query::<(Option<&Arm>, Option<&AvatarPart>, &Children)>();
            Side::ALL.map(|side| {
                let (_, _, children) = joints
                    .iter(world)
                    .find(|(arm, body, _)| {
                        if first {
                            arm.is_some_and(|a| a.side == side)
                        } else {
                            *body == Some(&AvatarPart::Arm(side))
                        }
                    })
                    .expect("both hands must have an item");
                assert_eq!(children.len(), 1);
                children[0]
            })
        }

        /// Measure face direction after applying the item's joint-local transform.
        fn grip_triangles(&self, child: Entity) -> Vec<(Vec3, Vec3)> {
            let points = self.grip_vertices(child).collect::<Vec<_>>();
            let indices = self
                .layer_mesh(child)
                .indices()
                .unwrap()
                .iter()
                .collect::<Vec<_>>();
            indices
                .as_chunks::<3>()
                .0
                .iter()
                .map(|triangle| {
                    let [a, b, c] = triangle.map(|i| points[i]);
                    ((a + b + c) / 3., (b - a).cross(c - a).normalize())
                })
                .collect()
        }

        /// Every projected mesh needs its own culling exemption, even after a relight.
        fn held_layers<const N: usize>(&mut self, first: bool) -> [Entity; N] {
            let arm = if first {
                self.view_arm()
            } else {
                let world = self.0.world_mut();
                world
                    .query::<(Entity, &AvatarPart)>()
                    .iter(world)
                    .find(|(_, part)| **part == AvatarPart::Arm(Side::Right))
                    .unwrap()
                    .0
            };
            let world = self.0.world();
            let layers: [Entity; N] =
                world.get::<Children>(arm).expect("held meshes")[..]
                    .try_into()
                    .unwrap();
            for layer in layers {
                assert!(world.get::<Mesh3d>(layer).is_some());
                // Only camera-local layers opt out. World items keep the usual batching path.
                assert_eq!(
                    world.get::<NoAutomaticBatching>(layer).is_some(),
                    first
                );
                assert_eq!(
                    world.get::<NoFrustumCulling>(layer).is_some(),
                    first
                );
            }
            layers
        }
    }

    /// Orbit switches and lens changes must preserve the world's GPU draw path, sky and HUD.
    #[test]
    fn world_camera_keeps_indirect_drawing() {
        let mut app = Harness::stores();
        let sky = Environment::load(
            Path::new(BlockRegistry::BUNDLED_CONTENT),
            &mut app.world_mut().resource_mut::<Assets<Image>>(),
        )
        .unwrap();
        app.insert_resource(sky).add_plugins(SkyViewPlugin);
        let Harness(mut app, _peer) = Harness::bundled_in(app, None);
        app.insert_resource(AvatarSkin::default());
        for (view, fov) in [
            (Perspective::First, 50.),
            (Perspective::Back, 70.),
            (Perspective::Front, 110.),
            (Perspective::First, 110.),
        ] {
            app.world_mut().resource_mut::<Settings>().fov = fov;
            app.insert_resource(view).update();
            let world = app.world_mut();
            let camera = world
                .query_filtered::<Entity, With<WorldCamera>>()
                .single(world)
                .unwrap();
            assert!(world.get::<NoIndirectDrawing>(camera).is_none());
            assert!(world.get::<NoFrustumCulling>(camera).is_none());
            assert_eq!(world.query::<&Camera>().iter(world).count(), 1);
            let ui = world
                .run_system_once(|ui: DefaultUiCamera<'_, '_>| ui.get())
                .unwrap();
            assert_eq!(ui, Some(camera));
            assert!(world.get::<Camera>(camera).unwrap().is_active);
            let Projection::Perspective(lens) =
                world.get::<Projection>(camera).unwrap()
            else {
                panic!("expected the world lens")
            };
            assert!((lens.fov.to_degrees() - fov).abs() < 0.001);
            assert!(matches!(
                world.get::<DistanceFog>(camera).unwrap().falloff,
                FogFalloff::Linear { .. }
            ));
            assert_eq!(
                world
                    .query_filtered::<Entity, With<SkyLayer>>()
                    .iter(world)
                    .count(),
                3
            );
        }
    }

    /// Only a live first-person session owns sleeves. Every view retains the HUD.
    #[test]
    fn hands_only_in_first_person() {
        let Harness(mut app, _peer) = Harness::new();
        app.insert_resource(AvatarSkin::default());
        for (view, dead) in [
            (Perspective::First, false),
            (Perspective::Back, false),
            (Perspective::Front, false),
            (Perspective::First, false),
            (Perspective::First, true),
            (Perspective::First, false),
        ] {
            let mut vitals = Vitals::fresh();
            vitals.dead = dead.then_some(DamageCause::Fall);
            app.world_mut().resource_mut::<LocalVitals>().meters = Some(vitals);
            app.insert_resource(view);
            app.update();
            let world = app.world_mut();
            let first = view == Perspective::First && !dead;
            let mut sleeves =
                world.query_filtered::<&ChildOf, With<super::Arm>>();
            assert_eq!(sleeves.iter(world).count(), if first { 2 } else { 0 });
            let ui = world
                .run_system_once(|ui: DefaultUiCamera<'_, '_>| ui.get())
                .unwrap()
                .unwrap();
            assert!(world.get::<WorldCamera>(ui).is_some());
            assert!(world.get::<Camera>(ui).unwrap().is_active);
        }
    }

    /// An empty selected slot shows real skin geometry with no item or off-hand.
    #[test]
    fn empty_main_hand_shows_the_arm_only() {
        let mut session = Harness::new();
        session.0.insert_resource(AvatarSkin::default()).update();
        let arm = session.view_arm();
        let world = session.0.world();
        assert!(world.get::<Children>(arm).is_none());
        let mesh = world.get::<Mesh3d>(arm).unwrap();
        assert_eq!(
            world
                .resource::<Assets<Mesh>>()
                .get(mesh)
                .unwrap()
                .count_vertices(),
            48
        );
        assert!(world.get::<Transform>(arm).unwrap().translation.x > 0.);
    }

    /// Fill and clear the actual off-hand, checking equip motion, all glass layers and both views.
    #[test]
    fn left_hand_shows_the_offhand_item() {
        use super::Arm;
        let mut session = Harness::bundled(None);
        session.equip("base:stone-axe");
        session.0.insert_resource(AvatarSkin::default()).update();
        let right = session.view_arm();
        let world = session.0.world_mut();
        let left = world
            .query::<(Entity, &Arm)>()
            .iter(world)
            .find(|(_, arm)| arm.side == Side::Left)
            .unwrap()
            .0;
        let content = &world.resource::<ClientContent>().0;
        let torch = ItemStack::fresh(
            content.items.id("base:torch").unwrap(),
            4,
            content,
        );
        let glass = ItemStack::fresh(
            content.items.id("base:glass-red").unwrap(),
            1,
            content,
        );
        let rest = *world.get::<Transform>(right).unwrap();
        assert_eq!(world.get::<Visibility>(left), Some(&Visibility::Hidden));
        world.resource_mut::<ClientInventory>().inventory.offhand = torch;
        session
            .0
            .insert_resource(TimeUpdateStrategy::ManualDuration(
                Duration::from_millis(75),
            ))
            .update();
        let world = session.0.world();
        assert_eq!(world.get::<Visibility>(left), Some(&Visibility::Inherited));
        let lowered = world.get::<Transform>(left).unwrap().translation;
        session.0.update();
        let [_, item] = session.paired_layers(true);
        session.assert_model_faces(item);
        let world = session.0.world_mut();
        let raised = world.get::<Transform>(left).unwrap().translation;
        assert!(raised.x < 0. && raised.y > lowered.y + 1.);
        assert_eq!(world.get::<Transform>(right), Some(&rest));
        world.resource_mut::<ClientInventory>().inventory.offhand = glass;
        session.0.update();
        session.0.update();
        let world = session.0.world_mut();
        let layers = world.get::<Children>(left).unwrap();
        assert_eq!(layers.len(), 2);
        // The existing cutout layer is reused when the glass filter appears.
        assert!(layers.contains(&item));
        for layer in layers.iter() {
            assert!(world.get::<NoFrustumCulling>(layer).is_some());
            assert!(
                world.get::<Transform>(layer).unwrap().scale.min_element() > 0.
            );
        }
        for view in [Perspective::Back, Perspective::Front] {
            session.0.insert_resource(view).update();
            let world = session.0.world_mut();
            let (_, layers) = world
                .query::<(&AvatarPart, &Children)>()
                .iter(world)
                .find(|(part, _)| **part == AvatarPart::Arm(Side::Left))
                .unwrap();
            assert_eq!(layers.len(), 2);
            for layer in layers.iter() {
                assert!(world.get::<NoFrustumCulling>(layer).is_none());
            }
        }
        session.0.insert_resource(Perspective::First).update();
        session
            .0
            .world_mut()
            .resource_mut::<ClientInventory>()
            .inventory
            .offhand = None;
        session.0.update();
        session.0.update();
        session.view_arm();
    }

    /// Standing still must not dirty a render input, or Bevy extracts those meshes every frame.
    #[test]
    fn idle_avatar_is_not_reextracted() {
        use super::{Arm, AvatarInput};
        // Separate local writes from propagation, and never exempt a breathing arm's assets.
        #[derive(Resource, Default)]
        struct Dirty {
            visuals: Vec<Entity>,
            local: Vec<Entity>,
            global: Vec<Entity>,
        }
        type VisualChanges = Or<(
            Changed<AvatarInput>,
            Changed<Arm>,
            Changed<Visibility>,
            Changed<Mesh3d>,
            Changed<MeshMaterial3d<TerrainMaterial>>,
        )>;
        let mut app = Harness::stores();
        app.add_plugins(TransformPlugin).insert_resource(
            TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
                1. / 60.,
            )),
        );
        let mut session = Harness::bundled_in(app, None);
        // Run actual collision on a solid floor so the idle posture breathes every frame.
        let granite = session
            .0
            .world()
            .resource::<ClientContent>()
            .0
            .blocks
            .id("base:granite")
            .unwrap();
        session.block(ChunkPos(IVec3::ZERO), granite);
        session.0.world_mut().resource_mut::<Motion>().pose.position =
            DVec3::new(3.5, 5., 5.5);
        // Exercise two live, different cached meshes and both projected wrists.
        session.equip("base:torch");
        let inventory = &mut session
            .0
            .world_mut()
            .resource_mut::<ClientInventory>()
            .inventory;
        inventory.offhand = inventory.hotbar[0].take();
        session.equip("base:stone-axe");
        session
            .0
            .insert_resource(AvatarSkin::default())
            .init_resource::<Dirty>()
            .add_systems(
                Last,
                // UI decorations do change when a count or durability label is replaced.
                |visuals: Query<
                    '_,
                    '_,
                    Entity,
                    (VisualChanges, Without<Node>),
                >,
                 local: Query<
                    '_,
                    '_,
                    Entity,
                    (Changed<Transform>, Without<Node>),
                >,
                 global: Query<
                    '_,
                    '_,
                    Entity,
                    (Changed<GlobalTransform>, Without<Node>),
                >,
                 mut dirty: ResMut<'_, Dirty>| {
                    dirty.visuals = visuals.iter().collect();
                    dirty.local = local.iter().collect();
                    dirty.global = global.iter().collect();
                },
            );
        session.light(IVec2::ZERO);
        for view in [Perspective::First, Perspective::Back] {
            session.0.insert_resource(view);
            // Let the switch, the equip and the first uploads settle.
            for _ in 0..3 {
                session.0.update();
            }
            let layers = session.paired_layers(view == Perspective::First);
            let root = session
                .0
                .world_mut()
                .query_filtered::<Entity, With<AvatarInput>>()
                .single(session.0.world())
                .unwrap();
            let world = session.0.world();
            let original_root = *world.get::<GlobalTransform>(root).unwrap();
            let uploads = world.resource::<Assets<Mesh>>().len();
            let arms = layers
                .map(|layer| world.get::<ChildOf>(layer).unwrap().parent());
            for frame in 0..5 {
                if frame == 2 {
                    // Neither a stack count nor a tool's wear changes the displayed item.
                    let mut player =
                        session.0.world_mut().resource_mut::<ClientInventory>();
                    player.inventory.offhand.as_mut().unwrap().count += 1;
                    player.inventory.hotbar[0].as_mut().unwrap().durability =
                        Some(37);
                }
                session.0.update();
                assert_eq!(
                    session.paired_layers(view == Perspective::First),
                    layers
                );
                let world = session.0.world();
                assert!(world.resource::<Motion>().grounded);
                assert!(world.resource::<Time>().delta_secs() > 0.);
                assert_eq!(world.resource::<Assets<Mesh>>().len(), uploads);
                let dirty = world.resource::<Dirty>();
                assert!(
                    dirty.visuals.is_empty(),
                    "{view:?} visuals: {:?}",
                    dirty.visuals
                );
                if view == Perspective::First {
                    assert!(dirty.local.is_empty(), "local: {:?}", dirty.local);
                    assert!(
                        dirty.global.is_empty(),
                        "global: {:?}",
                        dirty.global
                    );
                } else {
                    // Only the joints move locally. Their children inherit breathing globally.
                    assert_eq!(
                        dirty.local.len(),
                        2,
                        "local: {:?}",
                        dirty.local
                    );
                    // Bevy 0.20 assigns the non-rendered root's GlobalTransform whenever
                    // descendants move. Its value and its local change tick must stay fixed.
                    assert_eq!(
                        world.get::<GlobalTransform>(root),
                        Some(&original_root)
                    );
                    assert_eq!(
                        dirty.global.iter().filter(|&&id| id != root).count(),
                        4,
                        "global: {:?}, root: {root:?}",
                        dirty.global
                    );
                    for arm in arms {
                        assert!(matches!(
                            world.get::<AvatarPart>(arm),
                            Some(AvatarPart::Arm(_))
                        ));
                        assert!(dirty.local.contains(&arm));
                        assert!(dirty.global.contains(&arm));
                    }
                    assert!(
                        layers.iter().all(|layer| dirty.global.contains(layer))
                    );
                }
            }
        }
    }

    /// Swap a single cutout for glass, check both phases and follow the arm into both orbit views.
    #[test]
    fn held_block_uses_every_layer() {
        let mut session = Harness::bundled(None);
        session.equip("base:torch");
        session.0.insert_resource(AvatarSkin::default()).update();
        let [torch] = session.held_layers(true);
        session.equip("base:glass-red");
        session
            .0
            .insert_resource(TimeUpdateStrategy::ManualDuration(
                Duration::from_millis(150),
            ));
        session.0.update();
        session.0.update();
        for view in [Perspective::First, Perspective::Back, Perspective::Front]
        {
            session.0.insert_resource(view).update();
            let layers = session.held_layers::<2>(view == Perspective::First);
            let world = session.0.world();
            let modes = layers.map(|e| {
                let handle =
                    world.get::<MeshMaterial3d<TerrainMaterial>>(e).unwrap();
                world
                    .resource::<Assets<TerrainMaterial>>()
                    .get(&handle.0)
                    .unwrap()
                    .base
                    .alpha_mode
            });
            assert!(modes.contains(&AlphaMode::Multiply));
            assert!(modes.contains(&AlphaMode::Mask(0.5)));
            if view == Perspective::First {
                assert!(layers.contains(&torch), "reuse the cutout child");
            }
        }
        session.equip("base:planks");
        session.0.update();
        session.held_layers::<1>(false);
    }

    /// Project both actual shafts onto the HUD to catch the 4:3 off-hand cell hiding the butt.
    #[test]
    fn held_tools_clear_the_offhand_cell_and_hotbar() {
        use crate::{
            hud::Hud,
            ui::{Slot, VitalBar},
        };
        let mut session = Harness::bundled(None);
        session.equip("base:torch");
        let inventory = &mut session
            .0
            .world_mut()
            .resource_mut::<ClientInventory>()
            .inventory;
        inventory.offhand = inventory.hotbar[0].take();
        session.equip("base:stone-axe");
        session.0.insert_resource(AvatarSkin::default()).update();
        let layers = session.paired_layers(true);
        // Supply the same logical viewport and effective scale as the desktop camera.
        for (width, height) in
            [(1024, 768), (1920, 1080), (1280, 720), (880, 480)]
        {
            let size = UVec2::new(width, height);
            for scale in [1., 0.75, 1.25, 1.5, 1.75, 2.] {
                let world = session.0.world_mut();
                let mut camera =
                    world.query_filtered::<&mut Camera, With<WorldCamera>>();
                camera.single_mut(world).unwrap().computed.target_info =
                    Some(bevy::camera::RenderTargetInfo {
                        physical_size: size,
                        ..default()
                    });
                let scale = Settings::builder()
                    .ui_scale(scale)
                    .build()
                    .effective_ui_scale(size.as_vec2());
                world.resource_mut::<UiScale>().0 = scale;
                session.0.update();
                let world = session.0.world();
                let h = size.as_vec2().y / scale;
                let half_bar = Slot::span(10) / 2.;
                let offhand = Hud::OFFHAND_LEFT - half_bar;
                let focal = h * 0.5 / 35_f32.to_radians().tan();
                for layer in layers {
                    let parent = world.get::<ChildOf>(layer).unwrap().parent();
                    let arm = world.get::<Transform>(parent).unwrap();
                    for v in session.grip_vertices(layer) {
                        let p = arm.transform_point(v);
                        let x = p.x * focal / -p.z;
                        let above_bottom = h * 0.5 + p.y * focal / -p.z;
                        if (offhand..=offhand + Slot::SIZE).contains(&x) {
                            assert!(
                                above_bottom > Hud::HOTBAR_BOTTOM + Slot::SIZE,
                                "off-hand hidden at {size} {scale}: {x}, {above_bottom}"
                            );
                        }
                        if x.abs() <= half_bar {
                            assert!(
                                above_bottom
                                    > VitalBar::BOTTOM + VitalBar::HEIGHT,
                                "tool behind HUD at {size} {scale}: {x}, {above_bottom}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// Project the actual corners at 4:3, allowing a full step before reaching the edge.
    #[test]
    fn planks_fit_the_narrow_view() {
        let mut session = Harness::bundled(None);
        session.equip("base:planks");
        session.0.insert_resource(AvatarSkin::default()).update();
        let [layer] = session.held_layers(true);
        let arm = session.view_arm();
        let hand = session.0.world().get::<Transform>(arm).unwrap();
        for vertex in session.grip_vertices(layer) {
            let p = hand.transform_point(vertex);
            let half_width = -p.z * 35_f32.to_radians().tan() * 4. / 3.;
            assert!(p.x > 0. && p.x + 0.025 < half_width, "{p:?}");
        }
    }

    /// Tools and palm items must use the same simple arm mesh across real equip transitions.
    #[test]
    fn swapping_grips_keeps_the_same_block_hand() {
        let mut session = Harness::bundled(None);
        session
            .0
            .insert_resource(AvatarSkin::default())
            .insert_resource(TimeUpdateStrategy::ManualDuration(
                Duration::from_millis(150),
            ));
        let mut original = None;
        for code in
            ["base:planks", "base:stone-axe", "base:torch", "base:bolete"]
        {
            session.equip(code);
            session.0.update();
            let arm = session.view_arm();
            let mesh = session.0.world().get::<Mesh3d>(arm).unwrap();
            assert_eq!(
                original.get_or_insert_with(|| mesh.clone()),
                mesh,
                "{code}"
            );
            assert_eq!(session.layer_mesh(arm).count_vertices(), 48, "{code}");
        }
    }

    /// Thin models and small foods must touch the hand even when they fill little of the cell.
    #[test]
    fn palm_models_touch_the_hand_in_both_views() {
        let mut session = Harness::bundled(None);
        session.0.insert_resource(AvatarSkin::default());
        let unit = AvatarPart::UNIT;
        let center = Vec3::new(1., -8.5, 0.) * unit;
        let half = Vec3::new(2., 1.5, 2.) * unit;
        for code in [
            "base:loose-stones",
            "base:stone",
            "base:blueberry",
            "base:bolete",
            "base:roasted-bolete",
            "base:bow-drill",
            "base:rot",
        ] {
            session.equip(code);
            session.0.insert_resource(Perspective::First).update();
            let [layer] = session.held_layers(true);
            // All model bottoms meet the arm's -Z surface in first person.
            let bottom = session
                .grip_vertices(layer)
                .map(|p| p.z)
                .reduce(f32::max)
                .unwrap();
            assert!((bottom + 2. * unit).abs() < 1e-6, "{code} {bottom}");
            // In the orbit view at least one corner must touch the hand.
            session.0.insert_resource(Perspective::Front).update();
            let [layer] = session.held_layers(false);
            assert!(
                session
                    .grip_vertices(layer)
                    .any(|v| (v - center).abs().cmple(half).all()),
                "{code}"
            );
        }
    }

    /// The palm of the free hand lies at the string of the bow, wherever its models have it.
    #[test]
    fn drawing_hand_holds_the_string() {
        use super::{Arm, Hand};
        use crate::{interaction::UseProgress, items::HeldItems};
        let mut session = Harness::bundled(None);
        session.equip("base:simple-bow");
        session.0.insert_resource(AvatarSkin::default()).update();
        let content = &session.0.world().resource::<ClientContent>().0;
        let bow = content.items.id("base:simple-bow").unwrap();
        // The first bent model and the last one.
        for seconds in [0.4, 5.] {
            let mut using = UseProgress::drawn(&session);
            if let UseProgress::Running(_, elapsed) = &mut using {
                *elapsed = seconds;
            }
            session.0.insert_resource(using).update();
            session.0.update();
            let world = session.0.world_mut();
            let gap =
                move |held: HeldItems<'_, '_>,
                      arms: Query<'_, '_, (Entity, &Arm)>| {
                    let hand = Hand {
                        side: Side::Right,
                        first_person: true,
                    };
                    let string = held.cord(hand, bow).unwrap();
                    let mut arms = arms.iter();
                    let (arm, _) =
                        arms.find(|(_, arm)| arm.side == Side::Left).unwrap();
                    let arm = held.place(arm).unwrap();
                    string.distance(arm.transform_point(Side::Left.palm()))
                };
            let gap = world.run_system_once(gap).unwrap();
            // The fist is almost a quarter of a block wide.
            assert!(gap < 0.1, "{seconds}: {gap}");
        }
    }

    /// Nothing shrinks or grows when it falls out of a hand.
    #[test]
    fn hands_and_the_ground_show_the_same_size() {
        use voxelith_protocol::{DroppedItem, ItemPosition};
        let mut session = Harness::bundled(None);
        session
            .0
            .insert_resource(AvatarSkin::default())
            .insert_resource(TimeUpdateStrategy::ManualDuration(
                Duration::from_millis(150),
            ));
        for code in [
            "base:planks",
            "base:chest",
            "base:bread",
            "base:flower-poppy",
            "base:grain-seeds",
            "base:stone-axe",
            "base:stone-knife",
        ] {
            session.equip(code);
            let world = session.0.world_mut();
            let inventory = &world.resource::<ClientInventory>().inventory;
            let stack = inventory.hotbar[0].unwrap();
            let place = ItemPosition(DVec3::new(3.5, 5.125, 5.5));
            let drop = world.spawn((DroppedItem { stack }, place)).id();
            for view in [Perspective::First, Perspective::Back] {
                session.0.insert_resource(view).update();
                session.0.update();
                let [held] = session.held_layers(view == Perspective::First);
                let sizes = [held, drop].map(|entity| {
                    session.0.world().get::<Transform>(entity).unwrap().scale
                });
                assert_eq!(sizes[0], sizes[1], "{code} {view:?}");
            }
            session.0.world_mut().despawn(drop);
        }
    }

    /// Exercise the actual uploaded meshes in the world and hand projections.
    #[test]
    fn held_items_use_three_dimensional_models() {
        let mut session = Harness::bundled(None);
        session.0.insert_resource(AvatarSkin::default());
        for code in [
            "base:torch",
            "base:torch-out",
            "base:stone-axe",
            "base:bolete",
            "base:fire-pit",
        ] {
            session.equip(code);
            for view in
                [Perspective::First, Perspective::Back, Perspective::Front]
            {
                session.0.insert_resource(view).update();
                let [layer] = session.held_layers(view == Perspective::First);
                session.assert_model_faces(layer);
            }
        }
    }

    /// Verify the winding of the real left-hand item from inventory through both render paths.
    #[test]
    fn handles_cross_both_fists_and_mirror_outward_faces() {
        let mut session = Harness::bundled(None);
        session.0.insert_resource(AvatarSkin::default());
        // Half-pixel handles must use their shaft centre, even on asymmetric heads.
        for (code, [x, z], shaft_top) in [
            ("base:stone-axe", [7.5, 8.], 10.),
            ("base:stone-hammer", [8., 8.], 10.),
            ("base:stone-hoe", [7.5, 8.], 12.),
            ("base:stone-knife", [7.5, 8.], 6.),
            ("base:stone-pickaxe", [7.5, 8.], 11.),
            ("base:stone-shovel", [8., 8.], 9.),
            ("base:stone-spear", [7.5, 7.5], 10.),
            ("base:stick", [7.5, 8.], 7.),
            ("base:torch", [8., 8.], 10.),
            ("base:torch-out", [8., 8.], 10.),
        ] {
            session.equip(code);
            // Both wrists must be sampled by the normal local-player system.
            let inventory = &mut session
                .0
                .world_mut()
                .resource_mut::<ClientInventory>()
                .inventory;
            inventory.offhand = inventory.hotbar[0];
            let item = inventory.hotbar[0].unwrap().item;
            // The mesh of the left hand is a mirror image.
            let axis = [0., 16.]
                .map(|y| session.mesh_point(item, Vec3::new(x, y, z) / 16.));
            for view in
                [Perspective::First, Perspective::Back, Perspective::Front]
            {
                session.0.insert_resource(view).update();
                let first = view == Perspective::First;
                let [right, left] = session.paired_layers(first);
                let world = session.0.world();
                let unit = AvatarPart::UNIT;
                let half = 2. * unit;
                for (side, child) in [(1., right), (-1., left)] {
                    let grip = world.get::<Transform>(child).unwrap();
                    let [foot, tip] = axis.map(|point| {
                        grip.transform_point(point * Vec3::new(side, 1., 1.))
                    });
                    let shaft = |y: f32| foot.lerp(tip, y / 16.);
                    // The cell of the model is almost as large as a block.
                    assert!((foot.distance(tip) - 0.9).abs() < 1e-5, "{code}");
                    let palm = Vec3::new(side, -8.5, 0.) * unit;
                    // The lowest actual vertices must surround the expected centre line.
                    let points =
                        Terrain::unpack(session.layer_mesh(child)).positions;
                    let end = points
                        .iter()
                        .filter(|p| p[1].abs() < f32::EPSILON)
                        .copied()
                        .map(Vec3::from);
                    let min =
                        end.clone().reduce(Vec3::min).expect("shaft bottom");
                    let max = end.reduce(Vec3::max).unwrap();
                    let cap = grip.transform_point((min + max) * 0.5);
                    assert!(cap.abs_diff_eq(shaft(0.), 1e-4), "{code} {side}");
                    // The eye sees the hand almost a pixel further up the shaft.
                    let height = if first { 3.95 } else { 3. };
                    assert!(
                        shaft(height).abs_diff_eq(palm, 1e-5),
                        "{code} {side} {view:?}"
                    );
                    assert!(
                        shaft(0.).z > half && shaft(shaft_top).z < -half,
                        "{code} {side} {view:?}"
                    );
                    if first {
                        // Protrusion alone can leave the entire butt hidden behind the
                        // sleeve. The eye ray to its last quarter pixel must miss the wrist.
                        let arm = world.get::<ChildOf>(child).unwrap().parent();
                        let joint = world.get::<Transform>(arm).unwrap();
                        let eye = joint.rotation.inverse() * -joint.translation;
                        let tip = shaft(0.25);
                        let at_wrist =
                            tip.lerp(eye, (half - tip.z) / (eye.z - tip.z));
                        assert!(
                            side * (palm.x - at_wrist.x) > half,
                            "{code} {side} hidden butt"
                        );
                    }
                }
                // Compare real triangle centres and winding on asymmetric tools.
                let mirror = Vec3::new(-1., 1., 1.);
                let (r, l) = (
                    session.grip_triangles(right),
                    session.grip_triangles(left),
                );
                assert_eq!(r.len(), l.len());
                for ((p, n), (q, m)) in r.into_iter().zip(l) {
                    assert!(q.abs_diff_eq(p * mirror, 1e-5), "{code} {view:?}");
                    assert!(
                        m.dot(n * mirror) > 0.999,
                        "inside-out {code} {view:?}"
                    );
                }
            }
        }
    }

    /// Check real tool vertices throughout the stroke, at both extremes of a walking step.
    #[test]
    fn tools_fit_four_by_three_and_swap_out_of_sight() {
        use super::Arm;
        let mut session = Harness::bundled(None);
        session
            .0
            .insert_resource(AvatarSkin::default())
            .insert_resource(TimeUpdateStrategy::ManualDuration(
                Duration::from_millis(150),
            ));
        let tan = 35_f32.to_radians().tan();
        for code in [
            "base:stone-pickaxe",
            "base:stone-axe",
            "base:stone-shovel",
            "base:stone-knife",
            "base:stone-hoe",
            "base:stone-hammer",
            "base:stone-spear",
            "base:stick",
            "base:torch",
            "base:torch-out",
        ] {
            session.equip(code);
            session.0.update();
            let [item] = session.held_layers(true);
            let arm = session.view_arm();
            let arm = session.0.world().get::<Arm>(arm).unwrap();
            for step in [-1., 1.] {
                for phase in 0..=10 {
                    let progress = phase as f32 / 20.;
                    let input = HandInput {
                        swing: progress,
                        ..default()
                    };
                    let shown = arm.pose(step, 0., input);
                    let hidden = arm.pose(step, 1., input);
                    for v in session.grip_vertices(item) {
                        let p = shown.transform_point(v);
                        let half = -p.z * tan;
                        assert!(
                            p.y.abs() < half && p.x < half * 4. / 3.,
                            "{code} clipped {p:?}"
                        );
                        assert!(p.x > 0.02, "{code} crosses reticle {p:?}");
                        let q = hidden.transform_point(v);
                        assert!(q.y < q.z * tan, "{code} visible swap {q:?}");
                    }
                }
            }
        }
    }

    /// The sleeve must enter from the edge without exposing its shoulder during a stroke.
    #[test]
    fn moving_sleeve_keeps_its_shoulder_off_screen() {
        use super::Arm;
        let mut session = Harness::new();
        session.0.insert_resource(AvatarSkin::default()).update();
        let entity = session.view_arm();
        let arm = session.0.world().get::<Arm>(entity).unwrap();
        let vertices = Terrain::unpack(session.layer_mesh(entity)).positions;
        for i in 0..=20 {
            let t = i as f32 / 20.;
            for bite in [None, Some(t)] {
                let pose = arm.pose(
                    -1.,
                    0.,
                    HandInput {
                        swing: t,
                        grasp: bite.map(Grasp::Bite),
                        ..default()
                    },
                );
                for &v in vertices.iter().filter(|p| p[1] > 0.) {
                    let p = pose.transform_point(v.into());
                    let half = -p.z * 35_f32.to_radians().tan();
                    assert!(
                        p.x > half * 16. / 9. || p.y < -half,
                        "visible cap at {t} {bite:?}: {p:?}"
                    );
                }
            }
        }
    }

    /// Items without a model show their picture as a body in either view.
    #[test]
    fn held_picture_has_a_body() {
        let mut session = Harness::new();
        session.0.insert_resource(AvatarSkin::default());
        session.equip("base:stick");
        for view in [Perspective::First, Perspective::Back] {
            session.0.insert_resource(view).update();
            let [layer] = session.held_layers(view == Perspective::First);
            session.assert_model_faces(layer);
        }
    }

    /// A switch lowers once and settles in 150 ms, even if the stack count changes mid-motion.
    #[test]
    fn changing_item_plays_one_equip() {
        let mut session = Harness::bundled(None);
        session.equip("base:planks");
        session.0.insert_resource(AvatarSkin::default()).update();
        let arm = session.view_arm();
        session.equip("base:torch");
        session.0.update();
        let height = |app: &App| {
            app.world().get::<Transform>(arm).unwrap().translation.y
        };
        let rest = height(&session.0);
        session
            .0
            .insert_resource(TimeUpdateStrategy::ManualDuration(
                Duration::from_millis(75),
            ));
        session.0.update();
        // The new torch model must replace the planks entirely below the bottom edge.
        let [layer] = session.held_layers(true);
        session.assert_model_faces(layer);
        assert!(
            Terrain::unpack(session.layer_mesh(layer))
                .positions
                .iter()
                // A torch is five times as high as it is wide.
                .all(|p| p[0].abs() < 0.1001)
        );
        let hand = session.0.world().get::<Transform>(arm).unwrap();
        for vertex in session.grip_vertices(layer) {
            let p = hand.transform_point(vertex);
            assert!(p.y < p.z * 35_f32.to_radians().tan(), "{p:?}");
        }
        let mut player =
            session.0.world_mut().resource_mut::<ClientInventory>();
        player.inventory.hotbar[0].as_mut().unwrap().count = 2;
        for _ in 0..3 {
            session.0.update();
            assert!((height(&session.0) - rest).abs() < 0.001);
        }
        session
            .0
            .world_mut()
            .resource_mut::<ClientInventory>()
            .inventory
            .selected = 1;
        session.0.update();
        session.0.update();
        assert!(session.0.world().get_entity(layer).is_err());
        assert_eq!(session.view_arm(), arm);
    }

    /// Interrupt a 150 ms equip with F5 and verify the current item and material cache on return.
    #[test]
    fn changing_view_mid_equip_keeps_the_selected_item() {
        use bevy::render::render_resource::AsBindGroup;
        let mut session = Harness::bundled(None);
        session.equip("base:planks");
        let skin = Terrain::cutout(&mut session.0, default());
        session.0.insert_resource(skin).update();
        let previous = session.view_arm();
        let revision = |app: &App| {
            app.world()
                .resource_ref::<Assets<TerrainMaterial>>()
                .last_changed()
        };
        let initial = revision(&session.0);
        session.equip("base:glass-red");
        session
            .0
            .insert_resource(TimeUpdateStrategy::ManualDuration(
                Duration::from_millis(40),
            ))
            .update();
        session.held_layers::<1>(true);
        for view in [Perspective::Back, Perspective::Front, Perspective::First]
        {
            Harness::press_key(&mut session.0, KeyCode::F5);
            session.0.update();
            let first = view == Perspective::First;
            let layers = session.held_layers::<2>(first);
            let world = session.0.world();
            assert!(world.get_entity(previous).is_err());
            assert_eq!(*world.resource::<Perspective>(), view);
            let skin = world.resource::<AvatarSkin>();
            let materials = world.resource::<Assets<TerrainMaterial>>();
            // The sleeve now yields equal-depth pixels to the item. Both still
            // have to select the same vertex projection after every switch.
            let projection = |handle: &Handle<TerrainMaterial>| {
                materials
                    .get(handle)
                    .unwrap()
                    .extension
                    .bind_group_data()
                    .projection
                    .first_person()
            };
            for child in layers {
                let mesh = world
                    .get::<MeshMaterial3d<TerrainMaterial>>(child)
                    .unwrap();
                assert_eq!(projection(&mesh.0), first);
                assert_eq!(
                    projection(&mesh.0),
                    projection(if first { &skin.hand } else { &skin.body })
                );
            }
            assert_eq!(revision(&session.0), initial);
            Harness::release_key(&mut session.0, KeyCode::F5);
            session.0.update();
        }
    }

    /// Light changes relight both glass layers and the sleeve by their tags alone.
    #[test]
    fn held_items_follow_light() {
        let mut session = Harness::bundled(None);
        session.0.insert_resource(AvatarSkin::default());
        session.equip("base:glass-red");
        session.block(ChunkPos(IVec3::ZERO), BlockId::AIR);
        session.light(IVec2::ZERO);
        session.0.world_mut().resource_mut::<Motion>().pose.position =
            DVec3::new(3.5, 3.6, 5.5);
        session.0.update();
        let torch = session
            .0
            .world()
            .resource::<ClientContent>()
            .0
            .blocks
            .id("base:torch")
            .unwrap();
        let arm = session.view_arm();
        let [a, b] = session.held_layers(true);
        let original = [arm, a, b]
            .map(|e| session.0.world().get::<Mesh3d>(e).unwrap().clone());
        for block in [torch, BlockId::AIR] {
            session.0.world_mut().write_message(TerrainEvent::Edit(
                BlockChanged {
                    pos: BlockPos(IVec3::new(3, 4, 5)),
                    cell: block.into(),
                },
            ));
            session.0.update();
            assert_eq!(session.held_layers(true), [a, b]);
            let world = session.0.world();
            for (e, old) in [arm, a, b].into_iter().zip(&original) {
                let handle = world.get::<Mesh3d>(e).unwrap();
                assert_eq!(handle, old);
                let level = if block == torch { 0xef } else { 0x0f };
                let light = world.get::<MeshTag>(e).unwrap();
                assert_eq!(*light, MeshTag::new(level));
            }
        }
    }

    /// A disconnect can retain a world camera while the failure page takes over.
    #[test]
    fn failed_session_leaves_no_hands() {
        let Harness(mut app, _peer) = Harness::new();
        app.insert_resource(AvatarSkin::default()).update();
        let world = app.world_mut();
        assert_eq!(world.query::<&super::Arm>().iter(world).count(), 2);
        world.insert_resource(crate::Failure("test disconnect".into()));
        world
            .resource_mut::<NextState<crate::ClientState>>()
            .set(crate::ClientState::Failed);
        app.update();
        let world = app.world_mut();
        assert!(world.query::<&super::Arm>().iter(world).next().is_none());
        assert!(
            world
                .query_filtered::<&Camera, With<WorldCamera>>()
                .single(world)
                .unwrap()
                .is_active
        );
    }

    /// Leaving the session must tear down both sleeves and every held layer.
    #[test]
    fn despawned_session_leaves_no_hands() {
        let mut session = Harness::bundled(None);
        session.equip("base:glass-red");
        session.0.insert_resource(AvatarSkin::default()).update();
        let [frame, pane] = session.held_layers(true);
        let world = session.0.world_mut();
        let arms = world
            .query_filtered::<Entity, With<super::Arm>>()
            .iter(world)
            .collect::<Vec<_>>();
        assert_eq!(arms.len(), 2);
        world
            .resource_mut::<NextState<AppState>>()
            .set(AppState::MainMenu);
        session.0.update();
        let world = session.0.world_mut();
        assert!(
            arms.into_iter()
                .chain([frame, pane])
                .all(|e| world.get_entity(e).is_err())
        );
    }
}
