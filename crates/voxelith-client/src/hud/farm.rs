//! Show how a field is doing: the soil, its water and nutrients, the crop, and why nothing
//! grows.
use bevy::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::{Crop, Farm, FarmStall, Fertility, Glut, Nutrient};

use super::Insight;
use crate::{
    ClientInventory,
    i18n::ItemNames,
    interaction::Aim,
    ui::{Embedded, Shown, UiFont, palette},
};

/// Two lines of pictures and numbers below the block-name label.
#[derive(Component)]
pub(super) struct FarmPanel;

/// The pieces of the line that follow the crosshair.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub(super) enum FarmPart {
    Fertility,
    Moisture,
    /// Everything about the crop, which fallow land goes without.
    Growth,
    Stage,
    /// The reason with the dot in front of it.
    Trouble,
    Stall,
    /// The second line, which waits for the record of the soil.
    Nutrients,
    /// By the order of [`Nutrient`].
    Level(usize),
    /// How much the soil can hold of each.
    Limit,
    /// What this crop has too little of, with the dot in front of it.
    Hunger,
    Lack,
}

/// Everything that the lines say about one field.
#[derive(PartialEq, Debug, TypedBuilder)]
struct FarmLine {
    fertility: &'static str,
    /// Not known until the record of the soil arrives.
    #[builder(default)]
    moisture: Option<u8>,
    /// Counted from one.
    #[builder(default)]
    stage: Option<u8>,
    ripe: bool,
    #[builder(default)]
    stall: Option<FarmStall>,
    #[builder(default)]
    nutrients: Option<[u8; 3]>,
    /// For all nutrients, and what ash adds to it for potassium.
    limit: (f32, u8),
    #[builder(default)]
    lack: Option<Nutrient>,
    /// How many degrees glass adds.
    glass: u8,
    /// Compost is still at work.
    fed: bool,
    /// Why the soil refuses the fertilizer in the hand.
    #[builder(default)]
    glut: Option<Glut>,
}

impl FarmLine {
    /// Sum up the field under the crosshair, if there is one.
    fn new(
        (aim, insight): (&Aim, &Insight),
        names: &ItemNames<'_>,
        player: &ClientInventory,
    ) -> Option<Self> {
        let Aim::Field { block, above, .. } = *aim else {
            return None;
        };
        // The soil and its record can arrive in different frames.
        let view = match *insight {
            Insight::Farm(view) => Some(view),
            _ => None,
        };
        let blocks = &names.content.0.blocks;
        let soil = blocks.def(block)?.fertility()?;
        let fertility = match soil {
            Fertility::Poor => "farm.poor",
            Fertility::Low => "farm.low",
            Fertility::Medium => "farm.medium",
            Fertility::High => "farm.high",
        };
        let plant = above.occupant();
        let crop = blocks.crop(plant);
        let stage = crop.and_then(|crop| crop.stage(plant));
        let ripe = crop.is_some_and(|crop| crop.is_ripe(plant));
        // Whatever is ripe has nothing left to wait for. Salt is news before the seed is lost.
        let stall = view.and_then(|view| view.stall).filter(|&stall| {
            !ripe && (stage.is_some() || stall == FarmStall::Salt)
        });
        let lack = crop.filter(|_| !ripe).zip(view).and_then(|(crop, view)| {
            Farm::lacks(crop, view.nutrients.map(f32::from))
        });
        let ash = view.map_or(0, |view| view.ash);
        let items = &names.content.0.items;
        let mut hands = player.inventory.hands().into_iter();
        let fertilizer = hands.find_map(|slot| {
            items.def(player.inventory.held(slot)?.item)?.fertilizer
        });
        let glut = fertilizer.zip(view).and_then(|(fertilizer, view)| {
            fertilizer.glut(view.feed.map(f32::from), view.ash.into())
        });
        Some(
            Self::builder()
                .nutrients(view.map(|view| view.nutrients))
                .limit((soil.nutrients(), ash))
                .lack(lack.map(|(nutrient, _)| nutrient))
                .glass(view.map_or(0, |view| view.glass))
                .fed(view.is_some_and(|view| view.feed != [0; 3]))
                .glut(glut)
                .fertility(fertility)
                .moisture(view.map(|view| view.moisture))
                .stage(stage.map(|stage| stage + 1))
                .ripe(ripe)
                .stall(stall)
                .build(),
        )
    }
}

impl FarmPanel {
    const GAP: Val = Val::Px(6.);

    /// Lay out the lines, which take no room until the crosshair finds a field.
    pub(super) fn spawn(
        column: &mut ChildSpawnerCommands<'_>,
        font: &UiFont,
        images: &mut Assets<Image>,
    ) {
        let [soil, drop, sprout, leaf, flower, root] = [
            &include_bytes!("../../../../assets/ui/farm_fertility.png")[..],
            include_bytes!("../../../../assets/ui/farm_moisture.png"),
            include_bytes!("../../../../assets/ui/farm_growth.png"),
            include_bytes!("../../../../assets/ui/farm_nitrogen.png"),
            include_bytes!("../../../../assets/ui/farm_phosphorus.png"),
            include_bytes!("../../../../assets/ui/farm_potassium.png"),
        ]
        .map(|bytes| {
            (
                ImageNode::new(Embedded(bytes).load(images)),
                Embedded::beside_text(),
            )
        });
        let row = || Node {
            align_items: AlignItems::Center,
            column_gap: Self::GAP,
            ..default()
        };
        let text = |part| {
            (
                part,
                Text::default(),
                font.at(15.),
                TextColor(palette::TEXT),
            )
        };
        let dot = || (Text::new("·"), font.at(15.), TextColor(palette::MUTED));
        column.spawn((
            Self,
            Node {
                display: Display::None,
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: px(4),
                padding: UiRect::axes(px(14), px(8)),
                ..default()
            },
            BackgroundColor(palette::HUD.with_alpha(0.8)),
            children![
                (
                    row(),
                    children![
                        soil,
                        text(FarmPart::Fertility),
                        dot(),
                        drop,
                        text(FarmPart::Moisture),
                        (
                            FarmPart::Growth,
                            row(),
                            children![dot(), sprout, text(FarmPart::Stage)],
                        ),
                        (
                            FarmPart::Trouble,
                            row(),
                            children![dot(), text(FarmPart::Stall)],
                        ),
                    ],
                ),
                (
                    FarmPart::Nutrients,
                    row(),
                    children![
                        leaf,
                        text(FarmPart::Level(0)),
                        flower,
                        text(FarmPart::Level(1)),
                        root,
                        text(FarmPart::Level(2)),
                        text(FarmPart::Limit),
                        (
                            FarmPart::Hunger,
                            row(),
                            children![dot(), text(FarmPart::Lack)],
                        ),
                    ],
                ),
            ],
        ));
    }

    /// Follow the crosshair, and write only what has changed.
    pub(super) fn update(
        (aim, insight): (Res<'_, Aim>, Res<'_, Insight>),
        player: Res<'_, ClientInventory>,
        names: ItemNames<'_>,
        mut panel: Single<'_, '_, &mut Node, (With<Self>, Without<FarmPart>)>,
        mut rows: Query<'_, '_, (&FarmPart, &mut Node), Without<Text>>,
        mut texts: Query<'_, '_, (&FarmPart, &mut Text, &mut TextColor)>,
    ) {
        if !aim.is_changed()
            && !insight.is_changed()
            && !player.is_changed()
            && !names.locale.is_changed()
        {
            return;
        }
        let shown = Display::shown;
        let line = FarmLine::new((&aim, &insight), &names, &player);
        let display = shown(line.is_some());
        if panel.display != display {
            panel.display = display;
        }
        let Some(line) = line else { return };
        for (part, mut node) in &mut rows {
            let display = shown(match part {
                FarmPart::Growth => line.stage.is_some(),
                FarmPart::Nutrients => line.nutrients.is_some(),
                FarmPart::Hunger => {
                    line.glut.is_some() || line.lack.is_some() || line.fed
                },
                _ => line.stall.is_some(),
            });
            if node.display != display {
                node.display = display;
            }
        }
        let locale = &names.locale;
        for (part, mut text, mut color) in &mut texts {
            let (words, tone) = match part {
                FarmPart::Fertility => {
                    let soil = locale.text(line.fertility).to_owned();
                    let words = if line.glass > 0 {
                        let args = [
                            ("soil", soil),
                            ("degrees", line.glass.to_string()),
                        ];
                        locale.format("farm.glass", &args)
                    } else {
                        soil
                    };
                    (words, palette::TEXT)
                },
                FarmPart::Moisture => (
                    line.moisture
                        .map_or_else(|| "—".into(), |it| format!("{it}%")),
                    if line.stall == Some(FarmStall::Dry) {
                        palette::TROUBLE
                    } else {
                        palette::TEXT
                    },
                ),
                FarmPart::Stage if line.ripe => {
                    (locale.text("farm.ripe").to_owned(), palette::GOLD)
                },
                FarmPart::Stage => (
                    line.stage.map_or_else(String::new, |stage| {
                        format!("{stage}/{}", Crop::STAGES)
                    }),
                    palette::TEXT,
                ),
                FarmPart::Level(index) => {
                    let level = line.nutrients.and_then(|it| {
                        Some((*Nutrient::ALL.get(*index)?, *it.get(*index)?))
                    });
                    let Some((nutrient, level)) = level else {
                        continue;
                    };
                    let name = locale.text(nutrient.key());
                    let tone = if f32::from(level) < Farm::HUNGRY {
                        palette::TROUBLE
                    } else {
                        palette::TEXT
                    };
                    (format!("{name} {level}"), tone)
                },
                FarmPart::Limit => {
                    let (most, ash) = line.limit;
                    let more = if ash > 0 {
                        format!("/ {most} (+{ash})")
                    } else {
                        format!("/ {most}")
                    };
                    (more, palette::MUTED)
                },
                // Whoever is about to spread something hears first why it does not work.
                FarmPart::Lack => match (line.glut, line.lack) {
                    (Some(glut), _) => {
                        let key = match glut {
                            Glut::Feed => "farm.glut.feed",
                            Glut::Ash => "farm.glut.ash",
                        };
                        (locale.text(key).to_owned(), palette::TROUBLE)
                    },
                    (None, Some(nutrient)) => {
                        let name = locale.text(nutrient.key()).to_owned();
                        let args = [("nutrient", name)];
                        (locale.format("farm.lacks", &args), palette::TROUBLE)
                    },
                    (None, None) => {
                        (locale.text("farm.fed").to_owned(), palette::MUTED)
                    },
                },
                _ => {
                    let key = line.stall.map_or("", |stall| match stall {
                        FarmStall::Salt => "farm.salt",
                        FarmStall::Cold => "farm.cold",
                        FarmStall::Hot => "farm.hot",
                        FarmStall::Dry => "farm.dry",
                    });
                    (locale.text(key).to_owned(), palette::TROUBLE)
                },
            };
            text.set_if_neq(Text(words));
            color.set_if_neq(TextColor(tone));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use voxelith_core::{BlockPos, CellState, ItemStack};
    use voxelith_protocol::FarmView;

    use super::*;
    use crate::{
        ClientContent,
        hud::selection::{SelectionPanel, SelectionText},
    };

    impl FarmPanel {
        /// Read the lines in their order, without the pieces that take no room.
        fn read(app: &mut App) -> Option<String> {
            let world = app.world_mut();
            let mut found = world.query_filtered::<Entity, With<Self>>();
            let panel = found.single(world).expect("one panel");
            if world.get::<Node>(panel)?.display == Display::None {
                return None;
            }
            let rows = world.get::<Children>(panel)?.iter();
            let rows = rows.filter_map(|row| Self::collect(world, row));
            Some(rows.map(|row| row.join(" ")).collect::<Vec<_>>().join("\n"))
        }

        /// Gather the visible words below one node.
        fn collect(world: &World, node: Entity) -> Option<Vec<String>> {
            let entity = world.entity(node);
            if entity.get::<Node>()?.display == Display::None {
                return None;
            }
            if let Some(text) = entity.get::<Text>() {
                return Some(vec![text.0.clone()]);
            }
            let children = entity.get::<Children>().into_iter().flatten();
            Some(
                children
                    .filter_map(|&child| Self::collect(world, child))
                    .flatten()
                    .collect(),
            )
        }
    }

    /// Every state of a field has its words, and a wild plant has only a name and a state.
    #[test]
    fn a_field_tells_how_it_does() {
        let mut app = SelectionPanel::selection_app();
        app.add_systems(Update, FarmPanel::update);
        app.update();
        assert_eq!(FarmPanel::read(&mut app), None);
        let content = Arc::clone(&app.world().resource::<ClientContent>().0);
        let id =
            |code: &str| content.blocks.id(&format!("base:{code}")).unwrap();
        let soil = BlockPos(IVec3::ZERO);
        use FarmStall::{Cold, Dry, Salt};
        for (block, above, view, zh, en) in [
            (
                "medium",
                "crop-grain-4",
                Some((75, None)),
                "中 · 75% · 4/6",
                "Medium · 75% · 4/6",
            ),
            (
                "high",
                "crop-grain-6",
                Some((100, Some(Cold))),
                "高 · 100% · 成熟",
                "High · 100% · Ripe",
            ),
            (
                "poor",
                "crop-carrot-2",
                Some((8, Some(Dry))),
                "贫瘠 · 8% · 2/6 · 停长：太干",
                "Poor · 8% · 2/6 · Stopped: dry",
            ),
            (
                "low",
                "crop-flax-1",
                Some((50, Some(FarmStall::Hot))),
                "低 · 50% · 1/6 · 停长：太热",
                "Low · 50% · 1/6 · Stopped: hot",
            ),
            // Fallow land waits for a seed, and only salt would waste it.
            ("low", "", Some((0, Some(Dry))), "低 · 0%", "Low · 0%"),
            (
                "low",
                "",
                Some((0, Some(Salt))),
                "低 · 0% · 停长：盐水",
                "Low · 0% · Stopped: salt water",
            ),
            ("low", "crop-dead", None, "低 · —", "Low · —"),
        ] {
            for (language, expected) in [("zh_cn", zh), ("en_us", en)] {
                let world = app.world_mut();
                world.resource_mut::<crate::Settings>().language =
                    language.into();
                let above = if above.is_empty() {
                    voxelith_core::BlockId::AIR
                } else {
                    id(above)
                };
                world.insert_resource(Aim::Field {
                    pos: soil,
                    soil,
                    block: id(&format!("farmland-{block}")),
                    above: CellState::from(above),
                    watered: true,
                });
                world.insert_resource(view.map_or(
                    Insight::None,
                    |(moisture, stall)| {
                        let view = FarmView::builder()
                            .moisture(moisture)
                            .stall(stall)
                            .nutrients([50; 3])
                            .build();
                        Insight::Farm(view)
                    },
                ));
                app.update();
                let lines = FarmPanel::read(&mut app).unwrap();
                assert_eq!(lines.lines().next(), Some(expected));
                // Nothing is known about the nutrients before the record arrives.
                assert_eq!(
                    lines.lines().count(),
                    1 + usize::from(view.is_some())
                );
            }
        }
        for (ripe, language, expected) in [
            (true, "zh_cn", "野胡萝卜 · 可采"),
            (false, "zh_cn", "野胡萝卜 · 幼苗"),
            (true, "en_us", "Wild Carrot · ripe"),
            (false, "en_us", "Wild Carrot · young"),
        ] {
            let world = app.world_mut();
            world.resource_mut::<crate::Settings>().language = language.into();
            world.insert_resource(Aim::Wild {
                pos: soil,
                name: id("wild-carrot"),
                ripe,
            });
            app.update();
            assert_eq!(FarmPanel::read(&mut app), None);
            let world = app.world_mut();
            let mut label =
                world.query_filtered::<&Text, With<SelectionText>>();
            assert_eq!(label.single(world).unwrap().0, expected);
        }
    }

    /// The second line tells what is in the soil, and what the crop on it misses.
    #[test]
    fn a_field_tells_its_nutrients() {
        let mut app = SelectionPanel::selection_app();
        app.add_systems(Update, FarmPanel::update);
        app.update();
        let content = Arc::clone(&app.world().resource::<ClientContent>().0);
        let id =
            |code: &str| content.blocks.id(&format!("base:{code}")).unwrap();
        let soil = BlockPos(IVec3::ZERO);
        for (held, above, nutrients, ash, feed, zh, en) in [
            (
                "",
                "crop-grain-4",
                [60, 10, 20],
                0,
                [0; 3],
                "氮 60 磷 10 钾 20 / 65",
                "Nitrogen 60 Phosphorus 10 Potassium 20 / 65",
            ),
            // Grain takes nitrogen only, and the lack of it matters more than the compost.
            (
                "",
                "crop-grain-4",
                [12, 0, 70],
                8,
                [20, 20, 0],
                "氮 12 磷 0 钾 70 / 65 (+8) · 缺氮，长得慢",
                "Nitrogen 12 Phosphorus 0 Potassium 70 / 65 (+8) \
                 · Short of Nitrogen, grows slowly",
            ),
            // A ripe crop is done with it.
            (
                "",
                "crop-grain-6",
                [12, 0, 60],
                0,
                [0; 3],
                "氮 12 磷 0 钾 60 / 65",
                "Nitrogen 12 Phosphorus 0 Potassium 60 / 65",
            ),
            (
                "",
                "",
                [12, 0, 60],
                0,
                [20, 20, 0],
                "氮 12 磷 0 钾 60 / 65 · 肥料还在起效",
                "Nitrogen 12 Phosphorus 0 Potassium 60 / 65 · Fertilizer at work",
            ),
            // Two pieces of compost are the most, and so are four of ash.
            (
                "compost",
                "crop-grain-4",
                [12, 0, 60],
                0,
                [21, 21, 0],
                "氮 12 磷 0 钾 60 / 65 · 前两份还没放完，过几天再施",
                "Nitrogen 12 Phosphorus 0 Potassium 60 / 65 \
                 · The last fertilizer still lies there, wait some days",
            ),
            (
                "ash",
                "",
                [60, 60, 60],
                20,
                [0; 3],
                "氮 60 磷 60 钾 60 / 65 (+20) · 草木灰已经加满",
                "Nitrogen 60 Phosphorus 60 Potassium 60 / 65 (+20) \
                 · The soil takes no more ash",
            ),
        ] {
            for (language, expected) in [("zh_cn", zh), ("en_us", en)] {
                let world = app.world_mut();
                world.resource_mut::<crate::Settings>().language =
                    language.into();
                let above = if above.is_empty() {
                    voxelith_core::BlockId::AIR
                } else {
                    id(above)
                };
                world.insert_resource(Aim::Field {
                    pos: soil,
                    soil,
                    block: id("farmland-medium"),
                    above: CellState::from(above),
                    watered: false,
                });
                world.insert_resource(Insight::Farm(
                    FarmView::builder()
                        .moisture(50)
                        .nutrients(nutrients)
                        .ash(ash)
                        .feed(feed)
                        .build(),
                ));
                let item = content.items.id(&format!("base:{held}"));
                let hand =
                    item.and_then(|item| ItemStack::fresh(item, 1, &content));
                let mut player =
                    app.world_mut().resource_mut::<ClientInventory>();
                player.inventory.hotbar[0] = hand;
                app.update();
                let lines = FarmPanel::read(&mut app).unwrap();
                assert_eq!(lines.lines().nth(1), Some(expected));
            }
        }
    }
}
