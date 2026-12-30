//! Drive the traveller from a plain per-frame sample of what the player does.
// Render camera-local arms separately from the joints of the body.
mod hands;
mod held;
// The figures of others, who trade with players.
mod keeper;
mod motion;
mod pose;
mod traveler;
mod wardrobe;

use bevy::{ecs::system::SystemParam, math::DVec3, mesh::MeshTag, prelude::*};
use voxelith_core::{BlockPos, HeldSlot, Inventory, ItemId, ItemStack};
use voxelith_protocol::Posture;

use crate::{
    ClientLight, ClientSet, ClientState, Motion, Paused, TerrainMaterial,
    interaction::{HandActions, Swing},
    items::ItemRenderer,
    render::{RenderOrigin, Terrain},
    ui::Shown,
    view::{CameraView, WorldCamera},
    vitals::LocalVitals,
};
use hands::{Arm, Trail, ViewArms};
// Terrain installation owns the buffer shared by the traveller and the world.
pub(crate) use held::{Hand, HeldLight};
pub(crate) use keeper::KeeperPlugin;
use pose::{AvatarInput, Gait};
pub(crate) use pose::{Grasp, HandInput, Tackling};
use traveler::Traveler;
pub(crate) use wardrobe::{AvatarSkin, Wardrobe};

/// Share one side across input, rig joints, mirrored meshes and hand animation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Side {
    Right,
    Left,
}

impl From<HeldSlot> for Side {
    /// A delayed action still animates the hand named by its request.
    fn from(slot: HeldSlot) -> Self {
        match slot {
            // The basket comes off the back into the main hand.
            HeldSlot::Hotbar(_) | HeldSlot::Basket => Self::Right,
            HeldSlot::Offhand => Self::Left,
        }
    }
}

impl Side {
    pub(crate) const ALL: [Self; 2] = [Self::Right, Self::Left];

    /// Name the hand on the other side.
    pub(crate) fn other(self) -> Self {
        match self {
            Self::Right => Self::Left,
            Self::Left => Self::Right,
        }
    }

    /// Mirror local X coordinates and rotations around the travel direction.
    fn sign(self) -> f32 {
        match self {
            Self::Right => 1.,
            Self::Left => -1.,
        }
    }

    /// Reflect a point of the right side to this one.
    pub(crate) fn mirror(self) -> Vec3 {
        Vec3::new(self.sign(), 1., 1.)
    }

    /// Count, durability and age do not affect the mesh, equip animation or emitted light.
    pub(crate) fn item(self, inventory: &Inventory) -> Option<ItemId> {
        self.stack(inventory).map(|stack| stack.item)
    }

    /// Look at the stack in this hand, for whatever shows its state.
    pub(crate) fn stack(self, inventory: &Inventory) -> Option<&ItemStack> {
        inventory.held(self.slot(inventory))
    }

    /// Name the slot that this hand holds.
    pub(crate) fn slot(self, inventory: &Inventory) -> HeldSlot {
        match self {
            Self::Right => inventory.main_hand(),
            Self::Left => HeldSlot::Offhand,
        }
    }

    /// Name the part of the traveller on this side.
    fn part(self, name: &str) -> String {
        let end = match self {
            Self::Right => "r",
            Self::Left => "l",
        };
        format!("{name}_{end}")
    }

    /// Select a value or a mutable reference in the same order as Side::ALL.
    pub(crate) fn select<T>(self, [right, left]: [T; 2]) -> T {
        match self {
            Self::Right => right,
            Self::Left => left,
        }
    }
}

/// Everything that hangs from a hand waits until this has moved all joints.
#[derive(SystemSet, Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct AvatarSet;

pub(crate) struct AvatarPlugin;

impl Plugin for AvatarPlugin {
    /// Only windowed boot installs a skin; protocol-only clients need no presentation assets.
    fn build(&self, app: &mut App) {
        // Keep the original world camera's culling and GPU batching in all perspectives.
        app.add_systems(
            OnEnter(ClientState::Playing),
            Avatar::spawn.run_if(resource_exists::<AvatarSkin>),
        )
        // Light follows the predicted inventory even if no traveller skin is installed.
        .add_systems(Update, HeldLight::update.in_set(ClientSet::Present))
        .add_systems(OnExit(ClientState::Playing), HeldLight::clear)
        .add_systems(
            Update,
            // Attach the sleeves before applying this frame's arm transforms.
            (
                AvatarSkin::dress,
                LocalAvatar::sample,
                Arm::sync,
                Avatar::animate.in_set(AvatarSet),
            )
                .chain()
                // Use the collision-adjusted eye before deciding whether the head fits.
                .after(WorldCamera::follow)
                .after(ClientLight::update)
                .in_set(ClientSet::Present)
                .run_if(resource_exists::<AvatarSkin>),
        );
    }
}

/// Local action timing stays on this session's entity, outside the reusable pose.
#[derive(Component, Default)]
pub(crate) struct LocalAvatar {
    swing: Swing,
}

/// The arms before the eye of the local player, which are thicker than those of the body.
/// Nobody sees those of anybody else.
#[derive(Component)]
struct Sleeves([Mesh3d; 2]);

/// Each traveller owns its motion history.
#[derive(Component)]
pub(crate) struct Avatar {
    gait: Gait,
    /// The entity of every joint, in the order of the skeleton.
    joints: Vec<Entity>,
}

/// One rigid part of the traveller.
#[derive(Component)]
pub(crate) struct Joint;

/// The time that hands and joints go by.
#[derive(SystemParam)]
struct Clock<'w> {
    time: Res<'w, Time>,
    paused: Res<'w, Paused>,
}

impl Clock<'_> {
    /// Tell how long the last frame was. A pause holds every action where it is, as it holds
    /// the world.
    fn seconds(&self) -> f32 {
        if self.paused.0 {
            0.
        } else {
            self.time.delta_secs()
        }
    }
}

/// Whatever lights the body and the hands and shows what they hold.
#[derive(SystemParam)]
struct AvatarItems<'w, 's> {
    light: Res<'w, ClientLight>,
    trail: Local<'s, Trail>,
    items: ItemRenderer<'w, 's>,
}

impl LocalAvatar {
    /// Sample only the local player here, after inventory prediction and pointer cancellation.
    fn sample(
        local: Single<'_, '_, (&mut Self, &mut AvatarInput, &mut Visibility)>,
        motion: Res<'_, Motion>,
        (fixed, clock): (Res<'_, Time<Fixed>>, Clock<'_>),
        camera: Single<'_, '_, (&CameraView, &Projection)>,
        (vitals, skin): (Res<'_, LocalVitals>, Res<'_, AvatarSkin>),
        mut actions: HandActions<'_, '_>,
    ) {
        let (mut local, mut input, mut visible) = local.into_inner();
        let pose = motion.interpolated(&fixed);
        // An unchanged pair of item IDs needs no new input tick when stacks age or shrink.
        let sample = AvatarInput::builder()
            .position(pose.position)
            .yaw(pose.yaw)
            .pitch(pose.pitch)
            .grounded(motion.grounded)
            .flying(motion.is_flying())
            .posture(motion.pose.posture)
            .wet(motion.is_wet())
            .climbing(motion.is_climbing())
            .hands(actions.sample(&mut local.swing, clock.seconds()))
            .build();
        input.set_if_neq(sample);
        // First person has zero separation. A wall can also leave so little room
        // that the near face of the head fills the entire vertical field of view.
        let (view, projection) = camera.into_inner();
        let radius = skin.wardrobe.traveler.head;
        let gap = view.away as f32 - radius;
        let fits = gap > 0.
            && matches!(projection, Projection::Perspective(lens)
            if gap * (0.5 * lens.fov).tan() > radius);
        visible.set_if_neq(Visibility::shown(fits && vitals.dead().is_none()));
    }
}

/// Where every part of a body is and how bright.
type Joints<'w, 's> = Query<
    'w,
    's,
    (&'static mut Transform, &'static mut MeshTag),
    (With<Joint>, Without<Avatar>),
>;

/// Root pose, stable joints and local ownership for one traveller.
type Avatars<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Avatar,
        &'static AvatarInput,
        &'static Visibility,
        &'static mut Transform,
        Has<LocalAvatar>,
    ),
>;

impl Avatar {
    // Align the movable source with the cell sampled for baked body and sleeve light.
    const CHEST: f64 = 1.2;

    /// Find the middle of a body with its feet here, which light falls on and comes from. The
    /// roof of a low gap is no place for that.
    pub(crate) fn chest(feet: DVec3, posture: Posture) -> DVec3 {
        let height = match posture {
            Posture::Swimming => posture.eye_height(),
            _ => Self::CHEST,
        };
        feet + DVec3::Y * height
    }

    /// Keep all joints stable so attached objects inherit their rotation.
    fn spawn(
        mut commands: Commands<'_, '_>,
        skin: Res<'_, AvatarSkin>,
        motion: Res<'_, Motion>,
        mut meshes: ResMut<'_, Assets<Mesh>>,
    ) {
        let input = AvatarInput::builder()
            .position(motion.pose.position)
            .yaw(motion.pose.yaw)
            .grounded(motion.grounded)
            .build();
        let traveler = &skin.wardrobe.traveler;
        let sleeves = Side::ALL.map(|side| {
            Mesh3d(meshes.add(Terrain::mesh(traveler.sleeve(side))))
        });
        let own = (LocalAvatar::default(), Sleeves(sleeves));
        let mut root = commands.spawn((own, Visibility::Hidden));
        let parts = traveler.upload(&mut meshes);
        Self::assemble(&mut root, traveler, (&parts, &skin.body), input);
    }

    /// Hang all parts of a figure from its root, in the look of this sheet.
    fn assemble(
        root: &mut EntityCommands<'_>,
        traveler: &Traveler,
        (meshes, look): (&[Handle<Mesh>], &Handle<TerrainMaterial>),
        input: AvatarInput,
    ) {
        let own = root.id();
        let mut commands = root.commands();
        let mut joints: Vec<Entity> = Vec::new();
        for (part, mesh) in traveler.skeleton.parts.iter().zip(meshes) {
            // Every parent comes before its parts.
            let above = part.parent.and_then(|i| joints.get(i).copied());
            let joint = commands.spawn((
                Joint,
                ChildOf(above.unwrap_or(own)),
                Transform::default(),
                Mesh3d(mesh.clone()),
                MeshTag::default(),
                MeshMaterial3d(look.clone()),
            ));
            joints.push(joint.id());
        }
        root.insert((
            DespawnOnExit(crate::AppState::Session),
            Self {
                gait: Gait::from(&input),
                joints,
            },
            input,
            Transform::default(),
        ));
    }

    /// Apply joint rotations every visible frame, and light the body by its tags.
    fn animate(
        clock: Clock<'_>,
        (origin, skin): (Res<'_, RenderOrigin>, Res<'_, AvatarSkin>),
        mut visuals: AvatarItems<'_, '_>,
        mut hands: ViewArms<'_, '_>,
        mut avatars: Avatars<'_, '_>,
        mut parts: Joints<'_, '_>,
    ) {
        let traveler = &skin.wardrobe.traveler;
        let dt = clock.seconds();
        for (mut avatar, input, visible, mut transform, local) in &mut avatars {
            // Keep stride continuity through perspective switches.
            let bearing = avatar.gait.advance(input, traveler, dt);
            if *visible == Visibility::Hidden {
                avatar.gait.playback.hide();
            }
            // Do not sample lighting for a dead traveller or a hidden body at a wall.
            if *visible == Visibility::Hidden && (!local || hands.is_empty()) {
                continue;
            }
            let level = visuals.light.sample(BlockPos::from(Self::chest(
                input.position,
                input.posture,
            )));
            if *visible == Visibility::Hidden {
                let bob = bearing.bob;
                visuals.animate_hands(&mut hands, input, bob, level, dt);
                continue;
            }
            transform.set_if_neq(
                Transform::from_translation(origin.relative(input.position))
                    .with_rotation(Quat::from_rotation_y(bearing.body_yaw)),
            );
            let pose = avatar.gait.playback.pose(
                &traveler.motions,
                &traveler.skeleton,
                bearing.look,
            );
            for (&entity, place) in avatar.joints.iter().zip(pose) {
                let Ok((mut joint, mut light)) = parts.get_mut(entity) else {
                    continue;
                };
                joint.set_if_neq(place);
                light.set_if_neq(MeshTag::new(level.into()));
            }
            for side in Side::ALL {
                let hand = side.select(traveler.hands);
                let Some(&hand) = avatar.joints.get(hand) else {
                    continue;
                };
                // Held meshes inherit the turns of all joints of the arm.
                visuals.items.display(
                    hand,
                    side.select(input.hands).item,
                    level,
                    Some(Hand {
                        side,
                        first_person: false,
                    }),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{tests::Harness, view::Perspective, vitals::LocalVitals};
    use bevy::time::TimeUpdateStrategy;
    use std::time::Duration;
    use voxelith_core::ColumnPos;
    use voxelith_core::{BlockPos, DamageCause, HeldSlot, Vitals};
    use voxelith_protocol::PlaceBlock;

    impl Harness {
        /// Find a joint of the only traveller by the name of its part.
        pub(super) fn joint(&mut self, name: &str) -> Entity {
            let world = self.0.world_mut();
            let traveler = &world.resource::<AvatarSkin>().wardrobe.traveler;
            let place = traveler.skeleton.place(name).unwrap();
            world.query::<&Avatar>().single(world).unwrap().joints[place]
        }
    }

    /// Keep every joint through view changes and hide the root on death.
    #[test]
    fn avatar_follows_view_and_death() {
        let Harness(mut app, _peer) = Harness::new();
        app.insert_resource(Harness::skin());
        app.update();
        let world = app.world_mut();
        let (root, avatar, visible) = world
            .query::<(Entity, &Avatar, &Visibility)>()
            .single(world)
            .unwrap();
        assert_eq!(*visible, Visibility::Hidden);
        let joints = avatar.joints.clone();
        let parts = Harness::wardrobe().traveler.skeleton.parts.len();
        assert_eq!(joints.len(), parts);
        for view in [Perspective::Back, Perspective::Front] {
            app.insert_resource(view);
            app.update();
            assert_eq!(
                app.world().get::<Visibility>(root),
                Some(&Visibility::Inherited)
            );
            let world = app.world();
            assert_eq!(world.get::<Avatar>(root).unwrap().joints, joints);
            // Everything hangs from the hips, and those from the root.
            assert_eq!(world.get::<Children>(root).unwrap()[..], joints[..1]);
        }
        let mut dead = Vitals::fresh();
        dead.dead = Some(DamageCause::Fall);
        app.world_mut().resource_mut::<LocalVitals>().meters = Some(dead);
        app.update();
        assert_eq!(
            app.world().get::<Visibility>(root),
            Some(&Visibility::Hidden)
        );
    }

    /// A torch in the chest cell must relight every joint without another mesh.
    #[test]
    fn avatar_uses_chest_light_and_keeps_its_meshes() {
        use voxelith_core::{BlockId, ChunkPos};
        use voxelith_protocol::{BlockChanged, TerrainEvent};
        let mut session = Harness::bundled(None);
        session
            .0
            .insert_resource(Harness::skin())
            .insert_resource(Perspective::Back);
        session.block(ChunkPos(IVec3::ZERO), BlockId::AIR);
        session.light(ColumnPos::default());
        // Feet, chest and eyes occupy distinct cells, so a wrong sample loses one level.
        session.0.world_mut().resource_mut::<Motion>().pose.position =
            DVec3::new(3.5, 3.6, 5.5);
        session.0.update();
        let world = session.0.world_mut();
        let torch = world
            .resource::<crate::ClientContent>()
            .0
            .blocks
            .id("base:torch")
            .unwrap();
        let original = world
            .query_filtered::<(Entity, &Mesh3d), With<Joint>>()
            .iter(world)
            .map(|(e, m)| (e, m.clone()))
            .collect::<Vec<_>>();
        let parts = Harness::wardrobe().traveler.skeleton.parts.len();
        assert_eq!(original.len(), parts);
        for block in [torch, BlockId::AIR] {
            session.0.world_mut().write_message(TerrainEvent::Edit(
                BlockChanged {
                    pos: BlockPos(IVec3::new(3, 4, 5)),
                    cell: block.into(),
                },
            ));
            session.0.update();
            let world = session.0.world();
            for (entity, old) in &original {
                let handle = world.get::<Mesh3d>(*entity).unwrap();
                assert_eq!(handle, old);
                let level = if block == torch { 0xef } else { 0x0f };
                let light = world.get::<MeshTag>(*entity).unwrap();
                assert_eq!(*light, MeshTag::new(level));
            }
        }
    }

    /// The light of a flat body is that of the gap it lies in, and not that of its roof.
    #[test]
    fn flat_bodies_take_the_light_beside_them() {
        let feet = DVec3::new(0.5, 4., 0.5);
        let cells = [Posture::Standing, Posture::Sneaking, Posture::Swimming]
            .map(|it| BlockPos::from(Avatar::chest(feet, it)).0.y);
        assert_eq!(cells, [5, 5, 4]);
    }

    /// At a wall the view must stay usable even when the head would fill the screen.
    #[test]
    fn close_camera_clears_the_head_without_changing_perspective() {
        use voxelith_core::{BlockId, ChunkPos};
        let mut session = Harness::new();
        session.0.insert_resource(Harness::skin());
        session.block(ChunkPos(IVec3::ZERO), BlockId(1));
        session.0.update();
        // The fixture rock occupies Z = 5..6. Test both sides at gaps of 0.4 and 1.5.
        for (view, near, far) in [
            (Perspective::Back, 4.6, 3.5),
            (Perspective::Front, 6.4, 7.5),
        ] {
            session.0.insert_resource(view);
            for (z, hidden) in [(near, true), (far, false)] {
                session.0.world_mut().resource_mut::<Motion>().pose.position =
                    DVec3::new(3.5, 3., z);
                session.0.update();
                let world = session.0.world_mut();
                let visible = world
                    .query_filtered::<&Visibility, With<Avatar>>()
                    .single(world)
                    .unwrap();
                assert_eq!(
                    *visible == Visibility::Hidden,
                    hidden,
                    "{view:?} at {z}"
                );
                assert_eq!(*world.resource::<Perspective>(), view);
            }
        }
    }

    /// A successful placement produces one normalized 300 ms stroke, even in first person.
    #[test]
    fn placement_swings_once() {
        let Harness(mut app, _peer) = Harness::new();
        app.insert_resource(Harness::skin());
        app.update();
        app.world_mut().write_message(
            PlaceBlock::builder()
                .pos(BlockPos(IVec3::ZERO))
                // This fixture exercises the original main-hand stroke.
                .expected_item(Some(voxelith_core::ItemId(1)))
                .face(voxelith_core::Face::Up)
                .slot(HeldSlot::Hotbar(0))
                .build(),
        );
        app.update();
        app.insert_resource(TimeUpdateStrategy::ManualDuration(
            Duration::from_millis(150),
        ));
        for expected in [0.5, 0., 0.] {
            app.update();
            let world = app.world_mut();
            let input =
                world.query::<&pose::AvatarInput>().single(world).unwrap();
            assert!(
                (Side::Right.select(input.hands).swing - expected).abs() < 1e-5
            );
            assert!(Side::Left.select(input.hands).swing.abs() < 1e-5);
        }
    }
}
