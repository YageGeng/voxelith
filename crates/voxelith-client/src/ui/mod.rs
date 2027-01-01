//! Shared controls and item visuals for menus, the HUD and the inventory overlay.
mod death_screen;
// Slot presentation only needs the negotiated image nodes.
mod icons;
mod inventory_screen;
pub(crate) mod palette;
mod vitals;
mod widgets;

use inventory_screen::SpreadPreview;
pub(crate) use inventory_screen::{
    InventoryPlugin, InventoryScreen, OpenScreen,
};

pub(crate) use icons::ItemIcons;
use icons::LowMeter;

use crate::session::SessionResources;
use bevy::{
    camera::visibility::VisibilitySystems,
    prelude::*,
    text::{FontCx, FontSource},
    ui::{RelativeCursorPosition, ui_layout_system},
};
use death_screen::DeathScreen;
pub(crate) use vitals::VitalBar;
use voxelith_core::{FoodDef, ItemId, ItemStack, Quality, SlotRef, TradeSide};
pub(crate) use widgets::{Embedded, ScrollTrack, Style};

use crate::{ClientContent, ClientInventory, ClientSet, ClientState};

/// Show something by a condition. A hidden node keeps its place, one without a display gives
/// it up.
pub(crate) trait Shown {
    /// Choose between the usual state and nothing.
    fn shown(shown: bool) -> Self;
}

impl Shown for Display {
    /// Take part in the layout of a row or column, or give up the place.
    fn shown(shown: bool) -> Self {
        if shown { Self::Flex } else { Self::None }
    }
}

impl Shown for Visibility {
    /// Follow the parent, or stay out of sight.
    fn shown(shown: bool) -> Self {
        if shown { Self::Inherited } else { Self::Hidden }
    }
}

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
                // Bevy forgets the file of a font that no new text has used for a while. Without
                // this it reads another copy, although older texts still hold the first one,
                // and every copy leaves its own glyph textures behind for good.
                fonts.source_cache.make_shared();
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
        Self::register_vitals(app);
        app.session_cleanup::<ItemIcons>()
            .init_resource::<UiFont>()
            .add_systems(OnEnter(ClientState::Playing), ItemIcons::load)
            .add_systems(
                Update,
                DeathScreen::sync
                    .before(ClientSet::Input)
                    .run_if(in_state(ClientState::Playing)),
            )
            // Paint the prompt on its first frame and menus even outside a session.
            .add_systems(Update, Style::paint.after(DeathScreen::sync))
            .add_systems(
                PostUpdate,
                ScrollTrack::sync
                    .after(ui_layout_system)
                    .before(VisibilitySystems::VisibilityPropagate),
            )
            .add_systems(
                Update,
                (Slot::refresh, LowMeter::pulse)
                    .chain()
                    .in_set(ClientSet::Present),
            );
    }
}

/// A slot's source stays fixed while prediction and reconciliation change its contents.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Slot {
    Cell(SlotRef),
    Creative(ItemId),
    /// A finished piece that a blank can turn into.
    Shape(ItemId),
    /// A line in the list of a trader, with what changes hands at once.
    Offer {
        side: TradeSide,
        item: ItemId,
        count: u16,
        quality: Quality,
    },
    Cursor,
}

#[derive(Component, Default)]
// The HUD observes this same preview-aware stack after slot refresh.
pub(crate) struct Displayed(pub(crate) Option<ItemStack>);

impl Slot {
    pub const SIZE: f32 = 40.;
    pub(crate) const GAP: f32 = 4.;
    /// The distance from one slot to the next.
    pub(crate) const PITCH: f32 = Self::SIZE + Self::GAP;

    /// Measure a row of slots, which has no gap after the last one.
    pub(crate) fn span(count: u8) -> f32 {
        f32::from(count) * Self::PITCH - Self::GAP
    }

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
            entity.insert(BackgroundColor(palette::DARK.with_alpha(0.88)));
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
            Self::Creative(item) | Self::Shape(item) => Some(
                ItemStack::builder()
                    .item(item)
                    .count(1)
                    .spoil(content.0.items.def(item)?.food.map(|_| 0))
                    .build(),
            ),
            Self::Offer {
                item,
                count,
                quality,
                ..
            } => ItemStack::fresh(item, count, &content.0)
                .map(|it| it.of_quality(quality, &content.0)),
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
                palette::GOLD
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

    /// The numbers on a map change every few frames. The font behind them must stay the same one
    /// for as long as any text uses it, or each change would leave new glyph textures behind.
    #[test]
    fn a_font_in_use_is_never_read_again() {
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(&file, "any bytes will do").unwrap();
        let source = fontique::SourceInfo::new(
            fontique::SourceId::new(),
            fontique::SourceKind::Path(file.path().into()),
        );
        let mut world = World::new();
        world.init_resource::<FontCx>();
        world.init_resource::<UiFont>();
        let mut fonts = world.resource_mut::<FontCx>();
        let used = fonts.source_cache.get(&source).unwrap();
        for _ in 0..3 {
            fonts.source_cache.prune(0, false);
        }
        let again = fonts.source_cache.get(&source).unwrap();
        assert_eq!(used.id(), again.id());
    }
}
