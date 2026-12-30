//! Maps and waypoints: who may draw what, who gets to see it, and how long it lasts.
use std::fs;

use bevy::{math::DVec3, prelude::*};
use bevy_replicon::prelude::*;
use voxelith_core::{
    BlockPos, CHUNK_SIZE, COLUMN_CELLS, ColumnPos, DamageCause, Feat, GameMode,
    MapRule, MapSheet, MapTile, SheetPos, Waypoint, WaypointIcon, WaypointName,
    Waypoints,
};
use voxelith_protocol::{
    Pause, Progress, Respawn, SheetData, SheetRequest, Survey, SurveyReceipt,
    WaypointList, WaypointRequest, Welcome,
};
use voxelith_server::{ServerConfig, ServerPlugin};

use super::harness::{Harness, TestWorld};

impl Harness {
    /// Paint a column in one color.
    fn tile(color: u16) -> MapTile {
        Box::new([color; COLUMN_CELLS]).into()
    }

    /// Read the color of a column that has only one.
    fn color(sheet: &MapSheet, column: ColumnPos) -> Option<u16> {
        let pixels = sheet.get(column)?.pixels();
        assert!(pixels.iter().all(|pixel| *pixel == pixels[0]));
        Some(pixels[0])
    }

    /// Name the column around the spawn.
    fn home(&self) -> ColumnPos {
        BlockPos::from(self.spawn).column()
    }

    /// Send the picture of one column.
    fn survey(&mut self, client: usize, column: ColumnPos, color: u16) {
        let tile = Self::tile(color);
        self.send(client, Survey { column, tile });
    }

    /// Read the whole sheet of a column.
    fn sheet(&mut self, client: usize, column: ColumnPos) -> MapSheet {
        let answer = self.ask(client, column);
        assert!(answer.whole, "nobody can read {column}");
        answer.sheet
    }

    /// Ask for the sheet of a column and wait for the answer. Older questions may get theirs
    /// in the meantime.
    fn ask(&mut self, client: usize, column: ColumnPos) -> SheetData {
        let pos = MapSheet::of(column);
        let before = self.received::<SheetData>(client).len();
        let answer = |h: &Self| {
            let mut new = h.received::<SheetData>(client).iter().skip(before);
            new.find(|it| it.pos == pos).cloned()
        };
        self.send(client, SheetRequest(pos));
        self.pump_until(|h| answer(h).is_some(), 100);
        answer(self).expect("a sheet")
    }

    /// Read what a client knows of its waypoints.
    fn points(&self, client: usize) -> Waypoints {
        let lists = self.received::<WaypointList>(client);
        lists.last().expect("a list on arrival").0.clone()
    }

    /// Describe a waypoint beside the spawn.
    fn point(&self, name: &str) -> Waypoint {
        let [x, _, z] = self.spawn.floor().as_ivec3().to_array();
        Waypoint::builder()
            .icon(WaypointIcon::Ore)
            .name(WaypointName::try_from(name.to_owned()).expect("a name"))
            .pos(IVec2::new(x + 7, z))
            .pinned(true)
            .build()
    }

    /// List the files of the maps.
    fn map_files(&self) -> Vec<String> {
        let files =
            fs::read_dir(self.save.0.world_dir.join("maps")).expect("maps");
        let mut names: Vec<_> = files
            .map(|it| {
                it.expect("a file")
                    .file_name()
                    .into_string()
                    .expect("ASCII")
            })
            .collect();
        names.sort();
        names
    }
}

impl TestWorld {
    /// Change the map of a world that does not exist yet.
    fn with_map(rule: MapRule) -> Self {
        let mut save = Self::new();
        save.0.creation.as_mut().expect("a new world").map = rule;
        save
    }
}

/// Whatever somebody has seen or marked is there after a walk, a death and a restart.
#[test]
fn a_map_outlives_walks_deaths_and_sessions() {
    let mut h = Harness::yard(1);
    let home = h.home();
    let far = home + IVec2::X * 20;
    assert!(h.sheet(0, home).is_empty());
    assert!(h.points(0).is_empty());
    h.survey(0, home, 5);
    let camp = h.point("营地");
    h.send(0, WaypointRequest::Add(camp.clone()));
    h.pump(2);
    // The sheet comes from the memory, since nobody has written it yet.
    assert!(h.map_files().is_empty());
    assert_eq!(Harness::color(&h.sheet(0, home), home), Some(5));
    // The next save takes both along, and then the memory holds no sheet any more.
    h.pump(Harness::ticks(ServerPlugin::AUTOSAVE));
    let sheet = MapSheet::of(home);
    let file = format!("player0.{}.{}.bin", sheet.x, sheet.y);
    h.pump_until(|h| h.map_files() == [file.as_str()], 100);
    let place = h.spawn + DVec3::X * f64::from(20 * CHUNK_SIZE);
    h.move_player(place);
    h.pump(2);
    h.survey(0, far, 6);
    h.pump(2);
    assert_eq!(Harness::color(&h.sheet(0, far), far), Some(6));
    h.survival().vitals.dead = Some(DamageCause::Fall);
    h.send(0, Respawn);
    h.pump(3);
    assert_eq!(h.survival().vitals.dead, None);
    assert_eq!(Harness::color(&h.sheet(0, home), home), Some(5));
    // A second look at a place adds to its file.
    let beside = ColumnPos(home.0 ^ IVec2::X);
    h.survey(0, beside, 7);
    h.pump(2);
    let mut h = h.restart();
    assert_eq!(h.map_files().len(), 2);
    let known = h.sheet(0, home);
    assert_eq!(Harness::color(&known, home), Some(5));
    assert_eq!(Harness::color(&known, beside), Some(7));
    assert_eq!(Harness::color(&h.sheet(0, far), far), Some(6));
    let points = h.points(0);
    assert_eq!(points.iter().collect::<Vec<_>>(), [(0, &camp)]);
    // Only forgetting the land leaves the marks.
    let maps = h.save.0.world_dir.join("maps");
    for file in h.map_files() {
        fs::remove_file(maps.join(file)).unwrap();
    }
    let mut h = h.restart();
    assert!(h.sheet(0, home).is_empty());
    assert_eq!(h.points(0), points);
}

/// Everybody has a map of their own.
#[test]
fn maps_are_private() {
    let mut h = Harness::yard(2);
    let home = h.home();
    h.survey(0, home, 5);
    let point = h.point("mine");
    h.send(0, WaypointRequest::Add(point));
    h.pump(3);
    assert!(h.sheet(1, home).is_empty());
    assert_eq!(h.received::<WaypointList>(1).len(), 1);
    assert!(h.points(1).is_empty());
    assert!(!h.points(0).is_empty());
    // A number of somebody else means nothing.
    h.send(1, WaypointRequest::Remove(0));
    h.survey(1, home, 9);
    h.pump(3);
    assert!(!h.points(0).is_empty());
    assert_eq!(Harness::color(&h.sheet(0, home), home), Some(5));
    assert_eq!(Harness::color(&h.sheet(1, home), home), Some(9));
}

/// Nobody draws land that is out of sight or outside of the world.
#[test]
fn only_the_land_around_a_player_counts() {
    let mut h = Harness::playing(1);
    let home = h.home();
    let edge = home + IVec2::X * 4;
    for column in [
        home + IVec2::X * 6,
        home + IVec2::Y * -6,
        ColumnPos(IVec2::MAX),
        ColumnPos(IVec2::MIN),
        ColumnPos::new(i32::MAX, 0),
    ] {
        h.survey(0, column, 5);
        h.pump(2);
        let answer = h.ask(0, column);
        assert!(answer.sheet.get(column).is_none(), "{column}");
        // There is no use in looking for a file beyond the walls.
        assert_eq!(answer.whole, column.x.saturating_abs() < 9999);
    }
    // Nobody waits in vain for the word that a picture has arrived, whatever comes of it.
    assert_eq!(h.received::<SurveyReceipt>(0).len(), 5);
    h.survey(0, edge, 5);
    h.pump(2);
    assert!(h.sheet(0, edge).get(edge).is_some());
    // Behind the wall there is nothing, however near it is.
    let mut h = Harness::bounded(40);
    let beyond = IVec2::new(2, 0);
    h.survey(0, ColumnPos(beyond), 5);
    h.survey(0, ColumnPos(IVec2::X), 5);
    h.pump(2);
    let known = h.sheet(0, ColumnPos(beyond));
    assert!(
        known.get(ColumnPos(beyond)).is_none()
            && known.get(ColumnPos(IVec2::X)).is_some()
    );
}

/// A picture of another size never becomes a message.
#[test]
fn a_tile_has_one_size() {
    let mut h = Harness::playing(1);
    let home = h.home();
    let mut bare = App::new();
    bare.add_plugins((
        MinimalPlugins,
        bevy::state::app::StatesPlugin,
        RepliconPlugins,
    ));
    let count = |world: &World| {
        world.resource::<RepliconChannels>().client_channels().len()
    };
    for (size, taken) in
        [(0, false), (2047, false), (4096, false), (2048, true)]
    {
        let packet = postcard::to_stdvec(&(home, vec![3_u8; size])).unwrap();
        let client = h.clients[0].world_mut();
        let channels = count(bare.world())..count(client);
        let mut out = client.resource_mut::<ClientMessages>();
        for channel in channels {
            out.send(channel, packet.clone());
        }
        h.pump(3);
        assert_eq!(h.sheet(0, home).get(home).is_some(), taken, "{size}");
    }
}

/// Requests without end cost the others nothing, and the next tick starts over.
#[test]
fn nobody_can_flood_the_map() {
    let mut h = Harness::playing(1);
    let home = h.home();
    for number in 0..200 {
        let point = h.point(&number.to_string());
        h.send(0, WaypointRequest::Add(point));
        h.survey(0, home, number + 1);
        h.send(0, SheetRequest(SheetPos(IVec2::splat(number.into()))));
        h.send(0, SheetRequest(SheetPos(IVec2::ZERO)));
    }
    // Everything gets an answer, but only a few of them cost a look at the disk. The same
    // question does not count twice as long as the answer is on its way.
    h.pump_until(|h| h.received::<SheetData>(0).len() >= 200, 100);
    h.pump(10);
    let answers = h.received::<SheetData>(0);
    assert_eq!(answers.len(), 200);
    assert_eq!(answers.iter().filter(|it| it.whole).count(), 16);
    let first = |it: &&SheetData| it.pos == SheetPos(IVec2::ZERO);
    assert_eq!(answers.iter().filter(first).count(), 1);
    assert_eq!(h.received::<SurveyReceipt>(0).len(), 200);
    assert_eq!(h.points(0).iter().count(), 64);
    assert_eq!(Harness::color(&h.sheet(0, home), home), Some(64));
    // One list on arrival, and one for all changes of the tick.
    assert_eq!(h.received::<WaypointList>(0).len(), 2);
    for _ in 0..4 {
        for _ in 0..64 {
            let point = h.point("");
            h.send(0, WaypointRequest::Add(point));
        }
        h.pump(2);
    }
    assert_eq!(h.points(0).iter().count(), Waypoints::MAX);
}

/// Only the owner changes a waypoint, only inside of the world, and the client always hears
/// what has become of it.
#[test]
fn waypoints_change_in_order() {
    let mut h = Harness::playing(1);
    let old = h.point("old");
    let new = Waypoint {
        name: default(),
        pinned: false,
        ..old.clone()
    };
    h.send(0, WaypointRequest::Add(old.clone()));
    h.send(0, WaypointRequest::Add(old.clone()));
    h.send(0, WaypointRequest::Change(0, new.clone()));
    h.send(0, WaypointRequest::Remove(1));
    h.pump(2);
    assert_eq!(h.points(0).iter().collect::<Vec<_>>(), [(0, &new)]);
    let kept = h.points(0);
    let outside = Waypoint {
        pos: IVec2::new(i32::MIN, 0),
        ..old.clone()
    };
    for request in [
        WaypointRequest::Add(outside.clone()),
        WaypointRequest::Change(0, outside),
        WaypointRequest::Change(9, old),
        WaypointRequest::Remove(9),
    ] {
        let lists = h.received::<WaypointList>(0).len();
        h.send(0, request);
        h.pump(2);
        assert_eq!(h.points(0), kept);
        assert_eq!(h.received::<WaypointList>(0).len(), lists + 1);
    }
}

/// The map works during a pause. The handbook learns of the first mark right after it.
#[test]
fn a_pause_does_not_close_the_map() {
    let mut h = Harness::playing(1);
    let home = h.home();
    h.server.world_mut().resource_mut::<ServerConfig>().pausable = true;
    h.send(0, Pause(true));
    h.pump(3);
    h.survey(0, home, 5);
    let point = h.point("");
    h.send(0, WaypointRequest::Add(point));
    h.pump(5);
    assert_eq!(h.points(0).iter().count(), 1);
    assert!(h.sheet(0, home).get(home).is_some());
    assert!(!h.deeds().feats.contains(&Feat::Mark));
    // It counts even if the mark is gone before the pause is over.
    h.send(0, WaypointRequest::Remove(0));
    let point = h.point("second");
    h.pump(2);
    assert!(h.points(0).is_empty());
    h.send(0, Pause(false));
    h.pump(3);
    assert!(h.deeds().feats.contains(&Feat::Mark));
    assert_eq!(h.received::<Progress>(0).len(), 2);
    h.send(0, WaypointRequest::Add(point));
    h.pump(3);
    let mut h = h.restart();
    assert_eq!(h.points(0).iter().count(), 1);
    // The deed stays without the mark.
    h.send(0, WaypointRequest::Remove(0));
    h.pump(3);
    assert!(h.points(0).is_empty());
    assert!(h.deeds().feats.contains(&Feat::Mark));
}

/// Creative players have a map, but the handbook only follows the others.
#[test]
fn marks_of_creative_players_are_no_deeds() {
    let mut h = Harness::playing(1);
    h.player(0).mode = GameMode::Creative;
    let point = h.point("");
    h.send(0, WaypointRequest::Add(point));
    h.pump(3);
    assert_eq!(h.points(0).iter().count(), 1);
    assert!(h.deeds().feats.is_empty());
    // An old mark is no deed of a survival player either.
    h.player(0).mode = GameMode::Survival;
    h.pump(3);
    assert!(!h.deeds().feats.contains(&Feat::Mark));
}

/// Whoever leaves and comes right back finds everything that has not been written yet.
#[test]
fn a_quick_return_finds_the_unwritten_map() {
    let mut h = Harness::connected(2);
    h.join(0);
    let home = h.home();
    h.survey(0, home, 5);
    let point = h.point("");
    h.send(0, WaypointRequest::Add(point));
    h.pump(2);
    // The journal cannot be written, so only the memory knows about both.
    let journal = h.save.journal();
    let blocked = journal.with_added_extension("tmp");
    let _ = fs::remove_file(&blocked);
    fs::create_dir(&blocked).unwrap();
    drop(h.clients.remove(0));
    h.pump(4);
    h.join(0);
    assert_eq!(h.points(0).iter().count(), 1);
    assert!(h.map_files().is_empty());
    assert_eq!(Harness::color(&h.sheet(0, home), home), Some(5));
    fs::remove_dir(&blocked).unwrap();
}

/// A damaged sheet costs only itself. It stays for repair, and the player draws it anew.
#[test]
fn a_damaged_sheet_makes_room() {
    let mut h = Harness::yard(1);
    let home = h.home();
    h.survey(0, home, 5);
    h.pump(2);
    let h = h.restart();
    let [name] = &h.map_files()[..] else {
        panic!("{:?}", h.map_files());
    };
    let path = h.save.0.world_dir.join("maps").join(name);
    let mut bytes = fs::read(&path).unwrap();
    bytes[100] ^= 1;
    fs::write(&path, &bytes).unwrap();
    let mut h = h.restart();
    // The world goes on, and nobody touches the file as long as nothing replaces it.
    assert!(h.sheet(0, home).is_empty());
    assert_eq!(fs::read(&path).unwrap(), bytes);
    h.survey(0, home, 6);
    h.pump(2);
    let mut h = h.restart();
    assert_eq!(Harness::color(&h.sheet(0, home), home), Some(6));
    let files = h.map_files();
    assert_eq!(files.len(), 2);
    let kept = files.iter().find(|it| *it != name).unwrap();
    assert!(kept.starts_with(&format!("{name}.damaged-")), "{kept}");
    assert_eq!(fs::read(path.with_file_name(kept)).unwrap(), bytes);
}

/// A sheet that nobody can read for a while keeps its file, and so does what is new.
#[cfg(unix)]
#[test]
fn an_unreadable_sheet_waits() {
    use std::os::unix::fs::PermissionsExt;
    let mut h = Harness::yard(1);
    let home = h.home();
    // Both of these are on the same sheet.
    let other = ColumnPos(home.0 ^ IVec2::X);
    h.survey(0, home, 5);
    h.survey(0, other, 6);
    h.pump(2);
    let mut h = h.restart();
    let name = h.map_files().pop().expect("a sheet");
    let path = h.save.0.world_dir.join("maps").join(name);
    let lock = |mode| {
        let mode = fs::Permissions::from_mode(mode);
        fs::set_permissions(&path, mode).unwrap();
    };
    lock(0o000);
    if fs::read(&path).is_ok() {
        // Nothing is out of reach for the superuser.
        return;
    }
    h.survey(0, home, 7);
    h.pump(2);
    // The answer has what is in memory, and says that this is not everything.
    let answer = h.ask(0, home);
    assert_eq!(Harness::color(&answer.sheet, home), Some(7));
    assert!(!answer.whole && answer.sheet.get(other).is_none());
    h.saved();
    assert_eq!(h.map_files().len(), 1);
    lock(0o644);
    // The same session gets the rest as soon as it asks again.
    assert_eq!(Harness::color(&h.sheet(0, home), other), Some(6));
    h.saved();
    let mut h = h.restart();
    assert_eq!(h.map_files().len(), 1);
    let sheet = h.sheet(0, home);
    assert_eq!(Harness::color(&sheet, home), Some(7));
    assert_eq!(Harness::color(&sheet, other), Some(6));
}

/// The welcome names the rule, and without a map every request is in vain.
#[test]
fn worlds_can_go_without_a_map() {
    for rule in [MapRule::Full, MapRule::Plain, MapRule::Off] {
        let mut h = Harness::enter(TestWorld::with_map(rule), 1);
        assert_eq!(h.received::<Welcome>(0)[0].map, rule);
        let home = h.home();
        h.survey(0, home, 5);
        let point = h.point("");
        h.send(0, WaypointRequest::Add(point));
        h.send(0, SheetRequest(MapSheet::of(home)));
        if rule == MapRule::Off {
            h.pump(20);
            assert!(h.received::<SheetData>(0).is_empty());
            assert!(h.received::<WaypointList>(0).is_empty());
            let h = h.restart();
            assert!(h.map_files().is_empty());
        } else {
            h.pump_until(|h| !h.received::<SheetData>(0).is_empty(), 100);
            assert!(!h.points(0).is_empty());
        }
    }
}

/// Nobody loses anything else because the maps have no place on the disk. They wait in memory
/// for as long as the session lasts.
#[test]
fn a_blocked_map_holds_nothing_up() {
    let mut h = Harness::yard(1);
    let home = h.home();
    h.in_hand(0, "base:stone", 37);
    h.survey(0, home, 5);
    h.pump(2);
    let sheet = MapSheet::of(home);
    let file = format!("player0.{}.{}.bin", sheet.x, sheet.y);
    let maps = h.save.0.world_dir.join("maps");
    let blocked = maps.join(&file).with_added_extension("tmp");
    // Not even the superuser can write a file in the place of a directory.
    fs::create_dir(&blocked).unwrap();
    // The world opens again with everything but the map.
    let mut h = h.restart();
    assert!(!h.save.journal().exists() && !maps.join(&file).exists());
    assert_eq!(h.owned(0, "base:stone"), 37);
    assert!(h.sheet(0, home).is_empty());
    h.survey(0, home, 6);
    h.pump(2);
    h.saved();
    assert_eq!(Harness::color(&h.sheet(0, home), home), Some(6));
    fs::remove_dir(&blocked).unwrap();
    // The next save finds the way free.
    h.saved();
    h.pump_until(|h| h.map_files() == [file.as_str()], 100);
    let mut h = h.restart();
    assert_eq!(h.owned(0, "base:stone"), 37);
    assert_eq!(Harness::color(&h.sheet(0, home), home), Some(6));
}

/// The same goes for a directory that nobody can write to.
#[cfg(unix)]
#[test]
fn a_closed_map_directory_holds_nothing_up() {
    use std::os::unix::fs::PermissionsExt;
    let mut h = Harness::yard(1);
    let home = h.home();
    h.survey(0, home, 5);
    h.pump(2);
    let maps = h.save.0.world_dir.join("maps");
    let lock = |mode| {
        let mode = fs::Permissions::from_mode(mode);
        fs::set_permissions(&maps, mode).unwrap();
    };
    lock(0o555);
    h.in_hand(0, "base:stone", 37);
    let mut h = h.restart();
    let journal = h.save.journal();
    assert!(!journal.exists());
    assert_eq!(h.owned(0, "base:stone"), 37);
    h.survey(0, home, 5);
    h.pump(2);
    lock(0o755);
    let mut h = h.restart();
    assert_eq!(Harness::color(&h.sheet(0, home), home), Some(5));
    assert_eq!(h.owned(0, "base:stone"), 37);
}
