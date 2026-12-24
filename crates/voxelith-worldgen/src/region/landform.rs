use std::{borrow::Cow, collections::HashMap};

use glam::{DVec2, IVec2};
use typed_builder::TypedBuilder;

use super::{Grid, RegionFields};
use crate::{Landform, WorldSeed};

/// Each padded pixel owns exactly one count per form in a single allocation.
pub(super) struct LandformMap {
    counts: Vec<u8>,
    stride: usize,
}

impl LandformMap {
    const RADIUS: usize = 3;
    const DIAMETER: usize = Self::RADIUS * 2 + 1;
    const AREA: usize = Self::DIAMETER * Self::DIAMETER;

    /// Count the complete box footprint without allocating per-pixel histograms.
    #[expect(
        clippy::indexing_slicing,
        reason = "the padded input covers every window and every selected form is in the pack"
    )]
    pub(super) fn build(
        fields: &RegionFields,
        forms: &[Landform],
        origin: IVec2,
    ) -> Self {
        const SIDE: usize = Grid::<usize, 16>::SIDE;
        let stride = forms.len();
        let mut choices = HashMap::new();
        let raw = Grid::<usize, 16>::sample(origin, Self::RADIUS as i32, |p| {
            let cell = fields.landform_cell(p);
            *choices
                .entry(cell)
                .or_insert_with(|| fields.choose_landform(cell, forms))
        });
        let width = SIDE + 2 * Self::RADIUS;
        let mut counts = vec![0u8; SIDE * SIDE * stride];
        for (i, bins) in counts.chunks_exact_mut(stride).enumerate() {
            let offset = i / SIDE * width + i % SIDE;
            for row in 0..Self::DIAMETER {
                let start = offset + row * width;
                for &index in &raw[start..start + Self::DIAMETER] {
                    bins[index] += 1;
                }
            }
        }
        Self { counts, stride }
    }

    /// Interpolate counts before normalizing to preserve the original rounding.
    pub(super) fn weights(
        &self,
        local: IVec2,
    ) -> impl Iterator<Item = f32> + Clone {
        let corners = Grid::<usize, 16>::indices(local).map(|(i, w)| {
            let start = i * self.stride;
            (
                self.counts
                    .get(start..start + self.stride)
                    .expect("padded count grid"),
                w,
            )
        });
        let [(a, wa), (b, wb), (c, wc), (d, wd)] = corners;
        a.iter()
            .zip(b)
            .zip(c)
            .zip(d)
            .map(move |(((&a, &b), &c), &d)| {
                (f32::from(a) * wa
                    + f32::from(b) * wb
                    + f32::from(c) * wc
                    + f32::from(d) * wd)
                    / Self::AREA as f32
            })
    }
}

impl RegionFields {
    const LANDFORM_CELL: i32 = 256;

    /// Find the nearest jittered site after warping away the square lattice.
    fn landform_cell(&self, p: IVec2) -> IVec2 {
        let size = f64::from(Self::LANDFORM_CELL);
        let q = Self::warp(p, &self.landform, size, size / 2.) / size;
        let centre = q.floor().as_ivec2();
        let mut nearest = centre;
        let mut distance = f64::INFINITY;
        for dz in -1..=1 {
            for dx in -1..=1 {
                let cell = centre + IVec2::new(dx, dz);
                // Keeping sites in [0.2,0.8] bounds the local distance by
                // sqrt(2)*0.8 < 1.2, the closest any site outside 3x3 can be.
                let offset = WorldSeed::SITE.map(|channel| {
                    0.2 + 0.6
                        * self.seed.unit(
                            cell.x.into(),
                            0,
                            cell.y.into(),
                            channel,
                        )
                });
                let d = q.distance_squared(
                    cell.as_dvec2() + DVec2::from_array(offset),
                );
                if d < distance {
                    nearest = cell;
                    distance = d;
                }
            }
        }
        nearest
    }

    /// Weight only forms allowed by the climate at the unwarped cell center.
    fn choose_landform(&self, cell: IVec2, forms: &[Landform]) -> usize {
        let center =
            cell * Self::LANDFORM_CELL + IVec2::splat(Self::LANDFORM_CELL / 2);
        let [temp, rain, _] = self.climate_pixel(center);
        let choices = forms
            .iter()
            .enumerate()
            .filter(|(_, form)| form.climate.contains(temp, rain))
            .map(|(i, form)| (i, form.weight));
        let draw = self.seed.unit(
            cell.x.into(),
            0,
            cell.y.into(),
            WorldSeed::LANDFORM,
        );
        // A pack may leave an entire climate uncovered.
        WorldSeed::weighted_pick(draw, choices).unwrap_or(0)
    }
}

/// A density profile whose breakpoints preserve each contributing curve.
#[derive(Clone, Debug, PartialEq, TypedBuilder)]
pub(crate) struct BlendedLandform<'a> {
    // Preserve the strongest contributor without quantizing the density blend.
    pub dominant: u8,
    pub octaves: [f32; Landform::OCTAVES],
    pub thresholds: [f32; Landform::OCTAVES],
    pub keys: Cow<'a, [(f32, f32)]>,
}

impl<'a> BlendedLandform<'a> {
    // Separately normalized map weights can sum to just under one in f32,
    // even when every contributing curve is solid across the same span.
    const SOLID_THRESHOLD: f32 = 1.0 - 1e-6;

    /// Sum amplitudes, dead zones and curve values at the union of active keys.
    pub(super) fn blend(
        forms: &'a [Landform],
        weights: impl Iterator<Item = f32> + Clone,
    ) -> Self {
        // Enumerate before filtering to keep the same indices as landforms.json.
        let active = forms
            .iter()
            .enumerate()
            .zip(weights)
            .filter(|(_, w)| *w > 0.0);
        let mut result = Self::builder()
            .dominant(0)
            .octaves([0.0; Landform::OCTAVES])
            .thresholds([0.0; Landform::OCTAVES])
            .keys(Cow::Owned(Vec::new()))
            .build();
        let mut largest = 0.0;
        for ((index, form), weight) in active.clone() {
            // Strict comparison breaks ties in pack order, including pure cells.
            if weight > largest {
                largest = weight;
                result.dominant = index as u8;
            }
            // Interior columns already have a complete, sorted curve.
            if weight >= 1.0 {
                result.octaves = form.octaves;
                result.thresholds = form.thresholds;
                result.keys = Cow::Borrowed(&form.y_keys);
                return result;
            }
            for (sum, value) in result.octaves.iter_mut().zip(form.octaves) {
                *sum += weight * value;
            }
            for (sum, value) in
                result.thresholds.iter_mut().zip(form.thresholds)
            {
                *sum += weight * value;
            }
            result
                .keys
                .to_mut()
                .extend(form.y_keys.iter().map(|&(y, _)| (y, 0.0)));
        }
        // The pack validates strictly increasing finite coordinates per curve.
        result
            .keys
            .to_mut()
            .sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        result.keys.to_mut().dedup_by_key(|k| k.0);
        for ((_, form), weight) in active {
            let mut cursor = 0;
            for (y, value) in result.keys.to_mut() {
                *value +=
                    weight * Self::interpolate(&form.y_keys, *y, &mut cursor);
            }
        }
        result
    }

    /// Stop at the last solid key before the first descending segment.
    pub(crate) fn floor(&self) -> f32 {
        self.keys
            .iter()
            .take_while(|&&(_, k)| k >= Self::SOLID_THRESHOLD)
            .last()
            .map_or(0., |&(h, _)| h)
    }

    /// Return the first zero key after the final nonzero segment. A nonzero
    /// endpoint extends above the world even under positive ocean displacement.
    pub(crate) fn ceiling(&self) -> f32 {
        match self.keys.iter().rposition(|&(_, k)| k > 0.) {
            None => 0.,
            Some(i) => self.keys.get(i + 1).map_or(f32::INFINITY, |&(h, _)| h),
        }
    }

    /// Evaluate the mixed curve, extending its endpoints beyond the world height.
    pub fn key(&self, rel_y: f32, cursor: &mut usize) -> f32 {
        Self::interpolate(&self.keys, rel_y, cursor)
    }

    /// Follow the linear segments of a curve, which stays constant beyond both ends.
    ///
    /// Source curves, their weighted union and the way down to the sea share this.
    pub(crate) fn interpolate(
        keys: &[(f32, f32)],
        y: f32,
        cursor: &mut usize,
    ) -> f32 {
        // Both blend construction and density scans visit heights in ascending order.
        while keys.get(*cursor).is_some_and(|&(height, _)| height < y) {
            *cursor += 1;
        }
        let (below, above) = keys.split_at(*cursor);
        match (below.last(), above.first()) {
            (Some(&(x0, v0)), Some(&(x1, v1))) => {
                v0 + (v1 - v0) * ((y - x0) / (x1 - x0))
            },
            (Some(&(_, v)), _) | (_, Some(&(_, v))) => v,
            _ => 0.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A shared solid span survives rounding when each count is normalized separately.
    #[test]
    fn floor_survives_blend_rounding() {
        let forms = ["a", "b", "c"].map(|code| {
            Landform::builder()
                .code(code.into())
                .weight(1.0)
                .octaves([1.0; Landform::OCTAVES])
                .thresholds([0.0; Landform::OCTAVES])
                .y_keys(vec![(0.0, 1.0), (0.25, 1.0), (1.0, 0.0)])
                .build()
        });
        let weights = [2., 39., 8.].map(|c| c / 49.);
        let mixed = BlendedLandform::blend(&forms, weights.into_iter());
        assert_eq!(mixed.floor(), 0.25);
    }

    /// Preserve distinct breakpoints, linear segments and constant endpoints.
    #[test]
    fn blend_uses_union_of_curve_keys() {
        let a = Landform::builder()
            .code("a".into())
            .weight(1.0)
            .octaves([1.0; Landform::OCTAVES])
            .thresholds([0.0; Landform::OCTAVES])
            .y_keys(vec![(0.0, 1.0), (0.25, 1.0), (1.0, 0.0)])
            .build();
        let mut b = a.clone();
        b.y_keys = vec![(0.0, 1.0), (0.75, 0.0), (1.0, 0.0)];
        b.octaves = [0.5; Landform::OCTAVES];
        b.thresholds = [0.25; Landform::OCTAVES];
        let forms = [a, b];
        // The fast path must retain the pack index after filtering zero weights.
        let second = BlendedLandform::blend(&forms, [0., 1.].into_iter());
        assert_eq!(second.dominant, 1);
        let tied = BlendedLandform::blend(&forms, [0.5, 0.5].into_iter());
        assert_eq!(tied.dominant, 0);
        let pure = BlendedLandform::blend(&forms, [1., 0.].into_iter());
        assert!(matches!(pure.keys, Cow::Borrowed(_)));
        let mixed = BlendedLandform::blend(&forms, [0.25, 0.75].into_iter());
        assert_eq!(mixed.dominant, 1);
        assert_eq!(mixed.keys.len(), 4);
        assert!((mixed.key(-0.1, &mut 0) - 1.0).abs() < 1e-6);
        assert!((mixed.key(0.25, &mut 0) - 0.75).abs() < 1e-6);
        assert!((mixed.key(0.5, &mut 0) - 5.0 / 12.0).abs() < 1e-6);
        assert!((mixed.key(0.75, &mut 0) - 1.0 / 12.0).abs() < 1e-6);
        assert!(mixed.key(1.2, &mut 0).abs() < 1e-6);
        assert!(mixed.octaves.iter().all(|v| (v - 0.625).abs() < 1e-6));
        assert!(mixed.thresholds.iter().all(|v| (v - 0.1875).abs() < 1e-6));
    }
}
