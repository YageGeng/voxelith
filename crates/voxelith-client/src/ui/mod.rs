//! Shared item visuals for the HUD and the inventory overlay.
mod death_screen;
mod inventory_screen;
mod vitals;

pub(crate) use inventory_screen::InventoryPlugin;
pub(crate) use inventory_screen::InventoryScreen;

use std::collections::HashMap;

use crate::session::SessionResources;
use bevy::{
    prelude::*,
    text::{FontCx, FontSource},
    ui::RelativeCursorPosition,
};
use death_screen::DeathScreen;
pub(crate) use vitals::VitalBar;
use voxelith_core::{FoodDef, ItemId, ItemStack, SlotRef};

use crate::{
    ClientContent, ClientInventory, ClientSet, ClientState, items::ItemVisuals,
    render::Terrain,
};

/// Share one system font stack across menus and gameplay, including user-entered names.
#[derive(Resource)]
pub struct UiFont(FontSource);

impl FromWorld for UiFont {
    /// Check Bevy's font database once, even when both UI plugins request the resource.
    fn from_world(world: &mut World) -> Self {
        // A generic fallback can resolve without providing any Chinese glyphs.
        let families = Self::FAMILIES.join(", ");
        let available =
            world.get_resource_mut::<FontCx>().is_some_and(|mut fonts| {
                Self::FAMILIES
                    .iter()
                    .copied()
                    .filter(|&name| name != "sans-serif")
                    .any(|name| fonts.collection.family_by_name(name).is_some())
            });
        if !available {
            tracing::warn!(
                "No configured CJK font found. Chinese text may display as boxes. Searched {}",
                families
            );
        }
        Self(FontSource::families(families))
    }
}

impl UiFont {
    // Keep lookup order identical to the fallback stack sent to Bevy.
    pub const FAMILIES: &[&str] = &[
        "Noto Sans CJK SC",
        "Noto Sans SC",
        "Source Han Sans SC",
        "Microsoft YaHei",
        "PingFang SC",
        "sans-serif",
    ];
    pub(crate) const DETAIL: f32 = 15.;
    pub(crate) const BODY: f32 = 17.;
    pub(crate) const ACTION: f32 = 19.;
    pub(crate) const HEADING: f32 = 28.;

    /// Keep the same family order at every size so fallback also covers mixed scripts.
    pub(crate) fn at(&self, size: f32) -> TextFont {
        TextFont::from(self.0.clone()).with_font_size(size)
    }
}

pub(crate) struct UiPlugin;

impl Plugin for UiPlugin {
    /// Share icon loading and slot presentation even when only the HUD is visible.
    fn build(&self, app: &mut App) {
        self.register_vitals(app);
        app.session_cleanup::<ItemIcons>()
            .init_resource::<UiFont>()
            .add_systems(OnEnter(ClientState::Playing), ItemIcons::load)
            .add_systems(
                Update,
                (
                    DeathScreen::sync.before(ClientSet::Input),
                    // The pause overlay owns the mouse even over a death prompt.
                    DeathScreen::respond
                        .after(DeathScreen::sync)
                        .run_if(crate::Paused::active),
                )
                    .run_if(in_state(ClientState::Playing)),
            )
            .add_systems(
                Update,
                Slot::refresh
                    .in_set(ClientSet::Present)
                    .run_if(in_state(ClientState::Playing)),
            );
    }
}

/// Each icon references a crop of the same uploaded atlas used by dropped items.
#[derive(Resource)]
struct ItemIcons(HashMap<ItemId, ImageNode>);

impl ItemIcons {
    /// Reuse negotiated UVs and neutral colors without reopening pack files.
    fn load(
        mut commands: Commands<'_, '_>,
        visuals: Res<'_, ItemVisuals>,
        terrain: Res<'_, Terrain>,
    ) {
        let icons = visuals
            .icons()
            .map(|(id, layer, uv, tint)| {
                let (image, rect) = terrain.tile(layer, uv);
                let [r, g, b] = <[f32; 3]>::from(tint);
                (
                    id,
                    ImageNode {
                        color: Color::linear_rgb(r, g, b),
                        rect: Some(rect),
                        ..ImageNode::new(image)
                    },
                )
            })
            .collect();
        commands.insert_resource(Self(icons));
    }
}

/// A slot's source stays fixed while prediction and reconciliation change its contents.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Slot {
    Cell(SlotRef),
    Creative(ItemId),
    Cursor,
}

#[derive(Component, Default)]
struct Displayed(Option<ItemStack>);

impl Slot {
    pub const SIZE: f32 = 40.;
    pub(crate) const GAP: f32 = 4.;
    // Share the inventory accent with the front end.
    pub(crate) const GOLD: Color = Color::srgb(1., 0.78, 0.39);

    // Shared surface colors keep overlays and menus consistent at different opacities.
    pub(crate) const PANEL: Color = Color::srgb(0.105, 0.15, 0.18);
    pub(crate) const DARK: Color = Color::srgb(0.04, 0.07, 0.09);
    pub(crate) const EDGE: Color = Color::srgb(0.33, 0.42, 0.47);
    pub(crate) const SELECTED: Color = Color::srgb(0.34, 0.28, 0.17);
    pub(crate) const HOVER: Color = Color::srgb(0.24, 0.32, 0.37);
    pub(crate) const MUTED: Color = Color::srgb(0.72, 0.81, 0.85);
    pub(crate) const OVERLAY: Color = Color::srgba(0.01, 0.025, 0.04, 0.60);
    pub(crate) const GRADIENT_START: Color = Color::srgb(0.045, 0.075, 0.1);
    pub(crate) const GRADIENT_END: Color = Color::srgb(0.13, 0.22, 0.26);

    /// Give every slot a fixed footprint even when it has no children.
    pub fn spawn<'a>(
        self,
        parent: &'a mut ChildSpawnerCommands<'_>,
    ) -> EntityCommands<'a> {
        let cursor = self == Self::Cursor;
        let mut entity = parent.spawn((
            self,
            Displayed::default(),
            Node {
                width: px(Self::SIZE),
                height: px(Self::SIZE),
                flex_shrink: 0.,
                border: UiRect::all(px(2)),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            BorderColor::default(),
        ));
        if !cursor {
            entity.insert(BackgroundColor(Self::DARK.with_alpha(0.88)));
        }
        entity
    }

    /// Resolve dynamic cells and the read-only recipe preview from the same predicted inventory.
    fn stack(
        self,
        player: &ClientInventory,
        content: &ClientContent,
    ) -> Option<ItemStack> {
        let inventory = &player.inventory;
        match self {
            Self::Cell(SlotRef::Hotbar(i)) => {
                *inventory.hotbar.get(usize::from(i))?
            },
            Self::Cell(SlotRef::Backpack(i)) => {
                *inventory.backpack.get(usize::from(i))?
            },
            Self::Cell(SlotRef::Craft(i)) => {
                *inventory.craft.get(usize::from(i))?
            },
            // Only a changed preview needs a crafting context.
            Self::Cell(SlotRef::CraftOutput) => {
                inventory.craft_output(&player.context(&content.0))
            },
            // Give food previews a fresh age while keeping tool wear off the palette.
            Self::Creative(item) => Some(
                ItemStack::builder()
                    .item(item)
                    .count(1)
                    .spoil(content.0.items.def(item)?.food.map(|_| 0))
                    .build(),
            ),
            Self::Cursor => inventory.cursor,
        }
    }

    /// Rebuild only changed stacks, retaining stable slot entities for pointer hit testing.
    fn refresh(
        mut commands: Commands<'_, '_>,
        player: Res<'_, ClientInventory>,
        content: Res<'_, ClientContent>,
        icons: Res<'_, ItemIcons>,
        // Counts in the HUD and inventory follow the same typography as labels.
        font: Res<'_, UiFont>,
        mut slots: Query<
            '_,
            '_,
            (
                Entity,
                &Self,
                &mut Displayed,
                &mut BorderColor,
                Option<&RelativeCursorPosition>,
            ),
        >,
    ) {
        for (entity, &slot, mut shown, mut border, hover) in &mut slots {
            let color = if slot == Self::Cursor {
                Color::NONE
            } else if slot
                == Self::Cell(SlotRef::Hotbar(player.inventory.selected))
            {
                Self::GOLD
            } else if hover.is_some_and(RelativeCursorPosition::cursor_over) {
                Color::WHITE
            } else if slot == Self::Cell(SlotRef::CraftOutput) {
                Color::srgb(0.41, 0.81, 0.67)
            } else {
                Color::srgba(0.49, 0.60, 0.65, 0.46)
            };
            border.set_if_neq(BorderColor::all(color));
            if !player.is_changed() && !shown.is_added() {
                continue;
            }
            let stack = slot.stack(&player, &content);
            if shown.0 == stack {
                continue;
            }
            shown.0 = stack;
            let mut cell = commands.entity(entity);
            cell.despawn_children();
            if let Some(stack) = stack {
                cell.with_children(|parent| {
                    icons.draw(parent, stack, &content, &font)
                });
            }
        }
    }
}

/// Share the decay boundary between the meter and the hover text.
struct Freshness {
    fresh: bool,
    fraction: f32,
    remaining: f32,
}

impl From<(FoodDef, u32)> for Freshness {
    /// Use core's nutritional fraction and count equivalent hours until rot conversion.
    fn from((food, minutes): (FoodDef, u32)) -> Self {
        let hours = minutes as f32 / 60.;
        Self {
            fresh: hours < food.fresh_hours,
            fraction: food.freshness(minutes),
            remaining: food.remaining_hours(minutes),
        }
    }
}

impl Freshness {
    /// Start decay at yellow and fade the green channel as nutritional value falls.
    fn color(&self) -> Color {
        if self.fresh {
            Color::srgb(0.2, 0.9, 0.3)
        } else {
            Color::srgb(1., self.fraction, 0.)
        }
    }
}

impl ItemIcons {
    /// Overlay counts on stackable items and show remaining uses against the tool maximum.
    fn draw(
        &self,
        parent: &mut ChildSpawnerCommands<'_>,
        stack: ItemStack,
        content: &ClientContent,
        font: &UiFont,
    ) {
        if let Some(icon) = self.0.get(&stack.item) {
            parent.spawn((
                icon.clone(),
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
        let meter = if let Some(age) = def.food.zip(stack.spoil) {
            let status = Freshness::from(age);
            Some((status.fraction, status.color()))
        } else {
            stack.durability.zip(def.tool).map(|(uses, tool)| {
                let fraction = f32::from(uses) / f32::from(tool.durability);
                (fraction, Color::srgb(1. - fraction, 0.85 * fraction, 0.3))
            })
        };
        if let Some((fraction, color)) = meter {
            parent.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    bottom: px(0),
                    width: px(32),
                    height: px(3),
                    ..default()
                },
                BackgroundColor(Color::BLACK),
                children![(
                    Node {
                        width: percent(100. * fraction),
                        height: percent(100),
                        ..default()
                    },
                    BackgroundColor(color)
                )],
            ));
        }
        // Draw digits last so the freshness track cannot cover their baseline.
        if stack.count > 1 {
            parent.spawn((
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Harness;
    use bevy::{math::DVec3, mesh::VertexAttributeValues};
    use voxelith_core::TintSample;
    use voxelith_mesh::PackedTint;
    use voxelith_protocol::{DroppedItem, ItemPosition};

    /// Sample the fresh plateau and the core decay curve through to expiry.
    #[test]
    fn freshness_bar_colors() {
        let session = Harness::bundled(None);
        let items = &session.0.world().resource::<ClientContent>().0.items;
        let food = items
            .def(items.id("base:blueberry").unwrap())
            .unwrap()
            .food
            .unwrap();
        for (hours, expected) in [
            (0, Color::srgb(0.2, 0.9, 0.3)),
            (72, Color::srgb(1., 1., 0.)),
            (96, Color::srgb(1., 0.5, 0.)),
            (120, Color::srgb(1., 0., 0.)),
        ] {
            let status = Freshness::from((food, hours * 60));
            assert_eq!(status.color(), expected);
            assert!((status.remaining - (120 - hours) as f32).abs() < 0.001);
        }
    }

    /// Compare actual icon colors and dropped vertices to each block's neutral map sample.
    #[test]
    fn tinted_block_icons_use_colormap_default() {
        let mut session = Harness::bundled(None);
        session.0.update();
        for code in [
            "base:leaves-oak",
            "base:leaves-birch",
            "base:soil-high-grass",
        ] {
            let world = session.0.world_mut();
            let content = &world.resource::<ClientContent>().0;
            let item = content.items.id(code).unwrap();
            let block = content
                .blocks
                .def(content.blocks.id(code).unwrap())
                .unwrap();
            let tint = block.tint.unwrap();
            let map = &content.blocks.colormaps()[usize::from(tint.colormap.0)];
            let expected = PackedTint::from(
                map.sample_with(
                    TintSample::builder()
                        .mean_temperature(7.5)
                        .rainfall(0.5)
                        .season(default())
                        .seasonal_temperature(7.5)
                        .build(),
                ),
            );
            let icon = &world.resource::<ItemIcons>().0[&item];
            let [r, g, b] = <[f32; 3]>::from(expected);
            assert_eq!(icon.color, Color::linear_rgb(r, g, b));
            assert_ne!(expected, PackedTint::WHITE);
            // The crop must select the tinted top itself, not a tinted copy of the dirt side.
            let tile =
                image::open(&block.textures[voxelith_core::Face::Up as usize])
                    .unwrap()
                    .into_rgba8();
            let atlas =
                world.resource::<Assets<Image>>().get(&icon.image).unwrap();
            let rect = icon.rect.unwrap();
            assert_eq!(
                rect.size(),
                Vec2::new(tile.width() as f32, tile.height() as f32)
            );
            for (x, y, pixel) in tile.enumerate_pixels() {
                let pos = rect.min.as_uvec2() + UVec2::new(x, y);
                assert_eq!(atlas.pixel_bytes(pos.extend(0)).unwrap(), pixel.0);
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
            let handle = &world.get::<Mesh3d>(entity).unwrap().0;
            let mesh = world.resource::<Assets<Mesh>>().get(handle).unwrap();
            let VertexAttributeValues::Uint32(colors) =
                mesh.attribute(Mesh::ATTRIBUTE_COLOR).unwrap()
            else {
                unreachable!()
            };
            // Soil keeps its untinted base on all faces except the grass top.
            let faces = tint.faces.map(|tinted| {
                [u32::from(if tinted { expected } else { PackedTint::WHITE });
                    4]
            });
            assert_eq!(colors.as_slice(), faces.as_flattened());
        }
    }
}
