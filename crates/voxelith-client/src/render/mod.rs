//! Publish terrain only after the simulation mirror, lighting and sky have settled.

mod origin;
mod queue;
mod terrain;

use crate::{ClientSet, boot::ClientState, light::ClientLight};
use bevy::{
    asset::{embedded_asset, load_embedded_asset},
    prelude::*,
    shader::Shader,
};
pub(crate) use origin::RenderOrigin;
pub(crate) use queue::MeshQueue;
// The session host owns asset stores, while terrain installation remains internal.
pub(crate) use terrain::Terrain;
pub use terrain::{FluidMaterial, TerrainMaterial};

pub(crate) struct RenderPlugin;

impl Plugin for RenderPlugin {
    /// Keep frame scheduling usable with CPU asset stores alone.
    fn build(&self, app: &mut App) {
        app.init_resource::<RenderOrigin>().add_systems(
            Update,
            (
                RenderOrigin::recenter.in_set(ClientSet::Mirror),
                Terrain::apply_sky.in_set(ClientSet::Present),
                MeshQueue::update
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
        // Keep the imported library loaded even when neither fragment shader is in use yet.
        embedded_asset!(app, "lightmap.wesl");
        let shader = load_embedded_asset!(app, "lightmap.wesl");
        app.insert_resource(LightmapShader { _handle: shader });
        embedded_asset!(app, "terrain.wesl");
        embedded_asset!(app, "fluid.wesl");
        app.add_plugins((
            MaterialPlugin::<TerrainMaterial>::default(),
            MaterialPlugin::<FluidMaterial>::default(),
        ));
    }
}
