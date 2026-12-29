//! Suggest the next step of the first days, one small card at a time.
use std::collections::HashMap;

use bevy::{ecs::system::SystemParam, prelude::*, text::LineHeight};
use voxelith_climate::{SunPosition, WeatherSample};
use voxelith_core::{
    Blank, BlockId, BlockPos, Content, GameMode, Hearth, ItemId, ItemStack,
    WaypointIcon, Work,
};
use voxelith_protocol::{
    Craft, CraftAction, FirePit, MiningTarget, PlaceBlock,
};

use crate::{
    ClientClock, ClientContent, ClientInventory, ClientSet, DataDir,
    InventoryScreen, LocalWeather, Motion, Paused, Settings,
    blanks::Blanks,
    chunks::{ClientChunks, TerrainQuery},
    climate::ClientClimate,
    fires::ClientFire,
    hud::Hud,
    i18n::{Locale, LocalizedText},
    input::{Action, Keymap},
    map::Chart,
    session::SessionResources,
    ui::{Slot, UiFont, palette},
    vitals::LocalVitals,
};

pub(crate) struct HintPlugin;

impl Plugin for HintPlugin {
    /// Learn behind any screen, but show cards only while the player sees the world.
    fn build(&self, app: &mut App) {
        app.session_resource::<Hints>()
            .session_resource::<OwnStone>()
            .session_resource::<OreTrace>()
            .add_systems(
                Update,
                (
                    Hints::learn,
                    // Whatever has just arrived counts before it is forgotten.
                    (OwnStone::follow, OreTrace::follow),
                    (HintCard::fade, Hints::suggest)
                        .chain()
                        .run_if(resource_exists_and_equals(
                            InventoryScreen::Closed,
                        ))
                        .run_if(LocalVitals::alive)
                        .run_if(not(Paused::is_paused)),
                )
                    .chain()
                    .in_set(ClientSet::Present),
            );
    }
}

/// One suggestion. The list below is the only place that knows any of them.
struct Hint {
    /// Names the text, and the lesson in the settings.
    key: &'static str,
    /// Whether the player could use it now.
    due: fn(&Scene<'_, '_>) -> bool,
    /// Whether the player has shown that they no longer need it.
    learned: fn(&Scene<'_, '_>) -> bool,
}

impl Hint {
    /// Every hint. The first one that is due wins.
    const ALL: &'static [Self] = &[
        // Nobody can put this mark later without coming back, so it goes first.
        Self {
            key: "hint.ore",
            due: |scene| {
                scene.trace.news > 0.
                    && Chart::exists(scene.chart.as_ref().map(Res::clone))
            },
            learned: |scene| {
                scene.chart.as_ref().is_some_and(|chart| {
                    let mut points = chart.points().iter();
                    points.any(|(_, it)| it.icon == WaypointIcon::Ore)
                })
            },
        },
        Self {
            key: "hint.lay_blank",
            due: |scene| {
                let content = &scene.content.0;
                scene.carries(|stack| OwnStone::is_raw(stack.item, content))
            },
            learned: |scene| {
                let content = &scene.content.0;
                scene.own.asked.is_some_and(|(pos, _)| {
                    scene.blanks.stone(pos, content).is_some()
                })
            },
        },
        Self {
            key: "hint.knap",
            due: |scene| {
                let content = &scene.content.0;
                let own = scene
                    .own
                    .chosen
                    .and_then(|pos| scene.blanks.stone(pos, content));
                own.is_some_and(|stone| stone.is_open(content))
            },
            learned: |scene| {
                scene.own.struck.is_some_and(|(pos, before, _)| {
                    scene
                        .blanks
                        .stone(pos, &scene.content.0)
                        .and_then(|stone| stone.progress)
                        // Another shape is no progress on the stone.
                        .is_some_and(|now| now.voxels != before.voxels)
                })
            },
        },
        Self {
            key: "hint.basket",
            due: |scene| {
                let content = &scene.content.0;
                content
                    .recipes
                    .all()
                    .iter()
                    .filter(|recipe| content.carrier(recipe.output.0).is_some())
                    .flat_map(|recipe| recipe.shape.inputs())
                    .any(|input| {
                        scene.carries(|&stack| {
                            input.item.accepts(stack, &content.items)
                        })
                    })
            },
            learned: |scene| scene.player.inventory.basket.is_some(),
        },
        Self {
            key: "hint.night",
            due: |scene| scene.is_dusk() && !scene.fires().any(|fire| fire.lit),
            learned: |scene| {
                scene.fires().any(|fire| fire.lit && scene.is_roofed(fire))
            },
        },
        Self {
            key: "hint.roof",
            // The rain leaves the fuel in a pit that it puts out.
            due: |scene| {
                scene.is_raining()
                    && scene
                        .fires()
                        .any(|fire| fire.fuelled && !scene.is_roofed(fire))
            },
            learned: |scene| {
                scene.is_raining()
                    && scene
                        .fires()
                        .any(|fire| fire.lit && scene.is_roofed(fire))
            },
        },
        Self {
            key: "hint.vessel",
            due: |scene| {
                let items = &scene.content.0.items;
                scene.carries(|stack| {
                    items
                        .def(stack.item)
                        .and_then(|def| def.food)
                        .zip(stack.spoil)
                        .is_some_and(|(food, age)| food.freshness(age) < 1.)
                })
            },
            learned: |scene| {
                let content = &scene.content.0;
                let slow = scene
                    .player
                    .container(content)
                    .is_some_and(|container| container.spoilage < 1.);
                slow && scene.player.chest.is_some_and(|chest| {
                    // Only food has an age.
                    chest.slots.0.iter().flatten().any(|s| s.spoil.is_some())
                })
            },
        },
    ];
}

/// The stones that the player works on, unlike those of everybody else around.
#[derive(Resource, Default)]
struct OwnStone {
    /// Where the player lays one down, with the seconds left for the answer.
    asked: Option<(BlockPos, f32)>,
    /// The last one whose shapes were on the screen. They open by themselves on a new one.
    chosen: Option<BlockPos>,
    /// The one under the last stroke, as it was before, with the seconds left as well.
    struck: Option<(BlockPos, Blank, f32)>,
}

impl OwnStone {
    /// Tell whether this item becomes a stone to strike when it is laid down.
    fn is_raw(item: ItemId, content: &Content) -> bool {
        let def = content.items.def(item);
        def.and_then(|def| content.becomes_blank(def)) == Some(Work::Knapping)
    }

    /// Tell whether the server still owes an answer about a stone.
    fn waits(&self) -> bool {
        self.asked.is_some() || self.struck.is_some()
    }

    /// Watch the screen and what goes out to the server, until its answer or for a while.
    fn follow(
        mut own: ResMut<'_, Self>,
        (screen, time): (Res<'_, InventoryScreen>, Res<'_, Time>),
        (blanks, content): (Res<'_, Blanks>, Res<'_, ClientContent>),
        mut placed: MessageReader<'_, '_, PlaceBlock>,
        mut steps: MessageReader<'_, '_, Craft>,
    ) {
        let content = &content.0;
        let stone = |pos| blanks.stone(pos, content);
        let work = |pos| stone(pos).and_then(|stone| stone.progress);
        let wait = |seconds: f32| {
            Some(seconds - time.delta_secs()).filter(|&left| left > 0.)
        };
        own.asked = own.asked.and_then(|(pos, left)| {
            let pending = blanks.get(pos).is_none();
            wait(left).filter(|_| pending).map(|left| (pos, left))
        });
        own.struck = own.struck.and_then(|(pos, before, left)| {
            let pending = work(pos) == Some(before);
            wait(left)
                .filter(|_| pending)
                .map(|left| (pos, before, left))
        });
        if let InventoryScreen::Shapes(pos) = *screen {
            own.chosen = Some(pos);
        }
        own.chosen = own.chosen.filter(|&pos| stone(pos).is_some());
        let patience = InventoryScreen::PATIENCE;
        for &PlaceBlock {
            pos, expected_item, ..
        } in placed.read()
        {
            // A click beside a blank can name its cell, where nothing new will lie.
            if expected_item.is_some_and(|item| Self::is_raw(item, content))
                && blanks.get(pos).is_none()
            {
                own.asked = Some((pos, patience));
            }
        }
        for &Craft { pos, action } in steps.read() {
            if matches!(action, CraftAction::Shape(..)) {
                own.struck = work(pos).map(|before| (pos, before, patience));
            }
        }
    }
}

/// The stones with ore in them that the player has picked up.
#[derive(Resource, Default)]
struct OreTrace {
    /// Where the player works on some, with the seconds left for the answer.
    aimed: Option<(BlockPos, f32)>,
    /// The seconds for which the last find is still news.
    news: f32,
}

impl OreTrace {
    /// Long enough for the card of another hint to go first.
    const NEWS: f32 = 60.;

    /// Tell whether such stones lie in a cell.
    fn lies_at(
        pos: BlockPos,
        terrain: &TerrainQuery<'_>,
        content: &Content,
    ) -> bool {
        let block = terrain.target(pos);
        let def = block.and_then(|block| content.blocks.def(block));
        def.is_some_and(|def| def.ore_trace)
    }

    /// Wait for the stones under the hand of the player to go. One tap is enough for them, so
    /// the button is usually up again before the answer.
    fn follow(
        mut trace: ResMut<'_, Self>,
        time: Res<'_, Time>,
        (terrain, content): (TerrainQuery<'_>, Res<'_, ClientContent>),
        mut targets: MessageReader<'_, '_, MiningTarget>,
    ) {
        trace.news = (trace.news - time.delta_secs()).max(0.);
        if let Some((pos, left)) = trace.aimed {
            let left = left - time.delta_secs();
            let gone = !Self::lies_at(pos, &terrain, &content.0);
            if gone {
                trace.news = Self::NEWS;
            }
            trace.aimed = (!gone && left > 0.).then_some((pos, left));
        }
        for pos in targets.read().filter_map(|target| target.pos) {
            if Self::lies_at(pos, &terrain, &content.0) {
                trace.aimed = Some((pos, InventoryScreen::PATIENCE));
            }
        }
    }
}

/// A fire pit close to the player.
#[derive(Clone, Copy)]
struct NearFire {
    pos: BlockPos,
    lit: bool,
    fuelled: bool,
}

/// Everything that a hint can depend on, all of it known to the client anyway.
#[derive(SystemParam)]
struct Scene<'w, 's> {
    content: Res<'w, ClientContent>,
    player: Res<'w, ClientInventory>,
    blanks: Res<'w, Blanks>,
    own: Res<'w, OwnStone>,
    trace: Res<'w, OreTrace>,
    chart: Option<Res<'w, Chart>>,
    chunks: Res<'w, ClientChunks>,
    motion: Res<'w, Motion>,
    clock: Res<'w, ClientClock>,
    climate: Res<'w, ClientClimate>,
    weather: Res<'w, LocalWeather>,
    fire: Res<'w, ClientFire>,
    pits: Query<'w, 's, &'static FirePit>,
}

impl Scene<'_, '_> {
    /// How far away a fire still belongs to the player's camp.
    const CAMP: f64 = 16.;

    /// Search everything the player has along.
    fn carries(&self, wanted: impl Fn(&ItemStack) -> bool) -> bool {
        self.player.inventory.stacks().any(wanted)
    }

    /// List the fire pits around the player.
    fn fires(&self) -> impl Iterator<Item = NearFire> {
        let eye = self.motion.pose.eye();
        self.pits
            .iter()
            .filter(move |pit| {
                let center = pit.pos.0.as_dvec3() + 0.5;
                center.distance_squared(eye) <= Self::CAMP.powi(2)
            })
            .filter_map(|pit| {
                let block = self.block(pit.pos)?;
                // Kilns replicate their fuel the same way, but warm nobody. An oven warms
                // like a pit, but needs no roof, so it teaches nothing about one.
                let hearth = self.fire.content.hearth(block)?;
                let (Hearth::Pit, lit) = hearth else {
                    return None;
                };
                Some(NearFire {
                    pos: pit.pos,
                    lit,
                    fuelled: pit.fuel_minutes > 0,
                })
            })
    }

    /// Read one block of the mirror.
    fn block(&self, pos: BlockPos) -> Option<BlockId> {
        Some(self.chunks.snapshot(pos.chunk())?.get(pos.local()))
    }

    /// Look for a roof by the rule that decides on the server which fires go out.
    fn is_roofed(&self, fire: NearFire) -> bool {
        let layer = |chunk| self.chunks.snapshot(chunk);
        self.content.0.blocks.is_sheltered(fire.pos, layer)
    }

    /// Check the weather around the player.
    fn is_raining(&self) -> bool {
        self.weather.0.as_ref().is_some_and(WeatherSample::is_rain)
    }

    /// Check for the time in which the evening light fades.
    fn is_dusk(&self) -> bool {
        let now = self.clock.now();
        self.weather.0.as_ref().is_some_and(|weather| {
            let calendar = self.climate.fields.calendar();
            let sun = SunPosition::at(&weather.latitude, &now, calendar);
            let light = sun.daylight();
            now.day_rel() > 0.5 && light > 0. && light < 1.
        })
    }
}

/// Remember when to look for the next hint, in seconds of play in this session.
#[derive(Resource, Default)]
struct Hints {
    clock: f64,
    next: f64,
    /// When each card disappeared for the last time.
    shown: HashMap<&'static str, f64>,
}

impl Hints {
    /// Seconds between two looks at the scene.
    const LOOK: f64 = 1.;
    /// Seconds without any card after each one.
    const GAP: f64 = 20.;
    /// Seconds before the same hint may come back.
    const REPEAT: f64 = 300.;

    /// Cross off what the player already knows, whether or not hints are on.
    fn learn(
        scene: Scene<'_, '_>,
        time: Res<'_, Time>,
        mut settings: ResMut<'_, Settings>,
        data: Option<Res<'_, DataDir>>,
        mut wait: Local<'_, f64>,
    ) {
        *wait -= time.delta_secs_f64();
        // A chest can close again within the second, and an awaited stone counts only in the
        // frame that brings it.
        let news = scene.player.is_changed()
            || scene.own.waits() && scene.blanks.is_changed();
        if scene.player.mode != GameMode::Survival || (*wait > 0. && !news) {
            return;
        }
        *wait = Self::LOOK;
        let mut news = false;
        for hint in Hint::ALL {
            if !settings.learned.contains(hint.key) && (hint.learned)(&scene) {
                tracing::info!("the player no longer needs {}", hint.key);
                settings.learned.insert(hint.key.into());
                news = true;
            }
        }
        if let Some(data) = data.filter(|_| news) {
            settings.store(&data);
        }
    }

    /// Show the first hint that helps now, unless a card was just there.
    fn suggest(
        mut commands: Commands<'_, '_>,
        mut hints: ResMut<'_, Self>,
        scene: Scene<'_, '_>,
        (settings, time): (Res<'_, Settings>, Res<'_, Time>),
        (keymap, locale): (Res<'_, Keymap>, Locale<'_>),
        (hud, font): (Single<'_, '_, Entity, With<Hud>>, Res<'_, UiFont>),
    ) {
        hints.clock += time.delta_secs_f64();
        let now = hints.clock;
        if now < hints.next {
            return;
        }
        hints.next = now + Self::LOOK;
        if !settings.hints || scene.player.mode != GameMode::Survival {
            return;
        }
        let hint = Hint::ALL.iter().find(|hint| {
            hints
                .shown
                .get(hint.key)
                .is_none_or(|last| now - last >= Self::REPEAT)
                && !settings.learned.contains(hint.key)
                && (hint.due)(&scene)
        });
        if let Some(hint) = hint {
            tracing::debug!("showing {}", hint.key);
            let end = now + f64::from(HintCard::LIFE);
            hints.shown.insert(hint.key, end);
            hints.next = end + Self::GAP;
            let slots = scene.player.inventory.hotbar.len() as u8;
            let key = keymap.label(Action::OpenHandbook, &locale);
            let map = keymap.label(Action::OpenMap, &locale);
            let texts = [
                LocalizedText::from(hint.key).with("map", map),
                LocalizedText::from("hint.handbook").with("key", key),
            ];
            commands.entity(*hud).with_children(|root| {
                HintCard::spawn(root, texts, slots, &font);
            });
        }
    }
}

/// The only card on the screen, by the seconds since it came up.
#[derive(Component, Default)]
struct HintCard(f32);

/// Marks the text of a card.
#[derive(Component)]
struct HintText;

impl HintCard {
    const FADE_IN: f32 = 0.25;
    const FADE_OUT: f32 = 0.5;
    const LIFE: f32 = 8.;
    /// The distance to the edges of the screen.
    const MARGIN: f32 = 16.;
    /// Wide enough for a line of 18 Chinese characters.
    const WIDTH: f32 = 312.;
    const LINE: f32 = 21.;
    const TEXT: Color = Color::srgb(0.92, 0.94, 0.95);

    /// Keep the card in the corner beside the hotbar, however narrow the window is.
    fn spawn(
        root: &mut ChildSpawnerCommands<'_>,
        texts: [LocalizedText; 2],
        slots: u8,
        font: &UiFont,
    ) {
        let [text, more] = texts.map(|text| {
            (
                HintText,
                text,
                font.at(UiFont::DETAIL),
                LineHeight::Px(Self::LINE),
                TextColor(Color::NONE),
            )
        });
        root.spawn((
            Self::default(),
            Node {
                position_type: PositionType::Absolute,
                left: percent(50),
                right: px(Self::MARGIN),
                bottom: px(Self::MARGIN),
                padding: UiRect::left(
                    px(Slot::span(slots) / 2. + Self::MARGIN),
                ),
                justify_content: JustifyContent::FlexEnd,
                ..default()
            },
            children![(
                Node {
                    flex_direction: FlexDirection::Column,
                    max_width: px(Self::WIDTH),
                    min_width: px(0),
                    padding: UiRect::axes(px(12), px(8)),
                    border: UiRect::all(px(1)).with_left(px(2)),
                    ..default()
                },
                BackgroundColor(Color::NONE),
                BorderColor::DEFAULT,
                children![text, more],
            )],
        ));
    }

    /// Tell how much of the card is visible after some seconds.
    fn opacity(age: f32) -> f32 {
        (age / Self::FADE_IN)
            .min((Self::LIFE - age) / Self::FADE_OUT)
            .clamp(0., 1.)
    }

    /// Blend the card in and out, and drop it at its end or with the hints.
    fn fade(
        mut commands: Commands<'_, '_>,
        time: Res<'_, Time>,
        settings: Res<'_, Settings>,
        card: Single<'_, '_, (Entity, &mut Self, &Children)>,
        mut frames: Query<
            '_,
            '_,
            (&mut BackgroundColor, &mut BorderColor, &Children),
        >,
        mut texts: Query<'_, '_, &mut TextColor, With<HintText>>,
    ) {
        let (entity, mut card, children) = card.into_inner();
        card.0 += time.delta_secs();
        if !settings.hints || card.0 >= Self::LIFE {
            commands.entity(entity).despawn();
            return;
        }
        let shade = |color: Color, alpha: f32| {
            color.with_alpha(alpha * Self::opacity(card.0))
        };
        for &child in children {
            let Ok((mut fill, mut edge, lines)) = frames.get_mut(child) else {
                continue;
            };
            fill.set_if_neq(BackgroundColor(shade(palette::HUD, 0.74)));
            let mut frame = BorderColor::all(shade(palette::EDGE, 0.42));
            frame.left = shade(palette::GOLD, 0.55);
            edge.set_if_neq(frame);
            for &line in lines {
                if let Ok(mut color) = texts.get_mut(line) {
                    color.set_if_neq(TextColor(shade(Self::TEXT, 0.92)));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        blanks::LiveBlank,
        hud::selection::{SelectionPanel, SelectionText},
        tests::Harness,
        ui::VitalBar,
    };
    use bevy::{time::TimeUpdateStrategy, ui::UiGlobalTransform};
    use std::time::Duration;
    use voxelith_climate::Latitude;
    use voxelith_core::{ChunkPos, ChunkStorage, HeldSlot, MapRule};
    use voxelith_protocol::BlankChanged;

    /// A player in an empty world, two steps away from a place for a fire.
    struct Camp(Harness);

    impl Camp {
        const PIT: BlockPos = BlockPos(IVec3::new(2, 170, 36));
        const ROOF: BlockPos = BlockPos(IVec3::new(2, 200, 36));

        /// Start at noon in dry weather.
        fn new() -> Self {
            let mut camp = Self(Harness::bundled(None));
            camp.0.0.update();
            for chunk in ChunkPos::column_layers(Self::PIT.column()) {
                camp.0
                    .send_layer(chunk, ChunkStorage::Uniform(BlockId::AIR));
            }
            camp.0.0.update();
            camp.sky(12., false);
            camp.0.0.insert_resource(Chart::from(MapRule::Full));
            camp
        }

        /// Let stones with ore lie at the pit.
        fn stones(&mut self) {
            self.put(Self::PIT, "base:ore-stones-native-copper");
        }

        /// Tap on whatever lies at the pit, and hear nothing from the server yet.
        fn tap(&mut self) {
            let target = MiningTarget::from(Some(Self::PIT));
            self.0.0.world_mut().write_message(target);
            self.wait(0.);
            self.0.0.world_mut().write_message(MiningTarget::from(None));
            self.wait(0.);
        }

        /// Pick the stones with ore up.
        fn find(&mut self) {
            self.stones();
            self.tap();
            self.put(Self::PIT, "core:air");
        }

        /// Set the hour of a day at the equator, and the rain.
        fn sky(&mut self, hour: f64, rain: bool) {
            let mut welcome = Harness::welcome(&Harness::layers());
            welcome.time.total_hours = 22. * 24. + hour;
            let world = self.0.0.world_mut();
            world.insert_resource(ClientClock::from(&welcome));
            world.resource_mut::<LocalWeather>().0 = Some(WeatherSample {
                latitude: Latitude::at(20_000),
                temperature: 20.,
                precipitation: if rain { 0.5 } else { 0. },
            });
        }

        /// Place a block without waiting for the frame that lights it.
        fn put(&mut self, pos: BlockPos, code: &str) {
            let world = self.0.0.world_mut();
            let content = &world.resource::<ClientContent>().0;
            let block = content.blocks.id(code).unwrap();
            let def = content.blocks.def(block).unwrap().clone();
            let mut chunks = world.resource_mut::<ClientChunks>();
            let cells = chunks.0.get_mut(&pos.chunk()).unwrap();
            std::sync::Arc::make_mut(&mut cells.storage)
                .set(pos.local(), block);
            let mut blanks = world.resource_mut::<Blanks>();
            Blanks::edit(&mut blanks, pos, block, &def);
        }

        /// Fill the pit with an hour of fuel, burning or not.
        fn pit(&mut self, code: &str) {
            self.put(Self::PIT, code);
            let world = self.0.0.world_mut();
            let mut pits = world.query::<(Entity, &FirePit)>();
            if pits.iter(world).next().is_none() {
                world.spawn(
                    FirePit::builder().pos(Self::PIT).fuel_minutes(60).build(),
                );
            }
        }

        /// Hold a stack of something.
        fn hold(&mut self, code: &str, count: u16) {
            let stack = self.0.stack(code, count);
            self.0.player().inventory.hotbar[0] = stack;
        }

        /// Let some seconds pass and name the card on the screen.
        fn wait(&mut self, seconds: f32) -> Option<&'static str> {
            let world = self.0.0.world_mut();
            let mut time = world.resource_mut::<Time>();
            time.advance_by(Duration::from_secs_f32(seconds));
            world.run_system_cached(Hints::learn).unwrap();
            world.run_system_cached(OwnStone::follow).unwrap();
            world.run_system_cached(OreTrace::follow).unwrap();
            // Without a card there is nothing to fade.
            let _ = world.run_system_cached(HintCard::fade);
            world.run_system_cached(Hints::suggest).unwrap();
            self.card()
        }

        /// Name the card on the screen.
        fn card(&mut self) -> Option<&'static str> {
            let world = self.0.0.world_mut();
            let mut cards =
                world.query_filtered::<&LocalizedText, With<HintText>>();
            let keys: Vec<_> = cards
                .iter(world)
                .map(LocalizedText::key)
                .filter(|&key| key != "hint.handbook")
                .collect();
            assert!(keys.len() <= 1, "two cards at once");
            keys.first().copied()
        }

        /// Check whether the player has learned something.
        fn knows(&self, key: &str) -> bool {
            let settings = self.0.0.world().resource::<Settings>();
            settings.learned.contains(key)
        }

        /// Take over the work on the blank at the pit.
        fn work(&mut self, live: impl Fn(&Content) -> LiveBlank) {
            let world = self.0.0.world_mut();
            world.resource_scope(|world, content: Mut<'_, ClientContent>| {
                let news = BlankChanged {
                    pos: Self::PIT,
                    blank: live(&content.0).progress.unwrap(),
                };
                let mut blanks = world.resource_mut::<Blanks>();
                Blanks::update(&mut blanks, news, &content.0);
            });
        }

        /// Lay down a stone that becomes an axe, whole or already struck.
        fn knap(&mut self, struck: bool) {
            self.put(Self::PIT, "base:stone-blank");
            self.work(|content| LiveBlank::axe(content, struck));
        }

        /// Ask the server for a block at the pit.
        fn ask(&mut self, code: &str) {
            let item = self.0.stack(code, 1).unwrap().item;
            self.0.0.world_mut().write_message(
                PlaceBlock::builder()
                    .pos(Self::PIT)
                    .face(voxelith_core::Face::Up)
                    .slot(HeldSlot::Hotbar(0))
                    .expected_item(Some(item))
                    .build(),
            );
            self.wait(0.);
        }

        /// Lay a stone down and wait for it.
        fn lay(&mut self) {
            self.ask("base:stone");
            self.put(Self::PIT, "base:stone-blank");
        }

        /// Look at the shapes of whatever lies at the pit.
        fn browse(&mut self) {
            let world = self.0.0.world_mut();
            world.insert_resource(InventoryScreen::Shapes(Self::PIT));
            self.wait(0.);
            let world = self.0.0.world_mut();
            world.insert_resource(InventoryScreen::Closed);
        }

        /// Choose the shape of an axe for a new stone.
        fn choose(&mut self) {
            self.lay();
            self.browse();
            self.knap(false);
        }

        /// Send one stroke to the server.
        fn strike(&mut self) {
            self.0.0.world_mut().write_message(Craft {
                pos: Self::PIT,
                action: CraftAction::Shape(3, 3),
            });
            self.wait(0.);
        }

        /// Look into a container that holds a handful of berries.
        fn store(&mut self, code: &str) {
            let mut view = self.0.chest_view(code, 1).unwrap();
            view.slots.0[0] = self.0.stack("base:blueberry", 5);
            self.0.player().chest = Some(view);
        }
    }

    /// Each hint waits for its occasion and leaves for good with its lesson.
    #[test]
    fn hints_follow_the_first_days() {
        type Step = fn(&mut Camp);
        let steps: [(&str, Step, Step); 7] = [
            ("hint.ore", Camp::find, |camp| {
                let world = camp.0.0.world_mut();
                world.resource_mut::<Chart>().mark(WaypointIcon::Ore);
            }),
            (
                "hint.lay_blank",
                |camp| camp.hold("base:stone", 1),
                Camp::lay,
            ),
            ("hint.knap", Camp::choose, |camp| {
                camp.knap(false);
                camp.strike();
                camp.knap(true);
            }),
            (
                "hint.basket",
                |camp| camp.hold("base:reed", 1),
                |camp| {
                    let basket = camp.0.stack("base:basket", 1);
                    camp.0.player().inventory.basket = basket;
                },
            ),
            (
                "hint.night",
                |camp| camp.sky(17.9, false),
                |camp| {
                    camp.pit("base:fire-pit-lit");
                    camp.put(Camp::ROOF, "base:glass");
                },
            ),
            (
                "hint.roof",
                |camp| {
                    // The rain has just put it out.
                    camp.sky(12., true);
                    camp.pit("base:fire-pit");
                },
                |camp| {
                    camp.pit("base:fire-pit-lit");
                    camp.put(Camp::ROOF, "base:glass");
                },
            ),
            (
                "hint.vessel",
                |camp| {
                    camp.hold("base:blueberry", 5);
                    let content = camp.0.0.world().resource::<ClientContent>();
                    let berry = content.0.items.id("base:blueberry").unwrap();
                    let food = content.0.items.def(berry).unwrap().food;
                    let age = (food.unwrap().fresh_hours * 60.) as i32 + 60;
                    let mut player = camp.0.player();
                    let stack = player.inventory.hotbar[0].as_mut().unwrap();
                    stack.spoil = Some(age.cast_unsigned());
                },
                |camp| camp.store("base:storage-vessel"),
            ),
        ];
        assert_eq!(steps.len(), Hint::ALL.len());
        for (key, occasion, lesson) in steps {
            let mut camp = Camp::new();
            assert_eq!(camp.wait(2.), None);
            occasion(&mut camp);
            assert_eq!(camp.wait(2.), Some(key));
            assert!(!camp.knows(key));
            lesson(&mut camp);
            camp.wait(2.);
            assert!(camp.knows(key), "{key}");
            // It stays away, however long the occasion lasts.
            for _ in 0..4 {
                assert_ne!(camp.wait(Hints::REPEAT as f32), Some(key));
            }

            // Whoever knows it already never sees it.
            let mut camp = Camp::new();
            lesson(&mut camp);
            camp.wait(2.);
            occasion(&mut camp);
            assert_ne!(camp.wait(2.), Some(key));
        }
    }

    /// Only the player's own find is news, and only where there is a map to mark it on.
    #[test]
    fn ore_is_worth_a_mark() {
        let hint = Some("hint.ore");
        let mut camp = Camp::new();
        camp.stones();
        assert_eq!(camp.wait(2.), None);
        // Somebody else was faster, or the tap never hit anything.
        camp.put(Camp::PIT, "core:air");
        assert_eq!(camp.wait(2.), None);
        camp.stones();
        camp.tap();
        assert_eq!(camp.wait(2.), None);
        camp.put(Camp::PIT, "core:air");
        assert_eq!(camp.wait(2.), None);
        // Another mark is no lesson, and other stones are no news.
        let world = camp.0.0.world_mut();
        world.resource_mut::<Chart>().mark(WaypointIcon::Camp);
        camp.put(Camp::PIT, "base:loose-stones");
        camp.tap();
        camp.put(Camp::PIT, "core:air");
        assert_eq!(camp.wait(2.), None);
        camp.find();
        assert_eq!(camp.wait(2.), hint);
        // The news gets old, and the next find is news again.
        assert_eq!(camp.wait(Hints::REPEAT as f32 + 30.), None);
        assert_eq!(camp.wait(2.), None);
        camp.find();
        assert_eq!(camp.wait(2.), hint);
        for rule in [MapRule::Off, MapRule::Plain] {
            let mut camp = Camp::new();
            camp.0.0.insert_resource(Chart::from(rule));
            camp.find();
            let expected = hint.filter(|_| rule != MapRule::Off);
            assert_eq!(camp.wait(2.), expected, "{rule:?}");
        }
    }

    /// Without a stone on its way, blanks that other players work on bring no lesson forward.
    #[test]
    fn foreign_blanks_do_not_hurry_the_lessons() {
        let mut camp = Camp::new();
        // The first look is over, and the next one comes after a second.
        camp.wait(2.);
        let beside = BlockPos(Camp::PIT.0 + IVec3::X * 3);
        camp.pit("base:fire-pit-lit");
        camp.put(Camp::ROOF, "base:glass");
        camp.put(beside, "base:stone-blank");
        camp.wait(0.1);
        assert!(!camp.knows("hint.night"));
        camp.wait(1.);
        assert!(camp.knows("hint.night"));
    }

    /// Things that only look like an occasion or a lesson change nothing.
    #[test]
    fn hints_ignore_what_only_looks_alike() {
        let mut camp = Camp::new();
        // Clay is shaped, not knapped, and fresh food keeps.
        camp.hold("base:clay", 1);
        assert_eq!(camp.wait(2.), None);
        camp.hold("base:blueberry", 1);
        assert_eq!(camp.wait(2.), None);
        // Morning has the same light as dusk.
        camp.sky(6.1, false);
        assert_eq!(camp.wait(2.), None);
        // A far fire warms nobody, and a chest keeps nothing fresh.
        camp.pit("base:fire-pit-lit");
        camp.sky(17.9, false);
        assert_eq!(camp.wait(2.), None);
        camp.0
            .0
            .world_mut()
            .resource_mut::<Motion>()
            .pose
            .position
            .x += 40.;
        camp.store("base:chest");
        assert_eq!(camp.wait(2.), Some("hint.night"));
        assert!(!camp.knows("hint.night") && !camp.knows("hint.vessel"));
        // A fire under the open sky is no shelter, and there is nothing to learn from it.
        camp.0
            .0
            .world_mut()
            .resource_mut::<Motion>()
            .pose
            .position
            .x -= 40.;
        camp.wait(2.);
        assert!(!camp.knows("hint.night"));
    }

    /// Creative players build in peace.
    #[test]
    fn hints_are_for_survival() {
        let mut camp = Camp::new();
        camp.hold("base:stone", 1);
        camp.0.player().mode = GameMode::Creative;
        assert_eq!(camp.wait(2.), None);
        camp.lay();
        camp.wait(2.);
        assert!(!camp.knows("hint.lay_blank"));
    }

    /// Stones that others lay down or strike are no lesson, however closely the player
    /// looks at them.
    #[test]
    fn stones_of_others_teach_nothing() {
        for struck in [false, true] {
            let mut camp = Camp::new();
            camp.knap(struck);
            assert_eq!(camp.wait(2.), None);
            camp.browse();
            camp.wait(2.);
            assert!(!camp.knows("hint.lay_blank") && !camp.knows("hint.knap"));
        }
    }

    /// Only a stone that really lies there teaches how to lay one down.
    #[test]
    fn refused_stones_teach_nothing() {
        let mut camp = Camp::new();
        camp.ask("base:stone");
        camp.wait(2.);
        // Somebody else was allowed to use the cell a little later.
        camp.put(Camp::PIT, "base:stone-blank");
        camp.wait(2.);
        // A click beside it names the same cell again.
        camp.ask("base:stone");
        camp.put(Camp::PIT, "base:stone-blank");
        camp.wait(2.);
        assert!(!camp.knows("hint.lay_blank"));
        // Clay is no stone, whether it was asked for or not.
        for code in ["base:clay", "base:stone"] {
            let mut camp = Camp::new();
            camp.ask(code);
            camp.put(Camp::PIT, "base:clay-lump");
            camp.wait(2.);
            camp.put(Camp::PIT, "base:stone-blank");
            camp.wait(2.);
            assert!(!camp.knows("hint.lay_blank"), "{code}");
        }
    }

    /// Only a stroke that takes something off the stone teaches how to strike.
    #[test]
    fn strokes_without_effect_teach_nothing() {
        type Step = fn(&mut Camp);
        let effects: [Step; 4] = [
            |_| {},
            // Another shape for the same stone.
            |camp| {
                camp.work(|content| {
                    let mut live = LiveBlank::axe(content, false);
                    let shovel = content.items.id("base:stone-shovel-head");
                    live.progress.as_mut().unwrap().output = shovel.unwrap();
                    live
                });
            },
            |camp| camp.put(Camp::PIT, "core:air"),
            |camp| camp.put(Camp::PIT, "base:clay-lump"),
        ];
        for effect in effects {
            let mut camp = Camp::new();
            camp.choose();
            camp.strike();
            effect(&mut camp);
            camp.wait(2.);
            assert!(!camp.knows("hint.knap"));
            // What somebody else does later is not the answer any more.
            camp.knap(true);
            camp.wait(2.);
            assert!(!camp.knows("hint.knap"));
        }
        let mut camp = Camp::new();
        camp.choose();
        camp.strike();
        camp.knap(true);
        camp.wait(2.);
        assert!(camp.knows("hint.knap"));
    }

    /// Whatever takes the place of the player's stone is not waiting for its strokes.
    #[test]
    fn replaced_stones_are_forgotten() {
        let mut camp = Camp::new();
        camp.choose();
        camp.put(Camp::PIT, "base:clay-lump");
        assert_eq!(camp.wait(2.), None);
        camp.put(Camp::PIT, "base:stone-blank");
        assert_eq!(camp.wait(2.), None);
    }

    /// Lessons that start over need a new stone and a new stroke.
    #[test]
    fn a_reset_forgets_the_work_as_well() {
        let mut camp = Camp::new();
        camp.choose();
        camp.strike();
        camp.knap(true);
        camp.wait(2.);
        assert!(camp.knows("hint.lay_blank") && camp.knows("hint.knap"));
        let world = camp.0.0.world_mut();
        world.resource_mut::<Settings>().learned.clear();
        camp.wait(2.);
        assert!(!camp.knows("hint.lay_blank") && !camp.knows("hint.knap"));
    }

    /// One card at a time, with a break after each and a long one before a repeat.
    #[test]
    fn cards_take_turns() {
        let mut camp = Camp::new();
        camp.hold("base:stone", 1);
        camp.0.player().inventory.hotbar[1] = camp.0.stack("base:reed", 1);
        // Follow every card second by second through more than one round.
        let mut spans: Vec<(&str, u32, u32)> = Vec::new();
        for second in 1..=700 {
            let card = camp.wait(1.);
            match (card, spans.last_mut()) {
                (Some(key), Some((last, _, end)))
                    if *last == key && *end + 1 == second =>
                {
                    *end = second;
                },
                (Some(key), _) => spans.push((key, second, second)),
                (None, _) => {},
            }
        }
        let keys: Vec<_> = spans.iter().map(|span| span.0).collect();
        let [stone, reed] = ["hint.lay_blank", "hint.basket"];
        assert_eq!(keys, [stone, reed, stone, reed, stone, reed]);
        for (_, start, end) in &spans {
            assert_eq!(end - start, 7);
        }
        for pair in spans.windows(2) {
            assert!(pair[1].1 - (pair[0].2 + 1) >= 20);
        }
        for pair in spans.windows(3) {
            assert!(pair[2].1 - (pair[0].2 + 1) >= 300);
        }
    }

    /// A card blends in, rests and blends out.
    #[test]
    fn cards_fade() {
        for (age, opacity) in [
            (0., 0.),
            (0.125, 0.5),
            (0.25, 1.),
            (7.5, 1.),
            (7.75, 0.5),
            (8., 0.),
        ] {
            assert_eq!(HintCard::opacity(age), opacity);
        }
        let mut camp = Camp::new();
        camp.hold("base:stone", 1);
        camp.wait(1.);
        camp.wait(1.);
        let world = camp.0.0.world_mut();
        let color = world.query_filtered::<&TextColor, With<HintText>>();
        let colors: Vec<_> = { color }.iter(world).map(|text| text.0).collect();
        assert_eq!(colors, [HintCard::TEXT.with_alpha(0.92); 2]);
    }

    /// The switch hides the card at once, and lessons outlive the world.
    #[test]
    fn hints_can_be_switched_off() {
        let folder = tempfile::tempdir().unwrap();
        let data = DataDir(folder.path().into());
        let path = data.settings();
        let mut camp = Camp::new();
        camp.0.0.world_mut().insert_resource(data);
        camp.hold("base:stone", 1);
        assert_eq!(camp.wait(1.), Some("hint.lay_blank"));
        camp.0.0.world_mut().resource_mut::<Settings>().hints = false;
        assert_eq!(camp.wait(1.), None);
        assert_eq!(camp.wait(Hints::REPEAT as f32), None);
        assert!(!path.exists());
        // A lesson counts even while the hints are off.
        camp.lay();
        camp.wait(1.);
        let saved = Settings::load(&path);
        assert!(!saved.hints && saved.learned.contains("hint.lay_blank"));

        let mut next = Camp::new();
        next.0.0.insert_resource(Settings {
            hints: true,
            ..saved
        });
        next.hold("base:stone", 1);
        assert_eq!(next.wait(1.), None);
        // The button in the settings brings it back.
        let world = next.0.0.world_mut();
        world.resource_mut::<Settings>().learned.clear();
        assert_eq!(next.wait(1.), Some("hint.lay_blank"));
    }

    /// A card waits behind an open screen, which hides it together with the HUD.
    #[test]
    fn cards_wait_behind_screens() {
        let mut camp = Camp(Harness::with_ui(Harness::stores()));
        camp.0.focus();
        let step = Duration::from_millis(250);
        let world = camp.0.0.world_mut();
        world.insert_resource(TimeUpdateStrategy::ManualDuration(step));
        camp.hold("base:stone", 1);
        // The first frame only starts the clock.
        for _ in 0..8 {
            camp.0.0.update();
        }
        assert_eq!(camp.card(), Some("hint.lay_blank"));
        camp.0.tap(KeyCode::KeyE);
        for _ in 0..60 {
            camp.0.0.update();
        }
        assert_eq!(camp.card(), Some("hint.lay_blank"));
        camp.0.tap(KeyCode::KeyE);
        camp.0.0.world_mut().resource_mut::<Paused>().0 = true;
        for _ in 0..60 {
            camp.0.0.update();
        }
        assert_eq!(camp.card(), Some("hint.lay_blank"));
        camp.0.0.world_mut().resource_mut::<Paused>().0 = false;
        for _ in 0..32 {
            camp.0.0.update();
        }
        assert_eq!(camp.card(), None);
    }

    /// No card touches the slots and bars beside it, in any window or language.
    #[test]
    fn cards_fit_beside_the_hotbar() {
        let mut camp = Camp(Harness::with_ui(Harness::stores()));
        // The longest label in the game stands above the bars.
        let world = camp.0.0.world_mut();
        let label = world
            .query_filtered::<&mut Text, With<SelectionText>>()
            .single_mut(world);
        label.unwrap().0 =
            "Raw Storage Vessel · Light it with a torch or a bow drill".into();
        let apart = |a: Rect, b: Rect| a.intersect(b).inflate(-0.02).is_empty();
        for (width, height, ui_scale) in [
            (880, 480, 1.),
            (1280, 720, 1.),
            (1920, 1080, 2.),
            (880, 480, 2.),
        ] {
            for language in ["zh_cn", "en_us"] {
                for hint in Hint::ALL {
                    let world = camp.0.0.world_mut();
                    let mut settings = world.resource_mut::<Settings>();
                    settings.ui_scale = ui_scale;
                    settings.language = language.into();
                    let hud = world
                        .query_filtered::<Entity, With<Hud>>()
                        .single(world)
                        .unwrap();
                    let old = world
                        .query_filtered::<Entity, With<HintCard>>()
                        .iter(world)
                        .next();
                    if let Some(old) = old {
                        world.despawn(old);
                    }
                    world.resource_scope(|world, font: Mut<'_, UiFont>| {
                        let texts = [
                            LocalizedText::from(hint.key),
                            LocalizedText::from("hint.handbook")
                                .with("key", "PageDown".into()),
                        ];
                        world.commands().entity(hud).with_children(|root| {
                            HintCard::spawn(root, texts, 10, &font);
                        });
                    });
                    world.flush();
                    camp.0.resize(width, height);
                    camp.0.0.update();
                    let scale = camp.0.0.world().resource::<UiScale>().0;
                    let context =
                        format!("{width}x{height} {scale} {language}");
                    let window = Vec2::new(width as f32, height as f32);
                    let world = camp.0.0.world_mut();
                    // The visible frame hugs the text inside the space beside the hotbar.
                    let frame = world
                        .query_filtered::<&Children, With<HintCard>>()
                        .single(world)
                        .unwrap()[0];
                    let (node, at) = world
                        .query::<(&ComputedNode, &UiGlobalTransform)>()
                        .get(world, frame)
                        .unwrap();
                    let card = Harness::rect(node, at);
                    let gap = window - card.max;
                    assert!(
                        gap.abs_diff_eq(Vec2::splat(16. * scale), 1.),
                        "{context} {}: {gap}",
                        hint.key
                    );
                    assert!(
                        card.width() <= HintCard::WIDTH * scale + 1.,
                        "{context}"
                    );
                    // Two lines at least, for the hint and the key of the handbook.
                    let lines = 2. * HintCard::LINE * scale;
                    assert!(card.height() >= lines, "{context}");
                    let world = camp.0.0.world_mut();
                    let mut bars = world.query_filtered::<
                        (&ComputedNode, &UiGlobalTransform),
                        Or<(With<Slot>, With<VitalBar>, With<SelectionPanel>)>,
                    >();
                    for (node, at) in bars.iter(world) {
                        let bar = Harness::rect(node, at);
                        assert!(apart(card, bar), "{context}: {bar:?}");
                    }
                }
            }
        }
    }
}
