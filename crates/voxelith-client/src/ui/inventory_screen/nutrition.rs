//! The panel beside the backpack that tells how well the player has eaten lately.
use bevy::prelude::*;
use voxelith_core::{FoodCategory, GameMode, Nutrition, Vitals};

use super::{Frame, InventoryScreen};
use crate::{
    ClientInventory,
    i18n::LocalizedText,
    ui::{Embedded, Shown, UiFont, palette},
    vitals::LocalVitals,
};

/// The pictures of the groups, in the order of [`FoodCategory::ALL`].
pub(super) struct GroupIcons([Handle<Image>; FoodCategory::ALL.len()]);

impl GroupIcons {
    /// Upload the pictures once for each session.
    pub(super) fn load(images: &mut Assets<Image>) -> Self {
        Self(
            [
                &include_bytes!(
                    "../../../../../assets/ui/nutrition_protein.png"
                )[..],
                include_bytes!(
                    "../../../../../assets/ui/nutrition_vegetable.png"
                ),
                include_bytes!("../../../../../assets/ui/nutrition_grain.png"),
                include_bytes!("../../../../../assets/ui/nutrition_fruit.png"),
                include_bytes!("../../../../../assets/ui/nutrition_dairy.png"),
            ]
            .map(|bytes| Embedded(bytes).load(images)),
        )
    }

    /// Show one picture without scaling its pixels.
    pub(super) fn bundle(&self, group: FoodCategory) -> impl Bundle + use<> {
        (
            ImageNode::new(
                self.0.get(group as usize).cloned().unwrap_or_default(),
            ),
            Node {
                width: px(16),
                height: px(16),
                flex_shrink: 0.,
                ..default()
            },
        )
    }
}

/// The panel itself, only for players who have to eat. It remembers what it shows.
#[derive(Component)]
pub(super) struct NutritionPanel(Option<Nutrition>);

/// The pieces that follow the vitals.
#[derive(Component, Clone, Copy)]
pub(super) enum NutritionPart {
    /// The frame of a bar, which turns gold at the goal.
    Track(FoodCategory),
    Fill(FoodCategory),
    Level(FoodCategory),
    Limit,
}

/// Whatever one of the pieces can change about itself.
type PartData = (
    &'static NutritionPart,
    &'static mut Node,
    Option<&'static mut BorderColor>,
    Option<(&'static mut Text, &'static mut TextColor)>,
);

impl NutritionPanel {
    /// Choose a quiet color for a bar. The picture and the name tell the groups apart.
    fn color(group: FoodCategory) -> Color {
        match group {
            FoodCategory::Protein => Color::srgb(0.698, 0.451, 0.408),
            FoodCategory::Vegetable => Color::srgb(0.455, 0.627, 0.384),
            FoodCategory::Grain => Color::srgb(0.761, 0.62, 0.322),
            FoodCategory::Fruit => Color::srgb(0.643, 0.4, 0.494),
            FoodCategory::Dairy => Color::srgb(0.784, 0.761, 0.69),
        }
    }

    /// Show the panel next to the backpack of a survival player, and refresh it whenever the
    /// numbers have changed.
    pub(super) fn show(
        screen: Res<'_, InventoryScreen>,
        player: Res<'_, ClientInventory>,
        local: Res<'_, LocalVitals>,
        panel: Single<'_, '_, (&mut Self, &mut Node), Without<NutritionPart>>,
        mut parts: Query<'_, '_, PartData>,
    ) {
        let (mut panel, mut frame) = panel.into_inner();
        let vitals = local.meters.as_ref().filter(|_| {
            *screen == InventoryScreen::Backpack
                && player.mode == GameMode::Survival
        });
        let display = Display::shown(vitals.is_some());
        if frame.display != display {
            frame.display = display;
        }
        let Some(vitals) = vitals else { return };
        // The limit of the health follows from the same numbers.
        if panel.0.replace(vitals.nutrition) == Some(vitals.nutrition) {
            return;
        }
        for (part, mut node, border, text) in &mut parts {
            let level = |group| vitals.nutrition.get(group);
            let good = |group| level(group) >= Nutrition::GOAL;
            match *part {
                NutritionPart::Track(group) => {
                    if let Some(mut border) = border {
                        *border = BorderColor::all(if good(group) {
                            palette::GOLD
                        } else {
                            palette::EDGE
                        });
                    }
                },
                NutritionPart::Fill(group) => {
                    node.width =
                        percent(100. * (level(group) / Nutrition::MAX) as f32);
                },
                NutritionPart::Level(group) => {
                    if let Some((mut text, mut color)) = text {
                        let mark = if good(group) { " ✓" } else { "" };
                        text.0 = format!("{:.0}{mark}", level(group).floor());
                        color.0 = if good(group) {
                            palette::GOLD
                        } else {
                            palette::MUTED
                        };
                    }
                },
                NutritionPart::Limit => {
                    if let Some((mut text, mut color)) = text {
                        let limit = vitals.max_health();
                        let bonus = limit - Vitals::BASE_HEALTH;
                        text.0 =
                            format!("{limit:.1} / {:.1}", Vitals::MOST_HEALTH);
                        color.0 = palette::TEXT;
                        if bonus > 0. {
                            text.0.push_str(&format!(" (+{bonus:.1})"));
                            color.0 = palette::GOLD;
                        }
                    }
                },
            }
        }
    }

    /// Build the panel, whose bars stay hidden until the first vitals arrive.
    pub(super) fn spawn(
        parent: &mut ChildSpawnerCommands<'_>,
        font: &UiFont,
        icons: &GroupIcons,
    ) {
        parent
            .spawn((
                Self(None),
                Frame,
                Node {
                    display: Display::None,
                    flex_direction: FlexDirection::Column,
                    width: px(232),
                    margin: UiRect::left(px(12)),
                    padding: UiRect::all(px(16)),
                    border: UiRect::all(px(2)),
                    row_gap: px(8),
                    ..default()
                },
                BorderColor::all(palette::EDGE),
                BackgroundColor(palette::PANEL.with_alpha(0.95)),
            ))
            .with_children(|panel| {
                panel.spawn((
                    LocalizedText::from("nutrition.title"),
                    InventoryScreen::heading_style(font),
                ));
                let values = [
                    ("goal", Nutrition::GOAL.to_string()),
                    ("health", Vitals::NUTRITION_HEALTH.to_string()),
                ];
                let rule = LocalizedText::from("nutrition.rule");
                panel.spawn((
                    values.into_iter().fold(rule, |rule, (name, value)| {
                        rule.with(name, value)
                    }),
                    font.at(12.),
                    TextColor(palette::MUTED),
                ));
                for group in FoodCategory::ALL {
                    panel
                        .spawn(Node {
                            align_items: AlignItems::Center,
                            column_gap: px(8),
                            ..default()
                        })
                        .with_children(|row| {
                            row.spawn(icons.bundle(group));
                            row.spawn(Node {
                                flex_direction: FlexDirection::Column,
                                flex_grow: 1.,
                                row_gap: px(2),
                                ..default()
                            })
                            .with_children(|bar| Self::bar(bar, font, group));
                        });
                }
                panel.spawn((
                    Node {
                        height: px(1),
                        ..default()
                    },
                    BackgroundColor(palette::EDGE.with_alpha(0.6)),
                ));
                Self::line(
                    panel,
                    font,
                    ("nutrition.health", palette::MUTED),
                    NutritionPart::Limit,
                );
            });
    }

    /// Put a name on the left and its number on the right.
    fn line(
        parent: &mut ChildSpawnerCommands<'_>,
        font: &UiFont,
        (label, color): (&'static str, Color),
        value: NutritionPart,
    ) {
        parent
            .spawn(Node {
                justify_content: JustifyContent::SpaceBetween,
                ..default()
            })
            .with_children(|line| {
                line.spawn((
                    LocalizedText::from(label),
                    TextLayout::no_wrap(),
                    font.at(13.),
                    TextColor(color),
                ));
                line.spawn((
                    value,
                    Text::default(),
                    TextLayout::no_wrap(),
                    font.at(13.),
                    TextColor(palette::MUTED),
                    Node::default(),
                ));
            });
    }

    /// Build the bar of a group with the mark of the goal in it.
    fn bar(
        parent: &mut ChildSpawnerCommands<'_>,
        font: &UiFont,
        group: FoodCategory,
    ) {
        let label = (group.key(), palette::TEXT);
        Self::line(parent, font, label, NutritionPart::Level(group));
        parent.spawn((
            NutritionPart::Track(group),
            Node {
                height: px(8),
                border: UiRect::all(px(1)),
                ..default()
            },
            BorderColor::all(palette::EDGE),
            BackgroundColor(palette::DARK.with_alpha(0.9)),
            children![
                (
                    NutritionPart::Fill(group),
                    Node {
                        height: percent(100),
                        ..default()
                    },
                    BackgroundColor(Self::color(group)),
                ),
                (
                    Node {
                        position_type: PositionType::Absolute,
                        left: percent(Nutrition::GOAL as f32),
                        top: px(-2),
                        bottom: px(-2),
                        width: px(2),
                        ..default()
                    },
                    BackgroundColor(palette::TEXT.with_alpha(0.75)),
                ),
            ],
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Harness;
    use voxelith_protocol::{PlayerName, ReplicatedVitals};

    impl NutritionPart {
        /// Read every number on the panel, from the first group to the limit.
        fn texts(world: &mut World) -> Vec<String> {
            let mut texts = world.query::<(&Self, &Text)>();
            texts.iter(world).map(|(_, text)| text.0.clone()).collect()
        }
    }

    /// The panel belongs to the backpack of a player who has to eat, and marks what is enough.
    #[test]
    fn panel_tells_what_is_enough() {
        let mut session = Harness::with_inventory();
        let world = session.0.world_mut();
        let mut vitals = Vitals::fresh();
        vitals.nutrition.0 = [0., 86.9, 80., 79., 100.];
        world.spawn((
            PlayerName("Player".into()),
            ReplicatedVitals(vitals.clone()),
        ));
        let mut panel = world.query_filtered::<&Node, With<NutritionPanel>>();
        for (mode, display) in [
            (GameMode::Creative, Display::None),
            (GameMode::Survival, Display::Flex),
        ] {
            session.player().mode = mode;
            session.0.update();
            session.0.update();
            let world = session.0.world();
            assert_eq!(panel.single(world).unwrap().display, display);
        }
        let world = session.0.world_mut();
        assert_eq!(
            NutritionPart::texts(world),
            ["0", "86 ✓", "80 ✓", "79", "100 ✓", "22.5 / 27.5 (+7.5)"]
        );
        let mut parts = world.query::<(&NutritionPart, &Node, &BorderColor)>();
        for (part, node, border) in parts.iter(world) {
            match *part {
                NutritionPart::Fill(group) => {
                    let level = vitals.nutrition.get(group) as f32;
                    assert_eq!(node.width, percent(level));
                },
                NutritionPart::Track(group) => {
                    let good = vitals.nutrition.get(group) >= 80.;
                    assert_eq!(border.top == palette::GOLD, good);
                },
                _ => {},
            }
        }
        // The next session begins with the same numbers and has to show them again.
        session.rebuild_inventory();
        *session.0.world_mut().resource_mut::<InventoryScreen>() =
            InventoryScreen::Backpack;
        session.0.update();
        let world = session.0.world_mut();
        assert_eq!(
            NutritionPart::texts(world).last().unwrap(),
            "22.5 / 27.5 (+7.5)"
        );
        // A chest needs the room for other things.
        session.player().chest = session.chest_view("base:chest", 1);
        session.0.update();
        let world = session.0.world();
        assert_eq!(panel.single(world).unwrap().display, Display::None);
    }
}
