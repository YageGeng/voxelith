//! Render replicated pickups using the terrain atlas, lightmap and floating origin.
use std::{collections::HashMap, f32::consts::TAU};

use crate::session::SessionResources;
use bevy::{ecs::system::SystemParam, prelude::*};
use voxelith_core::{
    BlockPos, BlockShape, Content, ItemGrip, ItemId, RenderLayer,
};
use voxelith_mesh::{
    ChunkMeshData, ChunkMeshes, ColumnTints, PackedTint, UvRect,
};
use voxelith_protocol::{DroppedItem, ItemPosition};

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
        app.session_cleanup::<ItemVisuals>().add_systems(
            Update,
            (ItemRenderer::attach, ItemVisuals::animate)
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

// Only the source of the item ID differs between pickups and resting items.
type ItemSource = AnyOf<(&'static DroppedItem, &'static RestingItem)>;

/// An item that lies still in the world, such as the food on a rack, for nobody to pick up.
#[derive(Component, PartialEq)]
pub(crate) struct RestingItem(pub ItemId);

impl ItemVisuals {
    // Seconds per full pickup turn and per bob cycle; both divide Bevy's
    // 3600 s wrap period so the wrapped clock never causes a visible jump.
    const SPIN_PERIOD: f32 = 6.;
    const BOB_PERIOD: f32 = 3.;

    /// Resolve isolated models and sprite rectangles once per negotiated item table.
    pub(crate) fn new(
        content: &Content,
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
        Self {
            shapes,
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
            (&ItemMesh, &ItemPosition, Has<RestingItem>, &mut Transform),
        >,
    ) {
        let elapsed = time.elapsed_secs_wrapped();
        let spin = Quat::from_rotation_y(elapsed / Self::SPIN_PERIOD * TAU);
        // Keep the bottom of a resting cube above the terrain throughout the bob.
        let phase = elapsed / Self::BOB_PERIOD * TAU;
        let bob = Vec3::Y * (0.04 * (1. + phase.sin()));
        for (key, position, resting, mut transform) in &mut items {
            // A resting sprite still faces the camera but never inherits pickup spin or bob.
            let mut next =
                Transform::from_translation(origin.relative(position.0));
            if matches!(
                visuals.shapes.get(&key.item).map(|shape| &shape.geometry),
                Some(ItemGeometry::Sprite(_))
            ) {
                next.rotation = camera.rotation;
            }
            if !resting {
                next.translation += bob;
                next.rotation *= spin;
            }
            transform.set_if_neq(next);
        }
    }
}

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
        items: Query<'_, '_, (Entity, ItemSource, &ItemPosition)>,
    ) {
        for (entity, (drop, resting), position) in &items {
            let id = match (drop, resting) {
                (Some(drop), _) => drop.stack.item,
                (_, Some(resting)) => resting.0,
                _ => continue,
            };
            let cell = BlockPos(position.0.floor().as_ivec3());
            // The transform already lives on the parent.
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
    // Fit the mesh to the pickup box in render precision.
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
                        .map(|&[_, _, shade, motion]| {
                            [sky, block, shade, motion]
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
                        .colors(vec![PackedTint::WHITE; 4])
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
    use bevy::mesh::Indices;
    use voxelith_core::{BlockId, ChunkPos, ItemStack};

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
                    ItemPosition(bevy::math::DVec3::new(3.5, 5.125, 5.5)),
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
            let mesh = Terrain::unpack(self.layer_mesh(layer));
            let mut axes = Vec3::ZERO;
            for corners in mesh.indices.as_chunks::<3>().0 {
                let [a, b, c] =
                    corners.map(|i| Vec3::from(mesh.positions[i as usize]));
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
            let mesh = Terrain::unpack(session.layer_mesh(layer));
            let points = mesh.positions.iter().copied().map(Vec3::from_array);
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
            let vertices = Terrain::unpack(session.layer_mesh(layer)).positions;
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
        let beside = |block: BlockId| {
            Harness::edit(BlockPos(IVec3::new(4, 5, 5)), block)
        };
        session.0.world_mut().write_message(beside(torch));
        session.0.update();
        let world = session.0.world();
        assert_eq!(world.get::<Children>(drop).unwrap()[..], layers);
        let expected =
            [100, 50, 80, 80, 60, 60].map(|shade| [[60, 52, shade, 0]; 4]);
        for (&layer, old) in layers.iter().zip(&original) {
            assert_ne!(world.get::<Mesh3d>(layer).unwrap(), old);
            assert_eq!(
                Terrain::unpack(session.layer_mesh(layer)).light,
                expected.as_flattened()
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

    /// A mirrored cactus keeps the front of its faces and the place of its spines.
    #[test]
    fn left_hand_mirrors_cards_and_faces() {
        let Harness(app, _peer) = Harness::bundled(None);
        let world = app.world();
        let blocks = &world.resource::<ClientContent>().0.blocks;
        let tables =
            world.resource::<crate::ClientAssets>().atlas.tables(blocks);
        let model = ChunkMeshes::of_block(
            blocks.id("base:cactus").unwrap(),
            &tables.blocks,
            &ColumnTints::default(),
        );
        let shape = ItemShape {
            geometry: ItemGeometry::Model(model),
            grip: ItemGrip::Palm,
            anchor: Vec3::ZERO,
        };
        let mut meshes = Assets::default();
        for layer in [RenderLayer::Opaque, RenderLayer::Foliage] {
            // Collect the triangles of both hands with their facing directions.
            let [right, left] = [Side::Right, Side::Left].map(|side| {
                let layers = shape.meshes(0, side, &mut meshes);
                let handle = layers[layer as usize].as_ref().unwrap();
                let mesh = Terrain::unpack(meshes.get(handle).unwrap());
                let triangles = mesh.indices.as_chunks::<3>().0.iter();
                let faces = triangles.map(|corners| {
                    let [a, b, c] =
                        corners.map(|i| Vec3::from(mesh.positions[i as usize]));
                    ((a + b + c) / 3., (b - a).cross(c - a))
                });
                faces.collect::<Vec<_>>()
            });
            assert_eq!(right.len(), left.len());
            let mirror = Vec3::new(-1., 1., 1.);
            for ((at, normal), (other, turned)) in right.iter().zip(&left) {
                assert!((at * mirror).abs_diff_eq(*other, 1e-3));
                assert!((normal * mirror).abs_diff_eq(*turned, 1e-4));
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
        // Compare what the shader decodes with the CPU atlas.
        let sprite = Terrain::unpack(mesh);
        assert_eq!(
            sprite.positions,
            [[-h, -h, 0.], [h, -h, 0.], [h, h, 0.], [-h, h, 0.]]
        );
        assert_eq!(sprite.uvs, [[u, t], [s, t], [s, v], [u, v]]);
        assert_eq!(sprite.colors, [PackedTint::WHITE; 4]);
        assert_eq!(sprite.light, [[60, 0, 100, 0]; 4]);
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
        let light = Terrain::unpack(session.layer_mesh(layer)).light;
        assert_eq!(light.len(), 24);
        assert!(light.iter().all(|v| 1 << v[3] == 32));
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
        assert_eq!(planks_mesh.indices.len(), 6 * 6);
        assert_eq!(planks_mesh.uvs, [[u, t], [s, t], [s, v], [u, v]].repeat(6));
        assert_eq!(planks_mesh.colors, [PackedTint::WHITE; 24]);
    }
}
