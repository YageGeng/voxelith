//! Keep fire timers in chunks and index only resident fires for simulation.
use bevy::{
    math::DVec3,
    platform::collections::{HashMap, HashSet},
    prelude::*,
};
use bevy_replicon::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockId, BlockPos, Bloomery, BloomeryAction, CellState, Chunk, ChunkPos,
    ColumnPos, Content, ContentError, DomeAction, Feat, FireContent, FireState,
    Forge, ForgeAction, Hearth, ItemStack, KilnAction, Lighter, PileAction,
    PitAction, Retort, RetortAction, RetortSpot, Span,
};
use voxelith_protocol::{FirePit, ForgeWork};

use crate::clock::MinuteTurn;
use crate::{
    ChunkMap, ColumnLoader, Edits, PlayerInventory, WorldClock,
    environment::Environment, terrain::TerrainWriter, views::Locale,
    world::Registry,
};

/// Carry the rounding remainder per active cell so a 48-hour torch lasts its full duration.
#[derive(Resource, TypedBuilder)]
pub(crate) struct Fires {
    pub(crate) blocks: FireContent,
    #[builder(default, setter(skip))]
    active: HashMap<ChunkPos, HashMap<BlockPos, f64>>,
    // Fire pits and finished kilns show their time to the players.
    #[builder(default, setter(skip))]
    pits: HashMap<BlockPos, Entity>,
    /// Burning piles of firewood by their columns, which have a clock of their own.
    #[builder(default, setter(skip))]
    pub(crate) piles: HashMap<ColumnPos, HashSet<BlockPos>>,
    /// Those of them that are new, or that are due for another look.
    #[builder(default, setter(skip))]
    pub(crate) disturbed: HashSet<BlockPos>,
    /// Where something has changed since the last look, while any pile burns.
    #[builder(default, setter(skip))]
    pub(crate) changed: HashSet<BlockPos>,
    /// Furnaces for steel that are new, or whose walls have just stood a long fire. Of one that
    /// has fallen down by now, it also keeps how hard that was on them.
    // shortcut: a stop of the server right then forgets it, since no chunk saves it any more.
    #[builder(default, setter(skip))]
    pub(crate) weathered: HashMap<BlockPos, f32>,
    /// Hearths of walled kilns that are new, or whose firing has just come to its end.
    #[builder(default, setter(skip))]
    pub(crate) domes: HashSet<BlockPos>,
    /// Those with a changed part, until the whole edit is done.
    #[builder(default, setter(skip))]
    pub(crate) touched_domes: HashSet<BlockPos>,
}

impl TryFrom<&Content> for Fires {
    type Error = ContentError;

    /// Fail at startup if a required transition would have no target.
    fn try_from(content: &Content) -> Result<Self, Self::Error> {
        // Use the same validated block and item IDs as client routing.
        Ok(Self::builder()
            .blocks(FireContent::try_from(content)?)
            .build())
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
        if blocks.smoulders(block) {
            if self.piles.entry(pos.column()).or_default().insert(pos) {
                self.disturbed.insert(pos);
            }
        } else if blocks.smoulders(old) {
            self.forget_pile(pos);
        }
        if blocks.retort.is_some_and(|def| def.is_grate(block)) {
            self.weathered.entry(pos).or_default();
        }
        if blocks.dome.is_some_and(|def| def.is_hearth(block)) {
            self.domes.insert(pos);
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
            self.forget_pile(cell);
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
        let now = clock.time().total_hours;
        let mut swaps = Vec::new();
        let mut cooked = HashSet::new();
        let mut weathered = Vec::new();
        let mut domes = Vec::new();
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
            match fire {
                // The steps can fall short of the clock by their rounding.
                FireState::Forge(Forge { at, .. })
                | FireState::Bloomery(Bloomery { at, .. })
                | FireState::Retort(Retort { at, .. })
                    if !events.went_out =>
                {
                    *at = now;
                },
                _ => {},
            }
            if events.cooked && matches!(fire, FireState::Retort(_)) {
                weathered.push(pos);
            }
            if events.cooked && matches!(fire, FireState::Dome(_)) {
                domes.push(pos);
            }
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
        for pos in weathered {
            terrain.fires.weathered.entry(pos).or_default();
        }
        terrain.fires.domes.extend(domes);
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

    /// Put out what the weather puts out, once per minute.
    ///
    /// Sample the same quantized climate grid and snow boundary as the client for that.
    pub(crate) fn rain(
        mut terrain: TerrainWriter<'_, '_>,
        mut environment: ResMut<'_, Environment>,
        clock: Res<'_, WorldClock>,
        loader: Res<'_, ColumnLoader>,
        mut minute: Local<'_, MinuteTurn>,
    ) {
        let now = clock.time();
        if !minute.turned(&now) || terrain.fires.active.is_empty() {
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
        (chunks, clock, registry): (
            Res<'_, ChunkMap>,
            Res<'_, WorldClock>,
            Res<'_, Registry>,
        ),
        mut replicas: Query<'_, '_, &mut FirePit>,
        mut commands: Commands<'_, '_>,
    ) {
        let now = clock.time().total_hours;
        let chimney = fires.blocks.bloomery.map(|def| def.chimney);
        for (&pos, &entity) in &fires.pits {
            let Some(fire) = chunks.fire(pos) else {
                continue;
            };
            let rules = &fires.blocks;
            let hearth = fire.hearth().and_then(|kind| rules.def(kind));
            let top = fire.top().zip(hearth);
            let mut pit = FirePit::builder()
                .pos(pos)
                // Any positive remainder is enough to start a new ignition.
                .fuel_minutes((fire.hours_left(rules) * 60.).ceil() as u16)
                .top(top.map(|(top, hearth)| top.rounded(hearth)))
                .ash(fire.ash())
                .heat(fire.heat_percent(rules))
                .forge(match fire {
                    FireState::Forge(forge) => {
                        let block = chunks.block(pos);
                        let lit = block.and_then(|id| rules.is_lit(id));
                        let lit = lit == Some(true);
                        let mut forge = *forge;
                        forge.ease(lit, now);
                        let work = ForgeWork::builder()
                            .work(forge.work)
                            .dips(forge.is_ready_to_dip(lit, now, &registry.0))
                            .eases(forge.is_easing())
                            .degrees(forge.shown(lit, now, &registry.0))
                            .embers(forge.embers)
                            .blown(lit && forge.is_blown(now));
                        Some(work.build())
                    },
                    _ => None,
                })
                .bloomery(match fire {
                    FireState::Bloomery(bloomery) => Some(bloomery.rounded()),
                    _ => None,
                })
                .chimney(
                    matches!(fire, FireState::Bloomery(_))
                        && chunks.block(BlockPos(pos.0 + IVec3::Y)) == chimney,
                )
                .retort(match (fire, &rules.retort) {
                    (FireState::Retort(inside), Some(def)) => {
                        let lit = chunks.block(pos) == Some(def.lit);
                        Some(inside.rounded(def, lit))
                    },
                    _ => None,
                })
                .dome(match fire {
                    FireState::Dome(inside) => Some(inside.rounded()),
                    _ => None,
                })
                .pile(match fire {
                    FireState::Pile(pile) => Some(pile.rounded()),
                    _ => None,
                })
                .build();
            if let Ok(mut replica) = replicas.get_mut(entity) {
                // One minute of the fire goes over the wire only once.
                if let (Some(now), Some(old)) = (pit.retort, replica.retort)
                    && pit.fuel_minutes == replica.fuel_minutes
                {
                    pit.retort = Some(now.steadied(&old));
                }
                if let (Some(now), Some(old)) = (pit.dome, replica.dome)
                    && pit.fuel_minutes == replica.fuel_minutes
                {
                    pit.dome = Some(now.steadied(&old));
                }
                replica.set_if_neq(pit);
            } else {
                commands.entity(entity).insert((
                    Replicated,
                    pit,
                    Locale::of(pos.0.as_dvec3()),
                ));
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
        let Ok(block) = self.reach().station(player, pos) else {
            return false;
        };
        let blocks = self.terrain.fires.blocks;
        if let Some((_, lit)) = blocks.hearth(block) {
            let fire = self.terrain.chunks.fire(pos);
            if let Some(FireState::Forge(forge)) = fire {
                let hours = self.clock.time().total_hours;
                let content = self.content();
                let view = forge.view(lit, hours, content);
                let action =
                    blocks.work_forge(view, Some(drill), false, content);
                return matches!(
                    action,
                    Some(Ok(ForgeAction::Light(Lighter::Drill(_))))
                );
            }
            if let Some(FireState::Bloomery(_)) = fire {
                let action = self.bloomery_action(pos, Some(drill), false);
                return matches!(
                    action,
                    Some(Ok(BloomeryAction::Light(Lighter::Drill(_))))
                );
            }
            if let Some(FireState::Retort(_)) = fire {
                let at = (RetortSpot::Grate, false);
                let action = self.retort_action(pos, at, Some(drill), false);
                return matches!(
                    action,
                    Some(Ok(RetortAction::Light(Lighter::Drill(_))))
                );
            }
            if let Some(FireState::Dome(_)) = fire {
                return matches!(
                    self.dome_action(pos, Some(drill)),
                    Some(Ok(DomeAction::Light(Lighter::Drill(_))))
                );
            }
            let Some(view) = fire.and_then(|fire| fire.view(lit, &blocks))
            else {
                return false;
            };
            // The hold channel must still win the shared priority rule at completion.
            let items = &self.content().items;
            let action = blocks.choose(view, Some(drill), items);
            return matches!(action, Some(PitAction::Light(Lighter::Drill(_))));
        }
        let items = &self.content().items;
        if let Some(charring) = blocks.charring
            && charring.is_pile(block)
        {
            let action = charring.choose(block, Some(drill), &blocks, items);
            return matches!(
                action,
                Some(PileAction::Light(Lighter::Drill(_)))
            );
        }
        let action = self.kiln_action(pos, Some(drill));
        matches!(action, Some(KilnAction::Light(Lighter::Drill(_))))
    }

    /// Light a pit or a kiln, whose fuel and stage the caller has checked. Tell whether it
    /// burns.
    pub(crate) fn light(&mut self, player: Entity, pos: BlockPos) -> bool {
        let blocks = self.terrain.fires.blocks;
        let cell = self.terrain.cell(pos);
        if let Some(charring) = blocks.charring
            && cell.is_some_and(|cell| charring.is_pile(cell.block))
        {
            return self.light_piles(player, pos, charring);
        }
        let hours = self.clock.time().total_hours;
        match self.terrain.chunks.fire_mut(pos) {
            // Whatever lies in the coals has cooled down since the last fire.
            Some((FireState::Forge(forge), _)) => forge.settle(false, hours),
            Some((FireState::Bloomery(bloomery), _)) => {
                if let Some(def) = &blocks.bloomery {
                    bloomery.light(def, hours);
                }
                self.reports.did(player, Feat::Smelt);
            },
            Some((FireState::Retort(retort), _)) => retort.at = hours,
            _ => {},
        }
        let lit = cell.and_then(|cell| blocks.kindled(cell));
        if let Some(lit) = lit {
            tracing::debug!("{player} lit the fire at {pos:?}");
            // All others need a flame that somebody has made before.
            let hearth = blocks.hearth(lit.block).map(|(kind, _)| kind);
            if matches!(hearth, Some(Hearth::Pit | Hearth::Oven)) {
                self.reports.did(player, Feat::Fire);
            }
            self.apply(pos, lit);
        }
        lit.is_some()
    }
}

impl TerrainWriter<'_, '_> {
    /// Tell whether the chimney of a furnace stands on this cell.
    pub(crate) fn has_chimney(&self, pos: BlockPos) -> bool {
        let above = self.block(BlockPos(pos.0 + IVec3::Y));
        let def = self.fires.blocks.bloomery;
        def.is_some_and(|def| above == Some(def.chimney))
    }

    /// Put out the furnace below a chimney that has just gone. So none ever burns without one,
    /// not even in a save.
    pub(crate) fn stifle(&mut self, chimney: BlockPos) {
        let pos = BlockPos(chimney.0 - IVec3::Y);
        let Some((def, cell)) = self.fires.blocks.bloomery.zip(self.cell(pos))
        else {
            return;
        };
        if cell.block == def.lit
            && !self.has_chimney(pos)
            && let Some(out) = self.fires.blocks.extinguished(cell)
        {
            tracing::debug!("the furnace at {pos:?} has lost its chimney");
            self.write(pos, out);
        }
    }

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

    use voxelith_core::{LocalIndex, PitTop, Rack};

    /// A flame counts by its distance, on whichever side of a chunk border it burns.
    #[test]
    fn flames_are_near_across_chunks() {
        let content = crate::tests::Harness::pack();
        let mut fires = Fires::try_from(&*content).unwrap();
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

    /// Only a change near a kiln or above it makes anybody look, and only at that kiln.
    #[test]
    fn far_changes_disturb_no_kiln() {
        let content = crate::tests::Harness::pack();
        let mut fires = Fires::try_from(&*content).unwrap();
        let cell = |x, y, z| BlockPos(IVec3::new(x, y, z));
        let [here, there] = [cell(0, 60, 0), cell(500, 60, 0)];
        for pile in [here, there] {
            fires.piles.entry(pile.column()).or_default().insert(pile);
        }
        for (at, expected) in [
            (cell(250, 60, 0), None),
            (cell(1, 200, 0), None),
            (cell(0, 20, 0), None),
            (cell(0, 200, 0), Some(here)),
            (cell(1, 60, 0), Some(here)),
            (cell(-20, 70, 20), Some(here)),
            (cell(501, 59, 0), Some(there)),
        ] {
            fires.disturb(at);
            let looked = fires.take_disturbed();
            assert_eq!(looked.into_iter().collect::<Vec<_>>(), {
                Vec::from_iter(expected)
            });
        }
    }

    /// Many changes at once find the same kilns as each of them alone would, across all
    /// borders of columns.
    #[test]
    fn a_batch_disturbs_what_its_changes_do() {
        let content = crate::tests::Harness::pack();
        let mut fires = Fires::try_from(&*content).unwrap();
        let mut random = fastrand::Rng::with_seed(7);
        for spread in [40, 100, 300] {
            let mut cell = || {
                let mut place = |most| random.i32(-most..most);
                BlockPos(IVec3::new(
                    place(spread),
                    place(90) + 90,
                    place(spread),
                ))
            };
            let mut piles: HashSet<_> = (0..200).map(|_| cell()).collect();
            let mut changes: Vec<_> = (0..30).map(|_| cell()).collect();
            // From the first cell of a column two others are near enough.
            changes.push(BlockPos(IVec3::ZERO));
            for far in [Fires::NEAR, Fires::NEAR + 1] {
                piles.insert(BlockPos(IVec3::new(-far, 0, far)));
                piles.insert(BlockPos(IVec3::new(far, 0, -far)));
            }
            let expected: HashSet<_> = piles
                .iter()
                .filter(|&&pile| {
                    changes.iter().any(|&it| Fires::reaches(it, pile))
                })
                .copied()
                .collect();
            assert!(!expected.is_empty() && expected.len() < piles.len());
            fires.piles.clear();
            for &pile in &piles {
                fires.piles.entry(pile.column()).or_default().insert(pile);
            }
            for &at in &changes {
                fires.disturb(at);
            }
            assert_eq!(fires.take_disturbed(), expected, "{spread}");
            assert!(fires.take_disturbed().is_empty());
        }
    }

    /// Print what a felled tree and a broken roof cost among thousands of kilns, near and
    /// far, next to a look at every kiln for each change.
    #[test]
    #[ignore = "a measurement for release builds"]
    fn measure_changes_among_kilns() {
        let content = crate::tests::Harness::pack();
        let cell = |x, y, z| BlockPos(IVec3::new(x, y, z));
        for (scene, far) in [("near", 0), ("far", 1000)] {
            let mut fires = Fires::try_from(&*content).unwrap();
            for it in 0..8192 {
                let pile = cell(far + it % 128, 60, 2 * (it / 128));
                fires.piles.entry(pile.column()).or_default().insert(pile);
            }
            for (edit, [x, y, z]) in
                [("tree", [7, 12, 7]), ("roof", [32, 1, 32])]
            {
                let changes: Vec<_> = (0..x * y * z)
                    .map(|it| cell(it % x, 70 + it / x / z, it / x % z))
                    .collect();
                let time = |look: &mut dyn FnMut() -> usize| {
                    let times = (0..20).map(|_| {
                        let start = std::time::Instant::now();
                        std::hint::black_box(look());
                        start.elapsed()
                    });
                    times.min().unwrap()
                };
                let one_by_one = time(&mut || {
                    let mut found: HashSet<BlockPos> = HashSet::new();
                    for &at in &changes {
                        let piles = fires.piles.values().flatten();
                        found.extend(
                            piles.filter(|&&it| Fires::reaches(at, it)),
                        );
                    }
                    found.len()
                });
                let together = time(&mut || {
                    for &at in &changes {
                        fires.disturb(at);
                    }
                    fires.take_disturbed().len()
                });
                println!(
                    "{scene} {edit}, {} cells: {one_by_one:?} one by one, \
                     {together:?} together",
                    changes.len()
                );
            }
        }
    }

    /// Relighting and extinguishing keep the same rack and fuel.
    #[test]
    fn pit_swaps_preserve_rack_and_refuel() {
        let content = crate::tests::Harness::pack();
        let fires = Fires::try_from(&*content).unwrap();
        let blocks = fires.blocks;
        let mut chunk = Chunk::uniform(BlockId::AIR);
        let index = LocalIndex(0);
        blocks.replace(&mut chunk, index, blocks.pit.cold);
        let batch = FireState::Pit(voxelith_core::Coals {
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
        });
        chunk.fires.insert(index, batch);
        for block in [blocks.pit.lit, blocks.pit.cold] {
            assert!(blocks.replace(&mut chunk, index, block).is_empty());
            assert_eq!(chunk.fires[&index], batch);
        }
    }
}
