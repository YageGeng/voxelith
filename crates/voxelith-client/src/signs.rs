//! Mirror the texts of the loaded signs and draw the near ones onto their boards.
use std::{cmp::Reverse, collections::BTreeMap, f32::consts::FRAC_PI_2};

use bevy::{
    asset::RenderAssetUsages,
    ecs::system::SystemParam,
    image::{ImageSampler, ImageSamplerDescriptor},
    platform::collections::{HashMap, HashSet, hash_map::Entry},
    prelude::*,
    text::{
        ComputedTextBlock, FontAtlasSet, FontCx, FontHinting, LayoutCx,
        LetterSpacing, LineHeight, RemSize, ScaleCx, TextBounds, TextElement,
        TextError, TextLayoutInfo, TextPipeline,
    },
};
use image::{Rgba, RgbaImage, imageops};
use voxelith_core::{
    BlockPos, BlockRegistry, CellState, ChunkCells, ChunkPos, Facing,
    Furniture, LocalIndex, RenderLayer, SignText,
};
use voxelith_mesh::{ChunkMeshData, PackedTint};

use crate::{
    ClientSet, Motion, TerrainMaterial, UiFont,
    render::{RenderOrigin, Terrain},
};

pub(crate) struct SignPlugin;

impl Plugin for SignPlugin {
    /// Draw after the origin has settled for this frame, wherever there is a text engine.
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            SignFace::sync
                .in_set(ClientSet::Present)
                .run_if(resource_exists::<TextPipeline>),
        );
    }
}

/// The signs of the loaded world that have something on them, layer by layer.
///
/// A layer without any has no entry. Every change makes the faces look for new work, so
/// whatever writes here first makes sure that there is something to change.
#[derive(Resource, Default)]
pub(crate) struct Signs(HashMap<ChunkPos, HashMap<LocalIndex, LiveSign>>);

/// A text and the side of the block that shows it.
#[derive(Clone, Debug, PartialEq)]
struct LiveSign {
    facing: Facing,
    text: SignText,
}

impl Signs {
    /// Read a text, unless the sign is empty.
    pub(crate) fn get(&self, pos: BlockPos) -> Option<&SignText> {
        self.sign(pos).map(|sign| &sign.text)
    }

    /// Find a sign that is not empty.
    fn sign(&self, pos: BlockPos) -> Option<&LiveSign> {
        self.0.get(&pos.chunk())?.get(&pos.local())
    }

    /// List the signs of all layers within so many blocks along each axis.
    fn around(
        &self,
        center: BlockPos,
        radius: i32,
    ) -> impl Iterator<Item = BlockPos> {
        let [min, max] = [-radius, radius]
            .map(|offset| BlockPos(center.0 + offset).chunk().0);
        (min.y..=max.y)
            .flat_map(move |y| (min.z..=max.z).map(move |z| (y, z)))
            .flat_map(move |(y, z)| {
                (min.x..=max.x).map(move |x| ChunkPos(IVec3::new(x, y, z)))
            })
            .filter_map(|chunk| Some((chunk, self.0.get(&chunk)?)))
            .flat_map(|(chunk, signs)| {
                signs.keys().map(move |&index| chunk.block(index))
            })
    }

    /// Take over the texts of a new layer.
    pub(crate) fn load(
        signs: &mut ResMut<'_, Self>,
        chunk: ChunkPos,
        cells: &ChunkCells,
        texts: BTreeMap<LocalIndex, SignText>,
        blocks: &BlockRegistry,
    ) {
        Self::unload(signs, chunk);
        for (index, text) in texts {
            let cell = Some(cells.cell(index));
            Self::write(signs, chunk.block(index), text, cell, blocks);
        }
    }

    /// Follow a new text. Only a sign can take it, which may stand in water or ice.
    pub(crate) fn write(
        signs: &mut ResMut<'_, Self>,
        pos: BlockPos,
        text: SignText,
        cell: Option<CellState>,
        blocks: &BlockRegistry,
    ) {
        let facing = cell
            .and_then(|cell| blocks.def(cell.occupant()))
            .filter(|def| def.furniture() == Some(Furniture::Sign))
            .and_then(|def| def.facing());
        let Some(facing) = facing else {
            tracing::debug!("ignored text for {pos:?}, which is no sign");
            return;
        };
        if text == SignText::default() {
            Self::forget(signs, pos);
            return;
        }
        let sign = LiveSign { facing, text };
        if signs.sign(pos) != Some(&sign) {
            let layer = signs.0.entry(pos.chunk()).or_default();
            layer.insert(pos.local(), sign);
        }
    }

    /// Forget the text of whatever has left this cell.
    pub(crate) fn forget(signs: &mut ResMut<'_, Self>, pos: BlockPos) {
        if signs.sign(pos).is_some()
            && let Entry::Occupied(mut layer) = signs.0.entry(pos.chunk())
        {
            layer.get_mut().remove(&pos.local());
            if layer.get().is_empty() {
                layer.remove();
            }
        }
    }

    /// Forget a layer that leaves the view.
    pub(crate) fn unload(signs: &mut ResMut<'_, Self>, chunk: ChunkPos) {
        if signs.0.contains_key(&chunk) {
            signs.0.remove(&chunk);
        }
    }
}

/// The text on one board together with what it shows.
#[derive(Component)]
struct SignFace {
    pos: BlockPos,
    shown: LiveSign,
}

/// What is left to draw, nearest last, as seen from this cell.
#[derive(Default)]
struct Queue {
    eye: Option<BlockPos>,
    todo: Vec<BlockPos>,
    glyphs: Glyphs,
}

impl SignFace {
    /// Up to this many blocks away a text appears.
    const NEAR: f64 = 24.;
    /// It goes a little later, so that nobody can make it flicker by walking around.
    const FAR: f64 = Self::NEAR + 4.;
    /// So many texts per frame keep the frame rate steady when a town comes into view.
    const BUDGET: usize = 2;

    /// Keep one face on every near sign with a text. It holds the only handles to its
    /// texture, material and mesh, so all of them go with it.
    ///
    /// The board below brings the light, so nothing has to be drawn again at dusk.
    fn sync(
        mut commands: Commands<'_, '_>,
        signs: Res<'_, Signs>,
        (motion, origin, terrain): (
            Res<'_, Motion>,
            Res<'_, RenderOrigin>,
            Res<'_, Terrain>,
        ),
        mut painter: SignPainter<'_>,
        faces: Query<'_, '_, (Entity, &Self)>,
        mut queue: Local<'_, Queue>,
    ) {
        let eye = BlockPos(motion.pose.eye().floor().as_ivec3());
        if signs.is_changed() || queue.eye != Some(eye) {
            queue.eye = Some(eye);
            let distance =
                |pos: BlockPos| (pos.0 - eye.0).as_dvec3().length_squared();
            let mut shown = HashSet::new();
            for (entity, face) in &faces {
                if signs.sign(face.pos) == Some(&face.shown)
                    && distance(face.pos) <= Self::FAR * Self::FAR
                {
                    shown.insert(face.pos);
                } else {
                    commands.entity(entity).despawn();
                }
            }
            queue.todo.clear();
            let near = signs.around(eye, Self::NEAR as i32);
            queue.todo.extend(near.filter(|pos| {
                distance(*pos) <= Self::NEAR * Self::NEAR
                    && !shown.contains(pos)
            }));
            queue.todo.sort_by_cached_key(|&pos| {
                Reverse((pos.0 - eye.0).length_squared())
            });
        }
        if queue.todo.is_empty() {
            return;
        }
        for _ in 0..Self::BUDGET {
            let Some(pos) = queue.todo.pop() else {
                break;
            };
            // Any change would have started a new queue.
            let sign = signs.sign(pos).expect("queued sign");
            let image = match painter.draw(&sign.text, &mut queue.glyphs) {
                Ok(image) => image,
                Err(error) => {
                    tracing::warn!(
                        "cannot draw the text of the sign at {pos:?}: {error}"
                    );
                    continue;
                },
            };
            let (mesh, material) = painter.upload(sign.facing, image, &terrain);
            let layer = RenderLayer::Translucent;
            let face = terrain.spawn(&mut commands, &origin, pos, layer, mesh);
            let shown = sign.clone();
            commands
                .entity(face)
                .insert((Self { pos, shown }, material));
        }
        // Signs that appear together share their glyphs, which stay off the GPU.
        if queue.todo.is_empty() {
            queue.glyphs = Glyphs::default();
        }
    }
}

/// Glyphs rasterized for the signs of one queue.
#[derive(Default)]
struct Glyphs {
    atlases: FontAtlasSet,
    images: Assets<Image>,
}

/// Turn texts into textures with the text engine of the interface.
#[derive(SystemParam)]
struct SignPainter<'w> {
    font: Res<'w, UiFont>,
    fonts: Res<'w, Assets<Font>>,
    pipeline: ResMut<'w, TextPipeline>,
    font_cx: ResMut<'w, FontCx>,
    layout_cx: ResMut<'w, LayoutCx>,
    scale_cx: ResMut<'w, ScaleCx>,
    images: ResMut<'w, Assets<Image>>,
    materials: ResMut<'w, Assets<TerrainMaterial>>,
    meshes: ResMut<'w, Assets<Mesh>>,
}

impl SignPainter<'_> {
    /// The writing area in sixteenths of a block, on the front of a sign facing north, and
    /// slightly in front of the board.
    const AREA: [Vec3; 2] =
        [Vec3::new(1., 6.5, 9.04), Vec3::new(15., 14.5, 9.04)];
    /// Sixteen texels for each sixteenth of a block.
    const SIZE: UVec2 = UVec2::new(224, 128);
    /// Halve the texture down to 7 by 4 texels.
    const MIPS: u32 = 6;
    /// Text takes the largest size at which it fits. Two to six full lines keep clear of the
    /// frame, and the last size holds any valid text.
    const FONT_SIZES: [f32; 6] = [48., 32., 24., 19., 16., 13.];
    /// Turns the mean color of the board into #261B12.
    const INK: [u8; 3] = [45, 36, 33];

    /// Draw a centered text. The texture says how much light each texel leaves to the board.
    fn draw(
        &mut self,
        text: &SignText,
        glyphs: &mut Glyphs,
    ) -> Result<Image, TextError> {
        let size = Self::SIZE.as_vec2();
        let bounds = TextBounds::new_horizontal(size.x);
        let mut block = ComputedTextBlock::default();
        for font_size in Self::FONT_SIZES {
            let element = TextElement::Text {
                text: text.as_str(),
                font: &self.font.at(font_size),
                color: Color::WHITE,
                line_height: LineHeight::RelativeToFont(1.2),
                letter_spacing: LetterSpacing::default(),
            };
            self.pipeline.update_buffer(
                &self.fonts,
                std::iter::once((Entity::PLACEHOLDER, 0, element)),
                LineBreak::WordOrCharacter,
                Justify::Center,
                bounds,
                1.,
                &mut block,
                &mut self.font_cx,
                &mut self.layout_cx,
                size,
                RemSize::default(),
            )?;
            if block.buffer().height() <= size.y {
                break;
            }
        }
        let mut layout = TextLayoutInfo::default();
        self.pipeline.update_text_layout_info(
            &mut layout,
            &mut glyphs.atlases,
            &mut glyphs.images,
            &mut block,
            &mut self.scale_cx,
            bounds,
            Justify::Center,
            FontHinting::Disabled,
        )?;
        let top = Vec2::Y * (size.y - layout.size.y) / 2.;
        let white = Rgba([u8::MAX; 4]);
        let mut canvas =
            RgbaImage::from_pixel(Self::SIZE.x, Self::SIZE.y, white);
        for glyph in &layout.glyphs {
            let info = &glyph.atlas_info;
            let Some(atlas) = glyphs.images.get(info.texture) else {
                continue;
            };
            let from = info.rect.min.as_uvec2();
            let extent = info.rect.size().as_uvec2();
            let corner = glyph.position + top - info.rect.size() / 2.;
            let corner = corner.round().as_ivec2();
            for (x, y) in
                (0..extent.y).flat_map(|y| (0..extent.x).map(move |x| (x, y)))
            {
                let offset = UVec2::new(x, y);
                // Accents may stick out of the first line. A negative place wraps far away.
                let at = corner.wrapping_add_unsigned(offset).as_uvec2();
                let texel = atlas.pixel_bytes((from + offset).extend(0));
                if let Some(left) = canvas.get_pixel_mut_checked(at.x, at.y)
                    && let Ok(&[r, g, b, alpha]) = texel
                {
                    // Only pictures such as emoji bring their own colors.
                    let ink = if info.is_alpha_mask {
                        Self::INK
                    } else {
                        [r, g, b]
                    };
                    for (left, ink) in left.0.iter_mut().zip(ink) {
                        let gone = u16::from(alpha) * u16::from(u8::MAX - ink)
                            / u16::from(u8::MAX);
                        *left = (*left).min(u8::MAX - gone as u8);
                    }
                }
            }
        }
        Ok(Self::texture(canvas))
    }

    /// Add smaller copies, without which a text would sparkle from afar.
    fn texture(mut canvas: RgbaImage) -> Image {
        let mut image = Image::from_dynamic(
            canvas.clone().into(),
            true,
            RenderAssetUsages::RENDER_WORLD,
        );
        let data = image.data.as_mut().expect("text texels");
        for mip in 1..Self::MIPS {
            let size = Self::SIZE >> mip;
            canvas = imageops::thumbnail(&canvas, size.x, size.y);
            data.extend_from_slice(canvas.as_raw());
        }
        image.texture_descriptor.mip_level_count = Self::MIPS;
        image.sampler =
            ImageSampler::Descriptor(ImageSamplerDescriptor::linear());
        image
    }

    /// Upload a texture with the board that it darkens.
    fn upload(
        &mut self,
        facing: Facing,
        image: Image,
        terrain: &Terrain,
    ) -> (Mesh3d, MeshMaterial3d<TerrainMaterial>) {
        let texture = self.images.add(image);
        let material = terrain.decal(&mut self.materials, texture);
        let mesh = self.meshes.add(Terrain::mesh(Self::quad(facing)));
        (Mesh3d(mesh), MeshMaterial3d(material))
    }

    /// Lay the writing area out on the front of a sign with this facing.
    fn quad(facing: Facing) -> ChunkMeshData {
        let [min, max] = Self::AREA;
        let turn = Quat::from_rotation_y(-FRAC_PI_2 * f32::from(facing as u8));
        let corner = |x: f32, y: f32| {
            let place = Vec3::new(x, y, min.z) / 16. - 0.5;
            (turn * place + 0.5).to_array()
        };
        ChunkMeshData::builder()
            .positions(vec![
                corner(min.x, min.y),
                corner(max.x, min.y),
                corner(max.x, max.y),
                corner(min.x, max.y),
            ])
            .uvs(vec![[0., 1.], [1., 1.], [1., 0.], [0., 0.]])
            .colors(vec![PackedTint::WHITE; 4])
            .light(vec![[0, 0, 100, 0]; 4])
            .indices(vec![0, 1, 2, 0, 2, 3])
            .build()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ClientContent, tests::Harness};
    use bevy::ecs::system::RunSystemOnce;
    use voxelith_core::{BlockId, ChunkStorage, Content};
    use voxelith_protocol::{
        ChunkData, ColumnUnload, SignChanged, TerrainEvent,
    };

    /// A layer around the player with a sign close to the eye.
    struct Street(Harness);

    impl Street {
        const CHUNK: ChunkPos = ChunkPos(IVec3::new(-1, 5, 1));
        /// A row of cells that leads up to the player.
        const ROW: [LocalIndex; 12] = {
            let mut row = [LocalIndex(0); 12];
            let mut at = 0;
            while at < row.len() {
                row[at] = LocalIndex::new(18 + at as u8, 8, 3);
                at += 1;
            }
            row
        };
        const NEAR: LocalIndex = Self::ROW[0];

        /// Stream one sign with a text, one without any, and a text on bare ground.
        fn new() -> Self {
            let session = Harness::with_ui(Harness::stores());
            let mut street = Self(session);
            let mut cells = ChunkStorage::Uniform(BlockId::AIR);
            let sign = street.id("sign");
            for index in [Self::NEAR, Self::ROW[1]] {
                cells.set(index, sign);
            }
            let signs = [(Self::NEAR, "one"), (Self::ROW[2], "stray")];
            street.send(TerrainEvent::Data(ChunkData {
                pos: Self::CHUNK,
                cells: cells.into(),
                blanks: default(),
                tended: default(),
                farms: default(),
                signs: signs.map(|(at, text)| (at, Self::text(text))).into(),
            }));
            street
        }

        /// Build a valid text.
        fn text(text: &str) -> SignText {
            SignText::try_from(text.to_owned()).unwrap()
        }

        /// Look up a block of the shipped pack.
        fn id(&self, code: &str) -> BlockId {
            let content = self.0.0.world().resource::<ClientContent>();
            content.0.blocks.id(&format!("base:{code}")).unwrap()
        }

        /// Deliver one change and draw a frame.
        fn send(&mut self, event: TerrainEvent) {
            self.0.0.world_mut().write_message(event);
            self.0.0.update();
        }

        /// Change the text of one sign.
        fn write(&mut self, at: LocalIndex, text: &str) {
            self.send(TerrainEvent::Sign(SignChanged {
                pos: Self::CHUNK.block(at),
                text: Self::text(text),
            }));
        }

        /// Put another block into a cell of the layer.
        fn put(&mut self, at: LocalIndex, code: &str) {
            let pos = Self::CHUNK.block(at);
            let id = if code == "air" {
                BlockId::AIR
            } else {
                self.id(code)
            };
            self.send(Harness::edit(pos, id));
        }

        /// List what the mirror knows in the order of the cells.
        fn texts(&self) -> Vec<(LocalIndex, String)> {
            let signs = &self.0.0.world().resource::<Signs>().0;
            let mut texts: Vec<_> = signs
                .values()
                .flatten()
                .map(|(&at, sign)| (at, sign.text.as_str().into()))
                .collect();
            texts.sort();
            texts
        }

        /// List the faces with their texts, and check that nothing else owns a texture.
        fn faces(&mut self) -> HashSet<(Entity, BlockPos, String)> {
            let world = self.0.0.world_mut();
            let mut faces = world.query::<(Entity, &SignFace)>();
            faces
                .iter(world)
                .map(|(id, face)| {
                    (id, face.pos, face.shown.text.as_str().into())
                })
                .collect()
        }

        /// Move the player this far to the east and draw a frame.
        fn walk(&mut self, blocks: f64) {
            let world = self.0.0.world_mut();
            world.resource_mut::<Motion>().pose.position.x += blocks;
            self.0.0.update();
        }

        /// Draw a text and find the texels that its ink covers.
        fn ink(&mut self, text: &str) -> Option<URect> {
            let text = Self::text(text);
            let world = self.0.0.world_mut();
            let draw = move |mut painter: SignPainter<'_>| {
                painter.draw(&text, &mut Glyphs::default())
            };
            let image = world.run_system_once(draw).unwrap().unwrap();
            let size = SignPainter::SIZE;
            (0..size.y)
                .flat_map(|y| (0..size.x).map(move |x| UVec2::new(x, y)))
                .filter(|at| {
                    let texel = image.pixel_bytes(at.extend(0)).unwrap();
                    texel[..3] != [u8::MAX; 3]
                })
                .map(|at| URect::from_corners(at, at))
                .reduce(|a, b| a.union(b))
        }
    }

    /// Snapshots, new texts, other blocks and unloads keep the texts exact.
    #[test]
    fn mirror_follows_the_terrain_stream() {
        let mut street = Street::new();
        let near = Street::NEAR;
        let empty = Street::ROW[1];
        assert_eq!(street.texts(), [(near, "one".into())]);
        street.write(near, "two");
        street.write(empty, "three");
        // This cell has no sign.
        street.write(Street::ROW[9], "nobody");
        assert_eq!(
            street.texts(),
            [(near, "two".into()), (empty, "three".into())]
        );
        street.write(empty, "");
        assert_eq!(street.texts(), [(near, "two".into())]);
        // A new sign in the same cell starts empty, also when it replaces the old one.
        street.put(near, "sign-east");
        assert!(street.texts().is_empty());
        street.write(near, "four");
        street.put(near, "air");
        street.put(near, "sign");
        assert!(street.texts().is_empty());
        street.write(near, "five");
        street.send(TerrainEvent::Unload(ColumnUnload(Street::CHUNK.0.xz())));
        assert!(street.texts().is_empty());
        assert!(street.faces().is_empty());
    }

    /// A sign keeps its text in water and in ice, however the text arrives.
    #[test]
    fn signs_in_water_take_texts() {
        let root = tempfile::tempdir().unwrap();
        let pack = root.path().join("test");
        for folder in ["blocks", "textures"] {
            std::fs::create_dir_all(pack.join(folder)).unwrap();
        }
        for (file, body) in [
            ("pack.json", r#"{"id": "test"}"#),
            ("textures/rock.png", ""),
            (
                "blocks/water.json",
                r#"{"code": "water", "solid": false, "fluid": true,
                    "textures": {"all": "rock"}}"#,
            ),
            (
                "blocks/ice.json",
                r#"{"code": "ice", "solid": true, "buries": true,
                    "textures": {"all": "rock"}}"#,
            ),
            (
                "blocks/board.json",
                r#"{"code": "board", "solid": false, "porous": true,
                    "state": {"facing": true, "furniture": "sign"},
                    "water": "holds",
                    "support": "below", "textures": {"all": "rock"},
                    "shape": {"boxes": [[0, 6, 7, 16, 15, 9]]}}"#,
            ),
        ] {
            std::fs::write(pack.join(file), body).unwrap();
        }
        let blocks = Content::load(root.path()).unwrap().blocks;
        let id = |code: &str| blocks.id(&format!("test:{code}")).unwrap();
        let chunk = Street::CHUNK;
        let mut layer = ChunkCells::from(ChunkStorage::Uniform(BlockId::AIR));
        let [wet, frozen] = [Street::ROW[0], Street::ROW[1]];
        for (index, block) in [(wet, "water"), (frozen, "ice")] {
            let inner = Some(id("board"));
            let block = id(block);
            layer.set(index, CellState { block, inner });
        }
        let mut world = World::new();
        world.init_resource::<Signs>();
        let fill = move |mut signs: ResMut<'_, Signs>| {
            let [one, two] = ["one", "two"].map(Street::text);
            let texts = [(wet, one.clone()), (frozen, one.clone())].into();
            Signs::load(&mut signs, chunk, &layer, texts, &blocks);
            let [wet, frozen] = [wet, frozen].map(|at| chunk.block(at));
            assert_eq!([wet, frozen].map(|at| signs.get(at)), [Some(&one); 2]);
            let cell = Some(layer.cell(wet.local()));
            Signs::write(&mut signs, wet, two.clone(), cell, &blocks);
            assert_eq!(signs.get(wet), Some(&two));
        };
        world.run_system_once(fill).unwrap();
    }

    /// Terrain without any text never makes the faces look for new work.
    #[test]
    fn plain_terrain_leaves_the_texts_alone() {
        let mut street = Street::new();
        let changed = |street: &Street| {
            let world = street.0.0.world();
            world.get_resource_ref::<Signs>().unwrap().last_changed()
        };
        let before = changed(&street);
        let texts = street.texts();
        let far = ChunkPos(Street::CHUNK.0 + IVec3::X);
        street.send(TerrainEvent::Data(ChunkData {
            pos: far,
            cells: ChunkStorage::Uniform(BlockId::AIR).into(),
            blanks: default(),
            tended: default(),
            farms: default(),
            signs: default(),
        }));
        street.put(Street::ROW[5], "granite");
        street.put(Street::ROW[5], "air");
        street.send(TerrainEvent::Unload(ColumnUnload(far.0.xz())));
        // Neither does the same text once more.
        street.write(Street::NEAR, "one");
        assert_eq!(changed(&street), before);
        assert_eq!(street.texts(), texts);
        street.write(Street::NEAR, "two");
        assert_ne!(changed(&street), before);
    }

    /// A near text has one face, which changes with the text only.
    #[test]
    fn faces_are_drawn_once() {
        let mut street = Street::new();
        let materials = |street: &Street| {
            let world = street.0.0.world();
            world.resource::<Assets<TerrainMaterial>>().len()
        };
        let pos = Street::CHUNK.block(Street::NEAR);
        let first = street.faces();
        let (face, at, text) = first.iter().next().unwrap();
        assert_eq!((first.len(), *at, text.as_str()), (1, pos, "one"));
        let world = street.0.0.world();
        let origin = world.resource::<RenderOrigin>().0;
        let place = world.get::<Transform>(*face).unwrap().translation;
        assert_eq!(place, (pos.0 - origin).as_vec3());
        let drawn = materials(&street);
        // Neither another frame, another cell nor another sign draws it again.
        street.0.0.update();
        street.walk(1.);
        street.write(Street::ROW[1], "next");
        assert!(street.faces().is_superset(&first));
        assert_eq!(street.faces().len(), 2);
        street.write(Street::ROW[1], "");
        assert_eq!(street.faces(), first);

        street.write(Street::NEAR, "two");
        let second = street.faces();
        assert_eq!(second.len(), 1);
        assert_eq!(second.iter().next().unwrap().2, "two");
        assert!(second.is_disjoint(&first));
        street.0.0.update();
        assert_eq!(materials(&street), drawn);
        // Another facing needs another place, although the text is the same.
        street.put(Street::NEAR, "sign-west");
        assert!(street.faces().is_empty());
        street.0.0.update();
        assert_eq!(materials(&street), drawn - 1);
    }

    /// Only near signs own a texture, and nobody can make it flicker by standing on the edge.
    #[test]
    fn far_faces_are_released() {
        let mut street = Street::new();
        let world = street.0.0.world();
        let eye = world.resource::<Motion>().pose.eye();
        let pos = Street::CHUNK.block(Street::NEAR);
        // Stand at the height of the sign, right on top of its cell.
        let offset = pos.0.as_dvec3() + 0.5 - eye;
        let world = street.0.0.world_mut();
        world.resource_mut::<Motion>().pose.position += offset;
        for (step, count) in [
            (0., 1),
            (24., 1),
            (4., 1),
            (1., 0),
            (-1., 0),
            (-3., 0),
            (-1., 1),
        ] {
            street.walk(step);
            assert_eq!(street.faces().len(), count, "{step}");
        }
    }

    /// A town appears over some frames, starting with the nearest signs.
    #[test]
    fn many_faces_share_the_frames() {
        let mut street = Street::new();
        let mut cells = ChunkStorage::Uniform(BlockId::AIR);
        let sign = street.id("sign-south");
        let row = &Street::ROW[..10];
        for &index in row {
            cells.set(index, sign);
        }
        let signs = row.iter().map(|&at| (at, Street::text("one")));
        let signs = signs.collect();
        street.send(TerrainEvent::Data(ChunkData {
            pos: Street::CHUNK,
            cells: cells.into(),
            blanks: default(),
            tended: default(),
            farms: default(),
            signs,
        }));
        let world = street.0.0.world();
        let eye = world.resource::<Motion>().pose.eye();
        let eye = eye.floor().as_ivec3();
        let distance = |at: BlockPos| (at.0 - eye).length_squared();
        for shown in [2, 4, 6, 8, 10, 10] {
            let faces = street.faces();
            assert_eq!(faces.len(), shown);
            let shown: HashSet<_> =
                faces.into_iter().map(|(_, pos, _)| pos).collect();
            let far = shown.iter().map(|&pos| distance(pos)).max();
            for &index in row {
                let pos = Street::CHUNK.block(index);
                assert!(shown.contains(&pos) || Some(distance(pos)) >= far);
            }
            street.0.0.update();
        }
    }

    /// Whatever the rules allow stays inside the writing area, and short texts are large.
    #[test]
    fn every_text_fits() {
        let mut street = Street::new();
        let size = SignPainter::SIZE;
        let limit = SignText::MAX_CHARS;
        let lines =
            "欢迎来到河边村\n左边是窑和木炭\n右边的浆果田别踩\n请随手关好大门";
        for text in [
            "W".repeat(limit),
            "漢".repeat(limit),
            "字 ".repeat(limit / 2),
            format!("{}\n\n\n{}", "W".repeat(20), "漢".repeat(25)),
            format!("漢\n\n\n{}", "漢".repeat(limit - 4)),
            lines.into(),
            "g".into(),
        ] {
            let ink = street.ink(&text).unwrap();
            // Long lines wrap at both sides, so only the height can be too much.
            assert!(ink.min.y > 0 && ink.max.y < size.y - 1, "{text} {ink:?}");
        }
        assert_eq!(street.ink("\n \n"), None);
        // Four lines of Chinese are as wide as they can be, and one word is larger still.
        assert!(street.ink(lines).unwrap().width() > size.x * 3 / 4);
        let word = |street: &mut Street, text| {
            street.ink(text).unwrap().size().as_vec2()
        };
        assert!(word(&mut street, "窑").y > 40.);
        // Every line stands in the middle.
        let ink = street.ink("窑\n木炭木炭").unwrap();
        assert!((ink.center().as_ivec2() - size.as_ivec2() / 2).x.abs() < 4);
    }

    /// The text lies right on the front of the board, whichever way the sign faces.
    #[test]
    fn texts_lie_on_the_front() {
        let street = Street::new();
        let content = &street.0.0.world().resource::<ClientContent>().0;
        // Whoever puts a sign down reads it, so its front looks back at them.
        for (facing, code, out) in [
            (Facing::North, "sign", Vec3::Z),
            (Facing::East, "sign-east", Vec3::NEG_X),
            (Facing::South, "sign-south", Vec3::NEG_Z),
            (Facing::West, "sign-west", Vec3::X),
        ] {
            let def = content.blocks.def(street.id(code)).unwrap();
            assert_eq!(def.facing(), Some(facing));
            let quad = SignPainter::quad(facing);
            let corners: Vec<_> =
                quad.positions.iter().map(|&at| Vec3::from(at)).collect();
            let [a, b, c, d] = corners[..] else {
                panic!("one quad");
            };
            assert!(((b - a).cross(c - a).normalize() - out).length() < 1e-4);
            // The first two corners are the lower ones, so the letters stand upright.
            assert!(a.y.max(b.y) < c.y.min(d.y));
            let inside = |at: Vec3| {
                def.shape.boxes().iter().any(|part| {
                    let [min, max] = [part.min, part.max]
                        .map(|at| Vec3::from(at.map(f32::from)) / 16.);
                    at.cmpge(min).all() && at.cmple(max).all()
                })
            };
            for corner in corners {
                assert!(!inside(corner), "{code} {corner}");
                assert!(inside(corner - out * 0.05 / 16.), "{code} {corner}");
            }
        }
    }
}
