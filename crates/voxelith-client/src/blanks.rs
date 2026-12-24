//! Mirror the blanks of the loaded world and draw each one voxel by voxel.
use std::collections::BTreeMap;

use bevy::{
    ecs::system::SystemParam,
    platform::collections::{HashMap, HashSet},
    prelude::*,
};
use voxelith_core::{
    Blank, BlockDef, BlockId, BlockPos, CELL_COUNT, ChunkCells, ChunkPos,
    Content, LocalIndex, Pattern, RenderLayer,
};
use voxelith_mesh::{ChunkMeshData, PackedTint};
use voxelith_protocol::BlankChanged;

use crate::{
    ClientAssets, ClientContent, ClientLight, ClientSet, ClientState,
    render::{RenderOrigin, Terrain},
};

pub(crate) struct BlankPlugin;

impl Plugin for BlankPlugin {
    /// Draw after lighting and after the origin has settled for this frame.
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            BlankModel::sync
                .after(ClientSet::Present)
                .run_if(in_state(ClientState::Playing)),
        );
    }
}

/// A blank with the work on it. Without any work it is whole and has no shape yet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LiveBlank {
    pub block: BlockId,
    pub work: Option<Blank>,
}

impl LiveBlank {
    /// The shape is open until the first strike.
    pub(crate) fn is_whole(&self) -> bool {
        self.work.is_none_or(|blank| blank.is_whole())
    }
}

/// Every blank in the loaded chunks.
#[derive(Resource, Default)]
pub(crate) struct Blanks(HashMap<BlockPos, LiveBlank>);

impl Blanks {
    /// Look up the blank in a cell.
    pub(crate) fn get(&self, pos: BlockPos) -> Option<LiveBlank> {
        self.0.get(&pos).copied()
    }

    /// Find the blanks of a new layer, whose snapshot lists only the ones with a shape.
    pub(crate) fn load(
        &mut self,
        chunk: ChunkPos,
        cells: &ChunkCells,
        started: &BTreeMap<LocalIndex, Blank>,
        content: &Content,
    ) {
        self.unload(chunk);
        let blocks = &content.blocks;
        // Hardly any layer contains one, and the palette tells.
        if !cells
            .storage
            .palette()
            .iter()
            .any(|&id| blocks.is_blank(id))
        {
            return;
        }
        for index in (0..CELL_COUNT as u16).map(LocalIndex) {
            let block = cells.get(index);
            if blocks.is_blank(block) {
                let pos = chunk.block(index);
                self.0.insert(pos, LiveBlank { block, work: None });
                if let Some(&blank) = started.get(&index) {
                    self.update(BlankChanged { pos, blank }, content);
                }
            }
        }
    }

    /// Follow a new block. A blank always starts whole.
    pub(crate) fn edit(
        &mut self,
        pos: BlockPos,
        block: BlockId,
        def: &BlockDef,
    ) {
        if def.knapping {
            self.0.insert(pos, LiveBlank { block, work: None });
        } else {
            self.0.remove(&pos);
        }
    }

    /// Take over the progress on a known blank. Labels rely on the name of its piece.
    pub(crate) fn update(
        &mut self,
        BlankChanged { pos, blank }: BlankChanged,
        content: &Content,
    ) {
        match self.0.get_mut(&pos) {
            Some(live) if content.items.def(blank.output).is_some() => {
                live.work = Some(blank);
            },
            _ => tracing::debug!("ignored {blank:?} at {pos:?}"),
        }
    }

    /// Forget a layer that leaves the view.
    pub(crate) fn unload(&mut self, chunk: ChunkPos) {
        self.0.retain(|pos, _| pos.chunk() != chunk);
    }
}

/// The model of one blank together with the state that it shows.
#[derive(Component)]
struct BlankModel {
    pos: BlockPos,
    shown: (LiveBlank, u8),
}

/// What the voxels of a blank are made of.
#[derive(SystemParam)]
struct Stonework<'w> {
    content: Res<'w, ClientContent>,
    assets: Res<'w, ClientAssets>,
    meshes: ResMut<'w, Assets<Mesh>>,
}

impl Stonework<'_> {
    // Linear factors for the pale texture. Two tones make the voxels countable.
    const KEPT: [[f32; 3]; 2] = [[0.47; 3], [0.57; 3]];
    const WASTE: [[f32; 3]; 2] = [[1., 0.32, 0.05], [0.83, 0.26, 0.04]];

    /// Upload the voxels that are left, with everything that has to go in orange.
    fn mesh(
        &mut self,
        (LiveBlank { block, work }, level): (LiveBlank, u8),
    ) -> Handle<Mesh> {
        let content = &self.content.0;
        // A pack without this pattern still shows what is left of the blank.
        let pattern =
            work.and_then(|blank| content.patterns.get(block, blank.output));
        let voxels = work.map_or(Pattern::WHOLE, |blank| blank.voxels);
        let def = content.blocks.def(block).expect("registered blank");
        let uvs = def
            .textures
            .each_ref()
            .map(|t| self.assets.atlas.uv(t.path()));
        let data = ChunkMeshData::of_layer(&voxels, &uvs, level, |x, z| {
            let waste = pattern.is_some_and(|p| p.is_waste(&voxels, (x, z)));
            let tones = if waste { Self::WASTE } else { Self::KEPT };
            let [even, odd] = tones;
            PackedTint::from(if (x + z) % 2 == 0 { even } else { odd })
        });
        self.meshes.add(Terrain::mesh(data))
    }
}

impl BlankModel {
    /// Keep one model on every blank and rebuild it only for a visible change.
    fn sync(
        mut commands: Commands<'_, '_>,
        blanks: Res<'_, Blanks>,
        (light, origin, terrain): (
            Res<'_, ClientLight>,
            Res<'_, RenderOrigin>,
            Res<'_, Terrain>,
        ),
        mut stonework: Stonework<'_>,
        mut models: Query<'_, '_, (Entity, &mut Self, &mut Mesh3d)>,
        mut missing: Local<'_, HashSet<BlockPos>>,
    ) {
        missing.extend(blanks.0.keys());
        for (entity, mut model, mut mesh) in &mut models {
            let pos = model.pos;
            let Some(blank) = blanks.get(pos) else {
                commands.entity(entity).despawn();
                continue;
            };
            missing.remove(&pos);
            let next = (blank, light.sample(pos));
            if model.shown != next {
                model.shown = next;
                mesh.0 = stonework.mesh(next);
            }
        }
        for pos in missing.drain() {
            let blank = blanks.get(pos).expect("listed blank");
            let shown = (blank, light.sample(pos));
            let mesh = Mesh3d(stonework.mesh(shown));
            let layer = RenderLayer::Opaque;
            let model = terrain.spawn(&mut commands, &origin, pos, layer, mesh);
            commands.entity(model).insert(Self { pos, shown });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Harness;
    use voxelith_core::{ChunkStorage, ItemId};
    use voxelith_protocol::{
        BlockChanged, ChunkData, ChunkUnload, TerrainEvent,
    };

    impl LiveBlank {
        /// The shipped blank on its way to the head of an axe, whole or without a corner.
        pub(crate) fn axe(content: &Content, struck: bool) -> Self {
            let block = content.blocks.id("base:stone-blank").unwrap();
            let output = content.items.id("base:stone-axe-head").unwrap();
            let mut voxels = Pattern::WHOLE;
            if struck {
                let pattern = content.patterns.get(block, output).unwrap();
                voxels = pattern.strike(voxels, (3, 3)).unwrap();
            }
            let work = Some(Blank { output, voxels });
            Self { block, work }
        }
    }

    /// A session with one layer whose blanks lie at both ends of the storage order.
    struct Yard {
        session: Harness,
        block: BlockId,
        work: Blank,
    }

    impl Yard {
        const CHUNK: ChunkPos = ChunkPos(IVec3::new(-1, 5, 2));
        const FIRST: LocalIndex = LocalIndex(0);
        const LAST: LocalIndex = LocalIndex(CELL_COUNT as u16 - 1);

        /// Stream a layer with a whole blank and one that has lost a corner.
        fn new() -> Self {
            let mut session = Harness::bundled(None);
            let world = session.0.world_mut();
            let content = &world.resource::<ClientContent>().0;
            let LiveBlank { block, work } = LiveBlank::axe(content, true);
            let work = work.unwrap();
            let mut cells = ChunkStorage::Uniform(BlockId::AIR);
            for index in [Self::FIRST, Self::LAST] {
                cells.set(index, block);
            }
            world.write_message(TerrainEvent::Data(ChunkData {
                pos: Self::CHUNK,
                cells: cells.into(),
                // The second entry names a cell without any blank.
                blanks: BTreeMap::from([
                    (Self::LAST, work),
                    (LocalIndex(77), work),
                ]),
            }));
            session.0.update();
            Self {
                session,
                block,
                work,
            }
        }

        /// Deliver one change and draw a frame.
        fn send(&mut self, event: TerrainEvent) {
            self.session.0.world_mut().write_message(event);
            self.session.0.update();
        }

        /// Put another block into a cell of the layer.
        fn put(&mut self, index: LocalIndex, block: BlockId) {
            self.send(TerrainEvent::Edit(BlockChanged {
                pos: Self::CHUNK.block(index),
                cell: block.into(),
            }));
        }

        /// Read the mirror in the order of the cells.
        fn blanks(&self) -> Vec<(LocalIndex, Option<Blank>)> {
            let blanks = &self.session.0.world().resource::<Blanks>().0;
            let mut list: Vec<_> = blanks
                .iter()
                .map(|(pos, live)| {
                    assert_eq!(pos.chunk(), Self::CHUNK);
                    assert_eq!(live.block, self.block);
                    (pos.local(), live.work)
                })
                .collect();
            list.sort_by_key(|(index, _)| *index);
            list
        }

        /// Find the model on a cell and count its corners.
        fn model(
            &mut self,
            index: LocalIndex,
        ) -> Option<(Entity, Handle<Mesh>, usize, Vec3)> {
            let pos = Self::CHUNK.block(index);
            let world = self.session.0.world_mut();
            let mut models =
                world.query::<(Entity, &BlankModel, &Mesh3d, &Transform)>();
            let mut found = models
                .iter(world)
                .filter(|(_, model, ..)| model.pos == pos)
                .map(|(id, _, mesh, at)| (id, mesh.0.clone(), at.translation));
            let (id, handle, at) = found.next()?;
            assert!(found.next().is_none(), "two models on {pos:?}");
            let corners = world
                .resource::<Assets<Mesh>>()
                .get(&handle)
                .unwrap()
                .count_vertices();
            Some((id, handle, corners, at))
        }
    }

    /// Snapshots, single edits, progress and unloads keep the list exact.
    #[test]
    fn mirror_follows_the_terrain_stream() {
        let mut yard = Yard::new();
        let work = yard.work;
        assert_eq!(
            yard.blanks(),
            [(Yard::FIRST, None), (Yard::LAST, Some(work))]
        );
        let live = |yard: &Yard, index| {
            let pos = Yard::CHUNK.block(index);
            yard.session.0.world().resource::<Blanks>().get(pos)
        };
        assert!(live(&yard, Yard::FIRST).unwrap().is_whole());
        assert!(!live(&yard, Yard::LAST).unwrap().is_whole());
        assert_eq!(live(&yard, LocalIndex(77)), None);
        // A choice alone does not touch the voxels.
        let chosen = Blank {
            voxels: Pattern::WHOLE,
            ..work
        };
        for index in [Yard::FIRST, LocalIndex(5)] {
            let pos = Yard::CHUNK.block(index);
            yard.send(TerrainEvent::Blank(BlankChanged { pos, blank: chosen }));
        }
        assert!(live(&yard, Yard::FIRST).unwrap().is_whole());
        assert_eq!(
            yard.blanks(),
            [(Yard::FIRST, Some(chosen)), (Yard::LAST, Some(work))]
        );
        yard.put(Yard::LAST, BlockId::AIR);
        yard.put(LocalIndex(9), yard.block);
        assert_eq!(
            yard.blanks(),
            [(Yard::FIRST, Some(chosen)), (LocalIndex(9), None)]
        );
        // A new snapshot replaces everything that an older one said.
        let snapshot =
            Harness::layer(Yard::CHUNK, ChunkStorage::Uniform(BlockId::AIR));
        yard.send(snapshot);
        assert!(yard.blanks().is_empty());
        yard.put(Yard::FIRST, yard.block);
        yard.send(TerrainEvent::Unload(ChunkUnload { pos: Yard::CHUNK }));
        assert!(yard.blanks().is_empty());
    }

    /// Each blank has one model that changes with its voxels, its shape and its light only.
    #[test]
    fn models_show_the_current_work() {
        let mut yard = Yard::new();
        let (first, whole, corners, at) = yard.model(Yard::FIRST).unwrap();
        // A hundred tops and forty sides.
        assert_eq!(corners, 4 * 140);
        let world = yard.session.0.world();
        let origin = world.resource::<RenderOrigin>().0;
        let pos = Yard::CHUNK.block(Yard::FIRST);
        assert_eq!(at, (pos.0 - origin).as_vec3());
        // One corner less removes one top and leaves the length of the rim as it was.
        let (last, _, corners, _) = yard.model(Yard::LAST).unwrap();
        assert_ne!(first, last);
        assert_eq!(corners, 4 * 139);
        yard.session.0.update();
        assert_eq!(yard.model(Yard::FIRST).unwrap().1, whole);

        // The choice of a shape only repaints the same voxels.
        let chosen = Blank {
            voxels: Pattern::WHOLE,
            ..yard.work
        };
        yard.send(TerrainEvent::Blank(BlankChanged { pos, blank: chosen }));
        let (same, painted, corners, _) = yard.model(Yard::FIRST).unwrap();
        assert_eq!((same, corners), (first, 4 * 140));
        assert_ne!(painted, whole);
        yard.send(TerrainEvent::Blank(BlankChanged {
            pos,
            blank: yard.work,
        }));
        let (same, struck, corners, _) = yard.model(Yard::FIRST).unwrap();
        assert_eq!((same, corners), (first, 4 * 139));
        assert_ne!(struck, painted);

        // Another block or another world view removes the model with the blank.
        yard.put(Yard::FIRST, BlockId::AIR);
        assert!(yard.model(Yard::FIRST).is_none());
        assert_eq!(yard.model(Yard::LAST).unwrap().0, last);
        yard.send(TerrainEvent::Unload(ChunkUnload { pos: Yard::CHUNK }));
        assert!(yard.model(Yard::LAST).is_none());
    }

    /// The model stays on its block when the origin moves, and follows the light of its cell.
    #[test]
    fn models_follow_the_origin_and_the_light() {
        let mut yard = Yard::new();
        let pos = Yard::CHUNK.block(Yard::FIRST);
        let (entity, mesh, _, before) = yard.model(Yard::FIRST).unwrap();
        let shift = IVec3::new(4096, 0, -4096);
        yard.session
            .0
            .world_mut()
            .resource_mut::<crate::Motion>()
            .pose
            .position += shift.as_dvec3();
        yard.session.0.update();
        let origin = yard.session.0.world().resource::<RenderOrigin>().0;
        let (same, unchanged, _, after) = yard.model(Yard::FIRST).unwrap();
        assert_eq!((same, unchanged), (entity, mesh.clone()));
        assert_ne!(after, before);
        assert_eq!(after, (pos.0.as_dvec3() - origin.as_dvec3()).as_vec3());

        // An unlit column counts as open sky, so a roof has to darken the blank.
        yard.session.fill_air_except(Yard::CHUNK);
        let granite = {
            let content = &yard.session.0.world().resource::<ClientContent>().0;
            content.blocks.id("base:granite").unwrap()
        };
        yard.session.0.update();
        yard.session.light(Yard::CHUNK.0.xz());
        for corner in ChunkPos::column_neighborhood(Yard::CHUNK.0.xz()) {
            for layer in ChunkPos::column_layers(corner) {
                if layer.0.y == Yard::CHUNK.0.y + 1 {
                    let stone = ChunkStorage::Uniform(granite);
                    yard.session.send_layer(layer, stone);
                }
            }
        }
        yard.session.settle();
        let light = yard.session.0.world().resource::<ClientLight>();
        assert!(light.sample(pos) < 15);
        assert_ne!(yard.model(Yard::FIRST).unwrap().1, mesh);
    }

    /// A pack without the pattern still shows what is left, but the piece must have a name.
    #[test]
    fn foreign_shapes_are_checked() {
        let mut yard = Yard::new();
        let pos = Yard::CHUNK.block(Yard::FIRST);
        let content = &yard.session.0.world().resource::<ClientContent>().0;
        let axe = content.items.id("base:stone-axe").unwrap();
        assert!(content.patterns.get(yard.block, axe).is_none());
        for (output, corners) in [(ItemId(9999), 140), (axe, 139)] {
            let blank = Blank {
                output,
                ..yard.work
            };
            yard.send(TerrainEvent::Blank(BlankChanged { pos, blank }));
            assert_eq!(yard.model(Yard::FIRST).unwrap().2, 4 * corners);
            let live = yard.session.0.world().resource::<Blanks>().get(pos);
            let known = (corners == 139).then_some(blank);
            assert_eq!(live.unwrap().work, known);
        }
    }

    /// The mesh of a chunk leaves room for the model.
    #[test]
    fn chunk_meshes_leave_blanks_out() {
        let session = Harness::bundled(None);
        let world = session.0.world();
        let blocks = &world.resource::<ClientContent>().0.blocks;
        let tables = world.resource::<ClientAssets>().atlas.tables(blocks);
        for (id, def) in blocks.iter().skip(1) {
            let mesh = &tables.blocks[usize::from(id.0)];
            assert_eq!(mesh.is_none(), def.knapping, "{}", def.code);
        }
    }
}
