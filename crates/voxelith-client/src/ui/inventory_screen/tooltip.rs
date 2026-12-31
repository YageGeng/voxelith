//! What hangs from the pointer over an open container: the carried stack and a label.
use bevy::{prelude::*, ui::RelativeCursorPosition};
use voxelith_core::{
    Content, FoodDef, Hot, Inventory, ItemStack, Quality, SlotRef, Work,
};

use super::trade::Desk;
use crate::{
    ClientInventory, LocalWeather,
    climate::ClientClock,
    i18n::{ItemNames, Locale},
    rooms::Larder,
    ui::{Displayed, Freshness, Shown, Slot, UiFont},
};

/// Follows the pointer with everything that hangs from it.
#[derive(Component)]
pub(super) struct FloatingStack;

/// Names the item under the pointer.
#[derive(Component)]
pub(super) struct Tooltip;

impl Tooltip {
    /// How far the label stands to the right of the slot under the pointer.
    const ASIDE: f32 = 36.;
    /// It stays this far away from the edge of the window.
    const MARGIN: f32 = 4.;

    /// Describe a stack with whatever a player cannot see in its icon.
    ///
    /// `rate` tells how fast food spoils in its place, by its own share in that, and `own` what
    /// the player wears already.
    fn label(
        (stack, own): (&ItemStack, &Inventory),
        hours: f64,
        rate: impl FnOnce(&FoodDef) -> f32,
        ItemNames { content, locale }: &ItemNames<'_>,
    ) -> Option<String> {
        let def = content.0.items.def(stack.item)?;
        let words = locale.words();
        let mut lines = vec![locale.stack(stack, &content.0)?];
        if let Some(food) = stack.nourishment(&content.0) {
            lines.push(locale.nourishment(&food));
        }
        if let Some(food) = def.food
            && let Some(food) = food.plain()
        {
            let key = if food.satiety.is_none() {
                "food.cook_only"
            } else {
                "food.stew"
            };
            lines.extend(words.stewed(key, &food));
        }
        lines.extend(words.seasoning(def));
        if def.fertilizer.is_some() {
            lines.push(locale.text("farm.spread").to_owned());
        }
        // Estimate game hours at the current temperature, without forecasting weather.
        if let Some((food, age)) = def.food.zip(stack.spoil) {
            let status = Freshness::from((food, age));
            let hours = format!("{:.1}", status.remaining / rate(&food));
            let line = if status.fresh {
                "food.fresh"
            } else {
                "food.spoiling"
            };
            lines.push(locale.format(line, &[("hours", hours)]));
        }
        if let Some((garment, left)) =
            def.garment.as_ref().zip(stack.durability)
        {
            lines.push(words.garment(garment, Some(left)));
            let beneath = own.padding(garment.slot, &content.0);
            lines.extend(words.layer(garment, Some(beneath)));
        }
        lines.extend(words.shield(def));
        if stack.quality != Quality::Plain {
            let key = if def.tool.is_some() {
                "quality.forged_tool"
            } else {
                "quality.forged"
            };
            lines.push(locale.text(key).to_owned());
        }
        lines.extend(locale.temper(stack.quality, def.tool.is_some()));
        if stack.mends > 0
            && let Some(most) = stack.lasts(def)
        {
            let args = [
                ("count", stack.mends.to_string()),
                ("most", most.to_string()),
            ];
            lines.push(locale.format("mend.tip", &args));
        }
        // The icon of a piece in work does not tell what becomes of it.
        if let Some((shape, billet)) =
            content.0.workpiece(stack).and_then(|piece| piece.shape)
        {
            let made = content.0.items.def(shape.output)?;
            let args = [
                ("piece", locale.item(made).to_owned()),
                ("count", shape.left(&billet.bar).0.to_string()),
            ];
            lines.push(locale.format("smithing.begun", &args));
        }
        if def.panful.is_some()
            && let Some(left) = stack.durability
        {
            let args = [("count", left.to_string())];
            lines.push(locale.format("pan.left", &args));
        }
        lines.extend(Self::metal(stack, hours, &content.0, locale));
        // Nothing else in the game tells that this can be laid down and shaped.
        if let Some(work) = content.0.becomes_blank(def) {
            lines.push(
                locale
                    .text(match work {
                        Work::Knapping => "knapping.stone",
                        Work::Clay => "clay.tip",
                    })
                    .to_owned(),
            );
        }
        Some(lines.join("\n"))
    }

    /// Tell what is in a crucible, how hot a stack is, and how often a mould still works.
    fn metal(
        stack: &ItemStack,
        hours: f64,
        content: &Content,
        locale: &Locale<'_>,
    ) -> Vec<String> {
        let mut lines = Vec::new();
        let def = content.items.def(stack.item);
        let most = def.and_then(|def| def.crucible).map(|it| it.units);
        let blend = stack.blend();
        let molten = blend.and_then(|it| content.metals.molten(&it));
        if let (Some(blend), Some(most)) = (blend, most) {
            lines.extend(
                locale.blend(&blend, most, content).into_iter().flatten(),
            );
        }
        let degrees = stack.degrees(hours);
        if degrees > Hot::COLD.into() {
            let args = [("degrees", Hot::shown(degrees).to_string())];
            let mut line = locale.format("metal.degrees", &args);
            if let Some(molten) = molten {
                let state = molten.firmness(degrees).key();
                line = format!("{line} · {}", locale.text(state));
            }
            lines.push(line);
        }
        if def.is_some_and(|def| def.uses.is_some())
            && let Some(left) = stack.durability
        {
            let args = [("count", left.to_string())];
            lines.push(locale.format("mould.uses", &args));
        }
        lines
    }

    /// Position the carried stack and the hovered item name at the pointer.
    pub(super) fn follow(
        (window, scale): (Single<'_, '_, &Window>, Res<'_, UiScale>),
        (weather, player, clock): (
            Res<'_, LocalWeather>,
            Res<'_, ClientInventory>,
            Res<'_, ClientClock>,
        ),
        (names, mut larder, desk): (ItemNames<'_>, Larder<'_>, Desk<'_>),
        slots: Query<'_, '_, (&Slot, &Displayed, &RelativeCursorPosition)>,
        mut floating: Single<
            '_,
            '_,
            &mut Node,
            (With<FloatingStack>, Without<Self>),
        >,
        tooltip: Single<
            '_,
            '_,
            (&mut Text, &mut Visibility, &mut Node, &ComputedNode),
            With<Self>,
        >,
    ) {
        // Layout lengths grow with the interface scale, but the pointer does not.
        let Some(mouse) = window.cursor_position().map(|p| p / scale.0) else {
            if floating.display != Display::None {
                floating.display = Display::None;
            }
            return;
        };
        // Avoid scheduling layout while the cursor is stationary.
        let left = px(mouse.x - Slot::SIZE / 2.);
        let top = px(mouse.y - Slot::SIZE / 2.);
        if floating.display != Display::Flex
            || floating.left != left
            || floating.top != top
        {
            floating.display = Display::Flex;
            floating.left = left;
            floating.top = top;
        }
        // Reuse the rendered stack so hovering an output never matches the recipe twice.
        let label = slots
            .iter()
            .find(|(_, _, pos)| pos.cursor_over())
            .and_then(|(slot, shown, _)| {
                let stored = matches!(slot, Slot::Cell(SlotRef::Chest(_)));
                let container =
                    player.larder(&names.content.0).filter(|_| stored);
                let rate = |food: &FoodDef| {
                    let Some((pos, factor)) = container else {
                        let air = weather.0.map(|it| it.temperature);
                        let air = air.unwrap_or(FoodDef::MILD.0);
                        return FoodDef::decay(air, None, food.keeps);
                    };
                    let factor = factor * food.keeps;
                    larder.rate(pos, factor).unwrap_or_else(|| {
                        FoodDef::decay(FoodDef::MILD.0, None, factor)
                    })
                };
                let hours = clock.now().total_hours;
                let stack = (shown.0.as_ref()?, &player.inventory);
                let label = Self::label(stack, hours, rate, &names)?;
                let Slot::Offer { side, item, .. } = *slot else {
                    return Some(label);
                };
                // The price of the goods comes below everything about them. Without one the
                // name stays.
                let bargain = desk.explain(
                    (side, item),
                    &player.inventory,
                    &names.locale,
                );
                Some(match bargain {
                    Some(bargain) => format!("{label}\n{bargain}"),
                    None => label,
                })
            });
        let (mut text, mut visibility, mut node, size) = tooltip.into_inner();
        // A long line moves to the left as far as it has to, by its width in the last frame.
        let corner = mouse.x - Slot::SIZE / 2.;
        let width = size.size().x * size.inverse_scale_factor();
        let room = window.width() / scale.0 - Self::MARGIN - width - corner;
        let aside = px(Self::ASIDE.min(room).max(Self::MARGIN - corner));
        if node.left != aside {
            node.left = aside;
        }
        visibility.set_if_neq(Visibility::shown(label.is_some()));
        // Only a different text schedules another layout.
        if let Some(label) = label {
            text.set_if_neq(Text(label));
        }
    }

    /// Put the pointer layer above everything else of the screen.
    pub(super) fn spawn(root: &mut ChildSpawnerCommands<'_>, font: &UiFont) {
        root.spawn((
            FloatingStack,
            // The cursor layer must let the pointer reach the native scrollbar.
            Pickable::IGNORE,
            Node {
                position_type: PositionType::Absolute,
                ..default()
            },
        ))
        .with_children(|pointer| {
            Slot::Cursor.spawn(pointer).insert(Pickable::IGNORE);
            pointer.spawn((
                Self,
                Pickable::IGNORE,
                Visibility::Hidden,
                Text::default(),
                // Food status lines use the same system fallback as the HUD.
                font.at(15.),
                BackgroundColor(Color::srgba(0.015, 0.03, 0.04, 0.96)),
                Node {
                    position_type: PositionType::Absolute,
                    left: px(Self::ASIDE),
                    bottom: px(36),
                    padding: UiRect::axes(px(8), px(4)),
                    ..default()
                },
                TextLayout::no_wrap(),
            ));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ClientContent, ClientInventory, tests::Harness};
    use bevy::ecs::system::RunSystemOnce;
    use voxelith_core::SlotRef;

    /// A hover follows the displayed stack through the fresh-to-decaying transition.
    #[test]
    fn food_tooltip_follows_spoilage() {
        let mut session = Harness::with_inventory();
        let world = session.0.world_mut();
        let item = world
            .resource::<ClientContent>()
            .0
            .items
            .id("base:blueberry")
            .unwrap();
        let mut slots = world.query::<(&Slot, &mut RelativeCursorPosition)>();
        slots
            .iter_mut(world)
            .find(|(slot, _)| **slot == Slot::Cell(SlotRef::Hotbar(0)))
            .unwrap()
            .1
            .cursor_over = true;
        let mut tooltip = world.query_filtered::<&Text, With<Tooltip>>();
        for (age, gain, line) in [
            (0, "饱食 +100 · 水果 +40", "新鲜  剩余 120.0 游戏小时"),
            (96, "饱食 +50 · 水果 +20", "变质  剩余 24.0 游戏小时"),
        ] {
            session
                .0
                .world_mut()
                .resource_mut::<ClientInventory>()
                .inventory
                .hotbar[0] = Some(
                ItemStack::builder()
                    .item(item)
                    .count(1)
                    .spoil(Some(age * 60))
                    .build(),
            );
            session.0.update();
            assert_eq!(
                tooltip.single(session.0.world()).unwrap().0,
                format!("蓝莓\n{gain}\n入锅每份补 150 饱食\n{line}")
            );
        }

        // Weather can change between inventory snapshots. Repaint only at visible precision.
        let world = session.0.world_mut();
        let mut label = world.query_filtered::<Ref<'_, Text>, With<Tooltip>>();
        for (temperature, changed, hours) in
            [(20.001, false, "24.0"), (40., true, "9.6")]
        {
            world.resource_mut::<crate::LocalWeather>().0 =
                Some(crate::climate::WeatherSample {
                    latitude: voxelith_climate::Latitude::at(0),
                    temperature,
                    precipitation: 0.,
                });
            world.clear_trackers();
            world.run_system_once(Tooltip::follow).unwrap();
            let text = label.single(world).unwrap();
            assert_eq!(text.is_changed(), changed);
            assert!(text.0.contains(hours));
        }
    }

    /// Food keeps twice as long in a vessel, and the same stack elsewhere does not.
    #[test]
    fn food_tooltip_follows_the_container() {
        let mut session = Harness::with_inventory();
        let berries = session.stack("base:blueberry", 1);
        session.player().inventory.hotbar[0] = berries;
        let world = session.0.world_mut();
        let mut slots = world.query::<(&Slot, &mut RelativeCursorPosition)>();
        let mut tooltip = world.query_filtered::<&Text, With<Tooltip>>();
        for (code, pot, slot, hours) in [
            ("base:storage-vessel", None, SlotRef::Chest(0), "240.0"),
            ("base:storage-vessel", None, SlotRef::Hotbar(0), "120.0"),
            ("base:chest", None, SlotRef::Chest(0), "120.0"),
            ("base:chest", None, SlotRef::Hotbar(0), "120.0"),
            // Nothing over a fire keeps any longer, whatever stands there.
            ("base:storage-vessel", Some(4), SlotRef::Chest(0), "120.0"),
        ] {
            let mut view = session.chest_view(code, 1).unwrap();
            view.pot = pot;
            view.slots.0[0] = berries;
            session.player().chest = Some(view);
            for (source, mut at) in slots.iter_mut(session.0.world_mut()) {
                at.cursor_over = *source == Slot::Cell(slot);
            }
            session.0.update();
            session.0.update();
            assert_eq!(
                tooltip.single(session.0.world()).unwrap().0,
                format!(
                    "蓝莓\n饱食 +100 · 水果 +40\n入锅每份补 150 饱食\n新鲜  \
                     剩余 {hours} 游戏小时"
                ),
                "{code}"
            );
        }
    }

    /// A language change between two hovers of the same item must not reuse the old label.
    #[test]
    fn tooltip_relabels_after_unhovered_language_change() {
        let mut session = Harness::with_inventory();
        let world = session.0.world_mut();
        let items = &world.resource::<ClientContent>().0.items;
        let stacks = ["base:stone", "base:clay"].map(|code| {
            let item = items.id(code).unwrap();
            Some(ItemStack::builder().item(item).count(1).build())
        });
        world.resource_mut::<ClientInventory>().inventory.hotbar[..2]
            .copy_from_slice(&stacks);
        let mut slots = world.query::<(&Slot, &mut RelativeCursorPosition)>();
        let mut tooltip = world.query_filtered::<&Text, With<Tooltip>>();
        for (index, language, hovered, expected) in [
            (0, "zh_cn", true, "石头\n对着地面按右键，打制石器"),
            (0, "en_us", false, "石头\n对着地面按右键，打制石器"),
            (0, "en_us", true, "Stone\nRight click the ground to knap it"),
            (
                1,
                "en_us",
                true,
                "Clay\nRight click the ground to mold pottery",
            ),
            (1, "zh_cn", true, "黏土\n对着地面按右键，捏制陶器"),
        ] {
            let world = session.0.world_mut();
            let mut settings = world.resource_mut::<crate::Settings>();
            if settings.language != language {
                settings.language = language.into();
            }
            for (slot, mut position) in slots.iter_mut(world) {
                position.cursor_over =
                    hovered && *slot == Slot::Cell(SlotRef::Hotbar(index));
            }
            // The first frame only fills the slot that the next one hovers.
            session.0.update();
            session.0.update();
            assert_eq!(tooltip.single(session.0.world()).unwrap().0, expected);
        }
    }

    /// The label of a layer tells what is missing beneath it right now, and a dyed garment has
    /// its color before its name. Even the longest one stays in the window.
    #[test]
    fn armor_tooltip_follows_the_layers() {
        let (mut session, _, _) = Harness::with_catalog();
        session.player().mode = voxelith_core::GameMode::Survival;
        let plates = session.stack("base:iron-plate-armor", 1);
        let chains = session.stack("base:tin-bronze-chain-armor", 1);
        let mut quilt = session.stack("base:gambeson", 1);
        quilt.as_mut().unwrap().tint = Some(voxelith_core::Dye::Red);
        let content = std::sync::Arc::clone(
            &session.0.world().resource::<ClientContent>().0,
        );
        let garment = |stack: Option<ItemStack>| {
            let def = content.items.def(stack.unwrap().item).unwrap();
            (def, def.garment.as_ref().unwrap())
        };
        // Each step puts one more layer on, and hovers the plates in the last slot of the bar.
        for (code, width, height) in [
            ("zh_cn", 1280, 720),
            ("en_us", 1280, 720),
            ("en_us", 2560, 1440),
        ] {
            let mut settings =
                session.0.world_mut().resource_mut::<crate::Settings>();
            settings.language = code.into();
            session.player().inventory.garments = [None; 5];
            session.player().inventory.hotbar[9] = plates;
            session.resize(width, height);
            for (beneath, layer) in [(0, None), (1, chains), (2, quilt)] {
                if let Some(layer) = layer {
                    let part = garment(Some(layer)).1.slot.index();
                    session.player().inventory.garments[part] = Some(layer);
                }
                // The slots show it before anything can hover them.
                session.0.update();
                let hovered = [
                    (SlotRef::Hotbar(9), plates),
                    (SlotRef::Garment(2), quilt.filter(|_| beneath == 2)),
                ];
                for (place, stack) in hovered {
                    let Some(stack) = stack else { continue };
                    let world = session.0.world_mut();
                    let mut slots = world.query::<(
                        &Slot,
                        &mut RelativeCursorPosition,
                        &ComputedNode,
                        &bevy::ui::UiGlobalTransform,
                    )>();
                    let mut middle = Vec2::ZERO;
                    for (slot, mut at, _, place_of) in slots.iter_mut(world) {
                        at.cursor_over = *slot == Slot::Cell(place);
                        if at.cursor_over && middle == Vec2::ZERO {
                            middle = place_of.translation;
                        }
                    }
                    world
                        .query::<&mut Window>()
                        .single_mut(world)
                        .unwrap()
                        .set_cursor_position(Some(middle));
                    for _ in 0..3 {
                        world.run_system_once(Tooltip::follow).unwrap();
                        world.run_schedule(PostUpdate);
                    }
                    let world = session.0.world_mut();
                    let text = world
                        .query_filtered::<&Text, With<Tooltip>>()
                        .single(world)
                        .unwrap()
                        .0
                        .clone();
                    let lang = &world.resource::<crate::i18n::Lang>().0;
                    let words = crate::i18n::Words { lang, code };
                    let (def, garment) = garment(Some(stack));
                    let layer = words.layer(garment, Some(beneath)).unwrap();
                    assert!(text.contains(&layer), "{text}: {layer}");
                    let name = words.item(def).to_owned();
                    let name = stack.tint.map_or(name.clone(), |dye| {
                        words.format(dye.key(), &[("item", name)])
                    });
                    assert_eq!(text.lines().next(), Some(&*name));
                    let area = session.area::<Tooltip>();
                    let window = Rect::new(0., 0., width as f32, height as f32);
                    let shown = window.intersect(area).size();
                    let whole = shown.abs_diff_eq(area.size(), 0.5);
                    assert!(whole, "{width}: {area:?} {text}");
                }
            }
        }
    }

    /// A stationary pointer must not invalidate layout, including after it leaves the window.
    #[test]
    fn stationary_cursor_keeps_layout_clean() {
        let mut session = Harness::with_inventory();
        let world = session.0.world_mut();
        let mut floating =
            world.query_filtered::<Ref<'_, Node>, With<FloatingStack>>();
        for position in [Some(Vec2::splat(100.)), None] {
            world
                .query::<&mut Window>()
                .single_mut(world)
                .unwrap()
                .set_cursor_position(position);
            world.run_system_once(Tooltip::follow).unwrap();
            world.clear_trackers();
            world.run_system_once(Tooltip::follow).unwrap();
            assert!(!floating.single(world).unwrap().is_changed());
        }
    }

    /// The carried stack stays under the pointer at every interface scale.
    #[test]
    fn floating_stack_follows_scaled_pointer() {
        let mut session = Harness::with_inventory();
        let world = session.0.world_mut();
        for scale in [0.75, 1., 2.] {
            world.insert_resource(UiScale(scale));
            world.run_system_once(Tooltip::follow).unwrap();
            let node = world
                .query_filtered::<&Node, With<FloatingStack>>()
                .single(world)
                .unwrap();
            for edge in [node.left, node.top] {
                let Val::Px(edge) = edge else {
                    panic!("absolute position");
                };
                // The fixture parks the pointer at 240 logical window pixels.
                let center = (edge + Slot::SIZE / 2.) * scale;
                assert!((center - 240.).abs() < 1e-3, "{center} at {scale}");
            }
        }
    }
}
