//! Look down on the land around the player and draw it, one column at a time.
use std::time::Duration;

use bevy::{
    color::{ColorToPacked, LinearRgba, Srgba},
    ecs::system::SystemParam,
    prelude::*,
};
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockDef, BlockId, BlockPos, BlockRegistry, CHUNK_LAYERS, CHUNK_SIZE,
    COLUMN_CELLS, ChunkCells, ChunkPos, ChunkStorage, ColormapId, ColumnPos,
    LocalIndex, MapTile,
};
use voxelith_protocol::Survey;

use super::chart::Chart;
use crate::{
    ClientAssets, ClientChunks, ClientContent, Motion, atlas::AtlasLayout,
    chunks::WorldBounds, climate::ClientClimate,
};

/// What makes up the top of a cell, seen from high above.
#[derive(Clone, Copy, PartialEq)]
enum Surface {
    Ground,
    /// Stands on the ground, which alone decides how high the land is.
    Plant,
    /// Gets darker with its depth.
    Water,
}

/// How one kind of block looks on the map.
struct Swatch {
    /// The mean of its texture in linear light.
    color: Vec3,
    /// The colors of the climate that go over it.
    tint: Option<ColormapId>,
    surface: Surface,
}

impl Swatch {
    /// Find the picture that shows from above, or nothing for what the map leaves out: air,
    /// and the snow that comes and goes.
    fn new(def: &BlockDef, atlas: &AtlasLayout) -> Option<Self> {
        if def.buries && def.replaceable {
            return None;
        }
        let art = &def.art;
        let tint = art.tint;
        let (path, tint, surface) = if def.shape.is_plant() {
            // The upper half of a tall plant has no picture, and the lower one follows.
            let cards = &art.models.first()?.0;
            let bloom = cards.iter().find(|card| !card.tint);
            let card = bloom.or(cards.first())?;
            let tint = tint.filter(|_| card.tint);
            (card.texture.as_path(), tint, Surface::Plant)
        } else {
            let [up, ..] = &art.textures;
            // The upper side comes first.
            let tint = tint.filter(|it| matches!(it.faces, [true, ..]));
            let surface = if def.fluid {
                Surface::Water
            } else {
                Surface::Ground
            };
            (up.path(), tint, surface)
        };
        let [red, green, blue] = atlas.mean(art.render, path)?;
        let color = LinearRgba::from(Srgba::rgb_u8(red, green, blue));
        Some(Self {
            color: Vec3::new(color.red, color.green, color.blue),
            tint: tint.map(|it| it.colormap),
            surface,
        })
    }
}

/// How every block of this session looks on the map, by its ID.
#[derive(Resource)]
pub(super) struct Swatches(Vec<Option<Swatch>>);

impl Swatches {
    /// Mix the colors for the blocks that the server has.
    pub(super) fn load(
        mut commands: Commands<'_, '_>,
        assets: Res<'_, ClientAssets>,
        content: Res<'_, ClientContent>,
    ) {
        let blocks = content.0.blocks.iter();
        // Air comes first and has no picture.
        let swatches = blocks.map(|(_, def)| Swatch::new(def, &assets.atlas));
        commands.insert_resource(Self(swatches.collect()));
    }

    /// Look up a block.
    fn get(&self, block: BlockId) -> Option<&Swatch> {
        self.0.get(usize::from(block.0))?.as_ref()
    }
}

/// All layers of one column, from the lowest upwards.
type Stack<'a> = [&'a ChunkCells; CHUNK_LAYERS as usize];

/// What somebody sees who looks down on one cell.
#[derive(TypedBuilder)]
struct Sight<'a> {
    swatch: &'a Swatch,
    /// What shows through a plant.
    #[builder(default)]
    ground: Option<&'a Swatch>,
    /// The height of the ground, or of the surface of water.
    height: i32,
    /// How many cells of water lie there.
    depth: usize,
}

/// Everything that decides how a column looks.
#[derive(TypedBuilder)]
struct Painter<'a> {
    chunks: &'a ClientChunks,
    blocks: &'a BlockRegistry,
    swatches: &'a Swatches,
    climate: &'a ClientClimate,
}

impl Painter<'_> {
    /// Deeper water looks like this deep.
    const DEEPEST: usize = 12;
    /// How much of its light the deepest water swallows.
    const MURK: f32 = 0.55;
    /// How much a step to the northwest darkens a slope, and how many of them count.
    const SLOPE: f32 = 0.11;
    const STEEPEST: i32 = 4;
    /// The edge of a column.
    const EDGE: usize = CHUNK_SIZE as usize;

    /// Look down on one cell, or find nothing down to the bottom of the world.
    fn look<'a>(&'a self, stack: &Stack<'_>, cell: usize) -> Option<Sight<'a>> {
        let floors = (0..CHUNK_LAYERS).map(|layer| layer * CHUNK_SIZE);
        let layers = floors.zip(stack).rev();
        let mut cells = layers
            .filter(|(_, layer)| {
                // Most layers are nothing but sky.
                *layer.storage != ChunkStorage::Uniform(BlockId::AIR)
            })
            .flat_map(|(floor, layer)| {
                (0..CHUNK_SIZE as u8).rev().map(move |y| {
                    let index = LocalIndex::from_column(cell, y);
                    (floor + i32::from(y), layer.storage.get(index))
                })
            })
            .filter_map(|(y, block)| Some((y, self.swatches.get(block)?)));
        let (mut height, swatch) = cells.next()?;
        let mut depth = 0;
        let mut ground = None;
        match swatch.surface {
            Surface::Ground => {},
            Surface::Plant => {
                let below = cells.find(|it| it.1.surface != Surface::Plant);
                height = below.map_or(height, |(y, _)| y);
                ground = below.map(|(_, swatch)| swatch);
            },
            Surface::Water => {
                let water = cells.map_while(|(_, below)| {
                    (below.surface == Surface::Water).then_some(())
                });
                depth = 1 + water.take(Self::DEEPEST - 1).count();
            },
        }
        let sight = Sight::builder().swatch(swatch).ground(ground);
        Some(sight.height(height).depth(depth).build())
    }

    /// Draw a column, or nothing before all of it has arrived. Its colors are those of the
    /// yearly means, so that a map is no patchwork of seasons.
    ///
    /// Along a neighbour that is not there the slopes are unknown. Such cells keep their old
    /// pixels, or else look flat, like those beside a gap that reaches down to the void.
    #[expect(
        clippy::indexing_slicing,
        reason = "all cells of a column lie in the grid of its heights"
    )]
    fn paint(
        &self,
        column: ColumnPos,
        old: Option<&MapTile>,
    ) -> Option<MapTile> {
        const EDGE: usize = Painter::EDGE;
        let own = self.chunks.column(column)?;
        if !self.climate.knows(column) {
            return None;
        }
        let maps = self.blocks.colormaps();
        // One more row and column to the north and to the west.
        let mut heights = [[None; EDGE + 1]; EDGE + 1];
        let [west, north, corner] = [IVec2::X, IVec2::Y, IVec2::ONE]
            .map(|step| self.chunks.column(column + -step));
        for i in 0..=EDGE {
            // Both rims lie in the last cells of their columns.
            let last = |i: usize| (i + EDGE - 1) % EDGE;
            let (side, top) = match i {
                0 => (&corner, &corner),
                _ => (&west, &north),
            };
            let side = side
                .as_ref()
                .and_then(|stack| self.look(stack, last(0) + last(i) * EDGE));
            let top = top
                .as_ref()
                .and_then(|stack| self.look(stack, last(i) + last(0) * EDGE));
            heights[i][0] = side.map(|it| it.height);
            heights[0][i] = top.map(|it| it.height);
        }
        let mut pixels = Box::new([0; COLUMN_CELLS]);
        for (cell, pixel) in pixels.iter_mut().enumerate() {
            let Some(sight) = self.look(&own, cell) else {
                continue;
            };
            let (x, z) = (cell % EDGE, cell / EDGE);
            heights[z + 1][x + 1] = Some(sight.height);
            let neighbour = match (x, z) {
                (0, 0) => &corner,
                (0, _) => &west,
                (_, 0) => &north,
                _ => &Some(own),
            };
            let higher = heights[z][x];
            if neighbour.is_none()
                && let Some(old) = old
            {
                *pixel = old.pixels()[cell];
                continue;
            }
            let rise = higher.map_or(0, |it| it - sight.height);
            let rise = rise.clamp(-Self::STEEPEST, Self::STEEPEST);
            let deep = sight.depth as f32 / Self::DEEPEST as f32;
            let light =
                (1. - rise as f32 * Self::SLOPE) * (1. - deep * Self::MURK);
            let local = LocalIndex::from_column(cell, 0);
            let pos = ChunkPos(IVec3::new(column.x, 0, column.y)).block(local);
            let shade = |swatch: &Swatch| {
                let map =
                    swatch.tint.and_then(|it| maps.get(usize::from(it.0)));
                map.map_or(swatch.color, |map| {
                    let tint = map.sample_with(self.climate.annual(pos));
                    swatch.color * Vec3::from(tint)
                })
            };
            // Half of the ground shows through, or every meadow would be nothing but grains.
            let top = shade(sight.swatch);
            let ground = sight.ground.map_or(top, shade);
            let color = top.midpoint(ground) * light;
            let color = LinearRgba::rgb(color.x, color.y, color.z);
            *pixel = MapTile::pack(Srgba::from(color).to_u8_array_no_alpha());
        }
        Some(pixels.into())
    }
}

/// Keeps the map around the player up to date.
#[derive(SystemParam)]
pub(super) struct Surveyor<'w, 's> {
    chart: ResMut<'w, Chart>,
    chunks: Res<'w, ClientChunks>,
    content: Res<'w, ClientContent>,
    swatches: Res<'w, Swatches>,
    climate: Res<'w, ClientClimate>,
    bounds: Res<'w, WorldBounds>,
    motion: Res<'w, Motion>,
    time: Res<'w, Time<Real>>,
    /// Where the round has got to, and when it goes on.
    round: Local<'s, (usize, Duration)>,
    surveys: MessageWriter<'w, Survey>,
}

impl Surveyor<'_, '_> {
    /// Every column in sight is at most so many columns away.
    const RADIUS: u32 = 4;
    /// The time between two second looks. A whole round takes about five seconds.
    const PAUSE: Duration = Duration::from_millis(100);

    /// Draw the nearest column that is new to this session, or else take a second look at
    /// the next one, since somebody may have built there.
    pub(super) fn work(mut own: Surveyor<'_, '_>) {
        let column = match own.next_new() {
            Some(column) => column,
            None => {
                let now = own.time.elapsed();
                if now < own.round.1 {
                    return;
                }
                own.round.1 = now + Self::PAUSE;
                let Some(column) = own.next_old() else {
                    return;
                };
                column
            },
        };
        let old = own.chart.tile(column);
        let Some(tile) = own.painter().paint(column, old) else {
            return;
        };
        let now = own.time.elapsed();
        if own.chart.draw(column, &tile, now) {
            own.surveys.write(Survey { column, tile });
        }
    }

    /// Borrow everything that a picture shows.
    fn painter(&self) -> Painter<'_> {
        Painter::builder()
            .chunks(&self.chunks)
            .blocks(&self.content.0.blocks)
            .swatches(&self.swatches)
            .climate(&self.climate)
            .build()
    }

    /// List the columns whose middle is near enough, each with its squared distance.
    fn around(&self) -> impl Iterator<Item = (ColumnPos, f64)> + use<> {
        let position = self.motion.pose.position;
        let center = BlockPos::from(position).column();
        let columns = self.bounds.border.columns(center, Self::RADIUS);
        columns.filter_map(move |column| {
            let distance =
                MapTile::distance_squared(column, position.x, position.z);
            (distance <= MapTile::REACH.powi(2)).then_some((column, distance))
        })
    }

    /// Find the nearest column that this session has not drawn yet.
    fn next_new(&self) -> Option<ColumnPos> {
        self.around()
            .filter(|&(column, _)| {
                !self.chart.is_drawn(column)
                    && self.chunks.column(column).is_some()
                    && self.climate.knows(column)
            })
            .min_by(|(_, a), (_, b)| a.total_cmp(b))
            .map(|(column, _)| column)
    }

    /// Go on with the round over everything that has been drawn.
    fn next_old(&mut self) -> Option<ColumnPos> {
        let ready: Vec<_> = self
            .around()
            .map(|(column, _)| column)
            .filter(|&column| {
                self.chart.is_drawn(column)
                    && self.chunks.column(column).is_some()
            })
            .collect();
        let next = self.round.0 % ready.len().max(1);
        self.round.0 = next + 1;
        ready.get(next).copied()
    }
}

#[cfg(test)]
mod tests {
    use voxelith_protocol::{ColumnUnload, TerrainEvent};

    use super::*;
    use crate::tests::Harness;

    impl Harness {
        /// Fill a layer with whatever a rule says about each cell.
        fn fill(
            &mut self,
            pos: ChunkPos,
            block: impl Fn(u8, u8, u8) -> &'static str,
        ) {
            let blocks =
                self.0.world().resource::<ClientContent>().0.blocks.clone();
            let mut storage = ChunkStorage::Uniform(BlockId::AIR);
            for index in (0..32_768).map(LocalIndex) {
                let (x, y, z) = index.xyz();
                let code = block(x, y, z);
                if !code.is_empty() {
                    let id = blocks.id(&format!("base:{code}")).unwrap();
                    storage.set(index, id);
                }
            }
            self.send_layer(pos, storage);
        }

        /// Read one pixel of the map.
        fn pixel(&self, x: i32, z: i32) -> Option<[u8; 3]> {
            let pos = BlockPos(IVec3::new(x, 0, z));
            let chart = self.0.world().resource::<Chart>();
            let tile = chart.tile(pos.column())?;
            MapTile::unpack(tile.pixels()[pos.local().column()])
        }

        /// Collect the columns that went to the server.
        fn surveyed(&mut self) -> Vec<ColumnPos> {
            let world = self.0.world_mut();
            let mut sent = world.resource_mut::<Messages<Survey>>();
            sent.drain().map(|survey| survey.column).collect()
        }
    }

    /// The land looks as it does from above, without the snow of the season on it.
    #[test]
    fn a_column_is_drawn_from_above() {
        let mut session = Harness::bundled(None);
        // The border of this session is 100 cells away, and the player stands in here.
        let column = ColumnPos::new(-1, 1);
        let layer = ChunkPos(IVec3::new(-1, 5, 1));
        session.fill_air_except(layer);
        session.fill(layer, |x, y, z| match (x, y, z) {
            (_, 0..4, _) => "granite",
            // Snow, also with grass in it, hides nothing.
            (0..8, 4, 0..8) => "snow-layer-3",
            (0..8, 4, 8..16) => "sand",
            (8..16, 4..8, 0..8) => "sand",
            (20, 4, 0..8) => "water-fresh",
            (24, 4..14, 0..8) => "water-fresh",
            _ => "",
        });
        session.0.update();
        session.0.update();
        assert!(session.pixel(-1, 34).is_none(), "drawn without a climate");
        session.send_climate(column);
        session.0.update();
        session.0.update();
        assert_eq!(session.surveyed(), [column]);
        let at = |x, z| session.pixel(-32 + x, 32 + z).unwrap();
        let granite = at(4, 28);
        assert_eq!(at(4, 4), granite, "snow is on the map");
        assert_ne!(at(4, 12), granite);
        // The same sand is darker behind a step to the northwest, and lighter on it.
        let light =
            |[r, g, b]: [u8; 3]| u32::from(r) + u32::from(g) + u32::from(b);
        let flat = light(at(4, 12));
        assert!(light(at(8, 4)) > flat, "the step up is not light");
        assert!(light(at(16, 4)) < light(granite), "no shadow behind sand");
        // Shallow water is lighter than deep water, and blue.
        let [shallow, deep] = [at(20, 4), at(24, 4)];
        assert!(light(shallow) > light(deep));
        assert!(shallow[2] > shallow[0]);
        let deep = [shallow, deep].map(|[r, _, b]| b > r);
        assert_eq!(deep, [true; 2]);
    }

    /// A house shows up on the map after a while, and nothing goes out without a change.
    #[test]
    fn changes_reach_the_map_once() {
        let mut session = Harness::bundled(None);
        let corner = IVec2::new(-1, 1);
        for x in -2..0 {
            for z in 0..2 {
                let layer = ChunkPos(IVec3::new(x, 5, z));
                session.fill_air_except(layer);
                // The land in the west is higher, and so there is a slope between the columns.
                let top = if x == -2 { 6 } else { 4 };
                session.fill(
                    layer,
                    |_, y, _| {
                        if y < top { "sand" } else { "" }
                    },
                );
                session.send_climate(layer.column());
            }
        }
        for _ in 0..8 {
            session.0.update();
        }
        // Every column once, the nearest one first, in one frame each.
        let drawn = session.surveyed();
        assert_eq!((drawn.len(), drawn[0].0), (4, corner));
        let round = |session: &mut Harness| {
            for _ in 0..60 {
                session.wait(100);
                session.0.update();
            }
            session.surveyed()
        };
        assert_eq!(round(&mut session), []);
        let before = session.pixel(-5, 40);
        let planks = {
            let content = &session.0.world().resource::<ClientContent>().0;
            content.blocks.id("base:planks").unwrap()
        };
        let roof = BlockPos(IVec3::new(-5, 170, 40));
        session
            .0
            .world_mut()
            .write_message(Harness::edit(roof, planks));
        assert_eq!(round(&mut session), [ColumnPos(corner)]);
        assert_ne!(session.pixel(-5, 40), before);
        // What has left the view stays on the map, and its neighbour keeps its slopes.
        let gone =
            TerrainEvent::Unload(ColumnUnload(ColumnPos(corner - IVec2::X)));
        session.0.world_mut().write_message(gone);
        assert_eq!(round(&mut session), []);
        assert!(session.pixel(-40, 40).is_some());
        // A change beside the missing neighbour still shows, except along its very edge.
        let before = [-32, -20].map(|x| session.pixel(x, 45));
        for x in [-32, -20] {
            let roof = BlockPos(IVec3::new(x, 170, 45));
            let edit = Harness::edit(roof, planks);
            session.0.world_mut().write_message(edit);
        }
        assert_eq!(round(&mut session), [ColumnPos(corner)]);
        let after = [-32, -20].map(|x| session.pixel(x, 45));
        assert_eq!(before[0], after[0]);
        assert_ne!(before[1], after[1]);
        // At the border of the world, a neighbour without any ground keeps nothing old.
        let void = ChunkPos(IVec3::new(corner.x - 1, 5, corner.y));
        session.fill_air_except(void);
        session.fill(void, |_, _, _| "");
        for _ in 0..3 {
            session.0.update();
        }
        round(&mut session);
        let edge = session.pixel(-32, 45);
        let stone = {
            let content = &session.0.world().resource::<ClientContent>().0;
            content.blocks.id("base:granite").unwrap()
        };
        let edit = Harness::edit(BlockPos(IVec3::new(-32, 171, 45)), stone);
        session.0.world_mut().write_message(edit);
        assert_eq!(round(&mut session), [ColumnPos(corner)]);
        assert_ne!(session.pixel(-32, 45), edge);
        // Nobody knows what a damaged layer looks like, so the old picture stays.
        let layer = ChunkPos(IVec3::new(corner.x, 5, corner.y));
        let world = session.0.world_mut();
        world.write_message(TerrainEvent::Damaged(layer));
        assert_eq!(round(&mut session), []);
        assert_eq!(session.pixel(-20, 45), after[1]);
    }
}
