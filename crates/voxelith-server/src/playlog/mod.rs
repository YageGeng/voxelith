//! Note for each survival player what the first days are like, to balance them later.
//!
//! The notes stay in the world folder. Nothing in the game depends on them.
mod sheet;

use std::collections::HashSet;

use bevy::{math::DVec3, prelude::*};
use typed_builder::TypedBuilder;
use voxelith_climate::{CalendarConfig, GameTime};
use voxelith_core::{Content, DamageCause, GameMode, Inventory, ItemId};
use voxelith_protocol::{PlayerName, PlayerPose};

use crate::{
    HeldUse, Mining, PlayerInventory, WorldClock, WorldSave, world::Registry,
};
use sheet::{Event, Moment, Sheet};

/// Something that only the system that did it knows about.
#[derive(Message)]
pub(crate) struct Note {
    pub player: Entity,
    pub news: News,
}

pub(crate) enum News {
    /// The player lit a fire.
    Lit,
    /// An item found no room. Each one counts once.
    Full,
    /// The rules forbade an action, for this reason.
    Refused(&'static str, &'static str),
    /// The player ate, or used up some of what they had eaten.
    Satiety(f64),
    /// The player died here. The body may be elsewhere by the end of the tick.
    Died(DamageCause, DVec3),
}

/// What the carried items are worth to a player.
#[derive(Clone, Copy, Default, PartialEq)]
struct Stock {
    worth: [f64; 2],
    items: u32,
}

impl Stock {
    const NAMES: [&str; 2] = ["fuel_hours", "durability"];

    /// Add up every stack that a player carries.
    fn of(inventory: &Inventory, content: &Content) -> Self {
        let mut stock = Self::default();
        for stack in inventory.stacks() {
            let Some(def) = content.items.def(stack.item) else {
                continue;
            };
            let count = f64::from(stack.count);
            let fuel = def.fuel_hours.unwrap_or_default();
            let uses = f64::from(stack.durability.unwrap_or_default());
            let worth = [fuel.into(), uses];
            for (sum, one) in stock.worth.iter_mut().zip(worth) {
                *sum += one * count;
            }
            stock.items += u32::from(stack.count);
        }
        stock
    }
}

/// How much of one thing came in and went out.
#[derive(Clone, Copy, Default, PartialEq)]
struct Tally {
    gained: f64,
    spent: f64,
}

impl Tally {
    /// Book one change on the side where it belongs.
    fn book(&mut self, change: f64) {
        self.gained += change.max(0.);
        self.spent += (-change).max(0.);
    }
}

/// What came in and went out since the last day ended.
#[derive(Default, PartialEq)]
struct Flow {
    /// The player's own satiety, not that of the food in the bags.
    satiety: Tally,
    goods: [Tally; 2],
    full: u32,
}

impl Flow {
    /// Book one change of the inventory. Moving things around changes nothing.
    fn book(&mut self, before: Stock, after: Stock) {
        let changes = after.worth.into_iter().zip(before.worth);
        for ((after, before), tally) in changes.zip(&mut self.goods) {
            tally.book(after - before);
        }
    }

    /// List the sums under the names that the file uses.
    fn rows(&self) -> impl Iterator<Item = (String, f64)> {
        let goods = Stock::NAMES.into_iter().zip(self.goods);
        std::iter::once(("satiety", self.satiety))
            .chain(goods)
            .flat_map(|(name, Tally { gained, spent })| {
                [
                    (format!("{name}_in"), gained),
                    (format!("{name}_out"), spent),
                ]
            })
            .chain([("no_room".to_owned(), self.full.into())])
    }
}

/// The time since a player last found something new.
#[derive(TypedBuilder)]
struct Search {
    since: f64,
    /// Where the player was one second ago.
    pos: DVec3,
    #[builder(default)]
    walked: f64,
    #[builder(default)]
    seconds: u32,
    /// Seconds in which the player mined, held a button, or gained or lost something.
    #[builder(default)]
    busy: u32,
    /// Whether the current second is one of them.
    #[builder(default)]
    active: bool,
    #[builder(default)]
    refused: Option<[&'static str; 2]>,
    /// Where the player was when the search had taken too long.
    #[builder(default)]
    stuck: Option<Moment>,
}

impl Search {
    /// Seconds without anything new that count as being stuck.
    const PATIENCE: f64 = 300.;
    /// Blocks that somebody covers without going anywhere.
    const PACING: f64 = 16.;
    /// One busy second out of this many makes it work.
    const WORK: u32 = 5;

    /// Account for one second, and remember where the patience ran out.
    fn step(&mut self, online: f64, moment: Moment) {
        self.seconds += 1;
        self.busy += u32::from(std::mem::take(&mut self.active));
        self.walked += moment.pos.distance(self.pos);
        self.pos = moment.pos;
        if online - self.since >= Self::PATIENCE {
            self.stuck.get_or_insert(moment);
        }
    }

    /// Tell what the player was doing all this time.
    fn activity(&self) -> &'static str {
        if self.busy * Self::WORK >= self.seconds {
            "working"
        } else if self.walked >= Self::PACING {
            "searching"
        } else {
            "idle"
        }
    }
}

/// The notes on one player, bound to the lifetime of the player entity.
#[derive(Component, TypedBuilder)]
pub(crate) struct Playlog {
    sheet: Sheet,
    search: Search,
    /// The stock after the last change.
    stock: Stock,
    #[builder(default)]
    flow: Flow,
    day: i64,
    /// Every kind of item seen in this session.
    known: HashSet<ItemId>,
}

/// Everything the notes look at. Mining and holding a button count as work.
type Followed<'a> = (
    &'a PlayerPose,
    &'a PlayerInventory,
    Has<Mining>,
    Has<HeldUse>,
    &'a mut Playlog,
);

impl Playlog {
    /// Items with this tag are steps on the way through the first days.
    const MILESTONE: &str = "milestone";

    /// Count the whole days since the start of the calendar.
    fn day(time: GameTime) -> i64 {
        time.total_days().floor() as i64
    }

    /// Open the file of every new survival player.
    pub(crate) fn join(
        mut commands: Commands<'_, '_>,
        clock: Res<'_, WorldClock>,
        save: Res<'_, WorldSave>,
        registry: Res<'_, Registry>,
        players: Query<
            '_,
            '_,
            (Entity, &PlayerName, &PlayerPose, &PlayerInventory),
            Added<PlayerInventory>,
        >,
    ) {
        for (id, name, pose, player) in &players {
            if player.mode != GameMode::Survival {
                continue;
            }
            let path = match save.playlog_path(&name.0) {
                Ok(path) => path,
                Err(err) => {
                    tracing::warn!("cannot keep notes on player {id}: {err}");
                    continue;
                },
            };
            let mut sheet = Sheet::open(path);
            let time = clock.time();
            let pos = pose.position;
            let date = time.date(&clock.calendar());
            sheet.add(Event::Join, "", None, Moment { date, pos });
            let inventory = &player.inventory;
            commands.entity(id).insert(
                Self::builder()
                    .search(
                        Search::builder().since(sheet.online).pos(pos).build(),
                    )
                    .sheet(sheet)
                    .stock(Stock::of(inventory, &registry.0))
                    .day(Self::day(time))
                    .known(inventory.stacks().map(|stack| stack.item).collect())
                    .build(),
            );
        }
    }

    /// End the last day before anything counts for the new one.
    pub(crate) fn turn_day(
        clock: Res<'_, WorldClock>,
        mut players: Query<'_, '_, (&PlayerPose, &mut Self)>,
    ) {
        let today = Self::day(clock.time());
        for (pose, mut log) in &mut players {
            if log.day != today {
                log.end_day(&clock, pose.position);
                log.day = today;
            }
        }
    }

    /// Take down what the other systems report.
    pub(crate) fn listen(
        clock: Res<'_, WorldClock>,
        mut notes: MessageReader<'_, '_, Note>,
        mut players: Query<'_, '_, (&PlayerPose, &mut Self)>,
    ) {
        let date = clock.time().date(&clock.calendar());
        for Note { player, news } in notes.read() {
            let Ok((pose, mut log)) = players.get_mut(*player) else {
                continue;
            };
            match *news {
                News::Full => log.flow.full += 1,
                News::Refused(action, reason) => {
                    log.search.refused = Some([action, reason]);
                },
                News::Satiety(change) => log.flow.satiety.book(change),
                News::Died(cause, pos) => {
                    let cause = format!("{cause:?}").to_lowercase();
                    let moment = Moment { date, pos };
                    log.sheet.add(Event::Death, &cause, None, moment);
                },
                News::Lit => {
                    let pos = pose.position;
                    let moment = Moment { date, pos };
                    if log.sheet.first("fire", moment) {
                        log.end_search(pos);
                    }
                },
            }
        }
    }

    /// Follow every player at the end of a tick, before the changes go out.
    pub(crate) fn watch(
        clock: Res<'_, WorldClock>,
        time: Res<'_, Time<Fixed>>,
        registry: Res<'_, Registry>,
        mut players: Query<'_, '_, Followed<'_>>,
    ) {
        let content = &registry.0;
        let date = clock.time().date(&clock.calendar());
        for (pose, player, mining, holding, mut log) in &mut players {
            let log = &mut *log;
            let pos = pose.position;
            let moment = Moment { date, pos };
            let second = log.sheet.online.floor();
            log.sheet.online += time.delta_secs_f64();
            log.search.active |= mining || holding;
            // Every change of the inventory goes out in the same tick, and only then.
            if player.has_news() {
                let stock = Stock::of(&player.inventory, content);
                log.search.active |= stock != log.stock;
                log.flow.book(log.stock, stock);
                log.stock = stock;
                if log.discover(&player.inventory, content, moment) {
                    log.end_search(pos);
                }
            }
            if log.sheet.online.floor() > second {
                log.search.step(log.sheet.online, moment);
            }
        }
    }

    /// Note every new kind of item, and the first of each milestone.
    fn discover(
        &mut self,
        inventory: &Inventory,
        content: &Content,
        moment: Moment,
    ) -> bool {
        let mut news = false;
        for stack in inventory.stacks() {
            if !self.known.insert(stack.item) {
                continue;
            }
            news = true;
            let milestone = content.items.tag(Self::MILESTONE);
            if let Some(def) = content.items.def(stack.item)
                && milestone.is_some_and(|tag| def.tags.contains(&tag))
            {
                self.sheet.first(&def.code, moment);
            }
        }
        news
    }

    /// Start to wait for the next find, and note the last wait if it took too long.
    fn end_search(&mut self, pos: DVec3) {
        let next = Search::builder().since(self.sheet.online).pos(pos);
        let search = std::mem::replace(&mut self.search, next.build());
        let Some(moment) = search.stuck else {
            return;
        };
        let mut detail = search.activity().to_owned();
        if let Some(refused) = search.refused {
            detail.push_str(", refused ");
            detail.push_str(&refused.join(": "));
        }
        let seconds = self.sheet.online - search.since;
        self.sheet.add(Event::Stuck, &detail, Some(seconds), moment);
    }

    /// Sum up what the day has brought, dated on its last minute.
    fn end_day(&mut self, clock: &WorldClock, pos: DVec3) {
        let hours = (self.day + 1) as f64 * CalendarConfig::HOURS_PER_DAY;
        let end = GameTime {
            total_hours: (hours - 1. / 60.).min(clock.time().total_hours),
        };
        let date = end.date(&clock.calendar());
        for (name, sum) in std::mem::take(&mut self.flow).rows() {
            let moment = Moment { date, pos };
            self.sheet.add(Event::Day, &name, Some(sum), moment);
        }
    }

    /// Write the new rows along with the world.
    pub(crate) fn save(mut logs: Query<'_, '_, &mut Self>) {
        for mut log in &mut logs {
            log.sheet.save();
        }
    }

    /// Close the file of a player who leaves, before the entity is gone.
    pub(crate) fn leave(
        remove: On<'_, '_, Remove<Self>>,
        clock: Res<'_, WorldClock>,
        mut players: Query<'_, '_, (&PlayerPose, &mut Self)>,
    ) {
        let Ok((pose, mut log)) = players.get_mut(remove.entity) else {
            return;
        };
        let pos = pose.position;
        // Nothing else keeps the sums of a day that has not ended.
        if log.flow != Flow::default() {
            log.end_day(&clock, pos);
        }
        log.end_search(pos);
        let date = clock.time().date(&clock.calendar());
        log.sheet.add(Event::Leave, "", None, Moment { date, pos });
        log.sheet.save();
    }

    /// Let everybody leave before the server stops.
    pub(crate) fn finish(
        mut commands: Commands<'_, '_>,
        players: Query<'_, '_, Entity, With<Self>>,
    ) {
        for id in &players {
            commands.entity(id).remove::<Self>();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Walking around is a search, and one busy second in five is work.
    #[test]
    fn searches_tell_what_the_player_did() {
        let date = GameTime { total_hours: 900. }.date(&default());
        let play = |step: f64, work: u32| {
            let mut search =
                Search::builder().since(10.).pos(DVec3::ZERO).build();
            for second in 1..=400 {
                search.active = second % work == 0;
                let pos = DVec3::X * step * f64::from(second);
                let moment = Moment { date, pos };
                search.step(10. + f64::from(second), moment);
            }
            // The place is where the patience ran out, not where the search ended.
            let place = search.stuck.unwrap().pos.x;
            assert!((place - step * 300.).abs() < 1e-9);
            search.activity()
        };
        assert_eq!(play(0., 1_000), "idle");
        assert_eq!(play(0.03, 1_000), "idle");
        assert_eq!(play(0.05, 1_000), "searching");
        assert_eq!(play(4., 6), "searching");
        assert_eq!(play(4., 5), "working");
        assert_eq!(play(0., 1), "working");
    }
}
