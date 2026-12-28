//! Atlas tiles and block properties resolved for the mesher.
use std::path::Path;

use glam::FloatExt;
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockDef, BlockModel, BlockPos, BlockShape, BlockTint, Face, Facing,
    RenderLayer, ShapeBox, TextureRef, WindMode,
};

use crate::MeshModel;
use crate::mesher::MeshCell;

/// Atlas bounds with the origin at the top left of the image.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct UvRect {
    pub min: [f32; 2],
    pub max: [f32; 2],
}

impl UvRect {
    /// Wrap a cutout panel's outer texels around its one-unit rim.
    pub(super) fn panel(self, face: Face, part: ShapeBox) -> Self {
        let [x0, _, z0] = part.min;
        let [x1, _, z1] = part.max;
        let thin_x = x1 - x0 == 1;
        let thin_z = z1 - z0 == 1;
        if thin_x == thin_z {
            return self.projected(face, part);
        }
        // The front and back show the whole sprite. Sampling the middle of
        // the sprite on the rim would leave disconnected opaque bars.
        let [u, v] = self.min;
        let [s, t] = self.max;
        let du = (s - u) / 16.;
        let dv = (t - v) / 16.;
        match face {
            Face::Up => Self {
                min: self.min,
                max: [s, v + dv],
            },
            Face::Down => Self {
                min: [u, t - dv],
                max: self.max,
            },
            Face::West if thin_z => Self {
                min: self.min,
                max: [u + du, t],
            },
            Face::East if thin_z => Self {
                min: [s - du, v],
                max: self.max,
            },
            Face::North if thin_x => Self {
                min: [s - du, v],
                max: self.max,
            },
            Face::South if thin_x => Self {
                min: self.min,
                max: [u + du, t],
            },
            _ => self,
        }
    }

    /// Crop a face in its original orientation without sampling the slot gutter.
    pub(super) fn projected(self, face: Face, part: ShapeBox) -> Self {
        let [x0, y0, z0] = part.min;
        let [x1, y1, z1] = part.max;
        // U follows the quad's right vector and V points down the image.
        let [left, right, top, bottom] = match face {
            Face::Up => [x0, x1, z0, z1],
            Face::Down => [x0, x1, 16 - z1, 16 - z0],
            Face::North => [16 - x1, 16 - x0, 16 - y1, 16 - y0],
            Face::South => [x0, x1, 16 - y1, 16 - y0],
            Face::East => [16 - z1, 16 - z0, 16 - y1, 16 - y0],
            Face::West => [z0, z1, 16 - y1, 16 - y0],
        };
        self.crop([left, top, right, bottom].map(|n| f32::from(n) / 16.))
    }

    /// Cut out a part by the fractions of its left, top, right and bottom edge.
    pub(super) fn crop(self, [left, top, right, bottom]: [f32; 4]) -> Self {
        let [u0, v0] = self.min;
        let [u1, v1] = self.max;
        Self {
            min: [u0.lerp(u1, left), v0.lerp(v1, top)],
            max: [u0.lerp(u1, right), v0.lerp(v1, bottom)],
        }
    }
}

/// A separately tinted cutout over selected faces of the base layer.
#[derive(Clone, Copy, Debug)]
pub struct MeshOverlay {
    pub faces: [bool; 6],
    pub uv: UvRect,
    pub tint: bool,
}

/// What one box of a shape shows.
#[derive(Clone, Copy, Debug, Default)]
pub struct MeshPart {
    /// The tile and the frame count in place of those of the block.
    pub tile: Option<(UvRect, u8)>,
    /// How far the box was turned, which the artwork on its ends has to follow.
    pub facing: Facing,
}

impl From<Option<(UvRect, u8)>> for MeshPart {
    /// Keep the direction of the pack for a box with or without its own tile.
    fn from(tile: Option<(UvRect, u8)>) -> Self {
        Self {
            tile,
            facing: Facing::North,
        }
    }
}

impl MeshPart {
    /// Count the quarter turns by which the corners of a tile move around a face.
    pub(super) fn turns(self, face: Face) -> usize {
        match face {
            Face::Up => self.facing as usize,
            // Seen from below, the same turn goes the other way round.
            Face::Down => self.facing.inverse() as usize,
            _ => 0,
        }
    }

    /// Find the box that the artwork on a face was made for.
    ///
    /// On the sides, a turned box already shows the same part of its tile.
    pub(super) fn drawn(self, face: Face, part: ShapeBox) -> ShapeBox {
        if matches!(face, Face::Up | Face::Down) {
            part.turned(self.facing.inverse())
        } else {
            part
        }
    }
}

/// One negotiated ID resolves both visibility and all six atlas tiles.
///
/// Prefer [`MeshBlock::new`], which keeps `parts` in step with `shape`.
#[derive(Clone, Debug, TypedBuilder)]
pub struct MeshBlock {
    pub layer: RenderLayer,
    // The canonical shape is the sole source of full-cube coverage.
    pub shape: BlockShape,
    // AO and smooth lighting share this flag, independently of attenuation.
    pub occluder: bool,
    pub light_opacity: u8,
    pub random_rotation: bool,
    #[builder(default)]
    pub overlay: Option<MeshOverlay>,
    pub uvs: [UvRect; 6],
    /// A zero count leaves the face at its static atlas coordinates.
    pub frames: [u8; 6],
    /// Follow the canonical shape order, including the implicit cube.
    pub parts: Box<[MeshPart]>,
    // Keep the local colormap index independent of negotiated block IDs.
    #[builder(default)]
    pub tint: Option<BlockTint>,
    /// Cards that form a plant or leaves, or decorate the faces of another block.
    #[builder(default)]
    pub models: Box<[MeshModel]>,
    /// The topmost link of a stem in place of `models`, one for one.
    #[builder(default)]
    pub tips: Box<[MeshModel]>,
    /// The `models` of a plant for pots gathered into bunches, one for one.
    #[builder(default)]
    pub bunches: Box<[MeshModel]>,
    /// Whether the pack or the neighbours settle where the models point.
    #[builder(default)]
    pub fixed: bool,
    /// Links of a chain, which must keep their exact length.
    #[builder(default)]
    pub links: bool,
    /// How the wind or the current moves the cards of a plant or of leaves.
    #[builder(default)]
    pub wind: WindMode,
    /// The height in pixels at which a plant stands inside this pot.
    #[builder(default)]
    pub soil: Option<u8>,
}

impl MeshBlock {
    /// Derive the shape-dependent fields together, so the mesher can index them.
    ///
    /// `tile` finds a texture in the atlas that belongs to a layer.
    pub fn new(
        def: &BlockDef,
        tile: impl Fn(RenderLayer, &Path) -> UvRect,
    ) -> Self {
        let face = |texture: &TextureRef| {
            (tile(def.art.render, texture.path()), texture.frames())
        };
        // Plants have no faces and therefore no textures besides their models'.
        let faces = if def.shape.is_plant() {
            [(UvRect::default(), 0); 6]
        } else {
            def.art.textures.each_ref().map(face)
        };
        // Definitions without overrides still need one slot per box.
        let parts = (0..def.shape.boxes().len())
            .map(|i| MeshPart {
                tile: def
                    .art
                    .part_textures
                    .get(i)
                    .and_then(|texture| texture.as_ref().map(face)),
                facing: def
                    .art
                    .part_facings
                    .get(i)
                    .copied()
                    .unwrap_or_default(),
            })
            .collect();
        // Overlays and cards have holes, whatever layer shows the faces.
        let overlay = def.art.overlay.as_ref().map(|overlay| MeshOverlay {
            faces: overlay.faces,
            uv: tile(RenderLayer::Cutout, &overlay.texture),
            tint: overlay.tint,
        });
        let cards = |models: &[BlockModel], bunch| -> Box<[_]> {
            let tile = |texture: &Path| tile(RenderLayer::Foliage, texture);
            models
                .iter()
                .map(|model| MeshModel::new(model, def, tile, bunch))
                .collect()
        };
        let plant = def.plant.as_ref();
        let bunches = if def.is_potted() {
            &def.art.models[..]
        } else {
            &[]
        };
        let tips = plant.map_or(&[][..], |plant| &plant.tips);
        let looks = def.state.as_ref().map_or(&[][..], |state| &state.looks);
        Self::builder()
            .layer(def.art.render)
            .shape(def.shape.clone())
            // Solid glass must neither darken adjacent faces nor mask light samples.
            .occluder(
                def.solid
                    && def.shape.is_full()
                    && def.art.render != RenderLayer::Translucent,
            )
            .light_opacity(def.light_opacity)
            .random_rotation(def.art.random_rotation)
            .overlay(overlay)
            .uvs(faces.map(|face| face.0))
            .frames(faces.map(|face| face.1))
            .parts(parts)
            .tint(def.art.tint)
            .models(cards(&def.art.models, false))
            .tips(cards(tips, false))
            .bunches(cards(bunches, true))
            .fixed(!looks.is_empty())
            .links(def.hangs() || !tips.is_empty())
            .wind(def.art.wind)
            .soil(def.soil())
            .build()
    }

    /// Nothing shows inside a mass of full blocks, unless they have gaps themselves.
    pub(super) fn is_dense(&self) -> bool {
        self.shape.is_full()
            && !matches!(self.layer, RenderLayer::Cutout | RenderLayer::Foliage)
    }

    /// Tell whether this block covers all of its neighbours and shows nothing itself while
    /// others cover it.
    pub fn is_solid(&self) -> bool {
        self.layer == RenderLayer::Opaque
            && self.shape.is_full()
            // Cards on a face stay in the mesh even behind another block.
            && self.models.is_empty()
    }

    /// Leaves fill their cell like a cube, but show cards instead of faces.
    pub(super) fn is_leaves(&self) -> bool {
        self.layer == RenderLayer::Foliage && self.shape.is_full()
    }

    /// Read the look of a box, so a table built by hand cannot crash a worker.
    pub(super) fn part(&self, index: usize) -> MeshPart {
        self.parts.get(index).copied().unwrap_or_default()
    }

    /// Decide whether this neighbour covers the shared boundary of a cell.
    pub(super) fn hides(
        &self,
        cell: &MeshCell<'_>,
        face: Face,
        same_id: bool,
        covered_above: impl FnOnce() -> bool,
    ) -> bool {
        if (cell.lowered && face == Face::Up) || !self.shape.is_full() {
            return false;
        }
        match self.layer {
            RenderLayer::Opaque | RenderLayer::Foliage => true,
            RenderLayer::Translucent => same_id,
            // Only horizontal fluid faces have a padded diagonal above the neighbour.
            RenderLayer::Fluid => {
                cell.block.layer == RenderLayer::Fluid
                    && (cell.lowered
                        || matches!(face, Face::Up | Face::Down)
                        || covered_above())
            },
            RenderLayer::Cutout => false,
        }
    }

    /// Select a stable quarter turn without repeating the pattern at chunk seams.
    pub(super) fn rotation(&self, world: BlockPos) -> usize {
        if !self.random_rotation {
            return 0;
        }
        // Mix all axes before taking the high two bits, including negative positions.
        let [x, y, z] = world.0.as_uvec3().to_array();
        let hash = x.wrapping_mul(0x8da6_b343)
            ^ y.wrapping_mul(0xd816_3841)
            ^ z.wrapping_mul(0xcb1a_b31f);
        ((hash ^ (hash >> 16)).wrapping_mul(0x7feb_352d) >> 30) as usize
    }
}
