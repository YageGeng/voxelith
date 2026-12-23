//! Place the cards of plants, leaves and cacti by a hash of their position.
use std::{f32::consts::TAU, path::Path};

use glam::{IVec3, Vec2, Vec3};
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockModel, BlockPos, BlockShape, Face, ModelCard, RenderLayer, SplitMix64,
};

use crate::mesher::{ChunkMesher, Quad};
use crate::volume::{FaceLight, Volume};
use crate::{MeshBlock, PackedTint, UvRect};

/// One of the interchangeable models of a block with its atlas tiles resolved.
#[derive(Clone, Debug)]
pub struct MeshModel {
    cards: Box<[MeshCard]>,
    /// Every other card, enlarged to cover as much as all of them.
    /// Decoration has none, because its growth would show.
    distant: Option<Box<[MeshCard]>>,
    /// The highest corner in blocks, before any scaling.
    height: f32,
}

/// A two-sided card whose texture rectangle already lies in the atlas.
#[derive(Clone, Debug, TypedBuilder)]
struct MeshCard {
    corners: [Vec3; 4],
    uv: UvRect,
    tint: bool,
    shade: [f32; 2],
}

impl MeshModel {
    /// Move every card from its own texture into the atlas.
    ///
    /// The shape of the block tells plants, leaves and decoration apart.
    pub(super) fn new(
        model: &BlockModel,
        shape: &BlockShape,
        tile: impl Fn(&Path) -> UvRect,
    ) -> Self {
        let cards: Box<[_]> = model
            .0
            .iter()
            .map(|card| MeshCard::new(card, tile(&card.texture)))
            .collect();
        let area = |step| -> f32 {
            cards.iter().step_by(step).map(MeshCard::area).sum()
        };
        // Half of the cards must cover as much as all of them.
        let ratio = area(1) / area(2);
        // Plants only grow in width, so that their feet and their tips stay in place.
        // Leaves, the only full blocks with cards, grow in both directions.
        let growth = if shape.is_plant() {
            Some(Vec2::new(ratio, 1.))
        } else {
            shape.is_full().then(|| Vec2::splat(ratio.sqrt()))
        };
        let corners = cards.iter().flat_map(|card| card.corners);
        Self {
            height: corners.map(|corner| corner.y).fold(0., f32::max),
            distant: growth.map(|growth| {
                let kept = cards.iter().step_by(2);
                kept.map(|card| card.enlarged(growth)).collect()
            }),
            cards,
        }
    }

    /// Choose the cards that suit the distance of a chunk.
    fn cards(&self, distant: bool) -> &[MeshCard] {
        match &self.distant {
            Some(cards) if distant => cards,
            _ => &self.cards,
        }
    }
}

impl MeshCard {
    /// Cut the card's part out of its texture in the atlas.
    fn new(card: &ModelCard, sheet: UvRect) -> Self {
        Self::builder()
            .corners(card.corners)
            .uv(sheet.crop(card.uv))
            .tint(card.tint)
            .shade(card.shade)
            .build()
    }

    /// Measure how much the card can cover.
    fn area(&self) -> f32 {
        let [a, b, _, d] = self.corners;
        (b - a).cross(d - a).length()
    }

    /// Stretch the card about its middle by factors for its width and its height.
    fn enlarged(&self, growth: Vec2) -> Self {
        let [a, b, c, d] = self.corners;
        let middle = (a + c) * 0.5;
        let right = (b - a) * 0.5 * growth.x;
        let up = (d - a) * 0.5 * growth.y;
        Self {
            corners: [
                middle - right - up,
                middle + right - up,
                middle + right + up,
                middle - right + up,
            ],
            ..self.clone()
        }
    }
}

/// The variation of one block, which every chunk derives alike.
#[derive(Clone, Copy)]
struct Variation(u64);

impl Variation {
    /// Both halves of a tall plant and all links of a vine must agree, so plants
    /// ignore the height. Stacked leaves differ from each other.
    fn new(block: &MeshBlock, world: BlockPos) -> Self {
        let IVec3 { x, mut y, z } = world.0;
        if block.shape.is_plant() {
            y = 0;
        }
        let [x, y, z] = [x, y, z].map(|axis| u64::from(axis.cast_unsigned()));
        let column = SplitMix64((x << 32) | z).draw();
        Self(SplitMix64(column ^ y).draw())
    }

    /// Pick one of the interchangeable models.
    fn model(self, models: &[MeshModel]) -> Option<&MeshModel> {
        let index = (self.0 >> 32).checked_rem(models.len() as u64)?;
        models.get(index as usize)
    }

    /// Turn a plant to any of 32 headings about the middle of its block.
    fn heading(self) -> Vec2 {
        Vec2::from_angle((self.0 & 31) as f32 / 32. * TAU)
    }

    /// Let plants of one kind differ in size by about an eighth.
    fn scale(self) -> f32 {
        0.88 + (self.0 >> 8 & 15) as f32 / 15. * 0.26
    }

    /// Turn a point by quarters about the middle of its block, as far as a grid allows.
    fn quarter_turned(self, point: Vec3) -> Vec3 {
        (0..self.0 & 3).fold(point, |p, _| Vec3::new(p.z, p.y, 1. - p.x))
    }
}

impl ChunkMesher<'_> {
    /// Show one model of a plant above `cover`, the height of the snow around it.
    pub(super) fn plant(
        &mut self,
        index: usize,
        pos: BlockPos,
        plant: &MeshBlock,
        cover: f32,
    ) {
        let world = BlockPos(self.origin.0 + pos.0);
        let variation = Variation::new(plant, world);
        // Links of a hanging chain must keep their length to meet each other.
        let scale = if plant.hangs { 1. } else { variation.scale() };
        let Some(model) = variation
            .model(&plant.models)
            .filter(|model| model.height * scale > cover)
        else {
            return;
        };
        let lift = plant
            .shape
            .fluid_offset(|| self.is_fluid(index - Volume::PLANE));
        let foot = pos.0.as_vec3()
            + plant.shape.offset(world).as_vec3()
            + Vec3::new(0.5, lift, 0.5);
        let heading = variation.heading();
        // The upper half of a tall plant stands in the light of the cell above.
        let [below, above] = [index, index + Volume::PLANE]
            .map(|cell| self.volume.cell_light(cell));
        let tint = plant.tint.map(|tint| self.input.tint(tint, pos));
        for card in model.cards(self.input.distant) {
            self.card(card, tint, |corner| {
                let local = (corner - Vec3::new(0.5, 0., 0.5)) * scale;
                let turned = heading.rotate(Vec2::new(local.x, local.z));
                let light = if local.y < 1. { below } else { above };
                (foot + Vec3::new(turned.x, local.y, turned.y), light)
            });
        }
    }

    /// Show leaves at the surface of a crown as twigs without any flat side.
    ///
    /// Leaves inside the crown form a dark core that closes the gaps between them.
    #[expect(
        clippy::cast_sign_loss,
        reason = "all factors of the open light are positive"
    )]
    pub(super) fn leaves(
        &mut self,
        index: usize,
        pos: BlockPos,
        block: &MeshBlock,
    ) {
        let mut surface = false;
        let mut outward = Vec3::ZERO;
        for (face, cell) in Face::ALL.into_iter().zip(Volume::neighbors(index))
        {
            if !self.is_filled(cell) {
                surface = true;
                outward += face.normal().as_vec3();
            }
        }
        if !surface {
            self.core(index, pos, block);
            return;
        }
        let outward = outward.normalize_or_zero();
        // Snow is brighter than the grey of the texture below the frost.
        let frost = block
            .tint
            .map_or(0., |tint| self.input.tint(tint, pos).frost());
        // Twigs catch the light from above and on the open side of the crown.
        // Values above one make up for the dark gaps between them.
        let side = (1. + 0.52 * frost) * (0.85 + 0.3 * outward.y);
        let [sky, glow, _] = self.volume.cell_light(index);
        self.cards(pos, block, outward, |point| {
            let point = point - 0.5;
            let out = (0.5 + point.dot(outward)).clamp(0., 1.);
            let up = (0.5 + point.y * 0.7).clamp(0., 1.);
            let open = side * (1.05 + 0.4 * out) * (0.7 + 0.3 * up);
            [sky, glow, (open * 100.) as u8]
        });
    }

    /// Close the inside of a crown towards the airy leaves around it.
    fn core(&mut self, index: usize, pos: BlockPos, block: &MeshBlock) {
        /// Little light reaches the inside of a crown.
        const SHADE: u8 = 65;
        let tint = block.tint.map(|tint| self.input.tint(tint, pos));
        for ((face, cell), tile) in Face::ALL
            .into_iter()
            .zip(Volume::neighbors(index))
            .zip(block.uvs)
        {
            if !self.is_airy(cell, BlockPos(pos.0 + face.normal())) {
                continue;
            }
            let [sky, glow, _] = self.volume.cell_light(cell);
            let light = FaceLight {
                corners: [[sky, glow, SHADE]; 4],
                flip: false,
            };
            let quad = Quad::new(pos, face, None, light, 0);
            self.meshes[RenderLayer::Opaque].push_face(&quad, tile, 0, tint);
        }
    }

    /// Test a cell of the padded volume for a full block without gaps or for leaves.
    fn is_filled(&self, index: usize) -> bool {
        self.block_at(index).is_some_and(|block| {
            block.shape.is_full()
                && matches!(
                    block.layer,
                    RenderLayer::Opaque | RenderLayer::Foliage
                )
        })
    }

    /// Test for leaves that show the blocks behind them.
    ///
    /// The surroundings of a cell outside the chunk are unknown. Its leaves count
    /// as airy, which costs a hidden face at worst.
    pub(super) fn is_airy(&self, index: usize, pos: BlockPos) -> bool {
        self.block_at(index).is_some_and(MeshBlock::is_leaves)
            && (pos.chunk().0 != IVec3::ZERO
                || Volume::neighbors(index)
                    .into_iter()
                    .any(|cell| !self.is_filled(cell)))
    }

    /// Turn a model by quarters and leave out cards on the far side from `outward`.
    ///
    /// `light` returns the sky, block and open light at a point of the block.
    pub(super) fn cards(
        &mut self,
        pos: BlockPos,
        block: &MeshBlock,
        outward: Vec3,
        light: impl Fn(Vec3) -> [u8; 3],
    ) {
        /// Cards behind this depth would disappear behind the others.
        const DEPTH: f32 = 0.04;
        let world = BlockPos(self.origin.0 + pos.0);
        let variation = Variation::new(block, world);
        let Some(model) = variation.model(&block.models) else {
            return;
        };
        let tint = block.tint.map(|tint| self.input.tint(tint, pos));
        for card in model.cards(self.input.distant) {
            let [low, _, high, _] = card.corners;
            let middle = variation.quarter_turned((low + high) * 0.5) - 0.5;
            if middle.dot(outward) < -DEPTH {
                continue;
            }
            self.card(card, tint, |corner| {
                let local = variation.quarter_turned(corner);
                (pos.0.as_vec3() + local, light(local))
            });
        }
    }

    /// Append one card, which its layer shows from both sides.
    ///
    /// `place` returns the position of a corner with its sky, block and open light.
    /// The open light is a brightness in percent before the card's own shade.
    #[expect(
        clippy::cast_sign_loss,
        reason = "shades and percentages are nonnegative"
    )]
    fn card(
        &mut self,
        card: &MeshCard,
        tint: Option<PackedTint>,
        place: impl Fn(Vec3) -> (Vec3, [u8; 3]),
    ) {
        let [foot, tip] = card.shade;
        let [a, b, c, d] = card.corners.map(place);
        let dim = |[sky, block, open]: [u8; 3], shade: f32| {
            [sky, block, (f32::from(open) * shade + 0.5) as u8]
        };
        let quad = Quad {
            positions: [a, b, c, d].map(|(position, _)| position.to_array()),
            light: FaceLight {
                corners: [
                    dim(a.1, foot),
                    dim(b.1, foot),
                    dim(c.1, tip),
                    dim(d.1, tip),
                ],
                flip: false,
            },
            rotation: 0,
        };
        self.meshes[RenderLayer::Foliage].push_face(
            &quad,
            card.uv,
            0,
            tint.filter(|_| card.tint),
        );
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeMap, path::Path};

    use voxelith_core::{
        BlockId, BlockRegistry, CELL_COUNT, CHUNK_SIZE, COLUMN_CELLS, ChunkPos,
        ChunkStorage, Content, LocalIndex, TintSample,
    };
    use voxelith_light::ChunkLight;

    use super::*;
    use crate::{ChunkMeshData, ChunkMeshes, ColumnTints, MeshInput};

    /// Shipped blocks in a chunk that is otherwise empty.
    struct Plot {
        registry: BlockRegistry,
        cells: ChunkStorage,
        /// The only block of all chunks around this one.
        around: BlockId,
    }

    impl Plot {
        /// Negative coordinates must hash like all others.
        const CHUNK: ChunkPos = ChunkPos(IVec3::new(-3, 2, 5));
        const SKY: ChunkLight = ChunkLight::Uniform(ChunkLight::MAX);

        /// Place blocks by their local X and Y in one row of the chunk.
        fn new(placed: &[(u8, u8, &str)]) -> Self {
            let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
            let mut plot = Self {
                registry: Content::load(root).unwrap().blocks,
                cells: ChunkStorage::Uniform(BlockId::AIR),
                around: BlockId::AIR,
            };
            for &(x, y, code) in placed {
                let id = plot.id(code);
                plot.cells.set(LocalIndex::new(x, y, 9), id);
            }
            plot
        }

        /// Resolve a code of the base pack.
        fn id(&self, code: &str) -> BlockId {
            self.registry.id(&format!("base:{code}")).unwrap()
        }

        /// Mesh the chunk under the given light and a clear sky around it.
        fn mesh(
            &self,
            light: &ChunkLight,
            buried: &[(u8, u8, &str)],
        ) -> ChunkMeshes {
            let tile = UvRect {
                min: [0.; 2],
                max: [1.; 2],
            };
            let blocks: Vec<_> = self
                .registry
                .iter()
                .map(|(id, def)| {
                    (id != BlockId::AIR)
                        .then(|| MeshBlock::new(def, |_, _| tile))
                })
                .collect();
            let around = ChunkStorage::Uniform(self.around);
            let mut chunks = [Some(&around); MeshInput::SLOTS];
            chunks[MeshInput::CENTER] = Some(&self.cells);
            let mut lights = [Some(&Self::SKY); MeshInput::SLOTS];
            lights[MeshInput::CENTER] = Some(light);
            let buried: BTreeMap<_, _> = buried
                .iter()
                .map(|&(x, y, code)| (LocalIndex::new(x, y, 9), self.id(code)))
                .collect();
            MeshInput::builder()
                .chunks(chunks)
                .light(lights)
                .buried(Some(&buried))
                .blocks(&blocks)
                .tints(&ColumnTints::default())
                .build()
                .mesh_at(Self::CHUNK)
        }

        /// Mesh only the cards under a clear sky.
        fn cards(&self, buried: &[(u8, u8, &str)]) -> ChunkMeshData {
            let ChunkMeshes([_, _, foliage, ..]) =
                self.mesh(&Self::SKY, buried);
            foliage
        }
    }

    impl ChunkMeshData {
        /// Return the corners of every card.
        fn quads(&self) -> impl Iterator<Item = [Vec3; 4]> {
            let (quads, _) = self.positions.as_chunks::<4>();
            quads.iter().map(|quad| quad.map(Vec3::from_array))
        }
    }

    /// The visible plant turns and grows about the point that picking uses.
    #[test]
    fn plants_stand_at_their_picking_offset() {
        let mut looks = std::collections::BTreeSet::new();
        for x in 0..32 {
            let plot = Plot::new(&[(x, 7, "flower-poppy")]);
            let def = plot.registry.def(plot.id("flower-poppy")).unwrap();
            let index = LocalIndex::new(x, 7, 9);
            let world = Plot::CHUNK.block(index);
            let foot = Vec3::new(f32::from(x), 7., 9.)
                + def.shape.offset(world).as_vec3()
                + Vec3::new(0.5, 0., 0.5);
            let quads: Vec<_> = plot.cards(&[]).quads().collect();
            // Exactly one model matches the mesh at a single common scale.
            let matching = def.models.iter().position(|model| {
                let ratios: Vec<_> = model
                    .0
                    .iter()
                    .flat_map(|card| card.corners)
                    .zip(quads.iter().flatten())
                    .map(|(corner, placed)| {
                        let middle = Vec3::new(0.5, 0., 0.5);
                        (placed - foot).length() / (corner - middle).length()
                    })
                    .collect();
                (0.88..=1.141).contains(&ratios[0])
                    && ratios.iter().all(|r| (r - ratios[0]).abs() < 1e-3)
            });
            let variant = matching.expect("a model at the picking offset");
            let turn = (quads[0][1] - quads[0][0]).normalize();
            looks.insert((variant, (turn.x * 100.) as i32));
        }
        // All variants appear, in many headings.
        assert!(looks.len() > 16, "{looks:?}");
        for variant in 0..3 {
            assert!(looks.iter().any(|look| look.0 == variant));
        }
    }

    /// Links of one chain repeat the same strip without a gap or a turn.
    #[test]
    fn hanging_links_continue_each_other() {
        for x in 0..16 {
            let mesh = Plot::new(&[(x, 7, "vine"), (x, 8, "vine")]).cards(&[]);
            let (lower, upper) =
                mesh.positions.split_at(mesh.positions.len() / 2);
            for (a, b) in lower.iter().zip(upper) {
                let step = Vec3::from_array(*b) - Vec3::from_array(*a);
                assert!(step.abs_diff_eq(Vec3::Y, 1e-5), "{step}");
            }
            let heights = lower.iter().map(|corner| corner[1]);
            assert_eq!(heights.fold(0., f32::max), 8.);
        }
    }

    /// The lower half shows the whole plant, so each part takes the light around it.
    #[test]
    fn tall_plant_lights_its_upper_half() {
        let plot = Plot::new(&[(8, 7, "reed-lower"), (8, 8, "reed-upper")]);
        let mut cells = Box::new([ChunkLight::MAX; CELL_COUNT]);
        cells[usize::from(LocalIndex::new(8, 7, 9).0)] = 0x36;
        let meshes = plot.mesh(&ChunkLight::Dense(cells), &[]);
        let mesh = &meshes[RenderLayer::Foliage];
        let models = &plot.registry.def(plot.id("reed-lower")).unwrap().models;
        // Its layer shows a card from both sides, so each is a single quad.
        assert_eq!(mesh.face_count(), models[0].0.len());
        let mut halves = [0; 2];
        for (position, light) in mesh.positions.iter().zip(&mesh.light) {
            let above = position[1] >= 8.;
            halves[usize::from(above)] += 1;
            // Corner sums hold four samples of each level.
            let expected = if above { [60, 0] } else { [24, 12] };
            assert_eq!(light[..2], expected);
            // The foot is darker than the tip, and nothing else dims a plant.
            assert!((60..=100).contains(&light[2]) && light[3] == 0);
        }
        assert!(halves.iter().all(|&count| count > 0), "{halves:?}");
    }

    /// Snow covers low plants. Whatever is higher stays whole and pokes out.
    #[test]
    fn buried_tall_plant_rises_from_full_snow() {
        for (snow, plant, visible) in [
            ("snow-layer-2", "grass-short", true),
            ("snow-layer-2", "lichen", false),
            ("snow-layer-8", "grass-short", false),
            ("snow-layer-8", "reed-lower", true),
        ] {
            let covered = Plot::new(&[(8, 7, snow)]).cards(&[(8, 7, plant)]);
            let exposed = Plot::new(&[(8, 7, plant)]).cards(&[]);
            assert!(exposed.face_count() > 0);
            if visible {
                assert_eq!(covered, exposed, "{plant} in {snow}");
            } else {
                assert_eq!(covered.face_count(), 0, "{plant} in {snow}");
            }
        }
    }

    /// A pad sinks to the surface of water and lies flat on ice.
    #[test]
    fn floating_plant_follows_the_waterline() {
        let height = |ground| {
            // The fluid has a layer of its own, and ice is translucent.
            let mesh =
                Plot::new(&[(8, 6, ground), (8, 7, "lily-pad")]).cards(&[]);
            mesh.quads()
                .flatten()
                .map(|corner| corner.y)
                .fold(f32::MAX, f32::min)
        };
        let [water, ice] = ["water-fresh", "lake-ice"].map(height);
        assert!((ice - water - 0.125).abs() < 1e-5, "{water} {ice}");
        assert!(ice >= 7.);
    }

    /// A plant neither hides nor darkens the block beside it.
    #[test]
    fn plants_never_cull_their_neighbours() {
        let alone = Plot::new(&[(8, 7, "granite")]).mesh(&Plot::SKY, &[]);
        let beside = Plot::new(&[(8, 7, "granite"), (9, 7, "fern")])
            .mesh(&Plot::SKY, &[]);
        assert_eq!(alone[RenderLayer::Opaque], beside[RenderLayer::Opaque]);
        assert_eq!(alone[RenderLayer::Opaque].face_count(), 6);
    }

    /// Leaves at the surface of a crown are twigs that show the blocks behind them.
    #[test]
    fn surface_leaves_have_no_sides() {
        for x in (1..30).step_by(3) {
            let leaf = (x, 7, "leaves-oak");
            let alone = Plot::new(&[leaf]).mesh(&Plot::SKY, &[]);
            assert_eq!(alone[RenderLayer::Opaque].face_count(), 0);
            let cards = alone[RenderLayer::Foliage].face_count();
            assert_eq!(cards, 6);

            // Granite keeps the side behind the leaves and hides the cards in it.
            let beside =
                Plot::new(&[leaf, (x + 1, 7, "granite")]).mesh(&Plot::SKY, &[]);
            assert_eq!(beside[RenderLayer::Opaque].face_count(), 6);
            let twigs = &beside[RenderLayer::Foliage];
            assert!((1..cards).contains(&twigs.face_count()));
            let middle = f32::from(x) + 0.5;
            for card in twigs.quads() {
                let center = card.iter().sum::<Vec3>() / 4.;
                assert!(center.x <= middle + 0.041, "{center}");
            }
            // The open side of the leaves is brighter than the side at the granite.
            let shades = || twigs.positions.iter().zip(&twigs.light);
            let open = shades().min_by(|a, b| a.0[0].total_cmp(&b.0[0]));
            let closed = shades().max_by(|a, b| a.0[0].total_cmp(&b.0[0]));
            assert!(open.unwrap().1[2] > closed.unwrap().1[2]);
        }
    }

    /// Snow makes the leaves of a frosted crown brighter than their grey texture.
    #[test]
    fn frost_brightens_leaves() {
        let plot = Plot::new(&[]);
        let def = plot.registry.def(plot.id("leaves-oak")).unwrap();
        let block = MeshBlock::new(def, |_, _| UvRect::default());
        let id = def.tint.unwrap().colormap;
        let map = &plot.registry.colormaps()[usize::from(id.0)];
        let [green, frost] = [20., -20.].map(|temperature| {
            let sample = TintSample::builder()
                .mean_temperature(10.)
                .rainfall(0.5)
                .season(Default::default())
                .seasonal_temperature(temperature)
                .build();
            let tint = PackedTint::sampled(map, sample);
            let grid = Box::new([tint; COLUMN_CELLS]);
            let meshes = ChunkMeshes::of_block(
                BlockId(1),
                &[None, Some(block.clone())],
                &ColumnTints {
                    colors: vec![(id, grid)],
                },
            );
            let light = &meshes[RenderLayer::Foliage].light;
            light.iter().map(|light| u32::from(light[2])).sum::<u32>()
        });
        assert!(frost > green * 4 / 3, "{frost} {green}");
    }

    /// Half of the cards cover as much as all of them, and decoration keeps all.
    #[test]
    fn distant_models_keep_their_cover() {
        for (_, def) in Plot::new(&[]).registry.iter() {
            let block = MeshBlock::new(def, |_, _| UvRect::default());
            let share = if def.render == RenderLayer::Foliage {
                2
            } else {
                1
            };
            for model in &block.models {
                let [near, far] = [false, true].map(|far| model.cards(far));
                assert_eq!(
                    far.len(),
                    near.len().div_ceil(share),
                    "{}",
                    def.code
                );
                let [near, far] = [near, far].map(|cards| -> f32 {
                    cards.iter().map(MeshCard::area).sum()
                });
                assert!((far / near - 1.).abs() < 1e-3, "{}", def.code);
            }
        }
    }

    /// Leaves without an open side close the gaps of a crown with dark faces.
    #[test]
    fn enclosed_leaves_form_a_dark_core() {
        let mut plot = Plot::new(&[]);
        let leaves = plot.id("leaves-oak");
        for cell in 0..27 {
            let index =
                LocalIndex::new(7 + cell % 3, 7 + cell / 3 % 3, 7 + cell / 9);
            plot.cells.set(index, leaves);
        }
        let core = &plot.mesh(&Plot::SKY, &[])[RenderLayer::Opaque];
        assert_eq!(core.face_count(), 6);
        assert!(core.tinted && core.light.iter().all(|light| light[2] == 65));
        for corner in core.quads().flatten() {
            assert_eq!((corner - 8.5).abs(), Vec3::splat(0.5));
        }
    }

    /// Nobody knows what surrounds the leaves across a border, so they count as airy.
    #[test]
    fn crowns_close_at_chunk_borders() {
        let mut plot = Plot::new(&[]);
        plot.around = plot.id("leaves-oak");
        plot.cells = ChunkStorage::Uniform(plot.around);
        let meshes = plot.mesh(&Plot::SKY, &[]);
        assert_eq!(meshes[RenderLayer::Foliage].face_count(), 0);
        let border = 6 * CHUNK_SIZE.pow(2) as usize;
        assert_eq!(meshes[RenderLayer::Opaque].face_count(), border);
    }
}
