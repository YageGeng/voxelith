//! The map that a player draws by walking around, and the waypoints on it.
//!
//! The client draws, because only it knows the colors of the land. The server keeps the
//! result, so nothing here ever reaches the disk.
mod art;
mod canvas;
mod chart;
mod easel;
mod editor;
mod frame;
mod minimap;
mod page;
mod survey;

use bevy::prelude::*;

use crate::{ClientSet, ClientState, Paused, session::SessionResources};
use art::MapArt;
pub(crate) use chart::Chart;
pub(crate) use editor::MarkEditor;
pub(crate) use minimap::Minimap;
use page::MapPage;
use survey::{Surveyor, Swatches};

pub(crate) struct MapPlugin;

impl Plugin for MapPlugin {
    /// Keep drawing in the background, also while a page covers the world.
    fn build(&self, app: &mut App) {
        app.session_cleanup::<Chart>()
            .session_cleanup::<Swatches>()
            .session_resource::<MapPage>()
            .session_resource::<MapArt>()
            .add_systems(
                OnEnter(ClientState::Playing),
                (Swatches::load, Minimap::spawn).run_if(Chart::exists),
            )
            .add_systems(
                Update,
                (
                    // The waypoints arrive together with the welcome.
                    Chart::follow
                        .before(ClientSet::Mirror)
                        .run_if(resource_exists::<Chart>),
                    (
                        Surveyor::work,
                        Minimap::toggle.run_if(not(Paused::is_paused)),
                        Minimap::draw,
                    )
                        .chain()
                        .in_set(ClientSet::Present)
                        .run_if(Chart::exists),
                ),
            );
        MapPage::install(app);
    }
}

#[cfg(test)]
mod tests {
    use bevy::ui_widgets::Activate;
    use voxelith_core::{
        COLUMN_CELLS, MapRule, MapTile, Waypoint, WaypointIcon, WaypointName,
        Waypoints, WorldBorder,
    };
    use voxelith_protocol::{SheetRequest, WaypointList, WaypointRequest};

    use super::{canvas::Canvas, *};
    use crate::{MenuScreen, Settings, tests::Harness};

    /// A player in an empty world with a mouse, a keyboard and a map.
    pub(super) struct Desk(pub(super) Harness);

    impl Desk {
        /// Paint a column in one color.
        pub(in crate::map) fn tile(color: u16) -> MapTile {
            Box::new([color; COLUMN_CELLS]).into()
        }

        /// Describe a waypoint.
        pub(in crate::map) fn point(
            name: &str,
            x: i32,
            z: i32,
            pinned: bool,
        ) -> Waypoint {
            Waypoint::builder()
                .name(WaypointName::try_from(name.to_owned()).unwrap())
                .icon(WaypointIcon::Ore)
                .pos(IVec2::new(x, z))
                .pinned(pinned)
                .build()
        }

        /// Stand in a world with this rule and every page closed.
        pub(in crate::map) fn new(rule: MapRule) -> Self {
            let mut desk = Self(Harness::with_keyboard());
            let world = desk.0.0.world_mut();
            world.insert_resource(Chart::from(rule));
            // Nobody waits any more for what the other one has asked.
            world.resource_mut::<Messages<SheetRequest>>().clear();
            desk
        }

        /// Press a key and let the page follow.
        pub(in crate::map) fn tap(&mut self, key: KeyCode) {
            self.0.tap(key);
            for _ in 0..3 {
                self.0.0.update();
            }
        }

        /// Read the open page.
        pub(in crate::map) fn screen(&self) -> MenuScreen {
            **self.0.0.world().resource::<State<MenuScreen>>()
        }

        /// Let the server tell about these waypoints.
        pub(in crate::map) fn give(
            &mut self,
            points: impl IntoIterator<Item = Waypoint>,
        ) {
            let border = WorldBorder(100_000);
            let mut all = Waypoints::default();
            for point in points {
                all.add(point, border).unwrap();
            }
            self.0.0.world_mut().write_message(WaypointList(all));
            self.0.0.update();
            self.0.0.update();
        }

        /// Collect what the server was asked to do with the waypoints.
        pub(in crate::map) fn asked(&mut self) -> Vec<WaypointRequest> {
            let world = self.0.0.world_mut();
            let mut sent = world.resource_mut::<Messages<WaypointRequest>>();
            sent.drain().collect()
        }

        /// Click with one button.
        pub(in crate::map) fn click(&mut self, button: MouseButton, at: Vec2) {
            self.0.press(button, at);
            self.0.release(button);
            self.0.0.update();
            self.0.0.update();
        }

        /// Press the only button with this marker.
        pub(in crate::map) fn activate<T: Component + PartialEq>(
            &mut self,
            button: T,
        ) {
            let world = self.0.0.world_mut();
            let mut all = world.query::<(Entity, &T)>();
            let mut all = all.iter(world);
            let (entity, _) = all.find(|(_, it)| **it == button).unwrap();
            world.trigger(Activate { entity });
            self.0.0.update();
            self.0.0.update();
        }

        /// Count the nodes with a marker.
        pub(in crate::map) fn count<T: Component>(&mut self) -> usize {
            let world = self.0.0.world_mut();
            world.query_filtered::<(), With<T>>().iter(world).count()
        }

        /// Read every text on the screen.
        pub(in crate::map) fn texts(&mut self) -> Vec<String> {
            let world = self.0.0.world_mut();
            let mut texts = world.query::<&Text>();
            texts.iter(world).map(|text| text.0.clone()).collect()
        }
    }

    /// Without a map the keys do nothing at all, and nothing is on the screen.
    #[test]
    fn a_world_without_a_map_has_none() {
        let mut desk = Desk::new(MapRule::Off);
        desk.tap(KeyCode::KeyM);
        assert_eq!(desk.screen(), MenuScreen::None);
        desk.tap(KeyCode::KeyN);
        assert!(desk.0.0.world().resource::<Settings>().minimap);
        // The rule arrives before the world does.
        let mut session = Harness::connect(Harness::layer_content());
        let local = Harness::layers();
        let mut welcome = Harness::welcome(&local);
        welcome.map = MapRule::Off;
        session.0.world_mut().write_message(welcome);
        for _ in 0..5 {
            session.0.update();
        }
        let world = session.0.world_mut();
        assert!(world.query::<&Minimap>().iter(world).next().is_none());
        assert!(world.query::<&Canvas>().iter(world).next().is_none());
        let sent = world.resource::<Messages<SheetRequest>>();
        assert!(sent.is_empty());
    }
}
