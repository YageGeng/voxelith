//! Keep fire timers in chunks and index only resident fires for simulation.
use bevy::{platform::collections::HashMap, prelude::*};
use bevy_replicon::prelude::*;
use voxelith_core::{
    BlockId, BlockPos, CHUNK_SIZE, CellState, Chunk, ChunkPos, Content,
    ContentError, FireContent, FireState, ItemStack, KilnAction, Lighter,
    LocalIndex, PitAction,
};
use voxelith_protocol::FirePit;

use crate::{
    ChunkMap, ColumnLoader, Edits, WorldClock, environment::Environment,
    terrain::TerrainWriter, world::Registry,
};

/// Carry the rounding remainder per active cell so a 48-hour torch lasts its full duration.
#[derive(Resource)]
pub(crate) struct Fires {
    pub(crate) blocks: FireContent,
    active: HashMap<BlockPos, f64>,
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
            self.active.entry(pos).or_default();
        } else if burns(old) {
            self.active.remove(&pos);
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
        for &index in chunk.fires.keys() {
            let cell = pos.block(index);
            self.active.remove(&cell);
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
    ) {
        if clock.paused() {
            return;
        }
        let hours = fixed.delta_secs_f64()
            * clock.calendar().game_hours_per_real_second();
        let mut swaps = Vec::new();
        let blocks = terrain.fires.blocks;
        for (&pos, error) in &mut terrain.fires.active {
            let chunk = terrain
                .chunks
                .0
                .get_mut(&pos.chunk())
                .expect("resident fire");
            let index = pos.local();
            let fire = chunk.fires.get_mut(&index).expect("indexed fire");
            // Feed back only the difference between elapsed and representable fuel spent.
            let before = fire.hours_left();
            let due = hours + *error;
            let events = fire.burn(due as f32, &terrain.registry.0);
            *error = due - f64::from(before - fire.hours_left());
            if events.went_out {
                let out = blocks
                    .burnt_down(chunk.cell(index), &terrain.registry.0.blocks)
                    .expect("burning block");
                tracing::debug!("the fire at {pos:?} burnt down to {out:?}");
                swaps.push((pos, out));
            } else if events.cooked {
                // Only the rack changed. Publication sees it without restarting terrain jobs.
                chunk.dirty = true;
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
        for &pos in terrain.fires.active.keys() {
            let Some(grid) = loader.climate(pos.chunk().0.xz()) else {
                continue;
            };
            let weather = grid.weather_at(pos, &instant);
            if weather.precipitation > 0.
                && !weather.is_snow()
                && let Some(out) = terrain.rain_target(pos)
            {
                tracing::debug!("rain put out the fire at {pos:?}");
                swaps.push((pos, out));
            }
        }
        terrain.apply_transitions(swaps, &mut environment);
    }

    /// Update replicas only when a visible rounded value or the rack stack changes.
    #[expect(
        clippy::cast_sign_loss,
        reason = "validated timers and cooking progress are nonnegative"
    )]
    pub(crate) fn publish(
        fires: Res<'_, Self>,
        chunks: Res<'_, ChunkMap>,
        registry: Res<'_, Registry>,
        mut replicas: Query<'_, '_, &mut FirePit>,
        mut commands: Commands<'_, '_>,
    ) {
        for (&pos, &entity) in &fires.pits {
            let Some(fire) = chunks.fire(pos) else {
                continue;
            };
            let rack = match fire {
                FireState::Pit { rack, .. } => *rack,
                FireState::Torch { .. } | FireState::Kiln { .. } => None,
            };
            let pit = FirePit {
                pos,
                // Any positive remainder is enough to start a new ignition.
                fuel_minutes: (fire.hours_left() * 60.).ceil() as u16,
                rack: rack.map(|rack| {
                    // Completed products report 100% even though the next batch starts at zero.
                    let progress = if registry
                        .0
                        .items
                        .def(rack.stack.item)
                        .is_some_and(|item| item.cooks_into.is_some())
                    {
                        (rack.cooked_hours / FireState::COOK_HOURS * 100.)
                            .round()
                            .min(100.) as u8
                    } else {
                        100
                    };
                    (rack.stack, progress)
                }),
            };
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
        let Ok(block) = self.target(player, pos) else {
            return false;
        };
        let blocks = self.terrain.fires.blocks;
        if let Some(lit) = blocks.pit_lit(block) {
            let fire = self.terrain.chunks.fire(pos);
            let fuel = fire.map_or(0., FireState::hours_left);
            // The hold channel must still win the shared priority rule at completion.
            let items = &self.content().items;
            let action = blocks.choose(lit, fuel, None, Some(drill), items);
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
            self.apply(pos, lit);
        }
    }
}

impl TerrainWriter<'_, '_> {
    /// Resolve the extinguished cell only if every layer proves exposure.
    fn rain_target(&self, pos: BlockPos) -> Option<CellState> {
        let base = pos.chunk();
        let (x, y, z) = pos.local().xyz();
        let mut target = None;
        for layer in ChunkPos::column_layers(base.0.xz())
            .filter(|layer| layer.0.y >= base.0.y)
        {
            // Reuse the fire's layer for the first roof segment. Missing layers shelter it.
            let chunk = self.chunks.0.get(&layer)?;
            let start = if layer == base {
                let cell = chunk.cell(pos.local());
                target = self.fires.blocks.extinguished(cell);
                y + 1
            } else {
                0
            };
            for height in start..CHUNK_SIZE as u8 {
                let id = chunk.get(LocalIndex::new(x, height, z));
                let def = self.registry.0.blocks.def(id)?;
                if def.solid || def.light_opacity != 0 {
                    return None;
                }
            }
        }
        target
    }

    /// Commit completed burns and rain only if a prior support loss left the cell intact.
    fn apply_transitions(
        &mut self,
        swaps: Vec<(BlockPos, CellState)>,
        environment: &mut Environment,
    ) {
        for (pos, cell) in swaps {
            if self.fires.active.contains_key(&pos) {
                self.write(pos, cell);
                environment.edited(pos.chunk().0.xz());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use voxelith_core::{BlockRegistry, Rack};

    /// Relighting and extinguishing keep the same rack and fuel.
    #[test]
    fn pit_swaps_preserve_rack_and_refuel() {
        let content =
            Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT)).unwrap();
        let fires = Fires::try_from(&content).unwrap();
        let blocks = fires.blocks;
        let mut chunk = Chunk::uniform(BlockId::AIR);
        let index = LocalIndex(0);
        blocks.replace(&mut chunk, index, blocks.pit);
        let batch = FireState::Pit {
            fuel_hours: 2.,
            rack: Some(Rack {
                stack: ItemStack::fresh(
                    content.items.id("base:bolete").unwrap(),
                    2,
                    &content,
                )
                .unwrap(),
                cooked_hours: 0.125,
            }),
        };
        chunk.fires.insert(index, batch);
        for block in [blocks.lit, blocks.pit] {
            assert_eq!(blocks.replace(&mut chunk, index, block), None);
            assert_eq!(chunk.fires[&index], batch);
        }
    }
}
