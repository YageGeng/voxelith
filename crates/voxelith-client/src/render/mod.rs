//! Publish terrain only after the simulation mirror, lighting and sky have settled.

// Bake inventory images alongside terrain before the renderer takes the pixels.
mod icons;
mod origin;
mod queue;
mod terrain;

use crate::session::SessionResources;
use crate::{ClientSet, ClientState, light::ClientLight};
use bevy::{
    asset::{embedded_asset, load_embedded_asset},
    light::cluster::GlobalClusterSettings,
    prelude::*,
    render::{RenderApp, mesh::allocator::MeshAllocatorSettings},
    shader::Shader,
};
pub(crate) use icons::IconAtlas;
pub(crate) use origin::RenderOrigin;
pub(crate) use queue::MeshQueue;
// The session host owns asset stores, while terrain installation remains internal.
pub(crate) use terrain::Terrain;
pub use terrain::TerrainMaterial;

pub(crate) struct RenderPlugin;

impl Plugin for RenderPlugin {
    /// Keep frame scheduling usable with CPU asset stores alone.
    fn build(&self, app: &mut App) {
        // Recreate the origin with each mirror to avoid inheriting distant offsets.
        app.session_resource::<RenderOrigin>()
            .session_cleanup::<MeshQueue>()
            .add_systems(
                Update,
                (
                    RenderOrigin::recenter.in_set(ClientSet::Mirror),
                    Terrain::apply_sky.in_set(ClientSet::Present),
                    // Leave pending worker results with their owner until teardown.
                    MeshQueue::update
                        .run_if(
                            resource_exists::<voxelith_protocol::LocalClient>,
                        )
                        .after(ClientLight::update)
                        .in_set(ClientSet::Present),
                )
                    .run_if(in_state(ClientState::Playing)),
            );
    }
}

/// Retain the shared module for the app lifetime and release it at shutdown.
#[derive(Resource)]
struct LightmapShader {
    _handle: Handle<Shader>,
}

/// Register the shaders before boot allocates its shared material handles.
pub struct TerrainPlugin;

impl Plugin for TerrainPlugin {
    /// Keep GPU registration independent of chunk streaming and atlas decoding.
    fn build(&self, app: &mut App) {
        // Keep the imported library loaded before terrain materials are in use.
        embedded_asset!(app, "lightmap.wesl");
        let shader = load_embedded_asset!(app, "lightmap.wesl");
        app.insert_resource(LightmapShader { _handle: shader });
        embedded_asset!(app, "terrain.wesl");
        // The terrain shader handles both glass filters and alpha-blended water.
        app.add_plugins(MaterialPlugin::<TerrainMaterial>::default())
            .add_systems(Startup, Self::disable_light_clustering);
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            let mut pools =
                render.world_mut().resource_mut::<MeshAllocatorSettings>();
            pools.max_slab_size = Self::MESH_POOL_BYTES;
            // Anything larger gets a buffer of its own, so the rest must fit a pool.
            pools.large_threshold = Self::MESH_POOL_BYTES;
        }
    }
}

impl TerrainPlugin {
    // Bevy grows a full vertex or index pool by half, up to 512 MiB by default, which
    // left over a third of the memory of a wide view unused. Small pools waste little.
    const MESH_POOL_BYTES: u64 = 64 << 20;

    /// Save the per-frame compute passes that would sort lights this unlit world never has.
    fn disable_light_clustering(
        mut settings: ResMut<'_, GlobalClusterSettings>,
    ) {
        settings.gpu_clustering = None;
    }
}
