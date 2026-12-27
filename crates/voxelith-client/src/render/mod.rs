//! Publish terrain only after the simulation mirror, lighting and sky have settled.

// Bake inventory images alongside terrain before the renderer takes the pixels.
mod icons;
mod origin;
mod queue;
mod terrain;

use crate::session::SessionResources;
use crate::{ClientSet, light::ClientLight};
use bevy::{
    asset::{embedded_asset, load_embedded_asset},
    core_pipeline::{
        Core3d, Core3dSystems,
        core_3d::{main_opaque_pass_3d, main_transparent_pass_3d},
        prepass::ViewPrepassTextures,
    },
    light::cluster::GlobalClusterSettings,
    prelude::*,
    render::{
        RenderApp,
        mesh::allocator::MeshAllocatorSettings,
        renderer::{RenderContext, ViewQuery},
        view::ViewDepthStencilTexture,
    },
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
                    (Terrain::apply_sky, Terrain::apply_wind)
                        .in_set(ClientSet::Present),
                    // Leave pending worker results with their owner until teardown.
                    MeshQueue::update
                        .run_if(
                            resource_exists::<voxelith_protocol::LocalClient>,
                        )
                        .after(ClientLight::update)
                        .in_set(ClientSet::Present),
                ),
            );
    }
}

/// Retain the shared modules for the app lifetime and release them at shutdown.
#[derive(Resource)]
struct SharedShaders {
    _handles: [Handle<Shader>; 2],
}

/// Register the shaders before boot allocates its shared material handles.
pub struct TerrainPlugin;

impl Plugin for TerrainPlugin {
    /// Keep GPU registration independent of chunk streaming and atlas decoding.
    fn build(&self, app: &mut App) {
        // Keep the imported libraries loaded before terrain materials are in use.
        embedded_asset!(app, "lightmap.wesl");
        embedded_asset!(app, "wind.wesl");
        let shaders = SharedShaders {
            _handles: [
                load_embedded_asset!(app, "lightmap.wesl"),
                load_embedded_asset!(app, "wind.wesl"),
            ],
        };
        app.insert_resource(shaders);
        embedded_asset!(app, "terrain.wesl");
        // The terrain shader handles both glass filters and alpha-blended water.
        app.add_plugins(MaterialPlugin::<TerrainMaterial>::default())
            .add_systems(Startup, Self::disable_light_clustering);
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            // The main pass clears the depth itself, so only the texture is of use.
            render.configure_sets(
                Core3d,
                Core3dSystems::Prepass.run_if(|| false),
            );
            render.add_systems(
                Core3d,
                Self::copy_depth
                    .after(main_opaque_pass_3d)
                    .before(main_transparent_pass_3d)
                    .in_set(Core3dSystems::MainPass),
            );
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

    /// Show the finished depth of all solid things to the water, which is drawn next.
    ///
    /// The engine creates and binds the copy for its prepass, which never runs here.
    fn copy_depth(
        view: ViewQuery<
            '_,
            '_,
            (&ViewDepthStencilTexture, &ViewPrepassTextures),
        >,
        mut context: RenderContext<'_, '_>,
    ) {
        let (depth, prepass) = view.into_inner();
        let Some(copy) = &prepass.depth else { return };
        context.command_encoder().copy_texture_to_texture(
            depth.texture().as_image_copy(),
            copy.texture.texture.as_image_copy(),
            prepass.size,
        );
    }

    /// Save the per-frame compute passes that would sort lights this unlit world never has.
    fn disable_light_clustering(
        mut settings: ResMut<'_, GlobalClusterSettings>,
    ) {
        settings.gpu_clustering = None;
    }
}
