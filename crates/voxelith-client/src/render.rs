use bevy::{
    asset::RenderAssetUsages, mesh::Indices, prelude::*,
    render::render_resource::PrimitiveTopology,
};
use voxelith_core::ChunkPos;
use voxelith_mesh::ChunkMeshData;

use crate::{
    boot::ClientState,
    chunks::{ClientChunks, MeshQueue},
};

pub struct RenderPlugin;

impl Plugin for RenderPlugin {
    /// Publish meshes only after the current frame's invalidations.
    fn build(&self, app: &mut App) {
        app.insert_resource(ClearColor(Color::srgb(0.51, 0.76, 0.97)))
            .add_systems(
                Update,
                MeshQueue::update
                    .after(ClientChunks::apply_messages)
                    .run_if(in_state(ClientState::Playing)),
            );
    }
}

/// Keep one strong material handle for the whole terrain.
#[derive(Resource)]
pub struct Terrain(Handle<StandardMaterial>);

impl Terrain {
    /// Let the atlas and per-face vertex colors determine all surface shading.
    pub fn install(app: &mut App, atlas: Image) {
        let texture =
            app.world_mut().resource_mut::<Assets<Image>>().add(atlas);
        let material = app
            .world_mut()
            .resource_mut::<Assets<StandardMaterial>>()
            .add(StandardMaterial {
                base_color_texture: Some(texture),
                unlit: true,
                ..default()
            });
        app.insert_resource(Self(material));
    }

    // The camera now follows Motion, leaving terrain responsible only for meshes.
    /// Place local vertices at the chunk origin, reusing the shared material.
    pub fn spawn(
        &self,
        commands: &mut Commands<'_, '_>,
        pos: ChunkPos,
        mesh: Mesh3d,
    ) -> Entity {
        commands
            .spawn((
                mesh,
                MeshMaterial3d(self.0.clone()),
                Transform::from_translation(pos.origin().0.as_vec3()),
            ))
            .id()
    }

    /// Transfer the mesher's buffers without retaining a second CPU copy.
    pub fn mesh(data: ChunkMeshData) -> Mesh {
        Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::RENDER_WORLD,
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, data.positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, data.normals)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, data.uvs)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, data.colors)
        .with_inserted_indices(Indices::U32(data.indices))
    }
}
