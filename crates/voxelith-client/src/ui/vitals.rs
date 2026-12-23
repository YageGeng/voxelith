//! Presentation of the local player's authoritative survival state.
use std::time::Duration;

use bevy::prelude::*;
use voxelith_core::{GameMode, Vitals};
use voxelith_protocol::Hurt;

use super::{Slot, UiPlugin, palette};
use crate::{
    ClientInventory, ClientSet, ClientState, sky::SkyEye, vitals::LocalVitals,
};

impl UiPlugin {
    /// Register the tracks and flash here to keep their presentation components private.
    pub(super) fn register_vitals(&self, app: &mut App) {
        app.add_systems(OnEnter(ClientState::Playing), HurtFlash::spawn)
            .add_systems(
                Update,
                (
                    // The oxygen bar reads the current frame's immersion state.
                    VitalBar::update.after(SkyEye::update),
                    HurtFlash::update,
                )
                    .in_set(ClientSet::Present)
                    .run_if(in_state(ClientState::Playing)),
            );
    }
}

#[derive(Component, Clone, Copy)]
pub(crate) enum VitalBar {
    Health,
    Satiety,
    Air,
}

#[derive(Component)]
struct Fill;

impl VitalBar {
    // Keep the gap above the hotbar independent of slot size and window margins.
    pub(crate) const BOTTOM: f32 =
        crate::hud::Hud::HOTBAR_BOTTOM + Slot::SIZE + 8.;
    pub(crate) const HEIGHT: f32 = 30.;

    /// Anchor both track edges to the negotiated hotbar and mark each full health point.
    pub(crate) fn spawn(root: &mut ChildSpawnerCommands<'_>, count: u8) {
        let width = f32::from(count) * (Slot::SIZE + Slot::GAP) - Slot::GAP;
        root.spawn(Node {
            position_type: PositionType::Absolute,
            bottom: px(Self::BOTTOM),
            width: px(width),
            height: px(Self::HEIGHT),
            ..default()
        })
        .with_children(|tracks| {
            for (bar, color) in [
                (Self::Health, Color::srgb(0.94, 0.22, 0.22)),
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
                            Fill,
                            Node {
                                height: percent(100),
                                ..default()
                            },
                            BackgroundColor(color),
                        ));
                        // Draw ticks over the fill so fractional HP still reads continuously.
                        if matches!(bar, Self::Health) {
                            for point in (1u16..).take_while(|&p| {
                                f32::from(p) < Vitals::MAX_HEALTH
                            }) {
                                track.spawn((
                                    Node {
                                        position_type: PositionType::Absolute,
                                        left: percent(
                                            100. * f32::from(point)
                                                / Vitals::MAX_HEALTH,
                                        ),
                                        width: px(2),
                                        height: percent(100),
                                        ..default()
                                    },
                                    BackgroundColor(frame),
                                ));
                            }
                        }
                    });
            }
        });
    }

    /// Show air immediately on immersion and keep it visible through recovery.
    fn update(
        local: Res<'_, LocalVitals>,
        player: Res<'_, ClientInventory>,
        eye: Option<Res<'_, SkyEye>>,
        mut tracks: Query<'_, '_, (&Self, &Children, &mut Visibility)>,
        mut fills: Query<'_, '_, &mut Node, With<Fill>>,
    ) {
        for (bar, children, mut visibility) in &mut tracks {
            let fraction = local
                .meters
                .filter(|_| player.mode == GameMode::Survival)
                .and_then(|v| match bar {
                    Self::Health => Some(v.health / Vitals::MAX_HEALTH),
                    Self::Satiety => Some(v.satiety / Vitals::MAX_SATIETY),
                    Self::Air
                        if v.air < Vitals::MAX_AIR
                            || eye
                                .as_ref()
                                .is_some_and(|eye| eye.underwater) =>
                    {
                        Some(v.air / Vitals::MAX_AIR)
                    },
                    Self::Air => None,
                });
            if let Some(fraction) = fraction {
                visibility.set_if_neq(Visibility::Inherited);
                if let Some(child) = children.first()
                    && let Ok(mut fill) = fills.get_mut(*child)
                {
                    let width = percent(100. * fraction.clamp(0., 1.));
                    if fill.width != width {
                        fill.width = width;
                    }
                }
            } else {
                visibility.set_if_neq(Visibility::Hidden);
            }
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

    /// Check the actual tracks, including recovery above water and a live mode switch.
    #[test]
    fn vitals_bars_hidden_in_creative() {
        let mut session = Harness::new();
        let world = session.0.world_mut();
        let mut meters = Vitals::respawned();
        let owner = world
            .spawn((PlayerName("Player".into()), ReplicatedVitals(meters)))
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
        world.entity_mut(owner).insert(ReplicatedVitals(meters));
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
