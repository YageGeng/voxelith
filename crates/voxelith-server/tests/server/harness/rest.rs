//! Time, beds and what a night does to the players.
use bevy::{math::DVec3, prelude::*};
use voxelith_climate::{GameTime, Latitude, Season};
use voxelith_core::{BlockPos, DamageCause, GameMode};
use voxelith_protocol::{BedNotice, PlayerName, PlayerPose, Respawn};
use voxelith_server::{PlayerVitals, WorldClock};

use super::{HAND, Harness, TestWorld};

impl Harness {
    /// The first hour of a new world, six in the morning on the first of August.
    pub const START: f64 = 1518.;

    /// Make days short enough to wait for a morning, and start in the given hour.
    pub fn evening(players: usize, hour: f64) -> Self {
        Self::evening_of(10., players, hour)
    }

    /// Start in the given hour of a day with this many minutes.
    pub fn evening_of(minutes: f64, players: usize, hour: f64) -> Self {
        let mut save = TestWorld::new();
        let rules = save.0.creation.as_mut().expect("new world");
        rules.calendar.minutes_per_day = minutes;
        let mut h = Self::yard_in(save, players);
        // The jump is no meal missed.
        h.modes(GameMode::Creative);
        h.jump_to(hour);
        h.modes(GameMode::Survival);
        h
    }

    /// Switch all players.
    pub fn modes(&mut self, mode: GameMode) {
        for player in 0..self.clients.len() {
            self.player(player).mode = mode;
        }
    }

    /// Name a cell by its distance from the feet of a player at the spawn.
    pub fn near(&self, x: i32, y: i32, z: i32) -> BlockPos {
        BlockPos(self.spawn.floor().as_ivec3() + IVec3::new(x, y, z))
    }

    /// Put a bed next to the spawn, with its head in the north.
    pub fn make_bed(&mut self) -> BlockPos {
        // Spawns lie on a grid of 16, so both halves are in the chunk of the feet.
        let bed = self.near(2, 0, 1);
        for (code, z) in [("base:hay-bed", 0), ("base:hay-bed-head", -1)] {
            let id = self.id(code);
            // Both halves are known edits, which a restart has to bring back.
            let layer = self.layer_mut(bed);
            let pos = BlockPos(bed.0 + IVec3::Z * z);
            assert_eq!(pos.chunk(), bed.chunk(), "one file holds the bed");
            layer.set_edited(pos.local(), id);
        }
        bed
    }

    /// Click on the bed and wait for the answer.
    pub fn lie_down(&mut self, client: usize, bed: BlockPos) {
        self.interact(client, bed, HAND);
        self.pump(2);
    }

    /// Wait until a sleeper has seen the whole night pass, however many ticks that takes.
    pub fn sleep_in(&mut self, client: usize) {
        // Nothing passes before the screen has turned black.
        self.pump(38);
        let morning = Some(&BedNotice::Morning);
        self.pump_until(
            |h| h.received::<BedNotice>(client).last() == morning,
            200,
        );
    }

    /// Read the clock in hours.
    pub fn hours(&self) -> f64 {
        let clock = self.server.world().resource::<WorldClock>();
        clock.time().total_hours
    }

    /// Read where a player stands according to the server.
    pub fn feet(&mut self, client: usize) -> DVec3 {
        let world = self.server.world_mut();
        let name = format!("Player{client}");
        world
            .query::<(&PlayerName, &PlayerPose)>()
            .iter(world)
            .find(|(player, _)| player.0 == name)
            .expect("admitted player")
            .1
            .position
    }

    /// Kill the first player and send the body back, which takes a while if the land around a
    /// bed far away has to get ready first.
    pub fn die(&mut self) -> DVec3 {
        let world = self.server.world_mut();
        let mut players = world.query::<&mut PlayerVitals>();
        let mut state = players.single_mut(world).expect("only player");
        state.vitals.dead = Some(DamageCause::Fall);
        self.send(0, Respawn);
        self.pump(2);
        let alive = |h: &Self| {
            let world = h.server.world();
            let players = world.try_query::<&PlayerVitals>();
            let mut players = players.expect("players");
            let state = players.single(world).expect("only player");
            state.vitals.dead.is_none()
        };
        self.pump_until(alive, 600);
        self.feet(0)
    }

    /// Find the next hour from now on with this season around the spawn.
    pub fn next(&self, season: Season) -> f64 {
        let clock = self.server.world().resource::<WorldClock>();
        let north = Latitude::at(self.spawn.z as i32).hemisphere;
        let start = clock.time().total_hours.ceil();
        let hours = (0..10_000).map(|step| start + f64::from(step));
        let hour = hours.into_iter().find(|&total_hours| {
            let time = GameTime { total_hours };
            time.season(&clock.calendar(), north) == season
        });
        hour.expect("a year has all of them")
    }

    /// Let hours pass that the first player does not have to eat for, and look around then.
    pub fn leap(&mut self, hours: f64) {
        self.player(0).mode = GameMode::Creative;
        self.wait_hours(hours);
        self.player(0).mode = GameMode::Survival;
        // Whatever counts by the minute has to notice.
        self.pump(45);
    }

    /// Read the running clock.
    #[expect(clippy::cast_sign_loss, reason = "the clock starts at zero")]
    pub fn hour(&self) -> u32 {
        let clock = self
            .server
            .world()
            .resource::<voxelith_server::WorldClock>();
        clock.time().total_hours.floor() as u32
    }
}
