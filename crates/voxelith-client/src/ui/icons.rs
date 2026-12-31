//! Resolve baked models and sprite crops for inventory slots on each handshake.
use std::collections::HashMap;

use bevy::prelude::*;
use voxelith_core::{Dye, ItemId, ItemStack, RenderLayer};

use super::{Freshness, UiFont, palette};
use crate::{ClientAssets, ClientContent, avatar::AvatarSkin, render::Terrain};

/// Every UI slot keeps using a ready-to-draw crop indexed by negotiated item ID.
#[derive(Resource)]
pub(crate) struct ItemIcons {
    crops: HashMap<ItemId, ImageNode>,
    /// What a dye is multiplied with for each garment that takes one, see `Wardrobe::bleach`.
    bleach: HashMap<ItemId, Vec3>,
}

impl ItemIcons {
    /// Resolve codes again on each handshake without reloading or redrawing any image.
    pub(super) fn load(
        mut commands: Commands<'_, '_>,
        content: Res<'_, ClientContent>,
        assets: Res<'_, ClientAssets>,
        terrain: Res<'_, Terrain>,
        skin: Option<Res<'_, AvatarSkin>>,
    ) {
        let bleach = content.0.items.iter().filter(|(_, item)| item.dyeable);
        let bleach = bleach.filter_map(|(id, item)| {
            let garment = item.garment.as_ref()?;
            // Without a window nobody wears anything.
            Some((id, skin.as_ref()?.wardrobe.bleach(&garment.texture)))
        });
        let crops = content
            .0
            .items
            .iter()
            .map(|(id, item)| {
                // Sprites keep the terrain sheet's original nearest-sampled crop.
                let (image, rect) =
                    assets.icons.tile(&item.code).unwrap_or_else(|| {
                        terrain.tile(
                            RenderLayer::Cutout,
                            assets.atlas.uv(&item.texture),
                        )
                    });
                (
                    id,
                    ImageNode {
                        rect: Some(rect),
                        ..ImageNode::new(image)
                    },
                )
            })
            .collect();
        commands.insert_resource(Self {
            crops,
            bleach: bleach.collect(),
        });
    }

    /// Look up the picture of an item.
    pub(crate) fn get(&self, item: ItemId) -> Option<&ImageNode> {
        self.crops.get(&item)
    }

    /// Choose what the picture of a garment is multiplied with to show a dye. It can be brighter
    /// than white.
    fn dyed(&self, item: ItemId, dye: Dye) -> Color {
        let [red, green, blue] = dye.rgb();
        let bleach = self.bleach.get(&item).copied().unwrap_or(Vec3::ONE);
        let dye = Color::srgb_u8(red, green, blue).to_linear().to_vec3();
        LinearRgba::from_vec3(dye * bleach).into()
    }

    /// Overlay counts on stackable items and show remaining uses against the tool maximum.
    pub(super) fn draw(
        &self,
        parent: &mut ChildSpawnerCommands<'_>,
        stack: ItemStack,
        content: &ClientContent,
        font: &UiFont,
    ) {
        // Picking checks each decoration separately, including those under the carried stack.
        if let Some(icon) = self.crops.get(&stack.item) {
            let mut icon = icon.clone();
            if let Some(dye) = stack.tint {
                icon.color = self.dyed(stack.item, dye);
            }
            parent.spawn((
                Pickable::IGNORE,
                icon,
                Node {
                    width: px(32),
                    height: px(32),
                    ..default()
                },
            ));
        }
        // Reuse the durability track so every stack location shows the same food age.
        let Some(def) = content.0.items.def(stack.item) else {
            return;
        };
        let worn = stack.durability.zip(stack.lasts(def));
        let low = def.is_low(&stack);
        let meter = if let Some(age) = def.food.zip(stack.spoil) {
            let status = Freshness::from(age);
            Some((status.fraction, status.color()))
        } else {
            worn.map(|(uses, all)| {
                let fraction = f32::from(uses) / f32::from(all);
                let color = if low {
                    palette::ALARM
                } else {
                    Color::srgb(1. - fraction, 0.85 * fraction, 0.3)
                };
                (fraction, color)
            })
        };
        if let Some((fraction, color)) = meter {
            parent
                .spawn((
                    Pickable::IGNORE,
                    Node {
                        position_type: PositionType::Absolute,
                        bottom: px(0),
                        width: px(32),
                        height: px(3),
                        ..default()
                    },
                    BackgroundColor(Color::BLACK),
                ))
                .with_children(|track| {
                    let mut bar = track.spawn((
                        Pickable::IGNORE,
                        Node {
                            width: percent(100. * fraction),
                            height: percent(100),
                            ..default()
                        },
                        BackgroundColor(color),
                    ));
                    if low {
                        bar.insert(LowMeter);
                    }
                });
        }
        // Draw digits last so the freshness track cannot cover their baseline.
        if stack.count > 1 {
            parent.spawn((
                Pickable::IGNORE,
                Text::new(stack.count.to_string()),
                font.at(14.),
                TextShadow::default(),
                BackgroundColor(Color::srgba(0., 0., 0., 0.65)),
                Node {
                    position_type: PositionType::Absolute,
                    bottom: px(0),
                    right: px(0),
                    padding: UiRect::horizontal(px(2)),
                    ..default()
                },
            ));
        }
    }
}

/// The bar of a tool that is about to break.
#[derive(Component)]
pub(super) struct LowMeter;

impl LowMeter {
    /// How often the bar lights up in a second.
    const PULSES: f32 = 1.2;

    /// Let all of these bars glow and fade together.
    pub(super) fn pulse(
        time: Res<'_, Time>,
        mut bars: Query<'_, '_, &mut BackgroundColor, With<Self>>,
    ) {
        // The clock starts over after an hour, which holds a whole number of pulses.
        let phase = time.elapsed_secs_wrapped() * Self::PULSES;
        let glow = 0.5 + 0.5 * (phase * std::f32::consts::TAU).sin();
        for mut color in &mut bars {
            color.0 = palette::ALARM.mix(&palette::ALARM_GLOW, glow);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::tests::Harness;
    use bevy::{
        color::{ColorToComponents, ColorToPacked},
        ecs::system::RunSystemOnce,
        math::DVec3,
    };
    use voxelith_core::TintSample;
    use voxelith_mesh::PackedTint;
    use voxelith_protocol::{DroppedItem, ItemPosition};

    /// Reuse the first world's image while both valid wire ID ranges change order.
    #[test]
    fn icons_follow_reordered_ids() {
        let Harness(mut app, _peer) = Harness::bundled(None);
        app.update();
        let world = app.world_mut();
        let original = &world.resource::<ClientContent>().0;
        let before = world.resource::<ItemIcons>();
        let first: HashMap<_, _> = original
            .items
            .iter()
            .map(|(id, item)| {
                let icon = &before.crops[&id];
                (
                    item.code.clone(),
                    (icon.image.clone(), icon.rect, icon.color),
                )
            })
            .collect();
        let mut blocks = original.blocks.codes();
        blocks[1..].reverse();
        // The wire format requires block items first, in the order of non-air blocks.
        let mut items = original.items.codes();
        let prefix = original
            .items
            .iter()
            .take_while(|(_, item)| item.block.is_some())
            .count();
        items[..prefix].reverse();
        items[prefix..].reverse();
        let next = original.reordered(&blocks, &items).unwrap();
        world.insert_resource(ClientContent(next.into()));
        world.run_system_once(ItemIcons::load).unwrap();
        let after = world.resource::<ItemIcons>();
        let assets = world.resource::<ClientAssets>();
        let terrain = world.resource::<Terrain>();
        let content = &world.resource::<ClientContent>().0;
        for (id, item) in content.items.iter() {
            let icon = &after.crops[&id];
            assert_eq!(
                (icon.image.clone(), icon.rect, icon.color),
                first[&item.code],
                "{}",
                item.code
            );
            // Classify by the negotiated definition, independently of the crop lookup.
            let (image, rect) = if item.icon_block(&content.blocks).is_some() {
                assets.icons.tile(&item.code).unwrap()
            } else {
                // Include every standalone item and sprite override in the crop check.
                let uv = assets.atlas.uv(&item.texture);
                terrain.tile(RenderLayer::Cutout, uv)
            };
            assert_eq!(icon.image, image, "{}", item.code);
            assert_eq!(icon.rect, Some(rect), "{}", item.code);
            assert_eq!(icon.color, Color::WHITE, "{}", item.code);
        }
    }

    /// The UI must pair sprite overrides and baked models with their own sheets.
    #[test]
    fn fire_icons_use_sprite_crops_and_planks_show_the_baked_top() {
        let mut session = Harness::bundled(None);
        session.0.update();
        let world = session.0.world();
        let content = &world.resource::<ClientContent>().0;
        let icons = &world.resource::<ItemIcons>().crops;
        let terrain = world.resource::<Terrain>();
        let layout = &world.resource::<ClientAssets>().atlas;
        for code in ["base:torch", "base:torch-out", "base:fire-pit"] {
            let id = content.items.id(code).unwrap();
            let uv = layout.uv(&content.items.def(id).unwrap().texture);
            let (image, rect) = terrain.tile(RenderLayer::Cutout, uv);
            assert_eq!(icons[&id].image, image, "{code}");
            assert_eq!(icons[&id].rect, Some(rect), "{code}");
            assert_eq!(icons[&id].color, Color::WHITE, "{code}");
        }
        let planks = content.items.id("base:planks").unwrap();
        let def = content.items.def(planks).unwrap();
        let face = layout.uv(&def.texture);
        // The UI now shows all visible faces, with the original planks on top.
        let icon = &icons[&planks];
        assert_ne!(icon.image, terrain.tile(RenderLayer::Opaque, face).0);
        assert_eq!(icon.color, Color::WHITE);
        let tile = image::open(&def.texture).unwrap().into_rgba8();
        let atlas = world.resource::<Assets<Image>>().get(&icon.image).unwrap();
        let pos = icon.rect.unwrap().min.as_uvec2() + UVec2::new(64, 29);
        assert_eq!(atlas.pixel_bytes(pos.extend(0)).unwrap(), tile[(16, 15)].0);
    }

    /// Compare actual icon colors and dropped vertices to each block's neutral map sample.
    #[test]
    fn tinted_block_icons_use_colormap_default() {
        let mut session = Harness::bundled(None);
        session.0.update();
        // The cards of leaves would cover parts of the top face.
        for code in [
            "base:soil-low-grass",
            "base:soil-medium-grass",
            "base:soil-high-grass",
        ] {
            let world = session.0.world_mut();
            let content = &world.resource::<ClientContent>().0;
            let item = content.items.id(code).unwrap();
            let block = content
                .blocks
                .def(content.blocks.id(code).unwrap())
                .unwrap();
            let tint = block.art.tint.unwrap();
            let map = &content.blocks.colormaps()[usize::from(tint.colormap.0)];
            let expected = PackedTint::from(
                map.sample_with(
                    TintSample::builder()
                        .mean_temperature(7.5)
                        .rainfall(0.5)
                        .build(),
                ),
            );
            let icon = &world.resource::<ItemIcons>().crops[&item];
            // The tint is baked per face, so the UI must not multiply it a second time.
            let color = Vec3::from(<[f32; 3]>::from(expected));
            assert_eq!(icon.color, Color::WHITE);
            assert_ne!(expected, PackedTint::WHITE);
            // The crop must select the tinted top itself, not a tinted copy of the dirt side.
            let tile = image::open(
                &block.art.textures[voxelith_core::Face::Up as usize],
            )
            .unwrap()
            .into_rgba8();
            let atlas =
                world.resource::<Assets<Image>>().get(&icon.image).unwrap();
            let rect = icon.rect.unwrap();
            assert_eq!(rect.size(), Vec2::splat(128.));
            // Project each original texel center into the diamond.
            let top = Vec2::new(64., 64. - 40. * 30_f32.to_radians().cos());
            let half_width = 80. * std::f32::consts::FRAC_1_SQRT_2;
            for (x, y, pixel) in tile.enumerate_pixels() {
                let u = (x as f32 + 0.5) / tile.width() as f32;
                let v = (y as f32 + 0.5) / tile.height() as f32;
                let delta = Vec2::new(u - v, (u + v - 1.) * 0.5) * half_width;
                let pos = (rect.min + top + delta).as_uvec2();
                let src = LinearRgba::from(Srgba::from_u8_array(pixel.0));
                let rgb = LinearRgba::from_vec3(src.to_vec3() * color);
                let rgba = Srgba::from(rgb).to_u8_array();
                assert_eq!(
                    atlas.pixel_bytes(pos.extend(0)).unwrap(),
                    rgba,
                    "{code} ({x}, {y})"
                );
            }
            let entity = world
                .spawn((
                    DroppedItem {
                        // Use stack defaults so non-food fixtures carry no spoilage.
                        stack: ItemStack::builder().item(item).count(1).build(),
                    },
                    ItemPosition(DVec3::ZERO),
                ))
                .id();
            session.0.update();
            let world = session.0.world();
            // Layer order puts the six base faces before any separate grass fringe.
            let base = world.get::<Children>(entity).unwrap()[0];
            let handle = &world.get::<Mesh3d>(base).unwrap().0;
            let mesh = world.resource::<Assets<Mesh>>().get(handle).unwrap();
            let colors = crate::render::Terrain::unpack(mesh).colors;
            // Soil keeps its untinted base on all faces except the grass top.
            let faces = tint.faces.map(|tinted| {
                [if tinted { expected } else { PackedTint::WHITE }; 4]
            });
            assert_eq!(colors.len(), 24);
            assert_eq!(colors, faces.as_flattened(), "{code}");
        }
    }

    /// A dye multiplies the picture of a garment, and its own color comes back without one.
    #[test]
    fn dyed_clothes_have_dyed_icons() {
        let mut session = Harness::bundled(None);
        let world = session.0.world_mut();
        world.insert_resource(Harness::skin());
        world.run_system_once(ItemIcons::load).unwrap();
        for tint in [None, Some(Dye::Cyan), Some(Dye::Black), None] {
            let mut coat = session.stack("base:wool-coat", 1).unwrap();
            coat.tint = tint;
            session.player().inventory.hotbar[3] = Some(coat);
            session.0.update();
            let world = session.0.world_mut();
            let icons = world.resource::<ItemIcons>();
            let icon = icons.crops[&coat.item].clone();
            let expected =
                tint.map_or(Color::WHITE, |dye| icons.dyed(coat.item, dye));
            let mut icons = world.query::<&ImageNode>();
            let mut shown = icons.iter(world).filter(|it| it.rect == icon.rect);
            assert_eq!(shown.next().unwrap().color, expected, "{tint:?}");
        }
        // Wool is nearly white and leather is brown, so that needs more light and most of all blue.
        let [coat, leather] = ["base:wool-coat", "base:leather-armor"]
            .map(|code| session.stack(code, 1).unwrap().item);
        let icons = session.0.world().resource::<ItemIcons>();
        let [coat, leather] = [coat, leather].map(|it| icons.bleach[&it]);
        assert!(coat.max_element() < 2., "{coat}");
        assert!(leather.x > 1. && leather.z > 2. * leather.x, "{leather}");
    }

    /// Only a tool in its last uses gets a bar that glows and fades with the clock.
    #[test]
    fn low_tools_pulse() {
        let mut session = Harness::bundled(None);
        let world = session.0.world_mut();
        let content = Arc::clone(&world.resource::<ClientContent>().0);
        let axe = content.items.id("base:stone-axe").unwrap();
        for (uses, low) in [(16, false), (15, true), (1, true)] {
            let mut stack = ItemStack::fresh(axe, 1, &content).unwrap();
            stack.durability = Some(uses);
            let world = session.0.world_mut();
            world
                .resource_mut::<crate::ClientInventory>()
                .inventory
                .hotbar[3] = Some(stack);
            session.0.update();
            let world = session.0.world_mut();
            let bars = world.query::<&LowMeter>().iter(world).count();
            assert_eq!(bars > 0, low, "{uses}");
        }
        let world = session.0.world_mut();
        // A quarter of a pulse lies between the middle and either end.
        for (pulses, expected) in [
            (1., palette::ALARM.mix(&palette::ALARM_GLOW, 0.5)),
            (1.25, palette::ALARM_GLOW),
            (1.75, palette::ALARM),
        ] {
            let mut time = Time::<()>::default();
            time.advance_to(std::time::Duration::from_secs_f64(pulses / 1.2));
            world.insert_resource(time);
            world.run_system_once(LowMeter::pulse).unwrap();
            let color = world
                .query_filtered::<&BackgroundColor, With<LowMeter>>()
                .iter(world)
                .next()
                .unwrap();
            let [actual, expected] =
                [color.0, expected].map(|it| it.to_srgba().to_vec4());
            assert!(actual.abs_diff_eq(expected, 1e-3), "{pulses}");
        }
    }
}
