//! The night as a sleeper sees it: a dark screen, and a word on whatever keeps them awake.
use bevy::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::smoothstep;
use voxelith_protocol::{BedNotice, Rise};

use crate::{
    ClientSet, ClientState, InventoryScreen, i18n::LocalizedText,
    session::SessionResources, ui::UiFont,
};

/// Follow what the server says about the own bed.
pub(crate) struct SleepPlugin;

impl Plugin for SleepPlugin {
    /// Listen before any input of the frame, so the click that got a player to bed stays one.
    fn build(&self, app: &mut App) {
        app.session_resource::<Bed>()
            .add_systems(OnEnter(ClientState::Playing), Darkness::spawn)
            .add_systems(
                Update,
                (
                    Bed::update.in_set(ClientSet::Mirror),
                    Darkness::update.in_set(ClientSet::Present),
                ),
            );
    }
}

/// Whether the player lies in bed, how dark it is there, and the last remark.
#[derive(Resource, TypedBuilder)]
#[builder(field_defaults(default))]
pub(crate) struct Bed {
    pub(crate) lying: bool,
    /// Seconds since the player lay down or got up.
    since: f32,
    /// How dark it was when the eyes began to open.
    from: f32,
    /// The night is over, so the eyes open slowly.
    rested: bool,
    /// A text key and the seconds for which it stays on the screen. Other parts of the game
    /// use the same line through [`Bed::remark`].
    notice: Option<(&'static str, f32)>,
}

impl Default for Bed {
    /// Begin each session wide awake.
    fn default() -> Self {
        Self::builder().build()
    }
}

impl Bed {
    /// The server lets the night pass after the same time.
    const FALL_ASLEEP: f32 = 2.;
    const WAKE_UP: f32 = 1.2;
    const GET_UP: f32 = 0.25;
    const NOTICE_SECONDS: f32 = 4.;

    /// Show another remark in the same place, such as why a pot stays empty.
    pub(crate) fn remark(&mut self, key: &'static str) {
        self.notice = Some((key, Self::NOTICE_SECONDS));
    }

    /// Name the text about the bed that is due right now.
    pub(crate) fn notice(&self) -> Option<&'static str> {
        self.notice.map(|(key, _)| key)
    }

    /// Tell how dark it is, from 0, wide awake, to 1, asleep.
    fn shade(&self) -> f32 {
        if self.lying {
            return smoothstep(self.since / Self::FALL_ASLEEP);
        }
        let seconds = if self.rested {
            Self::WAKE_UP
        } else {
            Self::GET_UP
        };
        self.from * (1. - self.since / seconds).max(0.).powi(2)
    }

    /// Take in the news, and close or open the eyes a little further.
    fn update(
        mut bed: ResMut<'_, Self>,
        time: Res<'_, Time>,
        screen: Res<'_, InventoryScreen>,
        mut news: MessageReader<'_, '_, BedNotice>,
        mut rises: MessageWriter<'_, Rise>,
    ) {
        let dt = time.delta_secs();
        // Most frames have nothing to do with a bed and must not report a change.
        let bed = bed.bypass_change_detection();
        bed.notice = bed
            .notice
            .map(|(key, left)| (key, left - dt))
            .filter(|&(_, left)| left > 0.);
        bed.since += dt;
        for news in news.read() {
            tracing::debug!("news from the bed: {news:?}");
            bed.from = bed.shade();
            bed.since = 0.;
            bed.rested = *news == BedNotice::Morning;
            bed.lying = *news == BedNotice::Lying;
            let key = match news {
                BedNotice::Lying | BedNotice::Risen | BedNotice::Morning => {
                    None
                },
                BedNotice::TooEarly => Some("bed.too_early"),
                BedNotice::Missing => Some("bed.missing"),
                BedNotice::Blocked => Some("bed.blocked"),
                BedNotice::Unreadable => Some("bed.unreadable"),
            };
            bed.notice = key.map(|key| (key, Self::NOTICE_SECONDS));
        }
        // Nobody can look into a bag in the dark, so opening one means to get up.
        if bed.lying
            && screen.is_changed()
            && *screen != InventoryScreen::Closed
        {
            rises.write(Rise);
        }
    }
}

/// The black sheet over the world and the HUD, below the death screen and the menus.
#[derive(Component)]
struct Darkness;

impl Darkness {
    const COLOR: Color = Color::srgb_u8(0x04, 0x06, 0x08);
    const TEXT: Color = Color::srgb_u8(0xD0, 0xC9, 0xB8);
    /// The words appear only once it is this dark.
    const WORDS_FROM: f32 = 0.6;

    /// Prepare the sheet once per world. Nothing on it reacts to the pointer.
    fn spawn(mut commands: Commands<'_, '_>, font: Res<'_, UiFont>) {
        commands.spawn((
            Self,
            // Keep this root scoped to its world, including the saving screen.
            DespawnOnExit(crate::AppState::Session),
            GlobalZIndex(4),
            Pickable::IGNORE,
            Node {
                display: Display::None,
                width: percent(100),
                height: percent(100),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(Self::COLOR.with_alpha(0.)),
            children![(
                LocalizedText::from("bed.asleep"),
                font.at(16.),
                // A little below the middle, where the crosshair was.
                Node {
                    margin: UiRect::top(percent(12)),
                    ..default()
                },
                Pickable::IGNORE,
            )],
        ));
    }

    /// Darken the sheet and its text together.
    fn update(
        bed: Res<'_, Bed>,
        sheet: Single<
            '_,
            '_,
            (&mut Node, &mut BackgroundColor, &Children),
            With<Self>,
        >,
        mut colors: Query<'_, '_, &mut TextColor>,
    ) {
        let (mut node, mut background, children) = sheet.into_inner();
        let shade = bed.shade();
        let display = if shade > 0. {
            Display::Flex
        } else {
            Display::None
        };
        // Keep layout clean for as long as nobody goes to bed.
        if node.display != display {
            node.display = display;
        }
        background.set_if_neq(Self::COLOR.with_alpha(shade).into());
        let words =
            smoothstep((shade - Self::WORDS_FROM) / (1. - Self::WORDS_FROM));
        let color = TextColor(Self::TEXT.with_alpha(words));
        for &child in children {
            if let Ok(mut text) = colors.get_mut(child) {
                text.set_if_neq(color);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{hud::SelectionText, tests::Harness};
    use std::time::Duration;

    impl Harness {
        /// Deliver one message from the server and let the given time pass.
        fn bed_news(&mut self, news: BedNotice, millis: u64) {
            self.0.world_mut().write_message(news);
            self.0.update();
            self.0.insert_resource(
                bevy::time::TimeUpdateStrategy::ManualDuration(
                    Duration::from_millis(50),
                ),
            );
            for _ in 0..millis / 50 {
                self.0.update();
            }
        }

        /// Read how dark the sheet is, or nothing while it is out of sight.
        fn darkness(&mut self) -> Option<f32> {
            let world = self.0.world_mut();
            let (node, color) = world
                .query_filtered::<(&Node, &BackgroundColor), With<Darkness>>()
                .single(world)
                .expect("one sheet");
            (node.display != Display::None).then(|| color.0.alpha())
        }
    }

    /// The screen is black after two seconds and clear again soon after the morning.
    #[test]
    fn the_screen_darkens_with_the_sleeper() {
        let mut session = Harness::new();
        session.0.update();
        assert_eq!(session.darkness(), None);
        session.bed_news(BedNotice::Lying, 1000);
        let half = session.darkness().unwrap();
        assert!((half - 0.5).abs() < 0.1, "{half}");
        session.bed_news(BedNotice::Lying, 2100);
        assert_eq!(session.darkness(), Some(1.));
        // The morning comes slowly, but whoever gets up sees again at once.
        session.bed_news(BedNotice::Morning, 600);
        let quarter = session.darkness().unwrap();
        assert!((quarter - 0.25).abs() < 0.1, "{quarter}");
        session.bed_news(BedNotice::Lying, 2100);
        session.bed_news(BedNotice::Risen, 300);
        assert_eq!(session.darkness(), None);
    }

    /// The bag cannot open over the dark, so its key asks the server to get up.
    #[test]
    fn opening_the_bag_gets_up() {
        let mut session = Harness::new();
        session.bed_news(BedNotice::Lying, 100);
        let world = session.0.world_mut();
        assert!(world.resource::<Messages<Rise>>().is_empty());
        *world.resource_mut::<InventoryScreen>() = InventoryScreen::Backpack;
        session.0.update();
        let world = session.0.world_mut();
        assert_eq!(world.resource_mut::<Messages<Rise>>().drain().count(), 1);
        session.0.update();
        assert!(session.0.world().resource::<Messages<Rise>>().is_empty());
    }

    /// The label says why nobody can sleep or return to the bed, for a few seconds.
    #[test]
    fn the_label_tells_the_reason() {
        for (news, expected) in [
            (BedNotice::TooEarly, "夜里才能睡"),
            (BedNotice::Missing, "床不在了，回到了出生点"),
            (BedNotice::Blocked, "床上没有落脚的地方，回到了出生点"),
            (BedNotice::Unreadable, "读不出床那里的存档，回到了出生点"),
        ] {
            let mut session = Harness::new();
            session.bed_news(news, 1000);
            let read = |session: &mut Harness| {
                let world = session.0.world_mut();
                let mut label =
                    world.query_filtered::<&Text, With<SelectionText>>();
                label.single(world).unwrap().0.clone()
            };
            assert_eq!(read(&mut session), expected);
            assert_eq!(session.darkness(), None);
            session.bed_news(BedNotice::Risen, 0);
            assert!(session.0.world().resource::<Bed>().notice().is_none());
        }
        let mut session = Harness::new();
        session.bed_news(BedNotice::TooEarly, 3900);
        assert!(session.0.world().resource::<Bed>().notice().is_some());
        session.bed_news(BedNotice::TooEarly, 4100);
        assert!(session.0.world().resource::<Bed>().notice().is_none());
    }
}
