//! Climate colors packed for the vertex buffers.
use voxelith_core::{COLUMN_CELLS, Colormap, ColormapId, TintSample};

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

impl From<u32> for PackedTint {
    /// Read a mesh vertex's RGB10 channels for CPU shading, ignoring reserved bits.
    fn from(word: u32) -> Self {
        Self(word & Self::WHITE.0)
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
    /// Give every item the same midpoint climate regardless of its world or season.
    pub fn neutral(colormaps: &[Colormap]) -> Self {
        let sample = TintSample::builder()
            .mean_temperature(7.5)
            .seasonal_temperature(7.5)
            .rainfall(0.5)
            .season(Default::default())
            .build();
        // The local registry's map indices survive block and item ID negotiation.
        let colors = (0..=u16::MAX)
            .zip(colormaps)
            .map(|(id, map)| {
                let tint = PackedTint::from(map.sample_with(sample));
                (ColormapId(id), Box::new([tint; COLUMN_CELLS]))
            })
            .collect();
        Self { colors }
    }

    /// Resolve sparse registry IDs without allocating slots for unused maps.
    pub fn sample(&self, id: ColormapId, cell: usize) -> [f32; 3] {
        self.packed(id, cell).into()
    }

    /// Keep the mesher's RGB10 lookup internal; clients receive packed vertex colors.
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

    /// Check both ends of every grid against the climate midpoint without frost.
    #[test]
    fn neutral_tints_cover_every_colormap() {
        use voxelith_core::{BlockRegistry, Content};
        let registry =
            Content::load(std::path::Path::new(BlockRegistry::BUNDLED_CONTENT))
                .unwrap()
                .blocks;
        let maps = registry.colormaps();
        let tints = ColumnTints::neutral(maps);
        let sample = TintSample::builder()
            .mean_temperature(7.5)
            .seasonal_temperature(7.5)
            .rainfall(0.5)
            .season(Default::default())
            .build();
        assert!(!maps.is_empty());
        assert_eq!(tints.colors.len(), maps.len());
        for (id, map) in (0..).map(ColormapId).zip(maps) {
            let expected = PackedTint::from(map.sample_with(sample));
            assert_eq!(tints.packed(id, 0), expected);
            assert_eq!(tints.packed(id, COLUMN_CELLS - 1), expected);
        }
    }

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
