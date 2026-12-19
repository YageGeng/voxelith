//! Shared item visuals for the HUD and the inventory overlay.
mod inventory_screen;

pub(crate) use inventory_screen::InventoryPlugin;
pub(crate) use inventory_screen::InventoryScreen;

use std::collections::HashMap;

use bevy::{prelude::*, ui::RelativeCursorPosition};
use voxelith_core::{ItemId, ItemStack, SlotRef};

use crate::{
    ClientContent, ClientInventory, ClientSet, ClientState, items::ItemVisuals,
    render::Terrain,
};

pub(crate) struct UiPlugin;

impl Plugin for UiPlugin {
    /// Share icon loading and slot presentation even when only the HUD is visible.
    fn build(&self, app: &mut App) {
        app.add_systems(OnEnter(ClientState::Playing), ItemIcons::load)
            .add_systems(
                Update,
                Slot::refresh
                    .in_set(ClientSet::Present)
                    .run_if(in_state(ClientState::Playing)),
            );
    }
}

/// Each icon references a crop of the same uploaded atlas used by dropped items.
#[derive(Resource)]
struct ItemIcons(HashMap<ItemId, ImageNode>);

impl ItemIcons {
    /// Reuse negotiated UVs and neutral colors without reopening pack files.
    fn load(
        mut commands: Commands<'_, '_>,
        visuals: Res<'_, ItemVisuals>,
        terrain: Res<'_, Terrain>,
    ) {
        let icons = visuals
            .icons()
            .map(|(id, layer, uv, tint)| {
                let (image, rect) = terrain.tile(layer, uv);
                let [r, g, b] = <[f32; 3]>::from(tint);
                (
                    id,
                    ImageNode {
                        color: Color::linear_rgb(r, g, b),
                        rect: Some(rect),
                        ..ImageNode::new(image)
                    },
                )
            })
            .collect();
        commands.insert_resource(Self(icons));
    }
}

/// A slot's source stays fixed while prediction and reconciliation change its contents.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Slot {
    Cell(SlotRef),
    Creative(ItemId),
    Cursor,
}

#[derive(Component, Default)]
struct Displayed(Option<ItemStack>);

impl Slot {
    pub const SIZE: f32 = 40.;
    pub(crate) const GAP: f32 = 4.;
    const GOLD: Color = Color::srgb(1., 0.78, 0.39);

    /// Give every slot a fixed footprint even when it has no children.
    pub fn spawn<'a>(
        self,
        parent: &'a mut ChildSpawnerCommands<'_>,
    ) -> EntityCommands<'a> {
        let cursor = self == Self::Cursor;
        let mut entity = parent.spawn((
            self,
            Displayed::default(),
            Node {
                width: px(Self::SIZE),
                height: px(Self::SIZE),
                flex_shrink: 0.,
                border: UiRect::all(px(2)),
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                ..default()
            },
            BorderColor::default(),
        ));
        if !cursor {
            entity
                .insert(BackgroundColor(Color::srgba(0.04, 0.07, 0.09, 0.88)));
        }
        entity
    }

    /// Resolve dynamic cells and the read-only recipe preview from the same predicted inventory.
    fn stack(
        self,
        player: &ClientInventory,
        content: &ClientContent,
    ) -> Option<ItemStack> {
        let inventory = &player.inventory;
        match self {
            Self::Cell(SlotRef::Hotbar(i)) => {
                *inventory.hotbar.get(usize::from(i))?
            },
            Self::Cell(SlotRef::Backpack(i)) => {
                *inventory.backpack.get(usize::from(i))?
            },
            Self::Cell(SlotRef::Craft(i)) => {
                *inventory.craft.get(usize::from(i))?
            },
            // Only a changed preview needs a crafting context.
            Self::Cell(SlotRef::CraftOutput) => {
                inventory.craft_output(&player.context(&content.0))
            },
            Self::Creative(item) => Some(ItemStack {
                item,
                count: 1,
                durability: None,
            }),
            Self::Cursor => inventory.cursor,
        }
    }

    /// Rebuild only changed stacks, retaining stable slot entities for pointer hit testing.
    fn refresh(
        mut commands: Commands<'_, '_>,
        player: Res<'_, ClientInventory>,
        content: Res<'_, ClientContent>,
        icons: Res<'_, ItemIcons>,
        mut slots: Query<
            '_,
            '_,
            (
                Entity,
                &Self,
                &mut Displayed,
                &mut BorderColor,
                Option<&RelativeCursorPosition>,
            ),
        >,
    ) {
        for (entity, &slot, mut shown, mut border, hover) in &mut slots {
            let color = if slot == Self::Cursor {
                Color::NONE
            } else if slot
                == Self::Cell(SlotRef::Hotbar(player.inventory.selected))
            {
                Self::GOLD
            } else if hover.is_some_and(RelativeCursorPosition::cursor_over) {
                Color::WHITE
            } else if slot == Self::Cell(SlotRef::CraftOutput) {
                Color::srgb(0.41, 0.81, 0.67)
            } else {
                Color::srgba(0.49, 0.60, 0.65, 0.46)
            };
            border.set_if_neq(BorderColor::all(color));
            if !player.is_changed() && !shown.is_added() {
                continue;
            }
            let stack = slot.stack(&player, &content);
            if shown.0 == stack {
                continue;
            }
            shown.0 = stack;
            let mut cell = commands.entity(entity);
            cell.despawn_children();
            if let Some(stack) = stack {
                cell.with_children(|parent| {
                    icons.draw(parent, stack, &content)
                });
            }
        }
    }
}

impl ItemIcons {
    /// Overlay counts on stackable items and show remaining uses against the tool maximum.
    fn draw(
        &self,
        parent: &mut ChildSpawnerCommands<'_>,
        stack: ItemStack,
        content: &ClientContent,
    ) {
        if let Some(icon) = self.0.get(&stack.item) {
            parent.spawn((
                icon.clone(),
                Node {
                    width: px(32),
                    height: px(32),
                    ..default()
                },
            ));
        }
        if stack.count > 1 {
            parent.spawn((
                Text::new(stack.count.to_string()),
                TextFont::from_font_size(14.),
                TextShadow::default(),
                BackgroundColor(Color::srgba(0., 0., 0., 0.65)),
                Node {
                    position_type: PositionType::Absolute,
                    bottom: px(0),
                    right: px(0),
                    padding: UiRect::horizontal(px(2)),
                    ..default()
                },
            ));
        }
        if let Some(uses) = stack.durability
            && let Some(tool) =
                content.0.items.def(stack.item).and_then(|def| def.tool)
        {
            let fraction = f32::from(uses) / f32::from(tool.durability);
            parent.spawn((
                Node {
                    position_type: PositionType::Absolute,
                    bottom: px(0),
                    width: px(32),
                    height: px(3),
                    ..default()
                },
                BackgroundColor(Color::BLACK),
                children![(
                    Node {
                        width: percent(100. * fraction),
                        height: percent(100),
                        ..default()
                    },
                    BackgroundColor(Color::srgb(
                        1. - fraction,
                        0.85 * fraction,
                        0.3
                    ))
                )],
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Harness;
    use bevy::{math::DVec3, mesh::VertexAttributeValues};
    use voxelith_core::TintSample;
    use voxelith_mesh::PackedTint;
    use voxelith_protocol::{DroppedItem, ItemPosition};

    /// Compare actual icon colors and dropped vertices to each block's neutral map sample.
    #[test]
    fn tinted_block_icons_use_colormap_default() {
        let mut session = Harness::bundled(None);
        session.0.update();
        for code in [
            "base:leaves-oak",
            "base:leaves-birch",
            "base:soil-high-grass",
        ] {
            let world = session.0.world_mut();
            let content = &world.resource::<ClientContent>().0;
            let item = content.items.id(code).unwrap();
            let block = content
                .blocks
                .def(content.blocks.id(code).unwrap())
                .unwrap();
            let tint = block.tint.unwrap();
            let map = &content.blocks.colormaps()[usize::from(tint.colormap.0)];
            let expected = PackedTint::from(
                map.sample_with(
                    TintSample::builder()
                        .mean_temperature(7.5)
                        .rainfall(0.5)
                        .season(default())
                        .seasonal_temperature(7.5)
                        .build(),
                ),
            );
            let icon = &world.resource::<ItemIcons>().0[&item];
            let [r, g, b] = <[f32; 3]>::from(expected);
            assert_eq!(icon.color, Color::linear_rgb(r, g, b));
            assert_ne!(expected, PackedTint::WHITE);
            // The crop must select the tinted top itself, not a tinted copy of the dirt side.
            let tile =
                image::open(&block.textures[voxelith_core::Face::Up as usize])
                    .unwrap()
                    .into_rgba8();
            let atlas =
                world.resource::<Assets<Image>>().get(&icon.image).unwrap();
            let rect = icon.rect.unwrap();
            assert_eq!(
                rect.size(),
                Vec2::new(tile.width() as f32, tile.height() as f32)
            );
            for (x, y, pixel) in tile.enumerate_pixels() {
                let pos = rect.min.as_uvec2() + UVec2::new(x, y);
                assert_eq!(atlas.pixel_bytes(pos.extend(0)).unwrap(), pixel.0);
            }
            let entity = world
                .spawn((
                    DroppedItem {
                        stack: ItemStack {
                            item,
                            count: 1,
                            durability: None,
                        },
                    },
                    ItemPosition(DVec3::ZERO),
                ))
                .id();
            session.0.update();
            let world = session.0.world();
            let handle = &world.get::<Mesh3d>(entity).unwrap().0;
            let mesh = world.resource::<Assets<Mesh>>().get(handle).unwrap();
            let VertexAttributeValues::Uint32(colors) =
                mesh.attribute(Mesh::ATTRIBUTE_COLOR).unwrap()
            else {
                unreachable!()
            };
            // Soil keeps its untinted base on all faces except the grass top.
            let faces = tint.faces.map(|tinted| {
                [u32::from(if tinted { expected } else { PackedTint::WHITE });
                    4]
            });
            assert_eq!(colors.as_slice(), faces.as_flattened());
        }
    }
}
