//! Give flat pictures a body, because players turn items in their hands.
use glam::{IVec2, UVec2, Vec2, Vec3};

use crate::{ChunkMeshData, PackedTint, UvRect};

impl From<UvRect> for ChunkMeshData {
    /// Show one picture upright in the middle of a cell, with its front to the south.
    fn from(tile: UvRect) -> Self {
        let ([u, v], [s, t]) = (tile.min, tile.max);
        Self::builder()
            .positions(vec![
                [0., 0., 0.5],
                [1., 0., 0.5],
                [1., 1., 0.5],
                [0., 1., 0.5],
            ])
            .uvs(vec![[u, t], [s, t], [s, v], [u, v]])
            .colors(vec![PackedTint::WHITE; 4])
            // Open sky and full brightness, like an isolated model.
            .light(vec![[60, 0, 100, 0]; 4])
            .indices(vec![0, 1, 2, 0, 2, 3])
            .build()
    }
}

impl ChunkMeshData {
    /// The depth of a picture in blocks, two texels of a block's texture.
    const DEPTH: f32 = 1. / 16.;

    /// Turn every picture into a slab, whose rim repeats the texels at its edges.
    ///
    /// `sheet` is the size of the atlas in texels, and `shows` finds the opaque ones.
    #[expect(
        clippy::cast_sign_loss,
        reason = "a dimmed percentage stays between zero and a hundred"
    )]
    pub fn thickened(
        &self,
        sheet: Vec2,
        shows: impl Fn(UVec2) -> bool,
    ) -> Self {
        let mut data = Self::default();
        let pictures = self
            .positions
            .as_chunks::<4>()
            .0
            .iter()
            .zip(self.uvs.as_chunks::<4>().0)
            .zip(self.light.as_chunks::<4>().0)
            .zip(self.colors.as_chunks::<4>().0);
        for (((corners, &uvs), &light), colors) in pictures {
            let mut push = |corners: [Vec3; 4], uvs: [_; 4], light: [_; 4]| {
                let base = data.positions.len() as u32;
                data.positions.extend(corners.map(<[f32; 3]>::from));
                data.uvs.extend(uvs);
                data.light.extend(light);
                data.colors.extend(colors);
                data.indices.extend([0, 1, 2, 0, 2, 3].map(|i| base + i));
            };
            let [a, b, c, d] = corners.map(Vec3::from);
            let (right, down) = (c - d, a - d);
            let front =
                down.cross(right).normalize_or_zero() * (Self::DEPTH / 2.);
            push([a, b, c, d].map(|p| p + front), uvs, light);
            // The back is the same picture, seen from the other side.
            let [i, j, k, l] = uvs;
            let [foot, other, peak, tip] = light;
            push(
                [b, a, d, c].map(|p| p - front),
                [j, i, l, k],
                [other, foot, tip, peak],
            );

            // Cards are cut out along whole texels, counted from the top left of the sheet.
            let [low, high] = [l, j].map(|uv| (Vec2::from(uv) * sheet).round());
            let [first, end] = [low, high].map(|corner| corner.as_ivec2());
            let shown = |cell: IVec2| {
                cell.cmpge(first).all()
                    && cell.cmplt(end).all()
                    && shows(cell.as_uvec2())
            };
            for out in [IVec2::NEG_Y, IVec2::X, IVec2::Y, IVec2::NEG_X] {
                let outward = out.as_vec2();
                let normal = right * outward.x + down * outward.y;
                // Dim the sides and the underside, as on every other model.
                let dim = 0.8 + 0.2 * normal.normalize_or_zero().y;
                // Walk clockwise around the picture, so that the rim faces outward.
                let along = out.perp();
                let edge = |cell| shown(cell) && !shown(cell + out);
                let cells = (first.y..end.y).flat_map(|y| {
                    (first.x..end.x).map(move |x| IVec2::new(x, y))
                });
                // One quad spans all neighbours on the same line.
                let starts =
                    cells.filter(|&cell| edge(cell) && !edge(cell - along));
                for start in starts {
                    let mut stop = start;
                    while edge(stop + along) {
                        stop += along;
                    }
                    let half = along.as_vec2() / 2.;
                    let ends = [(start, -half), (stop, half)];
                    let [(p, u, m), (q, v, n)] = ends.map(|(cell, to)| {
                        // The rim takes its colours from the middle of the outermost texels.
                        let texel = cell.as_vec2() + 0.5 + to;
                        let part = (texel + outward / 2. - low) / (high - low);
                        let [sky, block, shade, motion] = foot;
                        let shade = f32::from(shade) * part.y
                            + f32::from(tip[2]) * (1. - part.y);
                        (
                            d + right * part.x + down * part.y,
                            (texel / sheet).to_array(),
                            [sky, block, (shade * dim).round() as u8, motion],
                        )
                    });
                    push(
                        [p + front, q + front, q - front, p - front],
                        [u, v, v, u],
                        [m, n, n, m],
                    );
                }
            }
        }
        data
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every opaque texel beside a gap or the border must close that side, and no other.
    #[test]
    fn rim_follows_the_opaque_texels() {
        // A ring with an open corner and a loose texel, on a tile inside a larger sheet.
        const PICTURE: [&str; 4] = ["###.", "#.#.", "##..", "...#"];
        const CORNER: IVec2 = IVec2::new(8, 4);
        const SHEET: Vec2 = Vec2::new(32., 16.);
        const SIDES: [IVec2; 4] =
            [IVec2::NEG_Y, IVec2::X, IVec2::Y, IVec2::NEG_X];
        // Opaque texels all around the picture must not matter.
        let shows = |cell: UVec2| {
            let IVec2 { x, y } = cell.as_ivec2() - CORNER;
            let row = usize::try_from(y).ok().and_then(|y| PICTURE.get(y));
            row.zip(usize::try_from(x).ok())
                .and_then(|(row, x)| row.as_bytes().get(x))
                .is_none_or(|&key| key == b'#')
        };
        let [min, max] = [CORNER, CORNER + 4]
            .map(|corner| (corner.as_vec2() / SHEET).to_array());
        let flat = ChunkMeshData::from(UvRect { min, max });
        let slab = flat.thickened(SHEET, shows);
        let count = slab.positions.len() / 4;
        let quad = |index: usize| {
            let corners = slab.positions.as_chunks::<4>().0[index];
            let uvs = slab.uvs.as_chunks::<4>().0[index];
            (
                corners.map(Vec3::from),
                // Count texels from the corner of the picture.
                uvs.map(|uv| Vec2::from(uv) * SHEET - CORNER.as_vec2()),
                slab.light.as_chunks::<4>().0[index],
            )
        };
        assert_eq!(slab.indices.len(), count * 6);
        assert_eq!(slab.colors.len(), count * 4);

        // Both large faces keep each texel at its place, one sixteenth apart.
        for (index, side) in [(0, 1.), (1, -1.)] {
            let (corners, texels, light) = quad(index);
            let [a, b, _, d] = corners;
            assert_eq!((b - a).cross(d - a), Vec3::Z * side);
            for (corner, texel) in corners.into_iter().zip(texels) {
                assert_eq!(corner.z, 0.5 + side / 32.);
                assert_eq!(texel, Vec2::new(corner.x, 1. - corner.y) * 4.);
            }
            assert_eq!(light, [[60, 0, 100, 0]; 4]);
        }

        let mut closed = Vec::new();
        for index in 2..count {
            let ([a, b, c, d], [from, to, ..], light) = quad(index);
            assert_eq!(c - d, b - a);
            assert_eq!(d - a, Vec3::NEG_Z / 16.);
            let normal = (b - a).cross(d - a).normalize();
            let out = Vec2::new(normal.x, -normal.y);
            for [sky, block, shade, motion] in light {
                assert_eq!([sky, block, motion], [60, 0, 0]);
                assert_eq!(f32::from(shade), 80. + normal.y * 20.);
            }
            // Split the run into the texels whose colours it repeats.
            let length = (to - from).length();
            for i in 0..length as i32 {
                let part = (i as f32 + 0.5) / length;
                let texel = from + (to - from) / length * (i as f32 + 0.5);
                assert_eq!(texel.fract(), Vec2::splat(0.5));
                let border = (texel + out / 2.) / 4.;
                let place = a.lerp(b, part).truncate();
                let beside = Vec2::new(border.x, 1. - border.y);
                assert!(place.abs_diff_eq(beside, 1e-6));
                let cell = texel.floor().as_ivec2();
                closed.push((cell.to_array(), out.as_ivec2().to_array()));
            }
        }
        let solid = |cell: IVec2| {
            cell.min_element() >= 0
                && cell.max_element() < 4
                && shows((cell + CORNER).as_uvec2())
        };
        let cells = (0..16).map(|i| IVec2::new(i % 4, i / 4));
        let mut expected: Vec<_> = cells
            .flat_map(|cell| SIDES.map(|out| (cell, out)))
            .filter(|&(cell, out)| solid(cell) && !solid(cell + out))
            .map(|(cell, out)| (cell.to_array(), out.to_array()))
            .collect();
        closed.sort_unstable();
        expected.sort_unstable();
        assert_eq!(closed, expected);
        // Neighbours on one line share a quad.
        assert!(count - 2 < closed.len());
    }

    /// A card that lies on the ground keeps the light and the shade of its two edges.
    #[test]
    fn lying_card_keeps_its_light() {
        let edges = [[40, 8, 50, 3], [40, 8, 100, 3]];
        let [foot, tip] = edges;
        let card = ChunkMeshData::builder()
            .positions(vec![
                [0., 0., 1.],
                [1., 0., 1.],
                [1., 0., 0.],
                [0., 0., 0.],
            ])
            .uvs(vec![[0., 1.], [1., 1.], [1., 0.], [0., 0.]])
            .colors(vec![PackedTint::WHITE; 4])
            .light(vec![foot, foot, tip, tip])
            .indices(vec![0, 1, 2, 0, 2, 3])
            .build();
        let slab = card.thickened(Vec2::ONE, |_| true);
        assert_eq!(slab.positions.len(), 6 * 4);
        for [_, y, _] in &slab.positions {
            assert_eq!(y.abs(), 1. / 32.);
        }
        assert_eq!(slab.light[..8], [foot, foot, tip, tip].repeat(2));
        // Every side of a lying card points at the horizon.
        let shades = [
            [80, 80, 80, 80],
            [80, 40, 40, 80],
            [40, 40, 40, 40],
            [40, 80, 80, 40],
        ];
        let rim = shades.concat().into_iter().map(|shade| [40, 8, shade, 3]);
        assert!(slab.light[8..].iter().copied().eq(rim));
    }
}
