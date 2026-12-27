//! Warn of the cold beside the survival tracks, and frame the view with frost.
use std::f32::consts::TAU;

use bevy::{prelude::*, window::PrimaryWindow};
use voxelith_core::{GameMode, Vitals};

use crate::{
    ClientInventory,
    i18n::Locale,
    ui::{Embedded, Slot, UiFont, VitalBar, palette},
    vitals::LocalVitals,
};

/// The pictures and numbers about the cold, which only show up while they matter.
#[derive(Component)]
pub(crate) struct WarmthPanel {
    /// A thermometer, an hourglass and a crystal of ice.
    icons: [Handle<Image>; 3],
    shown: Option<WarmthLine>,
}

/// The pieces of the panel that come and go.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub(super) enum WarmthPart {
    Icon,
    Felt,
    /// The time that is left, or that there is none.
    Limit,
    /// The dot between the cold and the water.
    Dot,
    Drop,
    Wetness,
    Illness,
    /// The time until the body has got over what it ate.
    Sick,
}

/// How the cold gets at the player.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cold {
    Chilly,
    /// The minutes until it does harm.
    Chilled(u32),
    Frozen,
}

/// Everything that the panel says, in the numbers that it shows.
#[derive(Clone, Copy, Debug, PartialEq)]
struct WarmthLine {
    cold: Option<(Cold, f32)>,
    wetness: Option<u32>,
    /// The minutes that an illness still lasts.
    sick: Option<u32>,
}

impl WarmthLine {
    /// Pick what matters now. A warm and dry player reads nothing.
    #[expect(
        clippy::cast_sign_loss,
        reason = "the wetness and both times left are never negative"
    )]
    fn new(vitals: &Vitals) -> Option<Self> {
        // Whoever is wet wants to know what that does.
        let felt = vitals
            .felt
            .filter(|&felt| felt < WarmthPanel::CHILLY || vitals.wetness > 0.);
        let cold = felt.map(|felt| {
            let left = Vitals::CHILL_GRACE_HOURS - vitals.chill_hours;
            let cold = if vitals.is_frozen() {
                Cold::Frozen
            } else if felt < 0. {
                Cold::Chilled((left * 60.).round() as u32)
            } else {
                Cold::Chilly
            };
            (cold, felt)
        });
        let wetness = (vitals.wetness > 0.)
            .then_some((vitals.wetness * 100.).round() as u32);
        // The server has rounded up to whole minutes already.
        let sick = (vitals.sick_hours > 0.)
            .then_some((vitals.sick_hours * 60.).round() as u32);
        (cold.is_some() || wetness.is_some() || sick.is_some()).then_some(
            Self {
                cold,
                wetness,
                sick,
            },
        )
    }
}

/// Frost that grows in from the edges of the view while the cold does harm.
#[derive(Component)]
pub(super) struct Frost;

impl Frost {
    /// Seconds from one breath to the next.
    const BREATH: f32 = 3.;

    /// Lay it below everything else of the HUD.
    pub(super) fn bundle(images: &mut Assets<Image>) -> impl Bundle + use<> {
        let image = include_bytes!("../../../../assets/ui/frost.png");
        (
            Self,
            Visibility::Hidden,
            ZIndex(-1),
            ImageNode::new(Embedded(image).load(images))
                .with_mode(NodeImageMode::Stretch),
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                height: percent(100),
                ..default()
            },
        )
    }

    /// Breathe slowly for as long as the cold does harm.
    pub(super) fn update(
        time: Res<'_, Time>,
        local: Res<'_, LocalVitals>,
        player: Res<'_, ClientInventory>,
        frost: Single<'_, '_, (&mut ImageNode, &mut Visibility), With<Self>>,
    ) {
        let (mut image, mut visibility) = frost.into_inner();
        let frozen = WarmthPanel::vitals(&local, &player)
            .is_some_and(|vitals| vitals.is_frozen());
        visibility.set_if_neq(if frozen {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
        if frozen {
            let breath = (time.elapsed_secs() * TAU / Self::BREATH).sin();
            image.color = Color::WHITE.with_alpha(0.85 + 0.07 * breath);
        }
    }
}

/// One part with everything that a state of the body can change about it.
type PartItem = (
    &'static WarmthPart,
    &'static mut Node,
    Option<&'static mut ImageNode>,
    Option<(&'static mut Text, &'static mut TextColor)>,
);

impl WarmthPanel {
    /// Below this many degrees the player had better do something.
    pub(crate) const CHILLY: f32 = 5.;
    pub(crate) const FROST: Color = Color::srgb(0.573, 0.816, 0.965);
    /// The color of the time that is left.
    pub(crate) const CHILL: Color = Color::srgb(0.878, 0.745, 0.486);
    const SICK: Color = Color::srgb(0.698, 0.82, 0.451);
    const WET: Color = Color::srgb(0.588, 0.784, 0.91);
    const FROZEN: Color = Color::srgb(0.847, 0.941, 1.);
    const HEIGHT: f32 = 28.;
    const GAP: f32 = 10.;
    /// The room that the widest line needs beside the tracks.
    const WIDTH: f32 = 190.;

    /// Read the vitals of a player who can freeze.
    fn vitals(local: &LocalVitals, player: &ClientInventory) -> Option<Vitals> {
        let survival = player.mode == GameMode::Survival;
        local.meters.filter(|it| survival && it.dead.is_none())
    }

    /// Put the panel to the left of the survival tracks.
    pub(super) fn spawn(
        root: &mut ChildSpawnerCommands<'_>,
        font: &UiFont,
        images: &mut Assets<Image>,
        count: u8,
    ) {
        let [cold, chill, frozen, wet, sick] = [
            &include_bytes!("../../../../assets/ui/warmth_cold.png")[..],
            include_bytes!("../../../../assets/ui/warmth_chill.png"),
            include_bytes!("../../../../assets/ui/warmth_frozen.png"),
            include_bytes!("../../../../assets/ui/warmth_wet.png"),
            include_bytes!("../../../../assets/ui/warmth_sick.png"),
        ]
        .map(|bytes| Embedded(bytes).load(images));
        let ill = ImageNode::new(sick);
        let icon = |part, image: &Handle<Image>| {
            (
                part,
                ImageNode::new(image.clone()),
                Node {
                    width: px(16),
                    height: px(16),
                    flex_shrink: 0.,
                    ..default()
                },
            )
        };
        let text = |part, color| {
            (
                part,
                Text::default(),
                TextLayout::no_wrap(),
                font.at(15.),
                TextColor(color),
                Node::default(),
            )
        };
        let mut dot = text(WarmthPart::Dot, palette::MUTED);
        dot.1 = Text::new("·");
        root.spawn(Node {
            position_type: PositionType::Absolute,
            bottom: px(VitalBar::BOTTOM),
            width: px(Slot::span(count)),
            ..default()
        })
        .with_child((
            Self {
                icons: [cold.clone(), chill, frozen],
                shown: None,
            },
            Node {
                display: Display::None,
                position_type: PositionType::Absolute,
                bottom: px(0),
                height: px(Self::HEIGHT),
                padding: UiRect::axes(px(9), px(5)),
                border: UiRect::all(px(1)),
                align_items: AlignItems::Center,
                column_gap: px(6),
                ..default()
            },
            BackgroundColor(palette::HUD.with_alpha(0.84)),
            BorderColor::all(Color::NONE),
            children![
                icon(WarmthPart::Icon, &cold),
                text(WarmthPart::Felt, palette::TEXT),
                text(WarmthPart::Limit, Self::CHILL),
                dot,
                icon(WarmthPart::Drop, &wet),
                text(WarmthPart::Wetness, Self::WET),
                (
                    WarmthPart::Illness,
                    ill,
                    Node {
                        width: px(16),
                        height: px(16),
                        flex_shrink: 0.,
                        ..default()
                    },
                ),
                text(WarmthPart::Sick, Self::SICK),
            ],
        ));
    }

    /// Keep the panel beside the tracks, or above them where the window is too narrow.
    pub(super) fn place(
        window: Single<'_, '_, &Window, With<PrimaryWindow>>,
        scale: Res<'_, UiScale>,
        player: Res<'_, ClientInventory>,
        mut panel: Single<'_, '_, &mut Node, With<Self>>,
    ) {
        let tracks = Slot::span(player.inventory.hotbar.len() as u8);
        let room = (window.width() / scale.0 - tracks) / 2.;
        let (right, left, bottom) = if room < Self::WIDTH + Self::GAP {
            (Val::Auto, px(0), px(VitalBar::HEIGHT + 6.))
        } else {
            (px(tracks + Self::GAP), Val::Auto, px(0))
        };
        if panel.right != right {
            (panel.right, panel.left, panel.bottom) = (right, left, bottom);
        }
    }

    /// Follow the vitals, and write only what has changed.
    pub(super) fn update(
        local: Res<'_, LocalVitals>,
        player: Res<'_, ClientInventory>,
        locale: Locale<'_>,
        panel: Single<
            '_,
            '_,
            (&mut Self, &mut Node, &mut BorderColor),
            Without<WarmthPart>,
        >,
        mut parts: Query<'_, '_, PartItem>,
    ) {
        let (mut panel, mut frame, mut border) = panel.into_inner();
        let vitals = Self::vitals(&local, &player);
        let line = vitals.as_ref().and_then(WarmthLine::new);
        if panel.shown == line && !locale.is_changed() {
            return;
        }
        panel.shown = line;
        let shown = |shown| if shown { Display::Flex } else { Display::None };
        frame.display = shown(line.is_some());
        let Some(line) = line else { return };
        let frozen = matches!(line.cold, Some((Cold::Frozen, _)));
        *border =
            BorderColor::all(if frozen { Self::FROST } else { Color::NONE });
        let limit = match line.cold {
            Some((Cold::Chilled(left), _)) => {
                format!("· {}:{:02}", left / 60, left % 60)
            },
            Some((Cold::Frozen, _)) => {
                format!("· {}", locale.text("warmth.frozen"))
            },
            _ => String::new(),
        };
        for (part, mut node, image, text) in &mut parts {
            node.display = shown(match part {
                WarmthPart::Icon | WarmthPart::Felt => line.cold.is_some(),
                WarmthPart::Limit => !limit.is_empty(),
                WarmthPart::Dot => {
                    line.cold.is_some() && line.wetness.is_some()
                },
                WarmthPart::Drop | WarmthPart::Wetness => {
                    line.wetness.is_some()
                },
                WarmthPart::Illness | WarmthPart::Sick => line.sick.is_some(),
            });
            if let (WarmthPart::Icon, Some(mut image), Some((cold, _))) =
                (part, image, line.cold)
            {
                let [chilly, chilled, ice] = &panel.icons;
                image.image = match cold {
                    Cold::Chilly => chilly,
                    Cold::Chilled(_) => chilled,
                    Cold::Frozen => ice,
                }
                .clone();
            }
            let Some((mut text, mut color)) = text else {
                continue;
            };
            let tone = |calm| if frozen { Self::FROZEN } else { calm };
            match part {
                WarmthPart::Felt => {
                    if let Some((_, felt)) = line.cold {
                        text.0 = format!("{felt:.0} °C");
                    }
                    color.0 = tone(palette::TEXT);
                },
                WarmthPart::Limit => {
                    text.0.clone_from(&limit);
                    color.0 = tone(Self::CHILL);
                },
                WarmthPart::Wetness => {
                    if let Some(wetness) = line.wetness {
                        text.0 = format!("{wetness}%");
                    }
                },
                WarmthPart::Sick => {
                    if let Some(left) = line.sick {
                        text.0 = format!(
                            "{} · {}:{:02}",
                            locale.text("warmth.sick"),
                            left / 60,
                            left % 60
                        );
                    }
                },
                _ => {},
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Harness;

    /// The panel stays away while all is well, and names every way to be cold.
    #[test]
    fn the_cold_shows_when_it_matters() {
        let mut session = Harness::bundled(None);
        session.0.update();
        let mut vitals = Vitals::fresh();
        for (felt, hours, wetness, language, expected) in [
            (Some(12.), 0., 0., "zh_cn", None),
            // Nobody knows before the first look around.
            (None, 0., 0., "zh_cn", None),
            (Some(2.), 0., 0., "zh_cn", Some("2 °C")),
            (Some(12.), 0., 0.65, "zh_cn", Some("12 °C · 65%")),
            (Some(2.), 0., 0.65, "zh_cn", Some("2 °C · 65%")),
            (Some(-1.), 0., 0., "zh_cn", Some("-1 °C · 3:00")),
            (Some(-6.), 0.75, 0., "zh_cn", Some("-6 °C · 2:15")),
            (Some(-6.), 3., 0.1, "zh_cn", Some("-6 °C · 冻伤 · 10%")),
            (Some(-11.), 3.25, 0., "zh_cn", Some("-11 °C · 冻伤")),
            (Some(-11.), 3.25, 0., "en_us", Some("-11 °C · Freezing")),
        ] {
            vitals.felt = felt;
            vitals.chill_hours = hours;
            vitals.wetness = wetness;
            let world = session.0.world_mut();
            world.resource_mut::<crate::Settings>().language = language.into();
            world.resource_mut::<LocalVitals>().meters = Some(vitals);
            session.0.update();
            let world = session.0.world_mut();
            let mut panel = world.query_filtered::<&Node, With<WarmthPanel>>();
            let open = panel.single(world).unwrap().display != Display::None;
            let mut parts = world.query::<(&WarmthPart, &Node, &Text)>();
            let words: Vec<_> = parts
                .iter(world)
                .filter(|(_, node, _)| node.display != Display::None)
                .map(|(_, _, text)| text.0.as_str())
                .collect();
            assert_eq!(open.then(|| words.join(" ")).as_deref(), expected);
            let mut frost = world.query_filtered::<&Visibility, With<Frost>>();
            let frosty = *frost.single(world).unwrap() != Visibility::Hidden;
            assert_eq!(frosty, hours >= Vitals::CHILL_GRACE_HOURS);
        }
        // Poison tells how long it lasts, up to the last minute.
        for (hours, language, expected) in [
            (1.5, "zh_cn", "中毒 · 1:30"),
            (1. / 60., "en_us", "Poisoned · 0:01"),
            // The quotient of whole minutes is not always exact.
            (31. / 60., "en_us", "Poisoned · 0:31"),
            (62. / 60., "en_us", "Poisoned · 1:02"),
        ] {
            let world = session.0.world_mut();
            world.resource_mut::<crate::Settings>().language = language.into();
            let mut vitals = Vitals::fresh();
            vitals.sick_hours = hours;
            world.resource_mut::<LocalVitals>().meters = Some(vitals);
            session.0.update();
            let world = session.0.world_mut();
            let mut parts = world.query::<(&WarmthPart, &Node, &Text)>();
            let words: Vec<_> = parts
                .iter(world)
                .filter(|(_, node, _)| node.display != Display::None)
                .map(|(_, _, text)| text.0.as_str())
                .collect();
            assert_eq!(words, [expected]);
        }
        // Nobody freezes in the creative mode.
        session.player().mode = GameMode::Creative;
        session.0.update();
        let world = session.0.world_mut();
        let mut panel = world.query_filtered::<&Node, With<WarmthPanel>>();
        assert_eq!(panel.single(world).unwrap().display, Display::None);
    }
}
