//! Render replicated pickups using the terrain atlas, lightmap and floating origin.
use std::{collections::HashMap, f32::consts::TAU};

use crate::session::SessionResources;
use bevy::{ecs::system::SystemParam, math::DVec3, prelude::*};
use voxelith_core::{
    BlockPos, BlockShape, Content, ItemGrip, ItemId, RenderLayer,
};
use voxelith_mesh::{
    ChunkMeshData, ChunkMeshes, ColumnTints, PackedTint, UvRect,
};
use voxelith_protocol::{DroppedItem, FirePit, ItemPosition};

use crate::{
    ClientLight, ClientSet, ClientState, WorldCamera,
    atlas::{AtlasLayout, BlockTables},
    avatar::{Hand, Side},
    render::{RenderOrigin, Terrain},
};

pub(crate) struct ItemPlugin;

impl Plugin for ItemPlugin {
    /// Attach after lighting and animate after deferred mesh insertion, including on spawn.
    fn build(&self, app: &mut App) {
        // Replica positions are fixed for the lifetime of a server pit entity.
        // Session entry installs the index before the first replicated pit.
        app.session_resource::<PitIndex>()
            .session_cleanup::<ItemVisuals>()
            .add_observer(PitIndex::add)
            .add_observer(PitIndex::remove)
            .add_systems(
                Update,
                (RackItem::sync, ItemRenderer::attach, ItemVisuals::animate)
                    .chain()
                    .after(ClientSet::Present)
                    .run_if(in_state(ClientState::Playing)),
            );
    }
}

/// Reuse immutable geometry across all replicas of the same item and packed light levels.
#[derive(Resource)]
pub(crate) struct ItemVisuals {
    shapes: HashMap<ItemId, ItemShape>,
    rack_offset: DVec3,
    // Left-handed geometry needs its own winding, but both views share each upload.
    meshes: HashMap<(ItemId, u8, Side), ItemLayers<Handle<Mesh>>>,
}

/// Keep attachment coordinates in the same units as the cached quarter-scale mesh.
struct ItemShape {
    geometry: ItemGeometry,
    grip: ItemGrip,
    anchor: Vec3,
}

// Most negotiated items are models, so keep them inline in the per-session table.
#[expect(clippy::large_enum_variant, reason = "avoid boxing every block model")]
enum ItemGeometry {
    Model(ChunkMeshes),
    Sprite(UvRect),
}

// Align the cached handles and each replica's children with the terrain material slots.
type ItemLayers<T> = [Option<T>; RenderLayer::ALL.len()];

/// Keep motion and inherited visibility on the replica after moving its meshes to children.
#[derive(Component)]
#[require(Transform, Visibility)]
struct ItemMesh {
    item: ItemId,
    level: u8,
    layers: ItemLayers<Entity>,
}

// Only the source of the item ID differs between pickups and rack displays.
type ItemSource = AnyOf<(&'static DroppedItem, &'static RackItem)>;

/// Keep rack displays local and distinct from collectible dropped items.
#[derive(Component, PartialEq)]
struct RackItem(ItemId);

/// Index pit replicas independently of rack occupancy and terrain arrival order.
#[derive(Resource, Default)]
pub(crate) struct PitIndex(pub HashMap<BlockPos, Entity>);

impl PitIndex {
    /// Make a newly replicated pit available to the current frame's ray query.
    fn add(
        event: On<'_, '_, Add<FirePit>>,
        pits: Query<'_, '_, &FirePit>,
        mut index: ResMut<'_, Self>,
    ) {
        let pit = pits.get(event.entity).expect("added pit");
        index.0.insert(pit.pos, event.entity);
    }

    /// Forget unloaded pits without evicting a newer replica at the same position.
    fn remove(
        event: On<'_, '_, Remove<FirePit>>,
        pits: Query<'_, '_, &FirePit>,
        mut index: ResMut<'_, Self>,
    ) {
        let pit = pits.get(event.entity).expect("removed pit");
        if index.0.get(&pit.pos) == Some(&event.entity) {
            index.0.remove(&pit.pos);
        }
    }
}

/// Link the display lifetime to the replica without inheriting a transform.
#[derive(Component)]
#[relationship(relationship_target = RackDisplay)]
struct OnRack(Entity);

/// Each pit may own at most one displayed stack.
#[derive(Component)]
#[relationship_target(relationship = OnRack, linked_spawn)]
struct RackDisplay(Entity);

impl RackItem {
    /// Update occupied racks and let linked despawn handle replica unloads.
    fn sync(
        mut commands: Commands<'_, '_>,
        pits: Query<
            '_,
            '_,
            (Entity, &FirePit, Option<&RackDisplay>),
            Changed<FirePit>,
        >,
        mut items: Query<'_, '_, (&mut Self, &mut ItemPosition)>,
        visuals: Res<'_, ItemVisuals>,
    ) {
        for (owner, pit, display) in &pits {
            let Some((stack, _)) = pit.rack else {
                if let Some(display) = display {
                    commands.entity(display.0).despawn();
                }
                continue;
            };
            // Use the log surface, excluding the taller non-colliding flame panels.
            let position =
                ItemPosition(pit.pos.0.as_dvec3() + visuals.rack_offset);
            let item = Self(stack.item);
            if let Some(display) = display {
                let (mut old, mut anchor) =
                    items.get_mut(display.0).expect("linked rack display");
                // Progress and fuel changes alone do not invalidate the mesh.
                old.set_if_neq(item);
                anchor.set_if_neq(position);
            } else {
                commands.spawn((item, position, OnRack(owner)));
            }
        }
    }
}

impl ItemVisuals {
    // Seconds per full pickup turn and per bob cycle; both divide Bevy's
    // 3600 s wrap period so the wrapped clock never causes a visible jump.
    const SPIN_PERIOD: f32 = 6.;
    const BOB_PERIOD: f32 = 3.;

    /// Resolve isolated models and sprite rectangles once per negotiated item table.
    pub(crate) fn new(
        content: &Content,
        pit: voxelith_core::BlockId,
        atlas: &AtlasLayout,
        tables: &BlockTables,
    ) -> Self {
        // Use the same neutral climate and terrain geometry as the baked icons.
        let tints = ColumnTints::neutral(content.blocks.colormaps());
        let shapes = content
            .items
            .iter()
            .map(|(id, def)| {
                // A flat UI override must never replace a world model, including the torch.
                let (geometry, shape) = if let Some(model) = &def.model {
                    let mesh =
                        ChunkMeshes::of_item(model, |t| atlas.uv(t.path()));
                    (ItemGeometry::Model(mesh), Some(&model.shape))
                } else if let Some(block) = def.block {
                    let mesh =
                        ChunkMeshes::of_block(block, &tables.blocks, &tints);
                    let def = content
                        .blocks
                        .def(block)
                        .expect("registered block item");
                    (ItemGeometry::Model(mesh), Some(&def.shape))
                } else {
                    (ItemGeometry::Sprite(atlas.uv(&def.texture)), None)
                };
                // Scaling a palm item must leave its bottom in contact with the hand.
                let anchor = match def.grip {
                    ItemGrip::Palm => Vec3::NEG_Y * ItemShape::HALF,
                    ItemGrip::Handle => ItemShape::shaft(shape),
                };
                (
                    id,
                    ItemShape {
                        geometry,
                        grip: def.grip,
                        anchor,
                    },
                )
            })
            .collect();
        // Compute the fixed rack anchor once from the negotiated pit geometry.
        let surface = content
            .blocks
            .def(pit)
            .into_iter()
            .flat_map(|block| block.shape.collision_boxes())
            .map(|part| part.to_aabb(BlockPos(IVec3::ZERO)))
            .max_by(|a, b| a.max.y.total_cmp(&b.max.y))
            .map_or(DVec3::new(0.5, 0., 0.5), |log| {
                // Rest a quarter of the way along the top log, clear of the crossed flames.
                log.min + (log.max - log.min) * DVec3::new(0.25, 1., 0.5)
            });
        Self {
            shapes,
            rack_offset: surface + DVec3::Y * f64::from(ItemShape::HALF),
            meshes: HashMap::new(),
        }
    }

    /// Anchor sprites to camera orientation before spinning both shapes about their local Y.
    fn animate(
        time: Res<'_, Time>,
        origin: Res<'_, RenderOrigin>,
        visuals: Res<'_, Self>,
        // Only the world camera determines which way a pickup faces.
        camera: Single<
            '_,
            '_,
            &Transform,
            (With<WorldCamera>, Without<ItemMesh>),
        >,
        mut items: Query<
            '_,
            '_,
            (&ItemMesh, &ItemPosition, Has<RackItem>, &mut Transform),
        >,
    ) {
        let elapsed = time.elapsed_secs_wrapped();
        let spin = Quat::from_rotation_y(elapsed / Self::SPIN_PERIOD * TAU);
        // Keep the bottom of a resting cube above the terrain throughout the bob.
        let phase = elapsed / Self::BOB_PERIOD * TAU;
        let bob = Vec3::Y * (0.04 * (1. + phase.sin()));
        for (key, position, rack, mut transform) in &mut items {
            // Rack sprites still face the camera but never inherit pickup spin or bob.
            let mut next =
                Transform::from_translation(origin.relative(position.0));
            if matches!(
                visuals.shapes.get(&key.item).map(|shape| &shape.geometry),
                Some(ItemGeometry::Sprite(_))
            ) {
                next.rotation = camera.rotation;
            }
            if !rack {
                next.translation += bob;
                next.rotation *= spin;
            }
            transform.set_if_neq(next);
        }
    }
}

/// Bind pickups, racks and hand joints through the same per-layer mesh cache.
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
    fn attach(
        mut renderer: ItemRenderer<'_, '_>,
        light: Res<'_, ClientLight>,
        items: Query<'_, '_, (Entity, ItemSource, &ItemPosition)>,
    ) {
        for (entity, (drop, rack), position) in &items {
            let id = match (drop, rack) {
                (Some(drop), _) => drop.stack.item,
                (_, Some(rack)) => rack.0,
                _ => continue,
            };
            let cell = BlockPos(position.0.floor().as_ivec3());
            // Drop and rack transforms already live on the parent.
            renderer.display(entity, Some(id), light.sample(cell), None);
        }
    }

    /// Replace only the layer children this renderer owns, preserving the joint or replica.
    pub(crate) fn display(
        &mut self,
        entity: Entity,
        item: Option<ItemId>,
        level: u8,
        hand: Option<Hand>,
    ) {
        let previous = self.attached.get(entity).ok();
        let Some(id) = item else {
            // An empty hand keeps its sleeve but no stale item or light cache key.
            if let Some(old) = previous {
                for child in old.layers.into_iter().flatten() {
                    self.commands.entity(child).despawn();
                }
                self.commands.entity(entity).remove::<ItemMesh>();
            }
            return;
        };
        if previous.is_some_and(|old| (old.item, old.level) == (id, level)) {
            return;
        }
        let ItemVisuals {
            shapes,
            meshes: cache,
            ..
        } = &mut *self.visuals;
        let Some(shape) = shapes.get(&id) else { return };
        // A joint's side and projection stay fixed for the life of its entity.
        // World items share the unmirrored right-hand geometry.
        let side = hand.map_or(Side::Right, |hand| hand.side);
        let first_person = hand.is_some_and(|hand| hand.first_person);
        let handles = cache
            .entry((id, level, side))
            .or_insert_with(|| shape.meshes(level, side, &mut self.meshes));
        // A relight never changes the grip. Compute it lazily only when a layer needs placement.
        let relight = previous.is_some_and(|old| old.item == id);
        let transform = || {
            hand.map_or(Transform::IDENTITY, |hand| {
                hand.grip(shape.grip, shape.anchor)
            })
        };
        let mut layers = previous.map(|old| old.layers).unwrap_or_default();
        for ((layer, handle), slot) in
            RenderLayer::ALL.into_iter().zip(handles).zip(&mut layers)
        {
            if let Some(handle) = handle {
                let mesh = Mesh3d(handle.clone());
                if relight && let Some(child) = *slot {
                    // Re-inserting an equal transform would still dirty Bevy's transform tree.
                    self.commands.entity(child).insert(mesh);
                    continue;
                }
                let child = slot.get_or_insert_with(|| {
                    let mut child = self.commands.spawn(ChildOf(entity));
                    // The hand projection and its culling override belong to every mesh.
                    self.terrain.bind(&mut child, layer, first_person);
                    child.id()
                });
                // Even a reused cutout can change between a sprite and a model.
                self.commands.entity(*child).insert((mesh, transform()));
            } else if let Some(child) = slot.take() {
                self.commands.entity(child).despawn();
            }
        }
        self.commands.entity(entity).insert(ItemMesh {
            item: id,
            level,
            layers,
        });
    }
}

impl ItemShape {
    // Fit the mesh and rack placement to the pickup box in render precision.
    const HALF: f32 = ItemPosition::HALF as f32;

    /// Find the shaft at y=3/16 without letting the head pull an asymmetric tool off centre.
    fn shaft(shape: Option<&BlockShape>) -> Vec3 {
        const HEIGHT: u8 = 3;
        // Prefer the longest vertical piece at the grip. A bare sprite uses its centre line.
        let shaft = shape
            .into_iter()
            .flat_map(BlockShape::boxes)
            .filter(|part| part.min[1] <= HEIGHT && HEIGHT < part.max[1])
            .max_by_key(|part| part.max[1] - part.min[1]);
        let (x, z) = shaft.map_or((8., 8.), |part| {
            let [x, _, z] = part.min;
            let [u, _, v] = part.max;
            (f32::from(x + u) * 0.5, f32::from(z + v) * 0.5)
        });
        let point = Vec3::new(x, f32::from(HEIGHT), z);
        (point / 16. - 0.5) * (2. * Self::HALF)
    }

    /// Upload one mesh per occupied layer for this shared item and light level.
    fn meshes(
        &self,
        level: u8,
        side: Side,
        meshes: &mut Assets<Mesh>,
    ) -> ItemLayers<Handle<Mesh>> {
        // Match the sleeve and body lighting without resampling terrain per vertex.
        let [sky, block] = ChunkMeshData::light_channels(level);
        RenderLayer::ALL.map(|layer| {
            let mut data = match &self.geometry {
                ItemGeometry::Model(model) => {
                    let source = &model[layer];
                    if source.indices.is_empty() {
                        return None;
                    }
                    // Scale around the cell center, not the shape's center, so
                    // slabs and thin snow keep the same bottom as full cubes.
                    let positions = source
                        .positions
                        .iter()
                        .map(|p| p.map(|axis| (axis - 0.5) * (2. * Self::HALF)))
                        .collect();
                    // Preserve the mesher's directional shade and animation strip.
                    let light = source
                        .light
                        .iter()
                        .map(|&[_, _, shade, frames]| {
                            [sky, block, shade, frames]
                        })
                        .collect();
                    ChunkMeshData::builder()
                        .positions(positions)
                        .uvs(source.uvs.clone())
                        .colors(source.colors.clone())
                        .light(light)
                        .indices(source.indices.clone())
                        .build()
                },
                ItemGeometry::Sprite(uv) if layer == RenderLayer::Cutout => {
                    // Keep the original unshaded quad visible from both sides as it spins.
                    let h = Self::HALF;
                    let ([u, v], [s, t]) = (uv.min, uv.max);
                    ChunkMeshData::builder()
                        .positions(vec![
                            [-h, -h, 0.],
                            [h, -h, 0.],
                            [h, h, 0.],
                            [-h, h, 0.],
                        ])
                        .uvs(vec![[u, t], [s, t], [s, v], [u, v]])
                        .colors(vec![u32::from(PackedTint::WHITE); 4])
                        .light(vec![[sky, block, 100, 0]; 4])
                        .indices(vec![0, 1, 2, 0, 2, 3, 2, 1, 0, 3, 2, 0])
                        .build()
                },
                ItemGeometry::Sprite(_) => return None,
            };
            if side == Side::Left {
                // A reflection reverses every triangle. Restore front faces before uploading
                // so ordinary back-face culling also works for asymmetric left-hand tools.
                for [x, _, _] in &mut data.positions {
                    *x = -*x;
                }
                // Reflecting X exchanges the two plant diagonals, leaving RGB10 intact.
                for color in &mut data.colors {
                    if *color & ChunkMeshData::CROSS_MASK != 0 {
                        *color ^= ChunkMeshData::CROSS_MASK;
                    }
                }
                for triangle in data.indices.as_chunks_mut::<3>().0 {
                    triangle.swap(1, 2);
                }
            }
            Some(meshes.add(Terrain::mesh(data)))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ClientContent, TerrainMaterial, tests::Harness};
    use bevy::mesh::{
        Indices,
        VertexAttributeValues::{Float32x3, Uint8x4, Uint16x2, Uint32},
    };
    use voxelith_core::{BlockId, ChunkPos, ItemStack};
    use voxelith_protocol::{BlockChanged, TerrainEvent};

    impl Harness {
        /// Collect the expected layers one frame after spawning above the fixture's torch.
        fn spawn_drop<const N: usize>(
            &mut self,
            code: &str,
        ) -> (Entity, [Entity; N]) {
            let world = self.0.world_mut();
            let content = &world.resource::<ClientContent>().0;
            let item = content.items.id(code).unwrap();
            let stack = ItemStack::fresh(item, 1, content).unwrap();
            let entity = world
                .spawn((
                    DroppedItem { stack },
                    ItemPosition(DVec3::new(3.5, 5.125, 5.5)),
                ))
                .id();
            self.0.update();
            let world = self.0.world();
            let layers = world.get::<Children>(entity).expect("drop layers");
            assert!(world.get::<Mesh3d>(entity).is_none(), "{code}");
            (
                entity,
                layers[..].try_into().expect("one child per nonempty layer"),
            )
        }

        /// Inspect the same uploaded vertex buffers on dropped and held layers.
        pub(crate) fn layer_mesh(&self, entity: Entity) -> &Mesh {
            let world = self.0.world();
            let handle = world.get::<Mesh3d>(entity).unwrap();
            world.resource::<Assets<Mesh>>().get(handle).unwrap()
        }

        /// Opposite windings of one flat sprite cannot supply three independent face axes.
        pub(crate) fn assert_model_faces(&self, layer: Entity) {
            let mesh = self.layer_mesh(layer);
            let points = mesh
                .attribute(Mesh::ATTRIBUTE_POSITION)
                .unwrap()
                .as_float3()
                .unwrap();
            let mut axes = Vec3::ZERO;
            let indices = mesh.indices().unwrap().iter().collect::<Vec<_>>();
            for &[a, b, c] in indices.as_chunks::<3>().0 {
                let [a, b, c] = [a, b, c].map(|i| Vec3::from(points[i]));
                axes = axes.max((b - a).cross(c - a).normalize().abs());
            }
            assert!(axes.abs_diff_eq(Vec3::ONE, 1e-5), "{axes:?}");
        }
    }

    /// Partial blocks rest at the cube's bottom, including the inset chest.
    #[test]
    fn slab_and_chest_drops_match_their_shape() {
        let mut session = Harness::bundled(None);
        // One sixteenth of a quarter-sized block is 1/64 of a world unit.
        for (code, min, max) in [
            ("base:slab-planks", [-8., -8., -8.], [8., 0., 8.]),
            ("base:chest", [-7., -8., -7.], [7., 6., 7.]),
            // Preserve each ground model's footprint and height after scaling.
            ("base:loose-sticks", [-8., -8., -8.], [7., -4., 7.]),
            ("base:loose-stones", [-7., -8., -7.], [7., -4., 7.]),
            ("base:mushroom-bolete", [-5., -8., -5.], [5., 1., 5.]),
        ] {
            let (_, [layer]) = session.spawn_drop(code);
            let points = session
                .layer_mesh(layer)
                .attribute(Mesh::ATTRIBUTE_POSITION)
                .unwrap()
                .as_float3()
                .unwrap()
                .iter()
                .copied()
                .map(Vec3::from_array);
            assert_eq!(
                points.clone().reduce(Vec3::min),
                Some(Vec3::from(min) / 64.),
                "{code}"
            );
            assert_eq!(
                points.reduce(Vec3::max),
                Some(Vec3::from(max) / 64.),
                "{code}"
            );
        }
    }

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
            let vertices = session
                .layer_mesh(layer)
                .attribute(Mesh::ATTRIBUTE_POSITION)
                .unwrap()
                .as_float3()
                .unwrap();
            assert_eq!(vertices.len(), 24);
            // The mesher offsets the frame slightly beyond the pane on every face.
            let frame = vertices
                .iter()
                .all(|p| Vec3::from(*p).abs().max_element() > 0.125);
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

    /// Relight both glass meshes in place without flattening the face shades.
    #[test]
    fn drop_layers_follow_light() {
        let mut session = Harness::bundled(None);
        // Edit an already lit column so neither refresh can use the open-sky fallback.
        session.block(ChunkPos(IVec3::ZERO), BlockId::AIR);
        session.light(IVec2::ZERO);
        let (drop, layers) = session.spawn_drop::<2>("base:glass");
        let world = session.0.world();
        let original = layers.map(|e| world.get::<Mesh3d>(e).unwrap().clone());
        // An equal Transform reinserted alongside a new mesh still triggers propagation.
        let ticks = |world: &World| {
            layers.map(|id| {
                let entity = world.entity(id);
                (
                    entity.get_ref::<Transform>().unwrap().last_changed(),
                    entity
                        .get_ref::<MeshMaterial3d<TerrainMaterial>>()
                        .unwrap()
                        .last_changed(),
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
        let beside = |block| {
            TerrainEvent::Edit(BlockChanged {
                pos: BlockPos(IVec3::new(4, 5, 5)),
                block,
            })
        };
        session.0.world_mut().write_message(beside(torch));
        session.0.update();
        let world = session.0.world();
        assert_eq!(world.get::<Children>(drop).unwrap()[..], layers);
        let expected =
            [100, 50, 80, 80, 60, 60].map(|shade| [[60, 52, shade, 0]; 4]);
        let light = Uint8x4(expected.as_flattened().to_vec());
        for (&layer, old) in layers.iter().zip(&original) {
            assert_ne!(world.get::<Mesh3d>(layer).unwrap(), old);
            assert_eq!(
                session.layer_mesh(layer).attribute(Terrain::LIGHT).unwrap(),
                &light
            );
        }
        assert_eq!(ticks(world), stable, "relighting rewrote a layer");
        // Removing the torch must restore both original cached meshes.
        session.0.world_mut().write_message(beside(BlockId::AIR));
        session.0.update();
        assert_eq!(
            ticks(session.0.world()),
            stable,
            "restoring light rewrote a layer"
        );
        for (layer, old) in layers.into_iter().zip(original) {
            assert_eq!(session.0.world().get::<Mesh3d>(layer).unwrap(), &old);
        }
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

    /// Reflecting a crossed model swaps its diagonals while preserving RGB10.
    #[test]
    fn left_hand_swaps_crossed_plane_tags() {
        let Harness(app, _peer) = Harness::bundled(None);
        let world = app.world();
        let blocks = &world.resource::<ClientContent>().0.blocks;
        let tables =
            world.resource::<crate::ClientAssets>().atlas.tables(blocks);
        // Standalone packs can use the same crossed shape for a held model.
        let model = ChunkMeshes::of_block(
            blocks.id("base:flower-poppy").unwrap(),
            &tables.blocks,
            &ColumnTints::default(),
        );
        let shape = ItemShape {
            geometry: ItemGeometry::Model(model),
            grip: ItemGrip::Palm,
            anchor: Vec3::ZERO,
        };
        let mut meshes = Assets::default();
        for (side, marks) in [(Side::Right, [1, 2]), (Side::Left, [2, 1])] {
            let layers = shape.meshes(0, side, &mut meshes);
            let handle = layers[RenderLayer::Cutout as usize].as_ref().unwrap();
            let mesh = meshes.get(handle).unwrap();
            let Uint32(colors) = mesh.attribute(Mesh::ATTRIBUTE_COLOR).unwrap()
            else {
                panic!("expected packed plant colors");
            };
            assert_eq!(colors.len(), 8);
            for (plane, mark) in colors.as_chunks::<4>().0.iter().zip(marks) {
                assert_eq!(plane.map(|word| word >> 30), [mark; 4]);
                assert_eq!(plane.map(PackedTint::from), [PackedTint::WHITE; 4]);
            }
        }
    }

    /// A fixture with no item model must still use the original double-sided quad.
    #[test]
    fn model_free_drop_keeps_both_sprite_faces() {
        let mut session = Harness::new();
        let code = "base:stick";
        let (drop, [layer]) = session.spawn_drop(code);
        let world = session.0.world_mut();
        // The fixture clock is at zero, before any pickup spin is applied.
        let mut camera =
            world.query_filtered::<&Transform, With<WorldCamera>>();
        assert_eq!(
            world.get::<Transform>(drop).unwrap().rotation,
            camera.single(world).unwrap().rotation
        );
        let items = &world.resource::<ClientContent>().0.items;
        let path = &items.def(items.id(code).unwrap()).unwrap().texture;
        let uv = world.resource::<crate::ClientAssets>().atlas.uv(path);
        let ([u, v], [s, t]) = (uv.min, uv.max);
        let mesh = session.layer_mesh(layer);
        let h = 0.125;
        let white = u32::from(PackedTint::WHITE);
        assert_eq!(
            mesh.attribute(Mesh::ATTRIBUTE_POSITION).unwrap(),
            &Float32x3(vec![
                [-h, -h, 0.],
                [h, -h, 0.],
                [h, h, 0.],
                [-h, h, 0.]
            ])
        );
        // Compare the shader's decoded sprite corners with the CPU atlas.
        let Uint16x2(uvs) = mesh.attribute(Mesh::ATTRIBUTE_UV_0).unwrap()
        else {
            panic!("expected packed sprite UVs");
        };
        assert_eq!(
            uvs.iter()
                .map(|uv| uv.map(|v| f32::from(v) / 65_536.))
                .collect::<Vec<_>>(),
            [[u, t], [s, t], [s, v], [u, v]]
        );
        assert_eq!(
            mesh.attribute(Mesh::ATTRIBUTE_COLOR).unwrap(),
            &Uint32(vec![white; 4])
        );
        assert_eq!(
            mesh.attribute(Terrain::LIGHT).unwrap(),
            &Uint8x4(vec![[60, 0, 100, 0]; 4])
        );
        assert_eq!(
            mesh.indices().unwrap(),
            &Indices::U16(vec![0, 1, 2, 0, 2, 3, 2, 1, 0, 3, 2, 0])
        );
    }

    /// A water drop must retain the full animation strip, unlike a baked icon.
    #[test]
    fn water_drop_keeps_animation_frames() {
        let mut session = Harness::bundled(None);
        let (_, [layer]) = session.spawn_drop("base:water-fresh");
        let Uint8x4(light) =
            session.layer_mesh(layer).attribute(Terrain::LIGHT).unwrap()
        else {
            unreachable!()
        };
        assert_eq!(light.len(), 24);
        assert!(light.iter().all(|v| v[3] == 32));
    }

    /// Sprite overrides apply only in the UI, and tools and food have their own geometry.
    #[test]
    fn drops_use_three_dimensional_models() {
        let mut session = Harness::bundled(None);
        for code in [
            "base:torch",
            "base:torch-out",
            "base:fire-pit",
            "base:stone-axe",
            "base:stick",
            "base:bolete",
        ] {
            let (_, [layer]) = session.spawn_drop(code);
            session.assert_model_faces(layer);
        }
    }

    /// Planks keep the original six full tiles when standalone artwork is packed.
    #[test]
    fn planks_keep_model_faces() {
        let session = Harness::bundled(None);
        let world = session.0.world();
        let content = &world.resource::<ClientContent>().0;
        let visuals = world.resource::<ItemVisuals>();
        let layout = &world.resource::<crate::ClientAssets>().atlas;
        let planks = content.items.id("base:planks").unwrap();
        let def = content.items.def(planks).unwrap();
        let face = layout.uv(&def.texture);
        // Every model face must still use the complete, untinted planks tile.
        let ItemGeometry::Model(model) = &visuals.shapes[&planks].geometry
        else {
            panic!("expected a planks model");
        };
        let planks_mesh = &model[RenderLayer::Opaque];
        let ([u, v], [s, t]) = (face.min, face.max);
        assert_eq!(planks_mesh.face_count(), 6);
        assert_eq!(planks_mesh.uvs, [[u, t], [s, t], [s, v], [u, v]].repeat(6));
        assert_eq!(planks_mesh.colors, [u32::from(PackedTint::WHITE); 24]);
    }

    /// A late removal must not hide the replacement replica at the same block.
    #[test]
    fn pit_index_keeps_replacement() {
        let mut session = Harness::bundled(None);
        let world = session.0.world_mut();
        let pit = FirePit {
            pos: BlockPos(IVec3::ZERO),
            fuel_minutes: 1,
            rack: None,
        };
        let old = world.spawn(pit).id();
        let new = world.spawn(pit).id();
        world.despawn(old);
        assert_eq!(world.resource::<PitIndex>().0.get(&pit.pos), Some(&new));
        world.despawn(new);
        assert!(world.resource::<PitIndex>().0.is_empty());
    }

    /// Check spawn, lighting, stable transforms, cooking, emptying and pit despawn.
    #[test]
    fn rack_item_follows_component() {
        let mut session = Harness::bundled(None);
        let world = session.0.world_mut();
        let content = &world.resource::<ClientContent>().0;
        let lit = content.blocks.id("base:fire-pit-lit").unwrap();
        let raw = ItemStack::fresh(
            content.items.id("base:bolete").unwrap(),
            3,
            content,
        )
        .unwrap();
        let cooked = ItemStack::fresh(
            content.items.id("base:roasted-bolete").unwrap(),
            3,
            content,
        )
        .unwrap();
        let pos = BlockPos(IVec3::new(3, 4, 5));
        let pit = world
            .spawn(FirePit {
                pos,
                fuel_minutes: 120,
                rack: None,
            })
            .id();
        let mut items = world
            .query_filtered::<(Entity, &ItemMesh, &Transform), With<RackItem>>(
            );
        session.block(ChunkPos(IVec3::ZERO), lit);
        session.light(IVec2::ZERO);
        assert!(items.iter(session.0.world()).next().is_none());
        session.0.world_mut().get_mut::<FirePit>(pit).unwrap().rack =
            Some((raw, 30));
        session.0.update();
        let world = session.0.world();
        let (entity, key, transform) = items.single(world).unwrap();
        assert_eq!(key.item, raw.item);
        assert_eq!(key.level, world.resource::<ClientLight>().sample(pos));
        assert_eq!(key.level >> 4, 15);
        assert_eq!(transform.translation, Vec3::new(3.25, 4.5625, 5.75));
        // The same three-dimensional mushroom rests on the logs before and after cooking.
        session.assert_model_faces(world.get::<Children>(entity).unwrap()[0]);
        let original = *transform;
        session.0.insert_resource(
            bevy::time::TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_millis(125),
            ),
        );
        session.0.world_mut().get_mut::<FirePit>(pit).unwrap().rack =
            Some((cooked, 100));
        session.0.update();
        let (same, key, transform) = items.single(session.0.world()).unwrap();
        assert_eq!(same, entity);
        assert_eq!(key.item, cooked.item);
        session.assert_model_faces(
            session.0.world().get::<Children>(same).unwrap()[0],
        );
        assert_eq!(*transform, original);
        session.0.world_mut().get_mut::<FirePit>(pit).unwrap().rack = None;
        session.0.update();
        assert!(session.0.world().get_entity(entity).is_err());
        session.0.world_mut().get_mut::<FirePit>(pit).unwrap().rack =
            Some((raw, 0));
        session.0.update();
        let (display, ..) = items.single(session.0.world()).unwrap();
        session.0.world_mut().despawn(pit);
        // The relationship and index must clean up even without another playing frame.
        assert!(session.0.world().get_entity(display).is_err());
        assert!(session.0.world().resource::<PitIndex>().0.is_empty());
        assert!(items.iter(session.0.world()).next().is_none());
    }
}
