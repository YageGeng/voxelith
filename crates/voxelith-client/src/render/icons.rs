//! Draw isolated terrain models once and reuse their image crops across sessions.
use std::{collections::HashMap, f32::consts::FRAC_1_SQRT_2};

use bevy::{
    asset::RenderAssetUsages,
    color::{ColorToComponents, ColorToPacked},
    image::ImageSampler,
    prelude::*,
};
use image::{GenericImageView, Rgba, RgbaImage, imageops};
use voxelith_core::{Content, RenderLayer};
use voxelith_mesh::{ChunkMeshes, ColumnTints};

use crate::{
    atlas::{PackedAtlas, TileFilter},
    shafts::Shafts,
};

/// Keep the same code-keyed layout when CPU pixels become a GPU image handle.
pub(crate) struct IconAtlas<I = Image> {
    image: I,
    rects: HashMap<String, Rect>,
}

impl IconAtlas {
    const SIZE: u32 = 128;

    /// Rasterize models while terrain mip zero is still available on the CPU.
    pub(crate) fn bake(
        content: &Content,
        atlas: &PackedAtlas,
    ) -> Result<Self, String> {
        let models: Vec<_> = content
            .items
            .iter()
            .filter_map(|(_, item)| {
                Some((&item.code, item.icon_block(&content.blocks)?))
            })
            .collect();
        // Even an all-sprite pack needs a valid texture size for upload.
        let count = (models.len() as u32).max(1);
        let columns = (count - 1).isqrt() + 1;
        let rows = count.div_ceil(columns);
        let mut levels = [128, 64, 32, 16]
            .map(|side| RgbaImage::new(columns * side, rows * side));
        let mut rects = HashMap::with_capacity(models.len());
        let tables = atlas.layout.tables(&content.blocks);
        let tints = ColumnTints::neutral(content.blocks.colormaps());
        let mut cell = IconCell {
            atlas,
            pixels: RgbaImage::new(Self::SIZE, Self::SIZE),
            depth: vec![f32::NEG_INFINITY; Self::SIZE.pow(2) as usize],
        };
        for (index, (code, id)) in (0..).zip(models) {
            let mut model = ChunkMeshes::of_block(id, &tables.blocks, &tints);
            let turns = &mut model[RenderLayer::Foliage];
            Shafts::rest(turns, id, content, &atlas.layout);
            let def = content.blocks.def(id).expect("registered icon block");
            cell.draw(&model, Frame::new(&model, def.shape.is_plant()));

            let grid = UVec2::new(index % columns, index / columns);
            let min = (grid * Self::SIZE).as_vec2();
            rects.insert(
                code.clone(),
                Rect {
                    min,
                    max: min + Self::SIZE as f32,
                },
            );

            // Downsample each cell in isolation. The projected tips approach the
            // top and bottom, so leave the outer texel clear even on small mips.
            let mut tile = &cell.pixels;
            let mut reduced;
            for (mip, level) in levels.iter_mut().enumerate() {
                let size = Self::SIZE >> mip;
                if mip > 0 {
                    reduced = tile.downsample();
                    tile = &reduced;
                }
                let origin = grid * size + UVec2::ONE;
                let inner = imageops::crop_imm(tile, 1, 1, size - 2, size - 2);
                // Check the 32 px slot after excluding its clear border. A faint
                // trace below 16/255 alpha cannot identify an item in the UI.
                if size == 32 && !inner.pixels().any(|(_, _, p)| p[3] >= 16) {
                    return Err(format!(
                        "{code}: block model produced an empty 32 px icon"
                    ));
                }
                imageops::replace(
                    level,
                    &*inner,
                    origin.x.into(),
                    origin.y.into(),
                );
            }
        }
        let [base, smaller @ ..] = levels;
        let mut image = Image::from_dynamic(
            base.into(),
            true,
            RenderAssetUsages::RENDER_WORLD,
        );
        image.texture_descriptor.mip_level_count = 1 + smaller.len() as u32;
        image.sampler = ImageSampler::linear();
        let data = image.data.as_mut().expect("decoded icon sheet");
        // Appending the first mip would otherwise double the full-size buffer.
        let extra = smaller.iter().map(|level| level.as_raw().len()).sum();
        data.reserve_exact(extra);
        for level in smaller {
            data.extend_from_slice(level.as_raw());
        }
        Ok(Self { image, rects })
    }

    /// Retain the layout and a strong handle across world changes.
    pub(crate) fn upload(self, app: &mut App) -> IconAtlas<Handle<Image>> {
        let image = app
            .world_mut()
            .resource_mut::<Assets<Image>>()
            .add(self.image);
        IconAtlas {
            image,
            rects: self.rects,
        }
    }
}

impl IconAtlas<Handle<Image>> {
    /// Pair a model crop with its uploaded sheet while keeping the layout private.
    pub(crate) fn tile(&self, code: &str) -> Option<(Handle<Image>, Rect)> {
        let &rect = self.rects.get(code)?;
        Some((self.image.clone(), rect))
    }
}

/// The part of the fixed inventory view that one icon shows.
struct Frame {
    middle: Vec2,
    /// Pixels per block.
    scale: f32,
}

impl Frame {
    /// Ordinary blocks share this scale, so that their sizes can be compared.
    const BLOCK: f32 = 0.625;
    /// A lone shell needs more than twice as much, but no icon shows single pixels.
    const PLANT: f32 = 1.6;
    /// The share of a slot that a plant fills, which leaves a margin on all sides.
    const FILL: f32 = 0.88;

    /// Blocks keep their place in the cell and shrink only when they reach out of it.
    /// Plants stand anywhere in theirs, so each is drawn around its own middle.
    fn new(model: &ChunkMeshes, plant: bool) -> Self {
        let corners = model.0.iter().flat_map(|layer| &layer.positions);
        let seen = corners.fold(Rect::EMPTY, |seen, &corner| {
            seen.union_point(IconCell::view(corner).xy())
        });
        let (middle, share, most) = if plant {
            (seen.center(), Self::FILL, Self::PLANT)
        } else {
            (Vec2::ZERO, 1., Self::BLOCK)
        };
        let reach = (seen.max - middle).max(middle - seen.min).max_element();
        Self {
            middle,
            scale: IconAtlas::SIZE as f32 * (share * 0.5 / reach).min(most),
        }
    }
}

/// One reusable color and depth buffer for the fixed inventory view.
struct IconCell<'a> {
    atlas: &'a PackedAtlas,
    pixels: RgbaImage,
    depth: Vec<f32>,
}

impl IconCell<'_> {
    /// Turn the centered model to the southeast and look down 30 degrees.
    ///
    /// X points right, Y down and Z towards the viewer, all in blocks.
    fn view([x, y, z]: [f32; 3]) -> Vec3 {
        let right = (x - z) * FRAC_1_SQRT_2;
        let near = (x + z - 1.) * FRAC_1_SQRT_2;
        let up = y - 0.5;
        let cos = 3_f32.sqrt() * 0.5;
        Vec3::new(right, near * 0.5 - up * cos, near * cos + up * 0.5)
    }

    /// Mesh quads are parallelograms with constant tint in open air.
    #[expect(
        clippy::indexing_slicing,
        reason = "the mesher emits four attributes together per face"
    )]
    fn draw(&mut self, model: &ChunkMeshes, frame: Frame) {
        self.pixels.fill(0);
        self.depth.fill(f32::NEG_INFINITY);
        let project = |corner| {
            let view = Self::view(corner);
            let place = (view.xy() - frame.middle) * frame.scale;
            (place + IconAtlas::SIZE as f32 * 0.5).extend(view.z)
        };
        // RenderLayer order puts depth-writing solids and frames before blends.
        for layer in RenderLayer::ALL {
            let mesh = &model[layer];
            for (i, corners) in
                mesh.positions.as_chunks::<4>().0.iter().enumerate()
            {
                let [a, b, c, d] = corners.map(project);
                let basis = Mat2::from_cols((b - a).xy(), (d - a).xy());
                // Projection flips screen Y. Only cards show their back, and
                // nothing shows edge-on.
                let area = basis.determinant();
                if area == 0. || (area > 0. && layer != RenderLayer::Foliage) {
                    continue;
                }
                let uvs = mesh.uvs.as_chunks::<4>().0[i];
                let tint: [f32; 3] = mesh.colors[4 * i].into();
                // Cards darken towards one edge. Their middle stands for both.
                let [foot, _, tip, _] =
                    [0, 1, 2, 3].map(|k| f32::from(mesh.light[4 * i + k][2]));
                let shade = (foot + tip) / 200.;
                let light = Vec3::from(tint) * Srgba::gamma_function(shade);
                self.quad(layer, [a, b, c, d], basis.inverse(), uvs, light);
            }
        }
    }

    /// Map pixel centers back to face coordinates for depth and nearest mip-zero UVs.
    #[expect(
        clippy::indexing_slicing,
        reason = "clipped cell bounds and UVs inside padded tiles"
    )]
    fn quad(
        &mut self,
        layer: RenderLayer,
        [a, b, c, d]: [Vec3; 4],
        inverse: Mat2,
        uvs: [[f32; 2]; 4],
        light: Vec3,
    ) {
        let source = if layer.uses_translucent_atlas() {
            &self.atlas.translucent
        } else {
            &self.atlas.terrain
        };
        let texels = source
            .data
            .as_deref()
            .expect("packed terrain")
            .as_chunks::<4>()
            .0;
        let [uv, right, _, up] =
            uvs.map(|p| Vec2::from(p) * source.size().as_vec2());
        let texture = Mat2::from_cols(right - uv, up - uv);
        let slope = Vec2::new(b.z - a.z, d.z - a.z);
        // Shade is constant across an isolated face. Map each byte once instead
        // of evaluating two sRGB transfer functions for every covered pixel.
        let shades = RgbaImage::linear_channels().map(|value| {
            Srgba::from(LinearRgba::from_vec3(light * value))
                .to_u8_array_no_alpha()
        });
        let min = a.min(b).min(c).min(d).xy().as_uvec2();
        let max = a
            .max(b)
            .max(c)
            .max(d)
            .xy()
            .ceil()
            .as_uvec2()
            .min(UVec2::splat(IconAtlas::SIZE));
        for y in min.y..max.y {
            for x in min.x..max.x {
                let p = Vec2::new(x as f32, y as f32) + 0.5;
                let st = inverse * (p - a.xy());
                if st.min_element() < 0. || st.max_element() >= 1. {
                    continue;
                }
                let z = a.z + slope.dot(st);
                let depth = &mut self.depth[(y * IconAtlas::SIZE + x) as usize];
                if z <= *depth {
                    continue;
                }
                let t = (uv + texture * st).as_uvec2();
                let rgba = texels[(t.y * source.width() + t.x) as usize];
                let [r, g, b, alpha] = rgba;
                let dest = self.pixels.get_pixel_mut(x, y);
                let mut opacity = match layer {
                    RenderLayer::Cutout | RenderLayer::Foliage
                        if alpha < 128 =>
                    {
                        continue;
                    },
                    RenderLayer::Opaque
                    | RenderLayer::Cutout
                    | RenderLayer::Foliage => {
                        *depth = z;
                        *dest = Rgba([
                            shades[usize::from(r)][0],
                            shades[usize::from(g)][1],
                            shades[usize::from(b)][2],
                            255,
                        ]);
                        continue;
                    },
                    // Use the original filter color, independent of face shade.
                    RenderLayer::Translucent => {
                        0.15 + 0.8 * (1. - f32::from(r.min(g).min(b)) / 255.)
                    },
                    RenderLayer::Fluid => f32::from(alpha) / 255.,
                };
                // Translucent boxes blend in declaration order. Sort by depth
                // when a model has overlapping translucent boxes.
                let mut rgb = LinearRgba::from(Srgba::from_u8_array(rgba))
                    .to_vec3()
                    * light;
                if opacity < 1. && dest[3] != 0 {
                    // Source over in linear light, retaining straight alpha for UI sampling.
                    let back = LinearRgba::from(Srgba::from_u8_array(dest.0));
                    let weight = back.alpha * (1. - opacity);
                    rgb = (rgb * opacity + back.to_vec3() * weight)
                        / (opacity + weight);
                    opacity += weight;
                }
                let color = LinearRgba::new(rgb.x, rgb.y, rgb.z, opacity);
                *dest = Rgba(Srgba::from(color).to_u8_array());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{atlas::Atlas, tests::Harness};
    use std::{
        fs,
        sync::{Arc, LazyLock},
    };
    use voxelith_core::Face;

    // Share the real bake so pixel assertions need no per-test pack reloads.
    static BUNDLED: LazyLock<(Arc<Content>, IconAtlas)> = LazyLock::new(|| {
        let content = crate::tests::Harness::pack();
        let atlas = Atlas::from(&*content).pack().unwrap();
        let icons = IconAtlas::bake(&content, &atlas).unwrap();
        (content, icons)
    });

    impl IconAtlas {
        /// Extract the exact base-level crop used by the UI.
        fn cell(&self, code: &str) -> RgbaImage {
            let rect = self.rects[code];
            assert_eq!(rect.size(), Vec2::splat(128.));
            let origin = rect.min.as_uvec2();
            RgbaImage::from_fn(128, 128, |x, y| {
                let pos = (origin + UVec2::new(x, y)).extend(0);
                Rgba(self.image.pixel_bytes(pos).unwrap().try_into().unwrap())
            })
        }
    }

    /// Reject both invisible models and redundant new cells for existing sprites.
    #[test]
    fn every_block_item_has_visible_icon() {
        let (content, icons) = &*BUNDLED;
        let mut cells = std::collections::HashSet::new();
        for (_, item) in content.items.iter() {
            let code = item.code.as_str();
            let block = item.block.and_then(|id| content.blocks.def(id));
            if block.is_some_and(|def| def.art.item_texture.is_none()) {
                let visible =
                    icons.cell(code).pixels().filter(|p| p[3] != 0).count();
                assert!(visible >= 100, "{code}: {visible} pixels");
                assert!(
                    cells.insert(icons.rects[code].min.as_uvec2()),
                    "{code}"
                );
            } else {
                assert!(!icons.rects.contains_key(code), "{code}");
            }
        }
        assert_eq!(cells.len(), icons.rects.len());
    }

    /// Plants stand anywhere in their cell, but always in the middle of their slot, and
    /// even a small shell can be recognised.
    #[test]
    fn plant_icons_fill_their_slot() {
        let (content, icons) = &*BUNDLED;
        for (_, item) in content.items.iter() {
            let Some(id) = item.icon_block(&content.blocks) else {
                continue;
            };
            if !content.blocks.def(id).unwrap().shape.is_plant() {
                continue;
            }
            let cell = icons.cell(&item.code);
            let drawn = cell.enumerate_pixels().filter(|p| p.2[3] != 0);
            let seen = drawn.fold(Rect::EMPTY, |seen, (x, y, _)| {
                seen.union_point(UVec2::new(x, y).as_vec2())
            });
            let size = seen.size().max_element();
            assert!((64. ..=118.).contains(&size), "{}: {size}", item.code);
            let middle = seen.center() - 63.5;
            // The transparent borders of a card shift what is seen a little.
            assert!(
                middle.abs().max_element() < 12.,
                "{}: {middle}",
                item.code
            );
        }
    }

    /// A card shows its picture from the front and the mirrored picture from behind.
    #[test]
    fn two_sided_cards_show_in_icons() {
        let root = tempfile::tempdir().unwrap();
        let pack = root.path().join("test");
        for folder in ["blocks", "models", "textures"] {
            fs::create_dir_all(pack.join(folder)).unwrap();
        }
        fs::write(pack.join("pack.json"), r#"{"id":"test"}"#).unwrap();
        fs::write(
            pack.join("blocks/flower.json"),
            r#"{"code":"flower","solid":false,
                "shape":{"plant":[2,0,2,14,16,14]},"models":["flower"]}"#,
        )
        .unwrap();
        let left = Rgba([255, 0, 0, 255]);
        let right = Rgba([0, 0, 255, 255]);
        RgbaImage::from_fn(2, 2, |x, _| if x == 0 { left } else { right })
            .save(pack.join("textures/flower.png"))
            .unwrap();
        // The block at the origin turns by an angle of its own. Two opposite
        // yaws must show different sides whatever that angle is.
        let rows = [0, 180].map(|yaw| {
            let model = format!(
                r#"{{"textures":{{"petal":"flower"}},"cards":[{{
                    "texture":"petal","from":[0,0,8],"to":[16,16,8],
                    "uv":[0,0,2,2],"pivot":[8,0,8],"rotate":[0,{yaw},0],
                    "shade":[1,1]}}]}}"#
            );
            fs::write(pack.join("models/flower.json"), model).unwrap();
            let content = Content::load(root.path()).unwrap();
            let atlas = Atlas::from(&content).pack().unwrap();
            let icons = IconAtlas::bake(&content, &atlas).unwrap();
            let cell = icons.cell("test:flower");
            let mut row = cell.rows().nth(64).unwrap().filter(|p| p[3] != 0);
            [row.next().copied(), row.next_back().copied()]
        });
        let [front, back] =
            [[left, right], [right, left]].map(|sides| sides.map(Some));
        assert!(rows == [front, back] || rows == [back, front], "{rows:?}");
    }

    /// The white cube isolates view orientation, extent and sRGB face brightness.
    #[test]
    fn cube_icon_projects_three_shaded_faces() {
        let content = Harness::layer_content();
        let mut atlas = Atlas::from(&content).pack().unwrap();
        atlas.terrain.data.as_mut().unwrap().fill(255);
        let icons = IconAtlas::bake(&content, &atlas).unwrap();
        let cube = icons.cell("test:full");
        for (x, y, shade) in [(64, 29, 255), (35, 78, 204), (92, 78, 153)] {
            assert_eq!(cube[(x, y)].0, [shade, shade, shade, 255]);
        }
        for x in [0, 127] {
            for y in [0, 127] {
                assert_eq!(cube[(x, y)][3], 0);
            }
        }
        // A closed cube cannot have a missing pixel along a shared edge.
        for (y, row) in cube.rows().enumerate() {
            let alpha: Vec<_> = row.map(|p| p[3]).collect();
            if let Some(left) = alpha.iter().position(|&a| a != 0) {
                assert!((1..=126).contains(&y));
                assert!(
                    alpha[left..128 - left].iter().all(|&a| a == 255),
                    "row {y}"
                );
            }
        }
        for pos in [(7, 64), (120, 64), (64, 1), (64, 126)] {
            assert_eq!(cube[pos][3], 255, "{pos:?}");
        }
    }

    /// Check rings and bark against independently chosen texels on both faces.
    #[test]
    fn log_top_differs_from_side() {
        let (content, icons) = &*BUNDLED;
        let log = content
            .blocks
            .def(content.blocks.id("base:log-oak").unwrap())
            .unwrap();
        let tile = |face: Face| {
            image::open(&log.art.textures[face as usize])
                .unwrap()
                .into_rgba8()
        };
        let icon = icons.cell(&log.code);
        assert_eq!(icon[(53, 22)], tile(Face::Up)[(9, 15)]);
        let bark = tile(Face::South)[(15, 16)];
        let mut expected = LinearRgba::from(Srgba::from_u8_array(bark.0));
        expected *= Srgba::gamma_function(0.8);
        expected.alpha = 1.;
        assert_eq!(icon[(35, 78)].0, Srgba::from(expected).to_u8_array());
        assert_ne!(icon[(53, 22)], icon[(35, 78)]);
    }

    /// A slab shares the cube's bottom without being stretched or recentered.
    #[test]
    fn slab_icon_is_shorter_than_cube() {
        let bounds = |code| {
            let cell = BUNDLED.1.cell(code);
            let mut ys = cell
                .enumerate_pixels()
                .filter_map(|(_, y, p)| (p[3] != 0).then_some(y));
            (ys.next(), ys.last())
        };
        assert_eq!(bounds("base:planks"), (Some(1), Some(126)));
        assert_eq!(bounds("base:slab-planks"), (Some(36), Some(126)));
    }

    /// The neutral top and overlay must not recolor the exposed soil underneath.
    #[test]
    fn grass_tints_only_its_top() {
        let (content, icons) = &*BUNDLED;
        let block = content
            .blocks
            .def(content.blocks.id("base:soil-high-grass").unwrap())
            .unwrap();
        let icon = icons.cell(&block.code);
        let tints = ColumnTints::neutral(content.blocks.colormaps());
        let map = usize::from(block.art.tint.unwrap().colormap.0);
        let tint = tints.colors[map].1[0].into();
        let top = block.art.textures[Face::Up as usize].path();
        let side = block.art.textures[Face::South as usize].path();
        let grass = &block.art.overlay.as_ref().unwrap().texture;
        for (pos, path, texel, color, shade) in [
            ((64, 29), top, (16, 15), tint, 1.),
            ((35, 78), side, (15, 16), [1.; 3], 0.8),
            ((35, 54), grass.as_path(), (15, 5), tint, 0.8),
        ] {
            let tile = image::open(path).unwrap().into_rgba8();
            let rgb = LinearRgba::from(Srgba::from_u8_array(tile[texel].0));
            let [r, g, b] = color;
            let expected = LinearRgba::from_vec3(
                rgb.to_vec3()
                    * Vec3::new(r, g, b)
                    * Srgba::gamma_function(shade),
            );
            assert_eq!(
                icon[pos].0[..3],
                Srgba::from(expected).to_u8_array_no_alpha()
            );
        }
    }

    /// Leaves reach out of their block. The icon shrinks until every card fits.
    #[test]
    fn leaves_icon_shows_its_cards_inside_the_cell() {
        let leaves = BUNDLED.1.cell("base:leaves-oak");
        let filled = |x: std::ops::Range<u32>, y: std::ops::Range<u32>| {
            x.flat_map(|x| y.clone().map(move |y| (x, y)))
                .filter(|&at| leaves[at][3] != 0)
                .count()
        };
        // The twigs close the middle of the ball, while its silhouette is ragged.
        assert!(filled(44..84, 44..84) > 40 * 40 * 9 / 10);
        let cube = BUNDLED.1.cell("base:planks");
        let solid = |cell: &RgbaImage| {
            cell.pixels().filter(|p| p[3] != 0).count() as f32
        };
        assert!(solid(&leaves) < solid(&cube));
        // Nothing is cut off at the border of the cell.
        for edge in [
            filled(0..1, 0..128),
            filled(127..128, 0..128),
            filled(0..128, 0..1),
            filled(0..128, 127..128),
        ] {
            assert_eq!(edge, 0);
        }
    }

    /// Read the first frame at the lowered water surface and keep its texture alpha.
    #[test]
    fn water_icon_uses_first_frame() {
        let (content, icons) = &*BUNDLED;
        let block = content
            .blocks
            .def(content.blocks.id("base:water-fresh").unwrap())
            .unwrap();
        let tile = image::open(&block.art.textures[Face::Up as usize])
            .unwrap()
            .into_rgba8();
        let sample = LinearRgba::from(Srgba::from_u8_array(tile[(16, 16)].0));
        let tints = ColumnTints::neutral(content.blocks.colormaps());
        let map = usize::from(block.art.tint.unwrap().colormap.0);
        let [r, g, b] = tints.colors[map].1[0].into();
        let mut expected =
            LinearRgba::from_vec3(sample.to_vec3() * Vec3::new(r, g, b));
        expected.alpha = sample.alpha;
        let water = icons.cell(&block.code);
        assert_eq!(water[(64, 38)].0, Srgba::from(expected).to_u8_array());
        assert_eq!(water[(64, 4)][3], 0);
    }

    /// Check the real bundled glass now that neither pane has a sprite override.
    #[test]
    fn glass_icon_is_a_framed_film() {
        let icons = &BUNDLED.1;
        for (code, min) in [("base:glass", 255.), ("base:glass-black", 126.)] {
            let cell = icons.cell(code);
            let alpha = 0.15 * 255. + 0.8 * (255. - min);
            for pos in [(64, 29), (35, 78), (92, 78)] {
                assert!(
                    (f32::from(cell[pos][3]) - alpha).abs() <= 1.,
                    "{code} {pos:?}"
                );
            }
            assert_eq!(cell[(8, 64)][3], 255, "{code}");
        }
    }

    /// Name the rejected block for both cutout holes and barely visible water.
    #[test]
    fn invisible_icon_names_the_block() {
        let content = Harness::layer_content();
        let mut atlas = Atlas::from(&content).pack().unwrap();
        // Opaque blocks ignore source alpha, but leaves must fail the cutout test.
        atlas.terrain.data.as_mut().unwrap().fill(127);
        let error = IconAtlas::bake(&content, &atlas).err().unwrap();
        assert!(error.contains("test:leaves"), "{error}");

        // Fluid pixels retain their source alpha. Exactly 16 must still pass.
        atlas.terrain.data.as_mut().unwrap().fill(255);
        atlas.translucent.data.as_mut().unwrap().fill(15);
        let error = IconAtlas::bake(&content, &atlas).err().unwrap();
        assert!(error.contains("test:water"), "{error}");
        atlas.translucent.data.as_mut().unwrap().fill(16);
        IconAtlas::bake(&content, &atlas).unwrap();
    }

    /// A visible tip at 128 px must not pass validation if the slot crops it away.
    #[test]
    fn reject_icon_lost_in_slot_margin() {
        let root = tempfile::tempdir().unwrap();
        let pack = root.path().join("test");
        fs::create_dir_all(pack.join("blocks")).unwrap();
        fs::create_dir(pack.join("textures")).unwrap();
        fs::write(pack.join("pack.json"), r#"{"id":"test"}"#).unwrap();
        // Only the top of the far corner is visible, entirely in row zero at 32 px.
        fs::write(
            pack.join("blocks/tip.json"),
            r#"{"code":"tip","solid":false,"render":"cutout",
                "shape":{"boxes":[[0,15,0,1,16,1]]},
                "textures":{"all":"clear","up":"opaque"}}"#,
        )
        .unwrap();
        for (name, alpha) in [("clear", 0), ("opaque", 255)] {
            RgbaImage::from_pixel(32, 32, Rgba([255, 255, 255, alpha]))
                .save(pack.join(format!("textures/{name}.png")))
                .unwrap();
        }
        let content = Content::load(root.path()).unwrap();
        let atlas = Atlas::from(&content).pack().unwrap();
        let error = IconAtlas::bake(&content, &atlas)
            .err()
            .expect("an empty 32 px slot must fail boot");
        assert!(error.contains("test:tip"), "{error}");
    }

    /// Linear interpolation must never pick up color from an adjacent icon.
    #[test]
    fn icon_cells_keep_clear_margins() {
        let icons = &BUNDLED.1;
        let image = &icons.image;
        assert_eq!(image.sampler, ImageSampler::linear());
        assert_eq!(image.texture_descriptor.mip_level_count, 4);
        let mut bytes = image.data.as_deref().unwrap();
        for mip in 0..4 {
            let width = image.width() >> mip;
            let height = image.height() >> mip;
            let (level, rest) = bytes.split_at((width * height * 4) as usize);
            bytes = rest;
            let side = 128 >> mip;
            for (code, rect) in &icons.rects {
                let [x, y] = rect.min.as_uvec2().to_array().map(|a| a >> mip);
                let alpha = |u: u32, v: u32| {
                    level[(((y + v) * width + x + u) * 4 + 3) as usize]
                };
                for i in 0..side {
                    let last = side - 1;
                    let ring = [
                        alpha(i, 0),
                        alpha(0, i),
                        alpha(i, last),
                        alpha(last, i),
                    ];
                    assert!(
                        ring.into_iter()
                            .all(|a| a <= if mip == 3 { 16 } else { 0 }),
                        "{code} {side} {i} {ring:?}"
                    );
                }
                // A blank level would pass the border check while hiding thin models.
                assert!(
                    (1..side - 1)
                        .any(|v| (1..side - 1).any(|u| alpha(u, v) > 0)),
                    "{code} vanished at {side}px"
                );
            }
        }
        assert!(bytes.is_empty());
    }
}
