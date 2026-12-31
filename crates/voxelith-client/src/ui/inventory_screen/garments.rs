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
    /// What all layers of armor together take off a blow.
    Guard,
    /// And what their weight costs.
    Slows,
    Hunger,
}

impl GarmentPanel {
    /// The clothes stand above the armor, which has one more part.
    const COLUMNS: u16 = GarmentSlot::ARMOR.len() as u16;

    /// Build the panel with one slot for each part of the body, and the numbers below them.
    pub(super) fn spawn(
        parent: &mut ChildSpawnerCommands<'_>,
        font: &UiFont,
        images: &mut Assets<Image>,
    ) {
        parent
            .spawn((
                Self,
                // It comes and goes with the slots of the player.
                Section::Storage,
                Frame::side(Node {
                    width: px(172),
                    margin: UiRect::right(px(12)),
                    // It has to fit above a basket beside the main panel.
                    padding: UiRect::axes(px(14), px(10)),
                    row_gap: px(4),
                    ..default()
                }),
            ))
            .with_children(|panel| {
                panel.spawn((
                    LocalizedText::from("garment.title"),
                    InventoryScreen::heading_style(font),
                ));
                Self::slots(panel, font, images);
                panel.spawn(Frame::rule());
                Self::numbers(panel, font);
            });
    }

    /// Write a small label.
    fn label(font: &UiFont, key: &'static str) -> impl Bundle {
        (
            LocalizedText::from(key),
            TextLayout::no_wrap(),
            font.at(12.),
            TextColor(palette::MUTED),
        )
    }

    /// Lay out the slots with their names, the clothes in the first row and the layers of armor
    /// from the inside outwards in the second one.
    fn slots(
        panel: &mut ChildSpawnerCommands<'_>,
        font: &UiFont,
        images: &mut Assets<Image>,
    ) {
        let grid = Node {
            display: Display::Grid,
            grid_template_columns: RepeatedGridTrack::flex(Self::COLUMNS, 1.),
            row_gap: px(3),
            ..default()
        };
        panel.spawn(grid).with_children(|grid| {
            for (index, part) in (0..).zip(GarmentSlot::ALL) {
                let outline = match part {
                    GarmentSlot::Upper => &include_bytes!(
                        "../../../../../assets/ui/garment_upper.png"
                    )[..],
                    GarmentSlot::Lower => &include_bytes!(
                        "../../../../../assets/ui/garment_lower.png"
                    )[..],
                    // Their names tell the layers apart.
                    GarmentSlot::Lining
                    | GarmentSlot::Mail
                    | GarmentSlot::Plate => &include_bytes!(
                        "../../../../../assets/ui/garment_armor.png"
                    )[..],
                };
                let outline = Embedded(outline).load(images);
                let grid_column = if part == GarmentSlot::Lining {
                    GridPlacement::start(1)
                } else {
                    GridPlacement::auto()
                };
                grid.spawn(Node {
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    row_gap: px(1),
                    grid_column,
                    ..default()
                })
                .with_children(|cell| {
                    let slot = SlotRef::Garment(index);
                    InventoryScreen::outlined_slot(cell, slot, outline);
                    cell.spawn(Self::label(font, part.key()));
                });
            }
        });
    }

    /// List what everything on the body does together, one number to a line.
    fn numbers(panel: &mut ChildSpawnerCommands<'_>, font: &UiFont) {
        let lines = Node {
            flex_direction: FlexDirection::Column,
            ..default()
        };
        panel.spawn(lines).with_children(|lines| {
            for (label, part) in [
                ("garment.felt", GarmentPart::Felt),
                ("garment.warmth", GarmentPart::Warmth),
                ("garment.guard", GarmentPart::Guard),
                ("garment.slows", GarmentPart::Slows),
                ("garment.hunger", GarmentPart::Hunger),
            ] {
                lines
                    .spawn(Node {
                        justify_content: JustifyContent::SpaceBetween,
                        align_items: AlignItems::Center,
                        ..default()
                    })
                    .with_children(|line| {
                        line.spawn(Self::label(font, label));
                        line.spawn((
                            part,
                            Text::default(),
                            TextLayout::no_wrap(),
                            font.at(12.),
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
        let armor = player.inventory.armor(&content.0);
        // Nobody has to look at a cost that there is not.
        let cost = |share: f32| {
            let tone = if share > 0. {
                WarmthPanel::CHILL
            } else {
                palette::MUTED
            };
            (format!("{}%", (share * 100.).round()), tone)
        };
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
                    let wet = local.meters.as_ref();
                    let wet = wet.map_or(0., |vitals| vitals.wetness);
                    let warmth = player.inventory.warmth(wet, &content.0);
                    let tone = if warmth > 0. {
                        palette::GOLD
                    } else {
                        palette::MUTED
                    };
                    // Worn clothes lose their warmth bit by bit.
                    (format!("+{}", (warmth * 10.).round() / 10.), tone)
                },
                GarmentPart::Guard => match armor {
                    None => ("—".to_owned(), palette::MUTED),
                    Some(armor) => {
                        let share = (armor.share * 100.).round();
                        let words = format!("{} + {share}%", armor.flat);
                        (words, palette::GOLD)
                    },
                },
                GarmentPart::Slows => cost(armor.map_or(0., |it| it.slows)),
                GarmentPart::Hunger => cost(armor.map_or(0., |it| it.hunger)),
            };
            text.set_if_neq(Text(words));
            color.set_if_neq(TextColor(tone));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use voxelith_core::{ItemStack, Vitals};

    use super::*;
    use crate::tests::Harness;

    /// The panel adds up what the player wears. Thin clothes count for less, and so does armor
    /// without enough beneath it.
    #[test]
    fn clothes_add_up() {
        let mut session = Harness::with_inventory();
        let content =
            Arc::clone(&session.0.world().resource::<ClientContent>().0);
        let garment = |code: &str, hours| {
            let item = content.items.id(code).unwrap();
            let stack = ItemStack::builder().item(item).count(1);
            Some(stack.durability(Some(hours)).build())
        };
        for (garments, felt, expected) in [
            ([None; 5], None, ["—", "+0", "—", "0%", "0%"]),
            (
                [garment("base:reed-coat", 240), None, None, None, None],
                Some(-4.),
                ["-4 °C", "+3", "—", "0%", "0%"],
            ),
            (
                [
                    garment("base:flax-shirt", 480),
                    garment("base:reed-leggings", 90),
                    None,
                    None,
                    // Wood warms nobody, and weighs nothing.
                    garment("base:wooden-armor", 80),
                ],
                Some(6.),
                ["6 °C", "+3.5", "0.5 + 20%", "0%", "0%"],
            ),
            (
                [
                    None,
                    None,
                    None,
                    garment("base:tin-bronze-chain-armor", 9),
                    garment("base:iron-plate-armor", 9),
                ],
                Some(6.),
                ["6 °C", "+0", "2 + 34%", "10%", "15%"],
            ),
            (
                [
                    None,
                    None,
                    garment("base:leather-armor", 9),
                    garment("base:tin-bronze-chain-armor", 9),
                    garment("base:iron-plate-armor", 9),
                ],
                Some(6.),
                ["6 °C", "+0", "2 + 45%", "15%", "20%"],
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

    /// Every name and every number stays in the panel, in both languages and next to each other.
    #[test]
    fn labels_stay_in_their_panel() {
        let (mut session, _, _) = Harness::with_catalog();
        let suit = [
            "base:wool-coat",
            "base:wool-trousers",
            "base:leather-armor",
            "base:tin-bronze-chain-armor",
            "base:iron-plate-armor",
        ]
        .map(|code| session.stack(code, 1));
        session.player().inventory.garments = suit;
        for language in ["zh_cn", "en_us"] {
            let mut settings =
                session.0.world_mut().resource_mut::<crate::Settings>();
            settings.language = language.into();
            session.0.update();
            session.0.update();
            let panel = session.area::<GarmentPanel>();
            let world = session.0.world_mut();
            let root = world.query_filtered::<Entity, With<GarmentPanel>>();
            let root = { root }.single(world).unwrap();
            let mut below = world.query::<&Children>();
            let below = below.query(world);
            let nodes: Vec<_> = below.iter_descendants(root).collect();
            let texts = nodes.into_iter().filter_map(|node| {
                let text = world.get::<Text>(node)?;
                let area = Harness::rect(
                    world.get::<ComputedNode>(node)?,
                    world.get::<bevy::ui::UiGlobalTransform>(node)?,
                );
                Some((text.0.clone(), area))
            });
            let texts: Vec<_> = texts.collect();
            // The title, five slots, and a name with a number in each of five lines.
            assert_eq!(texts.len(), 1 + 5 + 10, "{texts:?}");
            for (index, (text, area)) in texts.iter().enumerate() {
                let shown = panel.intersect(*area).size();
                assert!(shown.abs_diff_eq(area.size(), 0.1), "{text}");
                for (other, rect) in &texts[..index] {
                    let common = area.intersect(*rect).inflate(-0.02);
                    assert!(common.is_empty(), "{text} {other}");
                }
            }
        }
    }
}
