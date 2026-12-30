//! What the players hold, do and leave behind.
use bevy::{math::DVec3, prelude::*};
use voxelith_core::{
    BlockId, BlockPos, Face, HeldSlot, Inventory, ItemId, ItemStack, Vitals,
};
use voxelith_protocol::{
    DroppedItem, Interact, ItemPosition, MiningTarget, PlaceBlock, PlayerMove,
    PlayerName, PlayerPose, Posture,
};
use voxelith_server::{DropSpawn, ItemBody, PlayerInventory, PlayerVitals};

use super::{Harness, Inbox};

impl Harness {
    /// Resolve a test client by name so entity ordering never picks another owner.
    pub fn player(&mut self, client: usize) -> Mut<'_, PlayerInventory> {
        let world = self.server.world_mut();
        let name = format!("Player{client}");
        world
            .query::<(&PlayerName, &mut PlayerInventory)>()
            .iter_mut(world)
            .find(|(player, _)| player.0 == name)
            .expect("admitted player")
            .1
    }

    /// Reach the live meters of the only player, before any replication.
    pub fn survival(&mut self) -> Mut<'_, PlayerVitals> {
        let world = self.server.world_mut();
        world
            .query::<&mut PlayerVitals>()
            .single_mut(world)
            .expect("one survival player")
    }

    /// Reach the vitals of a player by its number.
    pub fn vitals(&mut self, player: usize) -> &mut Vitals {
        let name = format!("Player{player}");
        let world = self.server.world_mut();
        let mut players = world.query::<(&PlayerName, &mut PlayerVitals)>();
        let mut found = players.iter_mut(world);
        let (_, state) = found.find(|(it, _)| it.0 == name).expect("player");
        &mut state.into_inner().vitals
    }

    /// Read how many uses the tool in the first slot of a player has left.
    pub fn uses(&mut self, player: usize) -> Option<u16> {
        self.player(player).inventory.hotbar[0]?.durability
    }

    /// Look up an item of the pack under test.
    pub fn item(&self, code: &str) -> ItemId {
        self.content.items.id(code).expect(code)
    }

    /// Make a stack of new items.
    pub fn stack(&self, code: &str, count: u16) -> ItemStack {
        ItemStack::fresh(self.item(code), count, &self.content).expect(code)
    }

    /// Return the hand populated by this fixture so placement names the same cell.
    pub fn equip(&mut self, client: usize, block: BlockId) -> HeldSlot {
        // A state-only block shifts the IDs of all later block items.
        // Preserve deliberately invalid IDs for the rejection tests.
        let item = match self.content.blocks.def(block) {
            Some(def) if !def.no_item => self
                .content
                .items
                .id(&def.code)
                .expect("placeable block item"),
            Some(_) => ItemId(0),
            None => ItemId(block.0),
        };
        self.player(client).inventory.hotbar[0] =
            Some(ItemStack::builder().item(item).count(1).build());
        HeldSlot::Hotbar(0)
    }

    /// Put a fresh stack in the first hotbar slot without predicting a server edit.
    pub fn in_hand(
        &mut self,
        player: usize,
        code: &str,
        count: u16,
    ) -> ItemStack {
        let stack = self.stack(code, count);
        self.player(player).inventory.hotbar[0] = Some(stack);
        stack
    }

    /// Place a block with a click on the ground below it.
    pub fn place(
        &mut self,
        client: usize,
        pos: BlockPos,
        slot: HeldSlot,
    ) -> PlaceBlock {
        self.place_on(client, pos, Face::Up, slot)
    }

    /// Capture the item at send time so a later inventory edit cannot change this placement.
    pub fn place_on(
        &mut self,
        client: usize,
        pos: BlockPos,
        face: Face,
        slot: HeldSlot,
    ) -> PlaceBlock {
        let expected_item =
            self.player(client).inventory.held(slot).map(|s| s.item);
        let request = PlaceBlock::builder()
            .pos(pos)
            .face(face)
            .slot(slot)
            .expected_item(expected_item)
            .build();
        self.send(client, request);
        request
    }

    /// Record the current item, including empty-hand clicks on a rack or a bush.
    pub fn interact(&mut self, client: usize, pos: BlockPos, slot: HeldSlot) {
        let expected_item =
            self.player(client).inventory.held(slot).map(|s| s.item);
        let careful = self.pose(client).posture == Posture::Sneaking;
        self.send(
            client,
            Interact::builder()
                .pos(pos)
                .slot(slot)
                .expected_item(expected_item)
                .careful(careful)
                .build(),
        );
    }

    /// Move through the normal unreliable channel and await the server tick.
    pub fn move_to(&mut self, position: DVec3) {
        self.send(
            0,
            PlayerMove(
                PlayerPose::builder()
                    .position(position)
                    .yaw(0.25)
                    .pitch(-0.5)
                    .build(),
            ),
        );
        self.pump(2);
    }

    /// Place the only player without walking there or checking collisions.
    pub fn move_player(&mut self, position: DVec3) {
        let world = self.server.world_mut();
        world
            .query::<&mut PlayerPose>()
            .single_mut(world)
            .expect("single active player")
            .position = position;
    }

    /// Borrow where a player stands and looks.
    pub fn pose(&mut self, player: usize) -> Mut<'_, PlayerPose> {
        let world = self.server.world_mut();
        let name = format!("Player{player}");
        let mut poses = world.query::<(&PlayerName, &mut PlayerPose)>();
        let mut poses = poses.iter_mut(world);
        poses.find(|(it, _)| it.0 == name).expect("player").1
    }

    /// Place any player without walking there, looking level in this direction. A bent body
    /// stays low.
    pub fn face(&mut self, client: usize, position: DVec3, yaw: f32) {
        let mut pose = self.pose(client);
        pose.position = position;
        (pose.yaw, pose.pitch) = (yaw, 0.);
    }

    /// Break a cell with whatever the first player holds, for as long as it takes.
    pub fn break_down(&mut self, pos: BlockPos) {
        let block = self.cell(pos).occupant();
        self.send(0, MiningTarget::from(Some(pos)));
        for _ in 0..100 {
            self.pump(1);
            if self.cell(pos).occupant() != block {
                break;
            }
        }
        self.send(0, MiningTarget::from(None));
        self.pump(2);
        assert_ne!(self.cell(pos).occupant(), block, "still at {pos:?}");
    }

    /// Read all server-side spawn requests across the simulated ticks.
    pub fn drops(&self) -> &[DropSpawn] {
        &self.server.world().resource::<Inbox<DropSpawn>>().0
    }

    /// List the code and count of everything that fell out so far.
    pub fn spilled(&self) -> Vec<(&str, u16)> {
        self.drops()
            .iter()
            .map(|drop| {
                let def = self.content.items.def(drop.stack.item);
                let code = def.expect("dropped item").code.as_str();
                (code, drop.stack.count)
            })
            .collect()
    }
}

impl Harness {
    /// Inspect live entities including the server-only clock.
    pub fn ground_items(&mut self) -> Vec<(DVec3, ItemStack, f32)> {
        let world = self.server.world_mut();
        world
            .query::<(&ItemPosition, &DroppedItem, &ItemBody)>()
            .iter(world)
            .map(|(p, item, body)| (p.0, item.stack, body.age.as_secs_f32()))
            .collect()
    }

    /// Put a basket with worn tools and old food in it onto a player's back.
    pub fn pack_basket(&mut self, client: usize) -> Inventory {
        let mut axe = self.stack("base:stone-axe", 1);
        axe.durability = Some(3);
        let mut food = self.stack("base:bolete", 4);
        food.spoil = Some(77);
        let basket = self.stack("base:basket", 1);
        let mut player = self.player(client);
        player.inventory.basket = Some(basket);
        player.inventory.bag[0] = Some(axe);
        player.inventory.bag[11] = Some(food);
        player.inventory.clone()
    }
}
