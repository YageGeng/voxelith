//! Keep fire timers in chunks and index only resident fires for simulation.
use bevy::{
    math::DVec3,
    platform::collections::{HashMap, HashSet},
    prelude::*,
};
use bevy_replicon::prelude::*;
use voxelith_core::{
    BlockId, BlockPos, CellState, Chunk, ChunkPos, Content, ContentError, Feat,
    FireContent, ItemStack, KilnAction, Lighter, PitAction, Span,
};
use voxelith_protocol::FirePit;

use crate::{
    ChunkMap, ColumnLoader, Edits, PlayerInventory, WorldClock,
    environment::Environment, terrain::TerrainWriter,
};

/// Carry the rounding remainder per active cell so a 48-hour torch lasts its full duration.
#[derive(Resource)]
pub(crate) struct Fires {
    pub(crate) blocks: FireContent,
    active: HashMap<ChunkPos, HashMap<BlockPos, f64>>,
    // Fire pits and finished kilns show their time to the players.
    pits: HashMap<BlockPos, Entity>,
}

impl TryFrom<&Content> for Fires {
    type Error = ContentError;

    /// Fail at startup if a required transition would have no target.
    fn try_from(content: &Content) -> Result<Self, Self::Error> {
        // Use the same validated block and item IDs as client routing.
        Ok(Self {
            blocks: FireContent::try_from(content)?,
            active: default(),
            pits: default(),
        })
    }
}

impl Fires {
    /// Iterate occupied pit cells without scanning unrelated resident layers.
    pub(crate) fn pits(&self) -> impl Iterator<Item = BlockPos> + '_ {
        self.pits.keys().copied()
    }

    /// List everything that burns in the chunks around some cells, torches included.
    pub(crate) fn around(
        &self,
        span: Span,
    ) -> impl Iterator<Item = BlockPos> + '_ {
        let chunks = span.chunks().filter_map(|chunk| self.active.get(&chunk));
        chunks.flat_map(|flames| flames.keys().copied())
    }

    /// List the middles of all flames within some blocks, torches included.
    pub(crate) fn near(
        &self,
        at: DVec3,
        reach: f64,
    ) -> impl Iterator<Item = DVec3> {
        let [min, max] =
            [at - reach, at + reach].map(|end| end.floor().as_ivec3());
        let middle = |pos: BlockPos| pos.0.as_dvec3() + DVec3::splat(0.5);
        let flames = self.around(Span { min, max }).map(middle);
        flames.filter(move |it| it.distance(at) < reach)
    }

    /// Tell whether anything burns within some blocks.
    pub(crate) fn is_near(&self, at: DVec3, reach: f64) -> bool {
        self.near(at, reach).next().is_some()
    }

    /// Only touch indexes whose old or new block participates in fire simulation.
    pub(crate) fn index(
        &mut self,
        pos: BlockPos,
        old: BlockId,
        block: BlockId,
        commands: &mut Commands<'_, '_>,
    ) {
        let blocks = self.blocks;
        let burns = |id: BlockId| blocks.extinguished(id.into()).is_some();
        let shown = |id| blocks.is_lit(id).is_some();
        if burns(block) {
            let flames = self.active.entry(pos.chunk()).or_default();
            flames.entry(pos).or_default();
        } else if burns(old)
            && let Some(flames) = self.active.get_mut(&pos.chunk())
        {
            flames.remove(&pos);
            if flames.is_empty() {
                self.active.remove(&pos.chunk());
            }
        }
        if shown(block) {
            self.pits
                .entry(pos)
                .or_insert_with(|| commands.spawn_empty().id());
        } else if shown(old)
            && let Some(entity) = self.pits.remove(&pos)
        {
            commands.entity(entity).despawn();
        }
    }

    /// Remove both simulation and replication ownership when a layer leaves memory.
    pub(crate) fn unload(
        &mut self,
        pos: ChunkPos,
        chunk: &Chunk,
        commands: &mut Commands<'_, '_>,
    ) {
        self.active.remove(&pos);
        for &index in chunk.fires.keys() {
            let cell = pos.block(index);
            if let Some(entity) = self.pits.remove(&cell) {
                commands.entity(entity).despawn();
            }
        }
    }

    /// Advance only active timers and commit completed transitions after iteration.
    pub(crate) fn tick(
        mut terrain: TerrainWriter<'_, '_>,
        mut environment: ResMut<'_, Environment>,
        clock: Res<'_, WorldClock>,
        fixed: Res<'_, Time<Fixed>>,
        mut players: Query<'_, '_, &mut PlayerInventory>,
    ) {
        if clock.paused() {
            return;
        }
        let hours = fixed.delta_secs_f64()
            * clock.calendar().game_hours_per_real_second();
        let mut swaps = Vec::new();
        let mut cooked = HashSet::new();
        let blocks = terrain.fires.blocks;
        let flames = terrain.fires.active.values_mut().flatten();
        for (&pos, error) in flames {
            let chunk = terrain
                .chunks
                .0
                .get_mut(&pos.chunk())
                .expect("resident fire");
            let index = pos.local();
            let fire = chunk.fires.get_mut(&index).expect("indexed fire");
            // Feed back only the difference between elapsed and representable fuel spent.
            let before = fire.hours_left(&blocks);
            let due = hours + *error;
            let events = fire.burn(due as f32, &terrain.registry.0);
            *error = due - f64::from(before - fire.hours_left(&blocks));
            if events.cooked && fire.pot().is_some() {
                tracing::debug!("the pot at {pos:?} is ready");
                cooked.insert(pos);
            }
            if events.went_out {
                let out = blocks
                    .burnt_down(chunk.cell(index), &terrain.registry.0.blocks)
                    .expect("burning block");
                tracing::debug!("the fire at {pos:?} burnt down to {out:?}");
                swaps.push((pos, out));
            } else if events.cooked {
                // Only the food changed. Publication sees it without restarting terrain jobs.
                chunk.dirty = true;
            }
        }
        // The slots of a finished pot are gone from the screens of everybody.
        if !cooked.is_empty() {
            for mut player in &mut players {
                if player.chest.is_some_and(|pos| cooked.contains(&pos)) {
                    player.queue_snapshot();
                }
            }
        }
        terrain.apply_transitions(swaps, &mut environment);
    }

    /// Sample the same quantized climate grid and snow boundary as the client once per minute.
    pub(crate) fn rain(
        mut terrain: TerrainWriter<'_, '_>,
        mut environment: ResMut<'_, Environment>,
        clock: Res<'_, WorldClock>,
        loader: Res<'_, ColumnLoader>,
        mut last: Local<'_, i64>,
    ) {
        let now = clock.time();
        let minute = (now.total_hours * 60.).floor() as i64;
        if std::mem::replace(&mut *last, minute) == minute
            || terrain.fires.active.is_empty()
        {
            return;
        }
        let instant = environment.simulation.model.weather(&now);
        let mut swaps = Vec::new();
        for &pos in terrain.fires.active.values().flat_map(HashMap::keys) {
            let Some(grid) = loader.climate(pos.column()) else {
                continue;
            };
            let weather = grid.weather_at(pos, &instant);
            if weather.is_rain()
                && let Some(out) = terrain.rain_target(pos)
            {
                tracing::debug!("rain put out the fire at {pos:?}");
                swaps.push((pos, out));
            }
        }
        terrain.apply_transitions(swaps, &mut environment);
    }

    /// Update replicas only when a visible rounded value or the food changes.
    #[expect(
        clippy::cast_sign_loss,
        reason = "validated timers are nonnegative"
    )]
    pub(crate) fn publish(
        fires: Res<'_, Self>,
        chunks: Res<'_, ChunkMap>,
        mut replicas: Query<'_, '_, &mut FirePit>,
        mut commands: Commands<'_, '_>,
    ) {
        for (&pos, &entity) in &fires.pits {
            let Some(fire) = chunks.fire(pos) else {
                continue;
            };
            let rules = &fires.blocks;
            let hearth = fire.hearth().and_then(|kind| rules.def(kind));
            let top = fire.top().zip(hearth);
            let pit = FirePit::builder()
                .pos(pos)
                // Any positive remainder is enough to start a new ignition.
                .fuel_minutes((fire.hours_left(rules) * 60.).ceil() as u16)
                .top(top.map(|(top, hearth)| top.rounded(hearth)))
                .ash(fire.ash())
                .heat(fire.heat_percent(rules))
                .build();
            if let Ok(mut replica) = replicas.get_mut(entity) {
                replica.set_if_neq(pit);
            } else {
                commands.entity(entity).insert((Replicated, pit));
            }
        }
    }
}

impl Edits<'_, '_> {
    /// Check whether a drill would light the target at this moment.
    pub(crate) fn can_ignite(
        &self,
        player: Entity,
        pos: BlockPos,
        drill: &ItemStack,
    ) -> bool {
        let Ok(block) = self.reach().target(player, pos) else {
            return false;
        };
        if self.reach().unhidden(pos).is_err() {
            return false;
        }
        let blocks = self.terrain.fires.blocks;
        if let Some((_, lit)) = blocks.hearth(block) {
            let fire = self.terrain.chunks.fire(pos);
            let Some(view) = fire.and_then(|fire| fire.view(lit, &blocks))
            else {
                return false;
            };
            // The hold channel must still win the shared priority rule at completion.
            let items = &self.content().items;
            let action = blocks.choose(view, Some(drill), items);
            return matches!(action, Some(PitAction::Light(Lighter::Drill(_))));
        }
        let action = self.kiln_action(pos, Some(drill));
        matches!(action, Some(KilnAction::Light(Lighter::Drill(_))))
    }

    /// Light a pit or a kiln, whose fuel and stage the caller has checked.
    pub(crate) fn light(&mut self, player: Entity, pos: BlockPos) {
        let blocks = self.terrain.fires.blocks;
        let cell = self.terrain.cell(pos);
        if let Some(lit) = cell.and_then(|cell| blocks.kindled(cell)) {
            tracing::debug!("{player} lit the fire at {pos:?}");
            // A kiln needs a flame that somebody has made before.
            if blocks.hearth(lit.block).is_some() {
                self.reports.did(player, Feat::Fire);
            }
            self.apply(pos, lit);
        }
    }
}

impl TerrainWriter<'_, '_> {
    /// Resolve what the rain leaves of a fire under the open sky.
    fn rain_target(&self, pos: BlockPos) -> Option<CellState> {
        // An oven never gets wet, so nobody has to look for a roof above it.
        let out = self.fires.blocks.doused(self.cell(pos)?)?;
        let layer = |chunk| Some(&self.chunks.0.get(&chunk)?.cells);
        let blocks = &self.registry.0.blocks;
        (!blocks.is_sheltered(pos, layer)).then_some(out)
    }

    /// Commit completed burns and rain only if a prior support loss left the cell intact.
    fn apply_transitions(
        &mut self,
        swaps: Vec<(BlockPos, CellState)>,
        environment: &mut Environment,
    ) {
        for (pos, cell) in swaps {
            let flames = self.fires.active.get(&pos.chunk());
            if flames.is_some_and(|it| it.contains_key(&pos)) {
                self.write(pos, cell);
                environment.edited(pos.column());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use voxelith_core::{BlockRegistry, FireState, LocalIndex, PitTop, Rack};

    /// A flame counts by its distance, on whichever side of a chunk border it burns.
    #[test]
    fn flames_are_near_across_chunks() {
        let content =
            Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT)).unwrap();
        let mut fires = Fires::try_from(&content).unwrap();
        let cells: Vec<_> = (0..4000)
            .map(|i| BlockPos(IVec3::new(i * 37, i * 53, i * 71) % 90 - 40))
            .map(|cell| BlockPos(cell.0.with_y(cell.0.y + 60)))
            .collect();
        for &cell in &cells {
            let flames = fires.active.entry(cell.chunk()).or_default();
            flames.insert(cell, 0.);
        }
        for (at, reach) in [
            (DVec3::new(0., 64., 0.), 6.),
            (DVec3::new(31.9, 63.2, -32.1), 9.5),
            (DVec3::new(-8.5, 40., 17.5), 0.6),
            (DVec3::new(500., 64., 0.), 20.),
        ] {
            let middle = |pos: &BlockPos| pos.0.as_dvec3() + 0.5;
            let expected: HashSet<_> = cells
                .iter()
                .filter(|pos| middle(pos).distance(at) < reach)
                .map(|pos| pos.0)
                .collect();
            let near: Vec<_> = fires.near(at, reach).collect();
            assert_eq!(near.len(), expected.len(), "{at}");
            let near: HashSet<_> =
                near.iter().map(|it| it.floor().as_ivec3()).collect();
            assert_eq!(near, expected, "{at}");
            assert_eq!(fires.is_near(at, reach), !expected.is_empty());
        }
    }

    /// Relighting and extinguishing keep the same rack and fuel.
    #[test]
    fn pit_swaps_preserve_rack_and_refuel() {
        let content =
            Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT)).unwrap();
        let fires = Fires::try_from(&content).unwrap();
        let blocks = fires.blocks;
        let mut chunk = Chunk::uniform(BlockId::AIR);
        let index = LocalIndex(0);
        blocks.replace(&mut chunk, index, blocks.pit.cold);
        let batch = FireState::Pit {
            ash: 0.,
            fuel_hours: 2.,
            top: Some(PitTop::Rack(Rack {
                stack: ItemStack::fresh(
                    content.items.id("base:bolete").unwrap(),
                    2,
                    &content,
                )
                .unwrap(),
                cooked_hours: 0.125,
            })),
        };
        chunk.fires.insert(index, batch);
        for block in [blocks.pit.lit, blocks.pit.cold] {
            assert!(blocks.replace(&mut chunk, index, block).is_empty());
            assert_eq!(chunk.fires[&index], batch);
        }
    }
}
