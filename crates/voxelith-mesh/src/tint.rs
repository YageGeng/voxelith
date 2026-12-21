//! Climate colors packed for the vertex buffers.
use voxelith_core::{COLUMN_CELLS, ColormapId};

/// Linear RGB10 rounds each channel to the nearest 1/1023. The absolute
/// error stays below 0.000489 including f32 rounding.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PackedTint(u32);

impl PackedTint {
    // Missing maps and untinted faces multiply the atlas by white.
    pub const WHITE: Self = Self((1 << 30) - 1);
}

impl From<PackedTint> for u32 {
    /// Upload the same RGB10 word for terrain and dropped item vertices.
    fn from(tint: PackedTint) -> Self {
        tint.0
    }
}

impl From<[f32; 3]> for PackedTint {
    /// Pack normalized linear channels directly to avoid a transfer function per cell.
    #[expect(
        clippy::cast_sign_loss,
        reason = "clamped channels are nonnegative"
    )]
    fn from(rgb: [f32; 3]) -> Self {
        let [r, g, b] = rgb.map(|c| (c.clamp(0., 1.) * 1023.).round() as u32);
        Self(r | g << 10 | b << 20)
    }
}

impl From<PackedTint> for [f32; 3] {
    /// Restore the linear channels independently of face shading.
    fn from(tint: PackedTint) -> Self {
        [0, 10, 20].map(|shift| ((tint.0 >> shift) & 1023) as f32 / 1023.)
    }
}

/// Only maps referenced by this column own a grid. Missing grids preserve shading.
#[derive(Default)]
pub struct ColumnTints {
    pub colors: Vec<(ColormapId, Box<[PackedTint; COLUMN_CELLS]>)>,
}

impl ColumnTints {
    /// Resolve sparse registry IDs without allocating slots for unused maps.
    pub fn sample(&self, id: ColormapId, cell: usize) -> [f32; 3] {
        self.packed(id, cell).into()
    }

    /// Preserve the grid's RGB10 representation all the way to the GPU.
    pub(super) fn packed(&self, id: ColormapId, cell: usize) -> PackedTint {
        self.colors
            .iter()
            .find(|(map, _)| *map == id)
            .and_then(|(_, grid)| grid.get(cell))
            .copied()
            .unwrap_or(PackedTint::WHITE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Exercise endpoints and rounding boundaries independently of the mesh fixture.
    #[test]
    fn packed_tint_error_is_bounded() {
        assert_eq!(size_of::<PackedTint>(), 4);
        for i in 0..=2046 {
            let c = i as f32 / 2046.;
            let rgb = [c, 1. - c, c * 0.25];
            let decoded: [f32; 3] = PackedTint::from(rgb).into();
            for (actual, expected) in decoded.into_iter().zip(rgb) {
                assert!((actual - expected).abs() < 0.000489);
            }
        }
    }
}
