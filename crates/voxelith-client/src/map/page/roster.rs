//! The list of all waypoints beside the map.
use bevy::{prelude::*, ui_widgets::Activate};
use voxelith_core::{BlockPos, Waypoint, Waypoints};

use super::MapPage;
use crate::{
    Motion,
    i18n::{Locale, LocalizedText},
    map::{
        art::{Kit, MapArt},
        canvas::Plotter,
        chart::Chart,
    },
    ui::{Embedded, Style, palette},
};

/// The rows of all waypoints, with the version of the ones that they stand for.
#[derive(Component, Default)]
pub(super) struct Roster(Option<u64>);

/// How many waypoints there are.
#[derive(Component)]
pub(super) struct Tally;

/// Tells how far away the waypoint of a row at this place is.
#[derive(Component)]
pub(super) struct Distance(IVec2);

impl Roster {
    /// Keep one row for every waypoint.
    pub(super) fn list(
        mut commands: Commands<'_, '_>,
        (mut page, chart): (ResMut<'_, MapPage>, Res<'_, Chart>),
        kit: Kit<'_>,
        roster: Single<'_, '_, (Entity, &mut Self)>,
        mut tally: Single<'_, '_, &mut LocalizedText, With<Tally>>,
    ) {
        let (list, mut roster) = roster.into_inner();
        let version = Some(chart.marked());
        if roster.0 == version {
            return;
        }
        roster.0 = version;
        // A new waypoint can get the number of one that is gone.
        if let Some(id) = page.chosen
            && chart.points.iter().all(|(other, _)| other != id)
        {
            page.chosen = None;
        }
        **tally = LocalizedText::from("map.count")
            .with("count", chart.points.iter().count().to_string())
            .with("most", Waypoints::MAX.to_string());
        let mut list = commands.entity(list);
        list.despawn_children().with_children(|list| {
            for (id, point) in chart.points.iter() {
                kit.row(list, id, point);
            }
        });
    }

    /// Count the way to every waypoint again after a step of the player. The rows stay.
    pub(super) fn measure(
        motion: Res<'_, Motion>,
        locale: Locale<'_>,
        mut rows: Query<'_, '_, (&Distance, &mut Text)>,
        fresh: Query<'_, '_, (), Added<Distance>>,
        mut from: Local<'_, IVec2>,
    ) {
        let here = BlockPos::from(motion.pose.position).0.xz();
        if *from == here && fresh.is_empty() && !locale.is_changed() {
            return;
        }
        *from = here;
        for (&Distance(place), mut text) in &mut rows {
            text.set_if_neq(Text(Plotter::distance(&locale, here, place)));
        }
    }
}

impl Kit<'_> {
    /// Add one waypoint, which a click brings into the middle of the map.
    fn row(
        &self,
        list: &mut ChildSpawnerCommands<'_>,
        id: u32,
        point: &Waypoint,
    ) {
        let node = Node {
            height: px(28),
            flex_shrink: 0.,
            align_items: AlignItems::Center,
            column_gap: px(6),
            padding: UiRect::horizontal(px(6)),
            border: UiRect::all(px(1)),
            ..default()
        };
        let place = point.pos.as_dvec2() + 0.5;
        Style::button(list, (), true, node, |row| {
            row.spawn((
                ImageNode::new(self.art.icon(point.icon).clone()),
                Pickable::IGNORE,
                Embedded::beside_text(),
            ));
            // A long name ends at the distance.
            let name = Node {
                flex_grow: 1.,
                flex_basis: px(0),
                min_width: px(0),
                overflow: Overflow::clip_x(),
                ..default()
            };
            row.spawn((name, Pickable::IGNORE)).with_children(|name| {
                let look = (
                    self.font.at(MapPage::TEXT),
                    TextLayout::no_wrap(),
                    Pickable::IGNORE,
                );
                if point.name.as_str().is_empty() {
                    let label = MapArt::label(point.icon);
                    name.spawn((LocalizedText::from(label), look));
                } else {
                    name.spawn((Text::new(point.name.as_str()), look));
                }
            });
            row.spawn((
                Distance(point.pos),
                Text::default(),
                self.font.at(12.),
                TextColor(palette::MUTED),
                TextLayout::no_wrap(),
                Pickable::IGNORE,
                Node {
                    flex_shrink: 0.,
                    ..default()
                },
            ));
        })
        .observe(
            move |_: On<'_, '_, Activate>, mut page: ResMut<'_, MapPage>| {
                page.center = place;
                page.chosen = Some(id);
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use voxelith_core::MapRule;

    use super::*;
    use crate::map::{page::layout::Sheet, tests::Desk};

    /// The rows stand in the order of their making, and a click goes there.
    #[test]
    fn rows_lead_to_their_places() {
        let mut desk = Desk::new(MapRule::Full);
        desk.give([
            Desk::point("a", 0, 30, false),
            Desk::point("", 40, 60, false),
        ]);
        desk.tap(KeyCode::KeyM);
        // The rows stand in the order of their making.
        let world = desk.0.0.world_mut();
        let mut lists = world.query::<(&Roster, &Children)>();
        let rows: Vec<_> = lists.single(world).unwrap().1.to_vec();
        assert_eq!(rows.len(), 2);
        world.trigger(Activate { entity: rows[1] });
        desk.0.0.update();
        desk.0.0.update();
        let there = desk.over(40.5, 60.5);
        let middle = desk.0.area::<Sheet>().center();
        assert!(there.distance(middle) < 1.5);
    }

    /// A step of the player changes the numbers in the rows, and nothing else of them.
    #[test]
    fn a_step_keeps_the_rows() {
        let mut desk = Desk::new(MapRule::Full);
        desk.give([
            Desk::point("a", 1000, 34, false),
            Desk::point("b", -1, 134, false),
        ]);
        desk.tap(KeyCode::KeyM);
        let rows = |desk: &mut Desk| {
            let world = desk.0.0.world_mut();
            let mut rows = world.query_filtered::<&Children, With<Roster>>();
            rows.single(world).unwrap().to_vec()
        };
        let before = rows(&mut desk);
        for (step, far) in [(0., "1001 格"), (100., "901 格")] {
            let mut motion = desk.0.0.world_mut().resource_mut::<Motion>();
            motion.pose.position.x += step;
            desk.0.0.update();
            assert!(desk.texts().contains(&far.to_owned()), "{far}");
            assert_eq!(rows(&mut desk), before);
        }
        desk.give([Desk::point("b", -1, 134, false)]);
        assert_eq!(rows(&mut desk).len(), 1);
        // The new row has its number as well.
        assert!(desk.texts().contains(&"141 格".to_owned()));
    }
}
