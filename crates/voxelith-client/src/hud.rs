use bevy::{
    diagnostic::{DiagnosticsStore, FrameTimeDiagnosticsPlugin},
    input::mouse::AccumulatedMouseScroll,
    prelude::*,
};
use voxelith_core::{BlockId, BlockRegistry};

use crate::{
    boot::{ClientState, Registry},
    chunks::ClientChunks,
    player::Motion,
};

pub struct HudPlugin;

impl Plugin for HudPlugin {
    /// Spawn the HUD once per session and display the updated chunk count.
    fn build(&self, app: &mut App) {
        app.add_plugins(FrameTimeDiagnosticsPlugin::default())
            .add_systems(OnEnter(ClientState::Playing), Hud::spawn)
            .add_systems(
                Update,
                (Hotbar::select, DebugText::update)
                    .after(ClientChunks::apply_messages)
                    .run_if(in_state(ClientState::Playing)),
            );
    }
}

#[derive(Component)]
struct Hud;

#[derive(Component)]
struct DebugText;

#[derive(Component)]
pub struct SelectionText;

/// Keep the actual negotiated IDs so selection never reconstructs them.
#[derive(Resource, Default)]
pub struct Hotbar {
    index: usize,
    blocks: Vec<BlockId>,
}

impl From<&BlockRegistry> for Hotbar {
    /// Limit the negotiated non-air list to the available digit keys.
    fn from(registry: &BlockRegistry) -> Self {
        let blocks = registry
            .iter()
            .map(|(id, _)| id)
            .filter(|&id| id != BlockId::AIR)
            .take(Self::KEYS.len())
            .collect();
        Self { index: 0, blocks }
    }
}

impl Hotbar {
    const KEYS: [KeyCode; 9] = [
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
        KeyCode::Digit5,
        KeyCode::Digit6,
        KeyCode::Digit7,
        KeyCode::Digit8,
        KeyCode::Digit9,
    ];

    /// Leave placement disabled for a registry containing only air.
    pub fn selected(&self) -> Option<BlockId> {
        self.blocks.get(self.index).copied()
    }

    /// Cycle within the available slots and refresh the label on selection.
    pub fn select(
        keys: Res<'_, ButtonInput<KeyCode>>,
        scroll: Res<'_, AccumulatedMouseScroll>,
        registry: Res<'_, Registry>,
        mut bar: ResMut<'_, Self>,
        mut text: Single<'_, '_, &mut Text, With<SelectionText>>,
    ) {
        let count = bar.blocks.len();
        if count == 0 {
            return;
        }
        if let Some(index) = Self::KEYS
            .iter()
            .take(count)
            .position(|&key| keys.just_pressed(key))
        {
            bar.index = index;
        } else if scroll.delta.y > 0. {
            bar.index = (bar.index + count - 1) % count;
        } else if scroll.delta.y < 0. {
            bar.index = (bar.index + 1) % count;
        }
        if bar.is_changed()
            && let Some(def) = bar.selected().and_then(|id| registry.0.def(id))
        {
            text.0 = format!("[{}]  {}", bar.index + 1, def.code);
        }
    }
}

impl Hud {
    /// Center the reticle independently of the sizes of both text panels.
    fn spawn(mut commands: Commands<'_, '_>) {
        commands
            .spawn((
                Self,
                Node {
                    width: percent(100),
                    height: percent(100),
                    align_items: AlignItems::Center,
                    justify_content: JustifyContent::Center,
                    ..default()
                },
                children![
                    (
                        Node {
                            position_type: PositionType::Absolute,
                            left: px(14),
                            top: px(14),
                            padding: UiRect::axes(px(12), px(8)),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.02, 0.04, 0.06, 0.68)),
                        children![(
                            DebugText,
                            Text::default(),
                            TextFont::from_font_size(16.)
                        )]
                    ),
                    (
                        Node {
                            position_type: PositionType::Absolute,
                            bottom: px(24),
                            padding: UiRect::axes(px(16), px(9)),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.02, 0.04, 0.06, 0.8)),
                        children![(
                            SelectionText,
                            Text::default(),
                            TextFont::from_font_size(20.)
                        )]
                    ),
                ],
            ))
            .with_children(|root| {
                // Use pixel-aligned bars instead of relying on a font's plus sign metrics.
                for (width, height, color) in [
                    (20, 4, Color::BLACK),
                    (4, 20, Color::BLACK),
                    (18, 2, Color::WHITE),
                    (2, 18, Color::WHITE),
                ] {
                    root.spawn((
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

impl DebugText {
    /// Show the smoothed frame rate and the same feet position used for physics.
    pub fn update(
        motion: Res<'_, Motion>,
        chunks: Res<'_, ClientChunks>,
        diagnostics: Res<'_, DiagnosticsStore>,
        mut text: Single<'_, '_, &mut Text, With<Self>>,
    ) {
        let fps = diagnostics
            .get(&FrameTimeDiagnosticsPlugin::FPS)
            .and_then(|d| d.smoothed())
            .unwrap_or_default();
        let Vec3 { x, y, z } = motion.pose.position;
        let chunk = motion.chunk().0;
        let loaded = chunks.0.len();
        let label = format!(
            "FPS    {fps:.0}\nXYZ    {x:.2}  {y:.2}  {z:.2}\nChunk  {}  {}  {}\nLoaded {loaded}",
            chunk.x, chunk.y, chunk.z
        );
        if text.0 != label {
            text.0 = label;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use voxelith_core::BlockRegistry;

    /// Slots follow server IDs and scrolling wraps even on a short registry.
    #[test]
    fn hotbar_uses_server_order_and_wraps() {
        let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
        let registry = BlockRegistry::load(root)
            .unwrap()
            .reordered(&[
                "core:air".into(),
                "base:stone".into(),
                "base:bricks".into(),
            ])
            .unwrap();
        let mut app = App::new();
        app.insert_resource(Hotbar::from(&registry))
            .insert_resource(Registry(registry))
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<AccumulatedMouseScroll>()
            .add_systems(Startup, Hud::spawn)
            .add_systems(Update, Hotbar::select);
        app.update();
        let world = app.world_mut();
        let mut label = world.query_filtered::<&Text, With<SelectionText>>();
        assert_eq!(label.single(world).unwrap().0, "[1]  base:stone");
        world.resource_mut::<AccumulatedMouseScroll>().delta.y = 1.;
        app.update();
        assert_eq!(label.single(app.world()).unwrap().0, "[2]  base:bricks");
        app.world_mut()
            .resource_mut::<AccumulatedMouseScroll>()
            .delta
            .y = -1.;
        app.update();
        assert_eq!(
            app.world().resource::<Hotbar>().selected(),
            Some(BlockId(1))
        );
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Digit2);
        app.update();
        assert_eq!(
            app.world().resource::<Hotbar>().selected(),
            Some(BlockId(2))
        );
    }
}
