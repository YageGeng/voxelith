//! Render replicated pickups using the terrain atlas, lightmap and floating origin.
mod motion;
mod renderer;
mod shape;

use std::{collections::HashMap, mem};

use crate::session::SessionResources;
use bevy::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::{Content, Gear, ItemId, RenderLayer};
use voxelith_mesh::{ChunkMeshes, ColumnTints};

use crate::{
    ClientSet, ClientState,
    atlas::{AtlasLayout, BlockTables},
    avatar::{Hand, Side},
};

pub(crate) use renderer::{HeldItems, ItemRenderer};
pub(crate) use shape::Grip;
use shape::{Frame, ItemShape};

pub(crate) struct ItemPlugin;

impl Plugin for ItemPlugin {
    /// Attach after lighting and animate after deferred mesh insertion, including on spawn.
    fn build(&self, app: &mut App) {
        app.session_cleanup::<ItemVisuals>().add_systems(
            Update,
            (ItemRenderer::attach, ItemVisuals::animate)
                .chain()
                .after(ClientSet::Present)
                .run_if(in_state(ClientState::Playing)),
        );
    }
}

/// Reuse immutable geometry across all replicas of the same item, in whatever light.
#[derive(Resource)]
pub(crate) struct ItemVisuals {
    shapes: HashMap<ItemLook, ItemShape>,
    // Left-handed geometry needs its own winding, but both views share each upload.
    meshes: HashMap<(ItemLook, Side), ItemLayers<Handle<Mesh>>>,
}

/// An item and how far it is drawn, since a bow bends with its string.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ItemLook {
    pub(crate) item: ItemId,
    /// Zero for the item at rest, and then one for each of its models from slack to full, or
    /// the float of a rod.
    stage: usize,
}

impl From<ItemId> for ItemLook {
    /// Most things look the same all the time.
    fn from(item: ItemId) -> Self {
        Self { item, stage: 0 }
    }
}

impl ItemLook {
    /// Pick the float of a rod instead of the rod itself.
    pub(crate) fn float(rod: ItemId) -> Self {
        Self {
            item: rod,
            stage: 1,
        }
    }

    /// Bend a bow only as far as two short arms can hold it between them.
    pub(crate) fn at_arms_length(self) -> Self {
        let stage = self.stage.min(1);
        Self { stage, ..self }
    }

    /// Pick one of this many models. Only a full draw shows the last one.
    pub(crate) fn drawn(item: ItemId, models: usize, power: f32) -> Self {
        let stage = if power >= 1. {
            models
        } else {
            let bent = power * models.saturating_sub(1) as f32;
            #[expect(clippy::cast_sign_loss, reason = "no power is negative")]
            let bent = bent as usize;
            models.min(1 + bent)
        };
        Self { item, stage }
    }
}

// Align the cached handles and each replica's children with the terrain material slots.
type ItemLayers<T> = [Option<T>; RenderLayer::ALL.len()];

/// Keep motion and inherited visibility on the replica after moving its meshes to children.
#[derive(Component, TypedBuilder)]
#[require(Transform, Visibility)]
struct ItemMesh {
    look: ItemLook,
    /// The hand that holds it, unless it lies in the world.
    #[builder(default)]
    hand: Option<Hand>,
    level: u8,
    layers: ItemLayers<Entity>,
}

/// An item that lies still in the world, such as the food on a rack, for nobody to pick up.
#[derive(Component, PartialEq)]
pub(crate) struct RestingItem {
    pub item: ItemId,
    pub place: RestingPlace,
}

/// How much room a resting item has.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum RestingPlace {
    /// It fills the cell around its position like the block itself.
    Cell,
    /// It lies on the floor of a pickup box in the size of an item.
    Open,
    /// The same between two walls this far apart, so that it may have to shrink.
    Between(f32),
}

impl ItemVisuals {
    // Depths in blocks, two texels for a whole picture and one for a single stalk.
    const PICTURE: f32 = 1. / 16.;
    const STALK: f32 = 1. / 32.;

    /// Resolve isolated models and thick pictures once per negotiated item table.
    pub(crate) fn new(
        content: &Content,
        atlas: &AtlasLayout,
        tables: &BlockTables,
    ) -> Self {
        // Use the same neutral climate and terrain geometry as the baked icons.
        let tints = ColumnTints::neutral(content.blocks.colormaps());
        // Pictures and cards have no body of their own.
        let thicken = |model: &mut ChunkMeshes, depth| {
            let pictures = mem::take(&mut model[RenderLayer::Foliage]);
            model[RenderLayer::Cutout] = atlas.thicken(&pictures, depth);
        };
        let mut shapes = HashMap::new();
        for (item, def) in content.items.iter() {
            // A flat UI override must never replace a world model, including the torch.
            // Icons, plants and the cards of a model would vanish when seen from
            // the side, so each case also names their depth.
            let (mut model, shape, depth) = if let Some(model) = &def.model {
                let mesh = ChunkMeshes::of_item(model, |path| atlas.uv(path));
                (mesh, Some(&model.shape), Some(Self::STALK))
            } else if let Some(block) = def.block {
                let mesh = ChunkMeshes::of_block(block, &tables.blocks, &tints);
                let def =
                    content.blocks.def(block).expect("registered block item");
                // The spines of a cactus stay flat, as in the world.
                let depth = def.shape.is_plant().then_some(Self::PICTURE);
                (mesh, Some(&def.shape), depth)
            } else {
                let mut mesh = ChunkMeshes::default();
                mesh[RenderLayer::Foliage] = atlas.uv(&def.texture).into();
                (mesh, None, Some(Self::PICTURE))
            };
            if let Some(depth) = depth {
                thicken(&mut model, depth);
            }
            let mut frame = Frame::new(&model, depth.is_some());
            // A drawn bow stays in the same hand, so it only needs its other models. They
            // share one frame, which keeps the bow from shrinking while its limbs bend.
            let drawn: Vec<_> = def
                .gear()
                .map_or(&[][..], Gear::drawn)
                .iter()
                .map(|stage| {
                    let mut mesh =
                        ChunkMeshes::of_item(stage, |path| atlas.uv(path));
                    thicken(&mut mesh, Self::STALK);
                    frame.fit(&mesh);
                    (mesh, Some(&stage.shape))
                })
                .collect();
            let looks = std::iter::once((model, shape)).chain(drawn);
            for (stage, (model, shape)) in looks.enumerate() {
                let mut shape = ItemShape::new(def, model, shape, frame);
                if stage > 0 {
                    shape.grip = Grip::Drawn;
                }
                shapes.insert(ItemLook { item, stage }, shape);
            }
            // The float is a thing of its own, however long the rod is.
            if let Some(float) = def.gear().and_then(Gear::float) {
                let mut mesh =
                    ChunkMeshes::of_item(float, |path| atlas.uv(path));
                thicken(&mut mesh, Self::STALK);
                let frame = Frame::new(&mesh, true);
                let shape =
                    ItemShape::new(def, mesh, Some(&float.shape), frame);
                shapes.insert(ItemLook::float(item), shape);
            }
        }
        Self {
            shapes,
            meshes: HashMap::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ClientContent, render::Terrain, tests::Harness};
    use bevy::mesh::MeshTag;
    use voxelith_core::ItemStack;
    use voxelith_mesh::PackedTint;
    use voxelith_protocol::{DroppedItem, ItemPosition};

    impl Harness {
        /// Collect the expected layers one frame after spawning above the fixture's torch.
        pub(super) fn spawn_drop<const N: usize>(
            &mut self,
            code: &str,
        ) -> (Entity, [Entity; N]) {
            let world = self.0.world_mut();
            let content = &world.resource::<ClientContent>().0;
            let item = content.items.id(code).unwrap();
            let stack = ItemStack::fresh(item, 1, content).unwrap();
            let entity = world
                .spawn((
                    DroppedItem { stack },
                    ItemPosition(bevy::math::DVec3::new(3.5, 5.125, 5.5)),
                ))
                .id();
            self.0.update();
            let world = self.0.world();
            let layers = world.get::<Children>(entity).expect("drop layers");
            assert!(world.get::<Mesh3d>(entity).is_none(), "{code}");
            (
                entity,
                layers[..].try_into().expect("one child per nonempty layer"),
            )
        }

        /// Move a point in the cell of a model into the units of its uploaded mesh.
        pub(crate) fn mesh_point(&self, item: ItemId, point: Vec3) -> Vec3 {
            let visuals = self.0.world().resource::<ItemVisuals>();
            visuals.shapes[&item.into()].frame.apply(point)
        }

        /// Measure everything that shows of an item at its place in the world.
        pub(super) fn drop_bounds(&self, entity: Entity) -> [Vec3; 2] {
            let world = self.0.world();
            let place = world.get::<Transform>(entity).unwrap();
            let layers = world.get::<Children>(entity).unwrap();
            let points = layers.iter().flat_map(|layer| {
                Terrain::unpack(self.layer_mesh(layer)).positions
            });
            let points = points.map(|p| place.transform_point(p.into()));
            let points: Vec<_> = points.collect();
            [Vec3::min, Vec3::max].map(|pick| {
                points.iter().copied().reduce(pick).expect("visible item")
            })
        }

        /// Inspect the same uploaded vertex buffers on dropped and held layers.
        pub(crate) fn layer_mesh(&self, entity: Entity) -> &Mesh {
            let world = self.0.world();
            let handle = world.get::<Mesh3d>(entity).unwrap();
            world.resource::<Assets<Mesh>>().get(handle).unwrap()
        }

        /// A body needs faces along three independent axes, unlike a flat picture.
        pub(crate) fn assert_model_faces(&self, layer: Entity) {
            let mesh = Terrain::unpack(self.layer_mesh(layer));
            let mut axes = Vec3::ZERO;
            for corners in mesh.indices.as_chunks::<3>().0 {
                let [a, b, c] =
                    corners.map(|i| Vec3::from(mesh.positions[i as usize]));
                axes = axes.max((b - a).cross(c - a).normalize().abs());
            }
            assert!(axes.abs_diff_eq(Vec3::ONE, 1e-5), "{axes:?}");
        }
    }

    /// An icon gains a body, which turns like every other drop.
    #[test]
    fn model_free_drop_is_two_pixels_thick() {
        let mut session = Harness::new();
        let code = "base:stick";
        let (drop, [layer]) = session.spawn_drop(code);
        let world = session.0.world();
        // The fixture clock is at zero, before any pickup spin is applied.
        assert_eq!(
            world.get::<Transform>(drop).unwrap().rotation,
            Quat::IDENTITY
        );
        let items = &world.resource::<ClientContent>().0.items;
        let path = &items.def(items.id(code).unwrap()).unwrap().texture;
        let uv = world.resource::<crate::ClientAssets>().atlas.uv(path);
        let ([u, v], [s, t]) = (uv.min, uv.max);
        // Compare what the shader decodes with the CPU atlas.
        let slab = Terrain::unpack(session.layer_mesh(layer));
        // Two of 32 pixels are a sixteenth of the whole picture.
        let (h, front) = (0.5, 1. / 32.);
        assert_eq!(
            slab.positions[..4],
            [
                [-h, 0., front],
                [h, 0., front],
                [h, 1., front],
                [-h, 1., front]
            ]
        );
        let size = world.get::<Transform>(drop).unwrap().scale;
        assert_eq!(size, Vec3::splat(0.45));
        assert_eq!(slab.uvs[..4], [[u, t], [s, t], [s, v], [u, v]]);
        assert_eq!(slab.light[..8], [[0, 0, 100, 0]; 8]);
        assert_eq!(world.get::<MeshTag>(layer), Some(&MeshTag::new(0x0f)));
        assert!(slab.colors.iter().all(|&color| color == PackedTint::WHITE));
        for [_, _, z] in &slab.positions {
            assert_eq!(z.abs(), front);
        }
        // The rim closes the slab on all sides.
        session.assert_model_faces(layer);
    }

    /// Plants are as thick as icons, so none of them vanishes when it turns sideways.
    #[test]
    fn plants_have_a_body() {
        let session = Harness::bundled(None);
        let world = session.0.world();
        let content = &world.resource::<ClientContent>().0;
        let visuals = world.resource::<ItemVisuals>();
        let mut plants = 0;
        for (id, def) in content.items.iter() {
            let block = def.block.and_then(|block| content.blocks.def(block));
            let Some(block) = block.filter(|block| block.shape.is_plant())
            else {
                continue;
            };
            let model = &visuals.shapes[&id.into()].model;
            // A closed body needs no layer that shows the back of its faces.
            for layer in RenderLayer::ALL {
                let empty = model[layer].indices.is_empty();
                assert_eq!(empty, layer != RenderLayer::Cutout, "{}", def.code);
            }
            let cards = block.art.models.iter().map(|model| model.0.len());
            let faces = model[RenderLayer::Cutout].positions.as_chunks().0;
            assert!(faces.len() > 2 * cards.max().unwrap(), "{}", def.code);
            // Both faces and the whole rim of a body face away from each other.
            let areas = faces.iter().map(|corners: &[_; 4]| {
                let [a, b, _, d] = corners.map(Vec3::from_array);
                (b - a).cross(d - a)
            });
            assert!(areas.sum::<Vec3>().length() < 1e-4, "{}", def.code);
            plants += 1;
        }
        assert!(plants > 0);
    }

    /// Loose stalks are thin bodies of their own texture around the boxes of a model.
    #[test]
    fn cards_of_a_model_have_a_body() {
        let session = Harness::bundled(None);
        let world = session.0.world();
        let items = &world.resource::<ClientContent>().0.items;
        let visuals = world.resource::<ItemVisuals>();
        let atlas = &world.resource::<crate::ClientAssets>().atlas;
        let mut stalks = 0;
        let models = items.iter().flat_map(|(item, def)| {
            let looks = (0..).map(move |stage| ItemLook { item, stage });
            looks
                .zip(def.models())
                .map(move |(look, model)| (look, model, def))
        });
        for (look, model, def) in models {
            let layers = &visuals.shapes[&look].model;
            // The boxes stay on their layer, and nothing needs the backs of its faces.
            assert!(!layers[RenderLayer::Opaque].indices.is_empty());
            assert!(layers[RenderLayer::Foliage].indices.is_empty());
            let body = &layers[RenderLayer::Cutout];
            let cards = model.cards.iter().flat_map(|cards| &cards.0);
            assert_eq!(body.indices.is_empty(), model.cards.is_none());
            // Every texel comes from the sheets of the cards.
            let tiles: Vec<_> =
                cards.clone().map(|card| atlas.uv(&card.texture)).collect();
            let inside = |uv: &[f32; 2]| {
                let at = Vec2::from(*uv);
                tiles.iter().any(|tile| {
                    let [low, high] = [tile.min, tile.max].map(Vec2::from);
                    at.cmpge(low).all() && at.cmple(high).all()
                })
            };
            assert!(body.uvs.iter().all(inside), "{}", def.code);
            let faces = body.positions.as_chunks::<4>().0;
            for card in cards {
                let [a, b, _, d] = card.corners;
                let normal = (b - a).cross(d - a).normalize();
                for side in [normal, -normal] {
                    let face = card.corners.map(|corner| corner + side / 64.);
                    let drawn = faces.iter().any(|quad| {
                        face.iter().all(|corner| {
                            let mut quad = quad.iter().copied().map(Vec3::from);
                            quad.any(|at| at.abs_diff_eq(*corner, 1e-5))
                        })
                    });
                    assert!(drawn, "{} {:?}", def.code, card.corners);
                }
                stalks += 1;
            }
        }
        assert!(stalks > 0);
    }

    /// A water drop must retain the full animation strip, unlike a baked icon.
    #[test]
    fn water_drop_keeps_animation_frames() {
        let mut session = Harness::bundled(None);
        let (_, [layer]) = session.spawn_drop("base:water-fresh");
        let light = Terrain::unpack(session.layer_mesh(layer)).light;
        assert_eq!(light.len(), 24);
        assert!(light.iter().all(|v| 1 << v[3] == 32));
    }

    /// Sprite overrides apply only in the UI, and tools and food have their own geometry.
    #[test]
    fn drops_use_three_dimensional_models() {
        let mut session = Harness::bundled(None);
        for code in [
            "base:torch",
            "base:torch-out",
            "base:fire-pit",
            "base:stone-axe",
            "base:stick",
            "base:bolete",
        ] {
            let (_, [layer]) = session.spawn_drop(code);
            session.assert_model_faces(layer);
        }
    }

    /// Planks keep the original six full tiles when standalone artwork is packed.
    #[test]
    fn planks_keep_model_faces() {
        let session = Harness::bundled(None);
        let world = session.0.world();
        let content = &world.resource::<ClientContent>().0;
        let visuals = world.resource::<ItemVisuals>();
        let layout = &world.resource::<crate::ClientAssets>().atlas;
        let planks = content.items.id("base:planks").unwrap();
        let def = content.items.def(planks).unwrap();
        let face = layout.uv(&def.texture);
        // Every model face must still use the complete, untinted planks tile.
        let planks_mesh =
            &visuals.shapes[&planks.into()].model[RenderLayer::Opaque];
        let ([u, v], [s, t]) = (face.min, face.max);
        assert_eq!(planks_mesh.indices.len(), 6 * 6);
        assert_eq!(planks_mesh.uvs, [[u, t], [s, t], [s, v], [u, v]].repeat(6));
        assert_eq!(planks_mesh.colors, [PackedTint::WHITE; 24]);
    }

    /// A bow bends step by step, and only a full draw shows its last model.
    #[test]
    fn power_picks_the_drawn_model() {
        let item = ItemId(3);
        for (models, power, stage) in [
            (3, 0., 1),
            (3, 0.01, 1),
            (3, 0.49, 1),
            (3, 0.51, 2),
            (3, 0.99, 2),
            (3, 1., 3),
            (1, 0.5, 1),
            (0, 1., 0),
        ] {
            let look = ItemLook::drawn(item, models, power);
            assert_eq!(look, ItemLook { item, stage }, "{models} {power}");
        }
        assert_eq!(ItemLook::from(item).stage, 0);
        // The arms of a body never hold more than the first bend.
        for (power, stage) in [(0., 1), (1., 1)] {
            let look = ItemLook::drawn(item, 4, power).at_arms_length();
            assert_eq!(look, ItemLook { item, stage });
        }
        assert_eq!(ItemLook::from(item).at_arms_length().stage, 0);
    }
}
