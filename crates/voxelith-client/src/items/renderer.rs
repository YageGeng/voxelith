//! Show items through the layers of their meshes, on the ground as well as in the hands.
use bevy::{ecs::system::SystemParam, prelude::*};
use voxelith_core::{BlockPos, ItemId, RenderLayer};
use voxelith_light::PackedLight;
use voxelith_protocol::{DroppedItem, ItemPosition};

use super::{ItemLook, ItemMesh, ItemVisuals, RestingItem};
use crate::{
    ClientClock, ClientContent, ClientLight,
    avatar::{Hand, Side},
    render::Terrain,
};

// Only the source of the look differs between pickups and resting items.
type ItemSource = AnyOf<(&'static DroppedItem, &'static RestingItem)>;

/// Bind pickups, resting items and hand joints through the same per-layer mesh cache.
#[derive(SystemParam)]
pub(crate) struct ItemRenderer<'w, 's> {
    commands: Commands<'w, 's>,
    visuals: ResMut<'w, ItemVisuals>,
    pub(crate) meshes: ResMut<'w, Assets<Mesh>>,
    terrain: Res<'w, Terrain>,
    attached: Query<'w, 's, &'static ItemMesh>,
}

impl ItemRenderer<'_, '_> {
    /// Resample stationary items when a roof changes or a column finishes lighting.
    pub(crate) fn attach(
        mut renderer: ItemRenderer<'_, '_>,
        light: Res<'_, ClientLight>,
        (content, clock): (Res<'_, ClientContent>, Res<'_, ClientClock>),
        items: Query<'_, '_, (Entity, ItemSource, &ItemPosition)>,
    ) {
        let hours = clock.now().total_hours;
        for (entity, (drop, resting), position) in &items {
            let look = match (drop, resting) {
                (Some(DroppedItem { stack }), _) => {
                    ItemLook::of(stack, stack.degrees(hours), &content.0)
                },
                (_, Some(resting)) => resting.look,
                _ => continue,
            };
            let cell = BlockPos::from(position.0);
            // The transform already lives on the parent.
            renderer.display(entity, Some(look), light.sample(cell), None);
        }
    }

    /// Replace only the layer children this renderer owns, preserving the joint or replica.
    pub(crate) fn display(
        &mut self,
        entity: Entity,
        item: Option<ItemLook>,
        level: PackedLight,
        hand: Option<Hand>,
    ) {
        let previous = self.attached.get(entity).ok();
        let Some(look) = item else {
            // An empty hand keeps its sleeve but no stale item.
            if let Some(old) = previous {
                for child in old.layers.into_iter().flatten() {
                    self.commands.entity(child).despawn();
                }
                self.commands.entity(entity).remove::<ItemMesh>();
            }
            return;
        };
        if let Some(old) = previous.filter(|old| old.look == look) {
            let shape = self.visuals.shapes.get(&look);
            if old.level != level
                && let Some(shape) = shape
            {
                // Only the tags change, so nothing is built or placed again.
                let layers = RenderLayer::ALL.into_iter().zip(old.layers);
                for (layer, child) in layers {
                    if let Some(child) = child {
                        let light = shape.light(layer, level);
                        self.commands.entity(child).insert(light);
                    }
                }
                let relit = ItemMesh::builder()
                    .look(look)
                    .hand(old.hand)
                    .level(level)
                    .layers(old.layers);
                self.commands.entity(entity).insert(relit.build());
            }
            return;
        }
        let ItemVisuals {
            shapes,
            meshes: cache,
            ..
        } = &mut *self.visuals;
        let Some(shape) = shapes.get(&look) else {
            return;
        };
        // A joint's side and projection stay fixed for the life of its entity.
        // World items share the unmirrored right-hand geometry.
        let side = hand.map_or(Side::Right, |hand| hand.side);
        let first_person = hand.is_some_and(|hand| hand.first_person);
        let handles = cache
            .entry((look, side))
            .or_insert_with(|| shape.meshes(side, &mut self.meshes));
        let transform = hand.map_or(Transform::IDENTITY, |hand| {
            let size = shape.size * shape.scale.held;
            let height = shape.edges(size).y;
            hand.grip(shape.grip, shape.anchor, (size, height))
        });
        let mut layers = previous.map(|old| old.layers).unwrap_or_default();
        for ((layer, handle), slot) in
            RenderLayer::ALL.into_iter().zip(handles).zip(&mut layers)
        {
            if let Some(handle) = handle {
                let child = slot.get_or_insert_with(|| {
                    let mut child = self.commands.spawn(ChildOf(entity));
                    // The hand projection and its culling override belong to every mesh.
                    self.terrain.bind(&mut child, layer, first_person);
                    child.id()
                });
                // Even a reused layer can change between a palm item and a tool.
                let mesh = Mesh3d(handle.clone());
                self.commands.entity(*child).insert((
                    mesh,
                    shape.light(layer, level),
                    transform,
                ));
            } else if let Some(child) = slot.take() {
                self.commands.entity(child).despawn();
            }
        }
        let mesh = ItemMesh::builder()
            .look(look)
            .hand(hand)
            .level(level)
            .layers(layers);
        self.commands.entity(entity).insert(mesh.build());
    }

    /// Place a model in the size of its block with its middle at this point.
    pub(crate) fn afloat(
        &self,
        look: ItemLook,
        middle: Vec3,
        turn: Quat,
    ) -> Option<Transform> {
        let shape = self.visuals.shapes.get(&look)?;
        let down = turn * Vec3::Y * shape.frame.edges.y * 0.5;
        Some(
            Transform::from_translation(middle - down)
                .with_rotation(turn)
                .with_scale(Vec3::splat(shape.frame.unit)),
        )
    }
}

/// The items in the hands of the player as they are shown right now.
#[derive(SystemParam)]
pub(crate) struct HeldItems<'w, 's> {
    visuals: Option<Res<'w, ItemVisuals>>,
    joints: Query<'w, 's, &'static ItemMesh, Without<ItemPosition>>,
    places: TransformHelper<'w, 's>,
}

impl HeldItems<'_, '_> {
    /// Find where a cord leaves an item in render space, unless this hand shows another one.
    pub(crate) fn cord(&self, hand: Hand, item: ItemId) -> Option<Vec3> {
        let held = self
            .joints
            .iter()
            .find(|mesh| mesh.hand == Some(hand) && mesh.look.item == item)?;
        let shape = self.visuals.as_ref()?.shapes.get(&held.look)?;
        let layer = held.layers.into_iter().flatten().next()?;
        // Follow the real joints, so that no motion of an arm can leave the cord behind.
        let place = self.place(layer)?;
        Some(place.transform_point(shape.cord * hand.side.mirror()))
    }

    /// Place an entity by the joints of this very frame, which nothing has propagated yet.
    pub(crate) fn place(&self, entity: Entity) -> Option<GlobalTransform> {
        self.places.compute_global_transform(entity).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{TerrainMaterial, tests::Harness};
    use bevy::mesh::MeshTag;
    use voxelith_core::ColumnPos;
    use voxelith_core::{BlockId, ChunkPos};

    /// Only the outer frame should be masked; the inner pane filters the scene.
    #[test]
    fn glass_drop_has_filter_and_frame() {
        let mut session = Harness::bundled(None);
        let (_, layers) = session.spawn_drop::<2>("base:glass-red");
        let world = session.0.world();
        let materials = world.resource::<Assets<TerrainMaterial>>();
        let modes = layers.map(|layer| {
            let handle =
                world.get::<MeshMaterial3d<TerrainMaterial>>(layer).unwrap();
            let mode = materials.get(handle).unwrap().base.alpha_mode;
            let vertices = Terrain::unpack(session.layer_mesh(layer)).positions;
            assert_eq!(vertices.len(), 24);
            // The mesher offsets the frame slightly beyond the pane on every face.
            let frame = vertices.iter().all(|p| {
                (Vec3::from(*p) - Vec3::Y / 2.).abs().max_element() > 0.4999
            });
            assert_eq!(
                mode,
                if frame {
                    AlphaMode::Mask(0.5)
                } else {
                    AlphaMode::Multiply
                }
            );
            mode
        });
        assert!(modes.contains(&AlphaMode::Multiply));
        assert!(modes.contains(&AlphaMode::Mask(0.5)));
    }

    /// Relight both layers of glass by their tags alone, whatever the light.
    #[test]
    fn drop_layers_follow_light() {
        let mut session = Harness::bundled(None);
        // Edit an already lit column so neither refresh can use the open-sky fallback.
        session.block(ChunkPos(IVec3::ZERO), BlockId::AIR);
        session.light(ColumnPos::default());
        let (drop, layers) = session.spawn_drop::<2>("base:glass");
        let world = session.0.world();
        let uploads = world.resource::<Assets<Mesh>>().len();
        let tag = MeshTag::new;
        assert!(
            layers.iter().all(|&layer| {
                world.get::<MeshTag>(layer) == Some(&tag(0x0f))
            })
        );
        // An equal Transform reinserted alongside a new tag still triggers propagation.
        let ticks = |world: &World| {
            layers.map(|id| {
                let entity = world.entity(id);
                (
                    entity.get_ref::<Transform>().unwrap().last_changed(),
                    entity
                        .get_ref::<MeshMaterial3d<TerrainMaterial>>()
                        .unwrap()
                        .last_changed(),
                    entity.get_ref::<Mesh3d>().unwrap().last_changed(),
                )
            })
        };
        let stable = ticks(world);
        let torch = world
            .resource::<ClientContent>()
            .0
            .blocks
            .id("base:torch")
            .unwrap();
        let beside = |block: BlockId| {
            Harness::edit(BlockPos(IVec3::new(4, 5, 5)), block)
        };
        session.0.world_mut().write_message(beside(torch));
        session.0.update();
        let world = session.0.world();
        assert_eq!(world.get::<Children>(drop).unwrap()[..], layers);
        let shades =
            [100, 50, 80, 80, 60, 60].map(|shade| [[0, 0, shade, 0]; 4]);
        for &layer in &layers {
            assert_eq!(world.get::<MeshTag>(layer), Some(&tag(0xdf)));
            assert_eq!(
                Terrain::unpack(session.layer_mesh(layer)).light,
                shades.as_flattened()
            );
        }
        assert_eq!(ticks(world), stable, "relighting rewrote a layer");
        session.0.world_mut().write_message(beside(BlockId::AIR));
        session.0.update();
        assert_eq!(
            ticks(session.0.world()),
            stable,
            "restoring light rewrote a layer"
        );
        let world = session.0.world();
        for layer in layers {
            assert_eq!(world.get::<MeshTag>(layer), Some(&tag(0x0f)));
        }
        // No light may leave a mesh behind.
        assert_eq!(world.resource::<Assets<Mesh>>().len(), uploads);
    }

    /// Server pickup and merging both remove the replica without a final render tick.
    #[test]
    fn despawned_drop_leaves_no_layers() {
        let mut session = Harness::bundled(None);
        let (drop, layers) = session.spawn_drop::<2>("base:glass");
        let world = session.0.world_mut();
        world.despawn(drop);
        assert!(
            layers
                .into_iter()
                .all(|layer| world.get_entity(layer).is_err())
        );
    }

    /// A line starts at the tip of the rod as the eye sees it, with every lens, in every view
    /// and also where a low window lifts both arms.
    #[test]
    fn lines_start_at_the_tip_of_the_rod() {
        use crate::{Settings, WorldCamera, cord::Cords, view::Perspective};
        use bevy::{camera::RenderTargetInfo, ecs::system::RunSystemOnce};
        let mut session = Harness::bundled(None);
        session.equip("base:fishing-rod");
        session.0.insert_resource(Harness::skin()).update();
        let content = &session.0.world().resource::<ClientContent>().0;
        let rod = content.items.id("base:fishing-rod").unwrap();
        // The middle of the upper edge of its topmost card, in the units of its mesh.
        let tip = session.mesh_point(rod, Vec3::new(7.5, 38., 2.105) / 16.);
        for (fov, height, view) in [
            (50_f32, 1080, Perspective::First),
            (70., 1080, Perspective::First),
            (110., 1080, Perspective::First),
            (110., 480, Perspective::First),
            (110., 480, Perspective::Back),
        ] {
            let world = session.0.world_mut();
            world.resource_mut::<Settings>().fov = fov;
            let mut cameras =
                world.query_filtered::<&mut Camera, With<WorldCamera>>();
            let mut camera = cameras.single_mut(world).unwrap();
            camera.computed.target_info = Some(RenderTargetInfo {
                physical_size: UVec2::new(1920, height),
                ..default()
            });
            session.0.insert_resource(view).update();
            session.0.update();
            let first_person = view == Perspective::First;
            let find = move |cords: Cords<'_, '_>,
                             held: HeldItems<'_, '_>,
                             camera: Single<
                '_,
                '_,
                &Transform,
                With<WorldCamera>,
            >| {
                let hand = Hand {
                    side: Side::Right,
                    first_person,
                };
                let shown = held.joints.iter().find(|it| it.hand == Some(hand));
                let layers = shown.unwrap().layers;
                let layer = layers.into_iter().flatten().next().unwrap();
                let tip = held.place(layer).unwrap().transform_point(tip);
                let start = cords.start(Side::Right, rod).unwrap();
                let eye = camera.compute_affine().inverse();
                [tip, start].map(|at| eye.transform_point3(at))
            };
            let world = session.0.world_mut();
            let [tip, start] = world.run_system_once(find).unwrap();
            // The shader shows hands with a lens of their own.
            let lens = if first_person { 70. } else { fov };
            let screen = |at: Vec3, lens: f32| {
                at.truncate() / -at.z / (lens.to_radians() * 0.5).tan()
            };
            let gap = screen(tip, lens).distance(screen(start, fov));
            // About a pixel of 1080.
            assert!(gap < 2e-3, "{fov} {height} {view:?}: {gap}");
        }
    }
}
