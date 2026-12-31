//! Let hoppers empty one container into another.
//!
//! Once in a second every hopper in the loaded land lets one piece go and takes another one in.
//! The lowest hopper goes first, so nothing gets through two of them in the same second. What
//! nobody has loaded neither moves nor makes up for it later.
use std::time::Duration;

use bevy::{
    ecs::system::SystemParam,
    math::DVec3,
    platform::collections::{HashMap, HashSet},
    prelude::*,
};
use voxelith_core::{
    BlockDef, BlockId, BlockPos, ChestSlots, ColumnPos, Content, Conveyor,
    Feat, Outlet, Stash,
};
use voxelith_protocol::{DroppedItem, ItemPosition, Noise, PlayerPose};

use crate::{
    ChunkMap, ColumnLoader, ItemBody, PlayerInventory, WorldClock,
    reports::Reports, wildlife::Voices, world::Registry,
};

/// Every hopper in the loaded land.
#[derive(Resource, Default)]
pub(crate) struct Hoppers {
    /// All of them, by their columns.
    cells: HashMap<ColumnPos, HashSet<BlockPos>>,
    /// When a hopper was last to be heard in each small piece of the land.
    heard: HashMap<IVec3, Duration>,
    /// The seconds since the last round.
    waited: f32,
}

/// The containers during one round.
#[derive(SystemParam)]
pub(crate) struct Haulage<'w, 's> {
    chunks: ResMut<'w, ChunkMap>,
    registry: Res<'w, Registry>,
    loader: Res<'w, ColumnLoader>,
    clock: Res<'w, WorldClock>,
    commands: Commands<'w, 's>,
    drops: Query<
        'w,
        's,
        (
            Entity,
            &'static ItemPosition,
            &'static mut DroppedItem,
            &'static ItemBody,
        ),
    >,
    /// The containers in which something has changed.
    changed: Local<'s, Vec<BlockPos>>,
}

/// Whoever hears a hopper, stands beside one or looks into a container.
#[derive(SystemParam)]
pub(crate) struct Onlookers<'w, 's> {
    players: Query<
        'w,
        's,
        (Entity, &'static PlayerPose, &'static mut PlayerInventory),
    >,
    reports: Reports<'w>,
    voices: Voices<'w, 's>,
}

impl Hoppers {
    /// So near a hopper somebody counts as the one who has built it.
    const WITNESS: f64 = 16.;
    /// The real time for which all hoppers of a piece of land stay silent after one of them was
    /// to be heard, and how many blocks such a piece is wide.
    const HUSH: Duration = Duration::from_secs(3);
    const PIECE: i32 = 8;

    /// Remember a hopper that has come or gone.
    pub(crate) fn note(
        &mut self,
        pos: BlockPos,
        [old, new]: [BlockId; 2],
        content: &Content,
    ) {
        if content.is_hopper(new) {
            self.cells.entry(pos.column()).or_default().insert(pos);
        } else if content.is_hopper(old)
            && let Some(cells) = self.cells.get_mut(&pos.column())
        {
            cells.remove(&pos);
            if cells.is_empty() {
                self.cells.remove(&pos.column());
            }
        }
    }

    /// Take over all hoppers of a column that has just been published.
    pub(crate) fn load(&mut self, column: ColumnPos, hoppers: Vec<BlockPos>) {
        if !hoppers.is_empty() {
            self.cells.entry(column).or_default().extend(hoppers);
        }
    }

    /// Forget the hoppers of a column that goes to the disk.
    pub(crate) fn unload(&mut self, column: ColumnPos) {
        self.cells.remove(&column);
    }

    /// Tell whether there is a hopper in a cell.
    fn has(&self, pos: BlockPos) -> bool {
        let cells = self.cells.get(&pos.column());
        cells.is_some_and(|cells| cells.contains(&pos))
    }

    /// Tell whether it has been silent around a hopper for long enough, and let it be heard then.
    fn rings(&mut self, pos: BlockPos, now: Duration) -> bool {
        let piece = pos.0.div_euclid(IVec3::splat(Self::PIECE));
        let due = !self.heard.contains_key(&piece);
        if due {
            self.heard.insert(piece, now);
        }
        due
    }

    /// Let every hopper move one piece on, as often as it takes.
    pub(crate) fn run(
        mut hoppers: ResMut<'_, Self>,
        fixed: Res<'_, Time<Fixed>>,
        mut haulage: Haulage<'_, '_>,
        mut around: Onlookers<'_, '_>,
    ) {
        if haulage.clock.paused() {
            return;
        }
        hoppers.waited += fixed.delta_secs();
        if hoppers.waited < Conveyor::PACE {
            return;
        }
        // One long step is still a single round, because nothing makes up for lost time.
        hoppers.waited %= Conveyor::PACE;
        if hoppers.cells.is_empty() {
            return;
        }
        let mut all: Vec<_> =
            hoppers.cells.values().flatten().copied().collect();
        // Nothing ever slides up, so the goal of a hopper has had its turn before.
        all.sort_unstable_by_key(|it| (it.0.y, it.0.x, it.0.z));
        let mut lying = haulage.lying(&hoppers);
        let mut busy = Vec::new();
        for hopper in all {
            let Some(own) = haulage.container(hopper) else {
                continue;
            };
            let goal = match Conveyor::outlet(hopper, |at| haulage.def(at)) {
                // It goes on when the whole way is back in memory.
                Outlet::Unknown => continue,
                Outlet::Nowhere => None,
                Outlet::Into(goal) => Some(goal),
            };
            let before = haulage.chunks.chest(hopper);
            let mut slots = before;
            haulage.cool(&mut slots);
            if goal.is_some_and(|it| haulage.send((&own, &mut slots), it)) {
                busy.push(hopper);
            }
            haulage.draw(hopper, (&own, &mut slots));
            let drops = lying.remove(&hopper).unwrap_or_default();
            haulage.collect((&own, &mut slots), drops);
            if slots != before {
                let content = &haulage.registry.0;
                haulage.chunks.set_chest(hopper, slots, content);
                haulage.changed.push(hopper);
            }
        }
        let now = fixed.elapsed();
        hoppers
            .heard
            .retain(|_, last| now.abs_diff(*last) < Self::HUSH);
        for &pos in &busy {
            if hoppers.rings(pos, now) {
                let at = pos.0.as_dvec3() + 0.5;
                around.voices.noise(Noise::Hopper, at);
            }
        }
        around.notice(&haulage.changed, &busy);
        haulage.changed.clear();
    }
}

impl Haulage<'_, '_> {
    /// Look up a block with everything that is known about it, also inside of water.
    fn def(&self, pos: BlockPos) -> Option<&BlockDef> {
        let cell = self.chunks.cell(pos)?;
        self.registry.0.blocks.def(cell.occupant())
    }

    /// Tell how a cell stores things. A pot over a fire is no block, and so it counts as
    /// nothing.
    fn container(&self, pos: BlockPos) -> Option<Stash> {
        self.registry.0.stash(self.chunks.cell(pos)?.occupant())
    }

    /// Forget the heat of whatever has gone cold, so that it stacks with the rest.
    fn cool(&self, slots: &mut ChestSlots) {
        let hours = self.clock.time().total_hours;
        for stack in slots.0.iter_mut().flatten() {
            stack.cool(hours);
        }
    }

    /// Change a container where it is, because a copy of every chest would take most of the
    /// time. Tells whether anything has moved.
    fn adjust(
        &mut self,
        pos: BlockPos,
        change: impl FnOnce(&mut ChestSlots, &Content) -> bool,
    ) -> bool {
        let hours = self.clock.time().total_hours;
        let cooled = self.chunks.cool_chest(pos, hours);
        let Some(chunk) = self.chunks.0.get_mut(&pos.chunk()) else {
            return false;
        };
        let slots = chunk.chests.entry(pos.local()).or_default();
        let moved = change(slots, &self.registry.0);
        chunk.dirty |= moved;
        // Like after any other change, only a container with something in it has an entry.
        if *slots == ChestSlots::default() {
            chunk.chests.remove(&pos.local());
            chunk.cellars.remove(&pos.local());
        }
        if moved || cooled {
            self.changed.push(pos);
        }
        moved
    }

    /// Let the first piece go that finds room in another container, and tell whether any has.
    fn send(
        &mut self,
        (own, slots): (&Stash, &mut ChestSlots),
        goal: BlockPos,
    ) -> bool {
        // Most hoppers have nothing to do most of the time.
        if slots.0.iter().all(Option::is_none) {
            return false;
        }
        let Some(into) = self.container(goal) else {
            return false;
        };
        // What belongs to other people is none of our business, whether it gets more or less.
        if self.loader.is_claimed(goal) {
            return false;
        }
        self.adjust(goal, |rest, content| {
            own.pass(slots, (&into, rest), content)
        })
    }

    /// Take one piece out of the container above a hopper, unless it belongs to people who live
    /// there. Another hopper lets its things go by itself.
    fn draw(
        &mut self,
        hopper: BlockPos,
        (own, slots): (&Stash, &mut ChestSlots),
    ) {
        let above = BlockPos(hopper.0 + IVec3::Y);
        let hopper = self.def(above).is_some_and(|def| def.conveys().is_some());
        let Some(source) = self.container(above).filter(|_| !hopper) else {
            return;
        };
        // An empty container has no entry.
        let chunk = self.chunks.0.get(&above.chunk());
        if chunk.is_none_or(|it| !it.chests.contains_key(&above.local()))
            || self.loader.is_claimed(above)
        {
            return;
        }
        self.adjust(above, |rest, content| {
            source.pass(rest, (own, slots), content)
        });
    }

    /// Find everything that has fallen into a hopper or onto it, and that somebody could pick
    /// up. What the dead have left waits for its owner.
    fn lying(&self, hoppers: &Hoppers) -> HashMap<BlockPos, Vec<Entity>> {
        let mut lying: HashMap<_, Vec<_>> = HashMap::default();
        for (entity, pos, item, body) in &self.drops {
            if body.keep_separate || !body.is_loose(&item.stack) {
                continue;
            }
            // Only one of two hoppers on top of each other gets it.
            let at = BlockPos::from(pos.0);
            let cells = [at, BlockPos(at.0 - IVec3::Y)];
            if let Some(hopper) = cells.into_iter().find(|&at| hoppers.has(at))
            {
                lying.entry(hopper).or_default().push(entity);
            }
        }
        lying
    }

    /// Put the first of these stacks of which anything finds room into a hopper. The rest of it
    /// stays where it is.
    fn collect(
        &mut self,
        (own, slots): (&Stash, &mut ChestSlots),
        drops: Vec<Entity>,
    ) {
        let hours = self.clock.time().total_hours;
        for entity in drops {
            let Ok((_, _, mut item, _)) = self.drops.get_mut(entity) else {
                continue;
            };
            let mut found = item.stack;
            found.cool(hours);
            match own.feed(slots, found, &self.registry.0) {
                Some(left) if left.count == found.count => continue,
                Some(left) => item.stack = left,
                None => self.commands.entity(entity).despawn(),
            }
            return;
        }
    }
}

impl Onlookers<'_, '_> {
    /// Refresh the screens of those who look into a container that has changed, and tell
    /// everybody beside a hopper that has let something go.
    fn notice(&mut self, changed: &[BlockPos], busy: &[BlockPos]) {
        for (player, pose, mut inventory) in &mut self.players {
            if inventory.chest.is_some_and(|it| changed.contains(&it)) {
                inventory.queue_snapshot();
            }
            let near = |pos: &BlockPos| {
                let at = pos.0.as_dvec3() + DVec3::splat(0.5);
                pose.position.distance(at) < Hoppers::WITNESS
            };
            if busy.iter().any(near) {
                self.reports.did(player, Feat::Haul);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use bevy::ecs::system::RunSystemOnce;
    use voxelith_core::{Chunk, ChunkPos, ItemStack};

    use super::*;
    use crate::tests::Harness;

    /// Only hoppers are on the list, and only as long as they are there.
    #[test]
    fn hoppers_come_and_go() {
        let content = Harness::pack();
        let id =
            |code: &str| content.blocks.id(&format!("base:{code}")).unwrap();
        let mut hoppers = Hoppers::default();
        let pos = BlockPos(IVec3::splat(40));
        let (air, hopper) = (BlockId::AIR, id("hopper"));
        for (looks, known) in [
            ([air, id("chute")], false),
            ([id("chute"), hopper], true),
            ([hopper, hopper], true),
            ([hopper, id("chest")], false),
        ] {
            hoppers.note(pos, looks, &content);
            assert_eq!(hoppers.has(pos), known);
            assert_eq!(hoppers.cells.is_empty(), !known);
        }
        hoppers.load(pos.column(), vec![pos]);
        // A whole wall of them makes one sound.
        let near = BlockPos(pos.0 + IVec3::new(7, 7, 0));
        let far = BlockPos(pos.0 - IVec3::X);
        let rings = [pos, near, far, far]
            .map(|it| hoppers.rings(it, Duration::from_secs(10)));
        assert_eq!(rings, [true, false, true, false]);
        hoppers.unload(pos.column());
        assert!(!hoppers.has(pos) && hoppers.cells.is_empty());
    }

    /// A thousand hoppers, all of them with a chest above and something to do in every round,
    /// take less than a millisecond, whether things fall straight down or slide a long way,
    /// and also if nothing finds any room.
    #[test]
    fn a_thousand_hoppers_fit_into_a_tick() {
        for (name, chutes, full) in [
            ("falls", 0, false),
            ("slides", 15, false),
            ("stuck", 0, true),
        ] {
            let late = Hoppers::measure(name, chutes, full);
            // Without optimization everything takes many times as long.
            let most = if cfg!(debug_assertions) { 40 } else { 1 };
            assert!(late.as_millis() < most, "{name}: {late:?}");
        }
    }

    impl Hoppers {
        /// Run many rounds with a thousand busy hoppers, and tell how long all but the slowest
        /// of them take at the most.
        fn measure(name: &str, chutes: i32, full: bool) -> Duration {
            let mut h = Harness::new(&format!("hoppers-{name}"));
            let world = h.app.world_mut();
            let clock = world.resource::<WorldClock>();
            let awake = WorldClock::builder().time(clock.time());
            let awake = awake.calendar(clock.calendar()).paused(false).build();
            world.insert_resource(awake);
            let content = Harness::pack();
            let id = |code: &str| {
                content.blocks.id(&format!("base:{code}")).unwrap()
            };
            let some = |code: &str, count| {
                let item = content.items.id(&format!("base:{code}")).unwrap();
                ItemStack::fresh(item, count, &content)
            };
            // As many kinds of things as there are slots, so that each one has to be tried.
            let kinds = content.items.iter().filter(|(id, def)| {
                def.max_stack == 64 && content.carrier(*id).is_none()
            });
            let mut kinds =
                kinds.map(|it| ItemStack::fresh(it.0, 64, &content));
            let mixed = ChestSlots(std::array::from_fn(|_| {
                kinds.next().expect("enough kinds")
            }));
            let filled = ChestSlots([some("stone", 64); ChestSlots::LEN]);
            let mut chunks = ChunkMap::default();
            for (x, y, z) in (0..2)
                .flat_map(|x| (0..5).map(move |y| (x, y)))
                .flat_map(|(x, y)| (0..7).map(move |z| (x, y, z)))
            {
                let air = Chunk::uniform(BlockId::AIR);
                chunks.0.insert(ChunkPos(IVec3::new(x, y, z)), air);
            }
            let mut put = |pos: BlockPos, block, slots| {
                let chunk = chunks.0.get_mut(&pos.chunk()).unwrap();
                chunk.set_environment(pos.local(), block);
                if let Some(slots) = slots {
                    chunk.chests.insert(pos.local(), slots);
                }
            };
            let mut hoppers = Hoppers::default();
            for n in 0..1000 {
                // Five layers of rows from the west to the east.
                let at = IVec3::new(2, n / 200 * 8 + 4, n % 200);
                let above = if full { mixed } else { filled };
                put(BlockPos(at + IVec3::Y), id("chest"), Some(above));
                put(BlockPos(at), id("hopper"), None);
                for x in 0..chutes {
                    let at = at + IVec3::new(x, -1, 0);
                    put(BlockPos(at), id("chute-east"), None);
                }
                let goal = BlockPos(at + IVec3::new(chutes, -1, 0));
                put(goal, id("chest"), full.then_some(filled));
                let looks = [BlockId::AIR, id("hopper")];
                hoppers.note(BlockPos(at), looks, &content);
            }
            world.insert_resource(chunks);
            world.insert_resource(hoppers);
            let mut times = Vec::new();
            for _ in 0..60 {
                let step = Duration::from_secs(1);
                world.resource_mut::<Time<Fixed>>().advance_by(step);
                let start = Instant::now();
                world.run_system_once(Hoppers::run).unwrap();
                times.push(start.elapsed());
            }
            let chunks = world.resource::<ChunkMap>();
            let goal = BlockPos(IVec3::new(2 + chutes, 3, 0));
            let come = chunks.chest(goal).0[0].map_or(0, |it| it.count);
            // The first round only fills the hoppers.
            assert_eq!(come, if full { 64 } else { 59 });
            // The machine has something else to do once in a while.
            times.sort_unstable();
            let [usual, late] = [30, 56].map(|it| times[it]);
            println!("{name}: usually {usual:?}, 95 % within {late:?}");
            late
        }
    }
}
