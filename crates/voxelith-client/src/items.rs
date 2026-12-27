//! Render replicated pickups using the terrain atlas, lightmap and floating origin.
use std::{collections::HashMap, f32::consts::TAU, mem};

use crate::session::SessionResources;
use bevy::{ecs::system::SystemParam, math::DVec3, prelude::*};
use voxelith_core::{
    BlockPos, BlockShape, Content, ItemGrip, ItemId, RenderLayer, ShapeBox,
    WeaponDef,
};
use voxelith_mesh::{ChunkMeshData, ChunkMeshes, ColumnTints};
use voxelith_protocol::{DroppedItem, ItemHeading, ItemPosition};
use voxelith_server::ServerPlugin;

use crate::{
    ClientLight, ClientSet, ClientState,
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
    shapes: HashMap<ItemLook, ItemShape>,
    // Left-handed geometry needs its own winding, but both views share each upload.
    meshes: HashMap<(ItemLook, u8, Side), ItemLayers<Handle<Mesh>>>,
}

/// An item and how far it is drawn, since a bow bends with its string.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ItemLook {
    pub(crate) item: ItemId,
    /// Zero for the item at rest, and then one for each of its models from slack to full.
    stage: usize,
}

impl From<ItemId> for ItemLook {
    /// Most things look the same all the time.
    fn from(item: ItemId) -> Self {
        Self { item, stage: 0 }
    }
}

impl ItemLook {
    /// Pick one of this many models. Only a full draw shows the last one.
    pub(crate) fn drawn(item: ItemId, models: usize, power: f32) -> Self {
        let stage = if power <= 0. {
            0
        } else if power >= 1. {
            models
        } else {
            let bent = power * models.saturating_sub(1) as f32;
            #[expect(clippy::cast_sign_loss, reason = "no power is negative")]
            let bent = bent as usize;
            models.min(1 + bent)
        };
        Self { item, stage }
    }
}

/// How a hand holds an item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Grip {
    Palm,
    Handle,
    /// By the middle of the limbs, with the string towards the body.
    Bow,
}

/// Keep attachment coordinates in the same units as the cached quarter-scale mesh.
struct ItemShape {
    model: ChunkMeshes,
    grip: Grip,
    anchor: Vec3,
}

// Align the cached handles and each replica's children with the terrain material slots.
type ItemLayers<T> = [Option<T>; RenderLayer::ALL.len()];

/// Keep motion and inherited visibility on the replica after moving its meshes to children.
#[derive(Component)]
#[require(Transform, Visibility)]
struct ItemMesh {
    look: ItemLook,
    level: u8,
    layers: ItemLayers<Entity>,
}

// Only the source of the item ID differs between pickups and resting items.
type ItemSource = AnyOf<(&'static DroppedItem, &'static RestingItem)>;

/// An item that lies still in the world, such as the food on a rack, for nobody to pick up.
#[derive(Component, PartialEq)]
pub(crate) struct RestingItem {
    pub item: ItemId,
    /// The size compared to that of a dropped item.
    pub scale: f32,
}

impl RestingItem {
    /// Give an item the size of a block, as if it stood there or lay in a hand.
    pub(crate) const FULL: f32 = 4.;
}

// Everything that decides where an item in the world appears.
type ShownItem = (
    Entity,
    &'static ItemPosition,
    Option<&'static RestingItem>,
    Option<&'static ItemHeading>,
    Option<&'static mut Trail>,
    &'static mut Transform,
);

/// Where a thrown weapon appears, which follows the server without its steps of a tick.
#[derive(Component)]
struct Trail {
    shown: DVec3,
    /// Where the server last had it, and how fast it has to go there.
    goal: DVec3,
    speed: f64,
}

impl From<DVec3> for Trail {
    /// Appear at once where it is.
    fn from(place: DVec3) -> Self {
        Self {
            shown: place,
            goal: place,
            speed: 0.,
        }
    }
}

impl Trail {
    // Its tip goes this far into the surface that its small collision box touches.
    const DEPTH: f32 = 0.1;

    /// Catch up with the server within a tick, but never faster than needed.
    fn follow(&mut self, pos: DVec3, dt: f32) {
        if self.goal != pos {
            self.goal = pos;
            // The way left shrinks with every frame, but the speed has to last until then.
            let way = self.shown.distance(pos);
            self.speed = f64::from(WeaponDef::THROW_SPEED)
                .max(way / ServerPlugin::TICK.as_secs_f64());
        }
        self.shown = self.shown.move_towards(pos, self.speed * f64::from(dt));
    }

    /// Lay the shaft along its flight, with the tip just inside whatever stopped it.
    fn place(&self, heading: Vec3, origin: &RenderOrigin) -> Transform {
        let back = 0.5 - ItemShape::HALF - Self::DEPTH;
        let center = origin.relative(self.shown) - heading * back;
        Transform::from_translation(center)
            .with_rotation(Quat::from_rotation_arc(Vec3::Y, heading))
            .with_scale(Vec3::splat(RestingItem::FULL))
    }
}

impl ItemVisuals {
    // Seconds per full pickup turn and per bob cycle; both divide Bevy's
    // 3600 s wrap period so the wrapped clock never causes a visible jump.
    const SPIN_PERIOD: f32 = 6.;
    const BOB_PERIOD: f32 = 3.;
    // Depths in blocks, two texels for a whole picture and one for a single stalk.
    const PICTURE: f32 = 1. / 16.;
    const STALK: f32 = 1. / 32.;

    /// Resolve isolated models and thick pictures once per negotiated item table.
    pub(crate) fn new(
        content: &Content,
        atlas: &AtlasLayout,
        tables: &BlockTables,
    ) -> Self {
        // Use the same neutral climate and terrain geometry as the baked icons.
        let tints = ColumnTints::neutral(content.blocks.colormaps());
        // Pictures and cards have no body of their own.
        let thicken = |model: &mut ChunkMeshes, depth| {
            let pictures = mem::take(&mut model[RenderLayer::Foliage]);
            model[RenderLayer::Cutout] = atlas.thicken(&pictures, depth);
        };
        let shapes = content.items.iter().map(|(id, def)| {
            // A flat UI override must never replace a world model, including the torch.
            // Icons, plants and the cards of a model would vanish when seen from
            // the side, so each case also names their depth.
            let (mut model, shape, depth) = if let Some(model) = &def.model {
                let mesh = ChunkMeshes::of_item(model, |path| atlas.uv(path));
                (mesh, Some(&model.shape), Some(Self::STALK))
            } else if let Some(block) = def.block {
                let mesh = ChunkMeshes::of_block(block, &tables.blocks, &tints);
                let def =
                    content.blocks.def(block).expect("registered block item");
                // The spines of a cactus stay flat, as in the world.
                let depth = def.shape.is_plant().then_some(Self::PICTURE);
                (mesh, Some(&def.shape), depth)
            } else {
                let mut mesh = ChunkMeshes::default();
                mesh[RenderLayer::Foliage] = atlas.uv(&def.texture).into();
                (mesh, None, Some(Self::PICTURE))
            };
            if let Some(depth) = depth {
                thicken(&mut model, depth);
            }
            let grip = match def.grip {
                _ if def.bow.is_some() => Grip::Bow,
                ItemGrip::Palm => Grip::Palm,
                ItemGrip::Handle => Grip::Handle,
            };
            (id.into(), ItemShape::new(model, grip, shape))
        });
        // A drawn bow stays in the same hand, so it only needs its other models.
        let bent = content.items.iter().flat_map(|(item, def)| {
            (1..).zip(&def.drawn).map(move |(stage, model)| {
                let mut mesh =
                    ChunkMeshes::of_item(model, |path| atlas.uv(path));
                thicken(&mut mesh, Self::STALK);
                (
                    ItemLook { item, stage },
                    ItemShape::new(mesh, Grip::Bow, Some(&model.shape)),
                )
            })
        });
        let shapes = shapes.chain(bent).collect();
        Self {
            shapes,
            meshes: HashMap::new(),
        }
    }

    /// Let pickups spin and bob, while resting items only follow the render origin and
    /// thrown weapons point where they fly.
    fn animate(
        mut commands: Commands<'_, '_>,
        time: Res<'_, Time>,
        origin: Res<'_, RenderOrigin>,
        mut items: Query<'_, '_, ShownItem, With<ItemMesh>>,
    ) {
        let elapsed = time.elapsed_secs_wrapped();
        let spin = Quat::from_rotation_y(elapsed / Self::SPIN_PERIOD * TAU);
        // Keep the bottom of a resting cube above the terrain throughout the bob.
        let phase = elapsed / Self::BOB_PERIOD * TAU;
        let bob = Vec3::Y * (0.04 * (1. + phase.sin()));
        for (id, position, resting, heading, trail, mut transform) in &mut items
        {
            if let Some(heading) = heading {
                let mut first = Trail::from(position.0);
                let trail = if let Some(trail) = trail {
                    let trail = trail.into_inner();
                    trail.follow(position.0, time.delta_secs());
                    trail
                } else {
                    commands.entity(id).insert(Trail::from(position.0));
                    &mut first
                };
                transform.set_if_neq(trail.place(heading.0, &origin));
                continue;
            }
            let mut next =
                Transform::from_translation(origin.relative(position.0));
            if let Some(resting) = resting {
                next.scale = Vec3::splat(resting.scale);
            } else {
                next.translation += bob;
                next.rotation = spin;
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
                (_, Some(resting)) => resting.item,
                _ => continue,
            };
            let cell = BlockPos(position.0.floor().as_ivec3());
            // The transform already lives on the parent.
            renderer.display(entity, Some(id.into()), light.sample(cell), None);
        }
    }

    /// Replace only the layer children this renderer owns, preserving the joint or replica.
    pub(crate) fn display(
        &mut self,
        entity: Entity,
        item: Option<ItemLook>,
        level: u8,
        hand: Option<Hand>,
    ) {
        let previous = self.attached.get(entity).ok();
        let Some(look) = item else {
            // An empty hand keeps its sleeve but no stale item or light cache key.
            if let Some(old) = previous {
                for child in old.layers.into_iter().flatten() {
                    self.commands.entity(child).despawn();
                }
                self.commands.entity(entity).remove::<ItemMesh>();
            }
            return;
        };
        if previous.is_some_and(|old| (old.look, old.level) == (look, level)) {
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
            .entry((look, level, side))
            .or_insert_with(|| shape.meshes(level, side, &mut self.meshes));
        // A relight never changes the grip. Compute it lazily only when a layer needs placement.
        let relight = previous.is_some_and(|old| old.look == look);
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
                // Even a reused layer can change between a palm item and a tool.
                self.commands.entity(*child).insert((mesh, transform()));
            } else if let Some(child) = slot.take() {
                self.commands.entity(child).despawn();
            }
        }
        self.commands.entity(entity).insert(ItemMesh {
            look,
            level,
            layers,
        });
    }
}

impl ItemShape {
    // Fit the mesh to the pickup box in render precision.
    const HALF: f32 = ItemPosition::HALF as f32;

    /// Find the point of the model that the hand holds.
    fn new(model: ChunkMeshes, grip: Grip, shape: Option<&BlockShape>) -> Self {
        let anchor = match grip {
            // Scaling a palm item must leave its bottom in contact with the hand.
            Grip::Palm => Vec3::NEG_Y * Self::HALF,
            Grip::Handle => Self::shaft(shape, 3, |part| {
                // Prefer the longest vertical piece at the grip.
                part.max[1] - part.min[1]
            }),
            // The limbs lie in front of the string.
            Grip::Bow => Self::shaft(shape, 8, |part| {
                ShapeBox::FULL.max[2] - part.min[2]
            }),
        };
        Self {
            model,
            grip,
            anchor,
        }
    }

    /// Find the best piece at a height in sixteenths without letting the head pull an
    /// asymmetric tool off centre.
    fn shaft(
        shape: Option<&BlockShape>,
        height: u8,
        rank: impl Fn(&ShapeBox) -> u8,
    ) -> Vec3 {
        // A bare picture uses its centre line.
        let shaft = shape
            .into_iter()
            .flat_map(BlockShape::boxes)
            .filter(|part| part.min[1] <= height && height < part.max[1])
            .max_by_key(|part| rank(part));
        let (x, z) = shaft.map_or((8., 8.), |part| {
            let [x, _, z] = part.min;
            let [u, _, v] = part.max;
            (f32::from(x + u) * 0.5, f32::from(z + v) * 0.5)
        });
        let point = Vec3::new(x, f32::from(height), z);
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
            let source = &self.model[layer];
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
                .map(|&[_, _, shade, motion]| [sky, block, shade, motion])
                .collect();
            let mut data = ChunkMeshData::builder()
                .positions(positions)
                .uvs(source.uvs.clone())
                .colors(source.colors.clone())
                .light(light)
                .indices(source.indices.clone())
                .build();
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
    use voxelith_core::{BlockId, ChunkPos, ItemStack};
    use voxelith_mesh::PackedTint;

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

        /// A body needs faces along three independent axes, unlike a flat picture.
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

    /// Spears and faster arrows glide evenly along their flight in full size, arrive within
    /// a tick, and stop with the tip in the wall.
    #[test]
    fn thrown_weapons_point_where_they_fly() {
        use bevy::time::TimeUpdateStrategy;
        // A spear does more than a block in a tick, a half and a full draw less and more.
        for (code, blocks) in
            [("stone-spear", 1.1), ("arrow", 0.9), ("arrow", 1.5)]
        {
            let mut session = Harness::bundled(None);
            let half = ServerPlugin::TICK / 2;
            session
                .0
                .insert_resource(TimeUpdateStrategy::ManualDuration(half));
            let (drop, _) = session.spawn_drop::<1>(&format!("base:{code}"));
            let start = DVec3::new(3.5, 5.125, 5.5);
            let step = DVec3::X * blocks;
            let world = session.0.world_mut();
            world.entity_mut(drop).insert(ItemHeading(Vec3::X));
            session.0.update();
            let world = session.0.world_mut();
            world.entity_mut(drop).insert(ItemPosition(start + step));
            let tips = [0, 1, 2].map(|_| {
                session.0.update();
                let shown = session.0.world().get::<Transform>(drop).unwrap();
                let shaft = shown.transform_point(Vec3::Y * ItemShape::HALF)
                    - shown.transform_point(Vec3::NEG_Y * ItemShape::HALF);
                // As long as a block, and without any spin or bob.
                assert!(shaft.abs_diff_eq(Vec3::X, 1e-5), "{shaft}");
                shown.transform_point(Vec3::Y * ItemShape::HALF)
            });
            // The box of the item touches the wall an eighth of a block before its centre.
            let depth = ItemShape::HALF + Trail::DEPTH;
            // Nothing flies slower than a spear.
            let first = blocks.max(1.1) / 2.;
            for (tip, way) in tips.into_iter().zip([first, blocks, blocks]) {
                let at = (start + DVec3::X * way).as_vec3() + Vec3::X * depth;
                assert!(tip.abs_diff_eq(at, 1e-3), "{tip} instead of {at}");
            }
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
            model,
            grip: Grip::Palm,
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

    /// An icon keeps its size and gains a body, which turns like every other drop.
    #[test]
    fn model_free_drop_is_two_pixels_thick() {
        let mut session = Harness::new();
        let code = "base:stick";
        let (drop, [layer]) = session.spawn_drop(code);
        let world = session.0.world();
        // The fixture clock is at zero, before any pickup spin is applied.
        assert_eq!(
            world.get::<Transform>(drop).unwrap().rotation,
            Quat::IDENTITY
        );
        let items = &world.resource::<ClientContent>().0.items;
        let path = &items.def(items.id(code).unwrap()).unwrap().texture;
        let uv = world.resource::<crate::ClientAssets>().atlas.uv(path);
        let ([u, v], [s, t]) = (uv.min, uv.max);
        // Compare what the shader decodes with the CPU atlas.
        let slab = Terrain::unpack(session.layer_mesh(layer));
        // Drops are a quarter as large as blocks, so two of 32 pixels measure 1/64.
        let (h, front) = (0.125, 1. / 128.);
        assert_eq!(
            slab.positions[..4],
            [
                [-h, -h, front],
                [h, -h, front],
                [h, h, front],
                [-h, h, front]
            ]
        );
        assert_eq!(slab.uvs[..4], [[u, t], [s, t], [s, v], [u, v]]);
        assert_eq!(slab.light[..8], [[60, 0, 100, 0]; 8]);
        assert!(slab.colors.iter().all(|&color| color == PackedTint::WHITE));
        for [_, _, z] in &slab.positions {
            assert_eq!(z.abs(), front);
        }
        // The rim closes the slab on all sides.
        session.assert_model_faces(layer);
    }

    /// Plants are as thick as icons, so none of them vanishes when it turns sideways.
    #[test]
    fn plants_have_a_body() {
        let session = Harness::bundled(None);
        let world = session.0.world();
        let content = &world.resource::<ClientContent>().0;
        let visuals = world.resource::<ItemVisuals>();
        let mut plants = 0;
        for (id, def) in content.items.iter() {
            let block = def.block.and_then(|block| content.blocks.def(block));
            let Some(block) = block.filter(|block| block.shape.is_plant())
            else {
                continue;
            };
            let model = &visuals.shapes[&id.into()].model;
            // A closed body needs no layer that shows the back of its faces.
            for layer in RenderLayer::ALL {
                let empty = model[layer].indices.is_empty();
                assert_eq!(empty, layer != RenderLayer::Cutout, "{}", def.code);
            }
            let cards = block.art.models.iter().map(|model| model.0.len());
            let faces = model[RenderLayer::Cutout].positions.as_chunks().0;
            assert!(faces.len() > 2 * cards.max().unwrap(), "{}", def.code);
            // Both faces and the whole rim of a body face away from each other.
            let areas = faces.iter().map(|corners: &[_; 4]| {
                let [a, b, _, d] = corners.map(Vec3::from_array);
                (b - a).cross(d - a)
            });
            assert!(areas.sum::<Vec3>().length() < 1e-4, "{}", def.code);
            plants += 1;
        }
        assert!(plants > 0);
    }

    /// Loose stalks are thin bodies of their own texture around the boxes of a model.
    #[test]
    fn cards_of_a_model_have_a_body() {
        let session = Harness::bundled(None);
        let world = session.0.world();
        let items = &world.resource::<ClientContent>().0.items;
        let visuals = world.resource::<ItemVisuals>();
        let atlas = &world.resource::<crate::ClientAssets>().atlas;
        let mut stalks = 0;
        let models = items.iter().flat_map(|(item, def)| {
            let models = def.model.as_deref().into_iter().chain(&def.drawn);
            let looks = (0..).map(move |stage| ItemLook { item, stage });
            looks
                .zip(models)
                .map(move |(look, model)| (look, model, def))
        });
        for (look, model, def) in models {
            let layers = &visuals.shapes[&look].model;
            // The boxes stay on their layer, and nothing needs the backs of its faces.
            assert!(!layers[RenderLayer::Opaque].indices.is_empty());
            assert!(layers[RenderLayer::Foliage].indices.is_empty());
            let body = &layers[RenderLayer::Cutout];
            let cards = model.cards.iter().flat_map(|cards| &cards.0);
            assert_eq!(body.indices.is_empty(), model.cards.is_none());
            // Every texel comes from the sheets of the cards.
            let tiles: Vec<_> =
                cards.clone().map(|card| atlas.uv(&card.texture)).collect();
            let inside = |uv: &[f32; 2]| {
                let at = Vec2::from(*uv);
                tiles.iter().any(|tile| {
                    let [low, high] = [tile.min, tile.max].map(Vec2::from);
                    at.cmpge(low).all() && at.cmple(high).all()
                })
            };
            assert!(body.uvs.iter().all(inside), "{}", def.code);
            let faces = body.positions.as_chunks::<4>().0;
            for card in cards {
                let [a, b, _, d] = card.corners;
                let normal = (b - a).cross(d - a).normalize();
                for side in [normal, -normal] {
                    let face = card.corners.map(|corner| corner + side / 64.);
                    let drawn = faces.iter().any(|quad| {
                        face.iter().all(|corner| {
                            let mut quad = quad.iter().copied().map(Vec3::from);
                            quad.any(|at| at.abs_diff_eq(*corner, 1e-5))
                        })
                    });
                    assert!(drawn, "{} {:?}", def.code, card.corners);
                }
                stalks += 1;
            }
        }
        assert!(stalks > 0);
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
        let planks_mesh =
            &visuals.shapes[&planks.into()].model[RenderLayer::Opaque];
        let ([u, v], [s, t]) = (face.min, face.max);
        assert_eq!(planks_mesh.indices.len(), 6 * 6);
        assert_eq!(planks_mesh.uvs, [[u, t], [s, t], [s, v], [u, v]].repeat(6));
        assert_eq!(planks_mesh.colors, [PackedTint::WHITE; 24]);
    }

    /// A bow bends step by step, and only a full draw shows its last model.
    #[test]
    fn power_picks_the_drawn_model() {
        let item = ItemId(3);
        for (models, power, stage) in [
            (3, 0., 0),
            (3, 0.01, 1),
            (3, 0.49, 1),
            (3, 0.51, 2),
            (3, 0.99, 2),
            (3, 1., 3),
            (1, 0.5, 1),
            (0, 1., 0),
        ] {
            let look = ItemLook::drawn(item, models, power);
            assert_eq!(look, ItemLook { item, stage }, "{models} {power}");
        }
        assert_eq!(ItemLook::from(item).stage, 0);
    }
}
