use std::{collections::HashSet, fs, time::Duration};

use bevy::prelude::*;
use voxelith_climate::CalendarConfig;
use voxelith_core::{
    BlockId, BlockPos, Chunk, ChunkPos, Content, GameMode, LocalIndex,
};
use voxelith_protocol::{
    BlockBatch, BlockChanged, ChunkData, MiningTarget, PROTOCOL_VERSION,
    PlayerPose,
};
use voxelith_server::{ChunkMap, PlayerSave, WorldSave};

use super::harness::{Harness, TestWorld};

impl TestWorld {
    // The same winter freezes the lake and buries the plants on its shore.
    pub(super) const WINTER: f64 = 2700.;
    // Vegetation tests use this same exposed site and its summer baseline.
    pub(super) const SUMMER: f64 = 3996.;
    pub(super) const SHORE: ChunkPos = ChunkPos(IVec3::new(16, 5, -320));
    pub(super) const TALL: LocalIndex = LocalIndex::new(2, 1, 0);
    pub(super) const LOWER: LocalIndex = LocalIndex::new(3, 1, 0);
    pub(super) const UPPER: LocalIndex = LocalIndex::new(3, 2, 0);
    // Seed 42 gives both plots a snowfall, deeper snow and then a thaw.
    pub(super) const LIGHT_SNOW: f64 = 4590.;
    pub(super) const DEEP_SNOW: f64 = 4615.;
    pub(super) const THAW: f64 = 6588.;

    /// Put the viewer near a known cold site, optionally with an edited shoreline.
    pub(super) fn winter(shore: bool) -> Self {
        Self::new().lake(Self::WINTER, shore.then_some(&[]), None)
    }

    /// Save both grass plots in summer before the first server admission.
    pub(super) fn planted_shore() -> Self {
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
    pub(super) fn lake(
        mut self,
        hour: f64,
        shore: Option<&[(LocalIndex, &str)]>,
        mode: Option<GameMode>,
    ) -> Self {
        // Pin the winter site through the new-world parameters.
        self.0.creation = Some(
            voxelith_server::WorldCreation::builder()
                .name("winter".into())
                .seed(42)
                .build(),
        );
        // Match the block IDs assigned at server startup.
        let content =
            Content::load(&self.0.content_root).expect("load shore blocks");
        let registry = &content.blocks;
        let (save, _) = WorldSave::open_or_create(&self.0, registry)
            .expect("create cold world");
        let mut meta = self.metadata();
        *meta.get_mut("total_hours").expect("world time") = hour.into();
        self.write_metadata(&meta);
        // Seed the player file directly so production writes always go through SaveQueue.
        fs::write(
            self.0.world_dir.join("players/Player0.json"),
            // Use fresh v6 meters for the shoreline observer.
            serde_json::to_vec(
                &PlayerSave::builder()
                    .inventory(default())
                    .game_mode(mode)
                    // Match player and world time at either starting season.
                    .last_spoil_hour(hour as i64)
                    .pose(PlayerPose {
                        position: Self::SHORE
                            .block(LocalIndex::new(3, 3, 2))
                            .0
                            .as_dvec3(),
                        yaw: 0.,
                        pitch: 0.,
                    })
                    .build(),
            )
            .expect("serialize shore pose"),
        )
        .expect("place player by shore");
        if let Some(plot) = shore {
            // Control every possible roof above the site, retaining generated depths.
            let mut layer = Chunk::uniform(BlockId::AIR);
            for x in 0..8 {
                layer.set_environment(
                    LocalIndex::new(x, 0, 0),
                    registry.id("base:granite").expect("granite"),
                );
            }
            for (x, y, code) in [
                (0, 0, "base:water-fresh"),
                (1, 0, "base:water-fresh"),
                (5, 5, "base:planks"),
                // Leave two occupied overlay cells in the winter fixture.
                (6, 1, "base:loose-stones"),
                (7, 1, "base:loose-sticks"),
            ] {
                layer.set_environment(
                    LocalIndex::new(x, y, 0),
                    registry.id(code).expect("shore block"),
                );
            }
            // Install plot overrides in the same shoreline snapshot as their supports.
            for &(index, code) in plot {
                layer.set_environment(
                    index,
                    registry.id(code).expect("plot block"),
                );
            }
            layer.saved_time = hour;
            save.save_chunk(Self::SHORE, &layer, &content)
                .expect("save shoreline");
            for pos in ChunkPos::column_layers(Self::SHORE.0.xz()).skip(6) {
                save.save_chunk(pos, &Chunk::uniform(BlockId::AIR), &content)
                    .expect("clear upper layer");
            }
        }
        self
    }
}

impl Harness {
    /// Wait for all subscriptions so hourly checks exercise deltas, not late snapshots.
    pub(super) fn at_lake(save: TestWorld) -> Self {
        let mut h = Self::open(save, 1);
        h.hello(0, PROTOCOL_VERSION);
        h.pump_until(
            |h| h.received::<ChunkData>(0).len() == Self::chunks_for(1),
            300,
        );
        h
    }

    /// Reload saved cells at an exact season without advancing through intermediate years.
    // Spoilage tests reuse this restart to skip offline hours.
    pub(super) fn reopen_at(self, hour: f64) -> Self {
        drop(self.server);
        // The writer can still replace world.json after the player file appears.
        self.save.wait_for_writer();
        let mut meta = self.save.metadata();
        *meta.get_mut("total_hours").expect("world time") = hour.into();
        self.save.write_metadata(&meta);
        Self::at_lake(self.save)
    }

    /// Read the live layer after a checked change.
    pub(super) fn shore(&self) -> &Chunk {
        self.server
            .world()
            .resource::<ChunkMap>()
            .0
            .get(&TestWorld::SHORE)
            .expect("resident shoreline")
    }

    /// Drive a real player edit through the transport and await its acknowledgement.
    pub(super) fn shore_edit(
        &mut self,
        index: LocalIndex,
        place: Option<BlockId>,
    ) {
        let pos = TestWorld::SHORE.block(index);
        // Both v5 operations must reach the original overlay edit path.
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
    pub(super) fn unload_shore(&mut self) {
        // Players are written after chunks in the same departure batch.
        let player = self.save.0.world_dir.join("players/Player0.json");
        fs::remove_file(&player).expect("remove previous player snapshot");
        self.clients.clear();
        self.pump_until(|_| player.exists(), 300);
        assert!(self.server.world().resource::<ChunkMap>().0.is_empty());
    }

    /// Force a visible hourly delta by clearing a controlled pair of snowy cells.
    fn snowfall(&mut self) {
        for x in [2, 3] {
            self.stamp(
                TestWorld::SHORE.block(LocalIndex::new(x, 1, 0)),
                BlockId::AIR,
            );
        }
        self.pump(Self::ticks(Duration::from_secs(120)));
        self.pump_until(
            |h| {
                h.received::<BlockBatch>(0)
                    .iter()
                    .any(|msg| msg.chunk == TestWorld::SHORE)
            },
            300,
        );
    }
}

/// The very first packet must reflect simulated winter without a follow-up edit.
#[test]
fn published_column_has_snow_in_winter() {
    let h = Harness::at_lake(TestWorld::winter(true));
    let storage = &h
        .received::<ChunkData>(0)
        .iter()
        .find(|msg| msg.pos == TestWorld::SHORE)
        .unwrap()
        .storage;
    let block = storage.get(LocalIndex::new(2, 1, 0));
    assert!(
        h.content
            .blocks
            .def(block)
            .unwrap()
            .code
            .starts_with("base:snow-layer-")
    );
    assert!(h.received::<BlockBatch>(0).is_empty());
}

/// Multiple cells in one layer must share an ordered delivery.
#[test]
fn hourly_update_sends_one_batch_per_chunk() {
    let mut h = Harness::at_lake(TestWorld::winter(true));
    h.snowfall();
    let mut seen = HashSet::new();
    for batch in h.received::<BlockBatch>(0) {
        assert!(seen.insert(batch.chunk));
        if batch.chunk == TestWorld::SHORE {
            for x in [2, 3] {
                let index = LocalIndex::new(x, 1, 0);
                assert_ne!(h.shore().get(index), BlockId::AIR);
                // Like the live cell, bare snow has no buried plant.
                assert!(
                    batch.changes.contains(&(index, h.shore().cell(index)))
                );
            }
        }
    }
    assert!(h.received::<BlockChanged>(0).is_empty());
}

/// Neither initial publication nor an hourly write should set the player flag.
#[test]
fn environment_changes_do_not_dirty_chunks() {
    let mut h = Harness::at_lake(TestWorld::winter(true));
    assert!(!h.shore().dirty);
    h.snowfall();
    assert!(
        h.server
            .world()
            .resource::<ChunkMap>()
            .0
            .values()
            .all(|c| !c.dirty)
    );
}

/// Snow on an unedited column must not create files on autosave or eviction.
#[test]
fn unedited_chunks_not_saved_after_snowfall() {
    let mut h = Harness::at_lake(TestWorld::winter(false));
    // Keep the high-altitude probe in the subscribed shore column.
    let mut pos = TestWorld::SHORE.origin();
    pos.0.y = 380;
    h.stamp(pos, h.content.blocks.id("base:granite").unwrap());
    let snow = BlockPos(pos.0 + IVec3::Y);
    h.stamp(snow, BlockId::AIR);
    h.pump(Harness::ticks(Duration::from_secs(120)));
    h.pump_until(
        |h| {
            h.received::<BlockBatch>(0).iter().any(|b| {
                // A new visible layer proves the hourly scan ran.
                b.chunk == snow.chunk()
                    && b.changes.iter().any(|&(i, cell)| {
                        i == snow.local() && cell.block != BlockId::AIR
                    })
            })
        },
        300,
    );
    // Wait for the departure write to finish before inspecting the directory.
    h.unload_shore();
    assert_eq!(
        fs::read_dir(h.save.0.world_dir.join("chunks"))
            .unwrap()
            .count(),
        0
    );
}

/// Old saved snow and seasonal ice thaw before clients receive a summer snapshot.
#[test]
fn rematerialised_after_reload_at_new_time() {
    let h = Harness::at_lake(TestWorld::winter(true));
    let snow = LocalIndex::new(2, 1, 0);
    let lake = LocalIndex::new(0, 0, 0);
    assert_ne!(h.shore().get(snow), BlockId::AIR);
    assert_eq!(
        h.shore().get(lake),
        h.content.blocks.id("base:lake-ice").unwrap()
    );
    h.server
        .world()
        .resource::<WorldSave>()
        .save_chunk(TestWorld::SHORE, h.shore(), &h.content)
        .unwrap();
    let h = h.reopen_at(TestWorld::SUMMER);
    assert_eq!(h.shore().get(snow), BlockId::AIR);
    assert_eq!(
        h.shore().get(lake),
        h.content.blocks.id("base:water-fresh").unwrap()
    );
}

/// A removal survives the actual save queue and decays when the season changes.
#[test]
fn snow_offset_persists_and_decays() {
    let mut h = Harness::at_lake(TestWorld::winter(true));
    let snow = LocalIndex::new(2, 1, 0);
    h.shore_edit(snow, None);
    let offsets = std::sync::Arc::clone(&h.shore().env_offsets);
    assert!(offsets[&snow].snow > 0.);
    assert_eq!(offsets[&snow].year, 2);
    h.clients.clear();
    h.pump_until(
        |h| {
            h.server
                .world()
                .resource::<WorldSave>()
                .load_chunk(TestWorld::SHORE, &h.content)
                .unwrap()
                .unwrap()
                .env_offsets
                == offsets
        },
        300,
    );
    let h = h.reopen_at(TestWorld::WINTER);
    assert_eq!(h.shore().env_offsets, offsets);
    assert_eq!(h.shore().get(snow), BlockId::AIR);
    let h = h.reopen_at(TestWorld::SUMMER);
    assert!(h.shore().env_offsets.is_empty());
}

/// A thaw without a second player edit must survive eviction and another winter.
#[test]
fn snow_offset_decay_persists_across_reload() {
    let mut h = Harness::at_lake(TestWorld::winter(true));
    let snow = LocalIndex::new(2, 1, 0);
    h.shore_edit(snow, None);
    h.unload_shore();
    let mut h = h.reopen_at(TestWorld::SUMMER);
    assert!(h.shore().env_offsets.is_empty());
    assert!(h.shore().dirty);
    h.unload_shore();
    let h = h.reopen_at(
        TestWorld::WINTER + CalendarConfig::default().hours_per_year(),
    );
    assert!(h.shore().env_offsets.is_empty());
    assert_ne!(h.shore().get(snow), BlockId::AIR);
}

/// A skipped thaw must not suppress snow after the previous calendar year leaves the replay window.
#[test]
fn stale_offset_expires_after_a_year() {
    let mut h = Harness::at_lake(TestWorld::winter(true));
    let snow = LocalIndex::new(2, 1, 0);
    h.shore_edit(snow, None);
    h.unload_shore();
    let h = h.reopen_at(
        TestWorld::WINTER + CalendarConfig::default().hours_per_year(),
    );
    assert!(h.shore().env_offsets.contains_key(&snow));
    let h = h.reopen_at(
        TestWorld::WINTER + 2. * CalendarConfig::default().hours_per_year(),
    );
    assert!(h.shore().env_offsets.is_empty());
    assert_ne!(h.shore().get(snow), BlockId::AIR);
    assert!(h.shore().dirty);
}

/// Breaking ice exposes water, which needs a new freeze after an intervening thaw.
#[test]
fn broken_lake_ice_stays_water_until_refreeze() {
    let mut h = Harness::at_lake(TestWorld::winter(true));
    let lake = LocalIndex::new(0, 0, 0);
    let water = h.content.blocks.id("base:water-fresh").unwrap();
    h.shore_edit(lake, None);
    assert_eq!(h.shore().get(lake), water);
    assert!(h.shore().env_offsets[&lake].ice > 0.);
    h.snowfall();
    assert_eq!(h.shore().get(lake), water);
    let h = h.reopen_at(TestWorld::SUMMER);
    assert!(h.shore().env_offsets.is_empty());
    h.server
        .world()
        .resource::<WorldSave>()
        .save_chunk(TestWorld::SHORE, h.shore(), &h.content)
        .unwrap();
    let h = h.reopen_at(
        TestWorld::WINTER + CalendarConfig::default().hours_per_year(),
    );
    assert_eq!(
        h.shore().get(lake),
        h.content.blocks.id("base:lake-ice").unwrap()
    );
}

/// A placement request at the snow cell must replace the overlay itself.
#[test]
fn placing_on_snow_layer_replaces_it() {
    let mut h = Harness::at_lake(TestWorld::winter(true));
    let snow = LocalIndex::new(2, 1, 0);
    assert_ne!(h.shore().get(snow), BlockId::AIR);
    let planks = h.content.blocks.id("base:planks").unwrap();
    h.shore_edit(snow, Some(planks));
    assert_eq!(h.shore().get(snow), planks);
}

/// An occupied cell directly above the highest support is never an overlay target.
#[test]
fn player_block_above_support_untouched() {
    let mut h = Harness::at_lake(TestWorld::winter(true));
    let slab = LocalIndex::new(4, 1, 0);
    let planks = h.content.blocks.id("base:slab-planks").unwrap();
    h.shore_edit(slab, Some(planks));
    assert_eq!(h.shore().get(slab), planks);
    h.snowfall();
    assert_eq!(h.shore().get(slab), planks);
    assert_eq!(h.shore().get(LocalIndex::new(4, 2, 0)), BlockId::AIR);
}

/// A roof must shelter the ground and receive the snow itself.
#[test]
fn snow_lands_on_roof_not_under_it() {
    let h = Harness::at_lake(TestWorld::winter(true));
    let roof = h.shore().get(LocalIndex::new(5, 6, 0));
    assert!(
        h.content
            .blocks
            .def(roof)
            .unwrap()
            .code
            .starts_with("base:snow-layer-")
    );
    assert_eq!(h.shore().get(LocalIndex::new(5, 1, 0)), BlockId::AIR);
}

/// Winter publication and hourly updates put new snow on glass, never inside.
#[test]
fn glass_roof_collects_snow_only_on_top() {
    let world = TestWorld::new().lake(
        TestWorld::WINTER,
        Some(&[
            (LocalIndex::new(2, 0, 0), "base:soil-medium-grass"),
            (LocalIndex::new(2, 5, 0), "base:glass-blue"),
        ]),
        None,
    );
    let mut h = Harness::at_lake(world);
    let top = LocalIndex::new(2, 6, 0);
    for hourly in [false, true] {
        if hourly {
            // Force a second snowfall on the roof as well as the exposed control.
            h.stamp(TestWorld::SHORE.block(top), BlockId::AIR);
            h.snowfall();
        }
        let snow = h.shore().get(top);
        assert!(
            h.content
                .blocks
                .def(snow)
                .unwrap()
                .code
                .starts_with("base:snow-layer-")
        );
        assert_eq!(h.shore().get(LocalIndex::new(2, 1, 0)), BlockId::AIR);
        assert_ne!(h.shore().get(LocalIndex::new(3, 1, 0)), BlockId::AIR);
    }
}

/// Verify the published and refreshed overlays preserve both kinds of scatter.
#[test]
fn snow_skips_loose_item_cells() {
    let mut h = Harness::at_lake(TestWorld::winter(true));
    for hourly in [false, true] {
        if hourly {
            h.snowfall();
        }
        for (x, code) in [(6, "base:loose-stones"), (7, "base:loose-sticks")] {
            assert_eq!(
                h.shore().get(LocalIndex::new(x, 1, 0)),
                h.content.blocks.id(code).unwrap()
            );
            assert_eq!(h.shore().get(LocalIndex::new(x, 2, 0)), BlockId::AIR);
        }
    }
}
