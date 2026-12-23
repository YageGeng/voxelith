//! Drive the traveller from a plain per-frame pose sample.
// Render camera-local arms separately from the six body joints.
mod hands;
mod held;
mod pose;
mod rig;

use std::collections::HashMap;

use bevy::{ecs::system::SystemParam, math::DVec3, prelude::*};
use voxelith_core::{BlockPos, HeldSlot, Inventory, ItemId};

use crate::{
    ClientLight, ClientSet, ClientState, Motion, TerrainMaterial,
    interaction::{HandActions, Swing},
    items::ItemRenderer,
    render::{RenderOrigin, Terrain},
    view::{CameraView, WorldCamera},
    vitals::LocalVitals,
};
use hands::{Arm, ViewArms};
// Terrain installation owns the buffer shared by the traveller and the world.
pub(crate) use held::{Hand, HeldLight};
pub(crate) use pose::HandInput;
use pose::{AvatarInput, Gait};
pub(crate) use rig::AvatarPart;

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
            HeldSlot::Hotbar(_) => Self::Right,
            HeldSlot::Offhand => Self::Left,
        }
    }
}

impl Side {
    pub(crate) const ALL: [Self; 2] = [Self::Right, Self::Left];

    /// Mirror local X coordinates and rotations around the travel direction.
    fn sign(self) -> f32 {
        match self {
            Self::Right => 1.,
            Self::Left => -1.,
        }
    }

    /// Count, durability and age do not affect the mesh, equip animation or emitted light.
    pub(crate) fn item(self, inventory: &Inventory) -> Option<ItemId> {
        let slot = match self {
            Self::Right => inventory.main_hand(),
            Self::Left => HeldSlot::Offhand,
        };
        inventory.held(slot).map(|stack| stack.item)
    }

    /// Select a value or a mutable reference in the same order as Side::ALL.
    pub(crate) fn select<T>(self, [right, left]: [T; 2]) -> T {
        match self {
            Self::Right => right,
            Self::Left => left,
        }
    }
}

/// The body and camera-local sleeves share one skin texture but use different projections.
#[derive(Resource, Default)]
pub(crate) struct AvatarSkin {
    pub body: Handle<TerrainMaterial>,
    pub hand: Handle<TerrainMaterial>,
}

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
        .add_systems(
            Update,
            HeldLight::update
                .in_set(ClientSet::Present)
                .run_if(in_state(ClientState::Playing)),
        )
        .add_systems(OnExit(ClientState::Playing), HeldLight::clear)
        .add_systems(
            Update,
            // Attach the sleeves before applying this frame's arm transforms.
            (LocalAvatar::sample, Arm::sync, Avatar::animate)
                .chain()
                // Use the collision-adjusted eye before deciding whether the head fits.
                .after(WorldCamera::follow)
                .after(ClientLight::update)
                .in_set(ClientSet::Present)
                .run_if(in_state(ClientState::Playing))
                .run_if(resource_exists::<AvatarSkin>),
        );
    }
}

/// Local action timing stays on this session's entity, outside the reusable pose.
#[derive(Component, Default)]
struct LocalAvatar {
    swing: Swing,
}

/// Each traveller owns its motion history and last applied chest light.
#[derive(Component)]
struct Avatar {
    gait: Gait,
    level: Option<u8>,
}

/// A grip changes only the displayed item. Cache full and slim arm proportions separately.
type SkinMeshes = HashMap<(AvatarPart, u8, bool), Handle<Mesh>>;

/// Share one mesh for each part, light level and projection.
#[derive(SystemParam)]
struct AvatarMeshes<'w, 's> {
    light: Res<'w, ClientLight>,
    // Compare the hand projection and the HUD in logical pixels, including display scaling.
    camera: Single<'w, 's, &'static Camera, With<WorldCamera>>,
    ui_scale: Res<'w, UiScale>,
    // Item and skin uploads borrow the same asset store in this system.
    items: ItemRenderer<'w, 's>,
    // First-person sleeves have their own cross section, independent of lighting.
    cache: Local<'s, SkinMeshes>,
}

impl AvatarMeshes<'_, '_> {
    /// Cache the slim sleeve separately so it cannot replace the full-size body arm.
    fn bind(
        &mut self,
        part: AvatarPart,
        level: u8,
        first_person: bool,
        mut mesh: Mut<'_, Mesh3d>,
    ) {
        let handle = self
            .cache
            .entry((part, level, first_person))
            .or_insert_with(|| {
                self.items
                    .meshes
                    .add(Terrain::mesh(part.mesh(level, first_person)))
            });
        // Idle hands need neither a new handle reference nor a change tick.
        if mesh.0 != *handle {
            mesh.0 = handle.clone();
        }
    }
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
        visible.set_if_neq(if fits && vitals.dead().is_none() {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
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

    /// Keep the six pivots stable so attached objects inherit their joint's rotation.
    fn spawn(
        mut commands: Commands<'_, '_>,
        skin: Res<'_, AvatarSkin>,
        motion: Res<'_, Motion>,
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
                    level: None,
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
                        Mesh3d::default(),
                        MeshMaterial3d(skin.body.clone()),
                    ));
                }
            });
    }

    /// Apply joint rotations every visible frame and replace meshes only on light transitions.
    fn animate(
        time: Res<'_, Time>,
        origin: Res<'_, RenderOrigin>,
        mut visuals: AvatarMeshes<'_, '_>,
        mut hands: ViewArms<'_, '_>,
        mut avatars: Avatars<'_, '_>,
        mut parts: Query<
            '_,
            '_,
            (&AvatarPart, &mut Transform, &mut Mesh3d),
            Without<Self>,
        >,
    ) {
        for (mut avatar, input, visible, mut transform, children, local) in
            &mut avatars
        {
            // Keep stride continuity through perspective switches without uploading invisible meshes.
            let pose = avatar.gait.advance(input, time.delta_secs());
            // Do not sample lighting for a dead traveller or a hidden body at a wall.
            if *visible == Visibility::Hidden && (!local || hands.is_empty()) {
                continue;
            }
            let chest = input.position + Self::CHEST;
            let level =
                visuals.light.sample(BlockPos(chest.floor().as_ivec3()));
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
                let Ok((part, joint, mesh)) = parts.get_mut(child) else {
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
                            side.select(input.hands).item,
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
                joint
                    .map_unchanged(|t| &mut t.rotation)
                    .set_if_neq(rotation);
                if avatar.level != Some(level) {
                    visuals.bind(*part, level, false, mesh);
                }
            }
            avatar.level = Some(level);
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

    /// A torch in the chest cell must relight every joint and reuse all six meshes on removal.
    #[test]
    fn avatar_uses_chest_light_and_reuses_meshes() {
        use bevy::mesh::VertexAttributeValues::Uint8x4;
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
                    block,
                },
            ));
            session.0.update();
            let world = session.0.world();
            for (entity, old) in &original {
                let handle = world.get::<Mesh3d>(*entity).unwrap();
                assert_eq!(handle == old, block == BlockId::AIR);
                let mesh =
                    world.resource::<Assets<Mesh>>().get(handle).unwrap();
                let Some(Uint8x4(light)) = mesh.attribute(Terrain::LIGHT)
                else {
                    unreachable!("packed avatar light")
                };
                let emission = if block == torch { 56 } else { 0 };
                assert!(light.iter().all(|v| v[..2] == [60, emission]));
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
