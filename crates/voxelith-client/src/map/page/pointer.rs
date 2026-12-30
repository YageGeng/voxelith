//! What the pointer does on the map, and what the map says about the place below it.
use bevy::{
    ecs::system::SystemParam,
    math::DVec2,
    picking::{
        events::{PointerClick, PointerDrag, PointerPress, PointerScroll},
        pointer::PointerButton,
    },
    prelude::*,
    ui::RelativeCursorPosition,
};
use voxelith_core::{BlockPos, Reading, Waypoint, Waypoints};

use super::{MapPage, layout::Sheet};
use crate::{
    Motion,
    chunks::WorldBounds,
    i18n::Locale,
    input::Key,
    map::{
        art::{Kit, MapArt},
        canvas::Plotter,
        chart::Chart,
        easel::Easel,
        editor::MarkEditor,
    },
    prospecting::Prospecting,
    ui::Shown,
};

/// Tells what the pointer is on.
#[derive(Component)]
pub(super) struct Caption;

/// Everything that a click on the map needs to know.
#[derive(SystemParam)]
pub(super) struct Aim<'w, 's> {
    page: ResMut<'w, MapPage>,
    chart: Res<'w, Chart>,
    sheet: Single<
        'w,
        's,
        (&'static RelativeCursorPosition, &'static ComputedNode),
        With<Sheet>,
    >,
}

impl Aim<'_, '_> {
    /// An icon answers the pointer this far from its middle.
    const REACH: f32 = 10.;

    /// Find the pointer on the picture, unless something else covers the map there.
    fn pixel(&self) -> Option<Vec2> {
        let (pointer, node) = *self.sheet;
        let place = pointer.normalized.filter(|_| pointer.cursor_over)?;
        Some((place + 0.5) * node.size() * node.inverse_scale_factor())
    }

    /// Find the waypoint under a pixel. The nearest one counts. Out of several at the same
    /// place it is the one from the list, or else the one whose icon lies on top.
    fn mark(&self, pixel: Vec2) -> Option<(u32, &Waypoint)> {
        let frame = self.page.frame?;
        self.chart
            .points
            .iter()
            .filter(|_| self.page.layers.marks)
            .filter_map(|(id, point)| {
                let away = frame.spot(point)?.pixel.distance(pixel);
                (away <= Self::REACH).then_some((away, id, point))
            })
            .min_by(|(near, a, one), (far, b, other)| {
                let rank = |id: u32, point: &Waypoint| {
                    (self.page.chosen == Some(id), point.pinned, id)
                };
                near.total_cmp(far)
                    .then_with(|| rank(*b, other).cmp(&rank(*a, one)))
            })
            .map(|(_, id, point)| (id, point))
    }

    /// Find the reading under a pixel, as far as that layer shows. The one that was painted
    /// last lies on top.
    fn reading(&self, pixel: Vec2) -> Option<&Reading> {
        let frame = self.page.frame.filter(|_| self.page.readings)?;
        self.chart.readings.iter().rev().find(|it| {
            Easel::covers(frame.pixel(it.pos.as_dvec2() + 0.5), pixel)
        })
    }
}

impl MapPage {
    /// The pointer may shake so many pixels during a click.
    const SHAKE: f32 = 4.;

    /// Say what the pointer is on, or where the player is.
    pub(super) fn tell(
        aim: Aim<'_, '_>,
        motion: Res<'_, Motion>,
        locale: Locale<'_>,
        caption: Single<'_, '_, (&mut Text, &mut Visibility), With<Caption>>,
    ) {
        let pixel = aim.pixel();
        let mark = pixel.and_then(|pixel| aim.mark(pixel));
        let here = motion.pose.position.xz();
        let words = if aim.page.full {
            locale.text("map.full").to_owned()
        } else if let Some((_, point)) = mark {
            let name = match point.name.as_str() {
                "" => locale.text(MapArt::label(point.icon)),
                name => name,
            };
            let here = here.floor().as_ivec2();
            let distance = Plotter::distance(&locale, here, point.pos);
            format!("{name}  {distance}")
        } else if let Some(reading) = pixel.and_then(|it| aim.reading(it)) {
            let signs = reading.signs.iter();
            let signs: Vec<_> =
                signs.map(|it| Prospecting::sign(&locale, it)).collect();
            if signs.is_empty() {
                locale.text("prospect.none").to_owned()
            } else {
                signs.join("\n")
            }
        } else if aim.chart.tells_places() {
            let place = pixel.zip(aim.page.frame);
            let place = place.map_or(here, |(pixel, frame)| frame.place(pixel));
            let [x, z] = place.floor().as_ivec2().to_array();
            let place = [("x", x.to_string()), ("z", z.to_string())];
            locale.format("map.place", &place)
        } else {
            String::new()
        };
        let (mut text, mut visibility) = caption.into_inner();
        visibility.set_if_neq(Visibility::shown(!words.is_empty()));
        text.set_if_neq(Text(words));
    }

    /// Begin a new click.
    pub(super) fn press(
        _: On<'_, '_, PointerPress>,
        mut page: ResMut<'_, Self>,
    ) {
        page.dragged = false;
        page.full = false;
    }

    /// Move the land along with the pointer.
    pub(super) fn drag(
        event: On<'_, '_, PointerDrag>,
        mut page: ResMut<'_, Self>,
        scale: Res<'_, UiScale>,
        bounds: Res<'_, WorldBounds>,
    ) {
        if event.button != PointerButton::Primary {
            return;
        }
        // The events count the pixels of the window.
        page.dragged |= event.distance.length() / scale.0 > Self::SHAKE;
        let Some(frame) = page.frame else {
            return;
        };
        let moved =
            frame.place(Vec2::ZERO) - frame.place(event.delta / scale.0);
        page.center = Self::confine(page.center + moved, &bounds);
    }

    /// Step closer to the place under the pointer, or away from it.
    pub(super) fn scroll(
        event: On<'_, '_, PointerScroll>,
        mut aim: Aim<'_, '_>,
        bounds: Res<'_, WorldBounds>,
    ) {
        let pixel = aim.pixel();
        let page = &mut *aim.page;
        let (Some(frame), Some(pixel), Some((key, notches))) =
            (page.frame, pixel, page.wheel.turn(event.unit, event.y))
        else {
            return;
        };
        let steps = i32::from(notches);
        let closer = key == Key::WheelUp;
        page.zoom = page.zoom.step(if closer { steps } else { -steps });
        // Find out where the pointer would lead now, and take that back.
        let place = frame.place(pixel);
        let next = frame.zoomed(page.center, page.zoom);
        page.center =
            Self::confine(page.center + place - next.place(pixel), &bounds);
        page.frame = Some(frame.zoomed(page.center, page.zoom));
    }

    /// Stay within the world, beyond which there is nothing to see.
    fn confine(center: DVec2, bounds: &WorldBounds) -> DVec2 {
        let wall = DVec2::splat(f64::from(bounds.border.0));
        center.clamp(-wall, wall)
    }

    /// Edit the waypoint under the pointer, or make a new one with the other button.
    pub(super) fn click(
        event: On<'_, '_, PointerClick>,
        mut commands: Commands<'_, '_>,
        mut aim: Aim<'_, '_>,
        bounds: Res<'_, WorldBounds>,
        kit: Kit<'_>,
    ) {
        let (Some(pixel), Some(frame)) = (aim.pixel(), aim.page.frame) else {
            return;
        };
        if aim.page.dragged || event.button == PointerButton::Middle {
            return;
        }
        if let Some((id, point)) = aim.mark(pixel) {
            MarkEditor::open(&mut commands, &kit, Some(id), point.clone());
            return;
        }
        let pos = frame.place(pixel).floor().as_ivec2();
        let inside = BlockPos(IVec3::new(pos.x, 0, pos.y));
        if event.button != PointerButton::Secondary
            || !bounds.border.contains_block(inside)
        {
            return;
        }
        if aim.chart.points.iter().count() >= Waypoints::MAX {
            aim.page.full = true;
            return;
        }
        // Whoever sets a waypoint wants to see it.
        aim.page.layers.marks = true;
        let point = Waypoint::builder().pos(pos).build();
        MarkEditor::open(&mut commands, &kit, None, point);
    }
}

#[cfg(test)]
mod tests {
    use bevy::ui_widgets::Activate;
    use voxelith_core::MapRule;
    use voxelith_protocol::WaypointRequest;

    use super::*;
    use crate::map::{
        editor::Outcome,
        page::{roster::Roster, tools::Tool},
        tests::Desk,
    };

    /// Without coordinates neither the map nor F3 tells any, but the map still works.
    #[test]
    fn a_plain_world_tells_no_places() {
        for rule in [MapRule::Full, MapRule::Plain] {
            let mut desk = Desk::new(rule);
            desk.tap(KeyCode::F3);
            desk.tap(KeyCode::KeyM);
            let world = desk.0.0.world_mut();
            world.resource_mut::<WorldBounds>().border.0 = 100_000;
            let mut motion = world.resource_mut::<Motion>();
            motion.pose.position.x = -1234.5;
            motion.pose.position.z = 5678.5;
            desk.activate(Tool::Own);
            let middle = desk.0.area::<Sheet>().center();
            desk.0.drag(middle);
            desk.0.0.update();
            let told = desk.texts().join(" ");
            // The region of the player, the cell and the border.
            for number in ["1234", "5678", "1235", "-39", "177"] {
                let known = told.contains(number);
                let full = rule == MapRule::Full;
                assert!(full || !known, "{number} is in {told}");
            }
            assert_eq!(told.contains("5678"), rule == MapRule::Full);
            assert_eq!(desk.caption().is_empty(), rule == MapRule::Plain);
            desk.click(MouseButton::Right, middle);
            assert_eq!(desk.count::<MarkEditor>(), 1);
        }
    }

    /// The wheel keeps the place under the pointer, and stops at both ends.
    #[test]
    fn zooming_keeps_the_place_under_the_pointer() {
        let mut desk = Desk::new(MapRule::Full);
        desk.tap(KeyCode::KeyM);
        let at = desk.over(60.5, 10.5);
        desk.0.drag(at);
        for notch in [1., 1., 1., 1., -1., -1., -1., -1., -1.] {
            desk.0.scroll(notch);
            desk.0.0.update();
            let now = desk.over(60.5, 10.5);
            assert!(now.distance(at) <= 4., "{notch}: {now} is not at {at}");
        }
    }

    /// Out of several waypoints at one place, a click takes the one from the list, and
    /// before that the one whose icon can be seen.
    #[test]
    fn hidden_waypoints_can_be_chosen() {
        let mut desk = Desk::new(MapRule::Full);
        desk.give([true, false, false].map(|pin| Desk::point("", 40, 60, pin)));
        desk.tap(KeyCode::KeyM);
        // The pinned one lies on top until another one comes from the list.
        for (row, id) in [(None, 0), (Some(1), 1), (Some(2), 2)] {
            if let Some(row) = row {
                let world = desk.0.0.world_mut();
                let mut lists =
                    world.query_filtered::<&Children, With<Roster>>();
                let entity = lists.single(world).unwrap()[row];
                world.trigger(Activate { entity });
                desk.0.0.update();
                desk.0.0.update();
            }
            let at = desk.over(40.5, 60.5);
            desk.click(MouseButton::Left, at);
            desk.activate(Outcome::Delete);
            assert_eq!(desk.asked(), [WaypointRequest::Remove(id)]);
        }
        // The last one is gone, and a new one with its number is nobody's choice.
        desk.give([true, false].map(|pin| Desk::point("", 40, 60, pin)));
        desk.give([true, false, false].map(|pin| Desk::point("", 40, 60, pin)));
        let at = desk.over(40.5, 60.5);
        desk.click(MouseButton::Left, at);
        desk.activate(Outcome::Delete);
        assert_eq!(desk.asked(), [WaypointRequest::Remove(0)]);
    }

    /// Dragging is no click, wherever it ends. Hidden waypoints do not answer.
    #[test]
    fn only_clicks_on_what_shows_count() {
        let mut desk = Desk::new(MapRule::Full);
        desk.give([Desk::point("", 40, 60, false)]);
        desk.tap(KeyCode::KeyM);
        let at = desk.over(43.5, 58.5);
        let far = desk.over(0.5, 30.5);
        desk.0.press(MouseButton::Left, at);
        desk.0.drag(far);
        desk.0.release(MouseButton::Left);
        desk.0.0.update();
        assert_eq!(desk.count::<MarkEditor>(), 0);
        let moved = desk.over(43.5, 58.5);
        assert!(moved.distance(far) < 1.5, "{moved} is not at {far}");
        desk.activate(Tool::Marks);
        desk.click(MouseButton::Left, moved);
        assert_eq!(desk.count::<MarkEditor>(), 0);
        desk.activate(Tool::Marks);
        desk.click(MouseButton::Left, moved);
        assert_eq!(desk.count::<MarkEditor>(), 1);
    }
}
