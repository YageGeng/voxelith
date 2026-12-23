//! Shared item visuals for the HUD and the inventory overlay.
mod death_screen;
// Slot presentation only needs the negotiated image nodes.
mod icons;
mod inventory_screen;
mod vitals;

use inventory_screen::SpreadPreview;
pub(crate) use inventory_screen::{InventoryPlugin, InventoryScreen};

use icons::ItemIcons;

use crate::session::SessionResources;
use bevy::{
    prelude::*,
    text::{FontCx, FontSource},
    ui::RelativeCursorPosition,
};
use death_screen::DeathScreen;
pub(crate) use vitals::VitalBar;
use voxelith_core::{FoodDef, ItemId, ItemStack, SlotRef};

use crate::{ClientContent, ClientInventory, ClientSet, ClientState};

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
                        .run_if(not(crate::Paused::is_paused)),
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

/// A slot's source stays fixed while prediction and reconciliation change its contents.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Slot {
    Cell(SlotRef),
    Creative(ItemId),
    Cursor,
}

#[derive(Component, Default)]
// The HUD observes this same preview-aware stack after slot refresh.
pub(crate) struct Displayed(pub(crate) Option<ItemStack>);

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
        match self {
            Self::Cell(slot) => player.stack(slot, &content.0),
            // Give food previews a fresh age while keeping tool wear off the palette.
            Self::Creative(item) => Some(
                ItemStack::builder()
                    .item(item)
                    .count(1)
                    .spoil(content.0.items.def(item)?.food.map(|_| 0))
                    .build(),
            ),
            Self::Cursor => player.inventory.cursor,
        }
    }

    /// Rebuild only changed stacks, retaining stable slot entities for pointer hit testing.
    fn refresh(
        mut commands: Commands<'_, '_>,
        // A drag shows its split before anything is sent.
        (player, preview): (Res<'_, ClientInventory>, Res<'_, SpreadPreview>),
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
            if !player.is_changed()
                && !preview.is_changed()
                && !shown.is_added()
            {
                continue;
            }
            let stack =
                slot.stack(preview.0.as_ref().unwrap_or(&player), &content);
            if shown.0 == stack {
                continue;
            }
            let mut cell = commands.entity(entity);
            shown.0 = stack;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Harness;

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
}
