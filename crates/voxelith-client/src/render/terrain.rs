use super::origin::{ChunkEntity, RenderOrigin};
use crate::{
    atlas::{AtlasLayout, PackedAtlas},
    avatar::{AvatarSkin, HeldLight},
    sky::{Atmosphere, Lightmap},
};
use bevy::{
    asset::{AssetPath, RenderAssetUsages, embedded_path},
    camera::visibility::NoFrustumCulling,
    ecs::system::EntityCommands,
    mesh::{
        Indices, MeshVertexAttribute, MeshVertexBufferLayoutRef,
        VertexAttributeValues,
    },
    pbr::{
        ExtendedMaterial, MaterialExtension, MaterialExtensionKey,
        MaterialExtensionPipeline,
    },
    prelude::*,
    render::batching::NoAutomaticBatching,
    render::render_resource::{
        AsBindGroup, CompareFunction, Face, PrimitiveTopology,
        RenderPipelineDescriptor, SpecializedMeshPipelineError, VertexFormat,
    },
    render::storage::ShaderBuffer,
    shader::ShaderRef,
};
use typed_builder::TypedBuilder;
use voxelith_core::{ChunkPos, RenderLayer, TextureRef};
use voxelith_mesh::{ChunkMeshData, UvRect};

pub type TerrainMaterial = ExtendedMaterial<StandardMaterial, TerrainLight>;

/// Display-space sky and block colors indexed by the mesher's unscaled light levels.
#[derive(Asset, AsBindGroup, Clone, TypePath, TypedBuilder)]
#[bind_group_data(TerrainProjection)]
pub struct TerrainLight {
    // Projection and grip depth priority never depend on the current light.
    #[builder(default)]
    projection: TerrainProjection,
    // A stable shared binding avoids re-specializing every mesh on flicker ticks.
    #[storage(100, read_only)]
    lightmap: Handle<ShaderBuffer>,
    // X is the normalized frame stride, Y the frame rate and Z the padded
    // slot width in UV steps for orienting two-sided sprites.
    #[uniform(101)]
    animation: Vec4,
    // Match the dome binding so both shaders can import the same storage declaration.
    #[storage(102, read_only)]
    atmosphere: Handle<ShaderBuffer>,
    // Every layer and skin copy follows the same source without changing its pipeline key.
    #[storage(103, read_only)]
    held_light: Handle<ShaderBuffer>,
}

/// A pipeline key selects a projection without adding any GPU bindings.
#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
pub enum TerrainProjection {
    #[default]
    World,
    Hand,
    // Project like a held item, but let the item win equal-depth pixels.
    Sleeve,
}

impl TerrainProjection {
    /// Both sides of a grip need the same camera projection despite different depth ties.
    pub(crate) fn first_person(self) -> bool {
        matches!(self, Self::Hand | Self::Sleeve)
    }
}

impl From<&TerrainLight> for TerrainProjection {
    /// Keep the immutable projection independent of the shared lighting buffers.
    fn from(light: &TerrainLight) -> Self {
        light.projection
    }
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
        key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        Terrain::configure_pipeline(descriptor, layout, key.bind_group_data)
    }
}

/// Each layer owns its blend state even when two layers share an atlas.
#[derive(Resource, TypedBuilder)]
pub struct Terrain {
    materials: [Handle<TerrainMaterial>; RenderLayer::ALL.len()],
    // Match the layer order so switching an item never allocates a material.
    hands: [Handle<TerrainMaterial>; RenderLayer::ALL.len()],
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

    /// Upload both sheets and resolve each layer's frame stride and sprite width.
    pub fn install(app: &mut App, atlas: PackedAtlas) -> AtlasLayout {
        let PackedAtlas {
            terrain,
            translucent,
            layout,
        } = atlas;
        // Keep the allocation size constant so Bevy rewrites the existing GPU buffer.
        let table = app.world().resource::<Lightmap>().0.to_vec();
        let mut buffers =
            app.world_mut().resource_mut::<Assets<ShaderBuffer>>();
        let lightmap = buffers.add(ShaderBuffer::from(table));
        // Install one dark row before cloning any hand or traveller materials.
        let held_light = buffers.add(ShaderBuffer::from(vec![Vec4::ZERO]));
        app.insert_resource(HeldLight(held_light.clone()));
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
        let world = RenderLayer::ALL.map(|layer| {
            let [base, translucent] = &atlases;
            let texture = if layer.uses_translucent_atlas() {
                translucent
            } else {
                base
            };
            materials.add(TerrainMaterial {
                base: Self::material(&texture.0, layer),
                extension: TerrainLight::builder()
                    .lightmap(lightmap.clone())
                    .atmosphere(atmosphere.clone())
                    .held_light(held_light.clone())
                    .animation(Vec4::new(
                        layout.stride(layer),
                        TextureRef::FRAME_SECONDS.recip(),
                        layout.slot_width(layer),
                        0.,
                    ))
                    .build(),
            })
        });
        let hands = world.each_ref().map(|source| {
            Self::hand_copy(&mut materials, source, TerrainProjection::Hand)
        });
        app.insert_resource(
            Self::builder()
                .materials(world)
                .hands(hands)
                .atlases(atlases)
                .lightmap(lightmap)
                .build(),
        );
        layout
    }

    /// Share every texture and light buffer while selecting the first-person depth rule.
    fn hand_copy(
        materials: &mut Assets<TerrainMaterial>,
        source: &Handle<TerrainMaterial>,
        projection: TerrainProjection,
    ) -> Handle<TerrainMaterial> {
        let mut hand =
            materials.get(source).expect("installed material").clone();
        hand.extension.projection = projection;
        materials.add(hand)
    }

    /// Reuse the terrain lightmap and fog with a separate static cutout texture.
    pub(crate) fn cutout(app: &mut App, image: Image) -> AvatarSkin {
        let texture =
            app.world_mut().resource_mut::<Assets<Image>>().add(image);
        let source = app
            .world()
            .resource::<Self>()
            .materials
            .get(RenderLayer::Cutout as usize)
            .expect("cutout layer")
            .clone();
        let mut materials =
            app.world_mut().resource_mut::<Assets<TerrainMaterial>>();
        let mut material =
            materials.get(&source).expect("installed terrain").clone();
        material.base.base_color_texture = Some(texture);
        let body = materials.add(material);
        let hand =
            Self::hand_copy(&mut materials, &body, TerrainProjection::Sleeve);
        AvatarSkin { body, hand }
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
        self.bind(&mut entity, layer, false);
        entity.id()
    }

    /// Bind a terrain layer for chunks, drops, racks or held items, using the hand projection only in first person.
    pub(crate) fn bind(
        &self,
        entity: &mut EntityCommands<'_>,
        layer: RenderLayer,
        first_person: bool,
    ) {
        // Neither exemption propagates from the sleeve. See `Arm` for the reasons, and
        // keep all terrain and world items in their normal batches.
        let materials = if first_person {
            entity.insert((NoFrustumCulling, NoAutomaticBatching));
            &self.hands
        } else {
            &self.materials
        };
        let handle = materials.get(layer as usize).expect("terrain layer");
        entity.insert(MeshMaterial3d(handle.clone()));
    }

    /// Finalize depth testing and bind the packed vertex attributes uploaded by `mesh`.
    fn configure_pipeline(
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        projection: TerrainProjection,
    ) -> Result<(), SpecializedMeshPipelineError> {
        if projection.first_person() {
            // Hands and items share one vertex projection and the world's fragment shader.
            descriptor
                .vertex
                .shader_defs
                .push("FIRST_PERSON_HAND".into());
        }
        // Keep glass's sort bias out of the depth test. Its cutout frame is
        // only 1/1024 block closer and would otherwise be tinted at a distance.
        if let Some(depth) = &mut descriptor.depth_stencil {
            depth.bias.constant = 0;
            // The compressed reverse-Z range can tie the hand with a shaft. Keep
            // the shaft visible even if a new binding reverses Bevy's draw order.
            if projection == TerrainProjection::Sleeve {
                depth.depth_compare = Some(CompareFunction::Greater);
            }
        }
        descriptor.vertex.buffers = vec![layout.0.get_layout(&[
            Mesh::ATTRIBUTE_POSITION.at_shader_location(0),
            Mesh::ATTRIBUTE_UV_0.at_shader_location(2),
            Self::LIGHT.at_shader_location(3),
            Mesh::ATTRIBUTE_COLOR.at_shader_location(5),
        ])?];
        Ok(())
    }

    /// Pack terrain, item and skin buffers for the shared vertex shader.
    pub(crate) fn mesh(data: ChunkMeshData) -> Mesh {
        // Atlas corners lie on exact 1/65536 steps. The saturating cast maps
        // the skin's outer edge at 1.0 to the last step inside the texture.
        #[expect(
            clippy::cast_sign_loss,
            reason = "atlas and skin coordinates are nonnegative"
        )]
        let uvs = data
            .uvs
            .into_iter()
            .map(|uv| uv.map(|value| (value * AtlasLayout::UV_STEPS) as u16))
            .collect();
        let mut mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::RENDER_WORLD,
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, data.positions)
        // Keep UV0's semantic while bypassing normalized conversion by the GPU.
        .with_inserted_attribute(
            MeshVertexAttribute {
                format: VertexFormat::Uint16x2,
                ..Mesh::ATTRIBUTE_UV_0
            },
            VertexAttributeValues::Uint16x2(uvs),
        )
        // Preserve all four bytes without normalized conversion or float expansion.
        .with_inserted_attribute(
            Self::LIGHT,
            VertexAttributeValues::Uint8x4(data.light),
        )
        // Keep Bevy's color semantic and location while supplying linear RGB10 words.
        .with_inserted_attribute(
            MeshVertexAttribute {
                format: VertexFormat::Uint32,
                ..Mesh::ATTRIBUTE_COLOR
            },
            data.colors,
        )
        .with_inserted_indices(Indices::U32(data.indices));
        // Bevy keeps 32-bit indices for layers with more than 65,535 vertices.
        mesh.compress_indices();
        mesh
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{atlas::Atlas, tests::Harness};
    use bevy::mesh::VertexAttributeValues::Uint16x2;
    use std::path::Path;
    use voxelith_core::{BlockRegistry, Content};
    use voxelith_mesh::{ChunkMeshes, ColumnTints};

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

    /// Every bundled face and part must reach the shader without rounding a UV.
    #[test]
    fn bundled_block_and_item_uvs_round_trip_exactly() {
        let content =
            Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT)).unwrap();
        let layout = Atlas::from(&content).pack().unwrap().layout;
        let tables = layout.tables(&content.blocks);
        let tints = ColumnTints::neutral(content.blocks.colormaps());
        let check = |code: &str, meshes: ChunkMeshes| {
            for (layer, data) in RenderLayer::ALL.into_iter().zip(meshes.0) {
                if data.indices.is_empty() {
                    continue;
                }
                let expected = data.uvs.clone();
                let mesh = Terrain::mesh(data);
                let Some(Uint16x2(uvs)) = mesh.attribute(Mesh::ATTRIBUTE_UV_0)
                else {
                    panic!("{code} {layer:?} must supply Uint16x2 UVs");
                };
                assert_eq!(uvs.len(), expected.len(), "{code} {layer:?}");
                for (uv, original) in uvs.iter().zip(expected) {
                    assert_eq!(
                        uv.map(|value| f32::from(value) / 65_536.),
                        original,
                        "{code} {layer:?}"
                    );
                }
            }
        };
        for (id, block) in content.blocks.iter() {
            check(
                &block.code,
                ChunkMeshes::of_block(id, &tables.blocks, &tints),
            );
        }
        for (_, item) in content.items.iter() {
            if let Some(model) = &item.model {
                let mesh = ChunkMeshes::of_item(model, |t| layout.uv(t.path()));
                check(&item.code, mesh);
            }
        }
    }

    /// Each material's horizontal slot step must exchange both edges exactly.
    #[test]
    fn material_slot_width_swaps_sprite_edges() {
        let Harness(app, _peer) = Harness::bundled(None);
        let world = app.world();
        let terrain = world.resource::<Terrain>();
        let materials = world.resource::<Assets<TerrainMaterial>>();
        let atlas = &world.resource::<crate::ClientAssets>().atlas;
        let tables =
            atlas.tables(&world.resource::<crate::ClientContent>().0.blocks);
        for (layer, handle) in
            RenderLayer::ALL.into_iter().zip(&terrain.materials)
        {
            let animation = materials.get(handle).unwrap().extension.animation;
            let slot = animation.as_uvec4().z;
            assert_ne!(slot, 0, "{layer:?}");
            // Use whole tiles before the mesher crops any partial boxes.
            let mut tiles = tables
                .blocks
                .iter()
                .flatten()
                .filter(|block| block.layer == layer)
                .flat_map(|block| block.uvs)
                .peekable();
            assert!(tiles.peek().is_some(), "{layer:?}");
            for tile in tiles {
                let edges = Vec2::new(tile.min[0], tile.max[0]) * 65_536.;
                let [left, right] = edges.as_uvec2().to_array();
                let mirror = |u: u32| u + slot - 2 * (u % slot);
                assert_eq!(mirror(left), right, "{layer:?} {tile:?}");
                assert_eq!(mirror(right), left, "{layer:?} {tile:?}");
            }
        }
    }

    /// The packed layout preserves whole skin texels and saturates the outer edge.
    #[test]
    fn terrain_vertex_stride_and_skin_uvs() {
        let data = ChunkMeshData::builder()
            .positions(vec![[0.; 3]; 3])
            .uvs(vec![[0., 1.], [1., 0.], [1. / 128., 127. / 128.]])
            .colors(vec![0; 3])
            .light(vec![[0; 4]; 3])
            .indices(vec![0, 1, 2])
            .build();
        let mesh = Terrain::mesh(data);
        let layout = mesh.get_mesh_vertex_buffer_layout(&mut default());
        // Inspect the layout bound to the shader after material specialization.
        let mut descriptor = RenderPipelineDescriptor::default();
        Terrain::configure_pipeline(
            &mut descriptor,
            &layout,
            TerrainProjection::World,
        )
        .unwrap();
        let buffer = &descriptor.vertex.buffers[0];
        assert_eq!(buffer.array_stride, 24);
        let uv = buffer.attributes.iter().find(|a| a.shader_location == 2);
        assert_eq!(uv.unwrap().format, VertexFormat::Uint16x2);
        assert_eq!(
            mesh.attribute(Mesh::ATTRIBUTE_UV_0),
            Some(&Uint16x2(vec![[0, 65535], [65535, 0], [512, 65024]]))
        );
    }

    /// The primitive restart value must never become a 16-bit vertex index.
    #[test]
    fn terrain_indices_follow_vertex_count() {
        for count in [4, 65_535, 65_536] {
            let last = count as u32 - 1;
            let data = ChunkMeshData::builder()
                .positions(vec![[0.; 3]; count])
                .uvs(vec![[0.; 2]; count])
                .colors(vec![0; count])
                .light(vec![[0; 4]; count])
                .indices(vec![0, 1, last])
                .build();
            let mesh = Terrain::mesh(data);
            let expected = if count == 65_536 {
                Indices::U32(vec![0, 1, last])
            } else {
                Indices::U16(vec![0, 1, last as u16])
            };
            assert_eq!(mesh.indices(), Some(&expected), "{count} vertices");
        }
    }

    /// Hands have separate shader variants without duplicating any texture or light storage.
    #[test]
    fn hand_materials_reuse_terrain_bindings() {
        let Harness(mut app, _peer) = Harness::bundled(None);
        let skin = Terrain::cutout(&mut app, Image::default());
        let body = skin.body.clone();
        app.insert_resource(skin).update();
        let world = app.world_mut();
        let mut sleeves = world.query_filtered::<
            &MeshMaterial3d<TerrainMaterial>,
            With<NoFrustumCulling>,
        >();
        let hand = sleeves.iter(world).next().unwrap().0.clone();
        assert_ne!(body, hand);
        let terrain = world.resource::<Terrain>();
        let materials = world.resource::<Assets<TerrainMaterial>>();
        let compare = |base: &Handle<TerrainMaterial>,
                       hand: &Handle<TerrainMaterial>,
                       projection| {
            let a = materials.get(base).unwrap();
            let b = materials.get(hand).unwrap();
            assert_eq!(a.base.base_color_texture, b.base.base_color_texture);
            assert_eq!(a.base.alpha_mode, b.base.alpha_mode);
            assert_eq!(a.extension.lightmap, b.extension.lightmap);
            // World, hand and skin variants must all see the same moving light.
            assert_eq!(a.extension.held_light, world.resource::<HeldLight>().0);
            assert_eq!(a.extension.held_light, b.extension.held_light);
            assert_eq!(a.extension.atmosphere, b.extension.atmosphere);
            assert_eq!(a.extension.animation, b.extension.animation);
            assert_eq!(a.extension.bind_group_data(), TerrainProjection::World);
            assert_eq!(b.extension.bind_group_data(), projection);
        };
        compare(&body, &hand, TerrainProjection::Sleeve);
        for (base, hand) in terrain.materials.iter().zip(&terrain.hands) {
            compare(base, hand, TerrainProjection::Hand);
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

    /// Coplanar shaft and hand pixels must show the item in either bind-group order.
    #[test]
    fn held_items_win_depth_ties_with_the_sleeve() {
        use bevy::render::render_resource::{DepthStencilState, TextureFormat};
        let Harness(mut app, _peer) = Harness::bundled(None);
        let skin = Terrain::cutout(&mut app, Image::default());
        let world = app.world();
        let terrain = world.resource::<Terrain>();
        let materials = world.resource::<Assets<TerrainMaterial>>();
        let key = |handle: &Handle<TerrainMaterial>| {
            materials.get(handle).unwrap().extension.bind_group_data()
        };
        let item = key(&terrain.hands[RenderLayer::Cutout as usize]);
        let sleeve = key(&skin.hand);
        let layout = Terrain::mesh(default())
            .get_mesh_vertex_buffer_layout(&mut default());
        // Test the installed keys against the base material's normal reverse-Z state.
        for (projection, expected) in [
            (key(&skin.body), CompareFunction::GreaterEqual),
            (item, CompareFunction::GreaterEqual),
            (sleeve, CompareFunction::Greater),
        ] {
            let mut descriptor = RenderPipelineDescriptor {
                depth_stencil: Some(DepthStencilState {
                    format: TextureFormat::Depth32Float,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(CompareFunction::GreaterEqual),
                    stencil: default(),
                    bias: default(),
                }),
                ..default()
            };
            Terrain::configure_pipeline(&mut descriptor, &layout, projection)
                .unwrap();
            assert_eq!(
                descriptor.depth_stencil.unwrap().depth_compare,
                Some(expected)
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
        Terrain::configure_pipeline(
            &mut descriptor,
            &layout,
            TerrainProjection::World,
        )
        .unwrap();
        assert_eq!(descriptor.depth_stencil.unwrap().bias.constant, 0);
        // A larger view radius must not silently invalidate the sort margin.
        let edge = crate::Settings::MAX_VIEW_DISTANCE as f32
            * voxelith_core::CHUNK_SIZE as f32;
        let farthest =
            Vec3::new(edge, voxelith_core::WORLD_HEIGHT as f32, edge);
        assert!(glass.depth_bias > farthest.length());
    }
}
