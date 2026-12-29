//! The map that a player draws by walking around, and the waypoints on it.
//!
//! The client draws, because only it knows the colors of the land. The server keeps the
//! result, so nothing here ever reaches the disk.
mod canvas;
mod editor;
mod minimap;
mod page;
mod survey;

use std::collections::BTreeSet;

use bevy::{
    platform::collections::{HashMap, hash_map::Entry},
    prelude::*,
};
use typed_builder::TypedBuilder;
use voxelith_core::{MapRule, MapSheet, MapTile, Readings, Waypoints};
use voxelith_protocol::{
    ProspectNews, ReadingList, SheetData, SheetRequest, WaypointList,
};

use crate::{ClientSet, ClientState, Paused, session::SessionResources};
use canvas::{Layers, MapArt};
pub(crate) use editor::MarkEditor;
use minimap::Minimap;
pub(crate) use page::MapPage;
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

/// One sheet of the map as far as this client knows it.
#[derive(Default, TypedBuilder)]
#[builder(field_defaults(default))]
struct Known {
    sheet: MapSheet,
    /// The columns that this session has drawn, one bit for each place on the sheet. Whatever
    /// the server sends about them is older.
    drawn: u64,
    /// Counts every new picture on it.
    changes: u32,
    /// The server has been asked for this sheet, whether or not it has answered yet.
    asked: bool,
}

/// Everything that the player knows about the land.
#[derive(Resource, TypedBuilder)]
#[builder(builder_method(vis = ""), builder_type(vis = ""))]
pub(crate) struct Chart {
    rule: MapRule,
    // shortcut: A session keeps every sheet that it has shown, up to 131 KB each. Forget those
    // far from every view once somebody explores enough to notice.
    #[builder(default, setter(skip))]
    sheets: HashMap<IVec2, Known>,
    #[builder(default, setter(skip))]
    points: Waypoints,
    /// How many sheets are still on their way.
    #[builder(default, setter(skip))]
    waiting: usize,
    /// Counts every change of a waypoint.
    #[builder(default, setter(skip))]
    marked: u32,
    /// What the prospecting picks of the player have told so far.
    #[builder(default, setter(skip))]
    readings: Readings,
    /// All ores that any of them tells about, by their codes.
    #[builder(default, setter(skip))]
    ores: Vec<String>,
    /// Counts every change of a reading.
    #[builder(default, setter(skip))]
    prospected: u32,
}

impl From<MapRule> for Chart {
    /// Start with an empty map, which the server fills on demand.
    fn from(rule: MapRule) -> Self {
        Self::builder().rule(rule).build()
    }
}

impl Chart {
    /// So many sheets may be on their way. The server never works on more than twice as many.
    const WAITING: usize = 8;

    /// Tell whether this world has a map at all.
    pub(crate) fn exists(chart: Option<Res<'_, Self>>) -> bool {
        chart.is_some_and(|chart| chart.rule != MapRule::Off)
    }

    /// Tell whether the screen may show coordinates in this world.
    pub(crate) fn tells_places(&self) -> bool {
        self.rule == MapRule::Full
    }

    /// Take note of a change of the readings, and list all ores that any of them tells about.
    fn survey_ores(&mut self) {
        self.prospected = self.prospected.wrapping_add(1);
        let signs = self.readings.iter().flat_map(|it| &it.signs);
        let ores: BTreeSet<_> = signs.map(|it| it.ore.as_str()).collect();
        self.ores = ores.into_iter().map(str::to_owned).collect();
    }

    /// Lend the waypoints of the player.
    pub(crate) fn points(&self) -> &Waypoints {
        &self.points
    }

    /// Take over what the server knows.
    fn follow(
        mut chart: ResMut<'_, Self>,
        mut sheets: MessageReader<'_, '_, SheetData>,
        mut lists: MessageReader<'_, '_, WaypointList>,
        mut readings: MessageReader<'_, '_, ReadingList>,
        mut news: MessageReader<'_, '_, ProspectNews>,
    ) {
        for SheetData { pos, sheet } in sheets.read() {
            chart.receive(*pos, sheet);
        }
        if let Some(WaypointList(points)) = lists.read().last() {
            chart.points = points.clone();
            chart.marked = chart.marked.wrapping_add(1);
        }
        // The list only comes on arrival, before anything new.
        if let Some(ReadingList(readings)) = readings.read().last() {
            chart.readings = readings.clone();
            chart.survey_ores();
        }
        for found in news.read() {
            if let ProspectNews::Density(new) = found
                && new.kept
            {
                chart.readings.insert(new.reading.clone());
                chart.survey_ores();
            }
        }
    }

    /// Add the older knowledge of the server to what this session has drawn already.
    fn receive(&mut self, pos: IVec2, sheet: &MapSheet) {
        self.waiting = self.waiting.saturating_sub(1);
        let own = self.sheets.entry(pos).or_default();
        for (slot, tile) in sheet.tiles() {
            if own.drawn & (1 << slot) == 0 {
                own.sheet.insert(MapSheet::column(pos, slot), tile.clone());
                own.changes = own.changes.wrapping_add(1);
            }
        }
    }

    /// Sum up the changes of the waypoints and of all sheets in this range, as far as their
    /// layers show. The same range looks the same for as long as the sum does.
    fn changes(&self, [first, last]: [IVec2; 2], layers: Layers) -> u32 {
        let marked = if layers.marks { self.marked } else { 0 };
        let read = layers.readings.map_or(0, |_| self.prospected);
        let marked = marked.wrapping_add(read);
        let rows = (first.y..=last.y).filter(|_| layers.land);
        rows.flat_map(|y| (first.x..=last.x).map(move |x| IVec2::new(x, y)))
            .filter_map(|pos| self.sheets.get(&pos))
            .fold(marked, |sum, it| sum.wrapping_add(it.changes))
    }

    /// Look up the picture of a column.
    fn tile(&self, column: IVec2) -> Option<&MapTile> {
        self.sheets.get(&MapSheet::of(column))?.sheet.get(column)
    }

    /// Tell whether this session has drawn a column.
    fn is_drawn(&self, column: IVec2) -> bool {
        let own = self.sheets.get(&MapSheet::of(column));
        own.is_some_and(|it| it.drawn & (1 << MapSheet::slot(column)) != 0)
    }

    /// Put a fresh picture onto the map, and tell whether it differs from the last one.
    fn draw(&mut self, column: IVec2, tile: &MapTile) -> bool {
        let own = self.sheets.entry(MapSheet::of(column)).or_default();
        own.drawn |= 1 << MapSheet::slot(column);
        if own.sheet.get(column) == Some(tile) {
            return false;
        }
        own.sheet.insert(column, tile.clone());
        own.changes = own.changes.wrapping_add(1);
        true
    }

    /// Ask for the sheets that somebody looks at, those in the middle first. Whatever does
    /// not fit in at once follows in one of the next frames.
    fn want(
        &mut self,
        [first, last]: [IVec2; 2],
        requests: &mut MessageWriter<'_, SheetRequest>,
    ) {
        if self.waiting >= Self::WAITING {
            return;
        }
        let rows = first.y..=last.y;
        let mut missing: Vec<_> = rows
            .flat_map(|y| (first.x..=last.x).map(move |x| IVec2::new(x, y)))
            .filter(|pos| self.sheets.get(pos).is_none_or(|it| !it.asked))
            .collect();
        missing.sort_unstable_by_key(|&pos| {
            // Twice the distance from the middle, which can lie between two sheets.
            (pos * 2 - first - last).length_squared()
        });
        for pos in missing.into_iter().take(Self::WAITING - self.waiting) {
            self.waiting += 1;
            match self.sheets.entry(pos) {
                Entry::Occupied(mut known) => known.get_mut().asked = true,
                Entry::Vacant(place) => {
                    place.insert(Known::builder().asked(true).build());
                },
            }
            requests.write(SheetRequest(pos));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use bevy::{
        input_focus::{FocusCause, InputFocus},
        math::DVec2,
        text::EditableText,
        ui::UiGlobalTransform,
        ui_widgets::Activate,
        window::Ime,
    };
    use voxelith_core::{
        BlockId, BlockPos, COLUMN_CELLS, ChunkPos, ChunkStorage, LocalIndex,
        OreSign, Reading, SampleFit, Waypoint, WaypointIcon, WaypointName,
        WorldBorder,
    };
    use voxelith_protocol::{
        ColumnUnload, NewReading, Pause, Survey, TerrainEvent, WaypointRequest,
    };
    use voxelith_server::{ServerConfig, ServerHandle, WorldRules};

    use super::{
        canvas::{Bell, Canvas, Easel, Frame, OreChoice, Zoom},
        editor::NameField,
        page::{Caption, OreButton, Roster, Sheet, Tool},
        *,
    };
    use crate::{
        ClientContent, MenuScreen, Motion, Settings, chunks::WorldBounds,
        tests::Harness, ui::Style,
    };

    /// A player in an empty world with a mouse, a keyboard and a map.
    struct Desk(Harness);

    impl Desk {
        /// Paint a column in one color.
        fn tile(color: u16) -> MapTile {
            Box::new([color; COLUMN_CELLS]).into()
        }

        /// Describe a waypoint.
        fn point(name: &str, x: i32, z: i32, pinned: bool) -> Waypoint {
            Waypoint::builder()
                .name(WaypointName::try_from(name.to_owned()).unwrap())
                .icon(WaypointIcon::Ore)
                .pos(IVec2::new(x, z))
                .pinned(pinned)
                .build()
        }

        /// Stand in a world with this rule and every page closed.
        fn new(rule: MapRule) -> Self {
            let mut desk = Self(Harness::with_keyboard());
            let world = desk.0.0.world_mut();
            world.resource_mut::<Chart>().rule = rule;
            desk
        }

        /// Press Enter as the window reports it, to the button under it as well.
        fn enter(&mut self) {
            self.0.write(KeyCode::Enter, "\n");
            Harness::release_key(&mut self.0.0, KeyCode::Enter);
            self.0.0.update();
        }

        /// Press a key and let the page follow.
        fn tap(&mut self, key: KeyCode) {
            self.0.tap(key);
            for _ in 0..3 {
                self.0.0.update();
            }
        }

        /// Read the open page.
        fn screen(&self) -> MenuScreen {
            **self.0.0.world().resource::<State<MenuScreen>>()
        }

        /// Let the server tell about these waypoints.
        fn give(&mut self, points: impl IntoIterator<Item = Waypoint>) {
            let border = voxelith_core::WorldBorder(100_000);
            let mut all = Waypoints::default();
            for point in points {
                all.add(point, border).unwrap();
            }
            self.0.0.world_mut().write_message(WaypointList(all));
            self.0.0.update();
            self.0.0.update();
        }

        /// Collect what the server was asked to do with the waypoints.
        fn asked(&mut self) -> Vec<WaypointRequest> {
            let world = self.0.0.world_mut();
            let mut sent = world.resource_mut::<Messages<WaypointRequest>>();
            sent.drain().collect()
        }

        /// Find the pixel of the window over a place of the world on the large map.
        fn over(&mut self, x: f64, z: f64) -> Vec2 {
            let world = self.0.0.world_mut();
            let frame = world.resource::<MapPage>().frame.unwrap();
            let corner = self.0.area::<Sheet>().min;
            corner + frame.pixel(DVec2::new(x, z))
        }

        /// Click with one button.
        fn click(&mut self, button: MouseButton, at: Vec2) {
            self.0.press(button, at);
            self.0.release(button);
            self.0.0.update();
            self.0.0.update();
        }

        /// Press the only button with this marker.
        fn activate<T: Component + PartialEq>(&mut self, button: T) {
            let world = self.0.0.world_mut();
            let mut all = world.query::<(Entity, &T)>();
            let mut all = all.iter(world);
            let (entity, _) = all.find(|(_, it)| **it == button).unwrap();
            world.trigger(Activate { entity });
            self.0.0.update();
            self.0.0.update();
        }

        /// Count the nodes with a marker.
        fn count<T: Component>(&mut self) -> usize {
            let world = self.0.0.world_mut();
            world.query_filtered::<(), With<T>>().iter(world).count()
        }

        /// Read the line about the pointer.
        fn caption(&mut self) -> String {
            let world = self.0.0.world_mut();
            let mut texts = world.query_filtered::<&Text, With<Caption>>();
            texts.single(world).unwrap().0.clone()
        }

        /// Read every text on the screen.
        fn texts(&mut self) -> Vec<String> {
            let world = self.0.0.world_mut();
            let mut texts = world.query::<&Text>();
            texts.iter(world).map(|text| text.0.clone()).collect()
        }
    }

    impl Chart {
        /// Put a mark onto the map without a server.
        pub(crate) fn mark(&mut self, icon: WaypointIcon) {
            let mark = Waypoint::builder().icon(icon).pos(IVec2::ZERO).build();
            self.points.add(mark, WorldBorder(100)).unwrap();
        }
    }

    impl Harness {
        /// Fill a layer with whatever a rule says about each cell.
        fn fill(
            &mut self,
            pos: ChunkPos,
            block: impl Fn(u8, u8, u8) -> &'static str,
        ) {
            let blocks =
                self.0.world().resource::<ClientContent>().0.blocks.clone();
            let mut storage = ChunkStorage::Uniform(BlockId::AIR);
            for index in (0..32_768).map(LocalIndex) {
                let (x, y, z) = index.xyz();
                let code = block(x, y, z);
                if !code.is_empty() {
                    let id = blocks.id(&format!("base:{code}")).unwrap();
                    storage.set(index, id);
                }
            }
            self.send_layer(pos, storage);
        }

        /// Read one pixel of the map.
        fn pixel(&self, x: i32, z: i32) -> Option<[u8; 3]> {
            let pos = BlockPos(IVec3::new(x, 0, z));
            let chart = self.0.world().resource::<Chart>();
            let tile = chart.tile(pos.column())?;
            MapTile::unpack(tile.pixels()[pos.local().column()])
        }

        /// Collect the columns that went to the server.
        fn surveyed(&mut self) -> Vec<IVec2> {
            let world = self.0.world_mut();
            let mut sent = world.resource_mut::<Messages<Survey>>();
            sent.drain().map(|survey| survey.column).collect()
        }
    }

    /// The land looks as it does from above, without the snow of the season on it.
    #[test]
    fn a_column_is_drawn_from_above() {
        let mut session = Harness::bundled(None);
        // The border of this session is 100 cells away, and the player stands in here.
        let column = IVec2::new(-1, 1);
        let layer = ChunkPos(IVec3::new(-1, 5, 1));
        session.fill_air_except(layer);
        session.fill(layer, |x, y, z| match (x, y, z) {
            (_, 0..4, _) => "granite",
            // Snow, also with grass in it, hides nothing.
            (0..8, 4, 0..8) => "snow-layer-3",
            (0..8, 4, 8..16) => "sand",
            (8..16, 4..8, 0..8) => "sand",
            (20, 4, 0..8) => "water-fresh",
            (24, 4..14, 0..8) => "water-fresh",
            _ => "",
        });
        session.0.update();
        session.0.update();
        assert!(session.pixel(-1, 34).is_none(), "drawn without a climate");
        session.send_climate(column);
        session.0.update();
        session.0.update();
        assert_eq!(session.surveyed(), [column]);
        let at = |x, z| session.pixel(-32 + x, 32 + z).unwrap();
        let granite = at(4, 28);
        assert_eq!(at(4, 4), granite, "snow is on the map");
        assert_ne!(at(4, 12), granite);
        // The same sand is darker behind a step to the northwest, and lighter on it.
        let light =
            |[r, g, b]: [u8; 3]| u32::from(r) + u32::from(g) + u32::from(b);
        let flat = light(at(4, 12));
        assert!(light(at(8, 4)) > flat, "the step up is not light");
        assert!(light(at(16, 4)) < light(granite), "no shadow behind sand");
        // Shallow water is lighter than deep water, and blue.
        let [shallow, deep] = [at(20, 4), at(24, 4)];
        assert!(light(shallow) > light(deep));
        assert!(shallow[2] > shallow[0]);
        let deep = [shallow, deep].map(|[r, _, b]| b > r);
        assert_eq!(deep, [true; 2]);
    }

    /// A house shows up on the map after a while, and nothing goes out without a change.
    #[test]
    fn changes_reach_the_map_once() {
        let mut session = Harness::bundled(None);
        let corner = IVec2::new(-1, 1);
        for x in -2..0 {
            for z in 0..2 {
                let layer = ChunkPos(IVec3::new(x, 5, z));
                session.fill_air_except(layer);
                // The land in the west is higher, and so there is a slope between the columns.
                let top = if x == -2 { 6 } else { 4 };
                session.fill(
                    layer,
                    |_, y, _| {
                        if y < top { "sand" } else { "" }
                    },
                );
                session.send_climate(layer.0.xz());
            }
        }
        for _ in 0..8 {
            session.0.update();
        }
        // Every column once, the nearest one first, in one frame each.
        let drawn = session.surveyed();
        assert_eq!((drawn.len(), drawn[0]), (4, corner));
        let round = |session: &mut Harness| {
            for _ in 0..60 {
                session.wait(100);
                session.0.update();
            }
            session.surveyed()
        };
        assert_eq!(round(&mut session), []);
        let before = session.pixel(-5, 40);
        let planks = {
            let content = &session.0.world().resource::<ClientContent>().0;
            content.blocks.id("base:planks").unwrap()
        };
        let roof = BlockPos(IVec3::new(-5, 170, 40));
        session
            .0
            .world_mut()
            .write_message(Harness::edit(roof, planks));
        assert_eq!(round(&mut session), [corner]);
        assert_ne!(session.pixel(-5, 40), before);
        // What has left the view stays on the map, and its neighbour keeps its slopes.
        let gone = TerrainEvent::Unload(ColumnUnload(corner - IVec2::X));
        session.0.world_mut().write_message(gone);
        assert_eq!(round(&mut session), []);
        assert!(session.pixel(-40, 40).is_some());
        // A change beside the missing neighbour still shows, except along its very edge.
        let before = [-32, -20].map(|x| session.pixel(x, 45));
        for x in [-32, -20] {
            let roof = BlockPos(IVec3::new(x, 170, 45));
            let edit = Harness::edit(roof, planks);
            session.0.world_mut().write_message(edit);
        }
        assert_eq!(round(&mut session), [corner]);
        let after = [-32, -20].map(|x| session.pixel(x, 45));
        assert_eq!(before[0], after[0]);
        assert_ne!(before[1], after[1]);
        // At the border of the world, a neighbour without any ground keeps nothing old.
        let void = ChunkPos(IVec3::new(corner.x - 1, 5, corner.y));
        session.fill_air_except(void);
        session.fill(void, |_, _, _| "");
        for _ in 0..3 {
            session.0.update();
        }
        round(&mut session);
        let edge = session.pixel(-32, 45);
        let stone = {
            let content = &session.0.world().resource::<ClientContent>().0;
            content.blocks.id("base:granite").unwrap()
        };
        let edit = Harness::edit(BlockPos(IVec3::new(-32, 171, 45)), stone);
        session.0.world_mut().write_message(edit);
        assert_eq!(round(&mut session), [corner]);
        assert_ne!(session.pixel(-32, 45), edge);
        // Nobody knows what a damaged layer looks like, so the old picture stays.
        let layer = ChunkPos(IVec3::new(corner.x, 5, corner.y));
        let world = session.0.world_mut();
        world.write_message(TerrainEvent::Damaged(layer));
        assert_eq!(round(&mut session), []);
        assert_eq!(session.pixel(-20, 45), after[1]);
    }

    /// The server fills in what this session has not seen itself, and hears of every sheet
    /// only once.
    #[test]
    fn fresh_pictures_win_over_old_ones() {
        let mut session = Harness::bundled(None);
        let sheets = |session: &mut Harness| -> Vec<IVec2> {
            let world = session.0.world_mut();
            let mut sent = world.resource_mut::<Messages<SheetRequest>>();
            sent.drain().map(|SheetRequest(pos)| pos).collect()
        };
        session.0.update();
        // The corner shows 80 cells to each side of the player.
        let mut asked = sheets(&mut session);
        asked.sort_by_key(|pos| (pos.x, pos.y));
        let around = [(-1, -1), (-1, 0), (0, -1), (0, 0)].map(IVec2::from);
        assert_eq!(asked, around);
        let [own, other] = [IVec2::new(-1, 1), IVec2::new(-2, 1)];
        let mut chart = session.0.world_mut().resource_mut::<Chart>();
        assert_eq!(chart.waiting, 4);
        assert!(chart.draw(own, &Desk::tile(5)));
        assert!(!chart.draw(own, &Desk::tile(5)));
        let mut sheet = MapSheet::default();
        sheet.insert(own, Desk::tile(1));
        sheet.insert(other, Desk::tile(2));
        let pos = MapSheet::of(own);
        session
            .0
            .world_mut()
            .write_message(SheetData { pos, sheet });
        for _ in 0..5 {
            session.0.update();
        }
        assert_eq!(sheets(&mut session), []);
        let chart = session.0.world().resource::<Chart>();
        assert_eq!(chart.waiting, 3);
        assert_eq!(chart.tile(own), Some(&Desk::tile(5)));
        assert_eq!(chart.tile(other), Some(&Desk::tile(2)));
        assert_eq!(chart.tile(IVec2::ZERO), None);
    }

    /// A view larger than the limit asks for the rest as soon as something has arrived.
    #[test]
    fn requests_wait_for_their_answers() {
        let mut desk = Desk::new(MapRule::Full);
        desk.tap(KeyCode::KeyM);
        desk.activate(Tool::Marks);
        let zoom = |desk: &mut Desk| {
            let middle = desk.0.area::<Sheet>().center();
            desk.0.drag(middle);
            desk.0.scroll(-1.);
            desk.0.0.update();
        };
        zoom(&mut desk);
        let mut asked = 0;
        loop {
            let world = desk.0.0.world_mut();
            let mut sent = world.resource_mut::<Messages<SheetRequest>>();
            let new: Vec<_> = sent.drain().collect();
            let waiting = world.resource::<Chart>().waiting;
            assert!(waiting <= Chart::WAITING);
            asked += new.len();
            if waiting == 0 {
                break;
            }
            for SheetRequest(pos) in new {
                let sheet = MapSheet::default();
                world.write_message(SheetData { pos, sheet });
            }
            desk.0.0.update();
        }
        // About 900 by 600 pixels of two cells each.
        let known = desk.0.0.world().resource::<Chart>().sheets.len();
        assert_eq!(asked, known);
        assert!((30..70).contains(&known), "{known}");
    }

    /// Every zoom puts each cell where its place on the screen is.
    #[test]
    fn frames_agree_with_the_picture() {
        let mut session = Harness::bundled(None);
        let world = session.0.world_mut();
        let [red, blue] = [[248, 0, 0], [0, 0, 248]].map(MapTile::pack);
        let mut chart = world.resource_mut::<Chart>();
        // A checkerboard of columns around the middle of the world.
        for x in -3..3 {
            for z in -3..3 {
                let color = if (x + z) % 2 == 0 { red } else { blue };
                chart.draw(IVec2::new(x, z), &Desk::tile(color));
            }
        }
        let chart = world.resource::<Chart>();
        let art = world.resource::<MapArt>();
        for steps in -9..9 {
            let zoom = Zoom::default().step(steps);
            let size = UVec2::new(101, 60);
            let frame = Frame::around(DVec2::new(-20.5, 7.), size, zoom);
            let easel = Easel::builder().art(art).chart(chart).frame(frame);
            let picture = easel.layers(Layers::ALL).build().paint();
            assert_eq!(picture.len(), 101 * 60);
            for y in 0..60 {
                for x in 0..101 {
                    let pixel = UVec2::new(x, y).as_vec2() + 0.5;
                    let place = frame.place(pixel);
                    assert!(frame.pixel(place).distance(pixel) < 0.01);
                    let IVec2 { x: cx, y: cz } =
                        (place / 32.).floor().as_ivec2();
                    let known = (-3..3).contains(&cx) && (-3..3).contains(&cz);
                    let [r, _, b, a] = picture[(y * 101 + x) as usize];
                    let color = if !known {
                        [false, false]
                    } else if (cx + cz) % 2 == 0 {
                        [true, false]
                    } else {
                        [false, true]
                    };
                    assert_eq!([r > 240 && b < 9, b > 240 && r < 9], color);
                    assert_eq!(a, 255);
                }
            }
        }
    }

    /// A pinned waypoint stays at the edge on the way to its place. Others leave the map.
    #[test]
    fn pinned_waypoints_stay_at_the_edge() {
        let size = UVec2::splat(160);
        let frame = Frame::around(DVec2::splat(0.5), size, default());
        let spot = |x, z, pinned| {
            Some(frame.spot(&Desk::point("", x, z, pinned))?.pixel)
        };
        assert_eq!(spot(30, -10, true), spot(30, -10, false));
        assert_eq!(spot(300, 0, false), None);
        let far = spot(3000, -1500, true).unwrap();
        assert!((far.x - 150.).abs() < 0.1 && (far.y - 45.).abs() < 0.5);
        let mut desk = Desk::new(MapRule::Full);
        desk.give([
            Desk::point("a", 1000, 34, true),
            Desk::point("b", -1, 40, true),
            Desk::point("c", 1000, 34, false),
        ]);
        assert_eq!(desk.count::<canvas::Milestone>(), 1);
        assert!(desk.texts().contains(&"1001 格".to_owned()));
        let mut motion = desk.0.0.world_mut().resource_mut::<Motion>();
        motion.pose.position.x += 100.;
        desk.0.0.update();
        assert!(desk.texts().contains(&"901 格".to_owned()));
        desk.give([]);
        assert_eq!(desk.count::<canvas::Milestone>(), 0);
    }

    /// The picture is only painted again for a change that shows.
    #[test]
    fn a_resting_map_costs_nothing() {
        let mut session = Harness::bundled(None);
        session.0.update();
        session.0.update();
        // The canvas only changes together with its picture.
        let painted = |session: &mut Harness| {
            let world = session.0.world_mut();
            let mut all = world.query::<Ref<'_, Canvas>>();
            all.single(world).unwrap().last_changed()
        };
        let mut last = painted(&mut session);
        let mut step = |by: f64| {
            let mut motion = session.0.world_mut().resource_mut::<Motion>();
            motion.pose.position.x += by;
            for _ in 0..3 {
                session.0.update();
            }
            let now = painted(&mut session);
            std::mem::replace(&mut last, now) != now
        };
        // Less than a cell does not move the picture.
        for (by, repaints) in [(0., false), (0.25, false), (1., true)] {
            assert_eq!(step(by), repaints, "{by}");
            assert!(!step(0.));
        }
    }

    /// Every map has a picture of its own. The one that new nodes begin with is never drawn, and
    /// belongs to the whole interface.
    #[test]
    fn maps_do_not_share_their_pictures() {
        let mut desk = Desk::new(MapRule::Full);
        for _ in 0..2 {
            desk.tap(KeyCode::KeyM);
            let world = desk.0.0.world_mut();
            let mut maps = world.query_filtered::<&ImageNode, With<Canvas>>();
            let maps: Vec<_> =
                maps.iter(world).map(|it| it.image.id()).collect();
            assert_eq!(maps.len(), 2);
            assert_ne!(maps[0], maps[1]);
            let images = world.resource::<Assets<Image>>();
            for id in maps {
                assert_ne!(id, ImageNode::default().image.id());
                assert!(images.get(id).unwrap().width() >= 160);
            }
            desk.tap(KeyCode::KeyM);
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

    /// A living animal with a bell is on both maps where it stands, for as long as the client
    /// hears of it. None of that paints the land again.
    #[test]
    fn animals_with_bells_show_on_the_map() {
        use voxelith_protocol::{AnimalAct, AnimalCare, AnimalPose};
        let mut desk = Desk::new(MapRule::Full);
        let here = desk.0.0.world().resource::<Motion>().pose.position;
        let care = |bell| {
            AnimalCare::builder()
                .generation(1)
                .weight(100)
                .fed(true)
                .watered(true)
                .expecting(false)
                .milk(false)
                .bell(bell)
                .build()
        };
        let place = |x| AnimalPose {
            position: here + bevy::math::DVec3::X * x,
            yaw: 0.,
        };
        let world = desk.0.0.world_mut();
        let near = (place(20.), care(true), AnimalAct::Idle);
        let near = world.spawn(near).id();
        world.spawn((place(30.), care(false), AnimalAct::Idle));
        world.spawn((place(40.), care(true), AnimalAct::Dead));
        // Beyond the corner, but not beyond the whole page.
        world.spawn((place(150.), care(true), AnimalAct::Idle));
        desk.0.0.update();
        desk.0.0.update();
        let left = |desk: &mut Desk| -> f32 {
            let world = desk.0.0.world_mut();
            let mut all = world.query_filtered::<&Node, With<Bell>>();
            let Val::Px(left) = all.single(world).unwrap().left else {
                panic!("no pixels");
            };
            left
        };
        // The player is in the middle of a picture of 160 pixels, and the icon has 16.
        let before = left(&mut desk);
        assert!((before - (80. + 20. - 8.)).abs() <= 1., "{before}");
        // It walks, and its node with it.
        let marked = desk.0.0.world().resource::<Chart>().marked;
        *desk.0.0.world_mut().get_mut::<AnimalPose>(near).unwrap() = place(25.);
        desk.0.0.update();
        assert!((left(&mut desk) - before - 5.).abs() < 1e-3);
        desk.tap(KeyCode::KeyM);
        assert_eq!(desk.count::<Bell>(), 1 + 2);
        // The marks are a layer that anybody can switch off.
        desk.activate(Tool::Marks);
        assert_eq!(desk.count::<Bell>(), 1);
        desk.0.0.world_mut().despawn(near);
        desk.0.0.update();
        desk.0.0.update();
        assert_eq!(desk.count::<Bell>(), 0);
        assert_eq!(desk.0.0.world().resource::<Chart>().marked, marked);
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
                .reading(reading(40, z, &[("malachite", 10)]))
                .kept(kept)
                .build();
            world.write_message(ProspectNews::Density(new));
        }
        for _ in 0..3 {
            desk.0.0.update();
        }
        let texts = desk.texts();
        for name in ["最多的", "自然铜", "孔雀石", "煤", "很低", "很高"]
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
        assert_eq!(desk.caption(), "自然铜  很高  9.0‰\n煤  低  3.0‰");
        // Only coal is of interest now, and the other place has none.
        let coal = OreButton(Some("coal".to_owned()));
        desk.activate(coal.clone());
        assert_eq!(shown(&mut desk, 0.), ramp[1]);
        assert_eq!(shown(&mut desk, 80.), [128; 3]);
        // A new reading of the same column knows no coal, so nobody can choose it any more.
        let new = NewReading::builder()
            .samples(3)
            .fit(SampleFit::Good)
            .reading(reading(41, 1, &[("malachite", 50)]))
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

    /// The right button makes a waypoint where the pointer is. Its letters are no keys.
    #[test]
    fn a_new_waypoint_gets_a_name() {
        let mut desk = Desk::new(MapRule::Full);
        desk.tap(KeyCode::KeyM);
        let at = desk.over(20.5, 30.5);
        desk.click(MouseButton::Left, at);
        assert_eq!(desk.count::<MarkEditor>(), 0);
        desk.click(MouseButton::Right, at);
        assert_eq!(desk.count::<MarkEditor>(), 1);
        // The placeholder names the icon.
        assert!(desk.texts().contains(&"营地".to_owned()));
        for (key, letter) in [
            (KeyCode::KeyM, "m"),
            (KeyCode::KeyE, "e"),
            (KeyCode::KeyH, "h"),
            (KeyCode::KeyN, "n"),
            (KeyCode::Space, " "),
        ] {
            desk.0.write(key, letter);
        }
        assert_eq!(desk.screen(), MenuScreen::Map);
        assert_eq!(desk.count::<MarkEditor>(), 1);
        // They are none beside the field either.
        let world = desk.0.0.world_mut();
        let mut picks = world.query::<(Entity, &editor::IconPick)>();
        let cave = |it: &(_, &editor::IconPick)| it.1.0 == WaypointIcon::Cave;
        let (pick, _) = picks.iter(world).find(cave).unwrap();
        let mut focus = world.resource_mut::<InputFocus>();
        focus.set(pick, FocusCause::Pressed);
        for key in [KeyCode::KeyM, KeyCode::KeyE] {
            desk.tap(key);
            assert_eq!(desk.screen(), MenuScreen::Map);
            assert_eq!(desk.count::<MarkEditor>(), 1, "{key:?}");
        }
        // Enter belongs to the button that it is on, and the next one keeps everything.
        for button in ["icon", "pin"] {
            let world = desk.0.0.world_mut();
            let mut pins =
                world.query_filtered::<Entity, With<editor::PinToggle>>();
            let pin = pins.single(world).unwrap();
            let on = if button == "pin" { pin } else { pick };
            let mut focus = world.resource_mut::<InputFocus>();
            focus.set(on, FocusCause::Navigated);
            desk.enter();
            assert_eq!(desk.count::<MarkEditor>(), 1, "{button}");
        }
        desk.enter();
        assert_eq!(desk.count::<MarkEditor>(), 0);
        let sent = desk.asked();
        let [WaypointRequest::Add(new)] = &sent[..] else {
            panic!("{sent:?}");
        };
        // Nobody can see a gap at the end.
        assert_eq!(new.name.as_str(), "mehn");
        assert_eq!(new.pos, IVec2::new(20, 30));
        assert_eq!((new.icon, new.pinned), (WaypointIcon::Cave, true));
        // The letters are keys again.
        desk.tap(KeyCode::KeyM);
        assert_eq!(desk.screen(), MenuScreen::None);
    }

    /// Escape closes only the window over the map. An input method keeps it for itself.
    #[test]
    fn escape_leaves_one_step_at_a_time() {
        let mut desk = Desk::new(MapRule::Full);
        desk.tap(KeyCode::KeyM);
        let at = desk.over(0.5, 30.5);
        desk.click(MouseButton::Right, at);
        let window = desk.0.window();
        let cursor = None;
        let write = |desk: &mut Desk, ime: Ime| {
            desk.0.0.world_mut().write_message(ime.clone());
            desk.0.event(bevy::window::WindowEvent::Ime(ime));
            desk.0.0.update();
        };
        let value = "kuang".into();
        write(
            &mut desk,
            Ime::Preedit {
                window,
                value,
                cursor,
            },
        );
        desk.tap(KeyCode::Escape);
        desk.tap(KeyCode::Enter);
        assert_eq!(desk.count::<MarkEditor>(), 1);
        let value = String::new();
        write(
            &mut desk,
            Ime::Preedit {
                window,
                value,
                cursor,
            },
        );
        let value = "矿洞".into();
        write(&mut desk, Ime::Commit { window, value });
        let world = desk.0.0.world_mut();
        let mut fields =
            world.query_filtered::<&EditableText, With<NameField>>();
        let text = fields.single(world).unwrap().value().to_string();
        assert_eq!(text, "矿洞");
        // A name that is too long goes back to the last one that fits.
        for _ in 0..40 {
            desk.0.write(KeyCode::KeyA, "a");
        }
        let world = desk.0.0.world_mut();
        let text = fields.single(world).unwrap().value().to_string();
        assert_eq!(text.chars().count(), WaypointName::MAX_CHARS);
        desk.tap(KeyCode::Escape);
        assert_eq!(desk.count::<MarkEditor>(), 0);
        assert_eq!(desk.screen(), MenuScreen::Map);
        assert_eq!(desk.asked(), []);
        desk.tap(KeyCode::Escape);
        assert_eq!(desk.screen(), MenuScreen::None);
    }

    /// A click on an icon edits its waypoint, and one in the list goes there.
    #[test]
    fn waypoints_can_be_changed() {
        let mut desk = Desk::new(MapRule::Full);
        desk.give([
            Desk::point("a", 0, 30, false),
            Desk::point("", 40, 60, false),
        ]);
        desk.tap(KeyCode::KeyM);
        let at = desk.over(43.5, 58.5);
        desk.0.drag(at);
        desk.0.0.update();
        // Without a name the icon speaks.
        assert_eq!(desk.caption(), "矿  49 格");
        desk.click(MouseButton::Left, at);
        assert_eq!(desk.count::<MarkEditor>(), 1);
        desk.activate(editor::IconPick(WaypointIcon::Ruin));
        desk.activate(editor::PinToggle);
        desk.tap(KeyCode::Enter);
        let changed = Waypoint {
            icon: WaypointIcon::Ruin,
            ..Desk::point("", 40, 60, true)
        };
        assert_eq!(desk.asked(), [WaypointRequest::Change(1, changed)]);
        desk.click(MouseButton::Left, at);
        desk.activate(editor::Outcome::Delete);
        assert_eq!(desk.asked(), [WaypointRequest::Remove(1)]);
        assert_eq!(desk.count::<MarkEditor>(), 0);
        // Dragging is no click, wherever it ends.
        let far = desk.over(0.5, 30.5);
        desk.0.press(MouseButton::Left, at);
        desk.0.drag(far);
        desk.0.release(MouseButton::Left);
        desk.0.0.update();
        assert_eq!(desk.count::<MarkEditor>(), 0);
        let moved = desk.over(43.5, 58.5);
        assert!(moved.distance(far) < 1.5, "{moved} is not at {far}");
        // Hidden waypoints do not answer.
        desk.activate(Tool::Marks);
        desk.click(MouseButton::Left, moved);
        assert_eq!(desk.count::<MarkEditor>(), 0);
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
            desk.activate(editor::Outcome::Delete);
            assert_eq!(desk.asked(), [WaypointRequest::Remove(id)]);
        }
        // The last one is gone, and a new one with its number is nobody's choice.
        desk.give([true, false].map(|pin| Desk::point("", 40, 60, pin)));
        desk.give([true, false, false].map(|pin| Desk::point("", 40, 60, pin)));
        let at = desk.over(40.5, 60.5);
        desk.click(MouseButton::Left, at);
        desk.activate(editor::Outcome::Delete);
        assert_eq!(desk.asked(), [WaypointRequest::Remove(0)]);
    }

    /// What a layer would show is nobody's business while it is off.
    #[test]
    fn hidden_layers_paint_nothing() {
        let mut session = Harness::bundled(None);
        let mut chart = session.0.world_mut().resource_mut::<Chart>();
        let range = [IVec2::ZERO; 2];
        let layers = [
            Layers::ALL,
            Layers {
                land: false,
                marks: true,
                readings: None,
            },
            Layers {
                land: true,
                marks: false,
                readings: None,
            },
        ];
        let sums = |chart: &Chart| layers.map(|it| chart.changes(range, it));
        let before = sums(&chart);
        chart.draw(IVec2::ZERO, &Desk::tile(5));
        let drawn = sums(&chart);
        let differs = |a: [u32; 3], b: [u32; 3]| {
            std::array::from_fn::<_, 3, _>(|i| a[i] != b[i])
        };
        assert_eq!(differs(before, drawn), [true, false, true]);
        chart.marked += 1;
        assert_eq!(differs(drawn, sums(&chart)), [true, true, false]);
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
            ), With<canvas::Milestone>>();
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

    /// Two sessions with a real server: whatever the first one has seen and marked is there in
    /// the second one, far away from both.
    #[test]
    fn a_map_survives_the_session() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("world");
        let play = |creation: Option<WorldRules>,
                    done: &dyn Fn(&mut World) -> bool| {
            let config = ServerConfig::builder()
                .creation(creation)
                .world_dir(dir.clone())
                .content_root(
                    voxelith_core::BlockRegistry::BUNDLED_CONTENT.into(),
                )
                .content(Harness::pack())
                .view_radius(2)
                .build();
            let mut client =
                Harness::connect_in(Harness::stores(), Harness::pack());
            let server =
                ServerHandle::spawn(config, client.1.take().unwrap()).unwrap();
            let start = Instant::now();
            while !(client.0.world().contains_resource::<Chart>()
                && done(client.0.world_mut()))
            {
                client.0.update();
                assert!(start.elapsed().as_secs() < 30, "no map");
                std::thread::sleep(Duration::from_millis(3));
            }
            // The last requests are on their way.
            for _ in 0..5 {
                client.0.update();
                std::thread::sleep(Duration::from_millis(60));
            }
            let chart = client.0.world_mut().remove_resource::<Chart>();
            server.request_stop();
            server.join().unwrap();
            chart.unwrap()
        };
        let rules = WorldRules::for_directory(&dir, 0);
        let drawn = |chart: &Chart| {
            let sheets = chart.sheets.values();
            sheets.map(|it| it.sheet.tiles().count()).sum::<usize>()
        };
        let camp = Desk::point("营地", 3, 4, true);
        let mark = camp.clone();
        let first = play(Some(rules), &move |world| {
            let chart = world.resource::<Chart>();
            let ready = drawn(chart) == 9;
            if ready && chart.points.is_empty() {
                let request = WaypointRequest::Add(mark.clone());
                world.write_message(request);
            }
            ready && !world.resource::<Chart>().points.is_empty()
        });
        // The second session begins a long way off, where nothing of it is in sight.
        let file = dir.join("players/player.json");
        let bytes = std::fs::read(&file).unwrap();
        let mut save: serde_json::Value =
            serde_json::from_slice(&bytes).unwrap();
        let place = save.pointer_mut("/pose/position/0").unwrap();
        *place = (place.as_f64().unwrap() + 2000.).into();
        std::fs::write(&file, save.to_string()).unwrap();
        let wanted: Vec<_> = first.sheets.keys().copied().collect();
        let second = play(None, &move |world| {
            // Look back at where the first session was.
            let mut chart = world.resource_mut::<Chart>();
            if chart.points.is_empty() {
                return false;
            }
            for &pos in &wanted {
                let known = chart.sheets.entry(pos).or_default();
                if !known.asked {
                    known.asked = true;
                    chart.waiting += 1;
                    world.write_message(SheetRequest(pos));
                    return false;
                }
            }
            chart.waiting == 0
        });
        assert_eq!(second.points, first.points);
        assert_eq!(second.points.iter().next(), Some((0, &camp)));
        for (pos, known) in &first.sheets {
            for (slot, tile) in known.sheet.tiles() {
                let column = MapSheet::column(*pos, slot);
                assert_eq!(second.tile(column), Some(tile), "{column}");
            }
        }
    }
}
