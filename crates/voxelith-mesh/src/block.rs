//! Atlas tiles and block properties resolved for the mesher.
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockDef, BlockPos, BlockShape, BlockTint, Face, RenderLayer, ShapeBox,
    TextureRef,
};

use crate::mesher::MeshCell;

/// Atlas bounds with the origin at the top left of the image.
#[derive(Clone, Copy, Debug, PartialEq)]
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
        let [u0, v0] = self.min;
        let [u1, v1] = self.max;
        let lerp = |a: f32, b: f32, n: u8| {
            let t = f32::from(n) / 16.;
            a * (1. - t) + b * t
        };
        Self {
            min: [lerp(u0, u1, left), lerp(v0, v1, top)],
            max: [lerp(u0, u1, right), lerp(v0, v1, bottom)],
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
    /// Overrides follow the canonical shape order, including the implicit cube.
    pub parts: Box<[Option<(UvRect, u8)>]>,
    // Keep the local colormap index independent of negotiated block IDs.
    #[builder(default)]
    pub tint: Option<BlockTint>,
}

impl MeshBlock {
    /// Derive the shape-dependent fields together, so the mesher can index them.
    ///
    /// `resolve` places a texture and returns its animation frame count.
    pub fn new(
        def: &BlockDef,
        overlay: Option<MeshOverlay>,
        resolve: impl Fn(&TextureRef) -> (UvRect, u8),
    ) -> Self {
        let faces = def.textures.each_ref().map(&resolve);
        // Definitions without overrides still need one slot per box.
        let parts = (0..def.shape.boxes().len())
            .map(|i| def.part_textures.get(i)?.as_ref().map(&resolve))
            .collect();
        Self::builder()
            .layer(def.render)
            .shape(def.shape.clone())
            // Solid glass must neither darken adjacent faces nor mask light samples.
            .occluder(
                def.solid
                    && def.shape.is_full()
                    && def.render != RenderLayer::Translucent,
            )
            .light_opacity(def.light_opacity)
            .random_rotation(def.random_rotation)
            .overlay(overlay)
            .uvs(faces.map(|face| face.0))
            .frames(faces.map(|face| face.1))
            .parts(parts)
            .tint(def.tint)
            .build()
    }

    /// Read a box override, so a table built by hand cannot crash a worker.
    pub(super) fn part(&self, index: usize) -> Option<(UvRect, u8)> {
        self.parts.get(index).copied().flatten()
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
            RenderLayer::Opaque => true,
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
