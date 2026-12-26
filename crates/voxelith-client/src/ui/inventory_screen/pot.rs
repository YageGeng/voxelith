//! The pot over a fire pit: its slots, what they turn into, and how far that is.
use bevy::{ecs::system::SystemParam, prelude::*, ui::RelativeCursorPosition};
use typed_builder::TypedBuilder;
use voxelith_core::{
    ChestSlots, FoodCategory, ItemStack, MixError, Nourishment, PitTop, Pot,
    SlotRef,
};
use voxelith_protocol::{ChestView, FirePit};

use super::{InventoryScreen, nutrition::GroupIcons};
use crate::{
    ClientInventory,
    chunks::TerrainQuery,
    fires::{ClientFire, PitIndex},
    i18n::{ItemNames, Locale, LocalizedText},
    ui::{Slot, UiFont, palette},
};

/// The pieces of the pot that follow its contents.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub(super) enum PotPart {
    /// The slots, which a finished meal takes away.
    Slots,
    Title,
    Values,
    Track,
    Fill,
    Status,
}

/// The row with all the pieces, which remembers what they show.
#[derive(Component)]
pub(super) struct PotPanel(Option<PotState>);

/// What a portion gives in one group. The label is the last child.
#[derive(Component)]
pub(super) struct PotGroup(FoodCategory);

/// Everything that the texts beside the slots are made from.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct PotState {
    view: ChestView,
    pit: Option<FirePit>,
    lit: bool,
}

/// What the pot tells about itself.
#[derive(TypedBuilder)]
struct PotCard {
    title: String,
    #[builder(default = palette::GOLD)]
    title_color: Color,
    #[builder(default)]
    values: String,
    #[builder(default)]
    food: Nourishment,
    /// How far the meal is, once there is one to wait for.
    #[builder(default)]
    progress: Option<f32>,
    #[builder(default)]
    status: String,
    #[builder(default = palette::MUTED)]
    status_color: Color,
}

impl PotCard {
    const WARNING: Color = Color::srgb(0.85, 0.643, 0.604);

    /// Describe a meal with some portions.
    fn meal(
        meal: &ItemStack,
        names: &ItemNames<'_>,
        progress: f32,
        status: String,
    ) -> Option<Self> {
        let ItemNames { content, locale } = names;
        let food = meal.nourishment(&content.0);
        let args = [
            ("count", meal.count.to_string()),
            (
                "satiety",
                format!("{:.0}", food.as_ref().map_or(0., Nourishment::total)),
            ),
        ];
        // What boils down is no meal, so there are only pieces to count.
        let (key, food) = food
            .map_or(("pot.pieces", Nourishment::default()), |food| {
                ("pot.portions", food)
            });
        Some(
            Self::builder()
                .title(locale.stack(meal, &content.0)?)
                .values(locale.format(key, &args))
                .food(food)
                .progress(Some(progress))
                .status(status)
                .build(),
        )
    }

    /// Say what is still wrong with the ingredients.
    fn invalid(error: MixError, locale: &Locale<'_>) -> Self {
        let waits = matches!(error, MixError::Empty | MixError::NoBase);
        let reason = locale.mix_error(error).to_owned();
        if waits {
            // Nothing is wrong yet.
            return Self::builder()
                .title(reason)
                .title_color(palette::MUTED)
                .build();
        }
        Self::builder()
            .title(locale.text("pot.invalid").to_owned())
            .title_color(palette::TEXT)
            .status(reason)
            .status_color(Self::WARNING)
            .build()
    }
}

impl PotState {
    /// Describe the pot. The slots already show the last click, but the time is the server's.
    fn card(&self, names: &ItemNames<'_>) -> Option<PotCard> {
        let ItemNames { content, locale } = names;
        let top = self.pit.and_then(|pit| pit.top);
        let (slots, cooked) = match top {
            Some(PitTop::Pot(Pot::Meal(meal))) => {
                let serve = locale.text("pot.serve").to_owned();
                return PotCard::meal(&meal, names, 1., serve);
            },
            Some(PitTop::Pot(Pot::Dry(left))) => {
                let take = locale.text("pot.take").to_owned();
                return PotCard::meal(&left, names, 1., take);
            },
            Some(PitTop::Pot(Pot::Empty)) => {
                return Some(
                    PotCard::builder()
                        .title(locale.text("pot.empty").to_owned())
                        .status(locale.text("pot.refill").to_owned())
                        .build(),
                );
            },
            Some(PitTop::Pot(Pot::Raw {
                slots,
                cooked_hours,
            })) => (Some(slots), cooked_hours),
            _ => (None, 0.),
        };
        let [a, b, c, d, ..] = self.view.slots.0;
        let shown: [_; Pot::SLOTS] = [a, b, c, d];
        // Every change starts the time again.
        let cooked = if slots == Some(shown) { cooked } else { 0. };
        Some(match content.0.meals.mix(&shown, &content.0) {
            Ok(meal) => {
                let hours = f64::from(Pot::time(&shown));
                // Whole minutes keep the rounding of the hours out of the tenths.
                let minutes = ((hours - cooked) * 60.).round();
                let left = (minutes / 6.).ceil().max(1.) / 10.;
                let status = if self.lit {
                    let left = [("hours", format!("{left:.1}"))];
                    locale.format("pot.time", &left)
                } else {
                    locale.text("pot.cold").to_owned()
                };
                PotCard::meal(&meal, names, (cooked / hours) as f32, status)?
            },
            Err(error) => PotCard::invalid(error, locale),
        })
    }
}

/// Find the fire pit below the open pot.
#[derive(SystemParam)]
pub(super) struct OpenPit<'w, 's> {
    player: Res<'w, ClientInventory>,
    index: Res<'w, PitIndex>,
    pits: Query<'w, 's, &'static FirePit>,
    terrain: TerrainQuery<'w>,
    fire: Res<'w, ClientFire>,
}

impl OpenPit<'_, '_> {
    /// Gather what the server and the last click say about the pot, while one is open.
    fn state(&self) -> Option<PotState> {
        let view = self.player.chest.filter(|chest| chest.pot.is_some())?;
        let pit = self.index.0.get(&view.pos);
        let cell = self.terrain.cell(view.pos);
        Some(PotState {
            view,
            pit: pit.and_then(|&pit| self.pits.get(pit).ok()).copied(),
            lit: cell.is_some_and(|cell| cell.block == self.fire.content.lit),
        })
    }
}

/// Whatever one of the pieces can change about itself.
type PartData = (
    &'static PotPart,
    &'static mut Node,
    Option<(&'static mut Text, &'static mut TextColor)>,
);

impl PotPart {
    /// Rewrite the texts after a change to the pot or the language, and only then.
    pub(super) fn show(
        open: OpenPit<'_, '_>,
        names: ItemNames<'_>,
        mut parts: Query<'_, '_, PartData, Without<PotGroup>>,
        mut groups: Query<'_, '_, (&PotGroup, &mut Node, &Children)>,
        mut labels: Query<'_, '_, &mut Text, Without<Self>>,
        mut panel: Single<'_, '_, &mut PotPanel>,
    ) {
        // The language can also change while the pot is closed.
        if names.locale.is_changed() {
            panel.0 = None;
        }
        let Some(state) = open.state() else { return };
        if panel.0 == Some(state) {
            return;
        }
        panel.0 = Some(state);
        let Some(card) = state.card(&names) else {
            return;
        };
        let display = |shown| {
            if shown { Display::Flex } else { Display::None }
        };
        for (part, mut node, text) in &mut parts {
            let (line, tint) = match part {
                Self::Slots => {
                    node.display = display(state.view.pot != Some(0));
                    continue;
                },
                Self::Track => {
                    node.display = display(card.progress.is_some());
                    continue;
                },
                Self::Fill => {
                    let done = card.progress.unwrap_or_default();
                    node.width = percent(100. * done.clamp(0., 1.));
                    continue;
                },
                Self::Title => (&card.title, card.title_color),
                Self::Values => (&card.values, palette::TEXT),
                Self::Status => (&card.status, card.status_color),
            };
            node.display = display(!line.is_empty());
            if let Some((mut text, mut color)) = text {
                text.0.clone_from(line);
                color.0 = tint;
            }
        }
        for (group, mut node, children) in &mut groups {
            let gain = card.food.gain(group.0);
            node.display = display(gain >= 1.);
            let label = children.last().copied();
            if let Some(mut text) = label.and_then(|l| labels.get_mut(l).ok()) {
                let name = names.locale.text(group.0.key());
                text.0 = format!("{name} +{gain:.0}");
            }
        }
    }

    /// Build the slots on the left and the card of the meal beside them.
    pub(super) fn spawn(
        parent: &mut ChildSpawnerCommands<'_>,
        font: &UiFont,
        icons: &GroupIcons,
    ) {
        let title = InventoryScreen::heading_style(font);
        parent.spawn((LocalizedText::from("pot.title"), title));
        parent
            .spawn((
                PotPanel(None),
                Node {
                    column_gap: px(18),
                    min_height: px(Slot::span(3)),
                    ..default()
                },
            ))
            .with_children(|row| {
                row.spawn((
                    Self::Slots,
                    Node {
                        column_gap: px(10),
                        ..default()
                    },
                ))
                .with_children(|slots| {
                    let base = ("pot.base", palette::GOLD);
                    Self::pair(slots, font, base, 0);
                    slots.spawn((
                        Text::new("+"),
                        font.at(16.),
                        TextColor(palette::MUTED),
                        Node {
                            // Level with the slots below the labels.
                            margin: UiRect::top(px(28)),
                            ..default()
                        },
                    ));
                    let extras = ("pot.extras", palette::MUTED);
                    Self::pair(slots, font, extras, 2);
                });
                row.spawn(Node {
                    flex_direction: FlexDirection::Column,
                    flex_grow: 1.,
                    // The off-hand and the basket stand on the right in the same rows.
                    max_width: px(Slot::span(4)),
                    row_gap: px(6),
                    ..default()
                })
                .with_children(|card| Self::card(card, font, icons));
            });
    }

    /// Build two slots below what belongs into them.
    fn pair(
        parent: &mut ChildSpawnerCommands<'_>,
        font: &UiFont,
        (label, color): (&'static str, Color),
        first: u8,
    ) {
        parent
            .spawn(Node {
                flex_direction: FlexDirection::Column,
                row_gap: px(4),
                ..default()
            })
            .with_children(|pair| {
                pair.spawn((
                    LocalizedText::from(label),
                    TextLayout::no_wrap(),
                    font.at(12.),
                    TextColor(color),
                ));
                let base = first == 0;
                pair.spawn((
                    Node {
                        column_gap: px(Slot::GAP),
                        padding: UiRect::bottom(px(5)),
                        border: UiRect::bottom(px(1)),
                        ..default()
                    },
                    // The line below the first two tells that they belong together.
                    BorderColor::all(if base {
                        palette::EDGE
                    } else {
                        Color::NONE
                    }),
                ))
                .with_children(|row| {
                    for index in first..first + 2 {
                        let mut slot =
                            Slot::Cell(SlotRef::Chest(index)).spawn(row);
                        slot.insert(RelativeCursorPosition::default());
                        if !base {
                            let faint = palette::DARK.with_alpha(0.58);
                            slot.insert(BackgroundColor(faint));
                        }
                    }
                });
            });
    }

    /// Build the lines that describe the meal.
    fn card(
        card: &mut ChildSpawnerCommands<'_>,
        font: &UiFont,
        icons: &GroupIcons,
    ) {
        let line = |part: Self, size: f32| {
            (
                part,
                Text::default(),
                font.at(size),
                TextColor(palette::GOLD),
                Node::default(),
            )
        };
        card.spawn(line(Self::Title, 17.));
        card.spawn(line(Self::Values, 13.));
        card.spawn(Node {
            flex_wrap: FlexWrap::Wrap,
            column_gap: px(8),
            row_gap: px(2),
            ..default()
        })
        .with_children(|row| {
            for group in FoodCategory::ALL {
                row.spawn((
                    PotGroup(group),
                    Node {
                        display: Display::None,
                        align_items: AlignItems::Center,
                        column_gap: px(4),
                        ..default()
                    },
                ))
                .with_children(|badge| {
                    badge.spawn(icons.bundle(group));
                    badge.spawn((
                        Text::default(),
                        TextLayout::no_wrap(),
                        font.at(12.),
                        TextColor(palette::MUTED),
                    ));
                });
            }
        });
        card.spawn((
            Self::Track,
            Node {
                display: Display::None,
                height: px(8),
                border: UiRect::all(px(1)),
                ..default()
            },
            BorderColor::all(palette::EDGE),
            BackgroundColor(palette::DARK.with_alpha(0.9)),
            children![(
                Self::Fill,
                Node {
                    height: percent(100),
                    ..default()
                },
                BackgroundColor(Color::srgb(0.784, 0.573, 0.259)),
            )],
        ));
        card.spawn(line(Self::Status, 13.));
    }
}

// The slots of a pot are the first ones of any open container.
const _: () = assert!(Pot::SLOTS <= ChestSlots::LEN);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ClientContent, tests::Harness};
    use voxelith_core::{BlockPos, ChunkPos, ChunkStorage, InventoryAction};

    impl Harness {
        /// Read the lines of the open pot that are on the screen.
        fn pot_lines(&mut self) -> Vec<String> {
            let world = self.0.world_mut();
            let mut lines = world.query::<(&PotPart, &Node, &Text)>();
            let mut groups = world.query::<(&PotGroup, &Node, &Children)>();
            let mut texts = Vec::new();
            for (_, node, text) in lines.iter(world) {
                if node.display != Display::None {
                    texts.push(text.0.clone());
                }
            }
            for (_, node, children) in groups.iter(world) {
                if node.display != Display::None {
                    let label = world.get::<Text>(*children.last().unwrap());
                    texts.push(label.unwrap().0.clone());
                }
            }
            texts
        }

        /// Read how much of the bar is full, while there is one.
        fn pot_progress(&mut self) -> Option<f32> {
            let world = self.0.world_mut();
            let mut parts = world.query::<(&PotPart, &Node)>();
            let node = |wanted| {
                let mut parts = parts.iter(world);
                parts.find(|(part, _)| **part == wanted).unwrap().1.clone()
            };
            let mut node = node;
            let track = node(PotPart::Track);
            let Val::Percent(done) = node(PotPart::Fill).width else {
                return None;
            };
            (track.display != Display::None).then_some(done)
        }
    }

    /// The card follows the slots at once and the time of the server, down to the last bowl.
    #[test]
    fn a_pot_describes_its_meal() {
        let mut session = Harness::bundled(None);
        session.focus();
        let content = session.0.world().resource::<ClientContent>().0.clone();
        let pos = BlockPos(IVec3::X);
        let id = |code: &str| content.blocks.id(code).unwrap();
        let lit = ChunkStorage::Uniform(id("base:fire-pit-lit"));
        session.send_layer(ChunkPos(IVec3::ZERO), lit);
        let world = session.0.world_mut();
        world.insert_resource(crate::i18n::Lang::bundled());
        world.resource_mut::<crate::Settings>().language = "zh_cn".into();
        let pit = FirePit::builder()
            .pos(pos)
            .fuel_minutes(60)
            .top(Some(PitTop::Pot(Pot::WATER)))
            .build();
        let pit = world.spawn(pit).id();
        let view = |slots: ChestSlots, open| {
            ChestView::builder()
                .pos(pos)
                .block(id("base:fire-pit-lit"))
                .slots(slots)
                .pot(Some(open))
                .build()
        };
        session.player().chest = Some(view(ChestSlots::default(), 4));
        session.0.update();
        let screen = *session.0.world().resource::<InventoryScreen>();
        assert_eq!(screen, InventoryScreen::Pot);
        assert_eq!(session.pot_lines(), ["放入两份底料"]);
        assert_eq!(session.pot_progress(), None);

        // The last click counts before the server has answered.
        let mut slots = [None; 4];
        for (slot, code) in
            slots
                .iter_mut()
                .zip(["grain", "grain", "carrot", "blueberry"])
        {
            *slot = session.stack(&format!("base:{code}"), 4);
        }
        let portion = content.meals.mix(&slots, &content).unwrap();
        let food = portion.nourishment(&content).unwrap();
        let values = format!("4 份 · 每份饱食 {:.0}", food.total());
        let gains = [
            FoodCategory::Vegetable,
            FoodCategory::Grain,
            FoodCategory::Fruit,
        ]
        .map(|group| {
            let name = match group {
                FoodCategory::Vegetable => "蔬菜",
                FoodCategory::Grain => "谷物",
                _ => "水果",
            };
            format!("{name} +{:.0}", food.gain(group))
        });
        session.player().chest = Some(view(slots.into(), 4));
        for (cooked, status, done) in [
            // The server still knows nothing of the ingredients.
            (None, "还要煮 1.3 小时", 0.),
            (Some(0.65), "还要煮 0.7 小时", 50.),
        ] {
            if let Some(cooked_hours) = cooked {
                let world = session.0.world_mut();
                world.get_mut::<FirePit>(pit).unwrap().top =
                    Some(PitTop::Pot(Pot::Raw {
                        slots,
                        cooked_hours,
                    }));
            }
            session.0.update();
            let mut expected =
                vec!["蓝莓胡萝卜粥".to_owned(), values.clone(), status.into()];
            expected.extend(gains.clone());
            assert_eq!(session.pot_lines(), expected);
            let shown = session.pot_progress().unwrap();
            assert!((shown - done).abs() < 0.1, "{shown}");
        }

        // Every further portion adds exactly a tenth.
        for (count, left) in
            (1..).zip(["1.0", "1.1", "1.2", "1.3", "1.4", "1.5"])
        {
            let slots = slots.map(|slot| Some(ItemStack { count, ..slot? }));
            let world = session.0.world_mut();
            world.get_mut::<FirePit>(pit).unwrap().top =
                Some(PitTop::Pot(Pot::Raw {
                    slots,
                    cooked_hours: 0.,
                }));
            session.player().chest = Some(view(slots.into(), 4));
            session.0.update();
            let status = format!("还要煮 {left} 小时");
            assert!(session.pot_lines().contains(&status), "{count}");
        }

        // What does not cook says why.
        let mut wrong = slots;
        wrong[3] = session.stack("base:blueberry", 2);
        session.player().chest = Some(view(wrong.into(), 4));
        session.0.update();
        assert_eq!(
            session.pot_lines(),
            ["这样煮不成", "用到的每一格都要放一样多"]
        );
        assert_eq!(session.pot_progress(), None);

        // A finished meal has no slots left, and neither has an empty pot.
        session.player().chest = Some(view(ChestSlots::default(), 0));
        for (pot, lines) in [
            (
                Pot::Meal(ItemStack {
                    count: 1,
                    ..portion
                }),
                ["蓝莓胡萝卜粥", "用空碗来盛"],
            ),
            (Pot::Empty, ["锅是空的", "把锅拿下来重新装水，再放上火塘"]),
        ] {
            let world = session.0.world_mut();
            world.get_mut::<FirePit>(pit).unwrap().top = Some(PitTop::Pot(pot));
            session.0.update();
            let shown = session.pot_lines();
            assert!(lines.iter().all(|line| shown.iter().any(|s| s == line)));
            let world = session.0.world_mut();
            let mut parts = world.query::<(&PotPart, &Node)>();
            let (_, slots) = parts
                .iter(world)
                .find(|(part, _)| **part == PotPart::Slots)
                .unwrap();
            assert_eq!(slots.display, Display::None);
        }

        // The next session can find the same pot.
        let last = session.pot_lines();
        session.rebuild_inventory();
        assert_ne!(session.pot_lines(), last);
        session.0.update();
        assert_eq!(session.pot_lines(), last);
        // The language changes while nobody looks into it.
        let open = session.player().chest.take();
        session.0.update();
        let settings = session.0.world_mut();
        settings.resource_mut::<crate::Settings>().language = "en_us".into();
        session.0.update();
        session.player().chest = open;
        session.0.update();
        assert_eq!(session.pot_lines()[0], "The pot is empty");
        session.player().chest = None;
        session.0.update();
        let screen = *session.0.world().resource::<InventoryScreen>();
        assert!(!screen.is_open());
    }

    /// A client fills the pot by the same rules as the server, without waiting for it.
    #[test]
    fn a_pot_predicts_its_slots() {
        let mut session = Harness::with_ui(Harness::stores());
        let content = session.0.world().resource::<ClientContent>().0.clone();
        let carrots = session.stack("base:carrot", 9);
        let roasted = session.stack("base:roasted-bolete", 2);
        let mut view = session.chest_view("base:fire-pit", 1).unwrap();
        view.pot = Some(4);
        let mut player = session.player();
        player.chest = Some(view);
        player.inventory.hotbar[0] = carrots;
        player.inventory.hotbar[1] = roasted;
        for slot in 0..2 {
            let store = InventoryAction::Click {
                slot: SlotRef::Hotbar(slot),
                button: voxelith_core::ClickButton::Left,
                shift: true,
            };
            player.act(store, &content);
        }
        let slots = player.chest.unwrap().slots.0;
        assert_eq!(slots[0].unwrap().count, 6);
        assert!(slots[4..].iter().all(Option::is_none));
        assert_eq!(player.inventory.hotbar[1], roasted);
        let left = player.inventory.hotbar[0].map_or(0, |stack| stack.count);
        let stored = slots.iter().flatten().map(|s| s.count).sum::<u16>();
        assert_eq!(left + stored, 9);
    }
}
