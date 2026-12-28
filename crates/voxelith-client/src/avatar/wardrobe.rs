//! Put clothes on the traveller by painting them over the skin.
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use bevy::prelude::*;
use image::RgbaImage;
use typed_builder::TypedBuilder;
use voxelith_core::Content;

use super::AvatarPart;
use crate::{
    ClientContent, ClientInventory, TerrainMaterial,
    atlas::PixelArt,
    render::{Terrain, TerrainProjection},
};

/// The skin of the bare traveller and the sheet of every garment, all of one layout.
#[derive(Default)]
pub(crate) struct Wardrobe {
    skin: RgbaImage,
    garments: HashMap<PathBuf, RgbaImage>,
}

impl Wardrobe {
    /// Read all sheets at boot, so that bad artwork never comes up during the game.
    pub(crate) fn load(root: &Path, content: &Content) -> Result<Self, String> {
        let skin = root.join("base/textures/entity/traveler.png");
        let skin = AvatarPart::load_sheet(&skin, false)?;
        let garments = content
            .items
            .iter()
            .filter_map(|(_, def)| def.garment.as_ref())
            .map(|garment| {
                let path = garment.texture.clone();
                let sheet = AvatarPart::load_sheet(&path, true)?;
                Ok((path, sheet))
            })
            .collect::<Result<_, String>>()?;
        Ok(Self { skin, garments })
    }

    /// Paint the garments over the skin in their order. Every texel is opaque or empty.
    pub(crate) fn dressed<'a>(
        &self,
        worn: impl IntoIterator<Item = &'a PathBuf>,
    ) -> Image {
        let mut look = self.skin.clone();
        for sheet in worn.into_iter().filter_map(|it| self.garments.get(it)) {
            for (texel, cloth) in look.pixels_mut().zip(sheet.pixels()) {
                if cloth.0[3] > 0 {
                    *texel = *cloth;
                }
            }
        }
        PixelArt(look).into()
    }
}

/// The body and camera-local sleeves share one skin texture but use different projections.
#[derive(Resource, TypedBuilder)]
pub(crate) struct AvatarSkin {
    #[builder(default)]
    pub body: Handle<TerrainMaterial>,
    #[builder(default)]
    pub hand: Handle<TerrainMaterial>,
    #[builder(default)]
    pub texture: Handle<Image>,
    #[builder(default)]
    pub wardrobe: Wardrobe,
}

impl Default for AvatarSkin {
    /// Start with handles that nothing has been loaded for.
    fn default() -> Self {
        Self::builder().build()
    }
}

impl AvatarSkin {
    /// Dress the traveller once, after the terrain has published its materials.
    pub(crate) fn install(app: &mut App, wardrobe: Wardrobe) {
        let world = app.world_mut();
        let texture = world
            .resource_mut::<Assets<Image>>()
            .add(wardrobe.dressed([]));
        let [body, hand] = world.resource_scope(
            |world, mut materials: Mut<'_, Assets<TerrainMaterial>>| {
                let terrain = world.resource::<Terrain>();
                let sleeve = TerrainProjection::Sleeve;
                terrain.cutout(&mut materials, texture.clone(), sleeve)
            },
        );
        world.insert_resource(
            Self::builder()
                .body(body)
                .hand(hand)
                .texture(texture)
                .wardrobe(wardrobe)
                .build(),
        );
    }

    /// Paint the skin anew whenever the player puts something else on.
    pub(super) fn dress(
        skin: Res<'_, Self>,
        (player, content): (Res<'_, ClientInventory>, Res<'_, ClientContent>),
        mut images: ResMut<'_, Assets<Image>>,
        mut worn: Local<'_, Vec<PathBuf>>,
    ) {
        if !player.is_changed() {
            return;
        }
        let garments = player.inventory.garments.iter().flatten();
        // The trousers come last, because their belt lies over the shirt.
        let next: Vec<_> = garments
            .filter_map(|stack| {
                let garment = content.0.items.def(stack.item)?.garment.as_ref();
                Some(garment?.texture.clone())
            })
            .collect();
        if *worn == next {
            return;
        }
        // A look of the same size is written into the texture that both materials show.
        let look = skin.wardrobe.dressed(&next);
        if let Err(error) = images.insert(&skin.texture, look) {
            tracing::warn!("cannot dress the traveller: {error}");
        }
        *worn = next;
    }
}

#[cfg(test)]
mod tests {
    use voxelith_core::BlockRegistry;

    use super::*;

    /// Every garment hides what the bare traveller wears there, in any combination.
    #[test]
    fn garments_cover_the_skin() {
        let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
        let content = crate::tests::Harness::pack();
        let wardrobe = Wardrobe::load(root, &content).unwrap();
        assert_eq!(wardrobe.garments.len(), 6);
        let bare = wardrobe.dressed([]);
        // Only an image of the same kind goes into the texture that the materials show.
        let kind = bare.texture_descriptor.clone();
        assert!(
            kind.usage.contains(
                bevy::render::render_resource::TextureUsages::COPY_DST
            )
        );
        let bare = bare.data;
        let sheet = |code: &str| {
            let item = content.items.id(code).unwrap();
            let def = content.items.def(item).unwrap();
            &def.garment.as_ref().unwrap().texture
        };
        for upper in ["base:flax-shirt", "base:reed-coat"] {
            for lower in ["base:flax-trousers", "base:reed-leggings"] {
                let look = wardrobe.dressed([sheet(upper), sheet(lower)]);
                assert_eq!(look.texture_descriptor, kind);
                assert_ne!(look.data, bare);
                let look = look.data.unwrap();
                let cloth = &wardrobe.garments[sheet(lower)];
                // The last one stays on top wherever it has a texel.
                for (texel, cloth) in
                    look.as_chunks::<4>().0.iter().zip(cloth.pixels())
                {
                    assert!(cloth.0[3] == 0 || *texel == cloth.0);
                }
            }
        }
    }
}
