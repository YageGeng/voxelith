//! What a click does to the hearth of a walled kiln, and what comes of a firing.
use bevy::prelude::*;
use voxelith_core::{
    BlockId, BlockPos, CellState, Chamber, DomeAction, DomeDef, DomeStop,
    DomeView, Feat, FireState, HeldSlot, ItemStack, Lighter, MasonryFlaw, Wall,
};
use voxelith_protocol::PlayerPose;

use crate::{
    ColumnLoader, Edits, PlayerInventory, WorldClock, clock::MinuteTurn,
    edits::Reach, environment::Environment, fire::Fires, luck::Luck,
    power::Bystanders, reports::Why, terrain::TerrainWriter,
};

impl Edits<'_, '_> {
    /// Ask the rule that the clients share what this hand does at the hearth of a kiln.
    pub(crate) fn dome_action(
        &self,
        hearth: BlockPos,
        held: Option<&ItemStack>,
    ) -> Option<Result<DomeAction, DomeStop>> {
        let blocks = &self.terrain.fires.blocks;
        let (_, lit) = blocks.hearth(self.terrain.block(hearth)?)?;
        let Some(FireState::Dome(inside)) = self.terrain.chunks.fire(hearth)
        else {
            return None;
        };
        // Nobody lights a kiln of which a part is out of sight.
        let (flaw, chamber) = self.terrain.survey_dome(hearth, inside.heat)?;
        let flaw = flaw.map_or(Some(MasonryFlaw::Unknown), Result::err);
        let view = DomeView::builder()
            .lit(lit)
            .inside(inside)
            .chamber(chamber)
            .flaw(flaw)
            .build();
        blocks.work_dome(view, held, self.content())
    }

    /// Stoke or light the hearth of a kiln.
    pub(crate) fn dome(
        &mut self,
        id: Entity,
        hearth: BlockPos,
        player: &mut PlayerInventory,
        slot: HeldSlot,
    ) -> Result<(), Why> {
        let held = player.inventory.held(slot).copied();
        let action = self.dome_action(hearth, held.as_ref());
        tracing::debug!("{id} at the kiln {hearth:?}: {action:?}");
        let action = action.ok_or(Why::Idle)?.map_err(DomeStop::key)?;
        let def = self.terrain.fires.blocks.dome.ok_or(Why::Idle)?;
        match action {
            DomeAction::Light(Lighter::Torch) => {
                self.light(id, hearth);
            },
            // Ignition by hand takes a timed HoldUse.
            DomeAction::Light(Lighter::Drill(_)) => {},
            DomeAction::AddFuel(count, coal) => {
                let Some((FireState::Dome(inside), dirty)) =
                    self.terrain.chunks.fire_mut(hearth)
                else {
                    return Err(Why::Idle);
                };
                inside.stoke(&def, coal, count);
                *dirty = true;
                player.spend(slot, count);
                player.queue_snapshot();
                // Another heat is enough for other things.
                self.terrain.inspect_dome(hearth);
            },
        }
        Ok(())
    }
}

/// What is wrong with the walls of a kiln, if that is known, and what stands in it.
type DomeSurvey = (Option<Result<(), MasonryFlaw>>, Chamber);

impl TerrainWriter<'_, '_> {
    /// Look at the kiln around a hearth, for a fire of some heat.
    fn survey_dome(&self, hearth: BlockPos, heat: u16) -> Option<DomeSurvey> {
        let blocks = &self.registry.0.blocks;
        let def = self.fires.blocks.dome?;
        let block = |at| self.block(at);
        let flaw = def.flaw(hearth, blocks, block);
        Some((flaw, DomeDef::chamber(hearth, heat, blocks, block)))
    }

    /// Note whether a kiln is whole and has anything to bake.
    pub(crate) fn inspect_dome(&mut self, hearth: BlockPos) {
        let Some(FireState::Dome(inside)) = self.chunks.fire(hearth) else {
            return;
        };
        let Some((flaw, chamber)) = self.survey_dome(hearth, inside.heat)
        else {
            return;
        };
        if let Some((FireState::Dome(inside), dirty)) =
            self.chunks.fire_mut(hearth)
            && inside.look(flaw, chamber)
        {
            tracing::debug!("the kiln at {hearth:?} is now {inside:?}");
            *dirty = true;
        }
    }

    /// Remember every kiln that a changed block belongs to, to look at it once the whole edit is
    /// done. Whoever moves anything in the chamber lets the heat out, and the firing begins anew.
    pub(crate) fn touch_domes(&mut self, pos: BlockPos, looks: [BlockId; 2]) {
        let Some(def) = self.fires.blocks.dome else {
            return;
        };
        let blocks = &self.registry.0.blocks;
        let raw = looks
            .iter()
            .any(|&it| blocks.def(it).is_some_and(|def| def.fires().is_some()));
        let kinds = looks.map(|it| blocks.kind(it));
        let [old, new] = kinds;
        let builds = old != new && kinds.iter().any(|&it| def.matters(it));
        if !raw && !builds {
            return;
        }
        for hearth in DomeDef::hearths_around(pos) {
            if !self.block(hearth).is_some_and(|it| def.is_hearth(it)) {
                continue;
            }
            let moved = DomeDef::chamber_around(hearth).any(|at| at == pos);
            if raw
                && moved
                && let Some((FireState::Dome(inside), dirty)) =
                    self.chunks.fire_mut(hearth)
                && inside.baked > 0.
            {
                inside.baked = 0.;
                *dirty = true;
            }
            self.fires.touched_domes.insert(hearth);
        }
    }

    /// Look at all kilns that an edit has touched, each of them once.
    pub(crate) fn inspect_domes(&mut self) {
        for hearth in std::mem::take(&mut self.fires.touched_domes) {
            self.inspect_dome(hearth);
        }
    }
}

impl Fires {
    /// Finish the firings that are over, and look at all burning kilns once per game minute, whose
    /// walls can have come into memory later than the fire.
    pub(crate) fn settle_domes(
        mut terrain: TerrainWriter<'_, '_>,
        mut environment: ResMut<'_, Environment>,
        (clock, loader): (Res<'_, WorldClock>, Res<'_, ColumnLoader>),
        (mut near, bodies): (Bystanders<'_, '_>, Query<'_, '_, &PlayerPose>),
        (mut luck, mut minute): (Local<'_, Luck>, Local<'_, MinuteTurn>),
    ) {
        let Some(def) = terrain.fires.blocks.dome else {
            return;
        };
        let due = std::mem::take(&mut terrain.fires.domes);
        let turned = minute.turned(&clock.time());
        if !turned && due.is_empty() {
            return;
        }
        let others = turned.then(|| terrain.fires.pits());
        let others =
            others.into_iter().flatten().filter(|it| !due.contains(it));
        let all = due.iter().copied().chain(others);
        let mut found: Vec<_> = all
            .filter_map(|pos| match terrain.chunks.fire(pos) {
                Some(FireState::Dome(inside)) => {
                    let lit = terrain.block(pos) == Some(def.lit);
                    (lit || inside.fired.is_some())
                        .then_some((pos, inside.fired))
                },
                _ => None,
            })
            .collect();
        // The chances fall in the same order in every run.
        found.sort_unstable_by_key(|(pos, _)| pos.0.to_array());
        for (hearth, fired) in found {
            if let Some(heat) = fired {
                let mut cells = DomeDef::walls_around(hearth)
                    .chain(DomeDef::chamber_around(hearth));
                // Nobody fires half of a load, or rolls for half of the walls. Until all of them
                // are there nobody changes the others, see [`Edits::settled`].
                if cells.any(|at| loader.awaits(at, &terrain.chunks)) {
                    terrain.fires.domes.insert(hearth);
                    continue;
                }
                let load = terrain.fired_load(hearth, heat);
                // What comes out can be higher than what went in, and would hold somebody.
                let blocks = &terrain.registry.0.blocks;
                let held = |&(at, cell): &(BlockPos, CellState)| {
                    let looks =
                        [terrain.block(at).unwrap_or(BlockId::AIR), cell.block];
                    let mut bodies = bodies.iter();
                    bodies.any(|it| Reach::grows_into(blocks, it, at, looks))
                };
                if load.iter().any(held) {
                    terrain.fires.domes.insert(hearth);
                    continue;
                }
                terrain.unload_dome(hearth, load, &def, &mut luck);
                for at in DomeDef::walls_around(hearth) {
                    environment.edited(at.column());
                }
                near.notice(hearth, Feat::Kiln);
                continue;
            }
            terrain.inspect_dome(hearth);
        }
    }
}

impl TerrainWriter<'_, '_> {
    /// List what comes of everything in a kiln that this heat was enough for.
    fn fired_load(
        &self,
        hearth: BlockPos,
        heat: u16,
    ) -> Vec<(BlockPos, CellState)> {
        let blocks = &self.registry.0.blocks;
        let done = DomeDef::chamber_around(hearth).filter_map(|at| {
            let (made, needs) = blocks.def(self.block(at)?)?.fires()?;
            (needs <= heat).then_some((at, CellState::from(made)))
        });
        done.collect()
    }

    /// Put the finished load into its place, and let the heat crack some of the walls.
    fn unload_dome(
        &mut self,
        hearth: BlockPos,
        mut cells: Vec<(BlockPos, CellState)>,
        def: &DomeDef,
        luck: &mut Luck,
    ) {
        if let Some((FireState::Dome(inside), dirty)) =
            self.chunks.fire_mut(hearth)
        {
            inside.fired = None;
            *dirty = true;
        }
        tracing::debug!("the kiln at {hearth:?} fired {} pieces", cells.len());
        let cracked = DomeDef::walls_around(hearth).filter_map(|at| {
            let wall = Wall::of(&def.walls, self.block(at)?)?;
            (luck.f32() < wall.breaks)
                .then_some((at, CellState::from(wall.cracked)))
        });
        cells.extend(cracked);
        // Even if nothing has changed, the next load begins from here.
        self.fires.touched_domes.insert(hearth);
        // A stack stands on one of its own kind, so all of them change at once.
        self.write_all(&cells);
    }
}
