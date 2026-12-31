//! Put blocks down, and go on sowing while the button stays down.
use bevy::math::IVec3;
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockDef, BlockId, BlockPos, Face, Furniture, HeldSlot, ItemId, RayHit,
};
use voxelith_protocol::{PlaceBlock, PlayerPose};

use super::{Aim, Interaction, click::Glance};
use crate::{
    chunks::TerrainQuery,
    input::{Action, Key},
    ui::OpenScreen,
};

/// A button that has sown a seed and goes on doing so until it comes up.
#[derive(Clone, Copy, TypedBuilder)]
pub(super) struct Sowing {
    key: Key,
    slot: HeldSlot,
    seed: ItemId,
    /// What the main hand had selected, which can be another slot than that of the seed.
    main: HeldSlot,
    /// Where the last seed went.
    last: BlockPos,
}

impl Interaction<'_, '_> {
    /// Put down the block in this hand for a click, and begin to sow or to write with it.
    pub(super) fn put(
        &mut self,
        hit: RayHit,
        slot: HeldSlot,
        Glance { pose, terrain, .. }: Glance<'_, '_>,
        using: Action,
        held: Option<Key>,
    ) {
        let main = self.player.inventory.main_hand();
        let seed = self.player.inventory.held(slot);
        let seed = seed.map(|stack| stack.item);
        let placed = self.place(hit, slot, pose, terrain);
        let blocks = &self.target.content.0.blocks;
        if let Some((last, block)) = placed
            && blocks.sows(block)
            && let Some((key, seed)) = held.zip(seed)
        {
            *self.pressed.sowing = Some(
                Sowing::builder()
                    .key(key)
                    .slot(slot)
                    .seed(seed)
                    .main(main)
                    .last(last)
                    .build(),
            );
        }
        let is_sign = |id| {
            let used = blocks.def(id).and_then(BlockDef::furniture);
            used == Some(Furniture::Sign)
        };
        // Shift leaves a new sign empty. A click beside a sign can name its cell.
        if using != Action::UseItem
            && let Some((pos, block)) = placed
            && is_sign(block)
            && !terrain.target(pos).is_some_and(is_sign)
        {
            self.requests.screens.write(OpenScreen(pos));
        }
    }

    /// Go on sowing while the button that sowed the first seed stays down.
    ///
    /// Each piece of empty farmland under the crosshair gets one seed by the way of every
    /// other block, so the server judges each of them.
    pub(super) fn sweep(
        &mut self,
        down: impl FnOnce(Key) -> bool,
        pose: &PlayerPose,
        terrain: &TerrainQuery<'_>,
    ) {
        let Some(sowing) = *self.pressed.sowing else {
            return;
        };
        let inventory = &self.player.inventory;
        let held = inventory.held(sowing.slot).map(|stack| stack.item);
        // Nobody goes on with a hand that holds something else by now.
        if !down(sowing.key)
            || inventory.main_hand() != sowing.main
            || held != Some(sowing.seed)
        {
            *self.pressed.sowing = None;
            return;
        }
        let Aim::Field { soil, above, .. } = *self.target.aim else {
            return;
        };
        // The answer to the last seed is still on its way.
        if sowing.last == BlockPos(soil.0 + IVec3::Y)
            || !self.target.content.0.blocks.makes_room(above)
        {
            return;
        }
        let hit = RayHit {
            pos: soil,
            face: Face::Up,
        };
        if let Some((last, _)) = self.place(hit, sowing.slot, pose, terrain) {
            *self.pressed.sowing = Some(Sowing { last, ..sowing });
        }
    }

    /// Put down what this slot holds, on the aimed cell or beside it.
    ///
    /// A failed reach, support or occupancy check never retries with another slot. Returns
    /// what the server was asked for.
    pub(super) fn place(
        &mut self,
        hit: RayHit,
        slot: HeldSlot,
        pose: &PlayerPose,
        terrain: &TerrainQuery<'_>,
    ) -> Option<(BlockPos, BlockId)> {
        let content = &self.target.content.0;
        // Remember the item before prediction can spend the last unit.
        let stack = self.player.inventory.held(slot)?;
        let item = stack.item;
        let (block, _) = content.lays(stack)?;
        let blocks = &content.blocks;
        let rope = blocks.def(block).is_some_and(BlockDef::is_rope);
        let is_same = |pos| {
            terrain
                .target(pos)
                .is_some_and(|it| blocks.kind(it) == blocks.kind(block))
        };
        // A click on a column names the column, not the cell beside it.
        let extends = is_same(hit.pos)
            && (rope || blocks.def(block).is_some_and(BlockDef::stacks));
        // The shaft of a furnace is open, so a click on its middle meets a wall from inside.
        let furnace = content.fire.and_then(|fire| fire.bloomery);
        let below = terrain.target(hit.pos);
        let crowns = furnace
            .is_some_and(|it| it.chimney == block && below == Some(it.cold));
        // So does the casket on a grate, wherever between the bars the click lands.
        let retort = content.fire.and_then(|fire| fire.retort);
        let crowns = crowns
            || retort
                .is_some_and(|it| it.casket == block && below == Some(it.cold));
        let face = if crowns { Face::Up } else { hit.face };
        let pos = if extends || terrain.replaceable(hit.pos) {
            Some(hit.pos)
        } else {
            hit.pos.0.checked_add(face.normal()).map(BlockPos)
        };
        let landing = |pos| blocks.landing(block, pos, |at| terrain.cell(at));
        // The end of a rope can be out of reach, so the server looks for it by itself.
        let pos = pos.and_then(|pos| {
            landing(pos).map(|end| if rope { pos } else { end })
        });
        let Some(pos) = pos else {
            tracing::debug!("no room for {block:?} at {:?}", hit.pos);
            return None;
        };
        if !pose.can_reach(pos) || !self.player.predict_place(slot, content) {
            return None;
        }
        self.requests.edits.write(
            PlaceBlock::builder()
                .pos(pos)
                .face(face)
                .slot(slot)
                .expected_item(Some(item))
                .build(),
        );
        let def = content.items.def(item);
        // A click beside a blank can name its cell. That one is no news.
        if def.and_then(|def| content.becomes_blank(def)).is_some()
            && self.target.blanks.get(pos).is_none()
        {
            self.requests.screens.write(OpenScreen(pos));
        }
        Some((pos, block))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::super::{
        Interaction, MiningProgress, UseProgress, tests::FieldEffect,
    };
    use super::*;
    use crate::{ClientContent, ClientInventory, tests::Harness};
    use bevy::{ecs::system::SystemState, math::DVec3, prelude::*};
    use voxelith_core::{GameMode, HeldSlot::Hotbar, Inventory, ItemStack};

    /// A scaffold grows at its top, whichever part the player clicks, or not at all.
    #[test]
    fn right_click_builds_scaffolds_higher() {
        let mut session = Harness::click_scene();
        let content =
            Arc::clone(&session.0.world().resource::<ClientContent>().0);
        let at = |x, y| BlockPos(IVec3::new(x, y, 9));
        let id = |code: &str| content.blocks.id(&format!("base:{code}"));
        // The second column is under a roof, and the third one out of reach at the top.
        let parts = [(3, 4..=6), (6, 4..=6), (9, 4..=16)];
        for (x, heights) in parts {
            for y in heights {
                let part = id("scaffold").unwrap();
                let edit = Harness::edit(at(x, y), part);
                session.0.world_mut().write_message(edit);
            }
        }
        let roof = id("granite").unwrap();
        let roof = Harness::edit(at(6, 7), roof);
        session.0.world_mut().write_message(roof);
        let furnace = Harness::edit(at(12, 4), id("bloomery").unwrap());
        session.0.world_mut().write_message(furnace);
        session.0.update();
        let world = session.0.world_mut();
        world.resource_mut::<Messages<PlaceBlock>>().clear();
        let mut state =
            SystemState::<(Interaction<'_, '_>, TerrainQuery<'_>)>::new(world);
        for (code, x, y, face, lands) in [
            ("scaffold", 3, 4, Face::South, Some(at(3, 7))),
            ("scaffold", 3, 6, Face::Up, Some(at(3, 7))),
            // The cell beside this click belongs to the column as well.
            ("scaffold", 2, 5, Face::East, Some(at(3, 7))),
            ("scaffold", 6, 4, Face::South, None),
            ("scaffold", 9, 4, Face::South, None),
            // The crosshair meets the open shaft of a furnace from inside.
            ("bloomery-chimney", 12, 4, Face::North, Some(at(12, 5))),
            ("bloomery-chimney", 12, 4, Face::Up, Some(at(12, 5))),
            // Other blocks go beside the part as usual.
            ("granite", 3, 5, Face::West, Some(at(2, 5))),
        ] {
            let item = content.items.id(&format!("base:{code}")).unwrap();
            let stack = ItemStack::fresh(item, 3, &content);
            let (mut input, terrain) = state.get_mut(world).unwrap();
            input.player.mode = GameMode::Survival;
            input.player.inventory.hotbar[2] = stack;
            let hit = RayHit {
                pos: at(x, y),
                face,
            };
            let mut pose = Harness::pose();
            pose.position = at(x, 4).0.as_dvec3() + DVec3::Z * 3.;
            input.place(hit, Hotbar(2), &pose, &terrain);
            let left = input.player.inventory.hotbar[2].unwrap().count;
            let sent = world.resource_mut::<Messages<PlaceBlock>>();
            let sent: Vec<_> =
                sent.into_inner().drain().map(|sent| sent.pos).collect();
            assert_eq!(sent, Vec::from_iter(lands), "{code} at {x} {y}");
            assert_eq!(left, 3 - sent.len() as u16, "{code} at {x} {y}");
        }
    }

    /// A click on a rope names the part under the crosshair, because its end can be out of
    /// reach. Whoever hangs on it extends it with any click.
    #[test]
    fn right_click_makes_ropes_longer() {
        let mut session = Harness::click_scene();
        let content =
            Arc::clone(&session.0.world().resource::<ClientContent>().0);
        let at = |x, y| BlockPos(IVec3::new(x, y, 9));
        let id = |code: &str| content.blocks.id(&format!("base:{code}"));
        // The second rope ends right above the ground, and the third one far below the hand.
        for (x, heights) in [(3, 12..=14), (6, 5..=14), (9, 6..=20)] {
            for y in heights {
                let part = id("rope-hanging-east").unwrap();
                let edit = Harness::edit(at(x, y), part);
                session.0.world_mut().write_message(edit);
            }
        }
        let floor = Harness::edit(at(6, 4), id("granite").unwrap());
        session.0.world_mut().write_message(floor);
        session.0.update();
        let world = session.0.world_mut();
        world.resource_mut::<Messages<PlaceBlock>>().clear();
        let mut state =
            SystemState::<(Interaction<'_, '_>, TerrainQuery<'_>)>::new(world);
        let rope = content.items.id("base:rope").unwrap();
        for (feet, aimed, lands) in [
            (at(3, 13), Some((at(3, 14), Face::South)), Some(at(3, 14))),
            (at(3, 18), Some((at(3, 14), Face::South)), Some(at(3, 14))),
            (at(3, 24), Some((at(3, 14), Face::South)), None),
            (at(6, 13), Some((at(6, 13), Face::South)), None),
            (at(9, 18), Some((at(9, 20), Face::South)), Some(at(9, 20))),
            // The wall that the climber looks at does not matter, and neither does the sky.
            (at(9, 18), Some((at(8, 19), Face::East)), Some(at(9, 18))),
            (at(9, 18), None, Some(at(9, 18))),
            (at(3, 18), None, None),
            // The feet are far below the end already, but the head still touches it.
            (at(9, 4), None, Some(at(9, 6))),
        ] {
            let (mut input, terrain) = state.get_mut(world).unwrap();
            input.player.mode = GameMode::Survival;
            input.player.inventory.selected = 2;
            input.player.inventory.hotbar[2] =
                ItemStack::fresh(rope, 3, &content);
            let mut pose = Harness::pose();
            // Only the climbers are in the cell of their rope.
            let hangs =
                feet.0.x == 9 && aimed != Some((at(9, 20), Face::South));
            let aside = if hangs { 0.5 } else { 2.5 };
            let low = if feet == at(9, 4) { 0.3 } else { 0. };
            pose.position = feet.0.as_dvec3() + DVec3::new(0.5, low, aside);
            let hit = aimed.map(|(pos, face)| RayHit { pos, face });
            input.target.update(hit, &terrain);
            let key = Some(MouseButton::Right.into());
            input.right_click(hit, &pose, &terrain, Action::Use, key);
            let left = input.player.inventory.hotbar[2].unwrap().count;
            let sent = world.resource_mut::<Messages<PlaceBlock>>();
            let sent: Vec<_> =
                sent.into_inner().drain().map(|sent| sent.pos).collect();
            assert_eq!(sent, Vec::from_iter(lands), "{aimed:?} from {feet:?}");
            assert_eq!(left, 3 - sent.len() as u16, "{aimed:?} from {feet:?}");
        }
    }

    /// Whoever puts a sign down writes on it at once, unless they hold Shift.
    #[test]
    fn a_new_sign_asks_for_its_text() {
        let mut session = Harness::click_scene();
        let content =
            Arc::clone(&session.0.world().resource::<ClientContent>().0);
        let world = session.0.world_mut();
        world.resource_mut::<ClientInventory>().mode = GameMode::Survival;
        let mut state =
            SystemState::<(Interaction<'_, '_>, TerrainQuery<'_>)>::new(world);
        for (code, action, x, face, opens) in [
            ("sign", Action::Use, 9, Face::Up, true),
            ("sign", Action::UseItem, 9, Face::Up, false),
            ("planks", Action::Use, 9, Face::Up, false),
            // The next cell has a sign already, which nobody clicked.
            ("sign", Action::Use, 29, Face::East, false),
        ] {
            let ground = BlockPos(IVec3::new(x, 4, 5));
            let above = BlockPos(ground.0 + IVec3::Y);
            let item = content.items.id(&format!("base:{code}")).unwrap();
            let (mut input, terrain) = state.get_mut(world).unwrap();
            let stack = ItemStack::fresh(item, 2, &content);
            input.player.inventory.selected = 2;
            input.player.inventory.hotbar[2] = stack;
            let hit = Some(RayHit { pos: ground, face });
            let mut pose = Harness::pose();
            pose.position = ground.0.as_dvec3() + DVec3::Z * 3.;
            input.target.update(hit, &terrain);
            let key = Some(MouseButton::Right.into());
            input.right_click(hit, &pose, &terrain, action, key);
            let opened = world.resource_mut::<Messages<OpenScreen>>();
            let opened: Vec<_> = opened.into_inner().drain().collect();
            let expected = opens.then_some(OpenScreen(above));
            assert_eq!(opened, Vec::from_iter(expected), "{code} {action:?}");
        }
    }

    /// The key puts the basket down in one press, and only where it can stand.
    #[test]
    fn baskets_go_down_with_their_own_key() {
        use voxelith_server::{ChunkMap, PlayerInventory};
        let dir = tempfile::tempdir().unwrap();
        let (mut app, mut server, pos) =
            Harness::action_scene(dir.path(), None);
        let content = Arc::clone(&app.world().resource::<ClientContent>().0);
        let stack = |code: &str| {
            let item = content.items.id(code).unwrap();
            ItemStack::fresh(item, 1, &content)
        };
        let mut packed =
            Inventory::builder().basket(stack("base:basket")).build();
        packed.hotbar[0] = stack("base:planks");
        packed.bag[3] = stack("base:stone");
        let mut players = server.world_mut().query::<&mut PlayerInventory>();
        let mut owner = players.single_mut(server.world_mut()).unwrap();
        owner.mode = GameMode::Survival;
        owner.inventory = packed.clone();
        let mut local = app.world_mut().resource_mut::<ClientInventory>();
        local.mode = GameMode::Survival;
        local.inventory = packed;
        Harness::press_key(&mut app, KeyCode::KeyB);
        app.update();
        // The contents leave with the key, and the hand keeps what it holds.
        let mut left = Inventory::default();
        left.hotbar[0] = stack("base:planks");
        let local = app.world().resource::<ClientInventory>();
        assert_eq!(local.inventory, left);
        for _ in 0..3 {
            server.update();
            app.update();
        }
        let owner = players.single(server.world()).unwrap();
        assert_eq!(owner.inventory, left);
        assert_eq!(app.world().resource::<ClientInventory>().inventory, left);
        let chunks = server.world().resource::<ChunkMap>();
        let basket = content.blocks.id("base:basket").unwrap();
        assert_eq!(chunks.cell(pos), Some(basket.into()));
        let chest = chunks.0[&pos.chunk()].chests[&pos.local()];
        assert_eq!(chest.0[3], stack("base:stone"));
        // Without a basket the key does nothing.
        Harness::release_key(&mut app, KeyCode::KeyB);
        app.update();
        app.world_mut()
            .resource_mut::<Messages<PlaceBlock>>()
            .clear();
        Harness::press_key(&mut app, KeyCode::KeyB);
        app.update();
        assert!(app.world().resource::<Messages<PlaceBlock>>().is_empty());
    }

    /// Send real clicks to a local server and compare both hands before and after its reply.
    #[test]
    fn offhand_prediction_matches_the_server() {
        use crate::{ClientChunks, tests::Harness};
        use voxelith_core::{Face, HeldSlot::Offhand};
        use voxelith_server::{ChunkMap, PlayerInventory, WorldSave};
        let dir = tempfile::tempdir().unwrap();
        let (mut app, mut server, pos) = Harness::placement_scene(dir.path());
        let position = server.world().resource::<WorldSave>().spawn();
        let support = BlockPos(pos.0 - IVec3::Y);
        let mut state =
            SystemState::<(Interaction<'_, '_>, TerrainQuery<'_>)>::new(
                app.world_mut(),
            );
        let mut players = server.world_mut().query::<&mut PlayerInventory>();
        let content = &app.world().resource::<ClientContent>().0;
        let stack = |code| {
            ItemStack::fresh(content.items.id(code).unwrap(), 2, content)
        };
        let torch = stack("base:torch");
        let granite = stack("base:granite");
        let solid = content.blocks.id("base:granite").unwrap();
        let lit = content.blocks.id("base:torch").unwrap();
        let mut pose = Harness::pose();
        pose.position = position;
        let hit = Some(RayHit {
            pos: support,
            face: Face::Up,
        });
        // Test rejection against solid granite before lighting the final torch. Replacing
        // a live torch through the fixture would bypass the server's active fire index.
        for (mode, hand, occupied) in [
            (GameMode::Survival, Offhand, false),
            (GameMode::Survival, Offhand, true),
            (GameMode::Creative, Offhand, false),
            (GameMode::Survival, Hotbar(2), true),
            (GameMode::Survival, Hotbar(2), false),
        ] {
            let mut inventory =
                Inventory::builder().selected(2).offhand(granite).build();
            inventory.hotbar[2] = if hand == Offhand { None } else { torch };
            let mut owner = players.single_mut(server.world_mut()).unwrap();
            owner.inventory = inventory.clone();
            owner.mode = mode;
            let mut chunks = server.world_mut().resource_mut::<ChunkMap>();
            let old = if occupied { solid } else { BlockId::AIR };
            for (cell, block) in [(support, solid), (pos, old)] {
                chunks
                    .0
                    .get_mut(&cell.chunk())
                    .unwrap()
                    .set_environment(cell.local(), block);
            }
            // Use the same solid hit on both peers, even if the spawn contains snow.
            let world = app.world_mut();
            let mut chunks = world.resource_mut::<ClientChunks>();
            let cells = chunks.0.get_mut(&support.chunk()).unwrap();
            cells.set(support.local(), solid.into());
            // Replicon retains earlier sends. Observe this press without draining the transport.
            let mut sent = world
                .resource::<Messages<PlaceBlock>>()
                .get_cursor_current();
            let (mut input, terrain) = state.get_mut(world).unwrap();
            input.player.mode = mode;
            input.player.inventory = inventory.clone();
            input.target.update(hit, &terrain);
            input.right_click(
                hit,
                &pose,
                &terrain,
                Action::Use,
                Some(MouseButton::Right.into()),
            );
            let mut predicted = inventory.clone();
            if mode == GameMode::Survival {
                predicted.take_held(hand).unwrap();
            }
            assert_eq!(input.player.inventory, predicted);
            assert_eq!(
                sent.read(world.resource::<Messages<PlaceBlock>>())
                    .copied()
                    .collect::<Vec<_>>(),
                [PlaceBlock::builder()
                    .pos(pos)
                    .face(Face::Up)
                    .slot(hand)
                    .expected_item(inventory.held(hand).map(|s| s.item))
                    .build()]
            );
            // Select another slot after prediction, but before the server processes the edit.
            Harness::press_key(&mut app, KeyCode::Digit1);
            Harness::release_key(&mut app, KeyCode::Digit1);
            app.update();
            server.update();
            app.update();
            let mut expected = if occupied { inventory } else { predicted };
            expected.selected = 0;
            assert_eq!(
                players.single(server.world()).unwrap().inventory,
                expected
            );
            assert_eq!(
                app.world().resource::<ClientInventory>().inventory,
                expected
            );
            let actual = server.world().resource::<ChunkMap>().0[&pos.chunk()]
                .get(pos.local());
            assert_eq!(
                actual,
                if hand == Offhand || occupied {
                    solid
                } else {
                    lit
                }
            );
        }
    }

    /// Tie the request to the slot charged even if the player immediately switches away.
    #[test]
    fn placement_uses_predicted_slot() {
        use bevy::ecs::system::RunSystemOnce;
        use voxelith_core::{ChunkPos, Face};
        let mut session = Harness::new();
        session.block(ChunkPos(IVec3::ZERO), BlockId(1));
        session.0.update();
        let world = session.0.world_mut();
        world.init_resource::<Aim>();
        world.init_resource::<MiningProgress>();
        world.init_resource::<UseProgress>();
        let pos = BlockPos(IVec3::new(3, 4, 5));
        world
            .run_system_once(
                move |mut input: Interaction<'_, '_>,
                      terrain: TerrainQuery<'_>| {
                    let stack = Some(
                        ItemStack::builder().item(ItemId(1)).count(1).build(),
                    );
                    input.player.inventory.hotbar[0] = stack;
                    input.player.inventory.hotbar[4] = stack;
                    input.player.inventory.selected = 4;
                    let pose = PlayerPose::builder()
                        .position(pos.0.as_dvec3() + DVec3::Z * 3.)
                        .yaw(0.)
                        .pitch(0.)
                        .build();
                    let hit = RayHit {
                        pos,
                        face: Face::Up,
                    };
                    input.right_click(
                        Some(hit),
                        &pose,
                        &terrain,
                        Action::Use,
                        Some(MouseButton::Right.into()),
                    );
                    input.player.inventory.selected = 0;
                    assert_eq!(input.player.inventory.hotbar[0], stack);
                    assert_eq!(input.player.inventory.hotbar[4], None);
                },
            )
            .unwrap();
        let requests: Vec<_> = world
            .resource_mut::<Messages<PlaceBlock>>()
            .drain()
            .collect();
        assert_eq!(
            requests,
            [PlaceBlock::builder()
                .pos(BlockPos(pos.0 + IVec3::Y))
                .face(Face::Up)
                .slot(Hotbar(4))
                .expected_item(Some(ItemId(1)))
                .build()]
        );
    }

    /// One press sows every empty field that it passes, each of them once.
    #[test]
    fn a_held_button_sows_a_row() {
        use FieldEffect::Put;
        let mut session = Harness::field_scene("carrot-seeds");
        let field = |x: i32| Harness::FIELD + IVec3::X * x;
        for (button, target, expected) in [
            (None, field(0), None),
            (Some(true), field(0), Some(field(0))),
            // The answer has not come yet, and this seed is on its way.
            (None, field(0), None),
            (None, field(1), Some(field(1))),
            (None, field(1), None),
            // Another crop, stone and water are no place for a seed.
            (None, field(2) + IVec3::Y, None),
            (None, field(4) + IVec3::Y, None),
            (None, field(6), None),
            (None, field(7), Some(field(7))),
            (Some(false), field(0), None),
            (None, field(1), None),
        ] {
            let found = session.field_frame(button, target);
            let expected = expected.map(|soil| Put(soil + IVec3::Y));
            assert_eq!(found, Vec::from_iter(expected), "{target}");
        }
        let world = session.0.world();
        let left = world.resource::<ClientInventory>().inventory.hotbar[0];
        assert_eq!(left.unwrap().count, 5);
        // Another block in the hand must not go on where the seeds stopped.
        let mut session = Harness::field_scene("carrot-seeds");
        session.field_frame(Some(true), field(0));
        let world = session.0.world_mut();
        let content = &world.resource::<ClientContent>().0;
        let stone = content.items.id("base:granite").unwrap();
        let stone = ItemStack::fresh(stone, 8, content);
        world.resource_mut::<ClientInventory>().inventory.hotbar[0] = stone;
        assert_eq!(session.field_frame(None, field(1)), []);
        // Another slot ends it as well, even one with the same seeds or none, and coming
        // back needs a new click.
        for same in [true, false] {
            let mut session = Harness::field_scene("carrot-seeds");
            session.field_frame(Some(true), field(0));
            {
                let world = session.0.world_mut();
                let mut player = world.resource_mut::<ClientInventory>();
                let inventory = &mut player.inventory;
                if same {
                    inventory.hotbar[1] = inventory.hotbar[0];
                }
                inventory.selected = 1;
            }
            assert_eq!(session.field_frame(None, field(1)), []);
            let world = session.0.world_mut();
            world.resource_mut::<ClientInventory>().inventory.selected = 0;
            assert_eq!(session.field_frame(None, field(1)), []);
        }
    }
}
