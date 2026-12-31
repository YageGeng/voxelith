//! The geometry of an item and its size in a hand, on the ground and at rest.
use bevy::{mesh::MeshTag, prelude::*};
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockShape, DisplayScale, Dye, Gear, ItemDef, ItemGrip, RenderLayer,
    ShapeBox,
};
use voxelith_light::PackedLight;
use voxelith_mesh::{ChunkMeshData, ChunkMeshes, PackedTint};
use voxelith_protocol::ItemPosition;

use super::{Glow, ItemLayers};
use crate::{avatar::Side, render::Terrain};

/// How a hand holds an item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Grip {
    Palm,
    Handle,
    /// By the middle of the limbs, across the thigh.
    Bow,
    /// The same bow upright in an outstretched arm, with the string towards the body.
    Drawn,
    /// By the thick end of something long that points ahead.
    Rod,
    /// By the bar on its back.
    Shield,
    /// Level between both hands, by the rim.
    Pan,
}

/// The geometry of an item with everything that places it in a hand or in the world.
#[derive(TypedBuilder)]
pub(super) struct ItemShape {
    pub(super) model: ChunkMeshes,
    pub(super) frame: Frame,
    pub(super) grip: Grip,
    /// The point that the hand holds, in the units of the uploaded mesh.
    pub(super) anchor: Vec3,
    /// Where a cord leaves the item, in the same units: the middle of the string of a bow,
    /// and the highest point of everything else, such as a rod or a coil of rope.
    pub(super) cord: Vec3,
    /// The factors that give the uploaded mesh its size in blocks.
    pub(super) size: Vec3,
    /// Corrects the size for each place.
    pub(super) scale: DisplayScale,
    /// The cutout layer holds nothing but glowing metal, which needs no other light.
    #[builder(default)]
    pub(super) glows: bool,
}

/// Where a model lies in its cell.
///
/// The uploaded mesh stands on the origin, and its longest edge measures one, unless the
/// model is tiny.
#[derive(Clone, Copy)]
pub(super) struct Frame {
    /// The middle of the bottom, in blocks above the corner of the cell.
    pub(super) base: Vec3,
    /// All edges, in blocks.
    pub(super) edges: Vec3,
    /// The length that measures one in the uploaded mesh, in blocks.
    pub(super) unit: f32,
}

impl Frame {
    /// Packed positions reach 8 units from the origin of a mesh.
    const RANGE: f32 = 7.5;

    /// Measure what shows of a model.
    ///
    /// The faces of its thickened `pictures` still have transparent margins, but the rim
    /// follows the opaque texels. Both corners across the rim share a texel.
    pub(super) fn new(model: &ChunkMeshes, pictures: bool) -> Self {
        let points = || {
            RenderLayer::ALL.into_iter().flat_map(move |layer| {
                let data = &model[layer];
                let faces = data.positions.as_chunks::<4>().0.iter();
                let uvs = data.uvs.as_chunks::<4>().0;
                let whole = !pictures || layer != RenderLayer::Cutout;
                faces
                    .zip(uvs)
                    .filter(move |(_, [a, .., d])| {
                        whole || Vec2::from(*a) == Vec2::from(*d)
                    })
                    .flat_map(|(corners, _)| corners.map(Vec3::from))
            })
        };
        // Whatever shows nothing counts as a whole block.
        let low = points().reduce(Vec3::min).unwrap_or(Vec3::ZERO);
        let high = points().reduce(Vec3::max).unwrap_or(Vec3::ONE);
        let edges = high - low;
        let mut frame = Self {
            base: ((low + high) * 0.5).with_y(low.y),
            edges,
            unit: edges.max_element(),
        };
        // A picture with a few visible pixels has a wide transparent margin.
        frame.fit(model);
        frame
    }

    /// Lengthen the unit until a model lies within the range of packed positions.
    pub(super) fn fit(&mut self, model: &ChunkMeshes) {
        for layer in RenderLayer::ALL {
            for &corner in &model[layer].positions {
                let way = (Vec3::from(corner) - self.base).abs();
                self.unit = self.unit.max(way.max_element() / Self::RANGE);
            }
        }
    }

    /// Move a point of the cell into the units of the uploaded mesh.
    pub(super) fn apply(self, point: Vec3) -> Vec3 {
        (point - self.base) / self.unit
    }
}

impl ItemShape {
    // How far the floor of the pickup box lies below its middle, in render precision.
    pub(super) const FLOOR: f32 = ItemPosition::HALF as f32;

    /// Settle the size of an item and the point of its model that the hand holds.
    pub(super) fn new(
        def: &ItemDef,
        model: ChunkMeshes,
        shape: Option<&BlockShape>,
        frame: Frame,
    ) -> Self {
        let grip = match (def.gear(), def.grip) {
            (Some(Gear::Bow { .. }), _) => Grip::Bow,
            (Some(Gear::Rod(_)), _) => Grip::Rod,
            (Some(Gear::Shield(_)), _) => Grip::Shield,
            (_, ItemGrip::Palm) => Grip::Palm,
            (_, ItemGrip::Handle) => Grip::Handle,
        };
        let anchor = match grip {
            // Scaling a palm item must leave its bottom in contact with the hand.
            Grip::Palm | Grip::Pan => frame.base,
            Grip::Handle | Grip::Rod => Self::shaft(shape, 3, |part| {
                // Prefer the longest vertical piece at the grip.
                part.max[1] - part.min[1]
            }),
            // The limbs lie in front of the string.
            Grip::Bow | Grip::Drawn => Self::shaft(shape, 8, |part| {
                ShapeBox::FULL.max[2] - part.min[2]
            }),
            Grip::Shield => frame.base.with_y(0.5),
        };
        let cord = Self::end(
            &model,
            if grip == Grip::Bow { Vec3::Z } else { Vec3::Y },
        );
        Self::builder()
            .model(model)
            .frame(frame)
            .grip(grip)
            .anchor(frame.apply(anchor))
            .cord(frame.apply(cord))
            .size(def.display_factors(frame.edges) * frame.unit)
            .scale(def.display.scale)
            .build()
    }

    /// Tag one layer with the light on it. Only glowing metal brings its own.
    pub(super) fn light(
        &self,
        layer: RenderLayer,
        level: PackedLight,
    ) -> MeshTag {
        let glows = self.glows && layer == RenderLayer::Cutout;
        let level = if glows { Glow::lit(level) } else { level };
        MeshTag::new(level.into())
    }

    /// Measure the model under the factors of a transform, in blocks.
    pub(super) fn edges(&self, size: Vec3) -> Vec3 {
        size * self.frame.edges / self.frame.unit
    }

    /// Lay the model down on a floor, not wider than this many blocks.
    pub(super) fn resting(&self, floor: Vec3, width: f32) -> Transform {
        let size = self.size * self.scale.resting;
        let fit = (width / self.edges(size).x).min(1.);
        Transform::from_translation(floor).with_scale(size * fit)
    }

    /// Show the model in the size of its block, in a cell with this middle and turn.
    pub(super) fn whole(&self, center: Vec3, turn: Quat) -> Transform {
        Transform::from_translation(center + turn * (self.frame.base - 0.5))
            .with_rotation(turn)
            .with_scale(Vec3::splat(self.frame.unit))
    }

    /// Find the middle of what reaches farthest this way.
    fn end(model: &ChunkMeshes, way: Vec3) -> Vec3 {
        let points = || {
            let layers = RenderLayer::ALL.into_iter();
            let points = layers.flat_map(|layer| &model[layer].positions);
            points.copied().map(Vec3::from)
        };
        let farthest = points()
            .map(|point| point.dot(way))
            .fold(f32::MIN, f32::max);
        let (sum, count) = points()
            .filter(|point| farthest - point.dot(way) < 1e-4)
            .fold((Vec3::ZERO, 0.), |(sum, count), point| {
                (sum + point, count + 1.)
            });
        sum / f32::max(count, 1.)
    }

    /// Find the best piece at a height in sixteenths without letting the head pull an
    /// asymmetric tool off centre.
    fn shaft(
        shape: Option<&BlockShape>,
        height: u8,
        rank: impl Fn(&ShapeBox) -> u8,
    ) -> Vec3 {
        // A bare picture uses its centre line.
        let shaft = shape
            .into_iter()
            .flat_map(BlockShape::boxes)
            .filter(|part| part.min[1] <= height && height < part.max[1])
            .max_by_key(|part| rank(part));
        let (x, z) = shaft.map_or((8., 8.), |part| {
            let [x, _, z] = part.min;
            let [u, _, v] = part.max;
            (f32::from(x + u) * 0.5, f32::from(z + v) * 0.5)
        });
        Vec3::new(x, f32::from(height), z) / 16.
    }

    /// Upload one mesh per occupied layer of this shared item, which a tag lights later. A dye
    /// covers the whole item.
    pub(super) fn meshes(
        &self,
        side: Side,
        dye: Option<Dye>,
        meshes: &mut Assets<Mesh>,
    ) -> ItemLayers<Handle<Mesh>> {
        let dye = dye.map(|dye| {
            let [red, green, blue] = dye.rgb();
            Color::srgb_u8(red, green, blue).to_linear().to_vec3()
        });
        RenderLayer::ALL.map(|layer| {
            let source = &self.model[layer];
            if source.indices.is_empty() {
                return None;
            }
            let positions = source
                .positions
                .iter()
                .map(|&p| self.frame.apply(p.into()).into())
                .collect();
            // Preserve the mesher's directional shade and animation strip.
            let light = source
                .light
                .iter()
                .map(|&[_, _, shade, motion]| [0, 0, shade, motion])
                .collect();
            let mut colors = source.colors.clone();
            if let Some(dye) = dye {
                for color in &mut colors {
                    let own = Vec3::from(<[f32; 3]>::from(*color));
                    *color = PackedTint::from((own * dye).to_array());
                }
            }
            let mut data = ChunkMeshData::builder()
                .positions(positions)
                .uvs(source.uvs.clone())
                .colors(colors)
                .light(light)
                .indices(source.indices.clone())
                .build();
            if side == Side::Left {
                // A reflection reverses every triangle. Restore front faces before uploading
                // so ordinary back-face culling also works for asymmetric left-hand tools.
                for [x, _, _] in &mut data.positions {
                    *x = -*x;
                }
                for triangle in data.indices.as_chunks_mut::<3>().0 {
                    triangle.swap(1, 2);
                }
            }
            Some(meshes.add(Terrain::mesh(data)))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        ClientContent,
        items::{ItemVisuals, Stage},
        tests::Harness,
    };
    use voxelith_mesh::ColumnTints;

    /// Every model keeps its proportions. The longest edge of most things has the same
    /// length, while a tool is almost as large as its model.
    #[test]
    fn drops_match_their_shape() {
        let mut session = Harness::bundled(None);
        // The edges of the models in sixteenths of a block.
        for (code, edges, longest) in [
            ("base:raw-fish", [3., 6., 11.], 0.45),
            ("base:planks", [16., 16., 16.], 0.3),
            ("base:slab-planks", [16., 8., 16.], 0.3),
            ("base:chest", [14., 14., 14.], 0.3),
            ("base:loose-sticks", [15., 4., 15.], 0.3),
            ("base:loose-stones", [14., 4., 14.], 0.3),
            ("base:mushroom-bolete", [10., 9., 10.], 0.3),
            // The knife stays shorter than the torch and the spear.
            ("base:stone-knife", [1., 14., 3.], 0.9 * 14. / 16.),
            ("base:stone-spear", [1., 16., 3.], 0.9),
            ("base:torch", [2., 10., 2.], 0.9 * 10. / 16.),
        ] {
            let (drop, _) = session.spawn_drop::<1>(code);
            let [low, high] = session.drop_bounds(drop);
            let edges = Vec3::from(edges);
            let expected = edges / edges.max_element() * longest;
            // One step of the packed positions is far smaller.
            let size = high - low;
            assert!(size.abs_diff_eq(expected, 1e-3), "{code}: {size}");
            // It turns about its own middle.
            let middle = (low + high) / 2.;
            assert!((middle - Vec3::new(3.5, middle.y, 5.5)).length() < 1e-3);
        }
    }

    /// Three equal edges make a thick block of a flat picture, but it bobs no higher than
    /// any other item of its size.
    #[test]
    fn thick_pictures_bob_like_others() {
        let session = Harness::bundled(None);
        let world = session.0.world();
        let id = world.resource::<ClientContent>().0.items.id("base:flour");
        let shape =
            &world.resource::<ItemVisuals>().shapes[&id.unwrap().into()];
        let size = Vec3::splat(0.45) / shape.frame.edges * shape.frame.unit;
        assert!(size.max_element() > 1., "{size}");
        assert_eq!(shape.edges(size), Vec3::splat(0.45));
    }

    /// Whatever bakes fits between the walls of the oven, and nothing grows for it.
    #[test]
    fn baking_food_fits_the_oven() {
        let session = Harness::bundled(None);
        let world = session.0.world();
        let items = &world.resource::<ClientContent>().0.items;
        let shapes = &world.resource::<ItemVisuals>().shapes;
        for (code, open) in [("bread", 0.45), ("stone", 0.3)] {
            let id = items.id(&format!("base:{code}")).unwrap();
            let shape = &shapes[&id.into()];
            let width =
                |room| shape.edges(shape.resting(Vec3::ZERO, room).scale).x;
            assert!((width(f32::INFINITY) - open).abs() < 1e-5, "{code}");
            let expected = open.min(0.375);
            assert!((width(0.375) - expected).abs() < 1e-5, "{code}");
        }
    }

    /// A tall picture with a single visible pixel keeps its margin within the packed range,
    /// and so does a much larger model that shares its frame.
    #[test]
    fn tiny_pictures_stay_within_range() {
        let mut model = ChunkMeshes::default();
        let pixel = 1. / 32.;
        let quad = |x: f32, y: f32| {
            [[x, y, 0.5], [1., y, 0.5], [1., 2.5, 0.5], [x, 2.5, 0.5]]
        };
        // The face covers the picture, and the rim only the last pixel at its top.
        let rim = quad(1. - pixel, 2.5 - pixel);
        let face = [[0., 0.], [1., 0.], [1., 1.], [0., 1.]];
        model[RenderLayer::Cutout] = ChunkMeshData::builder()
            .positions([quad(0., 0.), rim].concat())
            .uvs([face, [[0.; 2]; 4]].concat())
            .build();
        let mut frame = Frame::new(&model, true);
        assert!((frame.edges.max_element() - pixel).abs() < 1e-6);
        let fits = |frame: Frame, corners: [[f32; 3]; 4]| {
            let corners = corners.map(|corner| frame.apply(corner.into()));
            corners.iter().all(|at| at.abs().max_element() < 8.)
        };
        assert!(fits(frame, quad(0., 0.)));
        // The bent limbs of a bow can reach far beyond the bow at rest.
        let bent = quad(-4., -4.);
        assert!(!fits(frame, bent));
        model[RenderLayer::Cutout].positions = bent.to_vec();
        frame.fit(&model);
        assert!(fits(frame, bent));
    }

    /// All uploaded meshes stand on the origin and fill one unit, but a bow bends without
    /// changing its size.
    #[test]
    fn meshes_share_one_unit() {
        let session = Harness::bundled(None);
        let world = session.0.world();
        let items = &world.resource::<ClientContent>().0.items;
        let shapes = &world.resource::<ItemVisuals>().shapes;
        for (look, shape) in shapes {
            let def = items.def(look.item).unwrap();
            if look.stage == Stage::Float {
                // It has a size of its own, but stands on the origin like all others.
                let base = shape.frame.apply(shape.frame.base);
                assert_eq!(base, Vec3::ZERO, "{}", def.code);
                continue;
            }
            let rest = &shapes[&look.item.into()];
            assert_eq!(shape.size, rest.size, "{}", def.code);
            assert_eq!(shape.frame.base, rest.frame.base, "{}", def.code);
            if look.stage != Stage::Rest {
                continue;
            }
            let Frame { base, edges, .. } = shape.frame;
            assert!(shape.frame.apply(base).abs().max_element() == 0.);
            let top = shape.frame.apply(base + edges).y;
            assert!(top > 0. && top <= 1., "{}: {top}", def.code);
            let longest =
                (shape.size * edges / edges.max_element()).max_element();
            let expected = match def.grip {
                ItemGrip::Palm => match def.code.trim_start_matches("base:") {
                    "acerola" | "blueberry" | "lingonberry" | "strawberry"
                    | "egg" | "roasted-egg" => 0.26,
                    "bolete" | "roasted-bolete" | "stone" => 0.3,
                    "soybean" | "minnow" | "copper-bell"
                    | "copper-horseshoe" => 0.28,
                    "big-fish" => 0.8,
                    seeds if seeds.ends_with("-seeds") => 0.28,
                    "wooden-shield" => 0.85,
                    pan if pan.starts_with("wooden-pan") => 0.5,
                    nugget if nugget.ends_with("-nugget") => 0.24,
                    chunk if chunk.starts_with("chunk-") => 0.32,
                    "coal" | "coke" | "lignite" | "anthracite" | "charcoal"
                    | "borax" | "copper-coin" => 0.24,
                    "iron-bloom" | "blister-steel" => 0.42,
                    caps if caps.ends_with("-crusher-caps") => 0.38,
                    "leather-belt" | "worn-leather-belt" => 0.34,
                    "iron-chain" | "steel-chain" => 0.4,
                    pail if pail.starts_with("bucket") => 0.42,
                    "iron-anvil-base" | "iron-anvil-top"
                    | "steel-anvil-base" | "steel-anvil-top" => 0.5,
                    metal
                        if def.block.is_none()
                            && (metal.ends_with("-ingot")
                                || metal.ends_with("-billet")) =>
                    {
                        0.4
                    },
                    "iron-plate" | "steel-plate" => 0.4,
                    bits if bits.ends_with("-bits") => 0.24,
                    "quartz-shard" | "flint" | "saltpeter" => 0.28,
                    _ if def.block.is_some() => 0.3,
                    _ => 0.45,
                },
                // They would cover half of the view in the off-hand.
                _ if def.code == "base:wooden-tongs" => 0.55,
                ItemGrip::Handle => 0.9 * edges.max_element(),
            };
            let error = (longest - expected).abs();
            assert!(error < 1e-5, "{}: {longest}", def.code);
        }
    }

    /// A mirrored cactus keeps the front of its faces and the place of its spines.
    #[test]
    fn left_hand_mirrors_cards_and_faces() {
        let Harness(app, _peer) = Harness::bundled(None);
        let world = app.world();
        let blocks = &world.resource::<ClientContent>().0.blocks;
        let tables =
            world.resource::<crate::ClientAssets>().atlas.tables(blocks);
        let model = ChunkMeshes::of_block(
            blocks.id("base:cactus").unwrap(),
            &tables.blocks,
            &ColumnTints::default(),
        );
        let content = &world.resource::<ClientContent>().0;
        let def = content.items.id("base:planks").unwrap();
        let def = content.items.def(def).unwrap();
        let frame = Frame::new(&model, false);
        let shape = ItemShape::new(def, model, None, frame);
        let mut meshes = Assets::default();
        for layer in [RenderLayer::Opaque, RenderLayer::Foliage] {
            // Collect the triangles of both hands with their facing directions.
            let [right, left] = [Side::Right, Side::Left].map(|side| {
                let layers = shape.meshes(side, None, &mut meshes);
                let handle = layers[layer as usize].as_ref().unwrap();
                let mesh = Terrain::unpack(meshes.get(handle).unwrap());
                let triangles = mesh.indices.as_chunks::<3>().0.iter();
                let faces = triangles.map(|corners| {
                    let [a, b, c] =
                        corners.map(|i| Vec3::from(mesh.positions[i as usize]));
                    ((a + b + c) / 3., (b - a).cross(c - a))
                });
                faces.collect::<Vec<_>>()
            });
            assert_eq!(right.len(), left.len());
            let mirror = Vec3::new(-1., 1., 1.);
            for ((at, normal), (other, turned)) in right.iter().zip(&left) {
                assert!((at * mirror).abs_diff_eq(*other, 1e-3));
                assert!((normal * mirror).abs_diff_eq(*turned, 1e-4));
            }
        }
    }
}
