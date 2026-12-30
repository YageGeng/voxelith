//! The page with the whole map, a list of the waypoints and the way to change them.
mod layout;
mod ores;
mod pointer;
mod roster;
mod tools;

use bevy::{math::DVec2, prelude::*};
use typed_builder::TypedBuilder;

use super::{
    canvas::Plotter,
    chart::Chart,
    easel::{Layers, OreChoice},
    editor::MarkEditor,
    frame::{Frame, Zoom},
};
use crate::{
    ClientSet, ClientState, MenuScreen, Motion,
    input::{Action, Input, Wheel},
};
use layout::Sheet;
use ores::OreBar;
use roster::Roster;
use tools::Tool;

/// What the page shows. It stays the same until the session ends, except for the place.
#[derive(Resource, TypedBuilder)]
#[builder(
    field_defaults(default, setter(skip)),
    builder_method(vis = ""),
    builder_type(vis = "")
)]
pub(super) struct MapPage {
    center: DVec2,
    zoom: Zoom,
    #[builder(default = Layers::ALL)]
    layers: Layers,
    /// Whether the player asks for the readings of a prospecting pick.
    readings: bool,
    /// The only ore that they are about, or else the richest one of each place.
    ore: Option<String>,
    /// The picture as it was painted last, for whoever clicks on it.
    frame: Option<Frame>,
    /// The button has moved the map since it went down, so its release is no click.
    dragged: bool,
    /// There was no room for another waypoint.
    full: bool,
    /// The last waypoint that the player has looked up in the list.
    chosen: Option<u32>,
    wheel: Wheel,
}

impl Default for MapPage {
    /// Begin with everything that there is to see.
    fn default() -> Self {
        Self::builder().build()
    }
}

impl MapPage {
    /// The size of the smaller texts.
    const TEXT: f32 = 14.;

    /// Install the page next to the handbook, which works the same way.
    pub(super) fn install(app: &mut App) {
        app.add_systems(
            PreUpdate,
            Self::open
                .after(Input::update)
                .run_if(in_state(ClientState::Playing))
                .run_if(in_state(MenuScreen::None))
                .run_if(Chart::exists),
        )
        .add_systems(OnEnter(MenuScreen::Map), Self::unfold)
        .add_systems(
            Update,
            (
                (MarkEditor::keys, MarkEditor::hold_focus).chain(),
                (
                    Tool::follow,
                    OreBar::offer,
                    Self::show,
                    Roster::list,
                    Roster::measure,
                    Self::tell,
                )
                    .chain(),
            )
                .chain()
                .after(ClientSet::Mirror)
                .run_if(in_state(MenuScreen::Map))
                .run_if(Chart::exists),
        );
    }

    /// Open the map where the player is.
    fn open(
        input: Res<'_, Input>,
        motion: Res<'_, Motion>,
        mut page: ResMut<'_, Self>,
        mut screen: ResMut<'_, NextState<MenuScreen>>,
    ) {
        if input.just_pressed(Action::OpenMap) {
            tracing::info!("opening the map");
            page.center = motion.pose.position.xz();
            page.full = false;
            screen.set(MenuScreen::Map);
        }
    }

    /// Paint whatever has changed since the last frame.
    fn show(
        mut page: ResMut<'_, Self>,
        sheet: Single<'_, '_, (Entity, &ComputedNode), With<Sheet>>,
        mut plotter: Plotter<'_, '_>,
    ) {
        let (canvas, node) = *sheet;
        let size = node.size() * node.inverse_scale_factor();
        // The first layout comes after this system.
        if size.min_element() < 1. {
            return;
        }
        let frame =
            Frame::around(page.center, size.round().as_uvec2(), page.zoom);
        // Only a real change may count as one.
        page.bypass_change_detection().frame = Some(frame);
        let layers = page.layers(&plotter.chart);
        plotter.show(canvas, frame, layers);
    }

    /// Add the readings to the other layers, if they show.
    fn layers(&self, chart: &Chart) -> Layers {
        let place = |ore: &String| chart.ores().position(|it| it == ore);
        let ore = self.ore.as_ref().and_then(place);
        let choice = ore.map_or(OreChoice::Richest, OreChoice::One);
        Layers {
            readings: self.readings.then_some(choice),
            ..self.layers
        }
    }
}

#[cfg(test)]
mod tests {
    use bevy::{platform::collections::HashSet, ui::UiGlobalTransform};
    use voxelith_core::{MapRule, MapSheet};
    use voxelith_protocol::{Pause, SheetData, SheetRequest};

    use super::{pointer::Caption, *};
    use crate::{
        Settings,
        chunks::WorldBounds,
        map::{Minimap, canvas::Milestone, tests::Desk},
        tests::Harness,
    };

    impl Desk {
        /// Switch the layer of the waypoints on the open page.
        pub(in crate::map) fn toggle_marks(&mut self) {
            self.activate(Tool::Marks);
        }

        /// Find the pixel of the window over a place of the world on the large map.
        pub(in crate::map) fn over(&mut self, x: f64, z: f64) -> Vec2 {
            let world = self.0.0.world_mut();
            let frame = world.resource::<MapPage>().frame.unwrap();
            let corner = self.0.area::<Sheet>().min;
            corner + frame.pixel(DVec2::new(x, z))
        }

        /// Read the line about the pointer.
        pub(in crate::map) fn caption(&mut self) -> String {
            let world = self.0.0.world_mut();
            let mut texts = world.query_filtered::<&Text, With<Caption>>();
            texts.single(world).unwrap().0.clone()
        }
    }

    /// M opens and closes the page, which pauses like the handbook. N only hides the corner.
    #[test]
    fn keys_open_the_maps() {
        let mut desk = Desk::new(MapRule::Full);
        for close in [KeyCode::KeyM, KeyCode::Escape, KeyCode::KeyE] {
            desk.tap(KeyCode::KeyM);
            assert_eq!(desk.screen(), MenuScreen::Map);
            assert_eq!(desk.count::<Sheet>(), 1);
            desk.tap(close);
            assert_eq!(desk.screen(), MenuScreen::None);
            assert_eq!(desk.count::<Sheet>(), 0);
            let world = desk.0.0.world_mut();
            let mut pauses = world.resource_mut::<Messages<Pause>>();
            let pauses: Vec<_> = pauses.drain().map(|it| it.0).collect();
            assert_eq!(pauses, [true, false]);
        }
        let shown = |desk: &mut Desk| {
            let world = desk.0.0.world_mut();
            let mut corner =
                world.query_filtered::<&Visibility, With<Minimap>>();
            *corner.single(world).unwrap() == Visibility::Inherited
        };
        assert!(shown(&mut desk));
        desk.tap(KeyCode::KeyN);
        assert!(!shown(&mut desk));
        assert!(!desk.0.0.world().resource::<Settings>().minimap);
        desk.tap(KeyCode::KeyN);
        assert!(shown(&mut desk));
    }

    /// A view larger than the limit asks for the rest as soon as something has arrived.
    #[test]
    fn requests_wait_for_their_answers() {
        let mut desk = Desk::new(MapRule::Full);
        let world = desk.0.0.world_mut();
        world.resource_mut::<WorldBounds>().border.0 = 100_000;
        desk.tap(KeyCode::KeyM);
        let middle = desk.0.area::<Sheet>().center();
        desk.0.drag(middle);
        desk.0.scroll(-1.);
        desk.0.0.update();
        let mut asked = HashSet::new();
        loop {
            let world = desk.0.0.world_mut();
            let mut sent = world.resource_mut::<Messages<SheetRequest>>();
            let new: Vec<_> = sent.drain().collect();
            assert!(new.len() <= 8);
            if new.is_empty() {
                break;
            }
            for SheetRequest(pos) in new {
                assert!(asked.insert(pos), "{pos} twice");
                let sheet = MapSheet::default();
                let whole = true;
                world.write_message(SheetData { pos, sheet, whole });
            }
            desk.0.0.update();
        }
        // About 900 by 600 pixels of two cells each.
        assert!((30..70).contains(&asked.len()), "{}", asked.len());
    }

    /// Everything fits at every size of the window, in every language, with any number of
    /// waypoints.
    #[test]
    fn the_page_fits_every_window() {
        let long = "WWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWW";
        for (width, height, scale, language) in [
            (1280, 720, 1., "zh_cn"),
            (1280, 720, 2., "en_us"),
            (1280, 720, 0.75, "en_us"),
            (2560, 1440, 2., "zh_cn"),
            (2560, 1440, 0.75, "en_us"),
        ] {
            let case = format!("{width}x{height} at {scale} in {language}");
            let mut desk = Desk::new(MapRule::Full);
            let world = desk.0.0.world_mut();
            let mut settings = world.resource_mut::<Settings>();
            settings.ui_scale = scale;
            settings.language = language.into();
            desk.0.resize(width, height);
            desk.give((0..256).map(|i| Desk::point(long, i, 99_000, true)));
            desk.tap(KeyCode::KeyM);
            let sheet = desk.0.area::<Sheet>();
            assert!(sheet.width() > sheet.height() * 0.8, "{case}: {sheet:?}");
            let bounds =
                Rect::new(0., 0., width as f32, height as f32).inflate(0.5);
            let world = desk.0.0.world_mut();
            let mut tools = world.query_filtered::<(
                &ComputedNode,
                &UiGlobalTransform,
                &Children,
            ), With<Tool>>();
            let mut tools: Vec<_> = tools
                .iter(world)
                .map(|(node, at, children)| {
                    let label = world.get::<ComputedNode>(children[0]).unwrap();
                    assert!(label.size().x <= node.size().x, "{case}");
                    Harness::rect(node, at)
                })
                .collect();
            assert_eq!(tools.len(), 5);
            tools.sort_by(|a, b| a.min.x.total_cmp(&b.min.x));
            for pair in tools.windows(2) {
                assert!(pair[0].max.x < pair[1].min.x, "{case}: {pair:?}");
            }
            assert!(tools[4].max.x <= sheet.max.x + 2., "{case}");
            // The list ends within the window, and the rest of it scrolls.
            let mut lists = world.query_filtered::<(
                &ComputedNode,
                &UiGlobalTransform,
            ), With<Roster>>();
            let (list, at) = lists.single(world).unwrap();
            let area = Harness::rect(list, at);
            assert!(bounds.contains(area.min) && bounds.contains(area.max));
            assert!(area.height() > 100., "{case}");
            assert!(list.content_size().y > 4. * list.size().y, "{case}");
            // A long name ends within its row.
            assert!(list.content_size().x <= list.size().x + 0.5, "{case}");
            // The numbers at the edge stay on the picture.
            let mut numbers = world.query_filtered::<(
                &ComputedNode,
                &UiGlobalTransform,
                &ChildOf,
            ), With<Milestone>>();
            let mut count = 0;
            for (node, at, parent) in numbers.iter(world) {
                if world.get::<Sheet>(parent.parent()).is_some() {
                    count += 1;
                    let number = Harness::rect(node, at);
                    assert!(sheet.inflate(1.).contains(number.min), "{case}");
                    assert!(sheet.inflate(1.).contains(number.max), "{case}");
                }
            }
            assert_eq!(count, 256);
            let middle = sheet.center();
            desk.click(MouseButton::Right, middle);
            // There is no room for one more, and the page says so.
            assert_eq!(desk.count::<MarkEditor>(), 0);
            assert!(!desk.caption().is_empty());
            desk.give([]);
            desk.click(MouseButton::Right, middle);
            assert_eq!(desk.count::<MarkEditor>(), 1);
        }
    }
}
