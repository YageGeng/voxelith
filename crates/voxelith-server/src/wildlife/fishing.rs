//! Lines in the water, and the fish that are left there.
use std::time::Duration;

use bevy::{ecs::system::SystemParam, math::DVec3, prelude::*};
use typed_builder::TypedBuilder;
use voxelith_core::{
    Angling, BlockPos, BlockShape, CHUNK_SIZE, ChunkPos, ItemId, Plenty, School,
};
use voxelith_protocol::{Angler, Noise, PlayerPose};

use super::{Voices, Wildlife};
use crate::{WorldClock, movement::Movement, weather::Weather};

/// The line of one player, of which clients only see the float.
#[derive(Component, Clone, Copy, TypedBuilder)]
pub(super) struct Line {
    cell: BlockPos,
    float: DVec3,
    /// How many were left at the last look.
    #[builder(default = Plenty::None)]
    plenty: Plenty,
    /// When the next fish bites, if there is any left.
    #[builder(default)]
    next: Option<Duration>,
    /// The fish on the hook lets go at this moment.
    #[builder(default)]
    until: Option<Duration>,
}

/// Everything that happens between a rod and the fish.
#[derive(SystemParam)]
pub(crate) struct Fishery<'w, 's> {
    commands: Commands<'w, 's>,
    wildlife: ResMut<'w, Wildlife>,
    world: Movement<'w>,
    weather: Weather<'w>,
    clock: Res<'w, WorldClock>,
    lines: Query<'w, 's, (Entity, &'static Line)>,
    voices: Voices<'w, 's>,
}

impl Fishery<'_, '_> {
    /// Fish bite so many times more slowly in water that is almost ice.
    const TORPID: f64 = 2.;
    const COLD: f32 = 4.;

    /// Tell whether this player has a line in the water.
    pub(crate) fn has_line(&self, player: Entity) -> bool {
        self.lines.contains(player)
    }

    /// Count how many cells of the ground plan of a column have any water, at whatever
    /// height and also below ice.
    ///
    /// All water of a column has one school, so this must not depend on where a float is.
    /// The answer stays the same for as long as the layers of the column do.
    fn surface(&mut self, column: IVec2) -> usize {
        let map = self.world.chunks();
        let known = self.wildlife.columns.get(&column);
        let known = known.and_then(|packs| packs.surface.as_ref());
        if let Some((seen, surface)) = known
            && seen.is_current(map)
        {
            return *surface;
        }
        let blocks = &self.world.content().blocks;
        let layers = ChunkPos::column_layers(column)
            .filter_map(|pos| Some(&map.0.get(&pos)?.cells));
        // One bit for each place of the ground plan.
        let mut wet = [0_u32; CHUNK_SIZE as usize];
        for cells in layers {
            for (index, _) in cells.find(|id| blocks.is_fluid(id)) {
                let place = usize::from(index.0) % CHUNK_SIZE.pow(2) as usize;
                let side = CHUNK_SIZE as usize;
                if let Some(row) = wet.get_mut(place / side) {
                    *row |= 1 << (place % side);
                }
            }
        }
        let surface = wet.iter().map(|row| row.count_ones() as usize).sum();
        let seen = map.stamp(ChunkPos::column_layers(column));
        if let Some(packs) = self.wildlife.columns.get_mut(&column) {
            packs.surface = Some((seen, surface));
        }
        surface
    }

    /// Work out how many fish are around a float at this moment, and how many it has room for.
    /// Nobody can tell unless all layers of the column are in memory.
    ///
    /// Somebody can have changed the water since the last look, and can change it again until
    /// the next one. Every look is written down, so that no room counts for hours in which it
    /// was not there.
    fn school(&mut self, line: &Line) -> Option<(School, f64)> {
        let now = self.clock.time().total_hours;
        let column = line.cell.column();
        // Water in a damaged layer would look like water that is gone.
        self.world.chunks().column(column)?;
        let room = School::room(self.surface(column));
        let packs = self.wildlife.columns.get_mut(&column)?;
        let known = packs.school();
        let mut school = known.unwrap_or_else(|| School::untouched(room, now));
        school.pass(room, now);
        packs.set_school(school);
        Some((school, room))
    }

    /// Tell how many times longer than usual the weather makes a bite take.
    fn torpor(&self, water: BlockPos) -> f64 {
        let weather = self.weather.now(water);
        let cold = weather.is_some_and(|it| it.temperature < Self::COLD);
        if cold { Self::TORPID } else { 1. }
    }

    /// Count the fish around a line again, and draw the moment of the next bite.
    fn bait(&mut self, line: &mut Line, rod: &Angling) {
        line.until = None;
        let school = self.school(line);
        let patience = school.and_then(|(it, room)| it.patience(room));
        line.plenty = school.map_or(Plenty::None, |(it, room)| it.plenty(room));
        line.next = patience.map(|patience| {
            let luck = 0.5 + self.wildlife.rng.f64();
            let slow = patience * self.torpor(line.cell) * luck;
            let seconds = f64::from(rod.seconds) * slow;
            self.clock.elapsed + Duration::from_secs_f64(seconds)
        });
    }

    /// Tell clients about a line.
    fn show(&mut self, player: Entity, line: Line) {
        let angler = Angler {
            float: line.float,
            plenty: line.plenty,
            bites: line.until.is_some(),
        };
        self.commands.entity(player).insert((line, angler));
    }

    /// Throw the float into the water in sight, if there is any.
    pub(crate) fn cast(
        &mut self,
        player: Entity,
        pose: &PlayerPose,
        rod: &Angling,
    ) -> bool {
        let chunks = self.world.chunks();
        let blocks = &self.world.content().blocks;
        let sight = pose.ray(pose.look());
        let Some(cell) = Angling::aim(sight, blocks, |at| chunks.block(at))
        else {
            return false;
        };
        let surface = f64::from(BlockShape::FLUID_SURFACE);
        let float = cell.0.as_dvec3() + DVec3::new(0.5, surface, 0.5);
        let mut line = Line::builder().cell(cell).float(float).build();
        self.bait(&mut line, rod);
        tracing::debug!("{player} fishes at {cell:?}: {:?}", line.plenty);
        self.voices.noise(Noise::LineCast, float);
        self.show(player, line);
        true
    }

    /// Tell whether a line is long enough, and its float still in the water.
    fn holds(&self, line: &Line, pose: &PlayerPose) -> bool {
        pose.position.distance(line.float) <= Angling::LENGTH
            && self.world.is_fluid(line.cell)
    }

    /// Let time pass for a line, and tell whether it is still in the water.
    pub(crate) fn watch(
        &mut self,
        player: Entity,
        pose: &PlayerPose,
        rod: &Angling,
    ) -> bool {
        let Ok((_, line)) = self.lines.get(player) else {
            return false;
        };
        let mut line = *line;
        if !self.holds(&line, pose) {
            return false;
        }
        let now = self.clock.elapsed;
        if line.until.is_some_and(|until| now >= until) {
            // That one is gone, and another one comes.
            self.bait(&mut line, rod);
        } else if line.until.is_none() && line.next.is_some_and(|it| now >= it)
        {
            line.next = None;
            line.until = Some(now + Angling::BITE);
            self.voices.noise(Noise::FishBite, line.float);
        } else {
            return true;
        }
        self.show(player, line);
        true
    }

    /// Pull the line in, and return what hangs on it.
    pub(crate) fn land(
        &mut self,
        player: Entity,
        pose: &PlayerPose,
        rod: &Angling,
    ) -> Option<ItemId> {
        let (_, line) = self.lines.get(player).ok()?;
        let line = Some(*line).filter(|line| self.holds(line, pose))?;
        line.until.filter(|&until| self.clock.elapsed < until)?;
        // Somebody else can have caught the last one.
        let (mut school, _) = self.school(&line)?;
        if !school.take() {
            return None;
        }
        let column = line.cell.column();
        let packs = self.wildlife.columns.get_mut(&column)?;
        packs.set_school(school);
        self.voices.noise(Noise::FishLanded, line.float);
        Some(rod.catch)
    }

    /// Take the line out of the water, whatever is on it. That is nothing new for somebody
    /// without one.
    pub(crate) fn reel_in(commands: &mut Commands<'_, '_>, player: Entity) {
        commands.entity(player).remove::<(Line, Angler)>();
    }

    /// List everybody with a line in the water.
    pub(crate) fn anglers(&self) -> Vec<Entity> {
        self.lines.iter().map(|(player, _)| player).collect()
    }
}
