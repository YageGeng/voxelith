use super::origin::RenderOrigin;
use crate::{
    atlas::{AtlasLayout, PackedAtlas},
    avatar::HeldLight,
    sky::{Atmosphere, Lightmap},
    wind::LocalWind,
};
use bevy::{
    asset::{AssetPath, RenderAssetUsages, embedded_path},
    camera::visibility::NoFrustumCulling,
    ecs::system::EntityCommands,
    math::Vec3A,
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
    shape::Aabb3d,
};
use bytemuck::{AnyBitPattern, NoUninit};
use typed_builder::TypedBuilder;
use voxelith_core::{BlockPos, RenderLayer, TextureRef};
use voxelith_mesh::{ChunkMeshData, Sway, UvRect};

pub type TerrainMaterial = ExtendedMaterial<StandardMaterial, TerrainLight>;

/// Display-space sky and block colors indexed by the mesher's unscaled light levels.
#[derive(Asset, AsBindGroup, Clone, TypePath, TypedBuilder)]
#[bind_group_data(TerrainKey)]
pub struct TerrainLight {
    // Everything that selects a pipeline is independent of the current light.
    key: TerrainKey,
    // A stable shared binding avoids re-specializing every mesh on flicker ticks.
    #[storage(100, read_only)]
    lightmap: Handle<ShaderBuffer>,
    // The normalized distance between two frames and the frame rate.
    #[uniform(101)]
    animation: Vec2,
    // Match the dome binding so both shaders can import the same storage declaration.
    #[storage(102, read_only)]
    atmosphere: Handle<ShaderBuffer>,
    // Every layer and skin copy follows the same source without changing its pipeline key.
    #[storage(103, read_only)]
    held_light: Handle<ShaderBuffer>,
    // Only plants and leaves read it, but all layers share one layout.
    #[storage(104, read_only)]
    wind: Handle<ShaderBuffer>,
    // Only the sampler of this image counts, but a binding needs both. The interface crops
    // icons out of the same atlas, which therefore keeps a sampler of its own.
    #[sampler(105)]
    #[texture(106)]
    filtering: Handle<Image>,
}

/// The rows that the CPU works out and many materials read.
pub(crate) trait SharedRows {
    /// Replace all rows, but notify the renderer only if one of them has changed.
    ///
    /// The allocation and all bind groups that hold it stay the same.
    fn rewrite<T: NoUninit + AnyBitPattern + PartialEq>(
        &self,
        buffers: ResMut<'_, Assets<ShaderBuffer>>,
        rows: &[T],
    );
}

impl SharedRows for Handle<ShaderBuffer> {
    /// Compare the rows before asking for a tracked mutable asset.
    fn rewrite<T: NoUninit + AnyBitPattern + PartialEq>(
        &self,
        mut buffers: ResMut<'_, Assets<ShaderBuffer>>,
        rows: &[T],
    ) {
        let current = buffers.get(self).expect("installed rows");
        if current.cast_slice::<T>() != Some(rows) {
            buffers
                .get_mut(self)
                .expect("installed rows")
                .cast_slice_mut::<T>()
                .expect("CPU rows")
                .copy_from_slice(rows);
        }
    }
}

/// Select a variant of the shader without adding any GPU bindings.
#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
pub struct TerrainKey {
    pub(crate) projection: TerrainProjection,
    // Plants sway, and water hides what lies deep below it.
    layer: RenderLayer,
    // Whatever moves carries its light in the tag of each mesh, so none is ever rebuilt for it.
    tagged: bool,
}

/// Where a material appears: in the world or in the first-person view.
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

impl From<&TerrainLight> for TerrainKey {
    /// Keep the immutable key independent of the shared lighting buffers.
    fn from(light: &TerrainLight) -> Self {
        light.key
    }
}

impl MaterialExtension for TerrainLight {
    /// Water reads the depth of the main pass, so nothing has to be drawn before it.
    fn enable_prepass() -> bool {
        false
    }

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
    // Items in the world and in the hands take their light from a `MeshTag`. Match the
    // layer order so switching an item never allocates a material.
    items: [Handle<TerrainMaterial>; RenderLayer::ALL.len()],
    hands: [Handle<TerrainMaterial>; RenderLayer::ALL.len()],
    lightmap: Handle<ShaderBuffer>,
    // The rows of `LocalWind::rows`.
    wind: Handle<ShaderBuffer>,
    // Retain dimensions alongside the GPU handles for UI crops after image upload.
    atlases: [(Handle<Image>, Vec2); 2],
}

impl Terrain {
    // Sort glass after water even at opposite ends of the view. This must
    // exceed the farthest visible terrain distance (~820 blocks at 16 chunks).
    const GLASS_SORT_BIAS: f32 = 1000.;
    // Water and clouds come in pieces so large that their middles tell nothing about
    // what stands in front, so paint both before any fire within 64 blocks.
    pub(crate) const BACKDROP_SORT_BIAS: f32 = -100.;

    /// Everything about a vertex, which the shader unpacks and `mesh` describes.
    pub(crate) const VERTEX: MeshVertexAttribute = MeshVertexAttribute::new(
        "TerrainVertex",
        0x564f584c,
        VertexFormat::Uint32x4,
    );
    // Steps per block and the origin below zero, repeated in the shader. Chunks
    // span -8 to 56 blocks, because cards reach out of them. Items, hands and
    // travellers lie within two blocks and need finer steps for close layers.
    const CHUNK_STEPS: (f32, f32) = (1024., 8.);
    const MODEL_STEPS: (f32, f32) = (16_384., 2.);

    /// Upload both sheets and resolve each layer's frame stride.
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
        let wind = [Vec4::ZERO; LocalWind::ROWS].to_vec();
        let wind = buffers.add(ShaderBuffer::from(wind));
        app.insert_resource(HeldLight(held_light.clone()));
        // CPU-only sessions can install terrain without the sky presentation plugin.
        let atmosphere = app
            .world_mut()
            .get_resource_or_init::<Atmosphere>()
            .0
            .clone();
        let mut images = app.world_mut().resource_mut::<Assets<Image>>();
        let filtering = images.add(AtlasLayout::filtering());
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
                    .key(TerrainKey { layer, ..default() })
                    .lightmap(lightmap.clone())
                    .atmosphere(atmosphere.clone())
                    .held_light(held_light.clone())
                    .wind(wind.clone())
                    .filtering(filtering.clone())
                    .animation(Vec2::new(
                        layout.stride(layer),
                        TextureRef::FRAME_SECONDS.recip(),
                    ))
                    .build(),
            })
        });
        let items = world.each_ref().map(|source| {
            let source = materials.get(source).expect("installed material");
            let mut item = source.clone();
            item.extension.key.tagged = true;
            materials.add(item)
        });
        let hands = items.each_ref().map(|source| {
            Self::hand_copy(&mut materials, source, TerrainProjection::Hand)
        });
        app.insert_resource(
            Self::builder()
                .materials(world)
                .items(items)
                .hands(hands)
                .atlases(atlases)
                .lightmap(lightmap)
                .wind(wind)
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
        hand.extension.key.projection = projection;
        materials.add(hand)
    }

    /// Dress the body of a traveller or an animal in a sheet of its own, once for the world
    /// and once in a first-person projection.
    ///
    /// Every mesh in these materials needs a `MeshTag` with its packed light level.
    pub(crate) fn cutout(
        &self,
        materials: &mut Assets<TerrainMaterial>,
        texture: Handle<Image>,
        projection: TerrainProjection,
    ) -> [Handle<TerrainMaterial>; 2] {
        let cutout = self
            .items
            .get(RenderLayer::Cutout as usize)
            .and_then(|cutout| materials.get(cutout));
        let mut body = cutout.expect("installed terrain").clone();
        // The parts of a body lie side by side in its sheet, so none may mix with another.
        body.extension.filtering = texture.clone();
        body.base.base_color_texture = Some(texture);
        let body = materials.add(body);
        let hand = Self::hand_copy(materials, &body, projection);
        [body, hand]
    }

    /// Darken the surface right behind a face with a texture of its own.
    ///
    /// The product keeps the light and the fog of that surface.
    pub(crate) fn decal(
        &self,
        materials: &mut Assets<TerrainMaterial>,
        texture: Handle<Image>,
    ) -> Handle<TerrainMaterial> {
        let glass = self
            .materials
            .get(RenderLayer::Translucent as usize)
            .and_then(|glass| materials.get(glass));
        let mut decal = glass.expect("installed terrain").clone();
        decal.base.base_color_texture = Some(texture);
        // Glass in front of it comes later.
        decal.base.depth_bias = 0.;
        materials.add(decal)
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
        buffers: ResMut<'_, Assets<ShaderBuffer>>,
    ) {
        if lightmap.is_changed() {
            terrain.lightmap.rewrite(buffers, &lightmap.0);
        }
    }

    /// Upload the wind of this frame, counted from the current render origin. It stands still
    /// while the world is paused.
    pub(super) fn apply_wind(
        terrain: Res<'_, Self>,
        (wind, origin): (Res<'_, LocalWind>, Res<'_, RenderOrigin>),
        buffers: ResMut<'_, Assets<ShaderBuffer>>,
    ) {
        terrain.wind.rewrite(buffers, &wind.rows(&origin));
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
            // Cards have no back of their own, so culling would hide them.
            RenderLayer::Foliage => (AlphaMode::Mask(0.5), true, 0.),
            RenderLayer::Translucent => {
                (AlphaMode::Multiply, false, Self::GLASS_SORT_BIAS)
            },
            RenderLayer::Fluid => {
                (AlphaMode::Blend, true, Self::BACKDROP_SORT_BIAS)
            },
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

    /// Dress whatever carries its own light like the terrain itself.
    pub(crate) fn surface(
        &self,
        layer: RenderLayer,
    ) -> MeshMaterial3d<TerrainMaterial> {
        let material = self.materials.get(layer as usize);
        MeshMaterial3d(material.expect("terrain layer").clone())
    }

    /// Place static geometry, such as one layer of a chunk, with the alpha mode of its layer.
    pub(crate) fn spawn(
        &self,
        commands: &mut Commands<'_, '_>,
        origin: &RenderOrigin,
        pos: BlockPos,
        layer: RenderLayer,
        mesh: Mesh3d,
    ) -> Entity {
        let entity = commands.spawn((
            // No scene geometry may survive a world switch.
            DespawnOnExit(crate::AppState::Session),
            mesh,
            self.surface(layer),
            // A worker may have started before the last origin change.
            origin.pin(pos),
        ));
        entity.id()
    }

    /// Bind a layer of an item, using the hand projection only in first person.
    ///
    /// Its mesh needs a `MeshTag` with its packed light level.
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
            &self.items
        };
        let handle = materials.get(layer as usize).expect("terrain layer");
        entity.insert(MeshMaterial3d(handle.clone()));
    }

    /// Finalize depth testing and bind the packed vertex attributes uploaded by `mesh`.
    fn configure_pipeline(
        descriptor: &mut RenderPipelineDescriptor,
        layout: &MeshVertexBufferLayoutRef,
        key: TerrainKey,
    ) -> Result<(), SpecializedMeshPipelineError> {
        let TerrainKey {
            projection,
            layer,
            tagged,
        } = key;
        let vertex = &mut descriptor.vertex.shader_defs;
        if projection.first_person() {
            // Hands and items share one vertex projection and the world's fragment shader.
            vertex.push("FIRST_PERSON_HAND".into());
        }
        if tagged {
            vertex.push("TAGGED_LIGHT".into());
        }
        if layer == RenderLayer::Foliage {
            vertex.push("SWAYS".into());
        }
        if layer == RenderLayer::Fluid
            && let Some(fragment) = &mut descriptor.fragment
        {
            fragment.shader_defs.push("WATER".into());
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
        descriptor.vertex.buffers =
            vec![layout.0.get_layout(&[Self::VERTEX.at_shader_location(0)])?];
        Ok(())
    }

    /// Pack terrain, item and skin buffers into four words per vertex.
    ///
    /// They hold two halves each: X and Y, Z and the light with the animation, U
    /// and V. The last word is the tint below the shade.
    #[expect(
        clippy::cast_sign_loss,
        reason = "positions stay above the origin and all other values are nonnegative"
    )]
    pub(crate) fn mesh(data: ChunkMeshData) -> Mesh {
        // The engine cannot read bounds from packed positions.
        let corners =
            || data.positions.iter().map(|&corner| Vec3A::from(corner));
        let bounds = corners()
            .reduce(Vec3A::min)
            .zip(corners().reduce(Vec3A::max))
            .map(|(min, max)| Aabb3d { min, max });
        let small = bounds
            .is_none_or(|b| b.min.abs().max(b.max.abs()).max_element() < 2.);
        let (steps, origin) = if small {
            Self::MODEL_STEPS
        } else {
            Self::CHUNK_STEPS
        };
        let halves =
            |low: u16, high: u16| u32::from(low) | u32::from(high) << 16;
        let mut moves = false;
        let vertices: Vec<_> = data
            .positions
            .iter()
            .zip(&data.uvs)
            .zip(&data.colors)
            .zip(&data.light)
            .map(|(((position, uv), tint), &[sky, block, shade, motion])| {
                // Adding half a step rounds to the nearest one. The casts saturate.
                let [x, y, z] =
                    position.map(|axis| ((axis + origin) * steps + 0.5) as u16);
                // Atlas corners lie on whole steps, and the outer edge of the
                // skin at 1.0 becomes the last step inside the texture.
                let [u, v] =
                    uv.map(|value| (value * AtlasLayout::UV_STEPS) as u16);
                moves |= motion > 0;
                // Six bits hold a sum of four light levels. The corners of a card
                // share one level, which leaves two bits for the kind of its motion.
                debug_assert!(
                    motion < 8 || sky.is_multiple_of(4),
                    "a card with motion {motion} mixes sky levels: {sky}"
                );
                let flags = u16::from(sky | motion >> 3)
                    | u16::from(block) << 6
                    | u16::from(motion & 7) << 12
                    | u16::from(small) << 15;
                [
                    halves(x, y),
                    halves(z, flags),
                    halves(u, v),
                    tint.shaded(shade),
                ]
            })
            .collect();
        // Culling must not hide a plant that leans into the view.
        let bounds = bounds.map(|Aabb3d { min, max }| {
            let reach = if moves { Sway::MOST } else { 0. };
            Aabb3d {
                min: min - reach,
                max: max + reach,
            }
        });
        let mut mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::RENDER_WORLD,
        )
        .with_inserted_attribute(
            Self::VERTEX,
            VertexAttributeValues::Uint32x4(vertices),
        )
        .with_inserted_indices(Indices::U32(data.indices));
        // Bevy keeps 32-bit indices for layers with more than 65,535 vertices.
        mesh.compress_indices();
        mesh.final_aabb = bounds;
        mesh
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        atlas::Atlas,
        avatar::AvatarSkin,
        tests::{Harness, ShaderCode},
    };
    use bevy::mesh::VertexAttributeValues::Uint32x4;
    use bevy::render::render_resource::{DepthStencilState, TextureFormat};
    use std::collections::BTreeSet;
    use voxelith_core::{BlockId, ChunkPos, ChunkStorage, LocalIndex};
    use voxelith_light::ChunkLight;
    use voxelith_mesh::{ChunkMeshes, ColumnTints, MeshInput, PackedTint};

    impl Terrain {
        /// Read packed vertices back in the way of the vertex shader.
        pub(crate) fn unpack(mesh: &Mesh) -> ChunkMeshData {
            let Some(Uint32x4(vertices)) = mesh.attribute(Self::VERTEX) else {
                panic!("terrain vertices have a format of their own");
            };
            let mut data = ChunkMeshData::default();
            for words in vertices {
                let [[x, y], [z, flags], [u, v], _] =
                    words.map(|word| [word & 0xffff, word >> 16]);
                let (steps, origin) = if flags >> 15 == 1 {
                    (16_384., 2.)
                } else {
                    (1024., 8.)
                };
                data.positions
                    .push([x, y, z].map(|axis| axis as f32 / steps - origin));
                data.uvs.push([u, v].map(|axis| axis as f32 / 65_536.));
                let [.., tint] = words;
                let root = |shift: u32| ((tint >> shift) & 255) as f32 / 255.;
                data.colors
                    .push([0, 8, 16].map(|shift| root(shift).powi(2)).into());
                let [sky, block] =
                    [flags & 63, (flags >> 6) & 63].map(|sum| sum as u8);
                let motion = ((flags >> 12) & 7) as u8;
                data.light.push([sky, block, (tint >> 24) as u8, motion]);
            }
            let indices = mesh.indices().expect("indexed terrain").iter();
            data.indices.extend(indices.map(|index| index as u32));
            data
        }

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

    /// Every bundled block and item must survive packing, including all frames of water.
    #[test]
    fn packed_vertices_round_trip() {
        let content = crate::tests::Harness::pack();
        let layout = Atlas::from(&*content).pack().unwrap().layout;
        let tables = layout.tables(&content.blocks);
        let tints = ColumnTints::neutral(content.blocks.colormaps());
        let near = |a: &[f32], b: &[f32], error: f32| {
            a.iter().zip(b).all(|(a, b)| (a - b).abs() <= error)
        };
        let mut animated = 0;
        let mut check = |code: &str, meshes: ChunkMeshes| {
            for data in meshes.0 {
                if data.indices.is_empty() {
                    continue;
                }
                let copy = ChunkMeshData::builder()
                    .positions(data.positions.clone())
                    .uvs(data.uvs.clone())
                    .colors(data.colors.clone())
                    .light(data.light.clone())
                    .indices(data.indices.clone())
                    .build();
                let mesh = Terrain::mesh(copy);
                let packed = Terrain::unpack(&mesh);
                // Half a step of 1/1024 block is far below a screen pixel.
                assert!(
                    near(
                        packed.positions.as_flattened(),
                        data.positions.as_flattened(),
                        1. / 2048. + 1e-6
                    ),
                    "{code}"
                );
                // Atlas corners lie on whole steps.
                assert_eq!(packed.uvs, data.uvs, "{code}");
                assert_eq!(packed.indices, data.indices, "{code}");
                assert_eq!(packed.light, data.light, "{code}");
                animated +=
                    data.light.iter().filter(|v| 1 << v[3] == 32).count();
                // Neutral tints hold no frost, which the vertices replace.
                assert_eq!(packed.colors, data.colors, "{code}");
                // Culling must see every corner of the unpacked geometry.
                let bounds = mesh.final_aabb.unwrap();
                for corner in &data.positions {
                    let corner = Vec3A::from(*corner);
                    assert!(
                        corner.cmpge(bounds.min).all()
                            && corner.cmple(bounds.max).all(),
                        "{code}"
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
                let mesh = ChunkMeshes::of_item(model, |path| layout.uv(path));
                check(&item.code, mesh);
            }
        }
        assert!(animated > 0, "water keeps its 32 frames");
    }

    /// Plants in the world keep their light and all five bits of their motion, and the
    /// bounds leave room for the wind.
    #[test]
    fn packed_plants_keep_their_motion() {
        let content = crate::tests::Harness::pack();
        let blocks = &content.blocks;
        let layout = Atlas::from(&*content).pack().unwrap().layout;
        let tables = layout.tables(blocks);
        let mut cells = ChunkStorage::Uniform(BlockId::AIR);
        let codes = ["grass-medium", "reed-lower", "leaves-oak", "lichen"];
        for (x, code) in (4..).step_by(4).zip(codes) {
            let id = blocks.id(&format!("base:{code}")).unwrap();
            cells.set(LocalIndex::new(x, 8, 8), id);
        }
        // A stem stands in water, which from afar hides it.
        let id = |code: &str| blocks.id(&format!("base:{code}")).unwrap();
        let at = LocalIndex::new(24, 8, 8);
        cells.set(at, id("water-fresh"));
        let inner = [(at, id("milfoil"))].into();
        let light = ChunkLight::Uniform(0x3b);
        for distant in [false, true] {
            let mut chunks = [None; MeshInput::SLOTS];
            chunks[MeshInput::CENTER] = Some(&cells);
            let mut lights = [None; MeshInput::SLOTS];
            lights[MeshInput::CENTER] = Some(&light);
            let ChunkMeshes([_, _, plants, ..]) = MeshInput::builder()
                .chunks(chunks)
                .light(lights)
                .inner(Some(&inner))
                .blocks(&tables.blocks)
                .tints(&ColumnTints::neutral(blocks.colormaps()))
                .distant(distant)
                .build()
                .mesh_at(ChunkPos(IVec3::ZERO));
            let light = plants.light.clone();
            let kinds: BTreeSet<_> = light.iter().map(|l| l[3] >> 3).collect();
            // Bending plants, leaves, and near by also those in a current.
            let expected = if distant { 0..2 } else { 0..3 };
            assert_eq!(kinds, expected.collect());
            let corners = plants.positions.clone();
            let mesh = Terrain::mesh(plants);
            let packed = Terrain::unpack(&mesh).light.into_iter();
            // Undo what the shader undoes for cards.
            let shown = packed.map(|[sky, block, shade, steps]| {
                [sky & 60, block, shade, steps | (sky & 3) << 3]
            });
            assert!(shown.eq(light));
            let bounds = mesh.final_aabb.unwrap();
            for corner in corners.into_iter().map(Vec3A::from) {
                let [low, high] = [corner - Sway::MOST, corner + Sway::MOST];
                assert!(low.cmpge(bounds.min - 1e-5).all());
                assert!(high.cmple(bounds.max + 1e-5).all());
            }
        }
    }

    /// The packed layout preserves whole skin texels and saturates the outer edge.
    #[test]
    fn terrain_vertex_stride_and_skin_uvs() {
        let data = ChunkMeshData::builder()
            .positions(vec![[0.; 3]; 3])
            .uvs(vec![[0., 1.], [1., 0.], [1. / 128., 127. / 128.]])
            .colors(vec![PackedTint::WHITE; 3])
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
            TerrainKey::default(),
        )
        .unwrap();
        let buffer = &descriptor.vertex.buffers[0];
        assert_eq!(buffer.array_stride, 16);
        let last = 65_535. / 65_536.;
        assert_eq!(
            Terrain::unpack(&mesh).uvs,
            [[0., last], [last, 0.], [1. / 128., 127. / 128.]]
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
                .colors(vec![PackedTint::WHITE; count])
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

    /// Near texels have one color and an edge as wide as a pixel. Far ones stay untouched.
    #[test]
    fn near_texels_stay_sharp_with_smooth_edges() {
        let code = ShaderCode::new(include_str!("texels.wesl"));
        let crisp = |texel: f32, width: f32| {
            let call = format!(
                "crisp(vec2f({texel:?}, 7.5), vec2f({width:?}, {width:?}))"
            );
            let place = code.call(&call, None);
            assert_eq!(place[1], 7.5);
            place[0]
        };
        // A pixel covers an eighth of a texel, so the edge begins half of that before it.
        for (texel, place) in [
            (40., 40.),
            (40.03125, 40.25),
            (40.0625, 40.5),
            (40.3, 40.5),
            (40.9, 40.5),
            (40.96875, 40.75),
            (41., 41.),
        ] {
            assert!((crisp(texel, 0.125) - place).abs() < 1e-4, "{texel}");
        }
        for texel in [40., 40.2, 40.5, 40.8] {
            for width in [1., 3., 60.] {
                assert!((crisp(texel, width) - texel).abs() < 1e-4, "{texel}");
            }
            // A constant coordinate has no width at all.
            assert!((crisp(texel, 0.) - 40.5).abs() < 0.51, "{texel}");
        }
        // Nothing jumps on the way from near to far.
        let ways = (1..=40).map(|n| crisp(40.2, n as f32 / 40.));
        let ways: Vec<_> = ways.collect();
        assert!(ways.windows(2).all(|it| (it[0] - it[1]).abs() < 0.07));
    }

    /// The terrain blends texels, but bodies and the interface keep the sampler of their
    /// own sheets.
    #[test]
    fn only_the_terrain_filters_between_texels() {
        use bevy::image::ImageSampler;
        let Harness(mut app, _peer) = Harness::bundled(None);
        AvatarSkin::install(&mut app, Harness::wardrobe());
        let world = app.world();
        let terrain = world.resource::<Terrain>();
        let materials = world.resource::<Assets<TerrainMaterial>>();
        let images = world.resource::<Assets<Image>>();
        let filtering = |handle: &Handle<TerrainMaterial>| {
            let material = materials.get(handle).unwrap();
            images.get(&material.extension.filtering).unwrap()
        };
        let all = terrain.materials.iter().chain(&terrain.items);
        for handle in all.chain(&terrain.hands) {
            assert_eq!(filtering(handle).sampler, ImageSampler::linear());
        }
        let skin = world.resource::<AvatarSkin>();
        for handle in [&skin.body, &skin.hand] {
            assert_eq!(filtering(handle).sampler, ImageSampler::nearest());
        }
    }

    /// Hands have separate shader variants without duplicating any texture or light storage.
    #[test]
    fn hand_materials_reuse_terrain_bindings() {
        let Harness(mut app, _peer) = Harness::bundled(None);
        AvatarSkin::install(&mut app, Harness::wardrobe());
        let body = app.world().resource::<AvatarSkin>().body.clone();
        app.update();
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
            let [a, b] = [a, b].map(|m| m.extension.bind_group_data());
            assert_eq!(a.projection, TerrainProjection::World);
            assert_eq!(b, TerrainKey { projection, ..a });
        };
        compare(&body, &hand, TerrainProjection::Sleeve);
        for (base, hand) in terrain.items.iter().zip(&terrain.hands) {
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
        let Harness(mut app, _peer) = Harness::bundled(None);
        AvatarSkin::install(&mut app, Harness::wardrobe());
        let world = app.world();
        let skin = world.resource::<AvatarSkin>();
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
        for (key, expected) in [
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
            Terrain::configure_pipeline(&mut descriptor, &layout, key).unwrap();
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
            (RenderLayer::Foliage, AlphaMode::Mask(0.5), true, 0.),
            (
                RenderLayer::Translucent,
                AlphaMode::Multiply,
                false,
                Terrain::GLASS_SORT_BIAS,
            ),
            (
                RenderLayer::Fluid,
                AlphaMode::Blend,
                true,
                Terrain::BACKDROP_SORT_BIAS,
            ),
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
        // The shader learns from the key how water and plants differ from the rest.
        for layer in RenderLayer::ALL {
            let extension = &materials.get(handle(layer)).unwrap().extension;
            assert_eq!(extension.bind_group_data().layer, layer);
        }
    }

    /// Only the surface of water reads the depth behind it, and only plants sway.
    #[test]
    fn shaders_know_water_and_plants() {
        let layout = Terrain::mesh(default())
            .get_mesh_vertex_buffer_layout(&mut default());
        for layer in RenderLayer::ALL {
            let mut descriptor = RenderPipelineDescriptor {
                fragment: Some(default()),
                ..default()
            };
            let key = TerrainKey { layer, ..default() };
            Terrain::configure_pipeline(&mut descriptor, &layout, key).unwrap();
            let vertex = descriptor.vertex.shader_defs;
            let fragment = descriptor.fragment.unwrap().shader_defs;
            let [water, plants] =
                [RenderLayer::Fluid, RenderLayer::Foliage].map(|l| l == layer);
            assert_eq!(fragment.contains(&"WATER".into()), water, "{layer:?}");
            assert_eq!(vertex.contains(&"SWAYS".into()), plants, "{layer:?}");
        }
    }

    /// Glass must sort last without pulling its fragments in front of the frame.
    #[test]
    fn glass_sort_bias_stays_out_of_depth_testing() {
        use bevy::render::render_resource::CompareFunction;
        use bevy::render::render_resource::DepthBiasState;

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
            TerrainKey::default(),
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
