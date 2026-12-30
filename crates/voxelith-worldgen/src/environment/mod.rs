//! Hourly environmental potentials independent of server edits and chunk lifetimes.
mod series;

use std::{
    cell::RefCell,
    collections::HashMap,
    ops::{Range, RangeInclusive},
    sync::{Arc, Mutex},
};

use glam::{IVec2, Vec3Swizzles};
use typed_builder::TypedBuilder;
use voxelith_climate::{
    CalendarConfig, ClimateClock, ClimateGrid, GameTime, Latitude,
    WeatherInstant, Wind,
};
use voxelith_core::{
    BlockId, BlockPos, BlockRegistry, CHUNK_LAYERS, CHUNK_SIZE, COLUMN_CELLS,
    CellState, ChunkStorage, ColumnPos, ContentError, LocalIndex, RenderLayer,
};

use crate::{Generator, LruCache, RegionPos, WorldSeed};
use series::{CornerProfile, CornerSeries};

/// What a block means for falling snow and for a lake below it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SnowRole {
    /// Air and plants cover neither the ground nor a lake.
    Open,
    /// The full top of the block carries snow.
    Support,
    /// Leaves and water keep snow off the ground without carrying any themselves.
    Shelter,
    /// Snow falls past everything else, which still covers a lake.
    Other,
}

/// Resolve the negotiated palette once for both surface scans and server edits.
#[derive(TypedBuilder)]
#[builder(builder_method(vis = ""), builder_type(vis = ""))]
pub struct EnvironmentBlocks {
    pub snow: [BlockId; EnvironmentModel::MAX_SNOW_LAYERS as usize + 1],
    pub water: BlockId,
    pub ice: BlockId,
    // One role per block ID, so the surface scan never visits definitions.
    roles: Box<[SnowRole]>,
    // The hourly scan resolves plant eligibility by ID without visiting definitions.
    buriable: Box<[bool]>,
    // What the ice of a lake can surround, resolved by ID for the same scan.
    freezes: Box<[bool]>,
}

impl EnvironmentBlocks {
    /// Classify negotiated blocks using only IDs resolved by the world's pack.
    fn new(
        generator: &Generator,
        registry: &BlockRegistry,
    ) -> Result<Self, ContentError> {
        let layers = &generator.rules().layers;
        let mut snow =
            [BlockId::AIR; EnvironmentModel::MAX_SNOW_LAYERS as usize + 1];
        // Zero depth is air. The configured array starts at one eighth of a block.
        for (slot, id) in snow.iter_mut().skip(1).zip(layers.snow_layers) {
            *slot = id;
        }
        for id in snow
            .into_iter()
            .chain([layers.fresh_water, layers.lake_ice])
        {
            if registry.def(id).is_none() {
                return Err(ContentError::InvalidRegistry(format!(
                    "missing worldgen block ID {}",
                    id.0
                )));
            }
        }
        // Everybody else would refuse the plants that the season buries in them.
        for id in layers.snow_layers.into_iter().chain([layers.lake_ice]) {
            if let Some(def) = registry.def(id).filter(|def| !def.buries) {
                return Err(ContentError::InvalidRegistry(format!(
                    "worldgen block {} does not declare \"buries\"",
                    def.code
                )));
            }
        }
        let roles = registry
            .iter()
            .map(|(id, def)| {
                if id == BlockId::AIR || def.shape.is_plant() {
                    SnowRole::Open
                } else if snow.contains(&id) || !def.shape.is_full() {
                    SnowRole::Other
                } else {
                    match def.art.render {
                        RenderLayer::Foliage | RenderLayer::Fluid => {
                            SnowRole::Shelter
                        },
                        RenderLayer::Opaque => SnowRole::Support,
                        // Glass must be solid to support snow.
                        RenderLayer::Translucent if def.solid => {
                            SnowRole::Support
                        },
                        _ => SnowRole::Other,
                    }
                }
            })
            .collect();
        Ok(Self::builder()
            .snow(snow)
            .water(layers.fresh_water)
            .ice(layers.lake_ice)
            .roles(roles)
            .buriable(registry.iter().map(|(_, def)| def.buriable()).collect())
            .freezes(
                registry
                    .iter()
                    .map(|(id, _)| {
                        registry.encloses(CellState {
                            block: layers.lake_ice,
                            inner: Some(id),
                        })
                    })
                    .collect(),
            )
            .build())
    }

    /// Look up the part that a block plays in the surface scan.
    fn role(&self, id: BlockId) -> SnowRole {
        *self.roles.get(usize::from(id.0)).expect("registered block")
    }

    /// Keep the eligibility lookup internal so callers use the full snow transition.
    fn buriable(&self, id: BlockId) -> bool {
        self.buriable
            .get(usize::from(id.0))
            .copied()
            .unwrap_or(false)
    }

    /// Recognize a mineable snow layer, excluding the zero-depth air entry.
    pub fn is_snow_layer(&self, id: BlockId) -> bool {
        id != BlockId::AIR && self.snow.contains(&id)
    }

    /// Freeze or thaw the surface of a lake around whatever stands in it.
    ///
    /// Returns nothing for other blocks. Water that holds a slab or a chest stays open.
    pub fn lake_cell(&self, old: CellState, frozen: bool) -> Option<CellState> {
        if old.block != self.water && old.block != self.ice {
            return None;
        }
        let frozen = frozen
            && old.inner.is_none_or(|id| {
                self.freezes.get(usize::from(id.0)) == Some(&true)
            });
        let block = if frozen { self.ice } else { self.water };
        Some(CellState { block, ..old })
    }

    /// Apply a snow depth to an eligible cell, restoring its plant at thaw.
    pub fn snow_cell(&self, old: CellState, depth: u8) -> Option<CellState> {
        // Only the first layer moves a visible plant below the snow.
        let inner = if self.buriable(old.block) {
            Some(old.block)
        } else if old.block == BlockId::AIR || self.is_snow_layer(old.block) {
            old.inner
        } else {
            return None;
        };
        Some(match depth {
            0 => inner.unwrap_or(BlockId::AIR).into(),
            _ => CellState {
                block: *self.snow.get(usize::from(depth))?,
                inner,
            },
        })
    }
}

/// The seasonal states of the four corners of a region, from one hour to the next.
type History = Vec<[CornerProfile; 4]>;

/// Share region histories between workers without serializing unrelated regions.
#[derive(TypedBuilder)]
#[builder(builder_method(vis = ""), builder_type(vis = ""))]
pub struct EnvironmentModel {
    generator: Arc<Generator>,
    clock: ClimateClock,
    calendar: CalendarConfig,
    pub blocks: EnvironmentBlocks,
    corners: LruCache<IVec2, Arc<Mutex<CornerSeries>>>,
    /// Past snow by region, first hour and end, for columns that come back together.
    histories: LruCache<(RegionPos, i64, i64), Arc<History>>,
}

impl EnvironmentModel {
    pub const MAX_SNOW_LAYERS: u8 = 8;
    const CORNER_CAPACITY: usize = 256;
    /// Columns that load together lie in at most four regions. One entry holds up to two
    /// years of hours, about a third of a megabyte with the default calendar.
    const HISTORY_CAPACITY: usize = 4;
    pub(crate) const SNOW_CAP: f32 = 9.6;
    pub(crate) const ICE_CAP: f32 = 48.;
    pub(crate) const FREEZE_THRESHOLD: f32 = 24.;
    pub(crate) const FREEZE_JITTER: f32 = 12.;

    /// Bind the block table and replay boundaries to the same world as the server.
    pub fn new(
        generator: Arc<Generator>,
        registry: &BlockRegistry,
        calendar: CalendarConfig,
    ) -> Result<Self, ContentError> {
        Ok(Self::builder()
            .blocks(EnvironmentBlocks::new(&generator, registry)?)
            .clock(ClimateClock::new(generator.climate_seed(), calendar))
            .calendar(calendar)
            .generator(generator)
            .corners(LruCache::new(Self::CORNER_CAPACITY))
            .histories(LruCache::new(Self::HISTORY_CAPACITY))
            .build())
    }

    /// Freeze the weather that both snow and fires see at this time.
    pub fn weather(&self, time: &GameTime) -> WeatherInstant<'_> {
        self.clock.instant(time)
    }

    /// Read the wind at a time and at a place with this much rain, as every client does.
    pub fn wind(&self, time: &GameTime, precipitation: f32) -> Wind {
        self.clock.wind(time, precipitation)
    }

    /// Read the annual means of a column, which decide where a cutting can live.
    pub fn climate(&self, column: ColumnPos) -> ClimateGrid {
        self.generator.column_climate(column)
    }

    /// Sample live weather at a cell even before its terrain has been published.
    pub fn temperature(
        &self,
        pos: voxelith_core::BlockPos,
        time: GameTime,
    ) -> f32 {
        let [x, y, z] = pos.0.to_array();
        // Use the same annual fields, elevation and latitude as client weather.
        let cell = self.generator.region((x, z).into()).climate(x, z);
        self.clock.instant(&time).temperature(
            cell.temperature_at(y),
            cell.rainfall,
            &Latitude::at(z),
        )
    }

    /// Prepare to follow the weather at many cells over the same hours.
    pub fn past_weather(&self) -> PastWeather<'_> {
        PastWeather {
            model: self,
            instants: RefCell::default(),
        }
    }

    /// Interpolate the same hourly snapshot at independent snow and lake heights.
    pub fn column(
        &self,
        column: ColumnPos,
        surface: &ColumnSurface,
        time: GameTime,
    ) -> ColumnEnvironment {
        let origin = column.origin();
        let region = RegionPos::from((origin.x, origin.y));
        let local = origin - region.0 * RegionPos::SIZE;
        let hour = time.whole_hours();
        let [nw, ne, sw, se] = self.sample(region, hour);
        // Reuse each east-west interpolation across every row in this column.
        let edges: [_; CHUNK_SIZE as usize] = std::array::from_fn(|dx| {
            let weights = RegionPos::axis(local.x + dx as i32, RegionPos::SIZE);
            (nw.blend(ne, weights), sw.blend(se, weights))
        });
        let mut snow = Box::new([0.; COLUMN_CELLS]);
        let mut ice = Box::new([0.; COLUMN_CELLS]);
        // Compute the north-south weights once per row, even over edited roofs.
        let mut heights = surface.support.iter().zip(surface.lake.iter());
        let (snow_rows, _) = snow.as_chunks_mut::<{ CHUNK_SIZE as usize }>();
        let (ice_rows, _) = ice.as_chunks_mut::<{ CHUNK_SIZE as usize }>();
        let rows = snow_rows.iter_mut().zip(ice_rows);
        for (dz, (snow, ice)) in rows.enumerate() {
            let weights = RegionPos::axis(local.y + dz as i32, RegionPos::SIZE);
            for (((north, south), (snow, ice)), (&support, &lake)) in
                edges.iter().zip(snow.iter_mut().zip(ice)).zip(&mut heights)
            {
                let profile = north.blend(*south, weights);
                *snow = support.map_or(0., |y| profile.at(y).x);
                *ice = lake.map_or(0., |y| profile.at(y).y);
            }
        }
        ColumnEnvironment::builder()
            .column(column)
            .hour(hour)
            .year(time.date(&self.calendar).year)
            .snow(snow)
            .ice(ice)
            .seed(self.generator.rules().seed)
            .build()
    }

    /// Look up the snow of one region over some hours, of which the last one is usually now.
    pub fn snow_history(
        &self,
        column: ColumnPos,
        hours: Range<i64>,
    ) -> SnowHistory {
        let origin = column.origin();
        let region = RegionPos::from((origin.x, origin.y));
        // The hourly pass needs only the present, which all columns share.
        let (first, corners) = if hours.end - hours.start == 1 {
            let present = self.sample(region, hours.start);
            (hours.start, Arc::new(vec![present]))
        } else {
            // The replay passes all hours since New Year on its way. With these in the
            // answer, neighbours that have settled other hours last can share it.
            let year = self.calendar.hours_per_year() as i64;
            let first = hours.start.div_euclid(year) * year;
            let key = (region, first, hours.end);
            let replay = || self.replay(region, first..hours.end);
            (first, self.histories.get_or_build(key, replay))
        };
        SnowHistory::builder()
            .region(region)
            .first(first)
            .corners(corners)
            .seed(self.generator.rules().seed)
            .build()
    }
}

/// The weather on the stroke of every hour.
///
/// Whatever is the same everywhere in the world is worked out once for each hour, and only
/// if somebody asks for it. Food can wait for ages, but looks at no hour after it is rotten.
pub struct PastWeather<'a> {
    model: &'a EnvironmentModel,
    instants: RefCell<HashMap<i64, WeatherInstant<'a>>>,
}

impl PastWeather<'_> {
    /// Follow the temperature at a cell.
    pub fn temperatures(
        &self,
        pos: BlockPos,
        hours: RangeInclusive<i64>,
    ) -> impl Iterator<Item = (i64, f32)> {
        let [x, y, z] = pos.0.to_array();
        // Only the clock differs from one hour to the next.
        let cell = self.model.generator.region((x, z).into()).climate(x, z);
        let (mean, latitude) = (cell.temperature_at(y), Latitude::at(z));
        hours.map(move |hour| {
            let mut instants = self.instants.borrow_mut();
            let instant = instants.entry(hour).or_insert_with(|| {
                let total_hours = hour as f64;
                self.model.clock.instant(&GameTime { total_hours })
            });
            (hour, instant.temperature(mean, cell.rainfall, &latitude))
        })
    }
}

/// How deep the snow lay in a region in each of some whole hours.
#[derive(TypedBuilder)]
#[builder(builder_method(vis = ""), builder_type(vis = ""))]
pub struct SnowHistory {
    region: RegionPos,
    first: i64,
    corners: Arc<Vec<[CornerProfile; 4]>>,
    seed: WorldSeed,
}

/// Everything about the snow on one block that no hour changes.
#[derive(Clone, Copy)]
pub struct SnowSpot {
    y: i32,
    /// The shares of the western and eastern corners, and of the northern and southern ones.
    weights: [[f32; 2]; 2],
    jitter: f32,
}

impl SnowHistory {
    /// Look at a block that is the highest one of its cells.
    pub fn spot(&self, ground: BlockPos) -> SnowSpot {
        let p = ground.0.xz();
        let local = p - self.region.0 * RegionPos::SIZE;
        SnowSpot {
            y: ground.0.y,
            weights: [local.x, local.y]
                .map(|axis| RegionPos::axis(axis, RegionPos::SIZE)),
            jitter: ColumnEnvironment::snow_jitter(self.seed, p),
        }
    }

    /// Check whether snow covered whatever stands on this block.
    ///
    /// `shoveled` is what a player has taken away there, as in [`EnvOffset::snow`]. It thaws
    /// together with the snow, so the hours have to come in their order.
    ///
    /// [`EnvOffset::snow`]: voxelith_core::EnvOffset::snow
    pub fn buries(
        &self,
        spot: &SnowSpot,
        hour: i64,
        shoveled: &mut f32,
    ) -> bool {
        let past = usize::try_from(hour - self.first).ok();
        let Some([nw, ne, sw, se]) =
            past.and_then(|past| self.corners.get(past)).copied()
        else {
            return false;
        };
        let [x, z] = spot.weights;
        let level = nw.blend(ne, x).blend(sw.blend(se, x), z).at(spot.y).x;
        let layers = ColumnEnvironment::layers(level, spot.jitter, *shoveled);
        *shoveled = shoveled.min(level);
        layers > 0
    }
}

/// Absolute surface heights in X-fastest order, including edited structures.
pub struct ColumnSurface {
    pub support: Box<[Option<i32>; COLUMN_CELLS]>,
    pub lake: Box<[Option<i32>; COLUMN_CELLS]>,
}

impl ColumnSurface {
    /// Scan downward through chunk seams, ignoring the existing snow overlay.
    pub fn from_column(
        storages: &[&ChunkStorage; CHUNK_LAYERS as usize],
        blocks: &EnvironmentBlocks,
    ) -> Self {
        // A roof can span a lake. Keep looking below it only as far as
        // a chunk palette could still contain fresh water or seasonal ice.
        let is_lake = |&id: &BlockId| id == blocks.water || id == blocks.ice;
        // Keep the common air case independent of the palette lookup.
        let is_open = |id: BlockId| {
            id == BlockId::AIR || blocks.role(id) == SnowRole::Open
        };
        // Skip the common empty sky once per column instead of once per cell.
        let top = storages
            .iter()
            .rposition(|storage| {
                !matches!(storage, ChunkStorage::Uniform(id) if is_open(*id))
            })
            .map_or(0, |layer| layer + 1);
        let lowest_lake = storages
            .iter()
            .position(|storage| storage.palette().iter().any(is_lake))
            .unwrap_or(storages.len());

        let mut support = Box::new([None; COLUMN_CELLS]);
        let mut lake = Box::new([None; COLUMN_CELLS]);
        for (cell, (ground, water)) in
            support.iter_mut().zip(lake.iter_mut()).enumerate()
        {
            let mut air_above = true;
            // The highest surface settles where snow lies, even if it carries none.
            let mut settled = false;
            'layers: for (layer, storage) in
                storages.iter().take(top).enumerate().rev()
            {
                if settled && layer < lowest_lake {
                    break;
                }
                if matches!(storage, ChunkStorage::Uniform(id) if is_open(*id))
                {
                    air_above = true;
                    continue;
                }
                for dy in (0..CHUNK_SIZE).rev() {
                    let index =
                        LocalIndex::from_column(cell, dy.cast_unsigned() as u8);
                    let id = storage.get(index);
                    if is_open(id) {
                        air_above = true;
                        continue;
                    }
                    let y = layer as i32 * CHUNK_SIZE + dy;
                    if is_lake(&id) {
                        // Seasonal ice must remain visible to the thaw scan. Permanent
                        // ice instead shields the fresh water immediately below it.
                        *water = (air_above || id == blocks.ice).then_some(y);
                        // No snow lies on the bed, and only the highest lake freezes.
                        break 'layers;
                    }
                    if !settled {
                        let role = blocks.role(id);
                        *ground = (role == SnowRole::Support).then_some(y);
                        settled = matches!(
                            role,
                            SnowRole::Support | SnowRole::Shelter
                        );
                    }
                    if settled && layer < lowest_lake {
                        break 'layers;
                    }
                    air_above = false;
                }
            }
        }
        Self { support, lake }
    }
}

/// Raw potentials retain their world seed so thresholds remain stable across reloads.
#[derive(TypedBuilder)]
#[builder(builder_method(vis = ""), builder_type(vis = ""))]
pub struct ColumnEnvironment {
    pub column: ColumnPos,
    // Carry the sample timestamp through asynchronous publication and offset decay.
    pub hour: i64,
    pub year: u32,
    pub snow: Box<[f32; COLUMN_CELLS]>,
    pub ice: Box<[f32; COLUMN_CELLS]>,
    seed: WorldSeed,
}

impl ColumnEnvironment {
    const SNOW_JITTER: f32 = 0.5;
    const FIRST_LAYER: f32 = 1.1;

    /// Use 24 high bits so the half-open interval survives conversion to f32.
    fn draw(seed: WorldSeed, p: IVec2, channel: u32) -> f32 {
        voxelith_core::SplitMix64::unit_f32(seed.at(p, 0).hash(channel))
    }

    /// Locate one cell of this column in the world.
    fn place(&self, cell: usize) -> IVec2 {
        let (x, _, z) = LocalIndex::from_column(cell, 0).xyz();
        self.column.origin() + IVec2::new(x.into(), z.into())
    }

    /// Tell how much more snow this place needs than others, so that it does not fall in one
    /// straight front.
    fn snow_jitter(seed: WorldSeed, p: IVec2) -> f32 {
        Self::draw(seed, p, WorldSeed::SNOW_JITTER) * Self::SNOW_JITTER
    }

    /// Quantize what a player has left of the snow into eighths of a block.
    #[expect(
        clippy::cast_sign_loss,
        reason = "layer count is clamped to zero or higher"
    )]
    fn layers(level: f32, jitter: f32, shoveled: f32) -> u8 {
        ((level - jitter - shoveled - Self::FIRST_LAYER).floor() + 1.)
            .clamp(0., f32::from(EnvironmentModel::MAX_SNOW_LAYERS))
            as u8
    }

    /// Tell how many layers lie on a cell after player removal.
    pub fn snow_layers(&self, cell: usize, offset: f32) -> u8 {
        let level = *self.snow.get(cell).expect("column cell");
        let jitter = Self::snow_jitter(self.seed, self.place(cell));
        Self::layers(level, jitter, offset)
    }

    /// Apply the independent local freeze threshold after player ice removal.
    pub fn frozen(&self, cell: usize, offset: f32) -> bool {
        let ice = self.ice.get(cell).expect("column cell") - offset;
        let jitter =
            Self::draw(self.seed, self.place(cell), WorldSeed::ICE_JITTER);
        ice >= EnvironmentModel::FREEZE_THRESHOLD
            + jitter * EnvironmentModel::FREEZE_JITTER
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Bundled;
    use glam::IVec3;
    use voxelith_core::WorldBorder;

    /// A small scan fixture with a water surface at the top of a chunk.
    struct Pond {
        blocks: EnvironmentBlocks,
        layers: [ChunkStorage; CHUNK_LAYERS as usize],
    }

    impl Pond {
        /// Compare floating and solid covers with the same water and lakebed.
        fn across_seam() -> Self {
            let pad = BlockId(3);
            let stone = BlockId(4);
            let blocks = EnvironmentBlocks::builder()
                .snow(
                    [BlockId::AIR;
                        EnvironmentModel::MAX_SNOW_LAYERS as usize + 1],
                )
                .water(BlockId(1))
                .ice(BlockId(2))
                .roles(Box::new([
                    SnowRole::Open,
                    SnowRole::Other,
                    SnowRole::Other,
                    SnowRole::Open,
                    SnowRole::Support,
                ]))
                .buriable(Box::new([false; 5]))
                .freezes(Box::new([false; 5]))
                .build();
            let mut layers: [_; CHUNK_LAYERS as usize] =
                std::array::from_fn(|_| ChunkStorage::Uniform(BlockId::AIR));
            let [lower, upper, ..] = &mut layers;
            let top = (CHUNK_SIZE - 1) as u8;
            for (x, cover) in [(0, pad), (1, stone), (2, pad)] {
                lower.set(LocalIndex::new(x, top - 1, 0), stone);
                lower.set(LocalIndex::new(x, top, 0), blocks.water);
                upper.set(LocalIndex::new(x, 0, 0), cover);
            }
            // A roof one cell above a pad must leave the water exposed, like air.
            upper.set(LocalIndex::new(2, 1, 0), stone);
            Self { blocks, layers }
        }
    }

    impl EnvironmentModel {
        /// Follow the seasons of the shipped world.
        fn bundled() -> Self {
            let pack = Bundled::load();
            let world = Arc::new(pack.world(42));
            Self::new(world, &pack.registry, CalendarConfig::default()).unwrap()
        }
    }

    /// Whoever shares the weather of past hours feels exactly the same as alone.
    #[test]
    fn past_weather_is_the_same_for_everybody() {
        let model = EnvironmentModel::bundled();
        let past = model.past_weather();
        for (pos, first, last) in [
            (IVec3::new(5, 70, 9), 2990, 2995),
            (IVec3::new(-40, 120, -3800), 2980, 3000),
            (IVec3::new(5, 90, 9), 0, 40),
            (IVec3::new(700, 64, 9000), 2900, 3000),
        ] {
            let mut expected = first..=last;
            for (hour, shared) in past.temperatures(BlockPos(pos), first..=last)
            {
                assert_eq!(Some(hour), expected.next());
                let time = GameTime {
                    total_hours: hour as f64,
                };
                let alone = model.temperature(BlockPos(pos), time);
                assert_eq!(shared.to_bits(), alone.to_bits(), "{pos} {hour}");
            }
            assert_eq!(expected.next(), None);
        }
    }

    /// Neighbours share one look at past snow, whichever hour each of them has seen last.
    #[test]
    fn neighbours_share_the_past_snow() {
        let model = EnvironmentModel::bundled();
        let end = 2592 + 700;
        let column = ColumnPos::new(3, -120);
        let first = model.snow_history(column, 2592 + 40..end);
        let mut snowy = 0;
        for (step, start) in [(0, 2592 + 40), (1, 2592 + 600), (1, 1800)] {
            let column = column + IVec2::X * step;
            let shared = model.snow_history(column, start..end);
            let same_year = start >= 2592;
            assert_eq!(Arc::ptr_eq(&first.corners, &shared.corners), same_year);
            // The same hours without anything around them.
            let alone = SnowHistory::builder()
                .region(shared.region)
                .first(start)
                .corners(Arc::new(model.replay(shared.region, start..end)))
                .seed(shared.seed)
                .build();
            let ground = BlockPos((column.origin()).extend(70).xzy());
            let mut left = [1.5; 2];
            for hour in start..end {
                let [ours, theirs] = &mut left;
                let ours = shared.buries(&shared.spot(ground), hour, ours);
                let theirs = alone.buries(&alone.spot(ground), hour, theirs);
                assert_eq!(ours, theirs, "{column} at {hour}");
                assert_eq!(left[0].to_bits(), left[1].to_bits());
                snowy += usize::from(ours);
            }
        }
        assert!(snowy > 100, "{snowy}");
    }

    /// Floating pads expose fresh water across a seam and never support snow.
    #[test]
    fn floating_pad_exposes_lake_across_layer_seam() {
        let pond = Pond::across_seam();
        let surface =
            ColumnSurface::from_column(&pond.layers.each_ref(), &pond.blocks);
        assert_eq!(surface.lake[0], Some(CHUNK_SIZE - 1));
        assert_eq!(surface.support[0], None);
        assert_eq!(surface.lake[1], None);
        assert_eq!(surface.support[1], Some(CHUNK_SIZE));
        assert_eq!(surface.lake[2], Some(CHUNK_SIZE - 1));
        assert_eq!(surface.support[2], Some(CHUNK_SIZE + 1));
    }

    /// Clear and coloured glass collect snow above grass, even across chunk seams.
    #[test]
    fn glass_roof_collects_snow() {
        let pack = Bundled::load();
        let generator = Arc::new(pack.world(42));
        let registry = pack.registry;
        let model = EnvironmentModel::new(
            generator,
            &registry,
            CalendarConfig::default(),
        )
        .unwrap();
        let mut layers: [_; CHUNK_LAYERS as usize] =
            std::array::from_fn(|_| ChunkStorage::Uniform(BlockId::AIR));
        let grass = registry.id("base:soil-medium-grass").unwrap();
        let glass = registry.id("base:glass").unwrap();
        let tinted = registry.id("base:glass-sky").unwrap();
        for x in 0..3 {
            layers[0].set(LocalIndex::new(x, 8, 0), grass);
        }
        // Leave air over the grass and an entire empty layer under the higher roof.
        layers[0].set(LocalIndex::new(0, 11, 0), glass);
        layers[2].set(LocalIndex::new(1, 0, 0), tinted);
        // Snow on a roof must not prevent freezing a lake under the same roof.
        layers[0].set(LocalIndex::new(3, 8, 0), model.blocks.water);
        layers[2].set(LocalIndex::new(3, 0, 0), glass);
        let surface =
            ColumnSurface::from_column(&layers.each_ref(), &model.blocks);
        let winter = model.column(
            ColumnPos::new(-8, -920),
            &surface,
            GameTime { total_hours: 2700. },
        );
        let high = 2 * CHUNK_SIZE;
        assert_eq!(
            surface.support[..4],
            [Some(11), Some(high), Some(8), Some(high)]
        );
        for cell in 0..4 {
            assert!(winter.snow_layers(cell, 0.) > 0, "cell {cell}");
        }
        assert_eq!(surface.lake[3], Some(8));
        assert!(winter.frozen(3, 0.));
    }

    /// Depth changes must retain a buried plant and leave other occupants alone.
    #[test]
    fn snow_cell_preserves_plants_until_thaw() {
        let pack = Bundled::load();
        let generator = pack.world(42);
        let registry = pack.registry;
        let blocks = EnvironmentBlocks::new(&generator, &registry).unwrap();
        let plant = registry.id("base:grass-double-lower").unwrap();
        let thin = CellState {
            block: blocks.snow[1],
            inner: Some(plant),
        };
        let deep = CellState {
            block: blocks.snow[8],
            inner: Some(plant),
        };
        // An unchanged season must leave the visible plant or bare air intact.
        let air = BlockId::AIR.into();
        assert_eq!(blocks.snow_cell(air, 0), Some(air));
        assert_eq!(blocks.snow_cell(plant.into(), 0), Some(plant.into()));
        assert_eq!(blocks.snow_cell(plant.into(), 1), Some(thin));
        assert_eq!(blocks.snow_cell(thin, 8), Some(deep));
        assert_eq!(blocks.snow_cell(deep, 0), Some(plant.into()));

        // Air is depth zero but is never a mineable layer.
        assert!(!blocks.is_snow_layer(BlockId::AIR));
        assert!(blocks.is_snow_layer(thin.block));
        assert_eq!(blocks.snow_cell(air, 1), Some(thin.block.into()));
        assert_eq!(blocks.snow_cell(thin.block.into(), 0), Some(air));
        assert_eq!(blocks.snow_cell(blocks.water.into(), 1), None);
    }

    /// The pack determines which leaves shelter the ground and which IDs represent overlays.
    #[test]
    fn environment_follows_resolved_palette() {
        let Bundled {
            registry,
            mut config,
        } = Bundled::load();
        let leaves = config.trees.species[0].leaves;
        let water = config.layers.salt_water;
        let ice = config.layers.ice;
        config.layers.fresh_water = water;
        config.layers.lake_ice = ice;
        config.layers.snow_layers.reverse();
        let snow = config.layers.snow_layers;
        let generator = Generator::new(42, WorldBorder::DEFAULT_RADIUS, config);
        let blocks = EnvironmentBlocks::new(&generator, &registry).unwrap();
        assert_eq!((blocks.water, blocks.ice), (water, ice));
        assert_eq!(blocks.snow[1..], snow);
        assert!(blocks.role(leaves) == SnowRole::Shelter);
        // A reed standing in a lake leaves the water around it open to the frost.
        let reed = registry.id("base:reed-upper").unwrap();
        assert!(blocks.role(reed) == SnowRole::Open);
        for (code, freezes) in [
            ("base:slab-planks", false),
            ("base:chest", false),
            ("base:loose-stones", true),
            ("base:reed-lower", true),
        ] {
            let open = CellState {
                block: water,
                inner: registry.id(code),
            };
            let winter = blocks.lake_cell(open, true).unwrap();
            assert_eq!(winter.block == ice, freezes, "{code}");
            assert_eq!(blocks.lake_cell(winter, false), Some(open));
        }
        assert_eq!(blocks.lake_cell(leaves.into(), true), None);
        // A season must not hide plants where nobody else expects any.
        for swap in [
            |layers: &mut crate::BlockLayers, id| layers.lake_ice = id,
            |layers: &mut crate::BlockLayers, id| layers.snow_layers[7] = id,
        ] {
            let mut config = Bundled::load().config;
            swap(&mut config.layers, leaves);
            let generator =
                Generator::new(42, WorldBorder::DEFAULT_RADIUS, config);
            let error = EnvironmentBlocks::new(&generator, &registry).err();
            assert!(error.unwrap().to_string().contains("buries"));
        }
        // Only a supported plant or its lower half can share a snow cell.
        for (code, eligible) in [
            ("base:grass-tall", true),
            ("base:grass-double-lower", true),
            ("base:grass-double-upper", false),
            ("base:loose-sticks", false),
        ] {
            assert_eq!(
                blocks.buriable(registry.id(code).unwrap()),
                eligible,
                "{code}"
            );
        }
    }
}
