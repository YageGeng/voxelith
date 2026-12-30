//! Show what a trader sells and buys this week, and strike the bargains.
use std::f64::consts::{FRAC_PI_4, TAU};

use bevy::{ecs::system::SystemParam, prelude::*};
use voxelith_core::{
    Bargain, BlockPos, Dealings, Inventory, InventoryAction, ItemStack, Stall,
    TradeSide, TradeStop, Trader,
};
use voxelith_protocol::{StallView, TradeRequest, VillageHint};

use super::{InventoryScreen, InventoryView, Slot};
use crate::{
    ClientClock, ClientContent, ClientInventory, Motion,
    chunks::TerrainQuery,
    i18n::{ItemNames, Locale, LocalizedText},
    interaction::Pointer,
    inventory::Actions,
    ui::{ItemIcons, UiFont, palette},
};

/// The last news about the trader on the screen, or about the last one.
#[derive(Resource, Default)]
pub(crate) struct Counter {
    stall: Option<StallView>,
    /// The way to the nearest village, as soon as this trader has told it.
    village: Option<IVec2>,
}

/// Everything that decides whether a bargain can be struck, by the rule of the server.
#[derive(SystemParam)]
pub(super) struct Desk<'w> {
    counter: Res<'w, Counter>,
    content: Res<'w, ClientContent>,
    clock: Res<'w, ClientClock>,
    terrain: TerrainQuery<'w>,
}

impl Desk<'_> {
    /// Find the trader on the screen with the goods of this very hour.
    fn stall(&self) -> Option<(BlockPos, Stall<'_>, Dealings)> {
        let view = self.counter.stall.as_ref()?;
        let block = self.terrain.target(view.foot)?;
        let hours = self.clock.now().total_hours;
        let stall = Stall::at(view.foot, block, hours, &self.content.0)?;
        // The server forgets everything at the end of a week as well.
        let known = Some(&view.dealings).filter(|it| it.week == stall.week);
        let dealings = known.cloned().unwrap_or_else(|| stall.untouched());
        Some((view.foot, stall, dealings))
    }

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
        let (foot, stall, dealings) = self.stall()?;
        (shown.0 == Some((foot, stall.week))).then_some(())?;
        stall.lots(bargain, &dealings, bags, &self.content.0).ok()?;
        Some(TradeRequest {
            foot,
            week: stall.week,
            bargain,
        })
    }

    /// Tell what a click on a line does, or why it does nothing.
    pub(super) fn explain(
        &self,
        (side, index): (TradeSide, u8),
        bags: &Inventory,
        locale: &Locale<'_>,
    ) -> Option<String> {
        let (_, stall, dealings) = self.stall()?;
        let offer = stall.offers(side).get(usize::from(index))?;
        let all = Bargain {
            side,
            index,
            all: true,
        };
        let args = |lots: u16| {
            let (count, price) = offer.sum(lots);
            [("count", count.to_string()), ("price", price.to_string())]
        };
        let [one, more] = match side {
            TradeSide::Sells => ["trade.buy", "trade.buy_all"],
            TradeSide::Buys => ["trade.sell", "trade.sell_all"],
        };
        let mut lines = vec![locale.format(one, &args(1))];
        match stall.lots(all, &dealings, bags, &self.content.0) {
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
    index: u8,
    /// The number of deals that are left, instead of the price.
    left: bool,
}

/// What the rows show, which is built anew only when the trader or the week changes.
#[derive(Resource, Default, PartialEq, Clone)]
pub(super) struct OnOffer(Option<(BlockPos, i64)>);

impl TradePart {
    /// The directions from the north on clockwise, by the keys of their names.
    const WINDS: [&str; 8] = [
        "wind.north",
        "wind.northeast",
        "wind.east",
        "wind.southeast",
        "wind.south",
        "wind.southwest",
        "wind.west",
        "wind.northwest",
    ];

    /// Open the screen for whoever has clicked on a trader, follow the news, and close it as
    /// soon as the trader is out of reach.
    pub(super) fn track(
        mut view: InventoryView<'_, '_>,
        (mut news, mut hints): (
            MessageReader<'_, '_, StallView>,
            MessageReader<'_, '_, VillageHint>,
        ),
        mut counter: ResMut<'_, Counter>,
        (motion, terrain): (Res<'_, Motion>, TerrainQuery<'_>),
        mut pointer: Pointer<'_, '_>,
        mut actions: Actions<'_>,
    ) {
        for news in news.read() {
            let own = counter.stall.as_ref();
            let own = own.is_some_and(|it| it.foot == news.foot);
            if !own && !news.opens {
                continue;
            }
            if !own {
                counter.village = None;
            }
            counter.stall = Some(news.clone());
            if news.opens && *view.screen == InventoryScreen::Closed {
                let open = InventoryScreen::Trade(news.foot);
                view.show(open, &mut pointer);
            }
        }
        for hint in hints.read() {
            let own = counter.stall.as_ref();
            if own.is_some_and(|it| it.foot == hint.foot) {
                counter.village = hint.village;
            }
        }
        if let InventoryScreen::Trade(foot) = *view.screen {
            let block = terrain.target(foot);
            let there = block
                .and_then(|it| Stall::foot(foot, it, &actions.content.0))
                .is_some();
            // Either half will do, as for the click that has opened the panel.
            let mut halves = [IVec3::ZERO, IVec3::Y].into_iter();
            let near =
                halves.any(|up| motion.pose.can_reach(BlockPos(foot.0 + up)));
            if !there || !near {
                // Whatever the pointer holds goes back into the bags.
                actions.send(InventoryAction::Close);
                view.show(InventoryScreen::JustClosed, &mut pointer);
            }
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
        (screen, desk, icons, font): (
            Res<'_, InventoryScreen>,
            Desk<'_>,
            Res<'_, ItemIcons>,
            Res<'_, UiFont>,
        ),
        rows: Query<'_, '_, (Entity, &Self)>,
        mut shown: ResMut<'_, OnOffer>,
    ) {
        let open = matches!(*screen, InventoryScreen::Trade(_));
        let stall = open.then(|| desk.stall()).flatten();
        let next = OnOffer(stall.as_ref().map(|it| (it.0, it.1.week)));
        if *shown == next {
            return;
        }
        *shown = next;
        for (entity, part) in &rows {
            let Self::Row(side) = *part else { continue };
            let mut row = commands.entity(entity);
            row.despawn_children();
            let Some((_, stall, _)) = &stall else {
                continue;
            };
            let coin = icons.get(stall.trader.coin).cloned();
            row.with_children(|row| {
                for (index, offer) in (0..).zip(stall.offers(side)) {
                    let slot = Slot::Offer {
                        side,
                        index,
                        stack: (offer.item, offer.count),
                    };
                    Tag::spawn(row, slot, (side, index), coin.clone(), &font);
                }
            });
        }
    }

    /// Write down everything that changes while the panel is open.
    pub(super) fn write(
        (screen, desk, player, names): (
            Res<'_, InventoryScreen>,
            Desk<'_>,
            Res<'_, ClientInventory>,
            ItemNames<'_>,
        ),
        mut parts: Query<'_, '_, (&Self, &mut Text), Without<Tag>>,
        mut tags: Query<'_, '_, (&Tag, &mut Text, &mut TextColor)>,
    ) {
        if !matches!(*screen, InventoryScreen::Trade(_)) {
            return;
        }
        let Some((foot, stall, dealings)) = desk.stall() else {
            return;
        };
        let locale = &names.locale;
        let bags = &player.inventory;
        for (part, mut text) in &mut parts {
            let line = match part {
                Self::Title => {
                    let code = &stall.trader.code;
                    locale.words().trader(code).to_owned()
                },
                Self::Purse => {
                    let days = (stall.left / 24.).ceil().max(1.);
                    let own = bags.coins(stall.trader.coin);
                    let args = [
                        ("own", own.to_string()),
                        ("purse", dealings.purse.to_string()),
                        ("days", days.to_string()),
                    ];
                    locale.format("trade.purses", &args)
                },
                Self::Road => {
                    desk.counter.village.map_or_else(String::new, |village| {
                        Self::road(foot, village, locale)
                    })
                },
                Self::Row(_) => continue,
            };
            text.set_if_neq(Text(line));
        }
        for (tag, mut text, mut color) in &mut tags {
            let Tag { side, index, left } = *tag;
            let at = usize::from(index);
            let Some(offer) = stall.offers(side).get(at) else {
                continue;
            };
            let all = false;
            let bargain = Bargain { side, index, all };
            let stop = stall.lots(bargain, &dealings, bags, &desk.content.0);
            let rest = offer.lots.saturating_sub(dealings.done(side, at));
            let line = if left {
                let args = [("count", rest.to_string())];
                locale.format("trade.left", &args)
            } else {
                offer.price.to_string()
            };
            text.set_if_neq(Text(line));
            let shade = match stop {
                Ok(_) if !left => palette::GOLD,
                Err(TradeStop::Coins | TradeStop::Purse) if !left => {
                    palette::ALARM
                },
                _ => palette::MUTED,
            };
            color.set_if_neq(TextColor(shade));
        }
    }

    /// Tell the way to a village as people do: a direction, and about how far.
    fn road(foot: BlockPos, village: IVec2, locale: &Locale<'_>) -> String {
        let way = (village - foot.0.xz()).as_dvec2();
        // North is at the negative end of the second axis.
        let turn = way.x.atan2(-way.y).rem_euclid(TAU);
        #[expect(clippy::cast_sign_loss, reason = "a turn from the north on")]
        let wind = (turn / FRAC_PI_4).round() as usize;
        let mut winds = Self::WINDS.iter().cycle();
        let wind = winds.nth(wind).unwrap_or(&"wind.north");
        let steps = ((way.length() / 50.).round() * 50.).max(50.);
        let args = [
            ("wind", locale.text(wind).to_owned()),
            ("steps", steps.to_string()),
        ];
        locale.format("trade.village", &args)
    }
}

impl Tag {
    /// Build one line of a list: what it is about, its price and what is left of it.
    fn spawn(
        row: &mut ChildSpawnerCommands<'_>,
        slot: Slot,
        (side, index): (TradeSide, u8),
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
                    Self { side, index, left },
                    Text::default(),
                    TextLayout::no_wrap(),
                    font.at(14.),
                    TextColor(palette::GOLD),
                ));
            });
            let left = true;
            line.spawn((
                Self { side, index, left },
                Text::default(),
                TextLayout::no_wrap(),
                font.at(12.),
                TextColor(palette::MUTED),
            ));
        });
    }
}

impl Slot {
    /// Show a lot of goods as a new one, in the count that changes hands at once.
    pub(in crate::ui) fn goods(
        (item, count): (voxelith_core::ItemId, u16),
        content: &ClientContent,
    ) -> Option<ItemStack> {
        ItemStack::fresh(item, count, &content.0)
    }
}

#[cfg(test)]
mod tests {
    use bevy::ui::RelativeCursorPosition;
    use voxelith_core::{BlockId, ChunkStorage};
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
            let lang = crate::i18n::Lang::bundled();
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
        fn goods<T>(&self, read: impl Fn(&Stall<'_>) -> T) -> T {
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
            let village = opens.then_some(IVec2::new(-2 + 300, 33 - 310));
            let foot = Self::FOOT;
            let view = StallView {
                foot,
                dealings,
                opens,
            };
            self.0.world_mut().write_message(view);
            if village.is_some() {
                let hint = VillageHint { foot, village };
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
        fn tag(&mut self, side: TradeSide, index: u8, left: bool) -> String {
            let world = self.0.world_mut();
            let mut tags = world.query::<(&Tag, &Text)>();
            let mut tags = tags.iter(world);
            let tag = tags.find(|(it, _)| {
                (it.side, it.index, it.left) == (side, index, left)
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
        assert_eq!(session.shown(), InventoryScreen::Trade(Harness::FOOT));
        let (week, sells, buys, coin) = session.goods(|it| {
            let coin = it.trader.coin;
            (it.week, it.sells.clone(), it.buys.clone(), coin)
        });
        assert_eq!(session.offers(TradeSide::Sells).len(), sells.len());
        assert_eq!(session.offers(TradeSide::Buys).len(), buys.len());
        let road = session.notice_of(TradePart::Road);
        assert_eq!(road, "最近的聚落在东北方，大约 450 格");
        let price = session.tag(TradeSide::Sells, 0, false);
        assert_eq!(price, sells[0].price.to_string());
        session.layout_inventory();
        let slot = session.offers(TradeSide::Sells)[0];
        session.press(MouseButton::Left, Harness::at(slot));
        session.release(MouseButton::Left);
        assert!(session.deals().is_empty(), "no coins");
        let coins = ItemStack::builder().item(coin).count(100).build();
        session.player().inventory.hotbar[2] = Some(coins);
        for all in [false, true] {
            session.hold(KeyCode::ShiftLeft, all);
            session.press(MouseButton::Left, Harness::at(slot));
            session.release(MouseButton::Left);
            let side = TradeSide::Sells;
            let bargain = Bargain {
                side,
                index: 0,
                all,
            };
            let foot = Harness::FOOT;
            let expected = TradeRequest {
                foot,
                week,
                bargain,
            };
            assert_eq!(session.deals(), [expected]);
        }
        assert!(session.actions().is_empty());
        // Whatever somebody else has bought is gone from the screen as well.
        session.learn(false, |it| it.sold[0] = sells[0].lots);
        assert_eq!(session.tag(TradeSide::Sells, 0, true), "剩 0");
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
        let (coin, left) = session.goods(|it| (it.trader.coin, it.left));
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

    /// The panel goes with the trader, and with the reach of the player.
    #[test]
    fn the_panel_closes_with_the_trader() {
        for walks in [false, true] {
            let mut session = Harness::beside_a_trader(Harness::bundled(None));
            session.learn(true, |_| {});
            assert_eq!(session.shown(), InventoryScreen::Trade(Harness::FOOT));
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
