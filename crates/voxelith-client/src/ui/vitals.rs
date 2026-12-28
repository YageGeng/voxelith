//! Presentation of the local player's authoritative survival state.
use std::time::Duration;

use bevy::prelude::*;
use voxelith_core::{GameMode, Vitals};
use voxelith_protocol::Hurt;

use super::{Slot, UiFont, UiPlugin, palette};
use crate::{
    ClientInventory, ClientSet, ClientState, sky::SkyEye, ui::Shown,
    vitals::LocalVitals,
};

impl UiPlugin {
    /// Register the tracks and flash here to keep their presentation components private.
    pub(super) fn register_vitals(app: &mut App) {
        app.add_systems(OnEnter(ClientState::Playing), HurtFlash::spawn)
            .add_systems(
                Update,
                (
                    // The oxygen bar reads the current frame's immersion state.
                    VitalBar::update.after(SkyEye::update),
                    HurtFlash::update,
                )
                    .in_set(ClientSet::Present),
            );
    }
}

#[derive(Component, Clone, Copy)]
pub(crate) enum VitalBar {
    Health,
    Satiety,
    Air,
}

/// The pieces of a track that move with its value.
#[derive(Component, Clone, Copy)]
enum Part {
    Fill,
    /// The health that good food adds to the usual one.
    Bonus,
    /// A mark at this much health.
    Tick(f32),
}

/// The health in numbers, as long as good food raises its limit. It remembers the health
/// and the limit that it shows.
#[derive(Component)]
struct Readout(Option<(f32, f32)>);

impl VitalBar {
    // Keep the gap above the hotbar independent of slot size and window margins.
    pub(crate) const BOTTOM: f32 =
        crate::hud::Hud::HOTBAR_BOTTOM + Slot::SIZE + 8.;
    pub(crate) const HEIGHT: f32 = 30.;

    /// Every well-fed group adds one more section.
    const TICK: f32 = Vitals::NUTRITION_HEALTH;
    const HEALTH: Color = Color::srgb(0.94, 0.22, 0.22);
    const BONUS: Color = Color::srgb(0.85, 0.36, 0.2);

    /// Anchor both track edges to the negotiated hotbar and divide the health into sections.
    pub(crate) fn spawn(
        root: &mut ChildSpawnerCommands<'_>,
        font: &UiFont,
        count: u8,
    ) {
        let width = Slot::span(count);
        root.spawn(Node {
            position_type: PositionType::Absolute,
            bottom: px(Self::BOTTOM),
            width: px(width),
            height: px(Self::HEIGHT),
            ..default()
        })
        .with_children(|tracks| {
            for (bar, color) in [
                (Self::Health, Self::HEALTH),
                (Self::Satiety, Color::srgb(1., 0.59, 0.12)),
                (Self::Air, Color::srgb(0.21, 0.67, 1.)),
            ] {
                let right = matches!(bar, Self::Satiety);
                let air = matches!(bar, Self::Air);
                let frame = palette::HUD.with_alpha(0.88);
                tracks
                    .spawn((
                        bar,
                        Visibility::Hidden,
                        Node {
                            position_type: PositionType::Absolute,
                            left: if right { Val::Auto } else { px(0) },
                            right: if right { px(0) } else { Val::Auto },
                            bottom: px(if air { 17 } else { 0 }),
                            width: px(width / 2. - 9.),
                            height: px(if air { 10 } else { 13 }),
                            border: UiRect::all(px(2)),
                            ..default()
                        },
                        BorderColor::all(frame),
                        BackgroundColor(frame),
                    ))
                    .with_children(|track| {
                        track.spawn((
                            Part::Fill,
                            Node {
                                height: percent(100),
                                ..default()
                            },
                            BackgroundColor(color),
                        ));
                        if !matches!(bar, Self::Health) {
                            return;
                        }
                        track.spawn((
                            Part::Bonus,
                            Node {
                                position_type: PositionType::Absolute,
                                height: percent(100),
                                border: UiRect::top(px(1)),
                                ..default()
                            },
                            BorderColor::all(palette::GOLD),
                            BackgroundColor(Self::BONUS),
                        ));
                        // Draw ticks over the fill so fractional HP still reads continuously.
                        let ticks = (1u8..)
                            .map(|tick| f32::from(tick) * Self::TICK)
                            .take_while(|&tick| tick < Vitals::MOST_HEALTH);
                        for tick in ticks {
                            // The end of the usual health stands out.
                            let end = tick - Vitals::BASE_HEALTH;
                            let thick = end.abs() < f32::EPSILON;
                            track.spawn((
                                Part::Tick(tick),
                                Node {
                                    position_type: PositionType::Absolute,
                                    width: px(if thick { 2 } else { 1 }),
                                    height: percent(100),
                                    ..default()
                                },
                                BackgroundColor(frame),
                            ));
                        }
                    });
            }
            tracks.spawn((
                Readout(None),
                Visibility::Hidden,
                Text::default(),
                font.at(11.),
                TextColor(palette::MUTED),
                // The usual distance would double such small letters.
                TextShadow {
                    offset: Vec2::ONE,
                    ..default()
                },
                Node {
                    position_type: PositionType::Absolute,
                    bottom: px(15),
                    ..default()
                },
            ));
        });
    }

    /// Show air immediately on immersion and keep it visible through recovery.
    fn update(
        local: Res<'_, LocalVitals>,
        player: Res<'_, ClientInventory>,
        eye: Res<'_, SkyEye>,
        mut tracks: Query<
            '_,
            '_,
            (&Self, &Children, &mut Visibility),
            Without<Readout>,
        >,
        mut parts: Query<'_, '_, (&Part, &mut Node)>,
        readout: Single<'_, '_, (&mut Readout, &mut Text, &mut Visibility)>,
    ) {
        let meters = local
            .meters
            .as_ref()
            .filter(|_| player.mode == GameMode::Survival);
        let breathless = |v: &Vitals| v.air < Vitals::MAX_AIR || eye.underwater;
        for (bar, children, mut visibility) in &mut tracks {
            let value = meters.as_ref().and_then(|v| match bar {
                Self::Health => Some((v.health, v.max_health())),
                Self::Satiety => Some((v.satiety, Vitals::MAX_SATIETY)),
                Self::Air => breathless(v).then_some((v.air, Vitals::MAX_AIR)),
            });
            visibility.set_if_neq(Visibility::shown(value.is_some()));
            let Some((value, max)) = value else { continue };
            let split = if matches!(bar, Self::Health) {
                Vitals::BASE_HEALTH
            } else {
                max
            };
            for &child in children {
                if let Ok((part, node)) = parts.get_mut(child) {
                    part.place(node, value, max, split);
                }
            }
        }
        // The oxygen needs the same place, and a usual limit needs no explanation.
        let shown = meters
            .filter(|v| v.max_health() > Vitals::BASE_HEALTH && !breathless(v));
        let (mut readout, mut text, mut visibility) = readout.into_inner();
        visibility.set_if_neq(Visibility::shown(shown.is_some()));
        let shown = shown.map(|v| (v.health, v.max_health()));
        if let Some((health, limit)) = shown
            && readout.0 != shown
        {
            readout.0 = shown;
            text.0 = format!("{health:.1} / {limit:.1}");
        }
    }
}

impl Part {
    /// Stretch or move this piece to the value of its track, whose usual part ends at
    /// `split`. An unchanged value schedules no layout.
    fn place(self, mut node: Mut<'_, Node>, value: f32, max: f32, split: f32) {
        let share = |part: f32| percent(100. * (part / max).clamp(0., 1.));
        let (left, width, shown) = match self {
            Self::Fill => (node.left, share(value.min(split)), true),
            Self::Bonus => (share(split), share(value - split), value > split),
            Self::Tick(at) => (share(at), node.width, at < max),
        };
        let display = Display::shown(shown);
        if (node.left, node.width, node.display) != (left, width, display) {
            (node.left, node.width, node.display) = (left, width, display);
        }
    }
}

/// Fade inward from the window edges without obscuring the reticle.
#[derive(Component)]
struct HurtFlash(Duration);

impl HurtFlash {
    const DURATION: Duration = Duration::from_millis(300);

    /// Keep the flash independent of HUD visibility while the inventory is open.
    fn spawn(mut commands: Commands<'_, '_>) {
        commands.spawn((
            Self(Duration::ZERO),
            // Keep this root scoped to its world, including the saving screen.
            DespawnOnExit(crate::AppState::Session),
            GlobalZIndex(10),
            // This full-screen effect must pass pointer events through to the inventory scrollbar.
            Pickable::IGNORE,
            Node {
                width: percent(100),
                height: percent(100),
                ..default()
            },
            BackgroundGradient::default(),
        ));
    }

    /// Restart the fade for every private hit notification, including a lethal hit.
    fn update(
        mut hits: MessageReader<'_, '_, Hurt>,
        time: Res<'_, Time<Real>>,
        flash: Single<'_, '_, (&mut Self, &mut BackgroundGradient)>,
    ) {
        let (mut flash, mut gradient) = flash.into_inner();
        if hits.read().last().is_some() {
            flash.0 = Self::DURATION;
        } else if !flash.0.is_zero() {
            // Use wall time so a stalled frame cannot prolong the damage cue.
            flash.0 = flash.0.saturating_sub(time.delta());
        } else {
            return;
        }
        if flash.0.is_zero() {
            gradient.0.clear();
            return;
        }
        let red = Color::srgba(
            1.,
            0.,
            0.,
            0.72 * flash.0.div_duration_f32(Self::DURATION),
        );
        *gradient = RadialGradient::new(
            UiPosition::CENTER,
            RadialGradientShape::Ellipse(percent(50), percent(50)),
            vec![
                ColorStop::percent(red.with_alpha(0.), 65.),
                ColorStop::percent(red, 105.),
            ],
        )
        .into();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Harness;
    use voxelith_protocol::{PlayerName, ReplicatedVitals};

    /// The private event starts a flash even without a change to replicated meters.
    #[test]
    fn hurt_flash_expires_after_three_tenths() {
        use bevy::time::TimeUpdateStrategy;
        let mut session = Harness::new();
        let world = session.0.world_mut();
        world.write_message(Hurt {
            cause: voxelith_core::DamageCause::Fall,
        });
        let mut flash =
            world.query_filtered::<&BackgroundGradient, With<HurtFlash>>();
        session.0.update();
        assert!(!flash.single(session.0.world()).unwrap().0.is_empty());
        for (ms, expired) in [(299, false), (1, true)] {
            session
                .0
                .insert_resource(TimeUpdateStrategy::ManualDuration(
                    Duration::from_millis(ms),
                ));
            session.0.update();
            assert_eq!(
                flash.single(session.0.world()).unwrap().0.is_empty(),
                expired
            );
        }
    }

    /// The bar keeps its width while good food puts more health into it.
    #[test]
    fn health_bar_follows_its_limit() {
        let mut session = Harness::new();
        let mut meters = Vitals::fresh();
        let owner = session.0.world_mut().spawn(PlayerName("Player".into()));
        let owner = owner.id();
        let mut parts =
            session.0.world_mut().query::<(&Part, &Node, &ChildOf)>();
        let mut bars = session.0.world_mut().query::<(Entity, &VitalBar)>();
        let mut readouts = session
            .0
            .world_mut()
            .query_filtered::<(&Text, &Visibility), With<Readout>>();
        for (fed, health, fill, bonus, ticks, numbers) in [
            (0, 7.5, 50., None, 5, None),
            (0, 15., 100., None, 5, None),
            (2, 20., 75., Some(25.), 7, Some("20.0 / 20.0")),
            (2, 17.5, 75., Some(12.5), 7, Some("17.5 / 20.0")),
            (2, 10., 50., None, 7, Some("10.0 / 20.0")),
            (5, 27.5, 54.545, Some(45.455), 10, Some("27.5 / 27.5")),
            // A part that is gone also goes from the bar.
            (0, 15., 100., None, 5, None),
        ] {
            meters.nutrition.0 = [0.; 5];
            meters.nutrition.0[..fed].fill(80.);
            meters.health = health;
            let world = session.0.world_mut();
            world
                .entity_mut(owner)
                .insert(ReplicatedVitals(meters.clone()));
            session.0.update();
            let world = session.0.world();
            let (bar, _) = bars
                .iter(world)
                .find(|(_, bar)| matches!(bar, VitalBar::Health))
                .unwrap();
            let mut shown = 0;
            for (part, node, parent) in parts.iter(world) {
                if parent.parent() != bar {
                    continue;
                }
                let Val::Percent(width) = node.width else {
                    shown += usize::from(node.display != Display::None);
                    continue;
                };
                let expected = match part {
                    Part::Fill => Some(fill),
                    Part::Bonus => bonus,
                    Part::Tick(_) => unreachable!("fixed width"),
                };
                assert_eq!(node.display != Display::None, expected.is_some());
                if let Some(expected) = expected {
                    assert!((width - expected).abs() < 0.01, "{width}");
                }
            }
            assert_eq!(shown, ticks, "{fed} {health}");
            let (text, visibility) = readouts.single(world).unwrap();
            let read = (*visibility != Visibility::Hidden).then_some(&*text.0);
            assert_eq!(read, numbers);
        }
        // Without a change nobody writes the numbers again.
        meters.nutrition.0.fill(80.);
        meters.health = 27.5;
        let world = session.0.world_mut();
        world
            .entity_mut(owner)
            .insert(ReplicatedVitals(meters.clone()));
        session.0.update();
        let mut texts = session
            .0
            .world_mut()
            .query_filtered::<&mut Text, With<Readout>>();
        let mut read = |session: &mut Harness, health: f32| {
            meters.health = health;
            let world = session.0.world_mut();
            texts.single_mut(world).unwrap().0 = "old".into();
            world
                .entity_mut(owner)
                .insert(ReplicatedVitals(meters.clone()));
            session.0.update();
            texts.single(session.0.world()).unwrap().0.clone()
        };
        assert_eq!(read(&mut session, 27.5), "old");
        assert_eq!(read(&mut session, 26.5), "26.5 / 27.5");
    }

    /// Check the actual tracks, including recovery above water and a live mode switch.
    #[test]
    fn vitals_bars_hidden_in_creative() {
        let mut session = Harness::new();
        let world = session.0.world_mut();
        let mut meters = Vitals::fresh().respawned();
        let owner = world
            .spawn((
                PlayerName("Player".into()),
                ReplicatedVitals(meters.clone()),
            ))
            .id();
        session.0.update();
        let world = session.0.world_mut();
        let mut bars = world.query_filtered::<&Visibility, With<VitalBar>>();
        assert_eq!(
            bars.iter(world)
                .filter(|v| **v != Visibility::Hidden)
                .count(),
            2
        );
        // The camera may cross the surface before the next server drain tick.
        world.init_resource::<SkyEye>();
        world.resource_mut::<SkyEye>().underwater = true;
        session.0.update();
        let world = session.0.world_mut();
        assert_eq!(
            bars.iter(world)
                .filter(|v| **v != Visibility::Hidden)
                .count(),
            3
        );
        world.resource_mut::<SkyEye>().underwater = false;
        meters.air -= 1.;
        world
            .entity_mut(owner)
            .insert(ReplicatedVitals(meters.clone()));
        session.0.update();
        let world = session.0.world_mut();
        assert_eq!(
            bars.iter(world)
                .filter(|v| **v != Visibility::Hidden)
                .count(),
            3
        );
        world.resource_mut::<ClientInventory>().mode = GameMode::Creative;
        session.0.update();
        assert!(
            bars.iter(session.0.world())
                .all(|v| *v == Visibility::Hidden)
        );
    }
}
