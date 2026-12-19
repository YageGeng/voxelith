use super::origin::{ChunkEntity, RenderOrigin};
use crate::{
    atlas::{AtlasLayout, PackedAtlas},
    sky::SkyState,
};
use bevy::{
    asset::{AssetPath, RenderAssetUsages, embedded_path},
    ecs::system::EntityCommands,
    mesh::Indices,
    pbr::{ExtendedMaterial, MaterialExtension},
    prelude::*,
    render::render_resource::{AsBindGroup, Face, PrimitiveTopology},
    shader::ShaderRef,
};
use voxelith_core::{ChunkPos, RenderLayer};
use voxelith_mesh::{ChunkMeshData, UvRect};

pub type TerrainMaterial = ExtendedMaterial<StandardMaterial, TerrainLight>;

/// Display-space sky colors indexed by the mesher's unscaled light levels.
#[derive(Asset, AsBindGroup, Clone, TypePath)]
pub struct TerrainLight {
    // Reserve the lower binding numbers for StandardMaterial.
    #[uniform(100)]
    lightmap: [Vec4; 16],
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
}

pub type FluidMaterial = ExtendedMaterial<StandardMaterial, FluidLight>;

/// Share terrain lighting while animating every fluid chunk with one uniform.
#[derive(Asset, AsBindGroup, Clone, TypePath)]
pub struct FluidLight {
    #[uniform(100)]
    lightmap: [Vec4; 16],
    #[uniform(101)]
    // Only strip geometry is static. Bevy supplies the animation clock.
    frames: u32,
}

impl MaterialExtension for FluidLight {
    /// Fluids share the terrain vertex layout and RGB10 decoder.
    fn vertex_shader() -> ShaderRef {
        TerrainLight::vertex_shader()
    }

    /// Offset UVs only during fluid sampling.
    fn fragment_shader() -> ShaderRef {
        AssetPath::from_path_buf(embedded_path!("fluid.wesl"))
            .with_source("embedded")
            .into()
    }
}

/// All chunks share three atlas materials and one animated strip material.
#[derive(Resource)]
pub struct Terrain {
    materials: [Handle<TerrainMaterial>; 3],
    fluid: Handle<FluidMaterial>,
    // Retain dimensions alongside the GPU handles for UI crops after image upload.
    atlases: [(Handle<Image>, Vec2); 2],
}

impl Terrain {
    /// Upload textures once and retain only the negotiated UV layout for the handshake.
    pub fn install(app: &mut App, atlas: PackedAtlas) -> AtlasLayout {
        let PackedAtlas {
            terrain,
            fluid,
            layout,
        } = atlas;
        // Seed every binding with the same sky sample used before the first clock update.
        let lightmap = SkyState::default().table;
        // A pack without fluids needs no separate GPU texture.
        let mut images = app.world_mut().resource_mut::<Assets<Image>>();
        let size = terrain.size().as_vec2();
        let strip_size =
            fluid.as_ref().map_or(size, |image| image.size().as_vec2());
        let texture = images.add(terrain);
        let strip =
            fluid.map_or_else(|| texture.clone(), |image| images.add(image));
        let mut materials =
            app.world_mut().resource_mut::<Assets<TerrainMaterial>>();
        // Preserve the first three RenderLayer discriminants for atlas-backed meshes.
        let materials =
            [AlphaMode::Opaque, AlphaMode::Mask(0.5), AlphaMode::Blend].map(
                |mode| {
                    materials.add(TerrainMaterial {
                        base: Self::material(&texture, mode),
                        extension: TerrainLight { lightmap },
                    })
                },
            );
        // Fluids animate independently of the three static atlas layers.
        let fluid = app
            .world_mut()
            .resource_mut::<Assets<FluidMaterial>>()
            .add(FluidMaterial {
                base: Self::material(&strip, AlphaMode::Blend),
                extension: FluidLight {
                    lightmap,
                    frames: layout.frames,
                },
            });
        app.insert_resource(Self {
            materials,
            fluid,
            atlases: [(texture, size), (strip, strip_size)],
        });
        layout
    }

    /// Convert the padded terrain or first fluid frame UVs into a UI pixel crop.
    pub(crate) fn tile(
        &self,
        layer: RenderLayer,
        uv: UvRect,
    ) -> (Handle<Image>, Rect) {
        let [terrain, fluid] = &self.atlases;
        let (image, size) = if layer == RenderLayer::Fluid {
            fluid
        } else {
            terrain
        };
        let rect = Rect {
            min: (Vec2::from(uv.min) * *size).round(),
            max: (Vec2::from(uv.max) * *size).round(),
        };
        (image.clone(), rect)
    }

    /// Compare through shared access so unchanged sky buckets never mark assets dirty.
    pub(super) fn apply_sky(
        terrain: Res<'_, Self>,
        sky: Res<'_, SkyState>,
        mut materials: ResMut<'_, Assets<TerrainMaterial>>,
        mut fluids: ResMut<'_, Assets<FluidMaterial>>,
    ) {
        let table = sky.table;
        for handle in &terrain.materials {
            if materials
                .get(handle)
                .expect("installed terrain")
                .extension
                .lightmap
                != table
            {
                materials
                    .get_mut(handle)
                    .expect("installed terrain")
                    .extension
                    .lightmap = table;
            }
        }
        if fluids
            .get(&terrain.fluid)
            .expect("installed fluid")
            .extension
            .lightmap
            != table
        {
            fluids
                .get_mut(&terrain.fluid)
                .expect("installed fluid")
                .extension
                .lightmap = table;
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
        // Bevy dispatches the two fragment shaders by their material component type.
        if layer == RenderLayer::Fluid {
            entity.insert(MeshMaterial3d(self.fluid.clone()));
        } else {
            let handle =
                self.materials.get(layer as usize).expect("atlas layer");
            entity.insert(MeshMaterial3d(handle.clone()));
        }
    }

    /// Transfer the mesher's buffers without retaining a second CPU copy.
    // Replicated pickups share the packed R1 vertex layout.
    pub(crate) fn mesh(data: ChunkMeshData) -> Mesh {
        Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::RENDER_WORLD,
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, data.positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, data.uvs)
        // Keep light and shade available independently of seasonal tint.
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_1, data.light)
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
        /// Inspect all installed bindings without exposing handles to sky systems.
        pub(crate) fn tables(world: &World) -> [[Vec4; 16]; 4] {
            let materials = world.resource::<Assets<TerrainMaterial>>();
            let terrain = world.resource::<Terrain>();
            let [opaque, cutout, translucent] =
                terrain.materials.each_ref().map(|handle| {
                    materials.get(handle).unwrap().extension.lightmap
                });
            let fluid = world
                .resource::<Assets<FluidMaterial>>()
                .get(&terrain.fluid)
                .unwrap();
            [opaque, cutout, translucent, fluid.extension.lightmap]
        }
    }

    /// Generic translucent terrain remains double-sided after fluids move to a separate layer.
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
