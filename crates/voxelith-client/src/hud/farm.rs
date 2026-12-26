//! Show how a field is doing: the soil, its water, the crop, and why nothing grows.
use bevy::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::{Crop, FarmStall, Fertility};

use crate::{
    i18n::ItemNames,
    interaction::Aim,
    ui::{Embedded, UiFont, palette},
};

/// One line of pictures and numbers below the block-name label.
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
}

/// Everything that the line says about one field.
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
}

impl FarmLine {
    /// Sum up the field under the crosshair, if there is one.
    fn new(aim: &Aim, names: &ItemNames<'_>) -> Option<Self> {
        let Aim::Field {
            block, above, view, ..
        } = *aim
        else {
            return None;
        };
        let blocks = &names.content.0.blocks;
        let fertility = match blocks.def(block)?.fertility()? {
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
        Some(
            Self::builder()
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
    /// A reason to act, but no alarm.
    const TROUBLE: Color = Color::srgb(0.851, 0.643, 0.604);
    const GAP: Val = Val::Px(6.);

    /// Lay out the line, which takes no room until the crosshair finds a field.
    pub(super) fn spawn(
        column: &mut ChildSpawnerCommands<'_>,
        font: &UiFont,
        images: &mut Assets<Image>,
    ) {
        let [soil, drop, sprout] = [
            &include_bytes!("../../../../assets/ui/farm_fertility.png")[..],
            include_bytes!("../../../../assets/ui/farm_moisture.png"),
            include_bytes!("../../../../assets/ui/farm_growth.png"),
        ]
        .map(|bytes| {
            (
                ImageNode::new(Embedded(bytes).load(images)),
                Node {
                    width: px(16),
                    height: px(16),
                    flex_shrink: 0.,
                    ..default()
                },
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
                padding: UiRect::axes(px(14), px(8)),
                ..row()
            },
            BackgroundColor(palette::HUD.with_alpha(0.8)),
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
        ));
    }

    /// Follow the crosshair, and write only what has changed.
    pub(super) fn update(
        aim: Res<'_, Aim>,
        names: ItemNames<'_>,
        mut panel: Single<'_, '_, &mut Node, (With<Self>, Without<FarmPart>)>,
        mut rows: Query<'_, '_, (&FarmPart, &mut Node), Without<Text>>,
        mut texts: Query<'_, '_, (&FarmPart, &mut Text, &mut TextColor)>,
    ) {
        if !aim.is_changed() && !names.locale.is_changed() {
            return;
        }
        let shown = |shown| if shown { Display::Flex } else { Display::None };
        let line = FarmLine::new(&aim, &names);
        let display = shown(line.is_some());
        if panel.display != display {
            panel.display = display;
        }
        let Some(line) = line else { return };
        for (part, mut node) in &mut rows {
            let display = shown(match part {
                FarmPart::Growth => line.stage.is_some(),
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
                    (locale.text(line.fertility).to_owned(), palette::TEXT)
                },
                FarmPart::Moisture => (
                    line.moisture
                        .map_or_else(|| "—".into(), |it| format!("{it}%")),
                    if line.stall == Some(FarmStall::Dry) {
                        Self::TROUBLE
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
                _ => {
                    let key = line.stall.map_or("", |stall| match stall {
                        FarmStall::Salt => "farm.salt",
                        FarmStall::Cold => "farm.cold",
                        FarmStall::Hot => "farm.hot",
                        FarmStall::Dry => "farm.dry",
                    });
                    (locale.text(key).to_owned(), Self::TROUBLE)
                },
            };
            text.set_if_neq(Text(words));
            color.set_if_neq(TextColor(tone));
        }
    }
}

#[cfg(test)]
mod tests {
    use voxelith_core::{BlockPos, CellState};
    use voxelith_protocol::FarmView;

    use super::*;
    use crate::{
        ClientContent,
        hud::{SelectionPanel, SelectionText},
    };

    impl FarmPanel {
        /// Read the line in its order, without the pieces that take no room.
        fn read(app: &mut App) -> Option<String> {
            let world = app.world_mut();
            let mut found = world.query_filtered::<Entity, With<Self>>();
            let panel = found.single(world).expect("one line");
            Self::collect(world, panel).map(|words| words.join(" "))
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
        let content = app.world().resource::<ClientContent>().0.clone();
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
                    view: view
                        .map(|(moisture, stall)| FarmView { moisture, stall }),
                    watered: true,
                });
                app.update();
                assert_eq!(FarmPanel::read(&mut app).unwrap(), expected);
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
}
