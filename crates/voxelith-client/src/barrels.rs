//! Mirror what is in the barrels of the loaded world, and draw it together with everything that
//! runs into them.
use std::ops::DerefMut;

use bevy::{
    ecs::system::SystemParam,
    platform::collections::{HashMap, HashSet},
    prelude::*,
};
use typed_builder::TypedBuilder;
use voxelith_core::{
    Barrel, BlockDef, BlockId, BlockPos, Content, Duct, Face, ItemId,
    RenderLayer, ShapeBox, Tub, VoxelFace,
};
use voxelith_light::PackedLight;
use voxelith_mesh::{ChunkMeshData, PackedTint, UvRect};
use voxelith_protocol::{BarrelChanged, Runnel};

use crate::{
    ClientAssets, ClientContent, ClientLight, ClientSet, ClientState,
    chunks::{Notes, TerrainQuery},
    models::{CellMesher, CellModel},
    render::{RenderOrigin, Terrain},
    session::SessionResources,
};

pub(crate) struct BarrelPlugin;

impl Plugin for BarrelPlugin {
    /// Draw after lighting and after the origin has settled for this frame.
    fn build(&self, app: &mut App) {
        app.session_resource::<Courses>().add_systems(
            Update,
            (CellModel::<BarrelMesher<'static>>::sync, Courses::follow)
                .after(ClientSet::Present)
                .run_if(in_state(ClientState::Playing)),
        );
    }
}

/// Every barrel in the loaded chunks that is not empty.
pub(crate) type Barrels = Notes<Barrel>;

impl Notes<Barrel> {
    /// Look into a barrel. The empty ones have no note.
    pub(crate) fn at(&self, pos: BlockPos) -> Barrel {
        self.get(pos).copied().unwrap_or_default()
    }

    /// Find the barrel below a station, into which juice runs.
    pub(crate) fn below(
        &self,
        station: BlockPos,
        terrain: &TerrainQuery<'_>,
        content: &Content,
    ) -> Option<Tub> {
        let pos = BlockPos(station.0 - IVec3::Y);
        let def = terrain.target(pos).and_then(|it| content.blocks.def(it));
        let holds = def.and_then(BlockDef::barrel)?;
        let barrel = self.at(pos);
        Some(Tub { barrel, holds })
    }

    /// Take over what is in a barrel now, if there is one.
    pub(crate) fn update(
        this: &mut impl DerefMut<Target = Self>,
        BarrelChanged { pos, barrel }: BarrelChanged,
        block: Option<BlockId>,
        content: &Content,
    ) {
        let def = block.and_then(|block| content.blocks.def(block));
        if def.and_then(BlockDef::barrel).is_none() {
            tracing::debug!("ignored {barrel:?} at {pos:?}");
        } else if barrel.is_empty() {
            Self::forget(this, pos);
        } else {
            Self::set(this, pos, barrel);
        }
    }
}

/// Everything that decides how a barrel looks beyond its block.
#[derive(Clone, Copy, Debug, PartialEq, TypedBuilder)]
struct Look {
    block: BlockId,
    #[builder(default)]
    liquid: Option<ItemId>,
    liters: u16,
    #[builder(default)]
    goods: Option<ItemId>,
    sealed: bool,
    light: PackedLight,
}

/// Draw the liquid in a barrel with whatever floats on it, or else its lid.
#[derive(SystemParam)]
struct BarrelMesher<'w> {
    content: Res<'w, ClientContent>,
    light: Res<'w, ClientLight>,
    terrain: TerrainQuery<'w>,
    assets: Res<'w, ClientAssets>,
    meshes: ResMut<'w, Assets<Mesh>>,
}

/// Everything that it takes to draw liquid on its way.
#[derive(SystemParam)]
struct Painter<'w> {
    content: Res<'w, ClientContent>,
    assets: Res<'w, ClientAssets>,
    light: Res<'w, ClientLight>,
    terrain: Res<'w, Terrain>,
    land: TerrainQuery<'w>,
    origin: Res<'w, RenderOrigin>,
    meshes: ResMut<'w, Assets<Mesh>>,
    courses: ResMut<'w, Courses>,
}

impl BarrelMesher<'_> {
    /// The inside of a barrel, from the staves on one side to those on the other.
    const INSIDE: [u8; 2] = [3, 13];
    /// The lowest and the highest surface in pixels, for one liter and for a full barrel. The
    /// lowest is far above the bottom, or nobody could see it past the staves.
    const DEPTH: [f32; 2] = [7., 15.];
    /// The top of the lid.
    const LID: u8 = 15;
    /// So far above the liquid something floats that soaks in it.
    const FLOATS: f32 = 0.25;

    /// Look up the picture of an item in the world, or else the one in the bags.
    fn picture(&self, item: ItemId) -> Option<[UvRect; 6]> {
        let def = self.content.0.items.def(item)?;
        let model = def.model.as_ref();
        let block = def.block.and_then(|id| self.content.0.blocks.def(id));
        let top = Face::Up as usize;
        let own = model.map(|model| &model.textures);
        let own = own.or_else(|| block.map(|def| &def.art.textures));
        let path = own.and_then(|it| it.get(top)).map(|it| it.path());
        let path = path.unwrap_or(&def.texture);
        self.assets.atlas.find(path).map(|uv| [uv; 6])
    }

    /// Build one flat square that faces up, at a height with a fraction.
    fn sheet(
        [from, to]: [u8; 2],
        height: f32,
        uvs: &[UvRect; 6],
        light: PackedLight,
    ) -> ChunkMeshData {
        let bounds = ShapeBox {
            min: [from, 0, from],
            max: [to, 1, to],
        };
        let face = VoxelFace {
            face: Face::Up,
            bounds,
        };
        let white = PackedTint::from([1.; 3]);
        let mut data = ChunkMeshData::of_faces([(face, white)], uvs, light);
        for [_, y, _] in &mut data.positions {
            *y = height / 16.;
        }
        data
    }

    /// Build everything inside of a barrel that somebody can see.
    fn build(&self, look: &Look) -> Option<ChunkMeshData> {
        let def = self.content.0.blocks.def(look.block)?;
        if look.sealed {
            let textures = def.art.textures.each_ref();
            let uvs = textures.map(|it| self.assets.atlas.uv(it.path()));
            let lid = f32::from(Self::LID);
            return Some(Self::sheet(Self::INSIDE, lid, &uvs, look.light));
        }
        let [lowest, highest] = Self::DEPTH;
        let holds = f32::from(def.barrel()?.max(1));
        let share = f32::from(look.liters) / holds;
        let surface = lowest + (highest - lowest) * share.min(1.);
        let mut data = ChunkMeshData::default();
        if let Some(uvs) = look.liquid.and_then(|it| self.picture(it)) {
            data = Self::sheet(Self::INSIDE, surface, &uvs, look.light);
        }
        if let Some(uvs) = look.goods.and_then(|it| self.picture(it)) {
            // Somewhat smaller than the barrel, so that the liquid shows all around.
            let raft =
                Self::sheet([5, 11], surface + Self::FLOATS, &uvs, look.light);
            data.append(raft);
        }
        Some(data)
    }
}

impl CellMesher for BarrelMesher<'static> {
    type Note = Barrel;
    type Look = Look;

    /// Look into one barrel.
    fn look(
        this: &BarrelMesher<'_>,
        pos: BlockPos,
        barrel: &Barrel,
    ) -> Option<Look> {
        let block = this.terrain.target(pos)?;
        this.content.0.blocks.def(block)?.barrel()?;
        Some(
            Look::builder()
                .block(block)
                .liquid(barrel.liquid.map(|it| it.item))
                .liters(barrel.liters())
                .goods(barrel.goods.map(|it| it.item))
                .sealed(barrel.sealed.is_some())
                .light(this.light.sample(pos))
                .build(),
        )
    }

    /// Upload the surface or the lid.
    fn draw(this: &mut BarrelMesher<'_>, look: &Look) -> Handle<Mesh> {
        let data = this.build(look);
        data.map(|data| this.meshes.add(Terrain::mesh(data)))
            .unwrap_or_default()
    }
}

/// The surface and the sides of a liquid, in a cell itself or in the one below.
type Faces = HashSet<(VoxelFace, i32)>;

/// The liquid in one cell of a gutter, and below its end.
struct Course {
    pos: BlockPos,
    faces: Faces,
}

/// Every cell with a liquid on its way, each drawn once, however many ways go through it.
#[derive(Resource, Default)]
struct Courses {
    drawn: HashMap<(BlockPos, ItemId), (Faces, Entity)>,
}

impl Course {
    /// The groove of a gutter and the surface in it, in pixels.
    const GROOVE: [u8; 2] = [5, 11];
    const SURFACE: u8 = 7;
    /// The sides of a stream that falls.
    const STREAM: [u8; 2] = [7, 9];

    /// List the four sides of a stream between two heights.
    fn stream(from: u8, to: u8) -> impl Iterator<Item = VoxelFace> {
        let [near, far] = Self::STREAM;
        let bounds = ShapeBox {
            min: [near, from, near],
            max: [far, to, far],
        };
        let sides = [Face::North, Face::South, Face::West, Face::East];
        sides
            .into_iter()
            .map(move |face| VoxelFace { face, bounds })
    }

    /// Follow the way of a liquid from cell to cell. Nobody sees it inside of a pipe.
    fn along(
        way: &[BlockPos],
        duct: impl Fn(BlockPos) -> Option<Duct>,
    ) -> Vec<Self> {
        let [near, far] = Self::GROOVE;
        let mut courses = Vec::new();
        for (index, &pos) in way.iter().enumerate() {
            let before = index.checked_sub(1).and_then(|it| way.get(it));
            let after = way.get(index + 1);
            let mut faces = Faces::default();
            let Some(duct) = duct(pos) else { continue };
            if duct == Duct::Gutter {
                let mut surface = |min: [u8; 2], max: [u8; 2]| {
                    let bounds = ShapeBox {
                        min: [min[0], Self::SURFACE - 1, min[1]],
                        max: [max[0], Self::SURFACE, max[1]],
                    };
                    let face = Face::Up;
                    faces.insert((VoxelFace { face, bounds }, 0));
                };
                surface([near; 2], [far; 2]);
                for next in before.into_iter().chain(after) {
                    match (next.0 - pos.0).to_array() {
                        [1, 0, 0] => surface([far, near], [16, far]),
                        [-1, 0, 0] => surface([0, near], [near, far]),
                        [0, 0, 1] => surface([near, far], [far, 16]),
                        [0, 0, -1] => surface([near, 0], [far, near]),
                        _ => {},
                    }
                }
                // It has come down from above.
                if before.is_some_and(|it| it.0.y > pos.0.y) {
                    let sides = Self::stream(Self::SURFACE, 16);
                    faces.extend(sides.map(|side| (side, 0)));
                }
            }
            if duct == Duct::OpenTap {
                faces.extend(Self::stream(0, 3).map(|side| (side, 0)));
            }
            // The last cell stands above a barrel, into which it runs.
            if after.is_none() {
                let sides = Self::stream(2, 16);
                faces.extend(sides.map(|side| (side, -1)));
            }
            courses.push(Self { pos, faces });
        }
        courses
    }

    /// Build the mesh of one cell.
    fn mesh(
        faces: &Faces,
        uvs: &[UvRect; 6],
        light: PackedLight,
    ) -> ChunkMeshData {
        let mut data = ChunkMeshData::default();
        let white = PackedTint::from([1.; 3]);
        for (face, down) in faces {
            let mut side =
                ChunkMeshData::of_faces([(*face, white)], uvs, light);
            for [_, y, _] in &mut side.positions {
                *y += *down as f32;
            }
            data.append(side);
        }
        data
    }
}

impl Courses {
    /// Gather what shows of all ways in each cell. Many of them can share a gutter.
    fn gather<'a>(
        runnels: impl Iterator<Item = &'a Runnel>,
        duct: impl Fn(BlockPos) -> Option<Duct>,
    ) -> HashMap<(BlockPos, ItemId), Faces> {
        let mut wanted: HashMap<_, Faces> = HashMap::default();
        for runnel in runnels {
            for course in Course::along(&runnel.way, &duct) {
                if !course.faces.is_empty() {
                    let cell = (course.pos, runnel.liquid);
                    wanted.entry(cell).or_default().extend(course.faces);
                }
            }
        }
        wanted
    }

    /// Draw the cells where something has begun to run or runs another way, and clear those
    /// that have run dry.
    // ponytail: a stream keeps the light of its first moment, look again if lamps matter there.
    fn follow(
        mut commands: Commands<'_, '_>,
        runnels: Query<'_, '_, Ref<'_, Runnel>>,
        mut gone: RemovedComponents<'_, '_, Runnel>,
        painter: Painter<'_>,
    ) {
        let Painter {
            content,
            assets,
            light,
            terrain,
            land,
            origin,
            mut meshes,
            mut courses,
        } = painter;
        let gone = gone.read().count() > 0;
        // A way can arrive ahead of the land around it, and stay longer.
        let news = land.chunks.is_changed();
        if !gone && !runnels.iter().any(|it| news || it.is_changed()) {
            return;
        }
        let content = &content.0;
        let duct = |pos| content.blocks.def(land.target(pos)?)?.duct();
        let ways = runnels.iter().map(Ref::into_inner);
        let mut wanted = Self::gather(ways, duct);
        courses.drawn.retain(|cell, (faces, piece)| {
            let same = wanted.get(cell) == Some(faces);
            if same {
                wanted.remove(cell);
            } else {
                commands.entity(*piece).try_despawn();
            }
            same
        });
        for ((pos, liquid), faces) in wanted {
            let Some(def) = content.items.def(liquid) else {
                continue;
            };
            let uvs = [assets.atlas.uv(&def.texture); 6];
            let data = Course::mesh(&faces, &uvs, light.sample(pos));
            let mesh = Mesh3d(meshes.add(Terrain::mesh(data)));
            let layer = RenderLayer::Opaque;
            let piece = terrain.spawn(&mut commands, &origin, pos, layer, mesh);
            courses.drawn.insert((pos, liquid), (faces, piece));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use bevy::ecs::system::RunSystemOnce;

    use super::*;
    use crate::tests::Harness;
    use voxelith_core::{CellNote, ChunkPos, ChunkStorage, LocalIndex};
    use voxelith_protocol::{BlockChanged, ChunkData, TerrainEvent};

    /// Every barrel shows its liquid as high as it stands with its goods on top, or its lid
    /// instead of both.
    #[test]
    fn barrels_show_what_is_in_them() {
        let mut session = Harness::bundled(None);
        let content =
            Arc::clone(&session.0.world().resource::<ClientContent>().0);
        let block = content.blocks.id("base:barrel").unwrap();
        let stack = |code: &str, count| {
            session.stack(&format!("base:{code}"), count).unwrap()
        };
        let barrel = Barrel::builder()
            .liquid(Some(stack("liquid-lime-water", 25)))
            .goods(Some(stack("raw-hide", 3)))
            .build();
        let chunk = ChunkPos(IVec3::ZERO);
        let index = LocalIndex(5);
        let pos = chunk.block(index);
        let data = ChunkData::builder()
            .pos(chunk)
            .cells(ChunkStorage::Uniform(block).into())
            .notes([(index, CellNote::Barrel(barrel))].into())
            .tended(default())
            .farms(default())
            .build();
        let world = session.0.world_mut();
        world.write_message(TerrainEvent::Data(data));
        session.0.update();
        let world = session.0.world_mut();
        assert_eq!(world.resource::<Barrels>().at(pos), barrel);
        let heights = |world: &mut World, barrel: Barrel| {
            let look = move |mesher: BarrelMesher<'_>| {
                let look = BarrelMesher::look(&mesher, pos, &barrel).unwrap();
                let data = mesher.build(&look).unwrap();
                let heights = data.positions.iter().step_by(4);
                heights.map(|it| it[1] * 16.).collect::<Vec<_>>()
            };
            world.run_system_once(look).unwrap()
        };
        let [surface, raft] = heights(world, barrel)[..] else {
            panic!("expected liquid and goods");
        };
        assert!((surface - 11.).abs() < 0.01 && raft > surface);
        let sealed = Barrel {
            sealed: Some(0),
            ..barrel
        };
        assert_eq!(heights(world, sealed), [15.]);
        let news = BarrelChanged {
            pos,
            barrel: sealed,
        };
        world.write_message(TerrainEvent::Barrel(news));
        session.0.update();
        let world = session.0.world_mut();
        assert_eq!(world.resource::<Barrels>().at(pos), sealed);
        let news = BarrelChanged {
            pos,
            barrel: Barrel::default(),
        };
        world.write_message(TerrainEvent::Barrel(news));
        session.0.update();
        assert_eq!(session.0.world().resource::<Barrels>().iter().count(), 0);
    }

    /// A stream shows as soon as both its way and the gutter are there, whichever comes first,
    /// and goes with either of them.
    #[test]
    fn streams_wait_for_their_gutters() {
        let mut session = Harness::bundled(None);
        let content =
            Arc::clone(&session.0.world().resource::<ClientContent>().0);
        let gutter = content.blocks.id("base:gutter").unwrap();
        let liquid = content.items.id("base:liquid-water").unwrap();
        let chunk = ChunkPos(IVec3::ZERO);
        let data = ChunkData::builder()
            .pos(chunk)
            .cells(ChunkStorage::Uniform(BlockId::AIR).into())
            .notes(default())
            .tended(default())
            .farms(default())
            .build();
        let pos = chunk.block(LocalIndex(5));
        let way = vec![pos];
        let world = session.0.world_mut();
        world.write_message(TerrainEvent::Data(data));
        let stream = world.spawn(Runnel { liquid, way }).id();
        let drawn = |session: &mut Harness| {
            session.0.update();
            session.0.world().resource::<Courses>().drawn.len()
        };
        assert_eq!(drawn(&mut session), 0);
        for (block, count) in [(gutter, 1), (BlockId::AIR, 0), (gutter, 1)] {
            let edit = BlockChanged {
                pos,
                cell: block.into(),
            };
            let news = TerrainEvent::Edit(edit);
            session.0.world_mut().write_message(news);
            assert_eq!(drawn(&mut session), count);
        }
        session.0.world_mut().despawn(stream);
        assert_eq!(drawn(&mut session), 0);
    }

    /// The liquid turns with the gutter, shows where it falls, and hides in a pipe.
    #[test]
    fn a_course_follows_its_way() {
        let cell = |x, y, z| BlockPos(IVec3::new(x, y, z));
        let way = [cell(0, 5, 0), cell(1, 5, 0), cell(1, 5, 1), cell(1, 4, 1)];
        let duct = |pos: BlockPos| {
            Some(if pos.0.y == 5 {
                Duct::Gutter
            } else {
                Duct::Pipe
            })
        };
        let courses = Course::along(&way, duct);
        let faces: Vec<_> = courses.iter().map(|it| it.faces.len()).collect();
        // The middle with one or two arms, and the stream below the pipe.
        assert_eq!(faces, [2, 3, 2, 4]);
        assert!(courses[3].faces.iter().all(|(_, down)| *down == -1));
        // A tap runs straight into the barrel below it.
        let tap = Course::along(&way[..1], |_| Some(Duct::OpenTap));
        assert_eq!(tap[0].faces.len(), 8);
        // Whatever comes down into a gutter shows above it.
        let down = [cell(0, 5, 0), cell(0, 4, 0)];
        let down = Course::along(&down, |_| Some(Duct::Gutter));
        assert_eq!(down[1].faces.len(), 1 + 4 + 4);
        // Two ways through the same gutters draw each cell once, with the arms of both.
        let runnel = |way: &[BlockPos]| Runnel {
            liquid: ItemId(1),
            way: way.to_vec(),
        };
        let other = [way[0], way[1], cell(2, 5, 0)];
        let both = [runnel(&way), runnel(&other)];
        let cells = Courses::gather(both.iter(), duct);
        assert_eq!(cells.len(), 5);
        assert_eq!(cells[&(way[0], ItemId(1))].len(), 2);
        assert_eq!(cells[&(way[1], ItemId(1))].len(), 4);
    }
}
