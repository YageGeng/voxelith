//! Render replicated pickups using the terrain atlas, lightmap and floating origin.
use std::{collections::HashMap, f32::consts::TAU};

use crate::session::SessionResources;
use bevy::{math::DVec3, prelude::*};
use voxelith_core::{BlockPos, Content, Face, ItemId, RenderLayer, TintSample};
use voxelith_mesh::{ChunkMeshData, PackedTint, UvRect};
use voxelith_protocol::{DroppedItem, FirePit, ItemPosition};

use crate::{
    ClientLight, ClientSet, ClientState,
    atlas::{AtlasLayout, BlockTables},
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
                (RackItem::sync, ItemVisuals::attach, ItemVisuals::animate)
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
    meshes: HashMap<(ItemId, u8), Handle<Mesh>>,
}

enum ItemShape {
    Cube(RenderLayer, [(UvRect, PackedTint); 6]),
    Sprite(UvRect),
}

#[derive(Component, PartialEq)]
struct ItemMesh(ItemId, u8);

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

    /// Resolve atlas rectangles once while the handshake still owns the layout.
    pub(crate) fn new(
        content: &Content,
        pit: voxelith_core::BlockId,
        atlas: &AtlasLayout,
        tables: &BlockTables,
    ) -> Self {
        let shapes = content
            .items
            .iter()
            .map(|(id, def)| {
                // A sprite override must also drive pickups and rack displays.
                let shape = match def.cube_block(&content.blocks) {
                    Some(block) => {
                        let row = tables
                            .blocks
                            .get(usize::from(block.0))
                            .and_then(Option::as_ref)
                            .expect("negotiated block item");
                        ItemShape::cube(row, content)
                    },
                    None => ItemShape::Sprite(atlas.uv(&def.texture)),
                };
                (id, shape)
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

    /// Prefer a tinted face for grass, otherwise use the registry's north face convention.
    pub(crate) fn icons(
        &self,
    ) -> impl Iterator<Item = (ItemId, RenderLayer, UvRect, PackedTint)> {
        self.shapes.iter().map(|(&id, shape)| match shape {
            ItemShape::Cube(layer, faces) => {
                let &(uv, color) = faces
                    .iter()
                    .find(|(_, color)| *color != PackedTint::WHITE)
                    .or_else(|| faces.get(Face::North as usize))
                    .expect("cube includes a north face");
                (id, *layer, uv, color)
            },
            ItemShape::Sprite(uv) => {
                (id, RenderLayer::Cutout, *uv, PackedTint::WHITE)
            },
        })
    }

    /// Resample stationary items when a roof changes or a column finishes lighting.
    fn attach(
        mut commands: Commands<'_, '_>,
        mut visuals: ResMut<'_, Self>,
        mut meshes: ResMut<'_, Assets<Mesh>>,
        terrain: Res<'_, Terrain>,
        light: Res<'_, ClientLight>,
        items: Query<
            '_,
            '_,
            (Entity, ItemSource, &ItemPosition, Option<&ItemMesh>),
        >,
    ) {
        let Self {
            shapes,
            meshes: cache,
            ..
        } = &mut *visuals;
        for (entity, (drop, rack), position, previous) in &items {
            // Both sources use identical geometry, material and light cache keys.
            let id = match (drop, rack) {
                (Some(drop), _) => drop.stack.item,
                (_, Some(rack)) => rack.0,
                _ => continue,
            };
            let cell = BlockPos(position.0.floor().as_ivec3());
            // A torch edit can change only the high nibble of a stationary drop.
            let level = light.sample(cell);
            let key = ItemMesh(id, level);
            if previous == Some(&key) {
                continue;
            }
            let Some(shape) = shapes.get(&id) else {
                continue;
            };
            let handle = cache
                .entry((id, level))
                .or_insert_with(|| meshes.add(shape.mesh(level)));
            let layer = match shape {
                ItemShape::Cube(layer, _) => *layer,
                ItemShape::Sprite(_) => RenderLayer::Cutout,
            };
            let mut replica = commands.entity(entity);
            replica.insert((key, Mesh3d(handle.clone())));
            terrain.bind(&mut replica, layer);
        }
    }

    /// Anchor sprites to camera orientation before spinning both shapes about their local Y.
    fn animate(
        time: Res<'_, Time>,
        origin: Res<'_, RenderOrigin>,
        visuals: Res<'_, Self>,
        camera: Single<'_, '_, &Transform, (With<Camera3d>, Without<ItemMesh>)>,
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
            if matches!(visuals.shapes.get(&key.0), Some(ItemShape::Sprite(_)))
            {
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

impl ItemShape {
    // Use the same half extent for mesh generation and rack placement.
    const HALF: f32 = 0.125;

    /// Match the terrain face mask using a climate midpoint without season or frost.
    fn cube(row: &voxelith_mesh::MeshBlock, content: &Content) -> Self {
        let mut faces = row.uvs.map(|uv| (uv, PackedTint::WHITE));
        if let Some(tint) = row.tint {
            let map = content
                .blocks
                .colormaps()
                .get(usize::from(tint.colormap.0))
                .expect("registered colormap");
            // Items have no climate column. Use the middle of -20..35 C and 0..1 rainfall.
            let neutral = TintSample::builder()
                .mean_temperature(7.5)
                .rainfall(0.5)
                .season(default())
                .seasonal_temperature(7.5)
                .build();
            let color = PackedTint::from(map.sample_with(neutral));
            for ((_, face), tinted) in faces.iter_mut().zip(tint.faces) {
                if tinted {
                    *face = color;
                }
            }
        }
        Self::Cube(row.layer, faces)
    }

    /// Emit centered quarter-block geometry with packed tint and both light channels.
    fn mesh(&self, level: u8) -> Mesh {
        let mut data = ChunkMeshData::default();
        match self {
            Self::Cube(_, faces) => {
                for (face, &(uv, tint)) in Face::ALL.into_iter().zip(faces) {
                    let normal = face.normal().as_vec3();
                    let right = match face {
                        Face::Up | Face::Down => Vec3::X,
                        _ => Vec3::Y.cross(normal),
                    };
                    Self::quad(
                        &mut data,
                        normal,
                        right,
                        normal.cross(right),
                        uv,
                        tint,
                    );
                }
            },
            Self::Sprite(uv) => {
                // Reverse winding on the back so the cutout remains visible during rotation.
                Self::quad(
                    &mut data,
                    Vec3::ZERO,
                    Vec3::X,
                    Vec3::Y,
                    *uv,
                    PackedTint::WHITE,
                );
                data.indices.extend([2, 1, 0, 3, 2, 0]);
            },
        }
        let count = data.positions.len();
        // Item artwork is static and receives no face shade or ambient occlusion.
        // Repeat a single sample in all four corners of the terrain light average.
        data.light.resize(
            count,
            [
                (level & voxelith_light::ChunkLight::MAX) * 4,
                (level >> 4) * 4,
                100,
                0,
            ],
        );
        Terrain::mesh(data)
    }

    /// Project one outward-facing rectangle with image V pointing down.
    fn quad(
        data: &mut ChunkMeshData,
        center: Vec3,
        right: Vec3,
        up: Vec3,
        uv: UvRect,
        tint: PackedTint,
    ) {
        let i = data.positions.len() as u32;
        let [u, v] = uv.min;
        let [s, t] = uv.max;
        data.positions.extend(
            [
                center - right - up,
                center + right - up,
                center + right + up,
                center - right + up,
            ]
            .map(|p| (p * Self::HALF).to_array()),
        );
        // Keep untinted soil sides distinct from the grass top.
        data.colors.extend([u32::from(tint); 4]);
        data.uvs.extend([[u, t], [s, t], [s, v], [u, v]]);
        data.indices.extend([i, i + 1, i + 2, i, i + 2, i + 3]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ClientContent, tests::Harness};
    use voxelith_core::{ChunkPos, ItemStack};

    /// UI slots must use the same sprite rectangles as pickups and rack displays.
    #[test]
    fn fire_items_use_sprite_icons_and_planks_keep_cube_faces() {
        let session = Harness::bundled(None);
        let world = session.0.world();
        let content = &world.resource::<ClientContent>().0;
        let visuals = world.resource::<ItemVisuals>();
        let layout = crate::atlas::Atlas::from(content).pack().unwrap().layout;
        for code in ["base:torch", "base:torch-out", "base:fire-pit"] {
            let id = content.items.id(code).unwrap();
            let uv = layout.uv(&content.items.def(id).unwrap().texture);
            assert!(
                matches!(visuals.shapes[&id], ItemShape::Sprite(rect) if rect == uv),
                "{code}"
            );
            assert_eq!(
                visuals.icons().find(|icon| icon.0 == id),
                Some((id, RenderLayer::Cutout, uv, PackedTint::WHITE))
            );
        }
        let planks = content.items.id("base:planks").unwrap();
        assert!(matches!(visuals.shapes[&planks], ItemShape::Cube(..)));
        let face = layout.uv(&content.items.def(planks).unwrap().texture);
        assert_eq!(
            visuals.icons().find(|icon| icon.0 == planks),
            Some((planks, RenderLayer::Opaque, face, PackedTint::WHITE))
        );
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
        assert_eq!(key.0, raw.item);
        assert_eq!(key.1, world.resource::<ClientLight>().sample(pos));
        assert_eq!(key.1 >> 4, 15);
        assert_eq!(transform.translation, Vec3::new(3.25, 4.5625, 5.75));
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
        assert_eq!(key.0, cooked.item);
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
