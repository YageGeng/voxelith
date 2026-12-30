//! Let hours pass over the farmland of a column, on the snapshot that a job holds.
use std::ops::RangeInclusive;

use bevy::math::IVec3;
use typed_builder::TypedBuilder;
use voxelith_climate::{ClimateClock, GameTime, WeatherSample};
use voxelith_core::{
    BlockId, BlockPos, CHUNK_LAYERS, CHUNK_SIZE, CellState, Chunk, ChunkPos,
    ColumnPos, Crop, EnvOffset, Farm, FarmWeather, Fertility, SEA_LEVEL,
};
use voxelith_protocol::ColumnClimate;
use voxelith_worldgen::{ColumnEnvironment, ColumnSurface};

use crate::environment::{FarmChange, LayerChanges, Simulation};

/// One cell of farmland while the hours pass over it.
#[derive(TypedBuilder)]
pub(super) struct Plot<'a> {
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

impl Simulation {
    /// Let all hours pass that the farmland of a column has not seen yet.
    ///
    /// Columns without farmland cost nothing but a look at their empty tables.
    pub(crate) fn cultivate(
        &self,
        column: ColumnPos,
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
                || Self::is_checkpoint(
                    column,
                    before.settled.into(),
                    after.settled.into(),
                );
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
    pub(super) fn plots<'a>(
        &'a self,
        column: ColumnPos,
        layers: [&Chunk; CHUNK_LAYERS as usize],
        surface: &ColumnSurface,
        now: u32,
    ) -> Vec<Plot<'a>> {
        let blocks = &self.content.blocks;
        let seasons = &self.model.blocks;
        // Whoever stays away for longer than a year finds the harvest of the last one.
        let year = self.calendar.days_per_year() * 24;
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
                farm.settled = farm.settled.max(now.saturating_sub(year));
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
        column: ColumnPos,
        hours: RangeInclusive<u32>,
        plots: &mut [Plot<'_>],
    ) {
        let climate =
            ColumnClimate::from((column, &self.model.climate(column)));
        let middle = column.origin() + CHUNK_SIZE / 2;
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
        // Where a plot lies does not change from one hour to the next.
        let spots: Vec<_> = plots
            .iter()
            .map(|plot| {
                let snow = snow.as_ref()?;
                (plot.snowy && plot.crop.is_some())
                    .then(|| (snow, snow.spot(plot.pos)))
            })
            .collect();
        for hour in hours {
            let time = GameTime::from(hour);
            let year = time.date(&self.calendar).year;
            let instant = self.model.weather(&time);
            let sky = climate.weather_at(middle, &instant);
            for (plot, spot) in plots.iter_mut().zip(&spots) {
                if plot.farm.settled >= hour {
                    continue;
                }
                let y = plot.pos.0.y;
                let temperature = ClimateClock::mean_at(sky.temperature, y);
                // The rule that also puts out fires.
                let rain = WeatherSample { temperature, ..sky }.is_rain();
                let buried = spot.as_ref().is_some_and(|(snow, spot)| {
                    let left = &mut plot.shoveled;
                    let before = left.snow;
                    if left.expired(year) {
                        left.snow = 0.;
                    }
                    let buried = snow.buries(spot, hour.into(), &mut left.snow);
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
