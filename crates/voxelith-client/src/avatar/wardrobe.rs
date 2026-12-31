//! Put clothes on the traveller by painting them over the skin.
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use bevy::prelude::*;
use image::{Pixel, Rgba, RgbaImage};
use typed_builder::TypedBuilder;
use voxelith_core::{Content, Dye};

use super::traveler::Traveler;
use crate::{
    ClientContent, ClientInventory, TerrainMaterial,
    atlas::PixelArt,
    render::{Terrain, TerrainProjection},
};

/// The traveller, the bare skin and the sheet of every garment, all of one layout.
#[derive(TypedBuilder)]
pub(crate) struct Wardrobe {
    pub(super) traveler: Traveler,
    skin: RgbaImage,
    garments: HashMap<PathBuf, RgbaImage>,
    /// The whole look of every trader, by the code of the profession, until the materials
    /// take them over.
    traders: Vec<(String, RgbaImage)>,
}

impl Wardrobe {
    /// Read all sheets at boot, so that bad artwork never comes up during the game.
    pub(crate) fn load(root: &Path, content: &Content) -> Result<Self, String> {
        let traveler = Traveler::load(root, content)?;
        let skin = root.join("base/textures/entity/traveler.png");
        let skin = traveler.load_sheet(&skin, false)?;
        let garments = content
            .items
            .iter()
            .filter_map(|(_, def)| def.garment.as_ref())
            .map(|garment| {
                let path = garment.texture.clone();
                let sheet = traveler.load_sheet(&path, true)?;
                Ok((path, sheet))
            })
            .collect::<Result<_, String>>()?;
        let traders = content.traders.iter().map(|trader| {
            let sheet = traveler.load_sheet(&trader.skin, false)?;
            Ok((trader.code.clone(), sheet))
        });
        let traders = traders.collect::<Result<_, String>>()?;
        let wardrobe = Self::builder().traveler(traveler).skin(skin);
        Ok(wardrobe.garments(garments).traders(traders).build())
    }

    /// Paint the garments over the skin in their order, each one in the color that somebody has
    /// given to it. Every texel is opaque or empty.
    pub(crate) fn dressed(&self, worn: &[(PathBuf, Option<Dye>)]) -> Image {
        let mut look = self.skin.clone();
        for (path, tint) in worn {
            let Some(sheet) = self.garments.get(path) else {
                continue;
            };
            let usual = Self::brightness(sheet);
            for (texel, cloth) in look.pixels_mut().zip(sheet.pixels()) {
                if cloth.0[3] > 0 {
                    *texel = tint
                        .map_or(*cloth, |dye| Self::dyed((*cloth, usual), dye));
                }
            }
        }
        PixelArt(look).into()
    }

    /// Dye takes the place of the color below it, so the texels of a dyed garment are this
    /// bright on average, whatever it is made of.
    const DYED: u32 = 185;

    /// Tell what brings the mean color of a garment to the gray that a dye covers. The picture in
    /// a slot takes this times the dye, or red on brown leather would be nearly black.
    pub(crate) fn bleach(&self, garment: &Path) -> Vec3 {
        let Some(sheet) = self.garments.get(garment) else {
            return Vec3::ONE;
        };
        let cloth = sheet.pixels().filter(|it| it.0[3] > 0);
        let (sum, count) = cloth.fold((Vec3::ZERO, 0.), |(sum, count), it| {
            let [red, green, blue, _] = it.0;
            let texel = Color::srgb_u8(red, green, blue).to_linear().to_vec3();
            (sum + texel, count + 1.)
        });
        let gray = Self::DYED as u8;
        let gray = Color::srgb_u8(gray, gray, gray).to_linear().to_vec3();
        // A color that is missing cannot come back.
        gray / (sum / f32::max(count, 1.)).max(Vec3::splat(0.01))
    }

    /// Tell how bright the texels of a garment are on average.
    fn brightness(sheet: &RgbaImage) -> u32 {
        let cloth = sheet.pixels().filter(|it| it.0[3] > 0);
        let (sum, count) = cloth.fold((0, 0), |(sum, count), it| {
            (sum + u32::from(it.to_luma().0[0]), count + 1)
        });
        (sum / u32::max(count, 1)).max(1)
    }

    /// Replace the color of a texel but keep how bright it is next to the others, so that folds,
    /// buttons and belts still show.
    fn dyed((cloth, usual): (Rgba<u8>, u32), dye: Dye) -> Rgba<u8> {
        let bright = u32::from(cloth.to_luma().0[0]) * Self::DYED / usual;
        let [red, green, blue] = dye
            .rgb()
            .map(|it| (u32::from(it) * bright / 255).min(255) as u8);
        Rgba([red, green, blue, cloth.0[3]])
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
    /// What covers each trader, by the code of the profession.
    #[builder(default)]
    pub traders: HashMap<String, Handle<TerrainMaterial>>,
    pub wardrobe: Wardrobe,
}

impl AvatarSkin {
    /// Dress the traveller once, after the terrain has published its materials.
    pub(crate) fn install(app: &mut App, mut wardrobe: Wardrobe) {
        let world = app.world_mut();
        let texture = world
            .resource_mut::<Assets<Image>>()
            .add(wardrobe.dressed(&[]));
        let mut images = world.resource_mut::<Assets<Image>>();
        let looks: Vec<_> = wardrobe
            .traders
            .drain(..)
            .map(|(code, sheet)| (code, images.add(PixelArt(sheet))))
            .collect();
        let ([body, hand], traders) = world.resource_scope(
            |world, mut materials: Mut<'_, Assets<TerrainMaterial>>| {
                let terrain = world.resource::<Terrain>();
                let mut cover = |sheet| {
                    let sleeve = TerrainProjection::Sleeve;
                    terrain.cutout(&mut materials, sheet, sleeve)
                };
                let own = cover(texture.clone());
                // Nobody sees the arms of a trader from their own eyes.
                let traders = looks.into_iter().map(|(code, sheet)| {
                    let [body, _] = cover(sheet);
                    (code, body)
                });
                (own, traders.collect())
            },
        );
        world.insert_resource(
            Self::builder()
                .body(body)
                .hand(hand)
                .texture(texture)
                .traders(traders)
                .wardrobe(wardrobe)
                .build(),
        );
    }

    /// Paint the skin anew whenever the player puts something else on.
    pub(super) fn dress(
        skin: Res<'_, Self>,
        (player, content): (Res<'_, ClientInventory>, Res<'_, ClientContent>),
        mut images: ResMut<'_, Assets<Image>>,
        mut worn: Local<'_, Vec<(PathBuf, Option<Dye>)>>,
    ) {
        if !player.is_changed() {
            return;
        }
        let garments = player.inventory.garments.iter().flatten();
        // The belt of the trousers lies over the shirt, and each layer of armor over all that is
        // beneath it.
        let next: Vec<_> = garments
            .filter_map(|stack| {
                let garment = content.0.items.def(stack.item)?.garment.as_ref();
                Some((garment?.texture.clone(), stack.tint))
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
        assert_eq!(wardrobe.garments.len(), 18);
        let bare = wardrobe.dressed(&[]);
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
            def.garment.as_ref().unwrap().texture.clone()
        };
        for upper in ["base:flax-shirt", "base:reed-coat"] {
            for lower in ["base:flax-trousers", "base:reed-leggings"] {
                let look = wardrobe
                    .dressed(&[(sheet(upper), None), (sheet(lower), None)]);
                assert_eq!(look.texture_descriptor, kind);
                assert_ne!(look.data, bare);
                let look = look.data.unwrap();
                let cloth = &wardrobe.garments[&sheet(lower)];
                // The last one stays on top wherever it has a texel.
                for (texel, cloth) in
                    look.as_chunks::<4>().0.iter().zip(cloth.pixels())
                {
                    assert!(cloth.0[3] == 0 || *texel == cloth.0);
                }
            }
        }
    }

    /// A dye keeps the light and the dark of the cloth, and nothing without one changes at all.
    #[test]
    fn dyes_keep_the_folds() {
        let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
        let content = crate::tests::Harness::pack();
        let wardrobe = Wardrobe::load(root, &content).unwrap();
        let sheet = |code: &str| {
            let item = content.items.id(code).unwrap();
            let def = content.items.def(item).unwrap();
            def.garment.as_ref().unwrap().texture.clone()
        };
        let bare = wardrobe.dressed(&[]).data.unwrap();
        for code in ["base:flax-shirt", "base:leather-armor"] {
            let path = sheet(code);
            let cloth = &wardrobe.garments[&path];
            for tint in [None, Some(Dye::Red), Some(Dye::Sky)] {
                let look = wardrobe.dressed(&[(path.clone(), tint)]);
                let look = look.data.unwrap();
                let mut shades = std::collections::BTreeSet::new();
                let usual = Wardrobe::brightness(cloth);
                let texels = look.as_chunks::<4>().0.iter();
                let texels = texels.zip(bare.as_chunks::<4>().0);
                for ((texel, skin), cloth) in texels.zip(cloth.pixels()) {
                    let expected = match tint {
                        _ if cloth.0[3] == 0 => *skin,
                        None => cloth.0,
                        Some(dye) => {
                            let own = cloth.to_luma().0[0];
                            let look = Rgba(*texel).to_luma().0[0];
                            shades.insert((own, look));
                            Wardrobe::dyed((*cloth, usual), dye).0
                        },
                    };
                    assert_eq!(*texel, expected, "{code} {tint:?}");
                }
                assert_eq!(shades.len() > 10, tint.is_some(), "{code}");
                // Dark leather takes a light color as well as linen does.
                if tint == Some(Dye::Sky) {
                    let sum: u32 =
                        shades.iter().map(|it| u32::from(it.1)).sum();
                    let mean = sum / shades.len() as u32;
                    assert!((70..=160).contains(&mean), "{code}: {mean}");
                }
                assert!(shades.iter().map(|it| it.1).is_sorted());
            }
        }
    }

    /// Each layer of armor hides what is beneath it, and the plates come last.
    #[test]
    fn outer_layers_cover_the_inner_ones() {
        use bevy::ecs::system::RunSystemOnce;
        let mut session = crate::tests::Harness::with_inventory();
        let mut worn = [
            "base:flax-shirt",
            "base:flax-trousers",
            "base:gambeson",
            "base:tin-bronze-chain-armor",
            "base:iron-plate-armor",
        ]
        .map(|code| session.stack(code, 1));
        worn[2].as_mut().unwrap().tint = Some(Dye::Blue);
        let content = crate::tests::Harness::pack();
        let world = session.0.world_mut();
        let mut skin = crate::tests::Harness::skin();
        let bare = skin.wardrobe.dressed(&[]);
        skin.texture = world.resource_mut::<Assets<Image>>().add(bare);
        let texture = skin.texture.clone();
        let sheets: Vec<_> = worn
            .iter()
            .flatten()
            .map(|stack| {
                let def = content.items.def(stack.item).unwrap();
                let path = def.garment.as_ref().unwrap().texture.clone();
                let sheet = skin.wardrobe.garments[&path].clone();
                (Wardrobe::brightness(&sheet), sheet)
            })
            .collect();
        world.insert_resource(skin);
        world.resource_mut::<ClientInventory>().inventory.garments = worn;
        world.run_system_once(AvatarSkin::dress).unwrap();
        let look = world.resource::<Assets<Image>>().get(&texture).unwrap();
        let look = look.data.as_ref().unwrap();
        for (index, texel) in look.as_chunks::<4>().0.iter().enumerate() {
            let all = sheets.iter().zip(&worn).rev();
            let mut all = all.map(|((usual, sheet), stack)| {
                let usual = *usual;
                let x = index as u32 % sheet.width();
                let y = index as u32 / sheet.width();
                let texel = *sheet.get_pixel(x, y);
                ((texel, usual), stack.unwrap().tint)
            });
            if let Some((cloth, tint)) = all.find(|(it, _)| it.0.0[3] > 0) {
                let cloth =
                    tint.map_or(cloth.0, |dye| Wardrobe::dyed(cloth, dye));
                assert_eq!(*texel, cloth.0, "{index}");
            }
        }
    }
}
