//! Place the cards of plants, leaves and cacti by a hash of their position.
use std::{f32::consts::TAU, path::Path};

use glam::{IVec3, Vec2, Vec3};
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockDef, BlockId, BlockModel, BlockPos, Face, ModelCard, RenderLayer,
    SplitMix64, WaterUse, WindMode,
};

use crate::mesher::{ChunkMesher, Quad};
use crate::sway::Sway;
use crate::volume::{FaceLight, Volume};
use crate::{MeshBlock, PackedTint, UvRect};

/// One of the interchangeable models of a block with its atlas tiles resolved.
#[derive(Clone, Debug)]
pub struct MeshModel {
    cards: Box<[MeshCard]>,
    /// Every other card, enlarged to cover as much as all of them, and nothing at all
    /// under water. Decoration on land has no such set, because its growth would show.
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
    /// Move every card of a block from its own texture into the atlas.
    ///
    /// The shape of the block tells plants, leaves and decoration apart. Only a plant
    /// for pots also comes as a narrow `bunch`.
    pub(super) fn new(
        model: &BlockModel,
        def: &BlockDef,
        tile: impl Fn(&Path) -> UvRect,
        bunch: bool,
    ) -> Self {
        let cards = model
            .0
            .iter()
            .map(|card| MeshCard::new(card, tile(&card.texture)));
        let cards: Box<[_]> = if bunch {
            cards.map(|card| card.bunched()).collect()
        } else {
            cards.collect()
        };
        let area = |step| -> f32 {
            cards.iter().step_by(step).map(MeshCard::area).sum()
        };
        // Half of the cards must cover as much as all of them.
        let ratio = area(1) / area(2);
        // Plants only grow in width, so that their feet and their tips stay in place.
        // Leaves, the only full blocks with cards, grow in both directions.
        let growth = if def.shape.is_plant() {
            Some(Vec2::new(ratio, 1.))
        } else {
            def.shape.is_full().then(|| Vec2::splat(ratio.sqrt()))
        };
        let distant = if def.water == WaterUse::Needs {
            // A diver sees only haze that far, and others look too flatly into the water.
            Some(Box::default())
        } else {
            growth.map(|growth| {
                let kept = cards.iter().step_by(2);
                kept.map(|card| card.enlarged(growth)).collect()
            })
        };
        let corners = cards.iter().flat_map(|card| card.corners);
        Self {
            height: corners.map(|corner| corner.y).fold(0., f32::max),
            distant,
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
    // Wild flowers root up to 5.2 pixels from the middle of their block, or 9.6 from
    // it in the world, but the soil of a pot ends after 4. In a hand they would also
    // fill a good part of the view.
    /// What remains of the distance between a stem and the middle of its bunch.
    const GATHER: f32 = 0.2;
    /// What remains of the size of a card in a bunch.
    const SHRINK: f32 = 0.6;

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

    /// Pull the card towards the middle of its block and shrink it about its foot.
    ///
    /// Blossoms are cards of their own above the ground and sink with their stems.
    fn bunched(self) -> Self {
        let [a, b, ..] = self.corners;
        let root = (a + b) * 0.5;
        let middle = Vec3::new(0.5, 0., 0.5);
        let foot = middle
            + (root - middle)
                * Vec3::new(Self::GATHER, Self::SHRINK, Self::GATHER);
        Self {
            corners: self
                .corners
                .map(|corner| foot + (corner - root) * Self::SHRINK),
            ..self
        }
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

/// One corner of a card in its chunk.
struct Corner {
    position: Vec3,
    /// The sky, block and open light. The open light is a brightness in percent
    /// before the card's own shade.
    light: [u8; 3],
    /// How the wind or the current moves the corner, as [`Sway`] writes it down.
    sway: u8,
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
    /// Check for another link of a stem inside the water of a cell.
    fn has_link(&self, pos: BlockPos, id: BlockId) -> bool {
        pos.chunk().0 == IVec3::ZERO
            && self
                .input
                .inner
                .is_some_and(|inner| inner.get(&pos.local()) == Some(&id))
    }

    /// Show one model of a plant, which may stand inside an `outer` block.
    ///
    /// In a pot it is a bunch of fixed size in the middle, on top of the soil. An item
    /// shows the same bunch.
    pub(super) fn plant(
        &mut self,
        index: usize,
        pos: BlockPos,
        id: BlockId,
        plant: &MeshBlock,
        outer: Option<&MeshBlock>,
    ) {
        let soil = outer.and_then(|outer| outer.soil);
        // Water shows everything inside, and a pot what stands on its soil. Snow and ice
        // hide the foot of a plant, so only their height matters.
        let cover = outer
            .filter(|outer| {
                outer.layer != RenderLayer::Fluid && outer.soil.is_none()
            })
            .and_then(|outer| {
                outer.shape.boxes().iter().map(|part| part.max[1]).max()
            });
        let cover = f32::from(cover.unwrap_or_default()) / 16.;
        let bunch = (soil.is_some() || self.item) && !plant.bunches.is_empty();
        let models = if bunch { &plant.bunches } else { &plant.models };
        // The lower half shows a tall plant as a whole.
        let Some(model) = models.first() else {
            return;
        };
        self.meshes[RenderLayer::Foliage].varies = true;
        // All models of a plant agree on whether anything of it shows from afar.
        if model.cards(self.input.distant).is_empty() {
            return;
        }
        let world = BlockPos(self.origin.0 + pos.0);
        let variation = Variation::new(plant, world);
        // Links of a chain must keep their length to meet each other.
        let scale = if plant.links || soil.is_some() {
            1.
        } else {
            variation.scale()
        };
        // On land the next link is an ordinary block, even in the chunk above.
        let next = self.volume.ids.get(index + Volume::PLANE);
        let tip = !plant.tips.is_empty()
            && next != Some(&id)
            && !self.has_link(BlockPos(pos.0 + IVec3::Y), id);
        // The current moves a stem as a whole, so count the links below.
        // Beyond the fourth it sways no farther.
        let flows = plant.wind == WindMode::Aquatic && self.is_fluid(index);
        let links = (1..=4)
            .take_while(|&k| {
                flows && self.has_link(BlockPos(pos.0 - IVec3::Y * k), id)
            })
            .count() as f32;
        let Some(model) = variation
            .model(if tip { &plant.tips } else { models })
            .filter(|model| model.height * scale > cover)
        else {
            return;
        };
        // Nothing moves in a hand, nor a plant of the sea on dry land or in ice.
        let still = self.item || plant.wind == WindMode::Aquatic && !flows;
        let sway = if still {
            Sway::STILL
        } else {
            Sway::new(plant.wind, model.height * scale)
        };
        let lift = plant
            .shape
            .fluid_offset(|| self.is_fluid(index - Volume::PLANE));
        let offset = if soil.is_some() {
            Vec3::ZERO
        } else {
            plant.shape.offset(world).as_vec3()
        };
        let ground = f32::from(soil.unwrap_or_default()) / 16.;
        let foot =
            pos.0.as_vec3() + offset + Vec3::new(0.5, lift + ground, 0.5);
        let heading = variation.heading();
        // The upper half of a tall plant stands in the light of the cell above.
        let [below, above] = [index, index + Volume::PLANE]
            .map(|cell| self.volume.cell_light(cell));
        let tint = plant.tint.map(|tint| self.input.tint(tint, pos));
        for card in model.cards(self.input.distant) {
            self.card(card, tint, |corner| {
                let local = (corner - Vec3::new(0.5, 0., 0.5)) * scale;
                let turned = heading.rotate(Vec2::new(local.x, local.z));
                Corner {
                    position: foot + Vec3::new(turned.x, local.y, turned.y),
                    light: if ground + local.y < 1. { below } else { above },
                    sway: sway.at(links + local.y),
                }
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
            self.meshes[RenderLayer::Opaque]
                .push_face(&quad, tile, [0; 4], tint);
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

    /// Turn a model by quarters, unless its block is fixed, and leave out cards on the far side from `outward`.
    ///
    /// `light` returns the sky, block and open light at a point of the block. Leaves in the
    /// world tremble as a whole, and decoration stays on its block.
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
        self.meshes[RenderLayer::Foliage].varies |= model.distant.is_some();
        let turned = |point| {
            if block.fixed {
                point
            } else {
                variation.quarter_turned(point)
            }
        };
        let tint = block.tint.map(|tint| self.input.tint(tint, pos));
        let sway = if self.item {
            Sway::STILL
        } else {
            Sway::new(block.wind, 1.)
        };
        for card in model.cards(self.input.distant) {
            let [low, _, high, _] = card.corners;
            let middle = turned((low + high) * 0.5) - 0.5;
            if middle.dot(outward) < -DEPTH {
                continue;
            }
            self.card(card, tint, |corner| {
                let local = turned(corner);
                Corner {
                    position: pos.0.as_vec3() + local,
                    light: light(local),
                    sway: sway.at(local.y),
                }
            });
        }
    }

    /// Append one card, which its layer shows from both sides.
    #[expect(
        clippy::cast_sign_loss,
        reason = "shades and percentages are nonnegative"
    )]
    fn card(
        &mut self,
        card: &MeshCard,
        tint: Option<PackedTint>,
        place: impl Fn(Vec3) -> Corner,
    ) {
        let [foot, tip] = card.shade;
        let corners = card.corners.map(place);
        let [a, b, c, d] = corners.each_ref().map(|corner| corner.light);
        let dim = |[sky, block, open]: [u8; 3], shade: f32| {
            [sky, block, (f32::from(open) * shade + 0.5) as u8]
        };
        let quad = Quad {
            positions: corners
                .each_ref()
                .map(|corner| corner.position.to_array()),
            light: FaceLight {
                corners: [dim(a, foot), dim(b, foot), dim(c, tip), dim(d, tip)],
                flip: false,
            },
            rotation: 0,
        };
        self.meshes[RenderLayer::Foliage].push_face(
            &quad,
            card.uv,
            corners.map(|corner| corner.sway),
            tint.filter(|_| card.tint),
        );
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeMap, path::Path};

    use glam::Vec3Swizzles;
    use voxelith_core::{
        BlockId, BlockRegistry, CELL_COUNT, CHUNK_SIZE, COLUMN_CELLS, ChunkPos,
        ChunkStorage, Content, LocalIndex, TintSample,
    };
    use voxelith_light::ChunkLight;

    use super::*;
    use crate::{ChunkMeshData, ChunkMeshes, ColumnTints, MeshInput};

    /// Shipped blocks in a chunk that is otherwise empty.
    #[derive(TypedBuilder)]
    struct Plot {
        registry: BlockRegistry,
        #[builder(default = ChunkStorage::Uniform(BlockId::AIR))]
        cells: ChunkStorage,
        /// The only block of all chunks around this one.
        #[builder(default = BlockId::AIR)]
        around: BlockId,
        #[builder(default)]
        distant: bool,
        /// Replaces the height of the soil in every pot.
        #[builder(default)]
        soil: Option<u8>,
    }

    impl Plot {
        /// Negative coordinates must hash like all others.
        const CHUNK: ChunkPos = ChunkPos(IVec3::new(-3, 2, 5));
        const SKY: ChunkLight = ChunkLight::Uniform(ChunkLight::MAX);

        /// Place blocks by their local X and Y in one row of the chunk.
        fn new(placed: &[(u8, u8, &str)]) -> Self {
            let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
            let registry = Content::load(root).unwrap().blocks;
            let mut plot = Self::builder().registry(registry).build();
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
            inner: &[(u8, u8, &str)],
        ) -> ChunkMeshes {
            let tile = UvRect {
                min: [0.; 2],
                max: [1.; 2],
            };
            let blocks: Vec<_> = self
                .registry
                .iter()
                .map(|(id, def)| {
                    let mut block = MeshBlock::new(def, |_, _| tile);
                    block.soil =
                        block.soil.map(|soil| self.soil.unwrap_or(soil));
                    (id != BlockId::AIR).then_some(block)
                })
                .collect();
            let around = ChunkStorage::Uniform(self.around);
            let mut chunks = [Some(&around); MeshInput::SLOTS];
            chunks[MeshInput::CENTER] = Some(&self.cells);
            let mut lights = [Some(&Self::SKY); MeshInput::SLOTS];
            lights[MeshInput::CENTER] = Some(light);
            let inner: BTreeMap<_, _> = inner
                .iter()
                .map(|&(x, y, code)| (LocalIndex::new(x, y, 9), self.id(code)))
                .collect();
            MeshInput::builder()
                .chunks(chunks)
                .light(lights)
                .inner(Some(&inner))
                .distant(self.distant)
                .blocks(&blocks)
                .tints(&ColumnTints::default())
                .build()
                .mesh_at(Self::CHUNK)
        }

        /// Mesh only the cards under a clear sky.
        fn cards(&self, inner: &[(u8, u8, &str)]) -> ChunkMeshData {
            let ChunkMeshes([_, _, foliage, ..]) = self.mesh(&Self::SKY, inner);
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
            let matching = def.art.models.iter().position(|model| {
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
        let models =
            &plot.registry.def(plot.id("reed-lower")).unwrap().art.models;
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
            assert!((60..=100).contains(&light[2]));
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
            // Only a pot or a hand gathers a flower.
            ("snow-layer-2", "flower-poppy", true),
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

    /// The piece in a kiln is covered from the first layer of grass on.
    #[test]
    fn kilns_hide_their_piece() {
        for stage in ["kiln-grass", "kiln-sticks", "kiln-logs", "kiln-lit"] {
            let plot = Plot::new(&[(8, 7, stage)]);
            let empty = plot.mesh(&Plot::SKY, &[]);
            let piece = [(8, 7, "storage-vessel-raw")];
            let full = plot.mesh(&Plot::SKY, &piece);
            assert!(empty[RenderLayer::Opaque].face_count() > 0);
            for (full, empty) in full.0.iter().zip(&empty.0) {
                assert_eq!(full, empty, "{stage}");
            }
        }
    }

    /// A plant in a pot is a narrow bunch, rooted in the soil and not hidden by the rim.
    #[test]
    fn potted_plants_stand_on_their_soil() {
        const PLANTS: [&str; 7] = [
            "fern",
            "flower-cornflower",
            "flower-daisy",
            "flower-dandelion",
            "flower-heather",
            "flower-orchid",
            "flower-poppy",
        ];
        for (x, code) in (0..32).zip(PLANTS.into_iter().cycle()) {
            let plot = Plot::new(&[(x, 7, "flowerpot")]);
            let def = plot.registry.def(plot.id(code)).unwrap();
            let quads: Vec<_> = plot.cards(&[(x, 7, code)]).quads().collect();
            let soil = Vec3::new(f32::from(x) + 0.5, 7.375, 9.5);
            // Only a turn about the middle of the pot separates it from one gathered model.
            let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
            let shown = def.art.models.iter().any(|model| {
                model.0.len() == quads.len()
                    && model.0.iter().zip(&quads).all(|(card, placed)| {
                        let [a, b, _, d] = card.corners;
                        let [p, q, _, s] = *placed;
                        let wild = (a + b) * 0.5 - Vec3::new(0.5, 0., 0.5);
                        let root = (p + q) * 0.5 - soil;
                        near(root.xz().length(), 0.2 * wild.xz().length())
                            && near(root.y, 0.6 * wild.y)
                            && near((q - p).length(), 0.6 * (b - a).length())
                            && near((s - p).length(), 0.6 * (d - a).length())
                    })
            });
            assert!(shown, "{code} at {x}");
            // A block on top of the pot never cuts it.
            assert!(quads.iter().flatten().all(|corner| corner.y < 8.));
            let roots = quads.iter().map(|[a, b, ..]| (a + b) * 0.5 - soil);
            // Blossoms float above their stems, and everything else grows from the soil.
            let stems: Vec<_> = roots.filter(|root| root.y < 0.1).collect();
            assert!(stems.len() > 4, "{code}");
            for root in stems {
                assert!(root.y.abs() < 1e-3, "{code}: {root}");
                assert!(root.xz().length() <= 4. / 16., "{code}: {root}");
            }
            // The pot looks the same with and without it.
            let empty = plot.mesh(&Plot::SKY, &[]);
            let full = plot.mesh(&Plot::SKY, &[(x, 7, code)]);
            assert_eq!(full[RenderLayer::Opaque], empty[RenderLayer::Opaque]);
            assert_eq!(empty[RenderLayer::Foliage].face_count(), 0);
        }
    }

    /// Snow hides what is lower, but a pot is open however low its plant is.
    #[test]
    fn pots_never_hide_a_low_plant() {
        for (outer, visible) in [("flowerpot", true), ("snow-layer-3", false)] {
            let plot = Plot::new(&[(8, 7, outer)]);
            let lichen = plot.cards(&[(8, 7, "lichen")]);
            assert_eq!(lichen.face_count() > 0, visible, "{outer}");
        }
    }

    /// Flowers that reach out of their cell do so into the light of the one above.
    #[test]
    fn potted_plants_light_what_sticks_out() {
        // Only the layer of the pot itself is dark.
        let mut levels = Box::new([ChunkLight::MAX; CELL_COUNT]);
        for (index, level) in (0..).zip(levels.iter_mut()) {
            if LocalIndex(index).xyz().1 == 7 {
                *level = 0;
            }
        }
        let light = ChunkLight::Dense(levels);
        let mut plot = Plot::new(&[(8, 7, "flowerpot")]);
        // No shipped plant is that tall in the shipped pot.
        plot.soil = Some(12);
        let mesh = plot.mesh(&light, &[(8, 7, "flower-poppy")]);
        let foliage = &mesh[RenderLayer::Foliage];
        let mut bright = 0;
        for (corner, light) in foliage.positions.iter().zip(&foliage.light) {
            assert_eq!(light[0] > 0, corner[1] >= 8., "{corner:?}");
            bright += usize::from(light[0] > 0);
        }
        assert!((1..foliage.positions.len()).contains(&bright));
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

    /// Water shows a whole plant, ice only what rises above it.
    #[test]
    fn plants_rise_from_water_and_ice() {
        for (code, above_ice) in [("reed-lower", true), ("grass-short", false)]
        {
            let dry = Plot::new(&[(8, 7, code)]).cards(&[]);
            assert!(dry.face_count() > 0);
            let inside =
                |outer| Plot::new(&[(8, 7, outer)]).cards(&[(8, 7, code)]);
            assert_eq!(inside("water-fresh").positions, dry.positions);
            let frozen = inside("lake-ice").face_count();
            assert_eq!(frozen > 0, above_ice, "{code}");
        }
    }

    /// The surface of the water does not notice what stands in it.
    #[test]
    fn slabs_leave_the_water_whole() {
        // The last cell touches another chunk, which must not need to know either.
        for x in [8, 31] {
            let mut plot = Plot::new(&[]);
            plot.around = plot.id("water-fresh");
            plot.cells = ChunkStorage::Uniform(plot.around);
            for y in 8..32 {
                for z in 0..32 {
                    for x in 0..32 {
                        plot.cells.set(LocalIndex::new(x, y, z), BlockId::AIR);
                    }
                }
            }
            let empty = plot.mesh(&Plot::SKY, &[]);
            let full = plot.mesh(&Plot::SKY, &[(x, 7, "slab-planks")]);
            assert_eq!(empty[RenderLayer::Fluid], full[RenderLayer::Fluid]);
            assert_eq!(empty[RenderLayer::Opaque].face_count(), 0);
            let slab = &full[RenderLayer::Opaque];
            assert_eq!(slab.face_count(), 6);
            // No side shares a plane with the water, or they would flicker.
            for quad in slab.quads() {
                let [a, _, c, _] = quad;
                let flat = (c - a).abs().min_position();
                let plane = a[flat];
                assert!((plane - plane.round()).abs() > 1. / 2048., "{plane}");
            }
        }
        // On the ground the neighbour hides the side of the slab as usual.
        let plot = Plot::new(&[(8, 7, "water-fresh"), (9, 7, "granite")]);
        let slab = plot.mesh(&Plot::SKY, &[(8, 7, "slab-planks")]);
        let alone = plot.mesh(&Plot::SKY, &[]);
        assert_eq!(
            slab[RenderLayer::Opaque].face_count(),
            alone[RenderLayer::Opaque].face_count() + 5
        );
    }

    /// Only the last link of a stem shows its tip, and the joints move together.
    #[test]
    fn stems_end_in_a_tip_and_sway_as_one() {
        let mut plot = Plot::new(&[]);
        plot.cells = ChunkStorage::Uniform(plot.id("water-fresh"));
        let stem = |height: u8| -> Vec<_> {
            (7..7 + height).map(|y| (8, y, "milfoil")).collect()
        };
        let def = plot.registry.def(plot.id("milfoil")).unwrap();
        let world = Plot::CHUNK.block(LocalIndex::new(8, 7, 9));
        let block = MeshBlock::new(def, |_, _| UvRect::default());
        let variation = Variation::new(&block, world);
        let count =
            |models: &[MeshModel]| variation.model(models).unwrap().cards.len();
        let (link, tip) = (count(&block.models), count(&block.tips));
        for height in 1..=3 {
            let cards = plot.cards(&stem(height));
            assert_eq!(
                cards.face_count(),
                usize::from(height - 1) * link + tip,
                "{height}"
            );
            for (corner, light) in cards.positions.iter().zip(&cards.light) {
                let steps = (2. * (corner[1] - 7.)).round().min(7.);
                assert_eq!(light[3] & !Sway::STEPS, Sway::CURRENT);
                let shown = f32::from(light[3] & Sway::STEPS);
                assert_eq!(shown, steps, "{corner:?}");
            }
        }
        // Without a root in this chunk the stem starts at its lowest link.
        let floating = plot.cards(&[(8, 0, "milfoil")]);
        let steps = floating.light.iter().map(|light| light[3] & Sway::STEPS);
        assert_eq!(steps.min(), Some(0));
        // On land the links are ordinary blocks, and the chunk above has the next one.
        let mut land = Plot::new(&[(8, 30, "milfoil"), (8, 31, "milfoil")]);
        assert_eq!(land.cards(&[]).face_count(), link + tip);
        land.around = land.id("milfoil");
        assert_eq!(land.cards(&[]).face_count(), 2 * link);
        // Hard corals resist the current, and without water no other coral moves. Reeds
        // follow the wind in either place.
        for (code, moves) in [("coral-fan-red", true), ("coral-table", false)] {
            let wet = Plot::new(&[(8, 7, "water-salt")]).cards(&[(8, 7, code)]);
            let dry = Plot::new(&[(8, 7, code)]).cards(&[]);
            for (cards, expected) in [(wet, moves), (dry, false)] {
                assert!(cards.face_count() > 0);
                let sways = cards.light.iter().any(|light| light[3] > 0);
                assert_eq!(sways, expected, "{code}");
            }
        }
    }

    /// Each block moves as its file says: from the root, on the spot, or not at all.
    #[test]
    fn wind_moves_plants_and_crowns() {
        for (code, least, most) in [
            ("grass-medium", 0, 5),
            ("crop-grain-6", 0, 5),
            ("reed-lower", 0, 7),
            ("shrub-dwarf", 0, 2),
            ("leaves-oak", 0b01_111, 0b01_111),
            ("vine", 0b01_111, 0b01_111),
            ("lichen", 0, 0),
            ("cactus", 0, 0),
        ] {
            let plot = Plot::new(&[(8, 7, code)]);
            let cards = plot.cards(&[]);
            let motions = cards.light.iter().map(|light| light[3]);
            let ends = (motions.clone().min(), motions.max());
            assert_eq!(ends, (Some(least), Some(most)), "{code}");
            // Whoever picks one holds it still.
            let tile = |_: RenderLayer, _: &Path| UvRect::default();
            let def = plot.registry.def(plot.id(code)).unwrap();
            let block = MeshBlock::new(def, tile);
            let item = ChunkMeshes::of_block(
                BlockId(1),
                &[None, Some(block)],
                &ColumnTints::default(),
            );
            let light = &item[RenderLayer::Foliage].light;
            assert!(light.iter().all(|light| light[3] == 0), "{code}");
        }
    }

    /// From afar the water hides its plants, but the chunk still knows about them.
    #[test]
    fn distant_water_hides_its_plants() {
        for (plant, below, above) in [
            ("milfoil", true, false),
            ("eelgrass", true, false),
            ("coral-table", true, false),
            // The cards on the sides of a rock go as well, but the rock stays.
            ("reef-pedestal", true, false),
            ("reed-lower", true, true),
            ("granite", false, false),
        ] {
            let mut plot = Plot::new(&[(8, 7, "water-salt")]);
            let inner = [(8, 7, plant)];
            let faces = [false, true].map(|distant| {
                plot.distant = distant;
                let meshes = plot.mesh(&Plot::SKY, &inner);
                let shown = meshes[RenderLayer::Foliage].face_count() > 0;
                let expected = if distant { above } else { below };
                assert_eq!(shown, expected, "{plant}, {distant}");
                assert_eq!(meshes.varies(), below, "{plant}, {distant}");
                meshes[RenderLayer::Opaque].face_count()
            });
            assert_eq!(faces[0], faces[1], "{plant}");
            assert_eq!(faces[0] > 0, !below || plant == "reef-pedestal");
        }
        // A pad floats on the surface and stays, like everything on land.
        for code in ["lily-pad", "grass-tall", "leaves-oak"] {
            let mut plot = Plot::new(&[(8, 7, code)]);
            plot.distant = true;
            let meshes = plot.mesh(&Plot::SKY, &[]);
            assert!(meshes[RenderLayer::Foliage].face_count() > 0, "{code}");
            assert!(meshes.varies(), "{code}");
        }
        // The spines of a cactus never change, so its chunk need not be built again.
        let mut plot = Plot::new(&[(8, 7, "cactus")]);
        let near = plot.mesh(&Plot::SKY, &[]);
        plot.distant = true;
        let far = plot.mesh(&Plot::SKY, &[]);
        assert!(near[RenderLayer::Foliage].face_count() > 0);
        assert_eq!(near[RenderLayer::Foliage], far[RenderLayer::Foliage]);
        assert!(!near.varies() && !far.varies());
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
        let id = def.art.tint.unwrap().colormap;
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
            let share = if def.art.render == RenderLayer::Foliage {
                2
            } else {
                1
            };
            for model in block.models.iter().chain(&block.tips) {
                let [near, far] = [false, true].map(|far| model.cards(far));
                if def.water == WaterUse::Needs {
                    assert!(far.is_empty(), "{}", def.code);
                    continue;
                }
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
