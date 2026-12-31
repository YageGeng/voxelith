//! Farmland: the water around it, the hours that pass over it, and what players do there.
//!
//! The hourly pass and the loader run the same steps on a snapshot of a column. Weather
//! follows from place and time, so an absence needs no history of its own.
mod banks;
mod hands;
mod hours;

pub(crate) use hands::Swath;

use std::collections::BTreeMap;

use bevy::math::IVec3;
use voxelith_core::{
    BlockId, BlockPos, BlockRegistry, ChunkPos, ColumnPos, Crop, Farm,
    LocalIndex,
};
use voxelith_protocol::{FarmBatch, FarmView, TerrainEvent};

use self::banks::Banks;
use crate::{
    ChunkMap, Interest, environment::Environment, terrain::TerrainWriter,
};

impl ChunkMap {
    /// Save the farmland right below an edit together with it.
    ///
    /// The hours since the last save are worked out again after a crash, but not with the
    /// roof or the crop of a later time. Rain and snow fall straight down, so no other field
    /// notices. Those with new water are saved by [`Self::irrigate`].
    pub(crate) fn keep_fields(&mut self, edit: BlockPos) {
        let column = edit.local().column();
        for pos in ChunkPos::column_layers(edit.column()) {
            let below = |farm: &LocalIndex| {
                farm.column() == column && pos.block(*farm).0.y <= edit.0.y
            };
            if let Some(chunk) = self.0.get_mut(&pos)
                && chunk.farms.keys().any(below)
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

    /// Read the record of farmland in memory.
    pub(crate) fn farm(&self, pos: BlockPos) -> Option<&Farm> {
        self.0.get(&pos.chunk())?.farms.get(&pos.local())
    }
}

/// What people see now of some farmland in one layer.
pub(crate) type LayerFarms = (ChunkPos, Vec<(LocalIndex, FarmView)>);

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

    /// Look again at the glass above the farmland of a column.
    pub(crate) fn glaze(&mut self, column: ColumnPos) {
        let blocks = &self.registry.0.blocks;
        self.rooms.glaze(column, &mut self.chunks, blocks);
    }

    /// Tell everybody who can see them which fields have other glass above them now.
    pub(crate) fn show_glass(&mut self) {
        for (chunk, farms) in self.rooms.take_news(&self.chunks) {
            self.show_farms(chunk, farms);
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
        let mut farm = Farm::tilled(fertility, water, environment.hour());
        let crop = BlockPos(pos.0 + IVec3::Y);
        let glass = self.rooms.glass_above(crop, &self.chunks, blocks);
        farm.glass = glass.unwrap_or_default();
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

#[cfg(test)]
mod tests {
    use std::{path::Path, sync::Arc};
    use voxelith_core::ColumnPos;

    use bevy::ecs::system::RunSystemOnce;
    use voxelith_climate::{CalendarConfig, GameTime};
    use voxelith_core::{
        CHUNK_LAYERS, CHUNK_SIZE, Chunk, EnvOffset, FarmWater, Fertility,
        WorldBorder,
    };
    use voxelith_worldgen::{
        ColumnEnvironment, ColumnSurface, EnvironmentModel, Generator,
        WorldGenConfig,
    };

    use super::*;
    use crate::{
        DropSpawn,
        environment::{LayerChanges, Simulation},
    };
    use voxelith_protocol::ColumnClimate;

    /// A column with farmland, without a server around it.
    struct Country {
        simulation: Simulation,
        column: ColumnPos,
        layers: [Chunk; CHUNK_LAYERS as usize],
    }

    impl Country {
        /// The layer whose highest blocks are farmland. The crops stand in the next one.
        const GROUND: usize = 4;
        const CROPS: [&str; 3] = ["carrot", "grain", "flax"];

        /// Lay out farmland in every condition across the seam of two layers.
        fn new(column: ColumnPos, hour: u32) -> Self {
            Self::under(CalendarConfig::default(), column, hour)
        }

        /// Lay out the same farmland in a world with another calendar.
        fn under(
            calendar: CalendarConfig,
            column: ColumnPos,
            hour: u32,
        ) -> Self {
            let path = Path::new(BlockRegistry::BUNDLED_CONTENT);
            let content = crate::tests::Harness::pack();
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
            let mut country = Self::new(ColumnPos::new(3, z), start);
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
            let column = ColumnPos::new(3, z);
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
            let column = ColumnPos::new(3, z);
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
            let mut country = Country::new(ColumnPos::new(x, 0), start);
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
            let mut country = Country::new(ColumnPos::new(3, 0), start);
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

    /// Only the hours of the last year count, however long nobody came by and however many
    /// days the world gives to a month.
    #[test]
    fn a_long_absence_counts_one_year() {
        let real = CalendarConfig {
            days_per_month: 30,
            ..CalendarConfig::default()
        };
        for calendar in [CalendarConfig::default(), real] {
            let year = calendar.days_per_year() * 24;
            let column = ColumnPos::new(3, -120);
            // The winter lies early in the last year and decides what is left at its end.
            let start = 3 * year / 4;
            let end = start + 3 * year;
            let mut away = Country::under(calendar, column, start);
            away.visit(end);
            for (late, same) in [(end - year, true), (end - year / 3, false)] {
                let mut fresh = Country::under(calendar, column, start);
                for farm in fresh.layers[Country::GROUND].farms.values_mut() {
                    farm.settled = late;
                }
                fresh.visit(end);
                if same {
                    away.assert_same(&fresh, "a long absence");
                } else {
                    let [away, fresh] = [&away, &fresh]
                        .map(|it| &it.layers[Country::GROUND].farms);
                    assert!(away != fresh, "a shorter absence");
                }
            }
        }
    }

    /// Below a roof of glass the season of flax begins earlier and ends later, and one more
    /// harvest gets ripe in a year. No summer is too hot in there.
    #[test]
    fn glass_makes_the_season_longer() {
        let country = Country::new(ColumnPos::new(3, -40), 0);
        let year = country.simulation.calendar.days_per_year() * 24;
        let seed = country.id("crop-flax-1");
        let column = country.column;
        let climate = ColumnClimate::from((
            column,
            &country.simulation.model.climate(column),
        ));
        let blocks = Arc::clone(&country.simulation.content);
        let crop = blocks.blocks.crop(seed).unwrap();
        let ripe = *crop.stages.last().unwrap();
        let mut results = Vec::new();
        for glass in [0., 5., 10.] {
            let water = FarmWater::Fresh(1);
            let mut farm = Farm::tilled(Fertility::Medium, water, 0);
            farm.glass = glass;
            let mut plant = seed;
            let (mut warm, mut harvests) = (0_u32, 0);
            for hour in 1..=year {
                // Nobody but the weather holds it back.
                farm.nutrients = [60.; 3];
                let time = GameTime::from(hour);
                let sky = climate.weather_at(
                    BlockPos(IVec3::new(
                        column.origin().x,
                        voxelith_core::SEA_LEVEL,
                        column.origin().y,
                    )),
                    &country.simulation.model.weather(&time),
                );
                let weather = voxelith_core::FarmWeather {
                    temperature: sky.temperature,
                    rain: false,
                    buried: false,
                };
                let next = farm.advance(
                    Fertility::Medium,
                    Some((crop, plant)),
                    weather,
                );
                warm += u32::from(farm.stall.is_none());
                plant = next.unwrap_or(plant);
                if plant == ripe || plant == crop.dead {
                    harvests += u32::from(plant == ripe);
                    farm.sow(crop, sky.temperature);
                    plant = seed;
                }
            }
            results.push((warm / 24, harvests));
        }
        println!("takes a year of {} days: {results:?}", year / 24);
        let [bare, half, full] = results[..] else {
            panic!("three fields");
        };
        assert!(bare.0 < half.0 && half.0 < full.0, "{results:?}");
        assert!(full.0 >= bare.0 + 10 && full.1 > bare.1, "{results:?}");
    }

    /// A roof can change in another column while a job runs. The crop of that hour and its record
    /// still come together, with the glass of now.
    #[test]
    fn new_glass_does_not_split_an_hour() {
        let column = ColumnPos::new(3, -40);
        let mut country = Country::new(column, 1300);
        for farm in country.layers[Country::GROUND].farms.values_mut() {
            farm.glass = 10.;
        }
        let time = GameTime::from(1301);
        let layers = country.layers.each_ref();
        let update = country.simulation.compute(column, layers, time);
        let ground = &mut country.layers[Country::GROUND];
        for farm in ground.farms.values_mut() {
            farm.glass = 5.;
        }
        update.apply(Country::GROUND, ground);
        update.settle(Country::GROUND, ground);
        assert!(!ground.farms.is_empty());
        let farms = ground.farms.values();
        assert!(
            farms
                .map(|it| (it.settled, it.glass))
                .all(|it| it == (1301, 5.))
        );
    }

    /// Salt water kills within the hour, and shows as the reason even on fallow land.
    #[test]
    fn salt_water_kills_the_crop() {
        let mut country = Country::new(ColumnPos::new(3, 0), 1300);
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
        let mut country = Country::new(ColumnPos::new(3, 0), 1300);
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
        let country = Country::new(ColumnPos::default(), 0);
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

    /// Only what stands on a field or above it changes its hours, so nothing else saves it.
    #[test]
    fn edits_save_the_fields_below_them() {
        let field = BlockPos(IVec3::new(5, 63, 9));
        for (edit, saved) in [
            (field.0, true),
            (field.0 + IVec3::Y, true),
            (field.0 + IVec3::Y * 90, true),
            (field.0 - IVec3::Y, false),
            (field.0 + IVec3::new(1, 1, 0), false),
            (field.0 + IVec3::new(0, 40, -1), false),
        ] {
            let farm = Farm::tilled(Fertility::High, FarmWater::Dry, 0);
            let layers = ChunkPos::column_layers(ColumnPos::default());
            let mut chunks = ChunkMap(
                layers
                    .map(|it| (it, Chunk::uniform(BlockId::AIR)))
                    .collect(),
            );
            let chunk = chunks.0.get_mut(&field.chunk()).unwrap();
            chunk.farms.insert(field.local(), farm);
            chunks.keep_fields(BlockPos(edit));
            let dirty = chunks.0.iter().filter(|(_, chunk)| chunk.dirty);
            let dirty: Vec<_> = dirty.map(|(pos, _)| *pos).collect();
            let expected = saved.then_some(field.chunk());
            assert_eq!(dirty, Vec::from_iter(expected), "{edit}");
        }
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
}
