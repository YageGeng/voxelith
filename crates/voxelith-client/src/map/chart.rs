//! Everything that the player knows about the land, as far as this client holds it.
use std::{cmp::Reverse, time::Duration};

use bevy::{platform::collections::HashMap, prelude::*};
use typed_builder::TypedBuilder;
use voxelith_core::{
    ColumnPos, Findings, MapRule, MapSheet, MapTile, Reading, Readings,
    SheetPos, Waypoints, WorldBorder,
};
use voxelith_protocol::{
    ProspectNews, ReadingList, SheetData, SheetRequest, SurveyReceipt,
    WaypointList,
};

use super::easel::Layers;

/// What has become of the question for a sheet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Inquiry {
    /// Nobody has asked, or it is time to ask again.
    #[default]
    Open,
    /// The answer is still on its way.
    Waiting,
    /// The server has told everything.
    Settled,
    /// The server could not read the sheet. Before this time there is no use in asking.
    Later(Duration),
    /// It never could, for all the tries that there are.
    GivenUp,
}

/// One sheet of the map as far as this client knows it.
#[derive(Default, TypedBuilder)]
#[builder(field_defaults(default))]
struct Known {
    sheet: MapSheet,
    /// The columns that this session has drawn, one bit for each place on the sheet. Whatever
    /// the server sends about them is older.
    drawn: u64,
    /// The [`Chart::count`] of the last new picture on it.
    version: u64,
    /// How many new pictures on it the server has not dealt with yet.
    unsure: u32,
    inquiry: Inquiry,
    /// How often the server could not read it, one time after the other.
    failures: u32,
    /// When somebody has last looked at it or drawn on it.
    seen: Duration,
    /// When somebody has last looked at it. The surveyor draws on without that.
    looked: Duration,
}

impl Known {
    /// Whoever has not looked for so long has turned away.
    const LINGER: Duration = Duration::from_secs(1);
    /// The time before the second try. Each of the others takes twice as long.
    const PAUSE: Duration = Duration::from_secs(2);
    /// So many tries have to do until somebody looks at the sheet anew.
    const TRIES: u32 = 6;

    /// Take note of somebody who looks at the sheet, and tell whether to ask the server.
    fn look(&mut self, now: Duration) -> bool {
        let away = now.saturating_sub(self.looked) > Self::LINGER;
        if self.inquiry == Inquiry::GivenUp && away {
            self.inquiry = Inquiry::Open;
            self.failures = 0;
        }
        (self.seen, self.looked) = (now, now);
        match self.inquiry {
            Inquiry::Open => true,
            Inquiry::Later(time) => time <= now,
            Inquiry::Waiting | Inquiry::Settled | Inquiry::GivenUp => false,
        }
    }

    /// Settle the question, or put it off for a while.
    fn answer(&mut self, whole: bool, now: Duration) {
        if whole {
            self.inquiry = Inquiry::Settled;
            self.failures = 0;
            return;
        }
        let pause = Self::PAUSE * (1 << self.failures);
        self.failures += 1;
        self.inquiry = if self.failures < Self::TRIES {
            Inquiry::Later(now + pause)
        } else {
            Inquiry::GivenUp
        };
    }

    /// Tell whether nobody has looked at the sheet or drawn on it for a while.
    fn is_idle(&self, now: Duration) -> bool {
        now.saturating_sub(self.seen) > Self::LINGER
    }

    /// Tell whether the server could bring all of it back.
    fn can_go(&self, now: Duration) -> bool {
        self.is_idle(now)
            && self.unsure == 0
            && self.inquiry != Inquiry::Waiting
    }
}

/// Everything that the player knows about the land.
#[derive(Resource, TypedBuilder)]
#[builder(builder_method(vis = ""), builder_type(vis = ""))]
pub(crate) struct Chart {
    rule: MapRule,
    #[builder(default, setter(skip))]
    sheets: HashMap<SheetPos, Known>,
    /// There may be more sheets than the memory should hold.
    #[builder(default, setter(skip))]
    grown: bool,
    /// There are more of them, but somebody still needed them at the last look. The next one
    /// is worth it from this time on.
    #[builder(default, setter(skip))]
    crowded: Option<Duration>,
    #[builder(default, setter(skip))]
    pub(super) points: Waypoints,
    /// How many sheets are still on their way.
    #[builder(default, setter(skip))]
    waiting: usize,
    /// Counts every change of the map. Whatever changes takes the next number, so that none
    /// ever comes back.
    #[builder(default, setter(skip))]
    count: u64,
    /// The number of the last change of a waypoint.
    #[builder(default, setter(skip))]
    marked: u64,
    /// What the prospecting picks of the player have told so far.
    #[builder(default, setter(skip))]
    pub(super) readings: Readings,
    /// All ores that any of them tells about in the order of their codes, with the number of
    /// readings that do.
    #[builder(default, setter(skip))]
    ores: Vec<(String, usize)>,
    /// The number of the last change of a reading.
    #[builder(default, setter(skip))]
    prospected: u64,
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
    /// The pixels of all sheets may take so many bytes, which is as much as 512 whole sheets
    /// have. Those that somebody looks at stay in any case.
    const BYTES: usize = 64 << 20;
    /// So many sheets without any picture may stay, only to know that there is none.
    const BLANKS: usize = 1024;

    /// Tell whether this world has a map at all.
    pub(crate) fn exists(chart: Option<Res<'_, Self>>) -> bool {
        chart.is_some_and(|chart| chart.rule != MapRule::Off)
    }

    /// Tell whether the screen may show coordinates in this world.
    pub(crate) fn tells_places(&self) -> bool {
        self.rule == MapRule::Full
    }

    /// Lend the waypoints of the player.
    pub(crate) fn points(&self) -> &Waypoints {
        &self.points
    }

    /// Name the version of the waypoints.
    pub(super) fn marked(&self) -> u64 {
        self.marked
    }

    /// Name the version of the readings.
    pub(super) fn prospected(&self) -> u64 {
        self.prospected
    }

    /// List the codes of all ores that any reading tells about.
    pub(super) fn ores(&self) -> impl Iterator<Item = &str> {
        self.ores.iter().map(|(ore, _)| ore.as_str())
    }

    /// Give the next change its number.
    fn tick(&mut self) -> u64 {
        self.count += 1;
        self.count
    }

    /// Take over what the server knows.
    pub(super) fn follow(
        mut chart: ResMut<'_, Self>,
        time: Res<'_, Time<Real>>,
        (mut sheets, mut receipts): (
            MessageReader<'_, '_, SheetData>,
            MessageReader<'_, '_, SurveyReceipt>,
        ),
        mut lists: MessageReader<'_, '_, WaypointList>,
        mut readings: MessageReader<'_, '_, ReadingList>,
        mut news: MessageReader<'_, '_, ProspectNews>,
    ) {
        let now = time.elapsed();
        for data in sheets.read() {
            chart.receive(data, now);
        }
        for &SurveyReceipt(column) in receipts.read() {
            chart.confirm(column);
        }
        if let Some(WaypointList(points)) = lists.read().last() {
            chart.points = points.clone();
            chart.marked = chart.tick();
        }
        // The list only comes on arrival, before anything new.
        if let Some(ReadingList(readings)) = readings.read().last() {
            chart.readings = Readings::default();
            chart.ores.clear();
            for reading in readings.iter() {
                chart.note(reading.clone());
            }
            chart.prospected = chart.tick();
        }
        for found in news.read() {
            if let ProspectNews::Density(new) = found
                && new.kept
                && let Findings::Whole(reading) = &new.findings
            {
                chart.note(reading.clone());
            }
        }
        if chart.grown || chart.crowded.is_some_and(|time| time <= now) {
            chart.trim(now);
        }
    }

    /// Write a reading down, which can take the last sign of an ore away.
    fn note(&mut self, reading: Reading) {
        let old = self.readings.get(reading.pos).cloned();
        if !self.readings.insert(reading.clone()) {
            return;
        }
        self.prospected = self.tick();
        let find = |ores: &[(String, usize)], ore: &str| {
            ores.binary_search_by(|(other, _)| other.as_str().cmp(ore))
        };
        for sign in reading.signs {
            let place = find(&self.ores, &sign.ore);
            match place.map(|at| self.ores.get_mut(at)) {
                Ok(Some((_, count))) => *count += 1,
                Ok(None) => {},
                Err(at) => self.ores.insert(at, (sign.ore, 1)),
            }
        }
        for sign in old.into_iter().flat_map(|it| it.signs) {
            if let Ok(at) = find(&self.ores, &sign.ore)
                && let Some((_, count)) = self.ores.get_mut(at)
            {
                *count -= 1;
                if *count == 0 {
                    self.ores.remove(at);
                }
            }
        }
    }

    /// Add the older knowledge of the server to what this session has drawn already.
    fn receive(&mut self, data: &SheetData, now: Duration) {
        // Whatever nobody waits for has been here, or comes from a server that makes it up.
        let known = self.sheets.get_mut(&data.pos);
        let Some(own) = known.filter(|it| it.inquiry == Inquiry::Waiting)
        else {
            return;
        };
        self.waiting -= 1;
        own.answer(data.whole, now);
        for (slot, tile) in data.sheet.tiles() {
            if own.drawn & (1 << slot) == 0 {
                let column = MapSheet::column(data.pos, slot);
                own.sheet.insert(column, tile.clone());
                self.count += 1;
                own.version = self.count;
                self.grown = true;
            }
        }
    }

    /// The server has dealt with a new picture, so nobody else has to keep it.
    fn confirm(&mut self, column: ColumnPos) {
        if let Some(own) = self.sheets.get_mut(&MapSheet::of(column)) {
            own.unsure = own.unsure.saturating_sub(1);
        }
    }

    /// Tell which version of the map the layers show in this range of sheets. The same range
    /// looks the same for as long as the number stays.
    pub(super) fn version(&self, range: [IVec2; 2], layers: Layers) -> u64 {
        let marks = if layers.marks { self.marked } else { 0 };
        let readings = layers.readings.map_or(0, |_| self.prospected);
        let land = Self::range(range)
            .filter(|_| layers.land)
            .filter_map(|pos| Some(self.sheets.get(&pos)?.version));
        land.fold(marks.max(readings), u64::max)
    }

    /// List all sheets from the first to the last one.
    fn range([first, last]: [IVec2; 2]) -> impl Iterator<Item = SheetPos> {
        let rows = first.y..=last.y;
        rows.flat_map(move |y| {
            (first.x..=last.x).map(move |x| SheetPos(IVec2::new(x, y)))
        })
    }

    /// List what is known of one sheet, column by column.
    pub(super) fn tiles(
        &self,
        range: [IVec2; 2],
    ) -> impl Iterator<Item = (ColumnPos, &MapTile)> {
        Self::range(range)
            .filter_map(|pos| Some((pos, &self.sheets.get(&pos)?.sheet)))
            .flat_map(|(pos, sheet)| {
                let tiles = sheet.tiles();
                tiles.map(move |(at, tile)| (MapSheet::column(pos, at), tile))
            })
    }

    /// Look up the picture of a column.
    pub(super) fn tile(&self, column: ColumnPos) -> Option<&MapTile> {
        self.sheets.get(&MapSheet::of(column))?.sheet.get(column)
    }

    /// Tell whether this session has drawn a column.
    pub(super) fn is_drawn(&self, column: ColumnPos) -> bool {
        let own = self.sheets.get(&MapSheet::of(column));
        own.is_some_and(|it| it.drawn & (1 << MapSheet::slot(column)) != 0)
    }

    /// Put a fresh picture onto the map, and tell whether it differs from the last one. If it
    /// does, the server has to get it.
    pub(super) fn draw(
        &mut self,
        column: ColumnPos,
        tile: &MapTile,
        now: Duration,
    ) -> bool {
        let own = self.sheets.entry(MapSheet::of(column)).or_default();
        own.drawn |= 1 << MapSheet::slot(column);
        own.seen = now;
        if own.sheet.get(column) == Some(tile) {
            return false;
        }
        own.sheet.insert(column, tile.clone());
        self.count += 1;
        own.version = self.count;
        own.unsure += 1;
        self.grown = true;
        true
    }

    /// Ask for the sheets that somebody looks at, those in the middle first. Whatever does
    /// not fit in at once follows in one of the next frames.
    pub(super) fn want(
        &mut self,
        range: [IVec2; 2],
        border: WorldBorder,
        now: Duration,
        requests: &mut MessageWriter<'_, SheetRequest>,
    ) {
        let free = Self::WAITING.saturating_sub(self.waiting);
        let mut missing = Vec::new();
        for pos in Self::range(range) {
            let known = self.sheets.get_mut(&pos);
            // Beyond the walls there is nothing to know.
            let asks = known.map_or_else(
                || MapSheet::is_inside(pos, border),
                |it| it.look(now),
            );
            if asks && free > 0 {
                missing.push(pos);
            }
        }
        if missing.is_empty() {
            return;
        }
        let [first, last] = range;
        // Twice the distance from the middle, which can lie between two sheets.
        let away = |pos: &SheetPos| (pos.0 * 2 - first - last).length_squared();
        if missing.len() > free {
            missing.select_nth_unstable_by_key(free - 1, away);
            missing.truncate(free);
        }
        missing.sort_unstable_by_key(away);
        for pos in missing {
            self.waiting += 1;
            self.grown = true;
            let known = self.sheets.entry(pos).or_default();
            known.inquiry = Inquiry::Waiting;
            (known.seen, known.looked) = (now, now);
            requests.write(SheetRequest(pos));
        }
    }

    /// Forget sheets while there are too many, those first that nobody has looked at for the
    /// longest time. The server has all of them, and brings them back on demand.
    fn trim(&mut self, now: Duration) {
        self.grown = false;
        self.crowded = None;
        let (mut bytes, mut blanks) = (0, 0);
        for known in self.sheets.values() {
            bytes += known.sheet.size();
            blanks += usize::from(known.sheet.is_empty());
        }
        if bytes <= Self::BYTES && blanks <= Self::BLANKS {
            return;
        }
        let old = self.sheets.iter().filter(|(_, it)| it.can_go(now));
        let mut old: Vec<_> = old
            .map(|(&pos, it)| (it.seen, it.sheet.size(), pos))
            .collect();
        // The oldest one is at the end.
        old.sort_unstable_by_key(|&(seen, ..)| Reverse(seen));
        while bytes > Self::BYTES || blanks > Self::BLANKS {
            let Some((_, size, pos)) = old.pop() else {
                // Whoever looks at them now turns away some time.
                self.crowded = Some(now + Known::LINGER);
                return;
            };
            let excess = match size {
                0 => blanks > Self::BLANKS,
                _ => bytes > Self::BYTES,
            };
            if excess {
                self.sheets.remove(&pos);
                bytes -= size;
                blanks -= usize::from(size == 0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use bevy::ecs::system::{RunSystemOnce, SystemState};
    use voxelith_core::{COLUMN_CELLS, OreSign, Waypoint, WaypointIcon};
    use voxelith_protocol::WaypointRequest;
    use voxelith_server::{ServerConfig, ServerHandle, WorldRules};

    use super::*;
    use crate::{map::tests::Desk, tests::Harness};

    impl Chart {
        /// Put a mark onto the map without a server.
        pub(crate) fn mark(&mut self, icon: WaypointIcon) {
            let mark = Waypoint::builder().icon(icon).pos(IVec2::ZERO).build();
            self.points.add(mark, WorldBorder(100)).unwrap();
        }

        /// Look at some sheets after so many seconds, and list the requests that come of it.
        fn look(&mut self, view: [IVec2; 2], seconds: f64) -> Vec<IVec2> {
            let mut world = World::new();
            world.init_resource::<Messages<SheetRequest>>();
            let mut state =
                SystemState::<MessageWriter<'_, SheetRequest>>::new(&mut world);
            let mut requests = state.get_mut(&mut world).unwrap();
            let now = Duration::from_secs_f64(seconds);
            self.want(view, WorldBorder(1_000_000), now, &mut requests);
            let mut sent = world.resource_mut::<Messages<SheetRequest>>();
            sent.drain().map(|SheetRequest(pos)| pos.0).collect()
        }

        /// Answer one request after so many seconds.
        fn hear(&mut self, pos: IVec2, color: Option<u16>, seconds: f64) {
            let mut sheet = MapSheet::default();
            for slot in 0..color.map_or(0, |_| MapSheet::TILES) {
                let column = MapSheet::column(SheetPos(pos), slot);
                sheet.insert(column, Desk::tile(color.unwrap()));
            }
            let whole = true;
            let now = Duration::from_secs_f64(seconds);
            self.receive(
                &SheetData {
                    pos: SheetPos(pos),
                    sheet,
                    whole,
                },
                now,
            );
        }
    }

    /// The server fills in what this session has not seen itself, and hears of every sheet
    /// only once.
    #[test]
    fn fresh_pictures_win_over_old_ones() {
        let mut session = Harness::bundled(None);
        let sheets = |session: &mut Harness| -> Vec<IVec2> {
            let world = session.0.world_mut();
            let mut sent = world.resource_mut::<Messages<SheetRequest>>();
            sent.drain().map(|SheetRequest(pos)| pos.0).collect()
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
        assert!(chart.draw(ColumnPos(own), &Desk::tile(5), Duration::ZERO));
        assert!(!chart.draw(ColumnPos(own), &Desk::tile(5), Duration::ZERO));
        let mut sheet = MapSheet::default();
        sheet.insert(ColumnPos(own), Desk::tile(1));
        sheet.insert(ColumnPos(other), Desk::tile(2));
        let pos = MapSheet::of(ColumnPos(own));
        session.0.world_mut().write_message(SheetData {
            pos,
            sheet,
            whole: true,
        });
        for _ in 0..5 {
            session.0.update();
        }
        assert_eq!(sheets(&mut session), []);
        let chart = session.0.world().resource::<Chart>();
        assert_eq!(chart.waiting, 3);
        assert_eq!(chart.tile(ColumnPos(own)), Some(&Desk::tile(5)));
        assert_eq!(chart.tile(ColumnPos(other)), Some(&Desk::tile(2)));
        assert_eq!(chart.tile(ColumnPos::default()), None);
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
        let sums = |chart: &Chart| layers.map(|it| chart.version(range, it));
        let before = sums(&chart);
        chart.draw(ColumnPos::default(), &Desk::tile(5), Duration::ZERO);
        let drawn = sums(&chart);
        let differs = |a: [u64; 3], b: [u64; 3]| {
            std::array::from_fn::<_, 3, _>(|i| a[i] != b[i])
        };
        assert_eq!(differs(before, drawn), [true, false, true]);
        chart.marked = chart.tick();
        assert_eq!(differs(drawn, sums(&chart)), [true, true, false]);
    }

    /// A sheet that the server cannot read is asked for again, less and less often and only
    /// while somebody looks at it. The pictures come as soon as the file does.
    #[test]
    fn unreadable_sheets_get_another_try() {
        let mut chart = Chart::from(MapRule::Full);
        let pos = IVec2::new(3, 4);
        let fail = |chart: &mut Chart, seconds| {
            let sheet = MapSheet::default();
            let whole = false;
            let now = Duration::from_secs_f64(seconds);
            chart.receive(
                &SheetData {
                    pos: SheetPos(pos),
                    sheet,
                    whole,
                },
                now,
            );
        };
        assert_eq!(chart.look([pos; 2], 0.), [pos]);
        let mut tries = Vec::new();
        fail(&mut chart, 0.);
        // Somebody looks at it ten times in every second, for five minutes.
        for tenth in 1..3000 {
            let now = f64::from(tenth) / 10.;
            if !chart.look([pos; 2], now).is_empty() {
                tries.push(tenth);
                fail(&mut chart, now);
            }
        }
        assert_eq!(tries, [20, 60, 140, 300, 620]);
        assert_eq!(chart.waiting, 0);
        // Whoever turns away and comes back wants to know again.
        assert_eq!(chart.look([IVec2::ZERO; 2], 400.), [IVec2::ZERO]);
        assert_eq!(chart.look([pos; 2], 400.), [pos]);
        // Nobody asks twice at the same time, and nobody asks after the answer.
        assert!(chart.look([pos; 2], 500.).is_empty());
        chart.hear(pos, Some(9), 500.);
        assert_eq!(
            chart.tile(MapSheet::column(SheetPos(pos), 0)),
            Some(&Desk::tile(9))
        );
        assert!(chart.look([pos; 2], 900.).is_empty());
        assert_eq!(chart.waiting, 1);
    }

    /// The surveyor goes on with a closed map, which is no look at it. Whoever opens it again
    /// asks anew for what nobody could read before.
    #[test]
    fn drawing_is_no_look() {
        let mut chart = Chart::from(MapRule::Full);
        let pos = IVec2::ZERO;
        let mut now = 0.;
        for _ in 0..Known::TRIES {
            while chart.look([pos; 2], now).is_empty() {
                now += 0.5;
            }
            let sheet = MapSheet::default();
            let data = SheetData {
                pos: SheetPos(pos),
                sheet,
                whole: false,
            };
            chart.receive(&data, Duration::from_secs_f64(now));
        }
        assert_eq!(chart.sheets[&SheetPos(pos)].inquiry, Inquiry::GivenUp);
        for _ in 0..20 {
            now += 0.5;
            chart.draw(
                ColumnPos(pos),
                &Desk::tile(1),
                Duration::from_secs_f64(now),
            );
        }
        assert_eq!(chart.look([pos; 2], now), [pos]);
    }

    /// Answers that nobody waits for change nothing, and beyond the walls nobody asks.
    #[test]
    fn only_open_questions_get_answers() {
        let mut chart = Chart::from(MapRule::Full);
        chart.hear(IVec2::ONE, Some(9), 0.);
        assert!(chart.sheets.is_empty() && chart.waiting == 0);
        let far = IVec2::splat(4000);
        assert_eq!(chart.look([far; 2], 0.), []);
        assert!(chart.sheets.is_empty());
    }

    /// The sheets in the middle come first.
    #[test]
    fn the_middle_comes_first() {
        let mut chart = Chart::from(MapRule::Full);
        let view = [IVec2::new(-10, -6), IVec2::new(10, 6)];
        let first = chart.look(view, 0.);
        assert_eq!(first.len(), Chart::WAITING);
        assert_eq!(first[0], IVec2::ZERO);
        let away: Vec<_> = first.iter().map(|it| it.length_squared()).collect();
        assert!(away.is_sorted() && away[7] == 2, "{away:?}");
        assert_eq!(chart.look(view, 0.), []);
    }

    /// The memory of a long walk stays small. What somebody looks at, waits for or has just
    /// drawn is there in any case, and the rest comes back.
    #[test]
    fn old_sheets_make_room() {
        let mut chart = Chart::from(MapRule::Full);
        let at = |x| IVec2::new(x, 0);
        let size = usize::from(MapSheet::TILES) * 2 * COLUMN_CELLS;
        let most = Chart::BYTES / size;
        // The server has not heard of this one, and has not answered for the other one.
        let (fresh, open) = (at(-10), at(-20));
        let drawn = MapSheet::column(SheetPos(fresh), 3);
        assert!(chart.draw(drawn, &Desk::tile(1), Duration::ZERO));
        assert_eq!(chart.look([open; 2], 0.), [open]);
        let mut now = 0.;
        for x in 0..2 * most as i32 {
            now += 2.;
            assert_eq!(chart.look([at(0); 2], now).len(), usize::from(x == 0));
            if x > 0 {
                assert_eq!(chart.look([at(x); 2], now), [at(x)]);
            }
            chart.hear(at(x), Some(7), now);
            chart.trim(Duration::from_secs_f64(now));
        }
        let kept = |chart: &Chart| {
            let mut all: Vec<_> = chart.sheets.keys().map(|it| it.x).collect();
            all.sort_unstable();
            all
        };
        let last = 2 * most as i32;
        // All but the one tile of the unconfirmed sheet is worth a whole sheet.
        let rest = last - (most as i32 - 2)..last;
        let expected: Vec<_> = [-20, -10, 0].into_iter().chain(rest).collect();
        assert_eq!(kept(&chart), expected);
        // The receipt lets go of the drawn one, which is by far the oldest.
        chart.confirm(drawn);
        chart.trim(Duration::from_secs_f64(now));
        assert!(
            chart.sheets.contains_key(&SheetPos(fresh)),
            "there is room for it"
        );
        now += 2.;
        chart.look([at(last); 2], now);
        chart.hear(at(last), Some(7), now);
        chart.trim(Duration::from_secs_f64(now));
        assert!(!chart.sheets.contains_key(&SheetPos(fresh)));
        // What has gone comes back with a number of its own.
        let version = chart.count;
        assert_eq!(chart.look([at(1); 2], now), [at(1)]);
        chart.hear(at(1), Some(7), now);
        assert!(chart.version([at(1); 2], Layers::ALL) > version);
    }

    /// Sheets that nobody can spare now go later, without any new one that would remind of it.
    #[test]
    fn crowds_thin_out_after_the_last_look() {
        let mut chart = Chart::from(MapRule::Full);
        let tiles = usize::from(MapSheet::TILES);
        let size = tiles * COLUMN_CELLS * size_of::<u16>();
        let most = (Chart::BYTES / size) as i32;
        let view = [IVec2::ZERO, IVec2::new(most + 9, 0)];
        loop {
            let sent = chart.look(view, 1.);
            if sent.is_empty() {
                break;
            }
            for pos in sent {
                chart.hear(pos, Some(7), 1.);
            }
        }
        let mut world = World::new();
        world.insert_resource(chart);
        world.init_resource::<Time<Real>>();
        world.init_resource::<Messages<SheetData>>();
        world.init_resource::<Messages<SurveyReceipt>>();
        world.init_resource::<Messages<WaypointList>>();
        world.init_resource::<Messages<ReadingList>>();
        world.init_resource::<Messages<ProspectNews>>();
        for (seconds, count) in [(1., most + 10), (1.5, most + 10), (3., most)]
        {
            let now = Duration::from_secs_f64(seconds);
            let mut time = world.resource_mut::<Time<Real>>();
            let step = now.saturating_sub(time.elapsed());
            time.advance_by(step);
            world.run_system_once(Chart::follow).unwrap();
            let chart = world.resource::<Chart>();
            let left = i32::try_from(chart.sheets.len()).unwrap();
            assert_eq!(left, count, "{seconds}");
        }
        assert_eq!(world.resource::<Chart>().crowded, None);
    }

    /// Land without any picture leaves no endless trail either.
    #[test]
    fn blank_sheets_make_room() {
        let mut chart = Chart::from(MapRule::Full);
        for x in 0..3 * Chart::BLANKS as i32 {
            let (pos, now) = (IVec2::new(x, 0), f64::from(x) * 2.);
            assert_eq!(chart.look([pos; 2], now), [pos]);
            chart.hear(pos, None, now);
            chart.trim(Duration::from_secs_f64(now));
        }
        assert_eq!(chart.sheets.len(), Chart::BLANKS);
        // The oldest ones are gone, and somebody can ask for them again.
        assert_eq!(chart.look([IVec2::ZERO; 2], 1e5), [IVec2::ZERO]);
    }

    /// The list of the ores follows every new reading, as if somebody had counted again.
    #[test]
    fn ores_come_and_go_with_their_readings() {
        let mut chart = Chart::from(MapRule::Full);
        let read = |x, ores: &[&str]| Reading {
            pos: IVec2::new(x, 0),
            signs: ores
                .iter()
                .map(|ore| OreSign {
                    ore: (*ore).to_owned(),
                    density: 50,
                    odds: 1,
                })
                .collect(),
        };
        for (reading, expected) in [
            (read(0, &["tin", "coal"]), vec!["coal", "tin"]),
            (read(40, &["zinc", "coal"]), vec!["coal", "tin", "zinc"]),
            // Another one from the same column takes the place of the first one.
            (read(9, &["coal", "gold"]), vec!["coal", "gold", "zinc"]),
            (read(41, &[]), vec!["coal", "gold"]),
            (read(1, &[]), vec![]),
        ] {
            let before = chart.prospected();
            chart.note(reading);
            assert_eq!(chart.ores().collect::<Vec<_>>(), expected);
            assert!(chart.prospected() > before);
        }
    }

    /// How much a frame costs for the largest view, and how much another reading.
    #[test]
    #[ignore = "a measurement for release builds"]
    fn measure_a_frame() {
        let view = [IVec2::new(-13, -8), IVec2::new(12, 7)];
        let mut world = World::new();
        world.init_resource::<Messages<SheetRequest>>();
        let mut state =
            SystemState::<MessageWriter<'_, SheetRequest>>::new(&mut world);
        let mut requests = state.get_mut(&mut world).unwrap();
        let (border, now) = (WorldBorder(1_000_000), Duration::ZERO);
        let mut least = [Duration::MAX; 3];
        for _ in 0..300 {
            let mut chart = Chart::from(MapRule::Full);
            let start = Instant::now();
            chart.want(view, border, now, &mut requests);
            std::hint::black_box(chart.version(view, Layers::ALL));
            least[0] = least[0].min(start.elapsed());
        }
        let mut chart = Chart::from(MapRule::Full);
        for pos in Chart::range(view) {
            let column = MapSheet::column(pos, 0);
            chart.draw(column, &Desk::tile(5), now);
            chart.sheets.get_mut(&pos).unwrap().inquiry = Inquiry::Settled;
        }
        for i in 0..2048 {
            let ores = 0..8;
            chart.note(Reading {
                pos: IVec2::new(i * 32, 0),
                signs: ores
                    .map(|ore| OreSign {
                        ore: format!("some-long-ore-name-{ore}"),
                        density: 90 - ore * 10,
                        odds: 5,
                    })
                    .collect(),
            });
        }
        let last = chart.readings.iter().last().unwrap().clone();
        for _ in 0..300 {
            let start = Instant::now();
            chart.want(view, border, now, &mut requests);
            std::hint::black_box(chart.version(view, Layers::ALL));
            least[1] = least[1].min(start.elapsed());
            let next = last.clone();
            let start = Instant::now();
            chart.note(next);
            least[2] = least[2].min(start.elapsed());
        }
        let [nothing, all, reading] = least;
        println!("416 sheets, none known: {nothing:?}, all known: {all:?}");
        println!("one of 2048 readings: {reading:?}");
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
                if known.inquiry == Inquiry::Open {
                    known.inquiry = Inquiry::Waiting;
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
