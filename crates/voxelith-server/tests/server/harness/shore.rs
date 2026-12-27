//! A cold shore at a known place, for snow, ice and the plants below them.
use std::fs;

use bevy::prelude::*;
use voxelith_core::{BlockId, Chunk, ChunkPos, Content, GameMode, LocalIndex};
use voxelith_protocol::{BlockBatch, BlockChanged, MiningTarget, PlayerPose};
use voxelith_server::{ChunkMap, PlayerSave, WorldRules};

use super::{Harness, TestWorld};

impl TestWorld {
    // The same winter freezes the lake and buries the plants on its shore.
    pub const WINTER: f64 = 2700.;
    // Vegetation tests use this same exposed site and its summer baseline.
    pub const SUMMER: f64 = 3996.;
    pub const SHORE: ChunkPos = ChunkPos(IVec3::new(16, 5, -320));
    pub const TALL: LocalIndex = LocalIndex::new(2, 1, 0);
    pub const LOWER: LocalIndex = LocalIndex::new(3, 1, 0);
    pub const UPPER: LocalIndex = LocalIndex::new(3, 2, 0);
    // Seed 42 gives both plots a snowfall, deeper snow and then a thaw.
    pub const LIGHT_SNOW: f64 = 4590.;
    pub const DEEP_SNOW: f64 = 4615.;
    pub const THAW: f64 = 6588.;

    /// Put the viewer near a known cold site, optionally with an edited shoreline.
    pub fn winter(shore: bool) -> Self {
        Self::new().lake(Self::WINTER, shore.then_some(&[]), None)
    }

    /// Save both grass plots in summer before the first server admission.
    pub fn planted_shore() -> Self {
        Self::new().lake(
            Self::SUMMER,
            Some(&[
                (LocalIndex::new(2, 0, 0), "base:soil-medium-grass"),
                (LocalIndex::new(3, 0, 0), "base:soil-medium-grass"),
                (Self::TALL, "base:grass-tall"),
                (Self::LOWER, "base:grass-double-lower"),
                (Self::UPPER, "base:grass-double-upper"),
            ]),
            // Skip hunger during season jumps, including after a reload.
            Some(GameMode::Creative),
        )
    }

    /// Seed the shore using this world's pack so custom attachments keep their IDs.
    pub fn lake(
        mut self,
        hour: f64,
        shore: Option<&[(LocalIndex, &str)]>,
        mode: Option<GameMode>,
    ) -> Self {
        // Pin the winter site through the new-world parameters.
        self.0.creation =
            Some(WorldRules::builder().name("winter".into()).seed(42).build());
        // Match the block IDs assigned at server startup.
        let content =
            Content::load(&self.0.content_root).expect("load shore blocks");
        let block = |code| content.blocks.id(code).expect(code);
        self.files().expect("create cold world");
        self.set_hour(hour);
        // Seed the player file directly so production writes always go through SaveQueue.
        fs::write(
            self.player_path("Player0"),
            serde_json::to_vec(
                &PlayerSave::builder()
                    .inventory(default())
                    .game_mode(mode)
                    // Match player and world time at either starting season.
                    .born(0.)
                    .last_spoil_hour(hour as i64)
                    .pose(
                        PlayerPose::builder()
                            .position(
                                Self::SHORE
                                    .block(LocalIndex::new(3, 3, 2))
                                    .0
                                    .as_dvec3(),
                            )
                            .yaw(0.)
                            .pitch(0.)
                            .build(),
                    )
                    .build(),
            )
            .expect("serialize shore pose"),
        )
        .expect("place player by shore");
        if let Some(plot) = shore {
            // Control every possible roof above the site, retaining generated depths.
            let mut layer = Chunk::uniform(BlockId::AIR);
            for x in 0..8 {
                let index = LocalIndex::new(x, 0, 0);
                layer.set_environment(index, block("base:granite"));
            }
            for (x, y, code) in [
                (0, 0, "base:water-fresh"),
                (1, 0, "base:water-fresh"),
                (5, 5, "base:planks"),
                // Leave two occupied overlay cells in the winter fixture.
                (6, 1, "base:loose-stones"),
                (7, 1, "base:loose-sticks"),
            ] {
                layer.set_environment(LocalIndex::new(x, y, 0), block(code));
            }
            // Install plot overrides in the same shoreline snapshot as their supports.
            for &(index, code) in plot {
                layer.set_environment(index, block(code));
            }
            layer.saved_time = hour;
            self.write_chunk(Self::SHORE, &layer, &content);
            for pos in ChunkPos::column_layers(Self::SHORE.0.xz()).skip(6) {
                self.write_chunk(pos, &Chunk::uniform(BlockId::AIR), &content);
            }
        }
        self
    }
}

impl Harness {
    /// Read the live layer after a checked change.
    pub fn shore(&self) -> &Chunk {
        self.layer(TestWorld::SHORE.origin())
    }

    /// Drive a real player edit through the transport and await its acknowledgement.
    pub fn shore_edit(&mut self, index: LocalIndex, place: Option<BlockId>) {
        let pos = TestWorld::SHORE.block(index);
        if let Some(block) = place {
            // Keep the placement bound to its fixture across seasonal changes.
            let slot = self.equip(0, block);
            self.place(0, pos, slot);
        } else {
            self.send(0, MiningTarget(Some(pos)));
        }
        self.pump_until(
            |h| {
                h.received::<BlockChanged>(0)
                    .iter()
                    .any(|change| change.pos == pos)
            },
            30,
        );
        assert!(self.shore().dirty);
    }

    /// Wait for the departure writer to finish saving the shoreline before reopening.
    pub fn unload_shore(&mut self) {
        // Players are written after chunks in the same departure batch.
        let player = self.save.player_path("Player0");
        fs::remove_file(&player).expect("remove previous player snapshot");
        self.clients.clear();
        self.pump_until(|_| player.exists(), 300);
        assert!(self.server.world().resource::<ChunkMap>().0.is_empty());
    }

    /// Let the hourly job bury, freeze or thaw the shore at a later hour.
    pub fn advance_shore_to(&mut self, hour: f64) {
        let before = self.received::<BlockBatch>(0).len();
        self.jump_to(hour);
        self.pump_until(
            |h| {
                h.received::<BlockBatch>(0)
                    .iter()
                    .skip(before)
                    .any(|batch| batch.chunk == TestWorld::SHORE)
            },
            300,
        );
    }
}
