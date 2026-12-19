//! Render replicated pickups using the terrain atlas, lightmap and floating origin.
use std::{collections::HashMap, f32::consts::TAU};

use bevy::prelude::*;
use voxelith_core::{BlockPos, Content, Face, ItemId, RenderLayer, TintSample};
use voxelith_mesh::{ChunkMeshData, PackedTint, UvRect};
use voxelith_protocol::{DroppedItem, ItemPosition};

use crate::{
    ClientLight, ClientSet, ClientState,
    atlas::{AtlasLayout, BlockTables},
    render::{RenderOrigin, Terrain},
};

pub(crate) struct ItemPlugin;

impl Plugin for ItemPlugin {
    /// Attach after lighting and animate after deferred mesh insertion, including on spawn.
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (ItemVisuals::attach, ItemVisuals::animate)
                .chain()
                .after(ClientSet::Present)
                .run_if(in_state(ClientState::Playing)),
        );
    }
}

/// Reuse immutable geometry across all replicas of the same item and sky level.
#[derive(Resource)]
pub(crate) struct ItemVisuals {
    shapes: HashMap<ItemId, ItemShape>,
    meshes: HashMap<(ItemId, u8), Handle<Mesh>>,
}

enum ItemShape {
    Cube(RenderLayer, [(UvRect, PackedTint); 6]),
    Sprite(UvRect),
}

#[derive(Component, PartialEq)]
struct ItemMesh(ItemId, u8);

impl ItemVisuals {
    /// Resolve atlas rectangles once while the handshake still owns the layout.
    pub(crate) fn new(
        content: &Content,
        atlas: &AtlasLayout,
        tables: &BlockTables,
    ) -> Self {
        let shapes = content
            .items
            .iter()
            .map(|(id, def)| {
                let shape = match def.block {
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
        Self {
            shapes,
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

    /// Resample even stationary drops when a roof changes or a column finishes lighting.
    fn attach(
        mut commands: Commands<'_, '_>,
        mut visuals: ResMut<'_, Self>,
        mut meshes: ResMut<'_, Assets<Mesh>>,
        terrain: Res<'_, Terrain>,
        light: Res<'_, ClientLight>,
        drops: Query<
            '_,
            '_,
            (Entity, &DroppedItem, &ItemPosition, Option<&ItemMesh>),
        >,
    ) {
        let Self {
            shapes,
            meshes: cache,
        } = &mut *visuals;
        for (entity, drop, position, previous) in &drops {
            let id = drop.stack.item;
            let cell = BlockPos(position.0.floor().as_ivec3());
            let level = light
                .sky()
                .chunk(cell.chunk())
                .map_or(0, |chunk| chunk.get(cell.local()));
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
        mut drops: Query<'_, '_, (&ItemMesh, &ItemPosition, &mut Transform)>,
    ) {
        let angle = time.elapsed_secs_wrapped() * TAU;
        let spin = Quat::from_rotation_y(angle);
        // Keep the bottom of a resting cube above the terrain throughout the bob.
        let bob = Vec3::Y * (0.04 * (1. + angle.sin()));
        for (key, position, mut transform) in &mut drops {
            transform.translation = origin.relative(position.0) + bob;
            transform.rotation = match visuals.shapes.get(&key.0) {
                Some(ItemShape::Sprite(_)) => camera.rotation * spin,
                _ => spin,
            };
        }
    }
}

impl ItemShape {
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

    /// Emit centered quarter-block geometry with the R1 packed tint and light attributes.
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
        data.light.resize(count, [f32::from(level) / 15., 1.]);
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
            .map(|p| (p * 0.125).to_array()),
        );
        // Keep untinted soil sides distinct from the grass top.
        data.colors.extend([u32::from(tint); 4]);
        data.uvs.extend([[u, t], [s, t], [s, v], [u, v]]);
        data.indices.extend([i, i + 1, i + 2, i, i + 2, i + 3]);
    }
}
