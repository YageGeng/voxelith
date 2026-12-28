//! Drive the traveller from a plain per-frame pose sample.
// Render camera-local arms separately from the six body joints.
mod hands;
mod held;
mod pose;
mod rig;
mod wardrobe;

use bevy::{ecs::system::SystemParam, math::DVec3, mesh::MeshTag, prelude::*};
use voxelith_core::{BlockPos, HeldSlot, Inventory, ItemId};

use crate::{
    ClientLight, ClientSet, ClientState, Motion,
    interaction::{HandActions, Swing},
    items::{ItemLook, ItemRenderer},
    render::{RenderOrigin, Terrain},
    ui::Shown,
    view::{CameraView, WorldCamera},
    vitals::LocalVitals,
};
use hands::{Arm, Trail, ViewArms};
// Terrain installation owns the buffer shared by the traveller and the world.
pub(crate) use held::{Hand, HeldLight};
use pose::{AvatarInput, Gait};
pub(crate) use pose::{Grasp, HandInput};
pub(crate) use rig::AvatarPart;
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
        inventory.held(self.slot(inventory)).map(|stack| stack.item)
    }

    /// Name the slot that this hand holds.
    pub(crate) fn slot(self, inventory: &Inventory) -> HeldSlot {
        match self {
            Self::Right => inventory.main_hand(),
            Self::Left => HeldSlot::Offhand,
        }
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

/// Each traveller owns its motion history.
#[derive(Component)]
pub(crate) struct Avatar {
    gait: Gait,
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
        (fixed, time): (Res<'_, Time<Fixed>>, Res<'_, Time>),
        camera: Single<'_, '_, (&CameraView, &Projection)>,
        vitals: Res<'_, LocalVitals>,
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
            .sneaking(motion.is_sneaking())
            .hands(actions.sample(&mut local.swing, time.delta_secs()))
            .build();
        input.set_if_neq(sample);
        // First person has zero separation. A wall can also leave so little room
        // that the near face of the head fills the entire vertical field of view.
        let (view, projection) = camera.into_inner();
        let radius = AvatarPart::Head.half_size(true).y;
        let gap = view.position.distance(pose.position) as f32 - radius;
        let fits = gap > 0.
            && matches!(projection, Projection::Perspective(lens)
            if gap * (0.5 * lens.fov).tan() > radius);
        visible.set_if_neq(Visibility::shown(fits && vitals.dead().is_none()));
    }
}

/// Root pose, stable joints and local ownership for one traveller.
type Avatars<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Avatar,
        &'static AvatarInput,
        &'static Visibility,
        &'static mut Transform,
        &'static Children,
        Has<LocalAvatar>,
    ),
>;

impl Avatar {
    // Align the movable source with the cell sampled for baked body and sleeve light.
    const CHEST: DVec3 = DVec3::new(0., 1.2, 0.);

    /// Name the cell whose light falls on a body that stands here.
    pub(crate) fn chest(feet: DVec3) -> BlockPos {
        BlockPos::from(feet + Self::CHEST)
    }

    /// Keep the six pivots stable so attached objects inherit their joint's rotation.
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
        commands
            .spawn((
                DespawnOnExit(crate::AppState::Session),
                LocalAvatar::default(),
                Self {
                    gait: Gait::from(&input),
                },
                input,
                Transform::default(),
                Visibility::Hidden,
            ))
            .with_children(|root| {
                for part in AvatarPart::ALL {
                    root.spawn((
                        part,
                        Transform::from_translation(part.pivot()),
                        Mesh3d(meshes.add(Terrain::mesh(part.mesh()))),
                        MeshTag::default(),
                        MeshMaterial3d(skin.body.clone()),
                    ));
                }
            });
    }

    /// Apply joint rotations every visible frame, and light the body by its tags.
    fn animate(
        time: Res<'_, Time>,
        origin: Res<'_, RenderOrigin>,
        mut visuals: AvatarItems<'_, '_>,
        mut hands: ViewArms<'_, '_>,
        mut avatars: Avatars<'_, '_>,
        mut parts: Query<
            '_,
            '_,
            (&AvatarPart, &mut Transform, &mut MeshTag),
            Without<Self>,
        >,
    ) {
        for (mut avatar, input, visible, mut transform, children, local) in
            &mut avatars
        {
            // Keep stride continuity through perspective switches.
            let pose = avatar.gait.advance(input, time.delta_secs());
            // Do not sample lighting for a dead traveller or a hidden body at a wall.
            if *visible == Visibility::Hidden && (!local || hands.is_empty()) {
                continue;
            }
            let level = visuals.light.sample(Self::chest(input.position));
            if *visible == Visibility::Hidden {
                visuals.animate_hands(
                    &mut hands,
                    input,
                    &pose,
                    level,
                    time.delta_secs(),
                );
                continue;
            }
            transform.set_if_neq(
                Transform::from_translation(origin.relative(input.position))
                    .with_rotation(Quat::from_rotation_y(pose.body_yaw)),
            );
            for child in children.iter() {
                let Ok((part, mut joint, mut light)) = parts.get_mut(child)
                else {
                    continue;
                };
                let rotation = match *part {
                    AvatarPart::Head => pose.head,
                    AvatarPart::Body => Quat::IDENTITY,
                    AvatarPart::Leg(side) => side.select(pose.legs),
                    AvatarPart::Arm(side) => {
                        // Held meshes inherit the same side and joint rotation as the sleeve.
                        visuals.items.display(
                            child,
                            // The arms of the body are too short for a full draw.
                            side.select(input.hands)
                                .item
                                .map(ItemLook::at_arms_length),
                            level,
                            Some(Hand {
                                side,
                                first_person: false,
                            }),
                        );
                        side.select(pose.arms)
                    },
                };
                // Breathing changes only the arms; keep other idle transform ticks clean.
                joint.set_if_neq(part.bend(pose.crouch, rotation));
                light.set_if_neq(MeshTag::new(level.into()));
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
    use voxelith_core::{BlockPos, DamageCause, HeldSlot, Vitals};
    use voxelith_protocol::PlaceBlock;

    /// Keep exactly six stable joints through view changes and hide the root on death.
    #[test]
    fn avatar_follows_view_and_death() {
        let Harness(mut app, _peer) = Harness::new();
        app.insert_resource(AvatarSkin::default());
        app.update();
        let world = app.world_mut();
        let (root, children, visible) = world
            .query_filtered::<(Entity, &Children, &Visibility), With<Avatar>>()
            .single(world)
            .unwrap();
        assert_eq!(*visible, Visibility::Hidden);
        assert_eq!(children.len(), 6);
        let parts = children.to_vec();
        for child in &parts {
            let part = world.get::<AvatarPart>(*child).unwrap();
            assert_eq!(
                world.get::<Transform>(*child).unwrap().translation,
                part.pivot()
            );
        }
        for view in [Perspective::Back, Perspective::Front] {
            app.insert_resource(view);
            app.update();
            assert_eq!(
                app.world().get::<Visibility>(root),
                Some(&Visibility::Inherited)
            );
            assert_eq!(app.world().get::<Children>(root).unwrap()[..], parts);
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
            .insert_resource(AvatarSkin::default())
            .insert_resource(Perspective::Back);
        session.block(ChunkPos(IVec3::ZERO), BlockId::AIR);
        session.light(IVec2::ZERO);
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
            .query_filtered::<(Entity, &Mesh3d), With<AvatarPart>>()
            .iter(world)
            .map(|(e, m)| (e, m.clone()))
            .collect::<Vec<_>>();
        assert_eq!(original.len(), 6);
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

    /// At a wall the view must stay usable even when the head would fill the screen.
    #[test]
    fn close_camera_clears_the_head_without_changing_perspective() {
        use voxelith_core::{BlockId, ChunkPos};
        let mut session = Harness::new();
        session.0.insert_resource(AvatarSkin::default());
        session.block(ChunkPos(IVec3::ZERO), BlockId(1));
        session.0.update();
        // The fixture rock occupies Z = 5..6. Test both sides at gaps of 0.65 and 1.5.
        for (view, near, far) in [
            (Perspective::Back, 4.35, 3.5),
            (Perspective::Front, 6.65, 7.5),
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
        app.insert_resource(AvatarSkin::default());
        app.update();
        app.world_mut().write_message(PlaceBlock {
            pos: BlockPos(IVec3::ZERO),
            // This fixture exercises the original main-hand stroke.
            expected_item: Some(voxelith_core::ItemId(1)),
            slot: HeldSlot::Hotbar(0),
        });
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
