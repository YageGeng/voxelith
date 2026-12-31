//! What a click does to the furnace for steel, and what its long fires do to its walls.
use bevy::prelude::*;
use voxelith_core::{
    BlockId, BlockPos, CellState, Feat, FireState, HeldSlot, ItemStack,
    Lighter, MasonryFlaw, RetortAction, RetortDef, RetortSpot, RetortStop,
    RetortView, Wall,
};
use voxelith_protocol::PlayerPose;

use crate::reports::Why;
use crate::{
    ColumnLoader, DropSpawn, Edits, PlayerInventory, WorldClock,
    clock::MinuteTurn, environment::Environment, fire::Fires, luck::Luck,
    terrain::TerrainWriter,
};

/// The hand at a part of the furnace.
#[derive(Clone, Copy)]
pub(crate) struct RetortClick {
    pub(crate) spot: RetortSpot,
    pub(crate) slot: HeldSlot,
    /// The player crouches.
    pub(crate) careful: bool,
}

impl Edits<'_, '_> {
    /// Ask the rule that the clients share what this hand does at a furnace.
    pub(crate) fn retort_action(
        &self,
        grate: BlockPos,
        (spot, careful): (RetortSpot, bool),
        held: Option<&ItemStack>,
        tongs: bool,
    ) -> Option<Result<RetortAction, RetortStop>> {
        let blocks = &self.terrain.fires.blocks;
        let (_, lit) = blocks.hearth(self.terrain.block(grate)?)?;
        let Some(FireState::Retort(inside)) = self.terrain.chunks.fire(grate)
        else {
            return None;
        };
        let hours = self.clock.time().total_hours;
        // Nobody lights a furnace of which a part is out of sight.
        let flaw = self
            .terrain
            .retort_flaw(grate)
            .map_or(Some(MasonryFlaw::Unknown), Result::err);
        let view = RetortView::builder()
            .spot(spot)
            .lit(lit)
            .inside(inside)
            .degrees(inside.degrees(blocks.retort.as_ref()?, lit, hours))
            .flaw(flaw)
            .careful(careful)
            .build();
        blocks.work_retort(view, held, tongs, self.content())
    }

    /// Take so many of a stack, without the heat that the furnace gives them all anew.
    fn anew(held: ItemStack, count: u16) -> ItemStack {
        ItemStack {
            count,
            hot: None,
            ..held
        }
    }

    /// Stoke or light a furnace, or load, close and empty its casket.
    pub(crate) fn retort(
        &mut self,
        id: Entity,
        pos: BlockPos,
        player: &mut PlayerInventory,
        pose: &PlayerPose,
        click: RetortClick,
    ) -> Result<(), Why> {
        let RetortClick {
            spot,
            slot,
            careful,
        } = click;
        let grate = match spot {
            RetortSpot::Grate => pos,
            RetortSpot::Casket => BlockPos(pos.0 - IVec3::Y),
        };
        let held = player.inventory.held(slot).copied();
        let tongs = player.inventory.has_tongs(&self.content().items);
        let at = (spot, careful);
        let action = self.retort_action(grate, at, held.as_ref(), tongs);
        tracing::debug!("{id} at the furnace {grate:?}: {action:?}");
        let action = action.ok_or(Why::Idle)?.map_err(RetortStop::key)?;
        let def = self.terrain.fires.blocks.retort.ok_or(Why::Idle)?;
        // Ignition by hand takes a timed HoldUse, and only the main hand takes things out.
        match action {
            RetortAction::Light(Lighter::Torch) => {
                self.light(id, grate);
                return Ok(());
            },
            RetortAction::Light(Lighter::Drill(_)) => return Ok(()),
            RetortAction::Take | RetortAction::Unload
                if slot == HeldSlot::Offhand =>
            {
                return Err(Why::Rule("only the main hand takes things out"));
            },
            _ => {},
        }
        let Some((FireState::Retort(inside), dirty)) =
            self.terrain.chunks.fire_mut(grate)
        else {
            return Err(Why::Idle);
        };
        *dirty = true;
        let content = &self.terrain.registry.0;
        let rest: Vec<_> = match (action, held) {
            (RetortAction::AddFuel(count, coal), _) => {
                player.spend(slot, count);
                inside.fuel_hours += def.lasts(coal) * f32::from(count);
                Vec::new()
            },
            (RetortAction::AddGoods(count), Some(held)) => {
                player.spend(slot, count);
                Self::load(&mut inside.goods, Self::anew(held, count));
                Vec::new()
            },
            (RetortAction::AddCarbon(count), Some(held)) => {
                player.spend(slot, count);
                Self::load(&mut inside.carbon, Self::anew(held, count));
                Vec::new()
            },
            (RetortAction::Seal, _) => {
                player.spend(slot, 1);
                inside.sealed = true;
                Vec::new()
            },
            (RetortAction::Take | RetortAction::Unload, _) => {
                let out: Vec<_> = if action == RetortAction::Take {
                    self.reports.did(id, Feat::Bake);
                    inside.take(&def).collect()
                } else {
                    inside.unload().collect()
                };
                let bags = &mut player.inventory;
                let rest = out
                    .into_iter()
                    .filter_map(|it| bags.put_back(slot, it, content));
                rest.collect()
            },
            _ => Vec::new(),
        };
        player.queue_snapshot();
        self.no_room(id, pose, rest);
        Ok(())
    }
}

impl TerrainWriter<'_, '_> {
    /// Look at the furnace around a grate. Without an answer a part of it is not loaded.
    fn retort_flaw(&self, grate: BlockPos) -> Option<Result<(), MasonryFlaw>> {
        let blocks = &self.registry.0.blocks;
        let def = self.fires.blocks.retort?;
        def.flaw(grate, blocks, |at| self.block(at))
    }

    /// Note whether a furnace that burns is whole, unless what is there to see does not tell.
    fn inspect(&mut self, grate: BlockPos) {
        let Some(found) = self.retort_flaw(grate) else {
            return;
        };
        if let Some((FireState::Retort(inside), dirty)) =
            self.chunks.fire_mut(grate)
            && inside.whole != found.is_ok()
        {
            tracing::debug!("the furnace at {grate:?} is now {found:?}");
            inside.whole = found.is_ok();
            *dirty = true;
        }
    }

    /// Look again at every burning furnace that a changed block belongs to, and let everything
    /// fall out of a casket that has gone.
    pub(crate) fn touch_retorts(&mut self, pos: BlockPos, looks: [BlockId; 2]) {
        let Some(def) = self.fires.blocks.retort else {
            return;
        };
        let blocks = &self.registry.0.blocks;
        let kinds = looks.map(|it| blocks.kind(it));
        let [old, new] = kinds;
        if old == new || !kinds.iter().any(|&it| def.matters(it)) {
            return;
        }
        if old == def.casket {
            self.spill_casket(BlockPos(pos.0 - IVec3::Y), &def);
        }
        for grate in RetortDef::grates_around(pos) {
            if self.block(grate) == Some(def.lit) {
                self.inspect(grate);
            }
        }
    }

    /// Drop what was in the casket above a grate.
    fn spill_casket(&mut self, grate: BlockPos, def: &RetortDef) {
        if let Some((FireState::Retort(inside), dirty)) =
            self.chunks.fire_mut(grate)
        {
            let left = inside.spill(def);
            *dirty |= !left.is_empty();
            let above = BlockPos(grate.0 + IVec3::Y);
            for stack in left {
                self.drops.writer.write(DropSpawn::at_block(above, stack));
            }
        }
    }
}

impl Fires {
    /// Look at all furnaces for steel once per game minute: at their walls, which can have come
    /// into memory later than the fire, and at what the last long fire has done to them. Whoever
    /// is quick to open the door changes nothing about that, because it counts at once.
    pub(crate) fn weather_walls(
        mut terrain: TerrainWriter<'_, '_>,
        mut environment: ResMut<'_, Environment>,
        (clock, loader): (Res<'_, WorldClock>, Res<'_, ColumnLoader>),
        (mut luck, mut minute): (Local<'_, Luck>, Local<'_, MinuteTurn>),
    ) {
        let Some(def) = terrain.fires.blocks.retort else {
            return;
        };
        let due = std::mem::take(&mut terrain.fires.weathered);
        let turned = minute.turned(&clock.time());
        if !turned && due.is_empty() {
            return;
        }
        // Cold furnaces have nothing to tell once their walls have been looked at.
        let retort = |(pos, lost): (BlockPos, f32)| {
            let worn = match terrain.chunks.fire(pos) {
                Some(FireState::Retort(inside)) => inside.worn,
                _ => 0.,
            };
            let lit = terrain.block(pos) == Some(def.lit);
            (lit || worn + lost > 0.).then_some((pos, lit, worn, lost))
        };
        let pits = terrain.fires.pits().filter(|it| !due.contains_key(it));
        let others = turned.then(|| pits.map(|pos| (pos, 0.)));
        let all = due.iter().map(|(&pos, &lost)| (pos, lost));
        let all = all.chain(others.into_iter().flatten());
        let mut found: Vec<_> = all.filter_map(retort).collect();
        // The chances fall in the same order in every run.
        found.sort_unstable_by_key(|(pos, ..)| pos.0.to_array());
        for (grate, lit, worn, lost) in found {
            if lit {
                terrain.inspect(grate);
            }
            if worn + lost <= 0. {
                continue;
            }
            // Nobody rolls for half of the walls, but in the moment in which the others are
            // there as well. Until then nobody changes them, see [`Edits::settled`].
            if RetortDef::walls_around(grate)
                .any(|at| loader.awaits(at, &terrain.chunks))
            {
                terrain.fires.weathered.insert(grate, lost);
                continue;
            }
            let walls = RetortDef::walls_around(grate)
                .filter_map(|at| Some((at, terrain.block(at)?)));
            let walls: Vec<_> = walls.collect();
            if let Some((FireState::Retort(inside), dirty)) =
                terrain.chunks.fire_mut(grate)
            {
                inside.worn = 0.;
                *dirty = true;
            }
            for (at, block) in walls {
                let wall = Wall::of(&def.walls, block);
                let broken = luck.f32();
                if let Some(wall) = wall
                    && broken < wall.breaks * (worn + lost)
                {
                    tracing::debug!("the heat has cracked the wall at {at:?}");
                    terrain.write(at, CellState::from(wall.cracked));
                    environment.edited(at.column());
                }
            }
        }
    }
}
