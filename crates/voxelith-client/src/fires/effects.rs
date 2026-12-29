//! Translate the particles of the content packs into effects for the GPU.
use std::{collections::HashMap, f32::consts::PI, path::PathBuf};

use bevy::{
    asset::RenderAssetUsages,
    color::{ColorToComponents, ColorToPacked},
    image::ImageSampler,
    prelude::*,
};
use bevy_hanabi::{
    AccelModifier, AlphaMode, Attribute, ColorBlendMask, ColorBlendMode,
    ColorOverLifetimeModifier, EffectAsset, ExprWriter, FlipbookModifier,
    Gradient, ImageSampleMapping, LinearDragModifier, OrientMode,
    OrientModifier, ParticleTextureModifier, ScalarType, SetAttributeModifier,
    SetPositionBoxModifier, ShapeDimension, SimulationSpace,
    SizeOverLifetimeModifier, SlotDimension, SpawnerSettings,
    graph::expr::PropertyHandle,
};
use image::{Rgba, RgbaImage, imageops};
use voxelith_core::{BlockRegistry, Particles};

use crate::atlas::TileFilter;

/// The pictures of all particles in one image.
///
/// Effects with equal properties share the image of whichever comes first in the
/// library, so all kinds of particles have to draw from the same one.
pub(crate) struct ParticleSheet<I = Image> {
    pub(super) image: I,
    /// How many frames lie beside and below each other.
    grid: UVec2,
    /// Where the frames of each picture begin.
    places: HashMap<PathBuf, i32>,
}

impl TryFrom<&BlockRegistry> for ParticleSheet {
    type Error = String;

    /// Cut every picture into its frames and lay all of them out in rows.
    fn try_from(blocks: &BlockRegistry) -> Result<Self, Self::Error> {
        let mut pictures = Vec::new();
        let mut places = HashMap::new();
        let mut count = 0_u32;
        for kind in blocks.iter().flat_map(|(_, def)| &def.art.particles) {
            let path = kind.picture.path();
            if places.contains_key(path) {
                continue;
            }
            let picture = image::open(path)
                .map_err(|error| format!("{}: {error}", path.display()))?
                .into_rgba8();
            places.insert(path.to_owned(), count.cast_signed());
            count += picture.height() / picture.width();
            pictures.push(picture);
        }
        // Even a pack without fires needs a valid texture size for the upload.
        let count = count.max(1);
        let columns = (count - 1).isqrt() + 1;
        let grid = UVec2::new(columns, count.div_ceil(columns));
        // The loader admits only sizes that are multiples of each other.
        let side = pictures.iter().map(RgbaImage::width).max().unwrap_or(1);
        let mut sheet = RgbaImage::new(grid.x * side, grid.y * side);
        let frames = pictures.iter().flat_map(|picture| picture.frames(side));
        for (index, frame) in (0..).zip(frames) {
            let corner = UVec2::new(index % columns, index / columns) * side;
            imageops::replace(
                &mut sheet,
                &frame,
                corner.x.into(),
                corner.y.into(),
            );
        }
        // Multiply by the opacity here, or smoothing would mix in the color of
        // transparent pixels.
        for Rgba([r, g, b, a]) in sheet.pixels_mut() {
            let light = LinearRgba::from(Srgba::rgba_u8(*r, *g, *b, *a));
            let shown = LinearRgba::from_vec3(light.to_vec3() * light.alpha);
            [*r, *g, *b] = Srgba::from(shown).to_u8_array_no_alpha();
        }
        let mut image = Image::from_dynamic(
            sheet.into(),
            true,
            RenderAssetUsages::RENDER_WORLD,
        );
        image.sampler = ImageSampler::linear();
        Ok(Self {
            image,
            grid,
            places,
        })
    }
}

impl ParticleSheet {
    /// The name of the number that keeps two fires from waving in step.
    pub(super) const PHASE: &str = "phase";
    /// The name of the wind in blocks per second, which carries smoke away.
    pub(super) const WIND: &str = "wind";
    /// The name of the light that all particles of a fire are multiplied by.
    pub(super) const LIGHT: &str = "light";

    /// Keep the layout and a strong handle across world changes.
    pub(crate) fn upload(self, app: &mut App) -> ParticleSheet<Handle<Image>> {
        let mut images = app.world_mut().resource_mut::<Assets<Image>>();
        ParticleSheet {
            image: images.add(self.image),
            grid: self.grid,
            places: self.places,
        }
    }
}

impl<I> ParticleSheet<I> {
    /// Write down for the GPU how one kind of particle moves and looks.
    ///
    /// The corner of the block is the origin, and lengths are blocks.
    pub(super) fn effect(&self, kind: &Particles) -> EffectAsset {
        let draft = EffectDraft {
            kind,
            w: ExprWriter::new(),
        };
        let w = &draft.w;
        let phase = w.add_property(ParticleSheet::PHASE, 0f32.into());
        let light = w.add_property(ParticleSheet::LIGHT, Vec4::ONE.into());
        let breeze = w.add_property(ParticleSheet::WIND, Vec3::ZERO.into());
        let place = draft.place();
        let [slowest, fastest] = kind.speed.map(|speed| w.lit(speed));
        let speed = slowest.uniform(fastest).expr();
        let speed = SetAttributeModifier::new(Attribute::VELOCITY, speed);
        let age = SetAttributeModifier::new(Attribute::AGE, w.lit(0.).expr());
        let life = draft.between(Attribute::LIFETIME, kind.life);
        // The library shows pictures upside down, so turn them by half a circle.
        let angle = [-kind.turn, kind.turn].map(|turn| PI + turn.to_radians());
        let angle = draft.between(Attribute::F32_0, angle);
        let push = draft.push(phase, breeze);
        let drag = LinearDragModifier::new(w.lit(kind.drag).expr());
        let shine = w.prop(light).expr();
        let shine = SetAttributeModifier::new(Attribute::HDR_COLOR, shine);
        let first =
            self.places.get(kind.picture.path()).expect("packed frames");
        let sprite = draft.sprite(*first);
        let turned = w.attr(Attribute::F32_0).expr();
        let (sizes, colors) = (draft.sizes(), draft.colors());
        let mut module = draft.w.finish();
        module.add_texture_slot("sheet", SlotDimension::D2);
        #[expect(
            clippy::cast_sign_loss,
            reason = "the loader admits only positive rates and lives"
        )]
        // Leave room for the particles that a long frame lets out at once.
        let capacity = kind.alive() as u32 + 16;
        let rate = SpawnerSettings::rate(kind.rate.into());
        EffectAsset::new(capacity, rate, module)
            .with_alpha_mode(AlphaMode::Premultiply)
            // The render origin may move while the fire burns.
            .with_simulation_space(SimulationSpace::Local)
            .init(place)
            .init(speed)
            .init(age)
            .init(life)
            .init(angle)
            .update(push)
            .update(drag)
            .update(shine)
            .update(sprite)
            .render(ColorOverLifetimeModifier {
                gradient: colors,
                blend: ColorBlendMode::Modulate,
                mask: ColorBlendMask::RGBA,
            })
            .render(SizeOverLifetimeModifier {
                gradient: sizes,
                screen_space_size: false,
            })
            .render(
                OrientModifier::new(OrientMode::ParallelCameraDepthPlane)
                    .with_rotation(turned),
            )
            .render(ParticleTextureModifier {
                texture_slot: 0,
                sample_mapping: ImageSampleMapping::Modulate,
            })
            .render(FlipbookModifier {
                sprite_grid_size: self.grid,
            })
    }
}

/// One kind of particle with the expressions that the GPU works out for it.
struct EffectDraft<'a> {
    kind: &'a Particles,
    w: ExprWriter,
}

impl EffectDraft<'_> {
    /// Find two opposite corners of the box that the particles come from, in blocks.
    fn corners(&self) -> [Vec3; 2] {
        let [x0, y0, z0, x1, y1, z1] =
            self.kind.space.map(|corner| corner / 16.);
        [Vec3::new(x0, y0, z0), Vec3::new(x1, y1, z1)]
    }

    /// Let a particle begin anywhere in its box.
    fn place(&self) -> SetPositionBoxModifier {
        let [low, high] = self.corners();
        SetPositionBoxModifier {
            center: self.w.lit((low + high) / 2.).expr(),
            extent: self.w.lit(high - low).expr(),
            dimension: ShapeDimension::Volume,
        }
    }

    /// Every particle draws its own number between these two.
    fn between(
        &self,
        attribute: Attribute,
        [least, most]: [f32; 2],
    ) -> SetAttributeModifier {
        let value = self.w.lit(least).uniform(self.w.lit(most)).expr();
        SetAttributeModifier::new(attribute, value)
    }

    /// Add up everything that pushes a particle around.
    fn push(
        &self,
        phase: PropertyHandle,
        breeze: PropertyHandle,
    ) -> AccelModifier {
        let Self { kind, w } = self;
        let [low, high] = self.corners();
        // The fire flickers as a whole, and the hot air draws it together.
        let time = w.time() + w.prop(phase);
        let wave = |rate: f32, shift: f32| {
            (time.clone() * w.lit(rate) + w.lit(shift)).sin()
        };
        let flicker = (wave(4.1, 0.) + wave(11.3, 1.) * w.lit(0.6))
            .vec3(w.lit(0.), wave(3.3, 2.) + wave(12.7, 4.) * w.lit(0.6));
        let pull = (w.attr(Attribute::POSITION) - w.lit((low + high) / 2.))
            * w.lit(Vec3::new(kind.gather, 0., kind.gather));
        let push = w.lit(kind.accel) + flicker * w.lit(kind.sway) - pull;
        // Drag slows a particle down against the air, which moves with the wind.
        let push = push + w.prop(breeze) * w.lit(kind.drag);
        AccelModifier::new(push.expr())
    }

    /// Play a strip exactly once in a life, from its first frame in the sheet on.
    fn sprite(&self, first: i32) -> SetAttributeModifier {
        let Self { kind, w } = self;
        let frames = i32::from(kind.picture.frames().max(1));
        let passed = w.attr(Attribute::AGE) / w.attr(Attribute::LIFETIME);
        let sprite = (passed * w.lit(frames as f32))
            .cast(ScalarType::Int)
            .min(w.lit(frames - 1))
            + w.lit(first);
        SetAttributeModifier::new(Attribute::SPRITE_INDEX, sprite.expr())
    }

    /// Spread the keys of a gradient evenly over the life of a particle.
    fn at(index: usize, count: usize) -> f32 {
        index as f32 / (count.max(2) - 1) as f32
    }

    /// Let a particle grow and shrink.
    fn sizes(&self) -> Gradient<Vec3> {
        let sizes = &self.kind.size;
        let keys = sizes.iter().enumerate().map(|(index, &size)| {
            (Self::at(index, sizes.len()), Vec3::splat(size))
        });
        Gradient::from_keys(keys)
    }

    /// Let a particle change its color and how much it covers.
    fn colors(&self) -> Gradient<Vec4> {
        let colors = &self.kind.colors;
        let keys = colors.iter().enumerate().map(|(index, color)| {
            let [r, g, b, a] = color.0;
            let light = LinearRgba::from(Srgba::rgba_u8(r, g, b, a));
            // Added light covers nothing of what lies behind it.
            let cover = light.alpha * (1. - self.kind.add);
            let shown = light.to_vec3() * light.alpha;
            (Self::at(index, colors.len()), shown.extend(cover))
        });
        Gradient::from_keys(keys)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Harness;
    use bevy_hanabi::{EffectShaderSources, LayoutFlags};
    use std::sync::Arc;
    use voxelith_core::Content;

    impl ParticleSheet {
        /// Pack the pictures of the shipped fires.
        fn bundled() -> (Arc<Content>, Self) {
            let content = Harness::pack();
            let sheet = Self::try_from(&content.blocks).unwrap();
            (content, sheet)
        }

        /// Read one pixel of the sheet.
        fn pixel(&self, at: UVec2) -> [u8; 4] {
            let index = (at.y * self.image.width() + at.x) as usize;
            let pixels = self.image.data.as_ref().unwrap();
            pixels.as_chunks().0[index]
        }
    }

    /// Smoke, eight tongues, a core and a spark share one sheet without touching.
    #[test]
    fn sheet_holds_every_frame() {
        let (_, sheet) = ParticleSheet::bundled();
        assert_eq!(sheet.grid, UVec2::new(4, 3));
        assert_eq!(sheet.image.size(), UVec2::new(128, 96));
        let mut taken = [false; 12];
        assert_eq!(sheet.places.len(), 4);
        for (path, &place) in &sheet.places {
            let picture = image::open(path).unwrap().into_rgba8();
            let side = picture.width();
            for (x, y, &Rgba([r, g, b, a])) in picture.enumerate_pixels() {
                let index = place.cast_unsigned() + y / side;
                taken[index as usize] = true;
                let frame = UVec2::new(index % 4, index / 4) * 32;
                let at = frame + UVec2::new(x, y % side) * (32 / side);
                let shown = sheet.pixel(at);
                assert_eq!(shown[3], a);
                // The product is taken with light, not with the numbers of the file.
                let light = LinearRgba::from(Srgba::rgba_u8(r, g, b, a));
                let [r, g, b, _] = shown;
                let shown = LinearRgba::from(Srgba::rgb_u8(r, g, b));
                let error = shown.to_vec3() - light.to_vec3() * light.alpha;
                assert!(error.abs().max_element() < 0.005, "{path:?} {x} {y}");
            }
        }
        // Only the last of the twelve places stays empty.
        assert_eq!(taken.iter().filter(|taken| **taken).count(), 11);
        assert!(!taken[11]);
        // A pack without fires still uploads a valid image.
        let bare = ParticleSheet::try_from(&Harness::layers()).unwrap();
        assert_eq!(bare.image.size(), UVec2::ONE);
        assert!(bare.places.is_empty());
    }

    /// Every kind of the shipped fires becomes valid code with room for its particles.
    #[test]
    fn effects_compile() {
        let (content, sheet) = ParticleSheet::bundled();
        let mut kinds = 0;
        for (_, def) in content.blocks.iter() {
            for kind in &def.art.particles {
                let effect = sheet.effect(kind);
                let code = EffectShaderSources::generate(&effect, None, 0);
                let flags = code.unwrap().layout_flags;
                // The render origin moves under a burning fire.
                assert!(flags.contains(LayoutFlags::LOCAL_SPACE_SIMULATION));
                assert!(flags.contains(LayoutFlags::FLIPBOOK));
                assert!(effect.capacity() as f32 > kind.alive());
                kinds += 1;
            }
        }
        assert_eq!(kinds, 22);
    }
}
