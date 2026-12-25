//! Flames, sparks and smoke that rise from a burning block.
use std::ops::RangeInclusive;

use glam::Vec3;
use serde::Deserialize;

use super::{
    Colormap, ContentError, TextureName, TextureRef, model::ModelFile,
    pack::PackFile,
};
use crate::shape::ModelKind;

/// A color of the screen with its opacity, written as `#rrggbbaa`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub struct ParticleColor(pub [u8; 4]);

impl TryFrom<String> for ParticleColor {
    type Error = String;

    /// Demand the opacity, because most particles fade in and out.
    fn try_from(text: String) -> Result<Self, Self::Error> {
        Colormap::digits(&text, 8)
            .map(|rgba| Self(rgba.to_be_bytes()))
            .ok_or_else(|| format!("expected #rrggbbaa, got {text:?}"))
    }
}

/// One kind of particle, which always faces the camera.
///
/// Sizes and colors change in even steps from the birth of a particle to its end.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Particles {
    /// How many appear in a second.
    pub rate: f32,
    /// Both corners of the space where they appear, in sixteenths of a block.
    #[serde(rename = "box")]
    pub space: [f32; 6],
    /// The shortest and the longest life in seconds.
    pub life: [f32; 2],
    /// The least and the greatest speed on every axis, in blocks per second.
    pub speed: [Vec3; 2],
    /// Widths in blocks.
    pub size: Vec<f32>,
    pub colors: Vec<ParticleColor>,
    /// A steady push, such as the lift of hot air.
    #[serde(default)]
    pub accel: Vec3,
    /// The share of its speed that a particle loses in a second.
    #[serde(default)]
    pub drag: f32,
    /// The strength of the gusts that move all particles of a block together.
    #[serde(default)]
    pub sway: f32,
    /// How strongly the middle of the fire draws the particles together.
    #[serde(default)]
    pub gather: f32,
    /// Zero covers what lies behind like paint, and one only adds light to it.
    #[serde(default)]
    pub add: f32,
    /// Smoke shows the light around it, while flames shine by themselves.
    #[serde(default)]
    pub lit: bool,
    texture: TextureName,
    /// The resolved texture. A strip plays once in the life of a particle.
    #[serde(skip)]
    pub picture: TextureRef,
    /// How far a new particle may be turned to either side, in degrees.
    #[serde(default)]
    pub turn: f32,
}

impl Particles {
    /// What one block may show at the same time, so that many fires stay cheap.
    const MAX_KINDS: usize = 4;
    const MAX_ALIVE: f32 = 200.;

    /// Bound how many particles of this kind live at the same time.
    pub fn alive(&self) -> f32 {
        self.rate * self.life[1]
    }

    /// Check all kinds of one block and find their pictures.
    pub(super) fn resolve(
        mut kinds: Vec<Self>,
        file: &PackFile<'_>,
    ) -> Result<Vec<Self>, ContentError> {
        for (index, kind) in kinds.iter_mut().enumerate() {
            let key = |field| format!("particles[{index}].{field}");
            if let Some((field, reason)) = kind.conflict() {
                return Err(file.invalid(key(field), reason));
            }
            kind.picture = kind.find_picture(&key("texture"), file)?;
        }
        let alive: f32 = kinds.iter().map(Self::alive).sum();
        if kinds.len() > Self::MAX_KINDS || alive > Self::MAX_ALIVE {
            return Err(file.invalid(
                "particles",
                format!(
                    "expected up to {} kinds with {} particles at a time, got {} with {alive}",
                    Self::MAX_KINDS,
                    Self::MAX_ALIVE,
                    kinds.len(),
                ),
            ));
        }
        Ok(kinds)
    }

    /// Name the first field with an impossible value, with the reason.
    fn conflict(&self) -> Option<(&'static str, &'static str)> {
        let within = |range: RangeInclusive<f32>, values: &[f32]| {
            values.iter().all(|value| range.contains(value))
        };
        let [x0, y0, z0, x1, y1, z1] = self.space;
        let [slowest, fastest] = self.speed;
        let [shortest, longest] = self.life;
        [
            (
                within(0.01..=1000., &[self.rate]),
                "rate",
                "expected 0.01 to 1000 per second",
            ),
            (
                within(-16.0..=32., &self.space)
                    && x0 <= x1
                    && y0 <= y1
                    && z0 <= z1,
                "box",
                "expected the lower and the upper corner between -16 and 32",
            ),
            (
                within(0.05..=10., &self.life) && shortest <= longest,
                "life",
                "expected the shortest and the longest life between 0.05 and 10 seconds",
            ),
            (
                within(-16.0..=16., &slowest.to_array())
                    && within(-16.0..=16., &fastest.to_array())
                    && slowest.cmple(fastest).all(),
                "speed",
                "expected the least and the greatest speed between -16 and 16",
            ),
            (
                (1..=8).contains(&self.size.len())
                    && within(0.0..=4., &self.size),
                "size",
                "expected one to eight widths between 0 and 4",
            ),
            (
                (1..=8).contains(&self.colors.len()),
                "colors",
                "expected one to eight colors",
            ),
            (
                within(-64.0..=64., &self.accel.to_array()),
                "accel",
                "expected -64 to 64 on every axis",
            ),
            (within(0.0..=64., &[self.drag]), "drag", "expected 0 to 64"),
            (within(0.0..=64., &[self.sway]), "sway", "expected 0 to 64"),
            (
                within(0.0..=64., &[self.gather]),
                "gather",
                "expected 0 to 64",
            ),
            (within(0.0..=1., &[self.add]), "add", "expected 0 to 1"),
            (within(0.0..=180., &[self.turn]), "turn", "expected 0 to 180"),
        ]
        .into_iter()
        .find_map(|(fine, key, reason)| (!fine).then_some((key, reason)))
    }

    /// Find the texture. All frames are drawn from one sheet, so their sizes are limited.
    fn find_picture(
        &self,
        key: &str,
        file: &PackFile<'_>,
    ) -> Result<TextureRef, ContentError> {
        let kind = ModelKind::Block;
        let picture = ModelFile { file, kind }.texture(key, &self.texture)?;
        let (width, height) = image::image_dimensions(&picture)
            .map_err(|error| file.invalid(key, error.to_string()))?;
        if !matches!(width, 16 | 32 | 64)
            || height != width * u32::from(picture.frames().max(1))
        {
            return Err(file.invalid(
                key,
                format!(
                    "expected square frames of 16, 32 or 64 pixels, got {width}x{height}"
                ),
            ));
        }
        Ok(picture)
    }
}
