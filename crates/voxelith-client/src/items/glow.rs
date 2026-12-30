//! How hot metal looks, on an anvil, in a mould, in a hand and in the coals.
use bevy::prelude::*;
use voxelith_core::RenderLayer;
use voxelith_light::PackedLight;
use voxelith_mesh::{ChunkMeshData, ChunkMeshes, PackedTint, UvRect};

/// How metal looks at some temperature, in steps that nobody can tell apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Glow(u8);

impl Glow {
    /// The degrees of one step.
    const STEP: f32 = 20.;
    /// The colors of glowing metal in linear light, by its temperature. The last one is that
    /// of a liquid.
    const COLORS: [(f32, Vec3); 6] = [
        (300., Vec3::new(0.12, 0.018, 0.01)),
        (540., Vec3::new(0.36, 0.035, 0.012)),
        (700., Vec3::new(0.78, 0.12, 0.02)),
        (850., Vec3::new(1., 0.3, 0.045)),
        (1000., Vec3::new(1., 0.56, 0.15)),
        (1200., Vec3::new(1., 0.66, 0.12)),
    ];
    /// The few steps in which an item glows: from how many degrees on, and like how many.
    /// Each one is a mesh of its own.
    const HELD: [(f64, f64); 4] =
        [(400., 540.), (680., 800.), (900., 1000.), (1080., 1200.)];

    /// Tell how something of so many degrees looks. Everything that does not glow yet is one
    /// look, and so is everything beyond the last color.
    #[expect(clippy::cast_sign_loss, reason = "nothing is below zero")]
    pub(crate) fn new(degrees: f64) -> Self {
        let [(first, _), .., (last, _)] = Self::COLORS;
        if degrees < f64::from(first) {
            return Self(0);
        }
        Self((degrees.min(last.into()) / f64::from(Self::STEP)) as u8)
    }

    /// Count the steps that an item of so many degrees has reached. A cold one has none.
    pub(super) fn stage(degrees: f64) -> usize {
        let steps = Self::HELD.iter();
        steps.take_while(|(from, _)| degrees >= *from).count()
    }

    /// List the looks of an item by its stage. The cold one shows its own picture.
    pub(super) fn stages() -> impl Iterator<Item = Option<Self>> {
        let hot = Self::HELD.into_iter();
        [None]
            .into_iter()
            .chain(hot.map(|(_, degrees)| Some(Self::new(degrees))))
    }

    /// Find the color of metal that glows. Below the first temperature it only shines by the
    /// light around it.
    pub(crate) fn color(self) -> Option<Vec3> {
        let degrees = f32::from(self.0) * Self::STEP;
        let pairs = Self::COLORS.iter().zip(Self::COLORS.iter().skip(1));
        let mut color = None;
        for (&(low, from), &(high, to)) in pairs {
            if degrees >= low {
                let share = ((degrees - low) / (high - low)).min(1.);
                color = Some(from.lerp(to, share));
            }
        }
        color
    }

    /// Choose the tint and the picture of a surface that is this hot.
    ///
    /// Glowing metal is nothing but its color, because the picture of the cold one would darken
    /// it. So nobody has to look for the picture then.
    pub(crate) fn shade(
        self,
        white: UvRect,
        picture: impl FnOnce() -> [UvRect; 6],
    ) -> (Vec3, [UvRect; 6]) {
        match self.color() {
            Some(color) => (color, [white; 6]),
            None => (Vec3::ONE, picture()),
        }
    }

    /// Let glowing metal be as bright in the dark, whatever the light around it.
    pub(crate) fn level(self, around: PackedLight) -> PackedLight {
        self.color().map_or(around, |_| Self::lit(around))
    }

    /// Turn the light of the fires up in a level that also counts the sky.
    pub(super) fn lit(around: PackedLight) -> PackedLight {
        around.with_full_block()
    }

    /// Show a whole model in this color, on the layer that has its light to itself.
    pub(super) fn paint(
        self,
        model: &ChunkMeshes,
        white: UvRect,
    ) -> ChunkMeshes {
        let color = self.color().unwrap_or(Vec3::ONE);
        let source = &model[RenderLayer::Opaque];
        let mut painted = ChunkMeshes::default();
        painted[RenderLayer::Cutout] = Self::plain(source, color, white);
        painted
    }

    /// Replace the picture of some faces by a color, and keep their shades.
    fn plain(
        source: &ChunkMeshData,
        color: Vec3,
        white: UvRect,
    ) -> ChunkMeshData {
        let middle = (Vec2::from(white.min) + Vec2::from(white.max)) / 2.;
        let count = source.positions.len();
        let light = source.light.iter();
        ChunkMeshData::builder()
            .positions(source.positions.clone())
            .uvs(vec![middle.into(); count])
            .colors(vec![PackedTint::from(color.to_array()); count])
            .light(
                light
                    .map(|&[sky, block, shade, _]| [sky, block, shade, 0])
                    .collect(),
            )
            .indices(source.indices.clone())
            .build()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Metal turns dark red, then orange and yellow, and shines by itself only while it glows.
    #[test]
    fn metal_glows_by_its_heat() {
        let color = |degrees| Glow::new(degrees).color();
        assert_eq!(color(20.), None);
        assert_eq!(color(299.), None);
        let [dark, orange, liquid] =
            [540., 1000., 1300.].map(|it| color(it).unwrap());
        assert!(dark.x > 0.3 && dark.y < 0.05, "{dark}");
        assert!(orange.x > 0.9 && orange.y > 0.5 && orange.z < 0.2);
        assert!(liquid.y > orange.y && liquid.z < 0.2, "{liquid}");
        assert_eq!(color(f64::MAX), Some(liquid));
        let around = PackedLight(0x24);
        assert_eq!(Glow::new(20.).level(around), around);
        assert_eq!(Glow::new(900.).level(around), PackedLight(0xf4));
    }

    /// Metal that looks the same is the same, so that nobody draws it again while it cools.
    #[test]
    fn looks_that_nobody_can_tell_apart_are_one() {
        let steps = |degrees: std::ops::Range<u16>| {
            let steps: Vec<_> =
                degrees.map(|it| Glow::new(it.into())).collect();
            steps.windows(2).filter(|pair| pair[0] != pair[1]).count()
        };
        assert_eq!(steps(0..300), 0);
        assert_eq!(steps(0..301), 1);
        assert_eq!(steps(1200..3000), 0);
        assert!((40..=46).contains(&steps(0..3000)));
    }

    /// Items know only a few steps, and each of them glows more than the last.
    #[test]
    fn items_glow_in_a_few_steps() {
        let steps = [20., 399., 400., 700., 950., 1034., 1083., 1300.];
        let steps = steps.map(Glow::stage);
        assert_eq!(steps, [0, 0, 1, 2, 3, 3, 4, 4]);
        let looks: Vec<_> = Glow::stages().collect();
        assert_eq!(looks.len(), 1 + Glow::HELD.len());
        let colors: Vec<_> = looks
            .iter()
            .flatten()
            .map(|it| it.color().unwrap())
            .collect();
        assert!(colors.is_sorted_by(|a, b| a.element_sum() < b.element_sum()));
    }
}
