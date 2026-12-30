//! The bar over the map that tells what the colors of the readings mean and chooses their ore.
use std::borrow::Cow;

use bevy::{prelude::*, ui_widgets::Activate};

use super::MapPage;
use crate::{
    i18n::LocalizedText,
    map::{art::Kit, chart::Chart, easel::OreChoice},
    prospecting::Prospecting,
    ui::{Shown, Style, palette},
};

/// The bar over the map with the ores that the readings can be about. It stands for one version
/// of the readings and for the chosen ore.
#[derive(Component, Default)]
pub(super) struct OreBar(Option<(u64, Option<String>)>);

/// Shows only one ore on the map, or the richest one of each place.
#[derive(Component, Clone, PartialEq, Eq, Debug)]
pub(super) struct OreButton(Option<String>);

impl OreButton {
    /// Show what the button stands for from now on.
    fn press(
        event: On<'_, '_, Activate>,
        buttons: Query<'_, '_, &Self>,
        mut page: ResMut<'_, MapPage>,
    ) {
        if let Ok(Self(ore)) = buttons.get(event.entity) {
            page.ore.clone_from(ore);
        }
    }
}

impl OreBar {
    /// Offer one button for each ore that any reading knows, and explain the colors.
    pub(super) fn offer(
        mut commands: Commands<'_, '_>,
        (mut page, chart): (ResMut<'_, MapPage>, Res<'_, Chart>),
        kit: Kit<'_>,
        bar: Single<'_, '_, (Entity, &mut Self, &mut Visibility)>,
    ) {
        let (bar, mut shown, mut visibility) = bar.into_inner();
        visibility.set_if_neq(Visibility::shown(page.readings));
        if !page.readings {
            return;
        }
        // A new reading can take the last sign of an ore away.
        if page
            .ore
            .as_ref()
            .is_some_and(|ore| chart.ores().all(|it| it != ore))
        {
            page.ore = None;
        }
        let version = chart.prospected();
        let old = shown.0.as_ref();
        if old.is_some_and(|(old, ore)| *old == version && *ore == page.ore) {
            return;
        }
        shown.0 = Some((version, page.ore.clone()));
        commands
            .entity(bar)
            .despawn_children()
            .with_children(|bar| {
                if chart.readings.is_empty() {
                    kit.remark(bar, "map.no_readings", palette::TEXT);
                    return;
                }
                let ores = chart.ores().map(|ore| Some(ore.to_owned()));
                for ore in std::iter::once(None).chain(ores) {
                    kit.choice(bar, OreButton(ore), &page.ore);
                }
                for (key, color) in
                    Prospecting::LEVELS.into_iter().zip(OreChoice::RAMP)
                {
                    let [red, green, blue] = color;
                    kit.remark(bar, key, Color::srgb_u8(red, green, blue));
                }
            });
    }
}

impl Kit<'_> {
    /// Add a short text with a color of its own.
    fn remark(
        &self,
        bar: &mut ChildSpawnerCommands<'_>,
        key: &'static str,
        color: Color,
    ) {
        // Dark colors need an edge to show at all.
        bar.spawn((
            Pickable::IGNORE,
            BackgroundColor(palette::HUD.with_alpha(0.8)),
            Node {
                align_items: AlignItems::Center,
                column_gap: px(5),
                padding: UiRect::axes(px(6), px(4)),
                ..default()
            },
        ))
        .with_children(|remark| {
            if color != palette::TEXT {
                remark.spawn((
                    BackgroundColor(color),
                    BorderColor::all(palette::EDGE),
                    Node {
                        width: px(11),
                        height: px(11),
                        border: UiRect::all(px(1)),
                        ..default()
                    },
                ));
            }
            remark
                .spawn((LocalizedText::from(key), self.font.at(MapPage::TEXT)));
        });
    }

    /// Add the button for one ore, or the one for the richest of each place.
    fn choice(
        &self,
        bar: &mut ChildSpawnerCommands<'_>,
        ore: OreButton,
        chosen: &Option<String>,
    ) {
        let node = Node {
            height: px(26),
            padding: UiRect::horizontal(px(8)),
            align_items: AlignItems::Center,
            border: UiRect::all(px(1)),
            ..default()
        };
        let label = match &ore.0 {
            None => LocalizedText::from("map.richest"),
            Some(ore) => LocalizedText::from(Cow::Owned(format!("ore.{ore}"))),
        };
        let style = if ore.0 == *chosen {
            Style::Selected
        } else {
            Style::Normal
        };
        Style::button(bar, ore, true, node, |button| {
            button.spawn((
                label,
                self.font.at(MapPage::TEXT),
                TextLayout::no_wrap(),
                Pickable::IGNORE,
            ));
        })
        .insert(style)
        .observe(OreButton::press);
    }
}

#[cfg(test)]
mod tests {
    use bevy::math::DVec2;
    use voxelith_core::{
        Findings, MapRule, OreSign, Reading, Readings, SampleFit,
    };
    use voxelith_protocol::{NewReading, ProspectNews, ReadingList};

    use super::*;
    use crate::map::{
        art::MapArt, easel::Easel, page::tools::Tool, tests::Desk,
    };

    /// Every reading is a dot in the color of its richest ore, or of the chosen one, and the
    /// pointer brings up all of its numbers.
    #[test]
    fn readings_show_on_the_map() {
        let reading = |x, z, signs: &[(&str, u8)]| {
            let sign = |&(ore, density): &(&str, u8)| OreSign {
                ore: ore.to_owned(),
                density,
                odds: u16::from(density),
            };
            Reading {
                pos: IVec2::new(x, z),
                signs: signs.iter().map(sign).collect(),
            }
        };
        let mut desk = Desk::new(MapRule::Full);
        desk.tap(KeyCode::KeyM);
        let empty = "还没有读数。用探矿镐采三块岩石，读数就会记在这里";
        assert!(!desk.texts().contains(&empty.to_owned()));
        desk.activate(Tool::Readings);
        assert!(desk.texts().contains(&empty.to_owned()));
        let old = reading(40, 0, &[("native-copper", 90), ("coal", 30)]);
        let mut list = Readings::default();
        list.insert(old);
        // Many screens away, where no dot may answer to the pointer.
        list.insert(reading(48_040, 0, &[("silver", 80)]));
        let world = desk.0.0.world_mut();
        world.write_message(ReadingList(list));
        for (z, kept) in [(80, true), (160, false)] {
            let new = NewReading::builder()
                .samples(3)
                .fit(SampleFit::Good)
                .findings(Findings::Whole(reading(40, z, &[("malachite", 10)])))
                .kept(kept)
                .build();
            world.write_message(ProspectNews::Density(new));
        }
        for _ in 0..3 {
            desk.0.0.update();
        }
        let texts = desk.texts();
        for name in ["最多的", "自然铜", "孔雀石", "黑煤", "很低", "很高"]
        {
            assert!(texts.contains(&name.to_owned()), "{name}");
        }
        assert!(!texts.contains(&empty.to_owned()));
        let shown = |desk: &mut Desk, z: f64| {
            let world = desk.0.0.world();
            let (chart, page) =
                (world.resource::<Chart>(), world.resource::<MapPage>());
            let frame = page.frame.unwrap();
            let easel = Easel::builder()
                .art(world.resource::<MapArt>())
                .chart(chart)
                .frame(frame)
                .layers(page.layers(chart))
                .build();
            let at = frame.pixel(DVec2::new(40.5, z + 0.5)).as_ivec2();
            let at = at.as_usizevec2();
            let width = frame.size.x as usize;
            let [r, g, b, _] = easel.paint()[at.y * width + at.x];
            [r, g, b]
        };
        let ramp = OreChoice::RAMP;
        assert_eq!(shown(&mut desk, 0.), ramp[4]);
        assert_eq!(shown(&mut desk, 80.), ramp[0]);
        assert!(!ramp.contains(&shown(&mut desk, 160.)));
        let at = desk.over(40.5, 0.5);
        desk.0.drag(at);
        desk.0.0.update();
        desk.0.0.update();
        assert_eq!(desk.caption(), "自然铜  很高  9.0‰\n黑煤  低  3.0‰");
        // Only coal is of interest now, and the other place has none.
        let coal = OreButton(Some("coal".to_owned()));
        desk.activate(coal.clone());
        assert_eq!(shown(&mut desk, 0.), ramp[1]);
        assert_eq!(shown(&mut desk, 80.), [128; 3]);
        // A new reading of the same column knows no coal, so nobody can choose it any more.
        let new = NewReading::builder()
            .samples(3)
            .fit(SampleFit::Good)
            .findings(Findings::Whole(reading(41, 1, &[("malachite", 50)])))
            .kept(true)
            .build();
        desk.0
            .0
            .world_mut()
            .write_message(ProspectNews::Density(new));
        desk.0.0.update();
        desk.0.0.update();
        let world = desk.0.0.world_mut();
        let mut buttons = world.query::<(&OreButton, &Style)>();
        assert!(buttons.iter(world).all(|(it, _)| *it != coal));
        let chosen = buttons.iter(world).filter(|it| *it.1 == Style::Selected);
        let chosen: Vec<_> = chosen.map(|(it, _)| it.0.clone()).collect();
        assert_eq!(chosen, [None]);
        assert_eq!(shown(&mut desk, 80.), ramp[0]);
        desk.activate(Tool::Readings);
        assert!(!ramp.contains(&shown(&mut desk, 80.)));
    }
}
