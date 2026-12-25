use std::{collections::HashSet, fs};

use bevy::prelude::*;
use voxelith_climate::CalendarConfig;
use voxelith_core::{BlockId, BlockPos, LocalIndex};
use voxelith_protocol::{BlockBatch, BlockChanged, ChunkData};
use voxelith_server::{ChunkMap, WorldSave};

use super::harness::{Harness, TestWorld};

impl Harness {
    /// Clear a pair of snowy cells, which the next hour covers again.
    fn snowfall(&mut self) {
        for x in [2, 3] {
            let pos = TestWorld::SHORE.block(LocalIndex::new(x, 1, 0));
            self.stamp(pos, BlockId::AIR);
        }
        self.advance_shore_to(TestWorld::WINTER + 1.);
    }
}

/// The very first packet must reflect simulated winter without a follow-up edit.
#[test]
fn published_column_has_snow_in_winter() {
    let h = Harness::enter(TestWorld::winter(true), 1);
    let cells = &h
        .received::<ChunkData>(0)
        .iter()
        .find(|msg| msg.pos == TestWorld::SHORE)
        .unwrap()
        .cells;
    let block = cells.get(LocalIndex::new(2, 1, 0));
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

/// New snow in one layer shares a single delivery, and no layer counts as edited by a player.
#[test]
fn hourly_update_sends_one_batch_per_chunk() {
    let mut h = Harness::enter(TestWorld::winter(true), 1);
    assert!(!h.shore().dirty);
    h.snowfall();
    let chunks = &h.server.world().resource::<ChunkMap>().0;
    assert!(chunks.values().all(|chunk| !chunk.dirty));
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

/// Snow on an unedited column must not create files on autosave or eviction.
#[test]
fn unedited_chunks_not_saved_after_snowfall() {
    let mut h = Harness::enter(TestWorld::winter(false), 1);
    // Keep the high-altitude probe in the subscribed shore column.
    let mut pos = TestWorld::SHORE.origin();
    pos.0.y = 380;
    h.stamp(pos, h.id("base:granite"));
    let snow = BlockPos(pos.0 + IVec3::Y);
    h.stamp(snow, BlockId::AIR);
    h.jump_to(TestWorld::WINTER + 1.);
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
    let h = Harness::enter(TestWorld::winter(true), 1);
    let snow = LocalIndex::new(2, 1, 0);
    let lake = LocalIndex::new(0, 0, 0);
    assert_ne!(h.shore().get(snow), BlockId::AIR);
    assert_eq!(h.shore().get(lake), h.id("base:lake-ice"));
    h.save.write_chunk(TestWorld::SHORE, h.shore(), &h.content);
    let h = h.reopen_at(TestWorld::SUMMER);
    assert_eq!(h.shore().get(snow), BlockId::AIR);
    assert_eq!(h.shore().get(lake), h.id("base:water-fresh"));
}

/// A removal survives the actual save queue and decays when the season changes.
#[test]
fn snow_offset_persists_and_decays() {
    let mut h = Harness::enter(TestWorld::winter(true), 1);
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
    let mut h = Harness::enter(TestWorld::winter(true), 1);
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
    let mut h = Harness::enter(TestWorld::winter(true), 1);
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
    let mut h = Harness::enter(TestWorld::winter(true), 1);
    let lake = LocalIndex::new(0, 0, 0);
    let water = h.id("base:water-fresh");
    h.shore_edit(lake, None);
    assert_eq!(h.shore().get(lake), water);
    assert!(h.shore().env_offsets[&lake].ice > 0.);
    h.snowfall();
    assert_eq!(h.shore().get(lake), water);
    let h = h.reopen_at(TestWorld::SUMMER);
    assert!(h.shore().env_offsets.is_empty());
    h.save.write_chunk(TestWorld::SHORE, h.shore(), &h.content);
    let h = h.reopen_at(
        TestWorld::WINTER + CalendarConfig::default().hours_per_year(),
    );
    assert_eq!(h.shore().get(lake), h.id("base:lake-ice"));
}

/// A placement request at the snow cell must replace the overlay itself.
#[test]
fn placing_on_snow_layer_replaces_it() {
    let mut h = Harness::enter(TestWorld::winter(true), 1);
    let snow = LocalIndex::new(2, 1, 0);
    assert_ne!(h.shore().get(snow), BlockId::AIR);
    let planks = h.id("base:planks");
    h.shore_edit(snow, Some(planks));
    assert_eq!(h.shore().get(snow), planks);
}

/// An occupied cell directly above the highest support is never an overlay target.
#[test]
fn player_block_above_support_untouched() {
    let mut h = Harness::enter(TestWorld::winter(true), 1);
    let slab = LocalIndex::new(4, 1, 0);
    let planks = h.id("base:slab-planks");
    h.shore_edit(slab, Some(planks));
    assert_eq!(h.shore().get(slab), planks);
    h.snowfall();
    assert_eq!(h.shore().get(slab), planks);
    assert_eq!(h.shore().get(LocalIndex::new(4, 2, 0)), BlockId::AIR);
}

/// A roof must shelter the ground and receive the snow itself.
#[test]
fn snow_lands_on_roof_not_under_it() {
    let h = Harness::enter(TestWorld::winter(true), 1);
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
    let mut h = Harness::enter(world, 1);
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
    let mut h = Harness::enter(TestWorld::winter(true), 1);
    for hourly in [false, true] {
        if hourly {
            h.snowfall();
        }
        for (x, code) in [(6, "base:loose-stones"), (7, "base:loose-sticks")] {
            assert_eq!(h.shore().get(LocalIndex::new(x, 1, 0)), h.id(code));
            assert_eq!(h.shore().get(LocalIndex::new(x, 2, 0)), BlockId::AIR);
        }
    }
}
