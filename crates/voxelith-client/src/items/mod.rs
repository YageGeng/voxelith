//! Render replicated pickups using the terrain atlas, lightmap and floating origin.
mod glow;
mod motion;
mod renderer;
mod shape;

use std::{collections::HashMap, mem};

use crate::session::SessionResources;
use bevy::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::{
    Content, Dye, Face, Gear, ItemDef, ItemId, ItemStack, RenderLayer,
    ShapeBox, VoxelFace,
};
use voxelith_light::PackedLight;
use voxelith_mesh::{
    ChunkMeshData, ChunkMeshes, ColumnTints, PackedTint, UvRect,
};

use crate::{
    ClientSet, ClientState,
    atlas::{AtlasLayout, BlockTables},
    avatar::{Hand, Side},
    shafts::Shafts,
};

pub(crate) use glow::Glow;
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

/// An item and the state that it shows, since a bow bends with its string.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ItemLook {
    pub(crate) item: ItemId,
    stage: Stage,
    /// The color of clothes, which all have the shape of the plain ones.
    tint: Option<Dye>,
}

impl From<(ItemId, Stage)> for ItemLook {
    /// Show an item in one of its states and in its own colors.
    fn from((item, stage): (ItemId, Stage)) -> Self {
        let tint = None;
        Self { item, stage, tint }
    }
}

/// The states of items that look like something else.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
enum Stage {
    /// The item as it lies around.
    #[default]
    Rest,
    /// A bow with one of its other models, from slack to full.
    Drawn(usize),
    /// What flies off a rod at the end of its line.
    Float,
    /// A pan in both hands.
    Washed,
    /// Metal, or a crucible with any metal in it, by its place in [`Glow::stages`].
    Hot(usize),
    /// A crucible with cold metal, by the place of the metal in its book.
    Cold(usize),
}

impl From<ItemId> for ItemLook {
    /// Most things look the same all the time.
    fn from(item: ItemId) -> Self {
        (item, Stage::Rest).into()
    }
}

impl ItemLook {
    /// Show what is in a crucible, and how much metal of so many degrees glows.
    pub(crate) fn of(
        stack: &ItemStack,
        degrees: f64,
        content: &Content,
    ) -> Self {
        let item = stack.item;
        let metals = &content.metals;
        let stage = if let Some(blend) = stack.blend() {
            let mut all = metals.all().iter();
            let molten = metals.molten(&blend).map(|it| it.metal.ingot);
            let kind = all.position(|metal| Some(metal.ingot) == molten);
            kind.map(|kind| Self::melted(kind, Glow::stage(degrees)))
        } else {
            let hot = Glow::stage(degrees);
            (hot > 0 && content.heats(item).is_some())
                .then_some(Stage::Hot(hot))
        };
        Self {
            item,
            stage: stage.unwrap_or_default(),
            tint: stack.tint,
        }
    }

    /// Forget the color, which no shape depends on.
    fn plain(self) -> Self {
        Self { tint: None, ..self }
    }

    /// Tell how a crucible with some metal looks. Once it glows, every metal does so alike.
    fn melted(kind: usize, heat: usize) -> Stage {
        if heat > 0 {
            Stage::Hot(heat)
        } else {
            Stage::Cold(kind)
        }
    }

    /// Pick the float of a rod instead of the rod itself.
    pub(crate) fn float(rod: ItemId) -> Self {
        (rod, Stage::Float).into()
    }

    /// Pick a pan that both hands hold.
    pub(crate) fn panning(pan: ItemId) -> Self {
        (pan, Stage::Washed).into()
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
        // Without other models a bow stays as it is.
        let stage = match stage {
            0 => Stage::Rest,
            _ => Stage::Drawn(stage),
        };
        (item, stage).into()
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
    level: PackedLight,
    layers: ItemLayers<Entity>,
}

/// An item that lies still in the world, such as the food on a rack, for nobody to pick up.
#[derive(Component, PartialEq)]
pub(crate) struct RestingItem {
    pub look: ItemLook,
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

    /// Find the shape of a look, which no color changes.
    fn shape(&self, look: ItemLook) -> Option<&ItemShape> {
        self.shapes.get(&look.plain())
    }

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
                let mut mesh =
                    ChunkMeshes::of_block(block, &tables.blocks, &tints);
                let turns = &mut mesh[RenderLayer::Foliage];
                Shafts::rest(turns, block, content, atlas);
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
            let drawn = def.gear().map_or(&[][..], Gear::drawn);
            // Both hands only hold the same pan in another way.
            let pan = def.pan.is_some() || def.panful.is_some();
            let washed = def.model.as_deref().filter(|_| pan);
            let drawn: Vec<_> = drawn
                .iter()
                .chain(washed)
                .map(|stage| {
                    let mut mesh =
                        ChunkMeshes::of_item(stage, |path| atlas.uv(path));
                    thicken(&mut mesh, Self::STALK);
                    frame.fit(&mesh);
                    (mesh, Some(&stage.shape))
                })
                .collect();
            let looks = std::iter::once((model, shape)).chain(drawn);
            for (index, (model, shape)) in looks.enumerate() {
                let mut shape = ItemShape::new(def, model, shape, frame);
                let stage = match index {
                    0 => Stage::Rest,
                    _ if pan => Stage::Washed,
                    _ => Stage::Drawn(index),
                };
                shape.grip = match stage {
                    Stage::Washed => Grip::Pan,
                    Stage::Drawn(_) => Grip::Drawn,
                    _ => shape.grip,
                };
                shapes.insert((item, stage).into(), shape);
            }
            for (stage, model) in Self::metal(item, def, content, atlas) {
                let shape = def.model.as_deref().map(|it| &it.shape);
                let mut shape = ItemShape::new(def, model, shape, frame);
                shape.glows = matches!(stage, Stage::Hot(_));
                shapes.insert((item, stage).into(), shape);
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

    /// Build the other looks of an item that consists of metal or holds some, by their stage.
    fn metal(
        item: ItemId,
        def: &ItemDef,
        content: &Content,
        atlas: &AtlasLayout,
    ) -> Vec<(Stage, ChunkMeshes)> {
        let Some(model) = def.model.as_deref() else {
            return Vec::new();
        };
        let metals = &content.metals;
        if content.heats(item).is_some() {
            let own = ChunkMeshes::of_item(model, |path| atlas.uv(path));
            let glows = Glow::stages().enumerate();
            let glows = glows.filter_map(|(heat, glow)| {
                let painted = glow?.paint(&own, atlas.white());
                Some((Stage::Hot(heat), painted))
            });
            return glows.collect();
        }
        let Some(room) = def.crucible.and_then(|it| it.metal) else {
            return Vec::new();
        };
        let mut looks = Vec::new();
        for (kind, metal) in metals.all().iter().enumerate() {
            let ingot = content.items.def(metal.ingot);
            let picture = ingot.and_then(|def| def.model.as_ref());
            let picture = picture.map_or([atlas.white(); 6], |model| {
                model.textures.each_ref().map(|it| atlas.uv(it.path()))
            });
            let glows = Glow::stages().enumerate();
            for (heat, glow) in
                glows.filter(|(heat, _)| kind == 0 || *heat == 0)
            {
                let mut mesh =
                    ChunkMeshes::of_item(model, |path| atlas.uv(path));
                mesh[RenderLayer::Cutout] =
                    Self::surface(&room, glow, &picture, atlas);
                looks.push((ItemLook::melted(kind, heat), mesh));
            }
        }
        looks
    }

    /// Show the top of the metal in a crucible, in its own picture or in the color of its heat.
    fn surface(
        room: &ShapeBox,
        glow: Option<Glow>,
        picture: &[UvRect; 6],
        atlas: &AtlasLayout,
    ) -> ChunkMeshData {
        let (color, uvs) = glow.map_or((Vec3::ONE, *picture), |glow| {
            glow.shade(atlas.white(), || *picture)
        });
        let tint = PackedTint::from(color.to_array());
        let top = VoxelFace {
            face: Face::Up,
            bounds: *room,
        };
        ChunkMeshData::of_faces([(top, tint)], &uvs, PackedLight::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        ClientClock, ClientContent, ClientInventory, render::Terrain,
        tests::Harness, view::Perspective,
    };
    use bevy::mesh::MeshTag;
    use voxelith_core::{Hot, Load, Melt};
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

        /// Remember a heat of this very moment.
        fn hot(&self, degrees: u16) -> Hot {
            let clock = self.0.world().resource::<ClientClock>();
            Hot::new(degrees, clock.now().total_hours)
        }

        /// Drop one thing of so many degrees, a crucible with some metal in it.
        pub(super) fn hot_drop(
            &mut self,
            code: &str,
            units: u16,
            degrees: u16,
        ) -> Entity {
            let hot = Some(self.hot(degrees));
            let world = self.0.world_mut();
            let content = &world.resource::<ClientContent>().0;
            let find = |code| content.items.id(code).unwrap();
            let metal = find("base:copper-ingot");
            let load = Load::Melt(Melt { metal, units }.into());
            let stack = ItemStack {
                hot,
                load: (units > 0).then_some(load),
                ..ItemStack::fresh(find(code), 1, content).unwrap()
            };
            let place = bevy::math::DVec3::new(3.5, 5.125, 5.5);
            let drop = (DroppedItem { stack }, ItemPosition(place));
            let drop = world.spawn(drop).id();
            self.0.update();
            drop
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
            let float = matches!(def.gear(), Some(Gear::Rod(_)));
            let looks = (0..).map(move |index| {
                let stage = match index {
                    0 => Stage::Rest,
                    _ if float => Stage::Float,
                    _ => Stage::Drawn(index),
                };
                ItemLook::from((item, stage))
            });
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

    /// Metal lies in its crucible, below the rim, and shines by itself while it is hot.
    #[test]
    fn crucibles_show_their_metal() {
        let mut session = Harness::bundled(None);
        let empty = session.hot_drop("base:crucible", 0, 1200);
        let bounds = session.drop_bounds(empty);
        let layers = |session: &Harness, drop| {
            session.0.world().get::<Children>(drop).unwrap()[..].to_vec()
        };
        // An empty one never glows, however hot it is.
        assert_eq!(layers(&session, empty).len(), 1);
        for (degrees, color, tag) in [
            (20, Vec3::ONE, 0x0f),
            (800, Glow::new(800.).color().unwrap(), 0xff),
            (1200, Glow::new(1200.).color().unwrap(), 0xff),
        ] {
            let drop = session.hot_drop("base:crucible", 100, degrees);
            // The metal changes neither the size nor the place.
            assert_eq!(session.drop_bounds(drop), bounds);
            let [pot, metal] = layers(&session, drop)[..] else {
                panic!("a crucible and its metal");
            };
            let light = |layer| session.0.world().get::<MeshTag>(layer);
            assert_eq!(light(pot), Some(&MeshTag::new(0x0f)));
            assert_eq!(light(metal), Some(&MeshTag::new(tag)), "{degrees}");
            let mesh = Terrain::unpack(session.layer_mesh(metal));
            let tint = PackedTint::from(color.to_array());
            assert_eq!(mesh.colors, [tint; 4], "{degrees}");
            let crucible = session.0.world().get::<DroppedItem>(drop);
            let item = crucible.unwrap().stack.item;
            let rim = session.mesh_point(item, Vec3::splat(6. / 16.)).y;
            let floor = session.mesh_point(item, Vec3::splat(1. / 16.)).y;
            for [_, y, _] in mesh.positions {
                assert!(floor < y && y < rim, "{floor} {y} {rim}");
            }
        }
    }

    /// An ingot glows in the dark and shows its own picture again when it has cooled down.
    #[test]
    fn hot_ingots_cool_down() {
        let mut session = Harness::bundled(None);
        for code in ["base:copper-ingot", "base:copper-billet"] {
            let drop = session.hot_drop(code, 0, 1000);
            let mut show = |degrees| {
                let hot = Some(session.hot(degrees));
                let world = session.0.world_mut();
                world.get_mut::<DroppedItem>(drop).unwrap().stack.hot = hot;
                session.0.update();
                let world = session.0.world();
                let [layer] = world.get::<Children>(drop).unwrap()[..] else {
                    panic!("one layer");
                };
                let tag = world.get::<MeshTag>(layer).cloned().unwrap();
                let mesh = Terrain::unpack(session.layer_mesh(layer));
                (tag, mesh.colors[0], session.drop_bounds(drop))
            };
            let (tag, color, bounds) = show(1000);
            let glow = Glow::new(1000.).color().unwrap();
            assert_eq!(tag, MeshTag::new(0xff));
            assert_eq!(color, PackedTint::from(glow.to_array()));
            let cold = (MeshTag::new(0x0f), PackedTint::WHITE, bounds);
            assert_eq!(show(20), cold, "{code}");
            // Warm metal does not glow yet.
            assert_eq!(show(300), cold, "{code}");
        }
    }

    /// Dyed clothes on the ground and in the hand have their color, in the same shape as all
    /// others, which keep their own.
    #[test]
    fn dyes_color_what_lies_around() {
        let mut session = Harness::bundled(None);
        session.equip("base:gambeson");
        session.0.insert_resource(Harness::skin()).update();
        let (drop, [layer]) = session.spawn_drop("base:gambeson");
        let plain = Terrain::unpack(session.layer_mesh(layer));
        assert!(plain.colors.iter().all(|it| *it == PackedTint::WHITE));
        for tint in [Some(Dye::Red), Some(Dye::Sky), None] {
            let world = session.0.world_mut();
            world.get_mut::<DroppedItem>(drop).unwrap().stack.tint = tint;
            let mut player = session.player();
            player.inventory.hotbar[0].as_mut().unwrap().tint = tint;
            session.0.update();
            session.0.update();
            let world = session.0.world_mut();
            let mut shown = world.query::<&ItemMesh>();
            let looks: Vec<_> = shown.iter(world).collect();
            assert!(looks.len() > 1);
            assert!(looks.iter().all(|it| it.look.tint == tint), "{tint:?}");
            let expected = tint.map_or(PackedTint::WHITE, |dye| {
                let [red, green, blue] = dye.rgb();
                let color = Color::srgb_u8(red, green, blue).to_linear();
                color.to_vec3().to_array().into()
            });
            let layers: Vec<_> = looks
                .iter()
                .flat_map(|it| it.layers.into_iter().flatten())
                .collect();
            for layer in layers {
                let mesh = Terrain::unpack(session.layer_mesh(layer));
                assert!(mesh.colors.iter().all(|it| *it == expected));
                assert_eq!(mesh.uvs, plain.uvs);
            }
        }
    }

    /// The hand shows the metal as well, before the eye and on the body.
    #[test]
    fn hands_show_hot_metal() {
        let mut session = Harness::bundled(None);
        session.equip("base:crucible");
        session.0.insert_resource(Harness::skin()).update();
        let looks = |session: &mut Harness| {
            [Perspective::First, Perspective::Back].map(|view| {
                session.0.insert_resource(view).update();
                session.0.update();
                let first = view == Perspective::First;
                let world = session.0.world_mut();
                let mut shown = world.query::<&ItemMesh>();
                let mut shown = shown.iter(world).filter(|it| {
                    it.hand.is_some_and(|hand| hand.first_person == first)
                });
                shown.next().unwrap().look.stage
            })
        };
        assert_eq!(looks(&mut session), [Stage::Rest; 2]);
        let hot = session.hot(1200);
        let world = session.0.world_mut();
        let content = &world.resource::<ClientContent>().0;
        let metal = content.items.id("base:copper-ingot").unwrap();
        let bag = &mut world.resource_mut::<ClientInventory>().inventory;
        let crucible = bag.hotbar[0].as_mut().unwrap();
        crucible.load = Some(Load::Melt(Melt { metal, units: 100 }.into()));
        crucible.hot = Some(hot);
        let world = session.0.world();
        let metals = &world.resource::<ClientContent>().0.metals;
        let kind = metals.all().iter().position(|it| it.ingot == metal);
        let copper = ItemLook::melted(kind.unwrap(), 4);
        assert_eq!(looks(&mut session), [copper; 2]);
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
            let stage = match stage {
                0 => Stage::Rest,
                _ => Stage::Drawn(stage),
            };
            assert_eq!(look, (item, stage).into(), "{models} {power}");
        }
        assert_eq!(ItemLook::from(item).stage, Stage::Rest);
    }
}
