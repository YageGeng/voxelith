//! Show what a trader sells and buys this week, and strike the bargains.
use std::{borrow::Cow, num::NonZeroU16};

use bevy::{ecs::system::SystemParam, prelude::*};
use voxelith_core::{
    Bargain, BlockId, BlockPos, Dealings, Inventory, InventoryAction, ItemId,
    Lead, Signpost, Stall, TradeSide, TradeStop, Trader, Visit,
};
use voxelith_protocol::{StallView, TradeRequest, WayHint};

use super::{InventoryScreen, InventoryView, Slot};
use crate::{
    ClientClock, ClientContent, ClientInventory, Motion,
    chunks::TerrainQuery,
    i18n::{ItemNames, Lang, Locale, LocalizedText},
    interaction::Pointer,
    inventory::Actions,
    ui::{ItemIcons, UiFont, palette},
};

/// The trader on the screen. Only this tells with whom the player deals, and nobody is here
/// while the panel is closed.
#[derive(Resource, Default)]
pub(crate) struct Counter {
    deal: Option<Deal>,
    /// The last way that anybody has told, which can come before the goods.
    road: Option<WayHint>,
}

/// The goods of one week, and what is left of them.
struct Deal {
    /// Whose place it is, which tells when somebody else stands there.
    block: BlockId,
    /// It stays the same for a week, so nobody has to work it out again in every frame.
    stall: Stall,
    /// The last news from the server. They can still be about the week before.
    news: Dealings,
}

impl Deal {
    /// Find the trader whose feet are in this cell, with the goods of this very hour.
    fn at(
        foot: BlockPos,
        terrain: &TerrainQuery<'_>,
        (hours, content): (f64, &ClientContent),
    ) -> Option<(BlockId, Stall)> {
        let block = terrain.target(foot)?;
        Some((block, Stall::at(foot, block, hours, &content.0)?))
    }

    /// Tell what is left. The server forgets everything at the end of a week as well.
    fn dealings(&self) -> Cow<'_, Dealings> {
        self.stall.book(Some(&self.news))
    }
}

/// Everything that decides whether a bargain can be struck, by the rule of the server.
#[derive(SystemParam)]
pub(super) struct Desk<'w> {
    counter: Res<'w, Counter>,
    content: Res<'w, ClientContent>,
}

impl Desk<'_> {
    /// Ask the server for a bargain that looks possible from here.
    ///
    /// The click has hit whatever the last frame showed. If the goods have changed since then,
    /// nobody wants to pay for the new ones.
    pub(super) fn request(
        &self,
        bargain: Bargain,
        shown: &OnOffer,
        bags: &Inventory,
    ) -> Option<TradeRequest> {
        let deal = self.counter.deal.as_ref()?;
        let visit = shown.0.as_ref().filter(|it| deal.stall.is_at(it))?;
        let content = &self.content.0;
        deal.stall
            .lots(bargain, &deal.dealings(), bags, content)
            .ok()?;
        Some(TradeRequest {
            visit: visit.clone(),
            bargain,
        })
    }

    /// Tell what a click on a line does, or why it does nothing.
    pub(super) fn explain(
        &self,
        (side, item): (TradeSide, ItemId),
        bags: &Inventory,
        locale: &Locale<'_>,
    ) -> Option<String> {
        let deal = self.counter.deal.as_ref()?;
        let offer = deal.stall.offer(side, item)?;
        let most = NonZeroU16::MAX;
        let all = Bargain { side, item, most };
        let args = |lots: u16| {
            let (count, price) = offer.sum(lots);
            [("count", count.to_string()), ("price", price.to_string())]
        };
        let [one, more] = match side {
            TradeSide::Sells => ["trade.buy", "trade.buy_all"],
            TradeSide::Buys => ["trade.sell", "trade.sell_all"],
        };
        let mut lines = vec![locale.format(one, &args(1))];
        let content = &self.content.0;
        match deal.stall.lots(all, &deal.dealings(), bags, content) {
            Ok(lots) if lots > 1 => {
                lines.push(locale.format(more, &args(lots)));
            },
            Ok(_) => {},
            Err(stop) => lines.push(locale.text(stop.key()).to_owned()),
        }
        Some(lines.join("\n"))
    }
}

/// The parts of the panel that change with the trader, the week and every bargain.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub(super) enum TradePart {
    /// The name of the profession.
    Title,
    /// The coins of both, and when the goods change.
    Purse,
    Road,
    /// The lines of one side.
    Row(TradeSide),
}

/// The price below a line and how often the week still has it.
#[derive(Component, Clone, Copy)]
pub(super) struct Tag {
    side: TradeSide,
    item: ItemId,
    /// The number of deals that are left, instead of the price.
    left: bool,
}

/// Whose goods the rows show, which are built anew only when the trader or the week changes.
#[derive(Resource, Default)]
pub(super) struct OnOffer(Option<Visit>);

impl TradePart {
    /// Open the screen for whoever has clicked on a trader, follow the news, and close it as
    /// soon as the trader is out of reach.
    pub(super) fn track(
        mut view: InventoryView<'_, '_>,
        (mut news, mut hints): (
            MessageReader<'_, '_, StallView>,
            MessageReader<'_, '_, WayHint>,
        ),
        mut counter: ResMut<'_, Counter>,
        (motion, terrain, clock): (
            Res<'_, Motion>,
            TerrainQuery<'_>,
            Res<'_, ClientClock>,
        ),
        mut pointer: Pointer<'_, '_>,
        mut actions: Actions<'_>,
    ) {
        let hours = clock.now().total_hours;
        if *view.screen != InventoryScreen::Trade && counter.deal.is_some() {
            counter.deal = None;
        }
        for StallView {
            foot,
            dealings,
            opens,
        } in news.read()
        {
            if let Some(deal) = &mut counter.deal {
                // Somebody else around can have bought something from another trader.
                if deal.stall.foot == *foot {
                    deal.news = dealings.clone();
                }
            } else if *opens
                // An answer that comes too late changes nothing on another screen.
                && *view.screen == InventoryScreen::Closed
                && let Some((block, stall)) =
                    Deal::at(*foot, &terrain, (hours, &actions.content))
            {
                let news = dealings.clone();
                counter.deal = Some(Deal { block, stall, news });
                view.show(InventoryScreen::Trade, &mut pointer);
            }
        }
        for hint in hints.read() {
            // While somebody is here, only the way that this one tells matters.
            let deal = counter.deal.as_ref();
            if deal.is_none_or(|it| Signpost::from(&it.stall) == hint.post) {
                counter.road = Some(*hint);
            }
        }
        let Some(deal) = &mut counter.deal else {
            return;
        };
        let foot = deal.stall.foot;
        let mut there = true;
        if terrain.target(foot) != Some(deal.block)
            || deal.stall.week != Stall::week(foot, hours)
        {
            // Another week or another trader has other goods, and the rows follow.
            match Deal::at(foot, &terrain, (hours, &actions.content)) {
                Some(now) => (deal.block, deal.stall) = now,
                None => there = false,
            }
        }
        // Either half will do, as for the click that has opened the panel.
        let mut halves = [IVec3::ZERO, IVec3::Y].into_iter();
        let near =
            halves.any(|up| motion.pose.can_reach(BlockPos(foot.0 + up)));
        if !there || !near {
            counter.deal = None;
            // Whatever the pointer holds goes back into the bags.
            actions.send(InventoryAction::Close);
            view.show(InventoryScreen::JustClosed, &mut pointer);
        }
    }

    /// Build the empty panel once. Its rows wait for a trader.
    pub(super) fn spawn(parent: &mut ChildSpawnerCommands<'_>, font: &UiFont) {
        let title = InventoryScreen::heading_style(font);
        parent.spawn((Self::Title, Text::default(), title));
        for part in [Self::Purse, Self::Road] {
            parent.spawn((
                part,
                Text::default(),
                TextLayout::no_wrap(),
                font.at(14.),
                TextColor(palette::MUTED),
                Node {
                    margin: UiRect::bottom(px(4)),
                    ..default()
                },
            ));
        }
        for (side, heading) in [
            (TradeSide::Sells, "trade.sells"),
            (TradeSide::Buys, "trade.buys"),
        ] {
            parent.spawn((
                LocalizedText::from(heading),
                TextLayout::no_wrap(),
                font.at(14.),
                TextColor(palette::GOLD),
                Node {
                    margin: UiRect::vertical(px(6)),
                    ..default()
                },
            ));
            parent.spawn((
                Self::Row(side),
                Node {
                    column_gap: px(Slot::GAP),
                    min_height: px(Slot::SIZE + 34.),
                    width: px(Slot::span(Trader::SHOWN as u8)),
                    ..default()
                },
            ));
        }
    }

    /// Fill the rows for a new trader or a new week.
    pub(super) fn fill(
        mut commands: Commands<'_, '_>,
        (screen, counter, icons, font): (
            Res<'_, InventoryScreen>,
            Res<'_, Counter>,
            Res<'_, ItemIcons>,
            Res<'_, UiFont>,
        ),
        rows: Query<'_, '_, (Entity, &Self)>,
        mut shown: ResMut<'_, OnOffer>,
    ) {
        let open = *screen == InventoryScreen::Trade;
        let deal = counter.deal.as_ref().filter(|_| open);
        let stall = deal.map(|it| &it.stall);
        let same = match (stall, &shown.0) {
            (Some(stall), Some(visit)) => stall.is_at(visit),
            (stall, visit) => stall.is_none() && visit.is_none(),
        };
        if same {
            return;
        }
        shown.0 = stall.map(Stall::visit);
        for (entity, part) in &rows {
            let Self::Row(side) = *part else { continue };
            let mut row = commands.entity(entity);
            row.despawn_children();
            let Some(stall) = stall else { continue };
            let coin = icons.get(stall.trader.coin).cloned();
            row.with_children(|row| {
                for offer in stall.offers(side) {
                    let slot = Slot::Offer {
                        side,
                        item: offer.item,
                        count: offer.count,
                        quality: offer.quality,
                    };
                    let ware = (side, offer.item);
                    Tag::spawn(row, slot, ware, coin.clone(), &font);
                }
            });
        }
    }

    /// Write down everything that changes while the panel is open.
    pub(super) fn write(
        (screen, counter, player, clock, names): (
            Res<'_, InventoryScreen>,
            Res<'_, Counter>,
            Res<'_, ClientInventory>,
            Res<'_, ClientClock>,
            ItemNames<'_>,
        ),
        mut parts: Query<'_, '_, (&Self, &mut Text), Without<Tag>>,
        mut tags: Query<'_, '_, (&Tag, &mut Text, &mut TextColor)>,
    ) {
        let open = *screen == InventoryScreen::Trade;
        let Some(deal) = counter.deal.as_ref().filter(|_| open) else {
            return;
        };
        let (stall, dealings) = (&deal.stall, deal.dealings());
        let content = &names.content.0;
        let locale = &names.locale;
        let bags = &player.inventory;
        for (part, mut text) in &mut parts {
            let line = match part {
                Self::Title => {
                    let code = &stall.trader.code;
                    locale.words().trader(code).to_owned()
                },
                Self::Purse => {
                    let left = stall.left(clock.now().total_hours);
                    let days = voxelith_core::days_left(left);
                    let own = bags.coins(stall.trader.coin, content);
                    let args = [
                        ("own", own.to_string()),
                        ("purse", dealings.purse.to_string()),
                        ("days", days.to_string()),
                    ];
                    locale.format("trade.purses", &args)
                },
                Self::Road => counter
                    .road
                    .filter(|it| it.post == Signpost::from(stall))
                    .and_then(|hint| Self::road(hint, locale))
                    .unwrap_or_default(),
                Self::Row(_) => continue,
            };
            text.set_if_neq(Text(line));
        }
        for (tag, mut text, mut color) in &mut tags {
            let Tag { side, item, left } = *tag;
            let Some(offer) = stall.offer(side, item) else {
                continue;
            };
            // Whether anybody can afford it only matters for the price.
            let (line, shade) = if left {
                let rest = offer.lots.saturating_sub(dealings.done(side, item));
                let args = [("count", rest.to_string())];
                (locale.format("trade.left", &args), palette::MUTED)
            } else {
                let most = NonZeroU16::MIN;
                let one = Bargain { side, item, most };
                let shade = match stall.lots(one, &dealings, bags, content) {
                    Ok(_) => palette::GOLD,
                    Err(TradeStop::Coins | TradeStop::Purse) => palette::ALARM,
                    Err(_) => palette::MUTED,
                };
                (offer.price.to_string(), shade)
            };
            text.set_if_neq(Text(line));
            color.set_if_neq(TextColor(shade));
        }
    }

    /// Tell the way to a place as people do: a direction, and about how far. Right there
    /// is no direction to tell.
    fn road(hint: WayHint, locale: &Locale<'_>) -> Option<String> {
        let way = hint.place? - hint.post.foot.0.xz();
        if way == IVec2::ZERO {
            return None;
        }
        let way = way.as_dvec2();
        let wind = Lang::compass(way);
        let steps = ((way.length() / 50.).round() * 50.).max(50.);
        let args = [
            ("wind", locale.text(wind).to_owned()),
            ("steps", steps.to_string()),
        ];
        let key = match hint.post.lead {
            Lead::Village => "trade.village",
            Lead::Cellar => "trade.cellar",
        };
        Some(locale.format(key, &args))
    }
}

impl Tag {
    /// Build one line of a list: what it is about, its price and what is left of it.
    fn spawn(
        row: &mut ChildSpawnerCommands<'_>,
        slot: Slot,
        (side, item): (TradeSide, ItemId),
        coin: Option<ImageNode>,
        font: &UiFont,
    ) {
        const COIN: f32 = 14.;
        row.spawn(Node {
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            width: px(Slot::SIZE),
            ..default()
        })
        .with_children(|line| {
            slot.spawn(line)
                .insert(bevy::ui::RelativeCursorPosition::default());
            line.spawn(Node {
                align_items: AlignItems::Center,
                column_gap: px(2),
                ..default()
            })
            .with_children(|price| {
                if let Some(coin) = coin {
                    let size = Node {
                        width: px(COIN),
                        height: px(COIN),
                        ..default()
                    };
                    price.spawn((coin, size));
                }
                let left = false;
                price.spawn((
                    Self { side, item, left },
                    Text::default(),
                    TextLayout::no_wrap(),
                    font.at(14.),
                    TextColor(palette::GOLD),
                ));
            });
            let left = true;
            line.spawn((
                Self { side, item, left },
                Text::default(),
                TextLayout::no_wrap(),
                font.at(12.),
                TextColor(palette::MUTED),
            ));
        });
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use bevy::{ecs::system::RunSystemOnce, ui::RelativeCursorPosition};
    use voxelith_core::{BlockId, ChunkStorage, ItemStack};
    use voxelith_protocol::{BlockChanged, TerrainEvent};

    use super::{
        super::{Panel, Tooltip},
        *,
    };
    use crate::tests::Harness;

    impl Harness {
        const FOOT: BlockPos = BlockPos(IVec3::new(-2, 168, 33));

        /// Stream a travelling trader within reach of a focused player.
        fn beside_a_trader(mut session: Self) -> Self {
            session.focus();
            let lang = Lang::bundled();
            session.0.insert_resource(lang);
            let chunk = Self::FOOT.chunk();
            session.send_layer(chunk, ChunkStorage::Uniform(BlockId::AIR));
            session.put_trader("base:trader-camp");
            session
        }

        /// Change the block in which the trader stands.
        fn put_trader(&mut self, code: &str) {
            let world = self.0.world_mut();
            let content = &world.resource::<ClientContent>().0;
            let cell = content.blocks.id(code).unwrap().into();
            let pos = Self::FOOT;
            let change = BlockChanged { pos, cell };
            world.write_message(TerrainEvent::Edit(change));
            self.0.update();
        }

        /// Look the goods of this hour up, as the panel does.
        fn goods<T>(&self, read: impl Fn(&Stall) -> T) -> T {
            let world = self.0.world();
            let content = &world.resource::<ClientContent>().0;
            let hours = world.resource::<ClientClock>().now().total_hours;
            let block = content.blocks.id("base:trader-camp").unwrap();
            read(&Stall::at(Self::FOOT, block, hours, content).unwrap())
        }

        /// Hear from the server what is left, after a click or after a deal of somebody.
        fn learn(&mut self, opens: bool, change: impl Fn(&mut Dealings)) {
            let mut dealings = self.goods(|it| it.untouched());
            change(&mut dealings);
            let place = opens.then_some(IVec2::new(-2 + 300, 33 - 310));
            let foot = Self::FOOT;
            let view = StallView {
                foot,
                dealings,
                opens,
            };
            self.0.world_mut().write_message(view);
            if place.is_some() {
                let post = self.goods(|it| Signpost::from(it));
                let hint = WayHint { post, place };
                self.0.world_mut().write_message(hint);
            }
            self.0.update();
            self.0.update();
        }

        /// Read the part of the panel with this name, or a tag below a line.
        fn notice_of(&mut self, wanted: TradePart) -> String {
            let world = self.0.world_mut();
            let mut parts = world.query::<(&TradePart, &Text)>();
            let mut parts = parts.iter(world);
            parts.find(|(it, _)| **it == wanted).unwrap().1.0.clone()
        }

        /// Read the price below a line, or what is left of it.
        fn tag(&mut self, side: TradeSide, item: ItemId, left: bool) -> String {
            let world = self.0.world_mut();
            let mut tags = world.query::<(&Tag, &Text)>();
            let mut tags = tags.iter(world);
            let tag = tags.find(|(it, _)| {
                (it.side, it.item, it.left) == (side, item, left)
            });
            tag.unwrap().1.0.clone()
        }

        /// List the lines of one side on the screen.
        fn offers(&mut self, wanted: TradeSide) -> Vec<Slot> {
            let world = self.0.world_mut();
            let mut slots = world.query::<&Slot>();
            let slots = slots.iter(world).copied();
            let ours = |slot: &Slot| matches!(slot, Slot::Offer { side, .. } if *side == wanted);
            slots.filter(ours).collect()
        }

        /// Drain the bargains that this client asked for.
        fn deals(&mut self) -> Vec<TradeRequest> {
            let world = self.0.world_mut();
            let mut all = world.resource_mut::<Messages<TradeRequest>>();
            all.drain().collect()
        }

        /// Read which screen is open.
        fn shown(&self) -> InventoryScreen {
            *self.0.world().resource::<InventoryScreen>()
        }
    }

    /// The answer to a click opens the panel with the whole list, and a click on a line asks
    /// for one lot or for all of them. A line without a chance asks for nothing.
    #[test]
    fn a_click_strikes_a_bargain() {
        let mut session = Harness::beside_a_trader(Harness::bundled(None));
        // News about a deal of somebody else opens nothing.
        session.learn(false, |_| {});
        assert_eq!(session.shown(), InventoryScreen::Closed);
        session.learn(true, |_| {});
        assert_eq!(session.shown(), InventoryScreen::Trade);
        let stall = session.goods(Stall::clone);
        let (sells, buys, coin) =
            (&stall.sells, &stall.buys, stall.trader.coin);
        assert_eq!(session.offers(TradeSide::Sells).len(), sells.len());
        assert_eq!(session.offers(TradeSide::Buys).len(), buys.len());
        let road = session.notice_of(TradePart::Road);
        assert_eq!(road, "最近的村子在东北方，大约 450 格");
        let price = session.tag(TradeSide::Sells, sells[0].item, false);
        assert_eq!(price, sells[0].price.to_string());
        session.layout_inventory();
        let slot = session.offers(TradeSide::Sells)[0];
        session.press(MouseButton::Left, Harness::at(slot));
        session.release(MouseButton::Left);
        assert!(session.deals().is_empty(), "no coins");
        let coins = ItemStack::builder().item(coin).count(100).build();
        session.player().inventory.hotbar[2] = Some(coins);
        for (shift, most) in [(false, NonZeroU16::MIN), (true, NonZeroU16::MAX)]
        {
            session.hold(KeyCode::ShiftLeft, shift);
            session.press(MouseButton::Left, Harness::at(slot));
            session.release(MouseButton::Left);
            let side = TradeSide::Sells;
            let item = sells[0].item;
            let visit = stall.visit();
            let bargain = Bargain { side, item, most };
            let expected = TradeRequest { visit, bargain };
            assert_eq!(session.deals(), [expected]);
            // The label promises nothing for the other button.
            session.press(MouseButton::Right, Harness::at(slot));
            session.release(MouseButton::Right);
            assert!(session.deals().is_empty());
        }
        assert!(session.actions().is_empty());
        // Whatever somebody else has bought is gone from the screen as well.
        session.learn(false, |it| {
            it.sold.insert(sells[0].item, sells[0].lots);
        });
        assert_eq!(session.tag(TradeSide::Sells, sells[0].item, true), "剩 0");
        assert_eq!(session.notice_of(TradePart::Road), road);
        session.press(MouseButton::Left, Harness::at(slot));
        session.release(MouseButton::Left);
        assert!(session.deals().is_empty());
    }

    /// The label below the pointer tells the price of one lot and why nothing happens.
    #[test]
    fn a_line_explains_itself() {
        let mut session = Harness::beside_a_trader(Harness::bundled(None));
        session.learn(true, |_| {});
        let slot = session.offers(TradeSide::Buys)[0];
        let world = session.0.world_mut();
        let mut slots = world.query::<(&Slot, &mut RelativeCursorPosition)>();
        for (it, mut position) in slots.iter_mut(world) {
            position.cursor_over = *it == slot;
        }
        let mut window = world.query::<&mut Window>().single_mut(world);
        let middle = Some(Vec2::splat(50.));
        window.as_mut().unwrap().set_cursor_position(middle);
        session.0.update();
        let world = session.0.world_mut();
        let mut label = world.query_filtered::<&Text, With<Tooltip>>();
        let label = label.single(world).unwrap().0.clone();
        let offer = session.goods(|it| it.buys[0]);
        let deal = format!("交出 {} 个，得 {} 铜币", offer.count, offer.price);
        assert!(label.contains(&deal), "{label}");
        assert!(label.ends_with("你带的不够一份"), "{label}");
        // Without a price the name stays.
        let world = session.0.world_mut();
        world.resource_mut::<Counter>().deal = None;
        world.run_system_once(Tooltip::follow).unwrap();
        let mut shown = world.query_filtered::<&Text, With<Tooltip>>();
        let shown = shown.single(world).unwrap().0.clone();
        assert!(!shown.is_empty() && label.starts_with(&shown), "{shown}");
        assert!(!shown.contains("铜币"), "{shown}");
    }

    /// A notch of the wheel is a whole click on a line too, so the next click is not lost.
    #[test]
    fn a_notch_is_a_whole_click() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("keymap.json");
        let wheel = r#"[{"context": "inventory", "bindings": {"wheel_down": "slot_primary"}}]"#;
        std::fs::write(&path, wheel).unwrap();
        let mut session = Harness::beside_a_trader(Harness::bundled(None));
        session.0.insert_resource(crate::input::Keymap::load(&path));
        session.learn(true, |_| {});
        let coin = session.goods(|it| it.trader.coin);
        let coins = ItemStack::builder().item(coin).count(500).build();
        session.player().inventory.hotbar[2] = Some(coins);
        session.layout_inventory();
        let at = Harness::at(session.offers(TradeSide::Sells)[0]);
        session.drag(at);
        for _ in 0..2 {
            session.scroll(-1.);
            assert_eq!(session.deals().len(), 1);
            session.wait(300);
        }
        // A quick turn of the wheel is as many clicks as it has notches.
        session.scroll(-3.);
        let deals = session.deals();
        assert_eq!(deals.len(), 1);
        assert_eq!(deals[0].bargain.most.get(), 3);
        session.press(MouseButton::Left, at);
        session.release(MouseButton::Left);
        assert_eq!(session.deals().len(), 1);
    }

    /// Somebody clicks on what the last frame has shown. If a new week has begun since then,
    /// something else is for sale, so nothing happens.
    #[test]
    fn a_new_week_takes_no_old_clicks() {
        let mut session = Harness::beside_a_trader(Harness::bundled(None));
        session.learn(true, |_| {});
        let (coin, left) = session.goods(|it| (it.trader.coin, it.clone()));
        let hours = session.0.world().resource::<ClientClock>().now();
        let left = left.left(hours.total_hours);
        let coins = ItemStack::builder().item(coin).count(500).build();
        session.player().inventory.hotbar[2] = Some(coins);
        session.layout_inventory();
        let slot = session.offers(TradeSide::Sells)[0];
        let mut welcome = Harness::welcome(&Harness::layers());
        let now = session.0.world().resource::<ClientClock>().now();
        welcome.time.total_hours = now.total_hours + left + 0.1;
        let week = session.goods(|it| it.week);
        session.0.insert_resource(ClientClock::from(&welcome));
        assert_eq!(session.goods(|it| it.week), week + 1);
        session.press(MouseButton::Left, Harness::at(slot));
        session.release(MouseButton::Left);
        assert!(session.deals().is_empty());
    }

    /// Everything on the screen belongs to one trader. As soon as somebody else stands there,
    /// the rows, the names and the requests all change together.
    #[test]
    fn another_trader_takes_over_the_whole_panel() {
        let mut session = Harness::beside_a_trader(Harness::bundled(None));
        session.learn(true, |_| {});
        let old = session.goods(Stall::clone);
        let coin = old.trader.coin;
        let coins = ItemStack::builder().item(coin).count(500).build();
        session.player().inventory.hotbar[2] = Some(coins);
        let name = session.notice_of(TradePart::Title);
        let post = if old.trader.code == "base:farm" {
            "ore"
        } else {
            "farm"
        };
        session.put_trader(&format!("base:trader-{post}"));
        assert_eq!(session.shown(), InventoryScreen::Trade);
        assert_ne!(session.notice_of(TradePart::Title), name);
        let slot = session.offers(TradeSide::Sells)[0];
        session.layout_inventory();
        session.press(MouseButton::Left, Harness::at(slot));
        session.release(MouseButton::Left);
        let deals = session.deals();
        assert_eq!(deals.len(), 1);
        assert_eq!(deals[0].visit.trader, format!("base:{post}"));
        let Slot::Offer { item, count, .. } = slot else {
            panic!("a ware");
        };
        assert_eq!(deals[0].bargain.item, item);
        // The old deals are no business of the new trader.
        let content = session.0.world().resource::<ClientContent>();
        let content = Arc::clone(&content.0);
        let block = content.blocks.id(&format!("base:trader-{post}")).unwrap();
        let hours = session.0.world().resource::<ClientClock>().now();
        let hours = hours.total_hours;
        let new = Stall::at(Harness::FOOT, block, hours, &content).unwrap();
        assert_eq!(new.sells[0].count, count);
        session.learn(false, |it| {
            it.sold.insert(item, 60);
        });
        let left = session.tag(TradeSide::Sells, item, true);
        assert_eq!(left, format!("剩 {}", new.sells[0].lots));
    }

    /// An answer that comes after another screen has opened changes nothing, and neither do
    /// the news of a trader with whom nobody deals.
    #[test]
    fn late_answers_open_nothing() {
        let mut session = Harness::beside_a_trader(Harness::bundled(None));
        *session.0.world_mut().resource_mut::<InventoryScreen>() =
            InventoryScreen::Backpack;
        session.learn(true, |_| {});
        assert_eq!(session.shown(), InventoryScreen::Backpack);
        assert!(session.0.world().resource::<Counter>().deal.is_none());
        assert!(session.offers(TradeSide::Sells).is_empty());
        *session.0.world_mut().resource_mut::<InventoryScreen>() =
            InventoryScreen::Closed;
        session.learn(true, |_| {});
        let price = session.goods(|it| it.sells[0]);
        let next = StallView {
            foot: BlockPos(Harness::FOOT.0 + IVec3::X),
            dealings: session.goods(|it| Dealings {
                purse: 0,
                sold: [(price.item, price.lots)].into(),
                ..it.untouched()
            }),
            opens: true,
        };
        let post = Signpost {
            foot: next.foot,
            ..session.goods(|it| Signpost::from(it))
        };
        let place = Some(IVec2::ZERO);
        let hint = WayHint { post, place };
        let purse = session.notice_of(TradePart::Purse);
        let road = session.notice_of(TradePart::Road);
        assert!(!road.is_empty());
        session.0.world_mut().write_message(next);
        session.0.world_mut().write_message(hint);
        session.0.update();
        assert_eq!(session.notice_of(TradePart::Road), road);
        assert_eq!(session.notice_of(TradePart::Purse), purse);
        let left = session.tag(TradeSide::Sells, price.item, true);
        assert_eq!(left, format!("剩 {}", price.lots));
    }

    /// The way to a place can come before the goods, and right there is nothing to tell. Nobody
    /// tells the way of the week before, or of whoever stood there then.
    #[test]
    fn every_week_has_its_own_way() {
        let here = Harness::FOOT.0.xz();
        let mut session = Harness::beside_a_trader(Harness::bundled(None));
        let mut old: Option<Signpost> = None;
        for week in 0..12 {
            let stall = session.goods(Stall::clone);
            let post = Signpost::from(&stall);
            let told = match post.lead {
                Lead::Village => "最近的村子在东南方，大约 300 格",
                Lead::Cellar => "听说东南方大约 300 格有座带地下室的旧屋",
            };
            // The screen stays open from the first week on.
            let opens = week == 0;
            // The nearest village is still the same one.
            old = old.filter(|it| *it != post);
            if old.is_some() {
                assert_eq!(session.notice_of(TradePart::Road), "");
            }
            for (post, place, expected) in [
                (Some(post), here, ""),
                (Some(post), here + 200, told),
                (old, here - 200, told),
            ] {
                let Some(post) = post else { continue };
                let place = Some(place);
                let hint = WayHint { post, place };
                session.0.world_mut().write_message(hint);
                session.0.update();
                let view = StallView {
                    foot: Harness::FOOT,
                    dealings: stall.untouched(),
                    opens,
                };
                session.0.world_mut().write_message(view);
                session.0.update();
                session.0.update();
                assert_eq!(session.shown(), InventoryScreen::Trade);
                assert_eq!(session.notice_of(TradePart::Road), expected);
            }
            old = Some(post);
            let mut welcome = Harness::welcome(&Harness::layers());
            welcome.time.total_hours = stall.ends + 0.1;
            session.0.insert_resource(ClientClock::from(&welcome));
            session.0.update();
            session.0.update();
        }
    }

    /// Nothing is laid out anew while nothing happens, and the first frame of a week has all
    /// of its goods.
    #[test]
    fn a_panel_at_rest_changes_nothing() {
        let mut session = Harness::beside_a_trader(Harness::bundled(None));
        session.learn(true, |_| {});
        let world = session.0.world_mut();
        world.clear_trackers();
        world.run_system_once(TradePart::fill).unwrap();
        world.run_system_once(TradePart::write).unwrap();
        let mut texts = world
            .query_filtered::<Ref<'_, Text>, Or<(With<Tag>, With<TradePart>)>>(
            );
        assert!(texts.iter(world).count() > 10);
        assert!(texts.iter(world).all(|text| !text.is_changed()));
        let left = session.goods(Stall::clone);
        let now = session.0.world().resource::<ClientClock>().now();
        let mut welcome = Harness::welcome(&Harness::layers());
        welcome.time.total_hours = left.ends + 0.1;
        assert!(now.total_hours < left.ends);
        session.0.insert_resource(ClientClock::from(&welcome));
        session.0.update();
        let new = session.goods(Stall::clone);
        assert_eq!(new.week, left.week + 1);
        for side in [TradeSide::Sells, TradeSide::Buys] {
            for offer in new.offers(side) {
                let price = session.tag(side, offer.item, false);
                assert_eq!(price, offer.price.to_string());
            }
            assert_eq!(session.offers(side).len(), new.offers(side).len());
        }
    }

    /// The panel goes with the trader, and with the reach of the player.
    #[test]
    fn the_panel_closes_with_the_trader() {
        for walks in [false, true] {
            let mut session = Harness::beside_a_trader(Harness::bundled(None));
            session.learn(true, |_| {});
            assert_eq!(session.shown(), InventoryScreen::Trade);
            let held = session.stack("base:copper-coin", 13);
            session.player().inventory.cursor = held;
            if walks {
                let world = session.0.world_mut();
                world.resource_mut::<Motion>().pose.position.x += 30.;
                session.0.update();
            } else {
                session.put_trader("core:air");
            }
            assert_eq!(session.shown(), InventoryScreen::JustClosed);
            // Nothing stays behind on the pointer.
            assert!(session.player().inventory.cursor.is_none());
            assert_eq!(session.actions(), [InventoryAction::Close]);
            session.0.update();
            session.0.update();
            assert_eq!(session.shown(), InventoryScreen::Closed);
            assert!(session.offers(TradeSide::Sells).is_empty());
        }
    }

    /// Both rows with their prices lie inside of the panel, and the panel in the window.
    #[test]
    fn the_whole_list_fits() {
        let session = Harness::with_ui(Harness::stores());
        let mut session = Harness::beside_a_trader(session);
        session.learn(true, |_| {});
        for language in ["zh_cn", "en_us"] {
            let world = session.0.world_mut();
            world.resource_mut::<crate::Settings>().language = language.into();
            for (width, height) in [(1280, 720), (1920, 1080)] {
                session.resize(width, height);
                session.0.update();
                let window = Vec2::new(width as f32, height as f32);
                let window = Rect::from_corners(Vec2::ZERO, window);
                let panel = session.area::<Panel>();
                let context = format!("{language} {width}x{height}");
                assert_eq!(window.intersect(panel), panel, "{context}");
                let world = session.0.world_mut();
                let mut tags = world.query_filtered::<(
                    &ComputedNode,
                    &UiGlobalTransform,
                ), Or<(With<Tag>, With<TradePart>)>>();
                for (node, at) in tags.iter(world) {
                    let area =
                        Rect::from_center_size(at.translation, node.size());
                    let inside = panel.intersect(area);
                    assert_eq!(inside, area, "{context}");
                }
            }
        }
    }
}
