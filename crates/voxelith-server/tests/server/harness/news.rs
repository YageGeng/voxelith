//! What the handbook and the notes on play know.
use bevy::prelude::Mut;
use voxelith_core::{Deeds, InventoryAction};
use voxelith_protocol::{InventoryRequest, Noise, Progress, WorldNoise};
use voxelith_server::WorldRules;

use super::Harness;

impl Harness {
    /// Change the rules of the open world.
    pub fn rules(&mut self) -> Mut<'_, WorldRules> {
        self.server.world_mut().resource_mut()
    }

    /// Count the noises of one kind that the first player has heard.
    pub fn heard(&self, noise: Noise) -> usize {
        let noises = self.received::<WorldNoise>(0).iter();
        noises.filter(|it| it.noise == noise).count()
    }

    /// Read the last news about the deeds of the first player.
    pub fn deeds(&self) -> Deeds {
        let news = self.received::<Progress>(0);
        news.last().expect("news on arrival").0.clone()
    }

    /// Tell whether the first player sees a goal of the guide about processing ticked off.
    pub fn reached(&self, goal: &str) -> bool {
        let guides = &self.content.handbook.guides;
        let guide = guides.iter().find(|it| it.code == "base:processing");
        let mut goals = guide.expect("bundled guide").goals.iter();
        let goal = goals.find(|it| it.code == goal).expect("known goal");
        goal.is_met(&self.deeds())
    }

    /// Make the server look at an inventory that a test has changed behind its back.
    pub fn refresh(&mut self) {
        self.act(InventoryAction::Select(0));
    }

    /// Send one inventory action and wait for it.
    pub fn act(&mut self, action: InventoryAction) {
        let seq = 1;
        let chest = None;
        self.send(0, InventoryRequest { seq, action, chest });
        self.pump(2);
    }
}
