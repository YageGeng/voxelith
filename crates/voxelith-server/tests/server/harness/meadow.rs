//! A flat meadow with a few animals, how to get close to them, and what the disk knows.
use std::{fs, time::Duration};

use bevy::{math::DVec3, prelude::*};
use voxelith_core::{
    BlockId, BlockPos, CELL_COUNT, CHUNK_LAYERS, Chunk, ChunkPos, ColumnPos,
    Content, DamageCause, Fauna, Feat, GameMode, HeldSlot::Hotbar, Herd,
    Individual, LocalIndex, Plight, Sex,
};
use voxelith_protocol::{
    AnimalAct, AnimalCare, AnimalLook, AnimalPose, Hold, HoldUse, Hurt, Pause,
    PlayerPose, Posture, Progress,
};
use voxelith_server::{PlayerSave, ServerConfig, WorldClock};

use super::{Harness, TestWorld};

/// Noon of the third day.
pub const NOON: f64 = 60.;

/// What a client can tell about one animal.
#[derive(Clone, Debug)]
pub struct Seen {
    pub species: String,
    pub at: DVec3,
    pub act: AnimalAct,
}

impl TestWorld {
    /// Locate the file with the herds of a column.
    pub fn herd_path(&self, column: ColumnPos) -> std::path::PathBuf {
        let IVec2 { x, y } = column.0;
        self.0.world_dir.join(format!("wildlife/{x}_{y}.bin"))
    }

    /// Read the herds that the server has left in a file.
    pub fn herds(&self, column: ColumnPos, content: &Content) -> Vec<Herd> {
        self.fauna(column, content).herds
    }

    /// Read everything alive that the server has left in a file.
    pub fn fauna(&self, column: ColumnPos, content: &Content) -> Fauna {
        let bytes = fs::read(self.herd_path(column)).expect("saved animals");
        Fauna::from_saved_bytes(&bytes, column, content).expect("valid")
    }

    /// Write a file with these herds and nothing else.
    pub fn write_herds(
        &self,
        column: ColumnPos,
        herds: Vec<Herd>,
        content: &Content,
    ) {
        let fauna = Fauna {
            herds,
            ..Fauna::default()
        };
        fs::write(self.herd_path(column), fauna.to_saved_bytes(content))
            .expect("animals");
    }
}

impl Harness {
    /// So many animals are awake at most.
    pub const CROWD: usize = 256;
    /// The middle of a pen, a few blocks north of the player.
    pub const PEN: DVec3 = DVec3::new(0., 0., -5.);

    /// Open a flat meadow with exactly these animals, each a number of blocks from the
    /// spawn. The hour counts from the start of the world.
    pub fn meadow(
        hour: f64,
        players: usize,
        herds: &[(&str, &[DVec3])],
    ) -> Self {
        Self::meadow_with(hour, players, herds, |_| {})
    }

    /// Open the same meadow after a last change of every animal.
    pub fn meadow_with(
        hour: f64,
        players: usize,
        herds: &[(&str, &[DVec3])],
        change: impl Fn(&mut Individual),
    ) -> Self {
        Self::meadow_of(hour, players, herds, |herd| {
            herd.animals.iter_mut().for_each(&change);
        })
    }

    /// Open the same meadow after a last change of every herd. A trap that holds somebody
    /// is there, too, and the animal belongs to the column of the trap.
    pub fn meadow_of(
        hour: f64,
        players: usize,
        herds: &[(&str, &[DVec3])],
        change: impl Fn(&mut Herd),
    ) -> Self {
        Self::meadow_in(TestWorld::new(), hour, players, herds, change)
    }

    /// Open the same meadow in a world that has a pack of its own.
    pub fn meadow_in(
        mut save: TestWorld,
        hour: f64,
        players: usize,
        herds: &[(&str, &[DVec3])],
        change: impl Fn(&mut Herd),
    ) -> Self {
        save.0.view_radius = 2;
        let content = save.content();
        let files = save.files().expect("new world");
        let spawn = files.spawn();
        drop(files);
        let start = save
            .metadata()
            .get("total_hours")
            .and_then(serde_json::Value::as_f64)
            .expect("hour");
        let now = start + hour;
        save.set_hour(now);
        let home = BlockPos::from(spawn);
        let center = home.column();
        // The layer of the ground, which has soil below it and air above.
        let ground = home.chunk().0.y;
        let soil = content.blocks.id("base:soil-medium").expect("soil");
        let reach = 7;
        for x in -reach..=reach {
            for z in -reach..=reach {
                let column = center + IVec2::new(x, z);
                save.write_herds(column, Vec::new(), &content);
                if x.abs().max(z.abs()) > 2 {
                    continue;
                }
                for y in 0..CHUNK_LAYERS {
                    let layer = ChunkPos(IVec3::new(column.x, y, column.y));
                    let block = if y < ground { soil } else { BlockId::AIR };
                    let mut chunk = Chunk::uniform(block);
                    if y == ground {
                        for index in 0..CELL_COUNT {
                            let index = LocalIndex(index as u16);
                            if layer.block(index).0.y < home.0.y {
                                chunk.set_edited(index, soil);
                            }
                        }
                    }
                    chunk.saved_time = now;
                    save.write_chunk(layer, &chunk, &content);
                }
            }
        }
        let mut rng = fastrand::Rng::with_seed(7);
        let mut herds: Vec<_> = herds
            .iter()
            .map(|(species, places)| {
                let species = content.animals.id(species).expect(species);
                let def = content.animals.def(species).expect("animal");
                let animals = places.iter().map(|place| {
                    let mut own = Individual::wild(
                        def,
                        spawn + *place,
                        now,
                        1.,
                        &mut rng,
                    );
                    own.born = now - 10_000.;
                    own.weight = 1.;
                    own
                });
                let mut herd = Herd::builder()
                    .species(species)
                    .home(home)
                    .room(places.len() as u8)
                    .stock(places.len() as f64)
                    .hour(now)
                    .animals(animals.collect())
                    .build();
                change(&mut herd);
                herd
            })
            .collect();
        let shut = content.blocks.id("base:cage-trap-shut").expect("trap");
        for own in herds.iter().flat_map(|herd| &herd.animals) {
            if let Plight::Trapped { trap, .. } = own.plight {
                save.edit_chunk(trap.chunk(), &content, |chunk| {
                    chunk.set_edited(trap.local(), shut);
                });
            }
        }
        let count: usize = herds.iter().map(|herd| herd.animals.len()).sum();
        let mut strays: Vec<Herd> = Vec::new();
        for herd in &mut herds {
            for own in std::mem::take(&mut herd.animals) {
                let Plight::Trapped { trap, .. } = own.plight else {
                    herd.animals.push(own);
                    continue;
                };
                herd.room -= herd.room.min(1);
                herd.lose_one();
                let column = trap.column();
                let same = strays.iter_mut().find(|it| {
                    it.species == herd.species && it.home.column() == column
                });
                if let Some(same) = same {
                    same.animals.push(own);
                    continue;
                }
                let stray = Herd::builder()
                    .species(herd.species)
                    .home(trap)
                    .room(0)
                    .stock(0.)
                    .hour(herd.hour)
                    .animals(vec![own]);
                strays.push(stray.build());
            }
        }
        // Without any animal of its own the land would soon have others.
        herds.retain(|herd| herd.is_wild() || !herd.animals.is_empty());
        herds.extend(strays);
        for x in -2..=2 {
            for z in -2..=2 {
                let column = center + IVec2::new(x, z);
                let here = |herd: &&Herd| herd.home.column() == column;
                let here = herds.iter().filter(here).cloned().collect();
                save.write_herds(column, here, &content);
            }
        }
        for player in 0..players {
            // Nobody minds a builder, so every test starts with calm animals.
            let state = PlayerSave::builder()
                .inventory(default())
                .game_mode(Some(GameMode::Creative))
                .born(0.)
                .last_spoil_hour(now as i64)
                .pose(
                    PlayerPose::builder()
                        .position(spawn)
                        .yaw(0.)
                        .pitch(0.)
                        .build(),
                )
                .build();
            let path = save.player_path(&format!("Player{player}"));
            fs::write(path, serde_json::to_vec(&state).expect("player"))
                .expect("player file");
        }
        let mut h = Self::enter(save, players);
        // More are never awake at once.
        if count <= Self::CROWD {
            h.pump_until(|h| h.animals().len() == count, 100);
        }
        h
    }

    /// Pause until everything is on the disk, read the file of the first player, and go on.
    pub fn saved(&mut self) -> PlayerSave {
        let player = self.save.player_path("Player0");
        self.server
            .world_mut()
            .resource_mut::<ServerConfig>()
            .pausable = true;
        fs::remove_file(&player).expect("player file");
        let hour = self.hours();
        self.send(0, Pause(true));
        self.pump(2);
        self.pump_until(|h| player.is_file() && h.save.is_younger(hour), 300);
        self.send(0, Pause(false));
        self.pump(3);
        let bytes = fs::read(player).expect("player file");
        serde_json::from_slice(&bytes).expect("valid player")
    }

    /// Name the column where everything begins.
    pub fn center(&self) -> ColumnPos {
        BlockPos::from(self.spawn).column()
    }

    /// Read all herds around the spawn from the disk.
    pub fn herds_on_disk(&self) -> Vec<Herd> {
        let near = (-2..=2).flat_map(|x| (-2..=2).map(move |z| (x, z)));
        near.flat_map(|(x, z)| {
            let column = self.center() + IVec2::new(x, z);
            self.save.herds(column, &self.content)
        })
        .collect()
    }

    /// List the animals as the server knows them.
    pub fn animals(&self) -> Vec<Seen> {
        Self::seen_in(self.server.world())
    }

    /// List the animals that one app knows.
    pub fn seen_in(world: &World) -> Vec<Seen> {
        let mut query = world
            .try_query::<(&AnimalLook, &AnimalPose, &AnimalAct)>()
            .expect("replicated components");
        query
            .iter(world)
            .map(|(look, pose, act)| Seen {
                species: look.species.to_string(),
                at: pose.position,
                act: *act,
            })
            .collect()
    }

    /// Become somebody whom animals mind, on foot or low.
    pub fn hunter(&mut self, player: usize, sneaks: bool) {
        self.pose(player).posture = if sneaks {
            Posture::Sneaking
        } else {
            Posture::Standing
        };
        // The speed has to be measured.
        self.pump(12);
        self.player(player).mode = GameMode::Survival;
    }

    /// Put the first player at this distance to the south of a place, with the eyes on it.
    pub fn face_from(&mut self, at: DVec3, distance: f64, fall: f64) {
        let position = DVec3::new(at.x, self.spawn.y, at.z + distance);
        self.face(0, position, 0.);
        let mut pose = self.pose(0);
        let rise = at.y + fall - pose.eye().y;
        pose.pitch = rise.atan2(distance) as f32;
    }

    /// Stay behind an animal for some ticks, with the eyes this far above its feet.
    /// Whatever flies there falls a little on its way.
    pub fn follow(
        &mut self,
        animal: usize,
        ticks: usize,
        distance: f64,
        up: f64,
    ) {
        for _ in 0..ticks {
            // A carcass is gone as soon as it is cut up.
            if let Some(found) = self.animals().get(animal) {
                self.face_from(found.at, distance, up);
            }
            self.pump(1);
        }
    }

    /// Hold the button with the first hotbar slot for some ticks and let go, with an
    /// animal in sight all the time.
    pub fn hold_at(
        &mut self,
        animal: usize,
        ticks: usize,
        distance: f64,
        up: f64,
    ) {
        self.send(
            0,
            HoldUse::Start(Hold {
                slot: Hotbar(0),
                target: None,
                press: 1,
            }),
        );
        self.follow(animal, ticks, distance, up);
        self.send(0, HoldUse::Release);
        self.follow(animal, 5, distance, up);
    }

    /// Stand beside one animal, which people keep or not, in survival mode.
    pub fn beside(
        hour: f64,
        (code, kept): (&str, bool),
        change: impl Fn(&mut Individual),
    ) -> Self {
        let herds = [(code, &[Harness::PEN][..])];
        let mut h = Self::meadow_of(hour, 1, &herds, |herd| {
            if kept {
                (herd.room, herd.stock) = (0, 0.);
            }
            herd.animals.iter_mut().for_each(&change);
        });
        h.player(0).mode = GameMode::Survival;
        h
    }

    /// Tie the only animal to a rope, which then goes into the other hand beside whatever the
    /// first one has held before.
    pub fn lead(&mut self) {
        let rope = self.stack("base:rope", 1);
        let tool = self.player(0).inventory.hotbar[0].replace(rope);
        self.hold_at(0, 25, 1.5, 0.5);
        let mut bags = self.player(0);
        let hands = &mut bags.inventory;
        hands.offhand = std::mem::replace(&mut hands.hotbar[0], tool);
        self.follow(0, 20, 1.5, 0.5);
    }

    /// Make a grown female that is tame, fat and calm.
    pub fn mother(own: &mut Individual) {
        own.sex = Sex::Female;
        own.generation = Individual::TAME;
    }

    /// Put a fence of this radius around the pen, with things on the ground inside.
    pub fn fence_in(&mut self, radius: i32, things: &[(IVec3, &str)]) {
        let middle = self.middle();
        for x in -radius..=radius {
            for z in -radius..=radius {
                if x.abs().max(z.abs()) == radius {
                    let at = BlockPos(middle.0 + IVec3::new(x, 0, z));
                    self.put_up(at, "base:fence-planks");
                }
            }
        }
        for &(offset, code) in things {
            self.put_up(BlockPos(middle.0 + offset), code);
        }
    }

    /// Measure so many ticks of the server, while some hours pass at once in every twentieth.
    /// Returns the median, the slowest hundredth and the slowest of them.
    pub fn spend(&mut self, hours: f64, count: usize) -> [Duration; 3] {
        let mut hour = self.server.world().resource::<WorldClock>().time();
        let mut ticks: Vec<_> = (0..count)
            .map(|tick| {
                self.clients.iter_mut().for_each(App::update);
                let start = std::time::Instant::now();
                if tick % 20 == 0 {
                    // The jump is a tick of its own, in which the hours pass.
                    hour.total_hours += hours;
                    self.jump_to(hour.total_hours);
                }
                self.server.update();
                start.elapsed()
            })
            .collect();
        ticks.sort_unstable();
        let at = |index: usize| ticks.get(index).copied().unwrap_or_default();
        [at(count / 2), at(count * 99 / 100), at(count - 1)]
    }

    /// Leave, and come back once all blocks and herds are on the disk.
    pub fn come_back(mut self) -> Self {
        self.saved();
        self.restart()
    }

    /// Name the cell in the middle of the pen.
    pub fn middle(&self) -> BlockPos {
        BlockPos::from(self.spawn + Harness::PEN)
    }

    /// Let some game hours pass at once.
    pub fn wait_hours(&mut self, hours: f64) {
        self.jump_to(self.hours() + hours);
        // The next roll call lets the pens catch up, and the one after it shows that.
        self.pump(45);
    }

    /// List how the animals fare, with their looks.
    pub fn cares(&self) -> Vec<(AnimalLook, AnimalCare, DVec3)> {
        let world = self.server.world();
        let mut query = world
            .try_query::<(&AnimalLook, &AnimalCare, &AnimalPose)>()
            .expect("replicated components");
        let found = query.iter(world);
        found
            .map(|(look, care, pose)| (look.clone(), *care, pose.position))
            .collect()
    }

    /// Tell how the only animal fares.
    pub fn care(&self) -> AnimalCare {
        self.cares().first().expect("one animal").1
    }

    /// Read all herds of the kept or of the wild animals around the spawn from the disk.
    pub fn stabled(&self, wild: bool) -> Vec<Herd> {
        let mut herds = self.herds_on_disk();
        herds.retain(|it| it.is_wild() == wild && !it.animals.is_empty());
        herds
    }

    /// List what the first player has been praised for.
    pub fn praise(&self) -> Vec<Feat> {
        let news = self.received::<Progress>(0).iter();
        news.flat_map(|it| it.0.feats.iter().copied()).collect()
    }

    /// Do something to an animal at this distance to the south of it, with the eyes this far
    /// above its feet. The server hears of it in the very next tick, so the animal can take
    /// only one step until then.
    pub fn act_on<T: Message>(
        &mut self,
        animal: usize,
        [distance, up]: [f64; 2],
        act: impl FnOnce(PlayerPose) -> T,
    ) {
        let at = self.animals().get(animal).expect("an animal").at;
        self.face_from(at, distance, up);
        let act = act(*self.pose(0));
        self.send(0, act);
        self.clients.first_mut().expect("a client").update();
        self.pump(1);
    }

    /// Count the hits of one kind that the first player has heard of.
    pub fn hits(&self, cause: DamageCause) -> usize {
        let hurt = self.received::<Hurt>(0).iter();
        hurt.filter(|it| it.cause == cause).count()
    }

    /// Count the bites that the first player got from one species.
    pub fn bites(&self, species: &str) -> usize {
        self.hits(DamageCause::Bite(species.into()))
    }
}
