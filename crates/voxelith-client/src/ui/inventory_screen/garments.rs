//! The panel beside the backpack with the clothes, and how warm the player is in them.
use bevy::prelude::*;
use voxelith_core::{GarmentSlot, SlotRef};

use super::{Frame, InventoryScreen, Section};
use crate::{
    ClientContent, ClientInventory,
    hud::WarmthPanel,
    i18n::LocalizedText,
    ui::{Embedded, UiFont, palette},
    vitals::LocalVitals,
};

/// The panel itself, above a basket on the back.
#[derive(Component)]
pub(super) struct GarmentPanel;

/// The numbers below the slots.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub(super) enum GarmentPart {
    /// How warm the player feels, all things together.
    Felt,
    /// What the clothes add to that.
    Warmth,
}

impl GarmentPanel {
    /// Build the panel with one slot for each part of the body, side by side.
    pub(super) fn spawn(
        parent: &mut ChildSpawnerCommands<'_>,
        font: &UiFont,
        images: &mut Assets<Image>,
    ) {
        parent
            .spawn((
                Self,
                Frame,
                // It comes and goes with the slots of the player.
                Section::Storage,
                Node {
                    flex_direction: FlexDirection::Column,
                    width: px(172),
                    margin: UiRect::right(px(12)),
                    padding: UiRect::all(px(14)),
                    border: UiRect::all(px(2)),
                    row_gap: px(8),
                    ..default()
                },
                BorderColor::all(palette::EDGE),
                BackgroundColor(palette::PANEL.with_alpha(0.95)),
            ))
            .with_children(|panel| {
                panel.spawn((
                    LocalizedText::from("garment.title"),
                    InventoryScreen::heading_style(font),
                ));
                let small = |text: &'static str| {
                    (
                        LocalizedText::from(text),
                        TextLayout::no_wrap(),
                        font.at(12.),
                        TextColor(palette::MUTED),
                    )
                };
                panel
                    .spawn(Node {
                        justify_content: JustifyContent::SpaceBetween,
                        ..default()
                    })
                    .with_children(|row| {
                for (index, part) in (0..).zip(GarmentSlot::ALL) {
                    let (label, outline) = match part {
                        GarmentSlot::Upper => (
                            "garment.upper",
                            &include_bytes!(
                                "../../../../../assets/ui/garment_upper.png"
                            )[..],
                        ),
                        GarmentSlot::Lower => (
                            "garment.lower",
                            &include_bytes!(
                                "../../../../../assets/ui/garment_lower.png"
                            )[..],
                        ),
                        GarmentSlot::Armor => (
                            "garment.armor",
                            &include_bytes!(
                                "../../../../../assets/ui/garment_armor.png"
                            )[..],
                        ),
                    };
                    let outline = Embedded(outline).load(images);
                    row.spawn(Node {
                        flex_direction: FlexDirection::Column,
                        align_items: AlignItems::Center,
                        row_gap: px(4),
                        ..default()
                    })
                    .with_children(|part| {
                        let slot = SlotRef::Garment(index);
                        InventoryScreen::outlined_slot(part, slot, outline);
                        part.spawn(small(label));
                    });
                }
                    });
                panel.spawn((
                    Node {
                        height: px(1),
                        ..default()
                    },
                    BackgroundColor(palette::EDGE.with_alpha(0.6)),
                ));
                for (label, part) in [
                    ("garment.felt", GarmentPart::Felt),
                    ("garment.warmth", GarmentPart::Warmth),
                ] {
                    panel
                        .spawn(Node {
                            justify_content: JustifyContent::SpaceBetween,
                            align_items: AlignItems::Center,
                            ..default()
                        })
                        .with_children(|line| {
                            line.spawn(small(label));
                            line.spawn((
                                part,
                                Text::default(),
                                TextLayout::no_wrap(),
                                font.at(13.),
                                TextColor(palette::MUTED),
                            ));
                        });
                }
            });
    }

    /// Keep the numbers of the panel up to date, even while it is closed.
    pub(super) fn show(
        content: Res<'_, ClientContent>,
        player: Res<'_, ClientInventory>,
        local: Res<'_, LocalVitals>,
        fresh: Query<'_, '_, (), Added<GarmentPart>>,
        mut parts: Query<'_, '_, (&GarmentPart, &mut Text, &mut TextColor)>,
    ) {
        // Neither of them changes from one frame to the next.
        if !player.is_changed() && !local.is_changed() && fresh.is_empty() {
            return;
        }
        for (part, mut text, mut color) in &mut parts {
            let (words, tone) = match part {
                GarmentPart::Felt => {
                    // Nobody feels the cold in the creative mode.
                    match local.meters.as_ref().and_then(|vitals| vitals.felt) {
                        None => ("—".to_owned(), palette::MUTED),
                        Some(felt) => {
                            let tone = if felt < 0. {
                                WarmthPanel::CHILL
                            } else if felt < WarmthPanel::CHILLY {
                                WarmthPanel::FROST
                            } else {
                                palette::TEXT
                            };
                            (format!("{felt:.0} °C"), tone)
                        },
                    }
                },
                GarmentPart::Warmth => {
                    let warmth = player.inventory.warmth(&content.0);
                    let tone = if warmth > 0. {
                        palette::GOLD
                    } else {
                        palette::MUTED
                    };
                    // Worn clothes lose their warmth bit by bit.
                    (format!("+{}", (warmth * 10.).round() / 10.), tone)
                },
            };
            text.set_if_neq(Text(words));
            color.set_if_neq(TextColor(tone));
        }
    }
}

#[cfg(test)]
mod tests {
    use voxelith_core::{ItemStack, Vitals};

    use super::*;
    use crate::tests::Harness;

    /// The panel adds up what the player wears, and thin clothes count for less.
    #[test]
    fn clothes_add_up() {
        let mut session = Harness::with_inventory();
        let content = session.0.world().resource::<ClientContent>().0.clone();
        let garment = |code: &str, hours| {
            let item = content.items.id(code).unwrap();
            let stack = ItemStack::builder().item(item).count(1);
            Some(stack.durability(Some(hours)).build())
        };
        for (garments, felt, expected) in [
            ([None; 3], None, ["—", "+0"]),
            (
                [garment("base:reed-coat", 240), None, None],
                Some(-4.),
                ["-4 °C", "+3"],
            ),
            (
                [
                    garment("base:flax-shirt", 480),
                    garment("base:reed-leggings", 90),
                    // Armour warms nobody.
                    garment("base:wooden-armor", 80),
                ],
                Some(6.),
                ["6 °C", "+3.5"],
            ),
        ] {
            session.player().inventory.garments = garments;
            let mut vitals = Vitals::fresh();
            vitals.felt = felt;
            let world = session.0.world_mut();
            world.resource_mut::<LocalVitals>().meters = Some(vitals);
            session.0.update();
            let world = session.0.world_mut();
            let mut parts = world.query::<(&GarmentPart, &Text)>();
            let texts: Vec<_> =
                parts.iter(world).map(|(_, text)| text.0.clone()).collect();
            assert_eq!(texts, expected);
        }
    }
}
