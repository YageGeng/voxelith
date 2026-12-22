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
    // Keep frame stride and rate aligned. The blend mode selects the shader path.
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

    /// Apply the terrain layout after Bevy has specialized the base material.
    fn specialize(
        _: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        _: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        Terrain::configure_pipeline(descriptor, layout)
    }
}

/// Each layer owns its blend state even when two layers share an atlas.
#[derive(Resource)]
pub struct Terrain {
    materials: [Handle<TerrainMaterial>; RenderLayer::ALL.len()],
    lightmap: Handle<ShaderBuffer>,
    // Retain dimensions alongside the GPU handles for UI crops after image upload.
    atlases: [(Handle<Image>, Vec2); 2],
}

impl Terrain {
    // Sort glass after water even at opposite ends of the view. This must
    // exceed the farthest visible terrain distance (~820 blocks at 16 chunks).
    const GLASS_SORT_BIAS: f32 = 1000.;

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
        // Match the mesh slots so binding a layer never remaps its material.
        let materials = RenderLayer::ALL.map(|layer| {
            let [base, translucent] = &atlases;
            let texture = if layer.uses_translucent_atlas() {
                translucent
            } else {
                base
            };
            materials.add(TerrainMaterial {
                base: Self::material(&texture.0, layer),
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
        let [base, translucent] = &self.atlases;
        let (image, size) = if layer.uses_translucent_atlas() {
            translucent
        } else {
            base
        };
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

    /// Filter once per glass block and keep the underside of water visible.
    fn material(
        texture: &Handle<Image>,
        layer: RenderLayer,
    ) -> StandardMaterial {
        // Keep blend, sidedness and transparent sort order together for each layer.
        let (alpha_mode, double_sided, depth_bias) = match layer {
            RenderLayer::Opaque => (AlphaMode::Opaque, false, 0.),
            RenderLayer::Cutout => (AlphaMode::Mask(0.5), false, 0.),
            RenderLayer::Translucent => {
                (AlphaMode::Multiply, false, Self::GLASS_SORT_BIAS)
            },
            RenderLayer::Fluid => (AlphaMode::Blend, true, 0.),
        };
        StandardMaterial {
            base_color_texture: Some(texture.clone()),
            alpha_mode,
            depth_bias,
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
        // Glass and water share an atlas but require different blend and cull modes.
        let handle = self.materials.get(layer as usize).expect("terrain layer");
        entity.insert(MeshMaterial3d(handle.clone()));
    }

    /// Finalize depth testing and bind the packed vertex attributes uploaded by `mesh`.
    fn configure_pipeline(
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
    ) -> Result<(), SpecializedMeshPipelineError> {
        // Keep glass's sort bias out of the depth test. Its cutout frame is
        // only 1/1024 block closer and would otherwise be tinted at a distance.
        if let Some(depth) = &mut descriptor.depth_stencil {
            depth.bias.constant = 0;
        }
        descriptor.vertex.buffers = vec![layout.0.get_layout(&[
            Mesh::ATTRIBUTE_POSITION.at_shader_location(0),
            Mesh::ATTRIBUTE_UV_0.at_shader_location(2),
            Self::LIGHT.at_shader_location(3),
            Mesh::ATTRIBUTE_COLOR.at_shader_location(5),
        ])?];
        Ok(())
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

    /// Only glass filters the scene after water, which must remain visible from below.
    #[test]
    fn glass_material_filters_after_water() {
        // Inspect the same installed handles used by a connected session.
        let Harness(app, _peer) = Harness::bundled(None);
        let world = app.world();
        let terrain = world.resource::<Terrain>();
        let materials = world.resource::<Assets<TerrainMaterial>>();
        let handle = |layer: RenderLayer| &terrain.materials[layer as usize];
        // The blend mode selects the shader path without a separate filter uniform.
        for (layer, mode, double_sided, bias) in [
            (RenderLayer::Opaque, AlphaMode::Opaque, false, 0.),
            (RenderLayer::Cutout, AlphaMode::Mask(0.5), false, 0.),
            (
                RenderLayer::Translucent,
                AlphaMode::Multiply,
                false,
                Terrain::GLASS_SORT_BIAS,
            ),
            (RenderLayer::Fluid, AlphaMode::Blend, true, 0.),
        ] {
            let material = materials.get(handle(layer)).unwrap();
            assert_eq!(material.base.alpha_mode, mode, "{layer:?}");
            assert_eq!(material.base.double_sided, double_sided, "{layer:?}");
            assert_eq!(
                material.base.cull_mode,
                (!double_sided).then_some(Face::Back)
            );
            assert_eq!(material.base.depth_bias, bias, "{layer:?}");
        }
        // Distinct blend states must still address the same uploaded atlas.
        let glass = handle(RenderLayer::Translucent);
        let water = handle(RenderLayer::Fluid);
        assert_ne!(glass, water);
        let [_, (atlas, _)] = &terrain.atlases;
        for handle in [glass, water] {
            let base = &materials.get(handle).unwrap().base;
            assert_eq!(base.base_color_texture.as_ref(), Some(atlas));
        }
        // The two layers share the same strip stride and frame rate.
        assert_eq!(
            materials.get(glass).unwrap().extension.animation,
            materials.get(water).unwrap().extension.animation
        );
    }

    /// Glass must sort last without pulling its fragments in front of the frame.
    #[test]
    fn glass_sort_bias_stays_out_of_depth_testing() {
        use bevy::render::render_resource::{
            CompareFunction, DepthBiasState, DepthStencilState, TextureFormat,
        };

        let glass =
            Terrain::material(&Handle::default(), RenderLayer::Translucent);
        // StandardMaterial copies the sort bias into the depth state before the extension runs.
        let mut descriptor = RenderPipelineDescriptor {
            depth_stencil: Some(DepthStencilState {
                format: TextureFormat::Depth32Float,
                depth_write_enabled: Some(false),
                depth_compare: Some(CompareFunction::GreaterEqual),
                stencil: default(),
                bias: DepthBiasState {
                    constant: glass.depth_bias as i32,
                    ..default()
                },
            }),
            ..default()
        };
        let layout = Terrain::mesh(default())
            .get_mesh_vertex_buffer_layout(&mut default());
        Terrain::configure_pipeline(&mut descriptor, &layout).unwrap();
        assert_eq!(descriptor.depth_stencil.unwrap().bias.constant, 0);
        // A larger view radius must not silently invalidate the sort margin.
        let edge = crate::Settings::MAX_VIEW_DISTANCE as f32
            * voxelith_core::CHUNK_SIZE as f32;
        let farthest =
            Vec3::new(edge, voxelith_core::WORLD_HEIGHT as f32, edge);
        assert!(glass.depth_bias > farthest.length());
    }
}
