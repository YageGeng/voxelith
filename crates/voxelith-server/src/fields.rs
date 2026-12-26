//! Farmland: the water around it, the hours that pass over it, and what players do there.
//!
//! The hourly pass and the loader run the same steps on a snapshot of a column. Weather
//! follows from place and time, so an absence needs no history of its own.
use std::{collections::BTreeMap, ops::RangeInclusive};

use bevy::{
    math::{IVec2, IVec3, Vec3Swizzles},
    prelude::Entity,
};
use typed_builder::TypedBuilder;
use voxelith_climate::{ClimateClock, GameTime, WeatherSample};
use voxelith_core::{
    BlockId, BlockPos, BlockRegistry, CHUNK_LAYERS, CHUNK_SIZE, CellState,
    Chunk, ChunkPos, Crop, EnvOffset, Farm, FarmWater, FarmWeather, Feat,
    Fertility, Glut, HeldSlot, ItemStack, LocalIndex, SEA_LEVEL,
};
use voxelith_protocol::{
    ColumnClimate, FarmBatch, FarmView, PlayerPose, TerrainEvent,
};
use voxelith_worldgen::{ColumnEnvironment, ColumnSurface};

use crate::{
    ChunkMap, DropSpawn, Edits, Interest, PlayerInventory,
    environment::{Environment, LayerChanges, Simulation},
    terrain::TerrainWriter,
};

/// What some hours have made of one cell of farmland.
#[derive(TypedBuilder)]
pub(crate) struct FarmChange {
    index: LocalIndex,
    expected: Farm,
    new: Farm,
    /// A reload could not work this out again from the last record on the disk.
    durable: bool,
}

/// One cell of farmland while the hours pass over it.
#[derive(TypedBuilder)]
struct Plot<'a> {
    pos: BlockPos,
    fertility: Fertility,
    before: Farm,
    farm: Farm,
    #[builder(default)]
    crop: Option<&'a Crop>,
    above: CellState,
    /// What stands on the soil after the last hour.
    plant: BlockId,
    /// Nothing keeps the rain off.
    open: bool,
    /// Snow that falls here lies on this soil and buries the crop.
    snowy: bool,
    /// What a player had taken away of that snow before these hours, and what still counts.
    offset: EnvOffset,
    shoveled: EnvOffset,
    /// Less of it counts than before these hours.
    #[builder(default)]
    thawed: bool,
}

/// The water around one horizontal slice of a chunk. Each bit is one of its cells, by row.
struct Banks {
    /// The cells with fresh water no more than one, two and three cells away.
    fresh: [Rows; Farm::WATER_REACH as usize],
    salt: Rows,
    /// Outside of memory nobody knows whether there is water.
    unknown: Rows,
}

/// One bit for every cell of a horizontal slice.
type Rows = [u32; CHUNK_SIZE as usize];

impl Banks {
    /// The slice together with everything in reach.
    const WIDTH: usize = CHUNK_SIZE as usize + 2 * Farm::WATER_REACH as usize;

    /// Look at each cell in reach of a slice once.
    fn new(
        chunks: &ChunkMap,
        center: ChunkPos,
        y: u8,
        simulation: &Simulation,
    ) -> Self {
        let wet = |id: &BlockId| simulation.water(*id) != FarmWater::Dry;
        let reach = i32::from(Farm::WATER_REACH);
        let [mut fresh, mut salt, mut unknown] = [[0_u64; Self::WIDTH]; 3];
        for side in 0..9 {
            let side = IVec2::new(side % 3 - 1, side / 3 - 1);
            let chunk = ChunkPos(center.0 + side.extend(0).xzy());
            let cells = chunks.0.get(&chunk).map(|chunk| &chunk.cells);
            if cells.is_some_and(|it| !it.storage.palette().iter().any(wet)) {
                continue;
            }
            let [columns, rows] = side.to_array().map(|side| match side {
                -1 => CHUNK_SIZE - reach..CHUNK_SIZE,
                0 => 0..CHUNK_SIZE,
                _ => 0..reach,
            });
            for z in rows {
                let row = side.y * CHUNK_SIZE + z + reach;
                let row = row.cast_unsigned() as usize;
                for x in columns.clone() {
                    let bit = 1 << (side.x * CHUNK_SIZE + x + reach);
                    let [x, z] = [x, z].map(|at| at.cast_unsigned() as u8);
                    let block =
                        cells.map(|it| it.get(LocalIndex::new(x, y, z)));
                    let rows = match block.map(|id| simulation.water(id)) {
                        None => &mut unknown,
                        Some(FarmWater::Fresh(_)) => &mut fresh,
                        Some(FarmWater::Salt) => &mut salt,
                        Some(FarmWater::Dry) => continue,
                    };
                    *rows.get_mut(row).expect("a row in reach") |= bit;
                }
            }
        }
        let reach = usize::from(Farm::WATER_REACH);
        Self {
            fresh: std::array::from_fn(|i| Self::spread(&fresh, i + 1)),
            salt: Self::spread(&salt, reach),
            unknown: Self::spread(&unknown, reach),
        }
    }

    /// Mark all cells of the slice that have a marked one within this distance.
    fn spread(marks: &[u64; Self::WIDTH], distance: usize) -> Rows {
        let reach = usize::from(Farm::WATER_REACH);
        std::array::from_fn(|z| {
            let near = z + reach - distance..=z + reach + distance;
            let near = marks.get(near).expect("rows in reach");
            let row = near.iter().fold(0, |all, row| all | row);
            (reach - distance..=reach + distance)
                .fold(0, |all, shift| all | (row >> shift) as u32)
        })
    }

    /// Find the water that this soil gets, unless a part of its surroundings is missing.
    fn water(&self, index: LocalIndex) -> Option<FarmWater> {
        let (x, _, z) = index.xyz();
        let near = |rows: &Rows| {
            rows.get(usize::from(z))
                .is_some_and(|row| row >> x & 1 == 1)
        };
        if near(&self.salt) {
            return Some(FarmWater::Salt);
        }
        if near(&self.unknown) {
            return None;
        }
        let distance = (1..).zip(&self.fresh).find(|(_, rows)| near(rows));
        Some(distance.map_or(FarmWater::Dry, |(it, _)| FarmWater::Fresh(it)))
    }
}

impl ChunkMap {
    /// List every column with a cell of the square around this one, each of them once.
    pub(crate) fn columns_around(pos: BlockPos, reach: u8) -> Vec<IVec2> {
        let reach = i32::from(reach);
        let mut columns: Vec<_> = [(-1, -1), (-1, 1), (1, -1), (1, 1)]
            .map(|(x, z)| BlockPos(pos.0 + IVec3::new(x, 0, z) * reach))
            .map(|corner| corner.chunk().0.xz())
            .into();
        columns.sort_unstable_by_key(IVec2::to_array);
        columns.dedup();
        columns
    }

    /// Look again at the water around the farmland of a column, before an hour passes.
    ///
    /// Next to chunks that are not in memory the last answer stays.
    pub(crate) fn irrigate(&mut self, column: IVec2, simulation: &Simulation) {
        let mut count = 0;
        for pos in ChunkPos::column_layers(column) {
            let Some(chunk) = self.0.get(&pos) else {
                continue;
            };
            let mut changed = Vec::new();
            // The records lie in the order of their height.
            let mut slice = None;
            for (&index, farm) in &chunk.farms {
                let (_, y, _) = index.xyz();
                let banks = match &mut slice {
                    Some((height, banks)) if *height == y => banks,
                    slice => {
                        let banks = Banks::new(self, pos, y, simulation);
                        &mut slice.insert((y, banks)).1
                    },
                };
                if let Some(water) = banks.water(index)
                    && water != farm.water
                {
                    changed.push((index, water));
                }
            }
            if changed.is_empty() {
                continue;
            }
            count += changed.len();
            let chunk = self.0.get_mut(&pos).expect("resident farmland");
            for (index, water) in changed {
                let farm = chunk.farms.get_mut(&index);
                farm.expect("a record of this moment").water = water;
            }
            chunk.dirty = true;
        }
        if count > 0 {
            tracing::debug!("{count} fields of {column} have other water now");
        }
    }

    /// Save the farmland of a column together with an edit there.
    ///
    /// The hours since the last save are worked out again after a crash, but not with the
    /// roof or the crop of a later time.
    pub(crate) fn keep_fields(&mut self, column: IVec2) {
        for pos in ChunkPos::column_layers(column) {
            if let Some(chunk) = self.0.get_mut(&pos)
                && !chunk.farms.is_empty()
            {
                chunk.dirty = true;
            }
        }
    }

    /// Tell what does not depend on the soil in a harvest, and the share of the rest.
    ///
    /// Everything that grew without a farmer gives all that it has.
    pub(crate) fn yields(
        &self,
        pos: BlockPos,
        block: BlockId,
        blocks: &BlockRegistry,
    ) -> Option<f32> {
        blocks.crop(block)?.stage(block)?;
        let below = BlockPos(pos.0 - IVec3::Y);
        let fertility = blocks.def(self.block(below)?)?.fertility()?;
        let farm = self.0.get(&below.chunk())?.farms.get(&below.local())?;
        Some(farm.output(fertility))
    }
}

impl Simulation {
    /// The hours of one year. Whoever stays away for longer finds the harvest of the last one.
    const CATCH_UP: u32 = 2592;
    /// How many hours of farmland a crash can leave to work out again.
    const CHECKPOINT: u32 = 12;

    /// Tell what water a block itself holds. Lakes keep theirs below the seasonal ice.
    pub(crate) fn water(&self, block: BlockId) -> FarmWater {
        let seasons = &self.model.blocks;
        if block == seasons.water || block == seasons.ice {
            FarmWater::Fresh(0)
        } else if self.content.blocks.is_fluid(block) {
            FarmWater::Salt
        } else {
            FarmWater::Dry
        }
    }

    /// Tell whether these hours include one in which the farmland of a column is saved even
    /// if nothing has grown. The columns take turns, so that not all of them need the disk
    /// in the same hour.
    fn is_checkpoint(column: IVec2, before: u32, after: u32) -> bool {
        let turn =
            (column.x + column.y * 5).rem_euclid(Self::CHECKPOINT as i32);
        let period =
            |hour: u32| (hour + turn.cast_unsigned()) / Self::CHECKPOINT;
        period(before) != period(after)
    }

    /// Let all hours pass that the farmland of a column has not seen yet.
    ///
    /// Columns without farmland cost nothing but a look at their empty tables.
    pub(crate) fn cultivate(
        &self,
        column: IVec2,
        layers: [&Chunk; CHUNK_LAYERS as usize],
        surface: &ColumnSurface,
        potentials: &ColumnEnvironment,
        changes: &mut [LayerChanges; CHUNK_LAYERS as usize],
    ) -> [Vec<FarmChange>; CHUNK_LAYERS as usize] {
        let mut farms = std::array::from_fn(|_| Vec::new());
        let now = u32::try_from(potentials.hour).unwrap_or(0);
        let mut plots = self.plots(column, layers, surface, now);
        let Some(first) = plots.iter().map(|it| it.farm.settled + 1).min()
        else {
            return farms;
        };
        self.pass(column, first..=now, &mut plots);
        let layer = |pos: BlockPos| usize::try_from(pos.chunk().0.y).ok();
        let mut count = 0;
        for plot in plots {
            let above = BlockPos(plot.pos.0 + IVec3::Y);
            let index = above.local();
            let above = layer(above).and_then(|layer| changes.get_mut(layer));
            let grown = plot.plant != plot.above.occupant();
            if (grown || plot.thawed)
                && let Some(changes) = above
            {
                if plot.thawed {
                    let left = plot.shoveled;
                    changes.thaws.push((index, plot.offset, left));
                    // Snow may lie there again that the old offset still hides.
                    let depth =
                        potentials.snow_layers(index.column(), left.snow);
                    let old = plot.above;
                    if let Some(new) = self.model.blocks.snow_cell(old, depth)
                        && (new != old || changes.contains(index))
                    {
                        changes.turn(index, old, old.occupant()).new = new;
                    }
                }
                if grown {
                    count += 1;
                    changes.turn(index, plot.above, plot.plant).grown = true;
                }
            }
            let [before, after] = [plot.before, plot.farm];
            // The soil and its crop must never disagree on the disk, and neither must the
            // record and the snow around it.
            let durable = grown
                || plot.thawed
                || Self::is_checkpoint(column, before.settled, after.settled);
            layer(plot.pos)
                .and_then(|layer| farms.get_mut(layer))
                .expect("a layer with farmland")
                .push(
                    FarmChange::builder()
                        .index(plot.pos.local())
                        .expected(before)
                        .new(after)
                        .durable(durable)
                        .build(),
                );
        }
        if count > 0 {
            tracing::debug!(
                "{count} crops of {column} changed up to hour {now}"
            );
        }
        farms
    }

    /// Collect the farmland of a column that is behind this hour.
    fn plots<'a>(
        &'a self,
        column: IVec2,
        layers: [&Chunk; CHUNK_LAYERS as usize],
        surface: &ColumnSurface,
        now: u32,
    ) -> Vec<Plot<'a>> {
        let blocks = &self.content.blocks;
        let seasons = &self.model.blocks;
        let layer =
            |pos: ChunkPos| layers.get(usize::try_from(pos.0.y).ok()?).copied();
        let cells = |pos| Some(&layer(pos)?.cells);
        let mut plots = Vec::new();
        for (chunk, layer_pos) in
            layers.into_iter().zip(ChunkPos::column_layers(column))
        {
            for (&index, &before) in &chunk.farms {
                let soil = blocks.def(chunk.cell(index).occupant());
                let Some(fertility) = soil.and_then(|def| def.fertility())
                else {
                    continue;
                };
                if before.settled >= now {
                    continue;
                }
                let pos = layer_pos.block(index);
                let above = BlockPos(pos.0 + IVec3::Y);
                // Nothing but air lies above the world.
                let cell = layer(above.chunk())
                    .map_or(BlockId::AIR.into(), |it| it.cell(above.local()));
                let plant = cell.occupant();
                // Snow comes and goes, and must not decide about the rain of past hours.
                let covered =
                    !seasons.is_snow_layer(plant) && blocks.stops_rain(plant);
                let ground = surface.support.get(index.column());
                let mut farm = before;
                farm.settled =
                    farm.settled.max(now.saturating_sub(Self::CATCH_UP));
                let offsets = layer(above.chunk()).map(|it| &it.env_offsets);
                let shoveled = offsets
                    .and_then(|it| it.get(&above.local()).copied())
                    .unwrap_or_default();
                plots.push(
                    Plot::builder()
                        .pos(pos)
                        .fertility(fertility)
                        .before(before)
                        .farm(farm)
                        .crop(blocks.crop(plant))
                        .above(cell)
                        .plant(plant)
                        .open(!covered && !blocks.is_sheltered(above, cells))
                        .snowy(ground == Some(&Some(pos.0.y)))
                        .offset(shoveled)
                        .shoveled(shoveled)
                        .build(),
                );
            }
        }
        plots
    }

    /// Give every hour to all plots of a column, which share one look at the sky.
    fn pass(
        &self,
        column: IVec2,
        hours: RangeInclusive<u32>,
        plots: &mut [Plot<'_>],
    ) {
        let climate =
            ColumnClimate::from((column, &self.model.climate(column)));
        let middle = column * CHUNK_SIZE + CHUNK_SIZE / 2;
        let middle = BlockPos(IVec3::new(middle.x, SEA_LEVEL, middle.y));
        // Only a crop minds the snow, and only where it can lie.
        let snow = plots
            .iter()
            .any(|plot| plot.snowy && plot.crop.is_some())
            .then(|| {
                let [first, last] = [*hours.start(), *hours.end()];
                let hours = i64::from(first)..i64::from(last) + 1;
                self.model.snow_history(column, hours)
            });
        for hour in hours {
            let time = GameTime::from(hour);
            let year = time.date(&self.calendar).year;
            let instant = self.model.weather(&time);
            let sky = climate.weather_at(middle, &instant);
            for plot in &mut *plots {
                if plot.farm.settled >= hour {
                    continue;
                }
                let y = plot.pos.0.y;
                let temperature = ClimateClock::mean_at(sky.temperature, y);
                // The rule that also puts out fires.
                let rain = WeatherSample { temperature, ..sky }.is_rain();
                let snow =
                    snow.as_ref().filter(|_| plot.snowy && plot.crop.is_some());
                let buried = snow.is_some_and(|snow| {
                    let left = &mut plot.shoveled;
                    let before = left.snow;
                    if left.expired(year) {
                        left.snow = 0.;
                    }
                    let buried =
                        snow.buries(plot.pos, hour.into(), &mut left.snow);
                    plot.thawed |= left.snow < before;
                    buried
                });
                let weather = FarmWeather {
                    temperature,
                    rain: rain && plot.open,
                    buried,
                };
                let plant = plot.crop.map(|crop| (crop, plot.plant));
                let next = plot.farm.advance(plot.fertility, plant, weather);
                if let Some(next) = next {
                    plot.plant = next;
                }
            }
        }
    }
}

impl FarmChange {
    /// Write the record, unless somebody was faster, and tell what players see of it now.
    pub(crate) fn apply(
        &self,
        chunk: &mut Chunk,
    ) -> Option<(LocalIndex, FarmView)> {
        let farm = chunk.farms.get_mut(&self.index)?;
        if *farm != self.expected {
            return None;
        }
        *farm = self.new;
        chunk.dirty |= self.durable;
        let view = FarmView::from(&self.new);
        (view != FarmView::from(&self.expected)).then_some((self.index, view))
    }
}

impl ChunkMap {
    /// Read the record of farmland in memory.
    pub(crate) fn farm(&self, pos: BlockPos) -> Option<&Farm> {
        self.0.get(&pos.chunk())?.farms.get(&pos.local())
    }
}

impl TerrainWriter<'_, '_> {
    /// Tell everybody who can see them how some farmland of one layer looks now.
    pub(crate) fn show_farms(
        &mut self,
        chunk: ChunkPos,
        farms: Vec<(LocalIndex, FarmView)>,
    ) {
        if !farms.is_empty() {
            Interest::broadcast(
                &self.clients,
                &mut self.events,
                chunk,
                TerrainEvent::Farms(FarmBatch { chunk, farms }),
            );
        }
    }

    /// Start the record of new farmland, as wet as its surroundings make it.
    pub(crate) fn till(&mut self, environment: &Environment, pos: BlockPos) {
        let blocks = &self.registry.0.blocks;
        let soil = self.chunks.block(pos).and_then(|id| blocks.def(id));
        let Some(fertility) = soil.and_then(|def| def.fertility()) else {
            return;
        };
        let index = pos.local();
        let (_, y, _) = index.xyz();
        let simulation = &environment.simulation;
        let banks = Banks::new(&self.chunks, pos.chunk(), y, simulation);
        // The next hour looks again if a neighbor is still on its way.
        let water = banks.water(index).unwrap_or_default();
        let farm = Farm::tilled(fertility, water, environment.hour());
        tracing::debug!("new farmland at {pos:?}: {fertility:?}, {water:?}");
        if let Some(chunk) = self.chunks.0.get_mut(&pos.chunk()) {
            chunk.farms.insert(index, farm);
            chunk.dirty = true;
        }
        self.show_farms(pos.chunk(), vec![(index, FarmView::from(&farm))]);
    }

    /// Change some records right away, and show what has become of them.
    ///
    /// Everybody hears of a chunk at most once, and only of what is different now.
    fn edit_farms(
        &mut self,
        cells: impl IntoIterator<Item = BlockPos>,
        edit: impl Fn(&mut Farm, Option<&Crop>),
    ) {
        let blocks = &self.registry.0.blocks;
        let mut shown: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for pos in cells {
            let plant = self.chunks.cell(BlockPos(pos.0 + IVec3::Y));
            let crop = plant.and_then(|it| blocks.crop(it.occupant()));
            let Some(chunk) = self.chunks.0.get_mut(&pos.chunk()) else {
                continue;
            };
            let Some(farm) = chunk.farms.get_mut(&pos.local()) else {
                continue;
            };
            let before = *farm;
            edit(farm, crop);
            if *farm == before {
                continue;
            }
            let [old, new] = [&before, farm].map(FarmView::from);
            chunk.dirty = true;
            if new != old {
                let chunk = pos.chunk().0.to_array();
                shown.entry(chunk).or_default().push((pos.local(), new));
            }
        }
        for (chunk, farms) in shown {
            self.show_farms(ChunkPos(chunk.into()), farms);
        }
    }
}

impl Edits<'_, '_> {
    /// Start a crop over on the farmland below a seed that has just been placed.
    pub(crate) fn sow(
        &mut self,
        player: Entity,
        pos: BlockPos,
        block: BlockId,
    ) {
        let Some(crop) = self.content().blocks.crop(block) else {
            return;
        };
        if crop.stage(block) != Some(0) {
            return;
        }
        tracing::debug!("{player} sowed {} at {pos:?}", crop.code);
        let soil = BlockPos(pos.0 - IVec3::Y);
        if self.rotates(soil, crop) {
            self.did(player, Feat::Rotate);
        }
        let temperature = self.temperature(soil);
        self.terrain.edit_farms([soil], |farm, crop| {
            if let Some(crop) = crop {
                farm.sow(crop, temperature);
            }
        });
        self.did(player, Feat::Sow);
    }

    /// Tell whether a crop leaves the scarcest nutrients of used soil alone, and finds
    /// enough of the others.
    fn rotates(&self, soil: BlockPos, crop: &Crop) -> bool {
        /// Two thirds of what the most modest crop takes from medium soil. So much has to
        /// be missing that somebody must have farmed here.
        const USED: f32 = 8.;
        let fertility = self
            .terrain
            .block(soil)
            .and_then(|id| self.content().blocks.def(id)?.fertility());
        let farm = self.terrain.chunks.farm(soil);
        fertility.zip(farm).is_some_and(|(fertility, farm)| {
            // New soil is full up to here, whatever ash adds to the limit.
            let missing =
                farm.nutrients.map(|level| fertility.nutrients() - level);
            let most = missing.into_iter().fold(0., f32::max);
            // Thin soil gives less, so crops take less out of it.
            most + Farm::SLACK >= USED * fertility.output()
                && missing
                    .iter()
                    .zip(crop.needs)
                    .all(|(&gap, need)| gap + Farm::SLACK < most || need <= 0.)
                && Farm::lacks(crop, farm.nutrients).is_none()
        })
    }

    /// Spread the fertilizer in the hand on a field, and tell whether it was for that.
    pub(crate) fn fertilize(
        &mut self,
        player: Entity,
        pos: BlockPos,
        slot: HeldSlot,
        inventory: &mut PlayerInventory,
    ) -> bool {
        let content = self.content();
        let held = inventory.inventory.held(slot);
        let def = held.and_then(|stack| content.items.def(stack.item));
        let Some((fertilizer, soil)) = def
            .and_then(|def| def.fertilizer)
            .zip(content.blocks.watered(pos, |at| self.terrain.cell(at)))
        else {
            return false;
        };
        let farm = self.terrain.chunks.farm(soil);
        let glut = farm.map(|farm| fertilizer.glut(farm.feed, farm.ash));
        let reason = match glut {
            Some(None) => None,
            Some(Some(Glut::Feed)) => {
                Some("the last fertilizer still lies there")
            },
            Some(Some(Glut::Ash)) => Some("the soil takes no more ash"),
            None => Some("no record of the farmland"),
        };
        if let Some(reason) = reason {
            self.refuse(player, "fertilize", Some(pos), reason);
            return true;
        }
        // A job in flight still holds the poorer soil.
        self.environment.edited(soil.chunk().0.xz());
        self.terrain.edit_farms([soil], |farm, _| {
            farm.feed(&fertilizer);
        });
        inventory.inventory.take_held(slot);
        inventory.queue_snapshot();
        tracing::debug!("{player} spread {fertilizer:?} on {soil:?}");
        self.did(player, Feat::Feed);
        true
    }

    /// Read the weather that a crop feels at this moment.
    fn temperature(&self, pos: BlockPos) -> f32 {
        let model = &self.environment.simulation.model;
        model.temperature(pos, self.clock.time())
    }

    /// Harvest a ripe crop by hand, and tell whether there was one.
    ///
    /// A wild plant stays and becomes a young one. Only a crop that somebody sowed counts
    /// as a harvest for the handbook.
    pub(crate) fn reap(
        &mut self,
        player: Entity,
        pos: BlockPos,
        block: BlockId,
    ) -> bool {
        let Some(crop) = self.content().blocks.crop(block) else {
            return false;
        };
        // The caller has brought both kinds up to this hour.
        let wild = crop.wild.filter(|wild| wild.ripe == block);
        if wild.is_none() && !crop.is_ripe(block) {
            return false;
        }
        tracing::debug!("{player} harvested {} at {pos:?}", crop.code);
        let left = wild.map_or(BlockId::AIR, |wild| wild.young);
        self.terrain.spill(pos, left.into(), pos, None, false);
        self.apply(pos, left.into());
        if wild.is_some() {
            self.tend(pos);
        } else {
            self.did(player, Feat::Harvest);
        }
        true
    }

    /// Use the pot in the hand on water or on a field, and tell whether it was for either.
    pub(crate) fn pour(
        &mut self,
        player: Entity,
        pose: &PlayerPose,
        pos: BlockPos,
        slot: HeldSlot,
        inventory: &mut PlayerInventory,
    ) -> bool {
        let held = inventory.inventory.held(slot).map(|stack| stack.item);
        let Some((pot, held)) = self.terrain.fires.blocks.pot.zip(held) else {
            return false;
        };
        let content = self.content();
        let block = self.terrain.block(pos);
        let mut field = None;
        let after = if held == pot.empty {
            if !block.is_some_and(|id| content.blocks.is_fluid(id)) {
                return false;
            }
            if block == Some(pot.water) {
                pot.filled
            } else if let Some(brine) = pot.brine {
                brine.pot
            } else {
                let reason = "only fresh water goes into a pot";
                self.refuse(player, "fill", Some(pos), reason);
                return true;
            }
        } else if held == pot.filled {
            let cell = |at| self.terrain.cell(at);
            field = content.blocks.watered(pos, cell);
            if field.is_none() {
                return false;
            }
            pot.empty
        } else {
            return false;
        };
        let content = self.content();
        let vessel = ItemStack::fresh(after, 1, content).expect("known pot");
        let rest = match inventory.inventory.exchange(slot, vessel, content) {
            Ok(rest) => rest,
            Err(reason) => {
                self.refuse(player, "pour", Some(pos), reason);
                return true;
            },
        };
        inventory.queue_snapshot();
        if let Some(soil) = field {
            self.water(soil);
            tracing::debug!("{player} watered the field around {soil:?}");
        } else {
            tracing::debug!("{player} filled a pot at {pos:?}");
        }
        if let Some(rest) = rest {
            self.overflow(player, DropSpawn::at_feet(pose, rest));
        }
        true
    }

    /// Soak the farmland around this one, whatever has water already.
    fn water(&mut self, center: BlockPos) {
        let temperature = self.temperature(center);
        let cells: [_; 9] = std::array::from_fn(|i| {
            let i = i as i32;
            BlockPos(center.0 + IVec3::new(i % 3 - 1, 0, i / 3 - 1))
        });
        for column in ChunkMap::columns_around(center, 1) {
            // The hours before this one saw the dry soil.
            self.environment.catch_up(column, &mut self.terrain);
            // A job in flight still holds it.
            self.environment.edited(column);
        }
        self.terrain
            .edit_farms(cells, |farm, crop| farm.soak(crop, temperature));
    }
}

#[cfg(test)]
mod tests {
    use std::{path::Path, sync::Arc, time::Instant};

    use bevy::ecs::system::RunSystemOnce;
    use voxelith_climate::CalendarConfig;
    use voxelith_core::{Content, WorldBorder};
    use voxelith_worldgen::{
        ColumnEnvironment, EnvironmentModel, Generator, WorldGenConfig,
    };

    use super::*;

    /// A column with farmland, without a server around it.
    struct Country {
        simulation: Simulation,
        column: IVec2,
        layers: [Chunk; CHUNK_LAYERS as usize],
    }

    impl Country {
        /// The layer whose highest blocks are farmland. The crops stand in the next one.
        const GROUND: usize = 4;
        const CROPS: [&str; 3] = ["carrot", "grain", "flax"];

        /// Lay out farmland in every condition across the seam of two layers.
        fn new(column: IVec2, hour: u32) -> Self {
            let path = Path::new(BlockRegistry::BUNDLED_CONTENT);
            let content = Arc::new(Content::load(path).unwrap());
            let calendar = CalendarConfig::default();
            let config = WorldGenConfig::load(path, &content.blocks).unwrap();
            let border = WorldBorder::DEFAULT_RADIUS;
            let world = Arc::new(Generator::new(42, border, config));
            let model = EnvironmentModel::new(world, &content.blocks, calendar);
            let simulation = Simulation::builder()
                .model(model.unwrap())
                .calendar(calendar)
                .content(content)
                .build();
            let air = std::array::from_fn(|_| Chunk::uniform(BlockId::AIR));
            let mut country = Self {
                simulation,
                column,
                layers: air,
            };
            let granite = country.id("granite");
            country.layers[Self::GROUND] = Chunk::uniform(granite);
            for cell in 0..256 {
                country.sow(cell, hour);
            }
            country
        }

        /// Look up a block of the shipped pack.
        fn id(&self, code: &str) -> BlockId {
            let blocks = &self.simulation.content.blocks;
            blocks.id(&format!("base:{code}")).expect(code)
        }

        /// Give one cell its soil, its water, its crop and sometimes a roof.
        fn sow(&mut self, cell: usize, hour: u32) {
            let tiers = ["poor", "low", "medium", "high"];
            let soil = self.id(&format!("farmland-{}", tiers[cell % 4]));
            let water = [
                FarmWater::Fresh(1),
                FarmWater::Fresh(2),
                FarmWater::Fresh(3),
                FarmWater::Dry,
            ][cell / 4 % 4];
            let blocks = &self.simulation.content.blocks;
            let fertility = blocks.def(soil).unwrap().fertility().unwrap();
            let mut farm = Farm::tilled(fertility, water, hour);
            // Every fourth field lies fallow.
            let crop = Self::CROPS.get(cell / 16 % 4);
            let crop = crop.map(|crop| self.id(&format!("crop-{crop}-1")));
            if let Some(seed) = crop {
                farm.sow(blocks.crop(seed).unwrap(), 15.);
            }
            let roof = self.id("granite");
            let top = LocalIndex::from_column(cell, CHUNK_SIZE as u8 - 1);
            let bottom = LocalIndex::from_column(cell, 0);
            let [ground, above] = self.layers.get_disjoint_mut([4, 5]).unwrap();
            ground.set_environment(top, soil);
            ground.farms.insert(top, farm);
            if let Some(seed) = crop {
                above.set_environment(bottom, seed);
            }
            if cell / 64 == 1 {
                above.set_environment(LocalIndex::from_column(cell, 4), roof);
            }
        }

        /// Run one hourly job, whatever time has passed since the last one.
        fn visit(&mut self, hour: u32) -> Arc<ColumnEnvironment> {
            let time = GameTime::from(hour);
            let layers = self.layers.each_ref();
            let update = self.simulation.compute(self.column, layers, time);
            for (i, layer) in self.layers.iter_mut().enumerate() {
                update.apply(i, layer);
                update.settle(i, layer);
            }
            update.potentials
        }

        /// Plant carrots under the last snow of a winter. They grow as soon as that is gone.
        fn snowed_in(z: i32, start: u32) -> Self {
            let mut country = Self::new(IVec2::new(3, z), start);
            let [soil, crop] =
                ["farmland-high", "crop-carrot-2"].map(|code| country.id(code));
            let farm =
                Farm::tilled(Fertility::High, FarmWater::Fresh(1), start);
            for cell in 0..256 {
                let [ground, above] =
                    country.layers.get_disjoint_mut([4, 5]).unwrap();
                let top = LocalIndex::from_column(cell, CHUNK_SIZE as u8 - 1);
                ground.set_environment(top, soil);
                ground.farms.insert(top, farm);
                above.set_environment(LocalIndex::from_column(cell, 0), crop);
                let roof = LocalIndex::from_column(cell, 4);
                above.set_environment(roof, BlockId::AIR);
            }
            country
        }

        /// Take the snow off every second field, and note how deep it was like the server.
        fn shovel(&mut self, potentials: &ColumnEnvironment, hour: u32) {
            let year =
                GameTime::from(hour).date(&self.simulation.calendar).year;
            let seasons = &self.simulation.model.blocks;
            let above = &mut self.layers[Self::GROUND + 1];
            for cell in (0..256).step_by(2) {
                let index = LocalIndex::from_column(cell, 0);
                let old = above.cell(index);
                if seasons.is_snow_layer(old.block) {
                    let snow = potentials.snow[cell];
                    let offset = EnvOffset {
                        snow,
                        ice: 0.,
                        year,
                    };
                    Arc::make_mut(&mut above.env_offsets).insert(index, offset);
                    let bare = seasons.snow_cell(old, 0).unwrap();
                    above.set_environment(index, bare);
                    above.dirty = true;
                }
            }
        }

        /// Copy every layer that needs a new file, and return their numbers.
        fn save(&mut self, disk: &mut [Chunk]) -> Vec<usize> {
            let layers = self.layers.iter_mut().zip(disk).enumerate();
            let dirty = layers.filter(|(_, (layer, _))| layer.dirty);
            dirty
                .map(|(i, (layer, file))| {
                    layer.dirty = false;
                    *file = layer.clone();
                    i
                })
                .collect()
        }

        /// Pour water over some of the fields, as a player does.
        fn water(&mut self) {
            let blocks = &self.simulation.content.blocks;
            let [ground, above] = self.layers.get_disjoint_mut([4, 5]).unwrap();
            for (index, farm) in ground.farms.iter_mut().step_by(3) {
                let cell =
                    above.cell(LocalIndex::from_column(index.column(), 0));
                farm.soak(blocks.crop(cell.occupant()), 12.);
            }
        }

        /// Write every layer to a file and read it back.
        fn reload(&mut self) {
            let content = &self.simulation.content;
            for layer in &mut self.layers {
                let bytes = layer.to_saved_bytes(content);
                *layer = Chunk::from_saved_bytes(&bytes, content).unwrap();
            }
        }

        /// Compare all cells and every bit of every record.
        fn assert_same(&self, other: &Self, case: &str) {
            for (ours, theirs) in self.layers.iter().zip(&other.layers) {
                assert_eq!(ours.farms, theirs.farms, "{case}");
                for i in 0..(CHUNK_SIZE as u16).pow(3) {
                    let index = LocalIndex(i);
                    let [ours, theirs] = [ours, theirs].map(|it| {
                        let cell = it.cell(index);
                        let blocks = &self.simulation.content.blocks;
                        let name = |id| blocks.def(id).unwrap().code.as_str();
                        (name(cell.block), cell.inner.map(name))
                    });
                    assert_eq!(ours, theirs, "{case} at {i}");
                }
            }
        }

        /// Count the fields whose crop meets a condition.
        fn count(&self, found: impl Fn(BlockId) -> bool) -> usize {
            let above = &self.layers[Self::GROUND + 1];
            let cells = (0..256).map(|cell| {
                above.cell(LocalIndex::from_column(cell, 0)).occupant()
            });
            cells.filter(|&plant| found(plant)).count()
        }
    }

    /// Hour by hour, with some long absences or in one go, the same field comes out.
    #[test]
    fn absence_leaves_the_same_field() {
        // A mild place, one with deadly winters, and one in the south.
        let mut fates = [0; 3];
        for (z, start) in [(0, 1300), (-120, 900), (300, 200)] {
            let column = IVec2::new(3, z);
            let end = start + 1500;
            let poured = start + 333;
            let mut live = Country::new(column, start);
            for hour in start + 1..=end {
                live.visit(hour);
                if hour == poured {
                    live.water();
                }
            }
            let crops = &live.simulation.content.blocks;
            let ripe = |id| crops.crop(id).is_some_and(|it| it.is_ripe(id));
            let dead = live.id("crop-dead");
            fates[0] += live.count(ripe);
            fates[1] += live.count(|id| id == dead);
            let growing = |id| crops.crop(id).is_some() && !ripe(id);
            fates[2] += live.count(growing);
            // Whoever pours is there, so every absence ends at that hour or before.
            for (case, visits) in [
                ("one absence", vec![]),
                ("a few reloads", vec![start + 7, start + 332, poured + 1]),
                (
                    "many reloads",
                    (start..end).step_by(97).chain([poured + 2]).collect(),
                ),
            ] {
                let mut away = Country::new(column, start);
                let mut visits = visits;
                visits.extend([poured, end]);
                visits.sort_unstable();
                for hour in visits {
                    away.visit(hour);
                    if hour == poured {
                        away.water();
                    }
                    away.reload();
                }
                away.assert_same(&live, &format!("{case} at {column}"));
            }
        }
        // The comparison means nothing for fields that all share one fate.
        assert!(fates.iter().all(|&count| count > 20), "{fates:?}");
    }

    /// A crash loses the hours since the last record, and the reload works them out again.
    ///
    /// The crops lie in another layer than their soil, with a file of their own.
    #[test]
    fn a_crash_between_checkpoints_loses_nothing() {
        for (z, start) in [(0, 1300), (-120, 900)] {
            let column = IVec2::new(3, z);
            let mut live = Country::new(column, start);
            let mut disk = live.layers.clone();
            for layer in &mut live.layers {
                layer.dirty = false;
            }
            for hour in start + 1..start + 700 {
                live.visit(hour);
                // Every hour could be the last one before the crash, and nobody comes back
                // before some hours later.
                if hour % 13 == 0 {
                    let mut back = Country::new(column, start);
                    back.layers = disk.clone();
                    back.reload();
                    back.visit(hour);
                    back.assert_same(&live, &format!("{hour} at {column}"));
                }
                live.save(&mut disk);
            }
        }
    }

    /// The snow that a player has taken away counts for as long as it would have lain there.
    #[test]
    fn a_shoveled_field_survives_absence_and_crash() {
        let start = 3270;
        let mut grown = 0;
        for shoveled in (start + 1..start + 40).step_by(6) {
            let mut live = Country::snowed_in(-60, start);
            let potentials = live.visit(shoveled);
            live.shovel(&potentials, shoveled);
            let mut disk = live.layers.clone();
            live.layers.iter_mut().for_each(|layer| layer.dirty = false);
            for hour in shoveled + 1..start + 70 {
                live.visit(hour);
                let mut back = Country::snowed_in(-60, start);
                back.layers = disk.clone();
                back.reload();
                back.visit(hour);
                let case = format!("shoveled in {shoveled}, back in {hour}");
                back.assert_same(&live, &case);
                // The next hours depend on what is left of the shoveled snow.
                let [ours, theirs] = [&back, &live]
                    .map(|it| &it.layers[Country::GROUND + 1].env_offsets);
                assert_eq!(ours, theirs, "{case}");
                live.save(&mut disk);
            }
            let farms = live.layers[Country::GROUND].farms.values();
            grown += farms.filter(|farm| farm.growth > 0.).count();
        }
        assert!(grown > 100, "{grown}");
    }

    /// Snow can thaw and fall again while nobody is there to see it.
    #[test]
    fn absence_leaves_the_same_shoveled_snow() {
        let (z, shoveled) = (-40, 4910);
        let mut live = Country::snowed_in(z, shoveled - 1);
        let potentials = live.visit(shoveled);
        live.shovel(&potentials, shoveled);
        let left = live.layers.clone();
        let mut deeper = 0;
        for hour in shoveled + 1..shoveled + 60 {
            let potentials = live.visit(hour);
            let mut back = Country::snowed_in(z, shoveled - 1);
            back.layers = left.clone();
            back.visit(hour);
            back.assert_same(&live, &format!("back in {hour}"));
            let [ours, theirs] = [&back, &live]
                .map(|it| &it.layers[Country::GROUND + 1].env_offsets);
            assert_eq!(ours, theirs, "back in {hour}");
            deeper += theirs
                .iter()
                .filter(|(index, it)| it.snow < potentials.snow[index.column()])
                .count();
        }
        assert!(deeper > 100, "{deeper}");
    }

    /// Dry soil without a crop needs the disk twice a day, and not everywhere at once.
    #[test]
    fn quiet_fields_are_saved_twice_a_day() {
        let start = 1300;
        let hours = |x: i32| {
            let mut country = Country::new(IVec2::new(x, 0), start);
            let air = Chunk::uniform(BlockId::AIR);
            country.layers[Country::GROUND + 1] = air;
            let mut disk = country.layers.clone();
            country.save(&mut disk);
            let mut found = Vec::new();
            for hour in start + 1..=start + 48 {
                country.visit(hour);
                let saved = country.save(&mut disk);
                assert!(saved.is_empty() || saved == [Country::GROUND]);
                found.extend((!saved.is_empty()).then_some(hour));
            }
            found
        };
        let [here, there] = [3, 4].map(hours);
        assert_eq!(here.len(), 4, "{here:?}");
        assert!(here.iter().zip(&here[1..]).all(|(a, b)| b - a == 12));
        assert!(here.iter().all(|hour| !there.contains(hour)));
        // One long pass must not count as twelve short ones, whenever it ends.
        for end in start + 12..start + 24 {
            let mut country = Country::new(IVec2::new(3, 0), start);
            country.layers[Country::GROUND].dirty = false;
            country.visit(end);
            assert!(country.layers[Country::GROUND].dirty, "{end}");
        }
    }

    /// A crop waits for exactly as long as somebody can see snow over it.
    ///
    /// Every second field is shoveled now and then while the snow around it thaws.
    #[test]
    fn crops_wait_only_below_visible_snow() {
        let start = 3270;
        let mut country = Country::snowed_in(-60, start);
        // Growing, buried, and growing between buried ones.
        let mut seen = [0; 3];
        for hour in start + 1..start + 70 {
            let before = country.layers.each_ref().map(Chunk::clone);
            let potentials = country.visit(hour);
            let seasons = &country.simulation.model.blocks;
            let mut snow = 0;
            let mut free = 0;
            for (index, farm) in &country.layers[4].farms {
                let bottom = LocalIndex::from_column(index.column(), 0);
                let cell = country.layers[5].cell(bottom);
                let blocks = &country.simulation.content.blocks;
                let Some(crop) = blocks.crop(cell.occupant()) else {
                    continue;
                };
                let old = before[4].farms[index];
                let grown = farm.growth.to_bits() != old.growth.to_bits();
                let stalled = farm.stall.is_some();
                let buried = seasons.is_snow_layer(cell.block);
                snow += usize::from(buried);
                if crop.is_ripe(cell.occupant()) || stalled {
                    continue;
                }
                assert_eq!(grown, !buried, "{index:?} in hour {hour}");
                seen[usize::from(buried)] += 1;
                free += usize::from(grown);
            }
            seen[2] += if snow > 0 { free } else { 0 };
            if hour % 10 == 0 {
                country.shovel(&potentials, hour);
            }
        }
        assert!(seen.iter().all(|&count| count > 100), "{seen:?}");
    }

    /// Only the hours of the last year count, however long nobody came by.
    #[test]
    fn a_long_absence_counts_one_year() {
        let column = IVec2::new(3, 0);
        let start = 1300;
        let mut away = Country::new(column, start);
        away.visit(start + 20_000);
        let mut fresh = Country::new(column, start);
        let late = start + 20_000 - Simulation::CATCH_UP;
        for farm in fresh.layers[Country::GROUND].farms.values_mut() {
            farm.settled = late;
        }
        fresh.visit(start + 20_000);
        away.assert_same(&fresh, "a long absence");
    }

    /// Salt water kills within the hour, and shows as the reason even on fallow land.
    #[test]
    fn salt_water_kills_the_crop() {
        let mut country = Country::new(IVec2::new(3, 0), 1300);
        for farm in country.layers[Country::GROUND].farms.values_mut() {
            farm.water = FarmWater::Salt;
        }
        country.visit(1301);
        let dead = country.id("crop-dead");
        assert_eq!(country.count(|id| id == dead), 192);
        let farms = &country.layers[Country::GROUND].farms;
        let salty =
            |farm: &Farm| farm.stall == Some(voxelith_core::FarmStall::Salt);
        assert!(farms.values().all(salty));
        // Both layers have to reach the disk together.
        assert!(country.layers[4].dirty && country.layers[5].dirty);
    }

    /// Land without fields has no records to settle and nothing to save.
    #[test]
    fn columns_without_farmland_do_no_work() {
        let mut country = Country::new(IVec2::new(3, 0), 1300);
        for layer in &mut country.layers {
            layer.farms.clear();
        }
        let layers = country.layers.each_ref();
        let blocks = &country.simulation.model.blocks;
        let storages = layers.map(|chunk| chunk.cells.storage.as_ref());
        let surface = ColumnSurface::from_column(&storages, blocks);
        let time = GameTime::from(2000);
        // Not even the tables of the season grow, so no pass over the hours has begun.
        assert!(
            country
                .simulation
                .plots(country.column, layers, &surface, 2000)
                .is_empty()
        );
        let model = &country.simulation.model;
        let potentials = model.column(country.column, &surface, time);
        let mut changes = std::array::from_fn(|_| LayerChanges::default());
        let farms = country.simulation.cultivate(
            country.column,
            layers,
            &surface,
            &potentials,
            &mut changes,
        );
        assert!(farms.iter().all(Vec::is_empty));
        assert!(changes.iter().all(|it| it.list.is_empty()));
        let settled = country.visit(2000);
        assert_eq!(settled.hour, 2000);
        assert!(country.layers.iter().all(|layer| !layer.dirty));
    }

    /// Water reaches three cells at its own height, the nearest one counts, and salt wins.
    #[test]
    fn water_reaches_three_cells() {
        let country = Country::new(IVec2::ZERO, 0);
        let [fresh, salt, ice] =
            ["water-fresh", "water-salt", "lake-ice"].map(|it| country.id(it));
        // The field lies at a corner, so its water is in another chunk.
        let field = LocalIndex::new(0, 8, 0);
        let look = |cells: &[(i32, i32, i32, BlockId)]| {
            let mut chunks = ChunkMap::default();
            for x in -1..=1 {
                for z in -1..=1 {
                    let pos = ChunkPos(IVec3::new(x, 2, z));
                    chunks.0.insert(pos, Chunk::uniform(BlockId::AIR));
                }
            }
            for &(x, y, z, block) in cells {
                let pos = BlockPos(IVec3::new(x, 64 + 8 + y, z));
                let chunk = chunks.0.get_mut(&pos.chunk()).unwrap();
                chunk.set_environment(pos.local(), block);
            }
            let center = ChunkPos(IVec3::new(0, 2, 0));
            let (_, y, _) = field.xyz();
            Banks::new(&chunks, center, y, &country.simulation).water(field)
        };
        for (cells, expected) in [
            (vec![], FarmWater::Dry),
            (vec![(-4, 0, 0, fresh)], FarmWater::Dry),
            (vec![(-1, 1, 0, fresh)], FarmWater::Dry),
            (vec![(-3, 0, 3, fresh)], FarmWater::Fresh(3)),
            (
                vec![(-3, 0, 3, fresh), (1, 0, -2, ice)],
                FarmWater::Fresh(2),
            ),
            (vec![(0, 0, -1, fresh), (3, 0, 3, salt)], FarmWater::Salt),
        ] {
            assert_eq!(look(&cells), Some(expected), "{cells:?}");
        }
        // Nobody guesses what lies in a chunk that is not there.
        let alone = ChunkMap(
            [(ChunkPos(IVec3::Y * 2), Chunk::uniform(BlockId::AIR))].into(),
        );
        let center = ChunkPos(IVec3::Y * 2);
        let banks = Banks::new(&alone, center, 8, &country.simulation);
        assert_eq!(banks.water(field), None);
        let inland = LocalIndex::new(10, 8, 10);
        assert_eq!(banks.water(inland), Some(FarmWater::Dry));
    }

    /// Ripe crops sow themselves again on the average, and thin soil only takes the harvest.
    #[test]
    fn harvests_follow_the_soil_but_seeds_do_not() {
        const ROUNDS: usize = 20_000;
        let mut server = crate::tests::Harness::new("harvest-table");
        let world = server.app.world_mut();
        world.insert_resource(ChunkMap(
            [(ChunkPos(IVec3::ZERO), Chunk::uniform(BlockId::AIR))].into(),
        ));
        let registry = world.resource::<crate::world::Registry>();
        let content = Arc::clone(&registry.0);
        let id =
            |code: &str| content.blocks.id(&format!("base:{code}")).unwrap();
        let mut average = |soil: Option<(&str, f32)>, plant: &str| {
            let below = BlockPos(IVec3::ZERO);
            let above = BlockPos(IVec3::Y);
            let mut chunks = world.resource_mut::<ChunkMap>();
            let chunk = chunks.0.get_mut(&below.chunk()).unwrap();
            chunk.set_environment(above.local(), id(plant));
            chunk.set_environment(below.local(), BlockId::AIR);
            if let Some((soil, damage)) = soil {
                let soil = id(soil);
                chunk.set_environment(below.local(), soil);
                let fertility = content.blocks.def(soil).unwrap().fertility();
                let mut farm =
                    Farm::tilled(fertility.unwrap(), FarmWater::Dry, 0);
                farm.damage = damage;
                chunk.farms.insert(below.local(), farm);
            }
            world
                .run_system_once(move |mut terrain: TerrainWriter<'_, '_>| {
                    for _ in 0..ROUNDS {
                        let left = BlockId::AIR.into();
                        terrain.spill(above, left, above, None, false);
                    }
                })
                .unwrap();
            let mut drops =
                world.resource_mut::<bevy::prelude::Messages<DropSpawn>>();
            let mut totals = std::collections::BTreeMap::new();
            for drop in drops.drain() {
                let def = content.items.def(drop.stack.item).unwrap();
                *totals.entry(def.code.clone()).or_insert(0.) +=
                    f64::from(drop.stack.count) / ROUNDS as f64;
            }
            move |code: &str| {
                totals.get(&format!("base:{code}")).copied().unwrap_or(0.)
            }
        };
        let near = |found: f64, expected: f64, case: &str| {
            assert!((found - expected).abs() < 0.04, "{case}: {found}");
        };
        for (soil, damage, share) in [
            ("farmland-poor", 0., 0.4),
            ("farmland-low", 0., 0.6),
            ("farmland-medium", 0., 1.),
            ("farmland-high", 0., 1.25),
            ("farmland-medium", 24., 0.5),
        ] {
            let field = Some((soil, damage));
            let grain = average(field, "crop-grain-6");
            near(grain("grain-ears"), 3. * share, soil);
            // The seeds are worth the same on every soil.
            near(grain("grain-seeds"), 1.35, soil);
            let carrot = average(field, "crop-carrot-6");
            near(carrot("carrot"), 3. * share, soil);
            near(carrot("carrot-seeds"), 1.35, soil);
            let flax = average(field, "crop-flax-6");
            near(flax("flax-fiber"), 3. * share, soil);
            near(flax("flax-seeds"), 1.35, soil);
            // These are their own seeds, which come on top of the harvest.
            let potato = average(field, "crop-potato-6");
            near(potato("potato"), 3. * share + 1., soil);
            let soybean = average(field, "crop-soybean-6");
            near(soybean("soybean"), 2.5 * share + 1.5, soil);
            // An early harvest gives a third.
            let early = average(field, "crop-grain-5");
            near(early("grain-ears"), share, soil);
            near(early("grain-seeds"), 0.95, soil);
            for (code, harvest, seed) in [
                ("potato", 1., 0.95),
                ("soybean", 0.85, 0.95),
                ("sunflower", 1.35, 0.95),
                ("pumpkin", 0.5, 0.),
                ("corn", 1., 0.),
            ] {
                let early = average(field, &format!("crop-{code}-5"));
                let item = match code {
                    "sunflower" => "sunflower-seeds",
                    code => code,
                };
                near(early(item), harvest * share + seed, code);
            }
            let sprout = average(field, "crop-grain-2");
            near(sprout("grain-ears"), 0., soil);
            near(sprout("grain-seeds"), 0.7, soil);
        }
        // Ten wild plants are worth twenty-five seeds, on whatever ground they stand.
        for (crop, main) in [
            ("carrot", "carrot"),
            ("grain", "grain-ears"),
            ("flax", "flax-fiber"),
        ] {
            let wild = average(None, &format!("wild-{crop}"));
            near(wild(&format!("{crop}-seeds")), 2.5, crop);
            near(wild(main), 0.25, crop);
            let young = average(None, &format!("wild-{crop}-young"));
            near(young(&format!("{crop}-seeds")) + young(main), 0., crop);
        }
        let dead = average(Some(("farmland-poor", 48.)), "crop-dead");
        near(dead("dry-grass"), 1., "dead");
    }

    /// Tell how long a year of absence takes for a column that is nothing but fields.
    #[test]
    #[ignore = "a measurement for release builds"]
    fn measure_a_year_of_absence() {
        for column in [IVec2::new(3, 0), IVec2::new(40, -120)] {
            let mut country = Country::new(column, 100);
            let start = Instant::now();
            country.visit(100 + Simulation::CATCH_UP);
            let year = start.elapsed();
            let start = Instant::now();
            country.visit(100 + Simulation::CATCH_UP + 1);
            let hour = start.elapsed();
            for layer in &mut country.layers {
                layer.farms.clear();
            }
            let start = Instant::now();
            country.visit(100 + Simulation::CATCH_UP + 2);
            let bare = start.elapsed();
            eprintln!(
                "256 fields at {column}: a year {year:?}, an hour {hour:?}, without fields {bare:?}"
            );
        }
    }
}
