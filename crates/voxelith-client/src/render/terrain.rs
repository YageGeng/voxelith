use super::origin::{ChunkEntity, RenderOrigin};
use crate::{
    atlas::{AtlasLayout, PackedAtlas},
    sky::{Atmosphere, Lightmap},
};
use bevy::{
    asset::{AssetPath, RenderAssetUsages, embedded_path},
    ecs::system::EntityCommands,
    mesh::{Indices, MeshVertexAttribute, MeshVertexBufferLayoutRef},
    pbr::{
        ExtendedMaterial, MaterialExtension, MaterialExtensionKey,
        MaterialExtensionPipeline,
    },
    prelude::*,
    render::render_resource::{
        AsBindGroup, Face, PrimitiveTopology, RenderPipelineDescriptor,
        SpecializedMeshPipelineError, VertexFormat,
    },
    render::storage::ShaderBuffer,
    shader::ShaderRef,
};
use voxelith_core::{ChunkPos, RenderLayer, TextureRef};
use voxelith_mesh::{ChunkMeshData, UvRect};

pub type TerrainMaterial = ExtendedMaterial<StandardMaterial, TerrainLight>;

/// Display-space sky and block colors indexed by the mesher's unscaled light levels.
#[derive(Asset, AsBindGroup, Clone, TypePath)]
pub struct TerrainLight {
    // A stable shared binding avoids re-specializing every mesh on flicker ticks.
    #[storage(100, read_only)]
    lightmap: Handle<ShaderBuffer>,
    // Store stride and animation rate together to align the binding.
    #[uniform(101)]
    animation: Vec4,
    // Match the dome binding so both shaders can import the same storage declaration.
    #[storage(102, read_only)]
    atmosphere: Handle<ShaderBuffer>,
}

impl MaterialExtension for TerrainLight {
    /// Decode packed tint before StandardMaterial interpolates the vertex color.
    fn vertex_shader() -> ShaderRef {
        Self::fragment_shader()
    }

    /// Sample the terrain atlas with the shared lighting model.
    fn fragment_shader() -> ShaderRef {
        AssetPath::from_path_buf(embedded_path!("terrain.wesl"))
            .with_source("embedded")
            .into()
    }

    /// Bind the two light channels, shade and frame count at the old UV_1 location.
    fn specialize(
        _: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        _: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        descriptor.vertex.buffers = vec![layout.0.get_layout(&[
            Mesh::ATTRIBUTE_POSITION.at_shader_location(0),
            Mesh::ATTRIBUTE_UV_0.at_shader_location(2),
            Terrain::LIGHT.at_shader_location(3),
            Mesh::ATTRIBUTE_COLOR.at_shader_location(5),
        ])?];
        Ok(())
    }
}

/// Blended blocks and fluids use the same double-sided material.
#[derive(Resource)]
pub struct Terrain {
    materials: [Handle<TerrainMaterial>; 3],
    lightmap: Handle<ShaderBuffer>,
    // Retain dimensions alongside the GPU handles for UI crops after image upload.
    atlases: [(Handle<Image>, Vec2); 2],
}

impl Terrain {
    pub(crate) const LIGHT: MeshVertexAttribute = MeshVertexAttribute::new(
        "TerrainLight",
        0x564f584c,
        VertexFormat::Uint8x4,
    );

    /// Upload the two sheets once and resolve each pass's normalized frame stride.
    pub fn install(app: &mut App, atlas: PackedAtlas) -> AtlasLayout {
        let PackedAtlas {
            terrain,
            translucent,
            layout,
        } = atlas;
        // Keep the allocation size constant so Bevy rewrites the existing GPU buffer.
        let table = app.world().resource::<Lightmap>().0.to_vec();
        let lightmap = app
            .world_mut()
            .resource_mut::<Assets<ShaderBuffer>>()
            .add(ShaderBuffer::from(table));
        // CPU-only sessions can install terrain without the sky presentation plugin.
        let atmosphere = app
            .world_mut()
            .get_resource_or_init::<Atmosphere>()
            .0
            .clone();
        let mut images = app.world_mut().resource_mut::<Assets<Image>>();
        let atlases = [terrain, translucent].map(|image| {
            let size = image.size().as_vec2();
            (images.add(image), size)
        });
        let mut materials =
            app.world_mut().resource_mut::<Assets<TerrainMaterial>>();
        let materials = [
            (RenderLayer::Opaque, AlphaMode::Opaque),
            (RenderLayer::Cutout, AlphaMode::Mask(0.5)),
            (RenderLayer::Translucent, AlphaMode::Blend),
        ]
        .map(|(layer, mode)| {
            let [base, blended] = &atlases;
            let texture = if layer.blended() { blended } else { base };
            materials.add(TerrainMaterial {
                base: Self::material(&texture.0, mode),
                extension: TerrainLight {
                    lightmap: lightmap.clone(),
                    atmosphere: atmosphere.clone(),
                    animation: Vec4::new(
                        layout.stride(layer),
                        TextureRef::FRAME_SECONDS.recip(),
                        0.,
                        0.,
                    ),
                },
            })
        });
        app.insert_resource(Self {
            materials,
            atlases,
            lightmap,
        });
        layout
    }

    /// Convert the padded terrain or first fluid frame UVs into a UI pixel crop.
    pub(crate) fn tile(
        &self,
        layer: RenderLayer,
        uv: UvRect,
    ) -> (Handle<Image>, Rect) {
        let [base, blended] = &self.atlases;
        let (image, size) = if layer.blended() { blended } else { base };
        let rect = Rect {
            min: (Vec2::from(uv.min) * *size).round(),
            max: (Vec2::from(uv.max) * *size).round(),
        };
        (image.clone(), rect)
    }

    /// Upload only changed light samples, leaving all terrain materials untouched.
    pub(super) fn apply_sky(
        terrain: Res<'_, Self>,
        lightmap: Res<'_, Lightmap>,
        mut buffers: ResMut<'_, Assets<ShaderBuffer>>,
    ) {
        if lightmap.is_changed() {
            let mut buffer = buffers
                .get_mut(&terrain.lightmap)
                .expect("installed lightmap");
            buffer
                .cast_slice_mut::<Vec4>()
                .expect("CPU lightmap")
                .copy_from_slice(&lightmap.0);
        }
    }

    /// Build one shared material, disabling culling when both sides are visible.
    fn material(
        texture: &Handle<Image>,
        alpha_mode: AlphaMode,
    ) -> StandardMaterial {
        let double_sided = alpha_mode == AlphaMode::Blend;
        StandardMaterial {
            base_color_texture: Some(texture.clone()),
            alpha_mode,
            unlit: true,
            // The terrain shader already blends toward the directional sky color.
            fog_enabled: false,
            double_sided,
            // The water top face only points upward, so from underwater we see
            // its back face and back-face culling would remove the surface.
            cull_mode: (!double_sided).then_some(Face::Back),
            ..default()
        }
    }

    /// Place each layer at the same chunk origin with its own alpha mode.
    pub(super) fn spawn(
        &self,
        commands: &mut Commands<'_, '_>,
        origin: &RenderOrigin,
        pos: ChunkPos,
        layer: RenderLayer,
        mesh: Mesh3d,
    ) -> Entity {
        let mut entity = commands.spawn((
            // No scene geometry may survive a world switch.
            DespawnOnExit(crate::AppState::Session),
            mesh,
            ChunkEntity(pos),
            // A worker may have started before the last origin change.
            Transform::from_translation(
                origin.relative(pos.origin().0.as_dvec3()),
            ),
        ));
        self.bind(&mut entity, layer);
        entity.id()
    }

    /// Bind the same sky-updated material to chunk geometry and replicated pickups.
    pub(crate) fn bind(
        &self,
        entity: &mut EntityCommands<'_>,
        layer: RenderLayer,
    ) {
        // Fluids retain separate geometry for water-surface culling.
        let layer = if layer.blended() {
            RenderLayer::Translucent
        } else {
            layer
        };
        let handle = self.materials.get(layer as usize).expect("atlas layer");
        entity.insert(MeshMaterial3d(handle.clone()));
    }

    /// Transfer the mesher's buffers without retaining a second CPU copy.
    // Replicated pickups share the same dual-channel vertex layout.
    pub(crate) fn mesh(data: ChunkMeshData) -> Mesh {
        Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::RENDER_WORLD,
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, data.positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, data.uvs)
        // Preserve all four bytes without normalized conversion or float expansion.
        .with_inserted_attribute(Self::LIGHT, bevy::mesh::VertexAttributeValues::Uint8x4(data.light))
        // Keep Bevy's color semantic and location while supplying linear RGB10 words.
        .with_inserted_attribute(
            bevy::mesh::MeshVertexAttribute {
                format: bevy::render::render_resource::VertexFormat::Uint32,
                ..Mesh::ATTRIBUTE_COLOR
            },
            data.colors,
        )
        .with_inserted_indices(Indices::U32(data.indices))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Harness;

    impl Terrain {
        /// Verify every material uses the same buffer and inspect its uploaded contents.
        pub(crate) fn table(world: &World) -> [Vec4; 256] {
            let materials = world.resource::<Assets<TerrainMaterial>>();
            let terrain = world.resource::<Terrain>();
            for handle in &terrain.materials {
                assert_eq!(
                    materials.get(handle).unwrap().extension.lightmap,
                    terrain.lightmap
                );
            }
            world
                .resource::<Assets<ShaderBuffer>>()
                .get(&terrain.lightmap)
                .unwrap()
                .cast_slice::<Vec4>()
                .unwrap()
                .try_into()
                .unwrap()
        }
    }

    /// All terrain, fluid and item passes use the dome buffer instead of double fogging.
    #[test]
    fn terrain_materials_share_directional_fog() {
        let Harness(app, _peer) = Harness::bundled(None);
        let world = app.world();
        let materials = world.resource::<Assets<TerrainMaterial>>();
        for handle in &world.resource::<Terrain>().materials {
            let material = materials.get(handle).unwrap();
            assert!(!material.base.fog_enabled);
            assert_eq!(
                material.extension.atmosphere,
                world.resource::<Atmosphere>().0
            );
        }
    }

    /// Both blended layers must show the water surface from underneath.
    #[test]
    fn translucent_material_is_double_sided() {
        // Inspect the same installed handles used by a connected session.
        let Harness(app, _peer) = Harness::bundled(None);
        let world = app.world();
        let terrain = world.resource::<Terrain>();
        let materials = world.resource::<Assets<TerrainMaterial>>();
        let translucent = materials
            .get(&terrain.materials[RenderLayer::Translucent as usize])
            .unwrap();
        assert!(translucent.base.double_sided);
        assert_eq!(translucent.base.cull_mode, None);
        let opaque = materials
            .get(&terrain.materials[RenderLayer::Opaque as usize])
            .unwrap();
        assert!(!opaque.base.double_sided);
        assert_eq!(opaque.base.cull_mode, Some(Face::Back));
    }
}
