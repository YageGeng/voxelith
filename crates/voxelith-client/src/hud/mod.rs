//! Show what a player holds, aims at and needs to know during the game.
mod debug;
mod farm;
mod label;
mod notice;
pub(crate) mod selection;
mod traits;
mod warmth;
mod wear;

use bevy::{diagnostic::FrameTimeDiagnosticsPlugin, prelude::*};

use crate::{
    ClientInventory, ClientSet, ClientState,
    prospecting::ProspectPanel,
    session::SessionResources,
    ui::{Displayed, Shown, Slot, UiFont, VitalBar, palette},
    view::Perspective,
};
use debug::{DebugPanel, DebugText};
use farm::FarmPanel;
use label::Insight;
pub(crate) use notice::Notice;
use selection::SelectionPanel;
use traits::TraitPanel;
use warmth::Frost;
pub(crate) use warmth::WarmthPanel;
use wear::WearNotice;

pub struct HudPlugin;

impl Plugin for HudPlugin {
    /// Spawn the HUD once per session and display the updated chunk count.
    fn build(&self, app: &mut App) {
        app.session_resource::<Notice>()
            .session_resource::<Insight>()
            .add_plugins(FrameTimeDiagnosticsPlugin::default())
            .add_systems(OnEnter(ClientState::Playing), Hud::spawn)
            // Read the final drag preview after slot refresh and before this frame's layout.
            .add_systems(
                PostUpdate,
                HudOffhand::update.before(bevy::ui::UiSystems::Prepare),
            )
            .add_systems(
                Update,
                // Read the same clock and column snapshot as the sky.
                (
                    // Menu keystrokes cannot change the gameplay overlay.
                    DebugPanel::toggle.run_if(not(crate::Paused::is_paused)),
                    // Format only after F3 has made the panel visible this frame.
                    DebugText::update
                        .after(DebugPanel::toggle)
                        .run_if(DebugPanel::visible),
                    Insight::update,
                    SelectionPanel::update.after(Insight::update),
                    FarmPanel::update.after(Insight::update),
                    TraitPanel::update,
                    WearNotice::update,
                    ProspectPanel::update,
                    (WarmthPanel::update, WarmthPanel::place, Frost::update),
                    Crosshair::update,
                )
                    .in_set(ClientSet::Present),
            )
            .add_systems(
                Update,
                (Notice::fade, Notice::warn, Notice::mourn)
                    .chain()
                    .in_set(ClientSet::Mirror),
            );
    }
}

#[derive(Component)]
pub(crate) struct Hud;

/// Only the HUD copy collapses. The inventory always keeps its empty drop target.
#[derive(Component)]
struct HudOffhand;

type OffhandChanged = (With<HudOffhand>, Changed<Displayed>);

impl HudOffhand {
    /// Keep layout clean when only stack count, wear or freshness changes.
    fn update(
        mut cells: Query<'_, '_, (&Displayed, &mut Node), OffhandChanged>,
    ) {
        for (stack, mut node) in &mut cells {
            let display = Display::shown(stack.0.is_some());
            if node.display != display {
                node.display = display;
            }
        }
    }
}

/// The four bars must hide together in the front view.
#[derive(Component)]
struct Crosshair;

impl Crosshair {
    /// Hide only the reticle when the player faces the camera.
    fn update(
        perspective: Res<'_, Perspective>,
        mut bars: Query<'_, '_, &mut Visibility, With<Self>>,
    ) {
        if !perspective.is_changed() {
            return;
        }
        let visibility = Visibility::shown(*perspective != Perspective::Front);
        for mut bar in &mut bars {
            bar.set_if_neq(visibility);
        }
    }
}

impl Hud {
    // Share the hotbar anchor with the survival tracks above it.
    pub(crate) const HOTBAR_BOTTOM: f32 = 16.;
    // Leave one full cell between the off-hand and the centered hotbar, including the use ring.
    pub(crate) const OFFHAND_LEFT: f32 = -2. * Slot::PITCH;

    /// Center the reticle independently of the sizes of both text panels.
    fn spawn(
        mut commands: Commands<'_, '_>,
        font: Res<'_, UiFont>,
        player: Res<'_, ClientInventory>,
        mut images: ResMut<'_, Assets<Image>>,
    ) {
        // Bind each frame to its negotiated inventory index, including digit zero.
        let count = player.inventory.hotbar.len() as u8;
        commands
            .spawn((
                Self,
                // Keep this root scoped to its world, including the saving screen.
                DespawnOnExit(crate::AppState::Session),
                Node {
                    width: percent(100),
                    height: percent(100),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    ..default()
                },
                children![DebugPanel::bundle(&font)],
            ))
            .with_children(|root| {
                root.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        // Keep the transient lines above the oxygen track.
                        bottom: px(VitalBar::BOTTOM + VitalBar::HEIGHT + 6.),
                        flex_direction: FlexDirection::Column,
                        align_items: AlignItems::Center,
                        row_gap: px(4),
                        ..default()
                    },
                    children![
                        WearNotice::bundle(&font),
                        SelectionPanel::bundle(&font, count),
                    ],
                ))
                .with_children(|column| {
                    FarmPanel::spawn(column, &font, &mut images);
                    TraitPanel::spawn(column, &font, &mut images);
                });
                VitalBar::spawn(root, &font, count);
                WarmthPanel::spawn(root, &font, &mut images, count);
                root.spawn(Frost::bundle(&mut images));
                root.spawn(ProspectPanel::bundle(&font));
                root.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        bottom: px(Self::HOTBAR_BOTTOM),
                        column_gap: px(Slot::GAP),
                        ..default()
                    },
                    BackgroundColor(palette::HUD.with_alpha(0.65)),
                ))
                .with_children(|bar| {
                    // HUD slots share the inventory layout but never opt into hit testing.
                    for index in 0..count {
                        Slot::Cell(voxelith_core::SlotRef::Hotbar(index))
                            .spawn(bar);
                    }
                    // Absolute placement leaves the ten hotbar cells and survival tracks centered.
                    Slot::Cell(voxelith_core::SlotRef::Offhand)
                        .spawn(bar)
                        .insert(HudOffhand)
                        .entry::<Node>()
                        .and_modify(|mut node| {
                            node.position_type = PositionType::Absolute;
                            node.left = px(Self::OFFHAND_LEFT);
                            node.display = Display::None;
                        });
                    // Keep the progress ring independent of slot icon rebuilds.
                    crate::interaction::UseProgress::spawn(bar);
                });
                // Use pixel-aligned bars instead of relying on a font's plus sign metrics.
                for (width, height, color) in [
                    (20, 4, Color::BLACK),
                    (4, 20, Color::BLACK),
                    (18, 2, Color::WHITE),
                    (2, 18, Color::WHITE),
                ] {
                    root.spawn((
                        // Hide the complete reticle without affecting any other HUD elements.
                        Crosshair,
                        Visibility::Inherited,
                        Node {
                            position_type: PositionType::Absolute,
                            width: px(width),
                            height: px(height),
                            ..default()
                        },
                        BackgroundColor(color),
                    ));
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ClientContent, tests::Harness};
    use bevy::ui::RelativeCursorPosition;
    use voxelith_core::{ItemStack, SlotRef};

    /// The four bars disappear only when the camera faces the player.
    #[test]
    fn front_view_hides_the_crosshair() {
        let Harness(mut app, _peer) = Harness::new();
        for view in [Perspective::Back, Perspective::Front, Perspective::First]
        {
            app.insert_resource(view);
            app.update();
            let world = app.world_mut();
            let mut bars =
                world.query_filtered::<&Visibility, With<Crosshair>>();
            assert_eq!(bars.iter(world).count(), 4);
            assert!(
                bars.iter(world).all(|v| (*v == Visibility::Hidden)
                    == (view == Perspective::Front))
            );
        }
    }

    /// Check layout and decorations on the real HUD, separately from the interactive slot.
    #[test]
    fn hud_shows_the_offhand_only_when_filled() {
        let (mut session, _, _) = Harness::with_catalog();
        session.tap(KeyCode::KeyE);
        let world = session.0.world_mut();
        let mut slots = world.query_filtered::<(
            &Slot,
            Ref<'_, Node>,
            &ComputedNode,
            &UiGlobalTransform,
            Option<&Children>,
        ), Without<RelativeCursorPosition>>();
        let food = session.stack("base:bolete", 6);
        let mut tool = session.stack("base:stone-pickaxe", 1).unwrap();
        tool.durability = Some(25);
        let mut first = None;
        let mut previous = None;
        for stack in [None, food, Some(tool), Some(tool), None, None] {
            session.player().inventory.offhand = stack;
            session.0.update();
            let world = session.0.world();
            let mut slot = |cell| {
                slots
                    .iter(world)
                    .find(|(source, ..)| **source == Slot::Cell(cell))
                    .unwrap()
            };
            let (_, _, main, hotbar, _) = slot(SlotRef::Hotbar(0));
            assert_eq!(
                *first.get_or_insert(hotbar.translation),
                hotbar.translation
            );
            let (_, node, hand, at, children) = slot(SlotRef::Offhand);
            // Even a different stack must not invalidate layout while the cell stays filled.
            if let Some((filled, tick)) = previous
                && filled == stack.is_some()
            {
                assert_eq!(node.last_changed(), tick);
            }
            previous = Some((stack.is_some(), node.last_changed()));
            if stack.is_none() {
                assert_eq!(hand.size(), Vec2::ZERO);
                assert!(children.is_none());
                continue;
            }
            assert_eq!(hand.size(), main.size());
            let delta = hotbar.translation - at.translation;
            assert!(delta.x > hand.size().x + Slot::GAP && delta.y.abs() < 1.);
            let children = children.unwrap();
            assert!(
                children
                    .iter()
                    .any(|child| world.get::<ImageNode>(child).is_some())
            );
            let label =
                children.iter().find_map(|child| world.get::<Text>(child));
            let fill = children
                .iter()
                .find_map(|child| world.get::<Children>(child))
                .unwrap()[0];
            let width = world.get::<Node>(fill).unwrap().width;
            if stack == food {
                assert_eq!(label.unwrap().0, "6");
                assert_eq!(width, percent(100));
            } else {
                assert!(label.is_none());
                assert_eq!(width, percent(25));
            }
        }
    }

    /// Inspect the real HUD children so counts, images, selection and wear all reach Bevy UI.
    #[test]
    fn hotbar_shows_count_and_durability() {
        let mut session = Harness::bundled(None);
        session.0.update();
        let world = session.0.world_mut();
        let items = &world.resource::<ClientContent>().0.items;
        let stone = items.id("base:stone").unwrap();
        let pick = items.id("base:stone-pickaxe").unwrap();
        let mut player = world.resource_mut::<ClientInventory>();
        player.inventory.hotbar[0] =
            Some(ItemStack::builder().item(stone).count(17).build());
        player.inventory.hotbar[1] = Some(
            ItemStack::builder()
                .item(pick)
                .count(1)
                .durability(Some(25))
                .build(),
        );
        session.0.update();
        let world = session.0.world_mut();
        let mut bar = world.query_filtered::<(&Slot, &Node, &BorderColor, Option<&Children>), Without<RelativeCursorPosition>>();
        let mut count = 0;
        for (source, node, border, children) in bar.iter(world) {
            let Slot::Cell(SlotRef::Hotbar(i)) = *source else {
                continue;
            };
            count += 1;
            assert_eq!((node.width, node.height), (px(40), px(40)));
            assert_eq!(*border == BorderColor::all(palette::GOLD), i == 0);
            if i >= 2 {
                assert!(children.is_none());
                continue;
            }
            let children = children.unwrap();
            assert!(
                children
                    .iter()
                    .any(|child| world.get::<ImageNode>(child).is_some())
            );
            let label =
                children.iter().find_map(|child| world.get::<Text>(child));
            if i == 0 {
                assert_eq!(label.unwrap().0, "17");
            } else {
                assert!(label.is_none());
                let fill = children
                    .iter()
                    .find_map(|child| world.get::<Children>(child))
                    .unwrap()
                    .iter()
                    .next()
                    .unwrap();
                assert_eq!(world.get::<Node>(fill).unwrap().width, percent(25));
            }
        }
        assert_eq!(count, 10);
    }
}
