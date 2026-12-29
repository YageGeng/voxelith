//! Mirror the blanks of the loaded world and draw each one voxel by voxel.
use std::{collections::BTreeMap, ops::DerefMut};

use bevy::{
    ecs::system::SystemParam, math::U8Vec3, platform::collections::HashSet,
    prelude::*,
};
use voxelith_core::{
    Blank, BlockDef, BlockId, BlockPos, CELL_COUNT, ChunkCells, Content,
    LocalIndex, Pattern, RenderLayer, ShapeBox, VoxelFace, VoxelLayer, Work,
};
use voxelith_mesh::{ChunkMeshData, PackedTint};
use voxelith_protocol::BlankChanged;

use crate::{
    ClientAssets, ClientContent, ClientLight, ClientSet, ClientState,
    WorldCamera,
    chunks::Notes,
    render::{RenderOrigin, Terrain},
};

pub(crate) struct BlankPlugin;

impl Plugin for BlankPlugin {
    /// Draw after lighting and after the origin has settled for this frame.
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (BlankModel::sync, Framed::fade)
                .chain()
                .after(ClientSet::Present)
                .run_if(in_state(ClientState::Playing)),
        );
    }
}

/// A blank, for which a player first chooses a shape and then works on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LiveBlank {
    pub block: BlockId,
    /// Nothing before the choice of a shape.
    pub progress: Option<Blank>,
}

impl LiveBlank {
    /// Find the blanks of a new layer, whose snapshot lists only the ones with a shape.
    pub(crate) fn layer(
        cells: &ChunkCells,
        started: &BTreeMap<LocalIndex, Blank>,
        content: &Content,
    ) -> BTreeMap<LocalIndex, Self> {
        let is_blank = |id| content.blocks.work(id).is_some();
        // Hardly any layer contains one, and the palette tells.
        if !cells.storage.palette().iter().any(|&id| is_blank(id)) {
            return BTreeMap::new();
        }
        (0..CELL_COUNT as u16)
            .map(LocalIndex)
            .map(|index| (index, cells.get(index)))
            .filter(|&(_, block)| is_blank(block))
            .map(|(index, block)| {
                // Labels rely on the name of the piece.
                let progress = started
                    .get(&index)
                    .copied()
                    .filter(|blank| content.items.def(blank.output).is_some());
                (index, Self { block, progress })
            })
            .collect()
    }

    /// Go on with this much work on the same block.
    fn with(self, blank: Blank) -> Self {
        Self {
            progress: Some(blank),
            ..self
        }
    }

    /// Look up the chosen shape for the work so far. A pack can lack the pattern.
    pub(crate) fn pattern(
        self,
        content: &Content,
    ) -> Option<(Blank, &Pattern)> {
        let blank = self.progress?;
        Some((blank, content.patterns.get(self.block, blank.output)?))
    }

    /// Check whether a player can still choose, which ends with the first stroke.
    pub(crate) fn is_open(self, content: &Content) -> bool {
        self.progress.is_none()
            || self
                .pattern(content)
                .is_some_and(|(blank, pattern)| pattern.is_untouched(&blank))
    }

    /// List the sides of the work so far.
    pub(crate) fn sides(self, content: &Content) -> Vec<VoxelFace> {
        self.pattern(content)
            .map_or_else(Vec::new, |(blank, pattern)| {
                VoxelLayer::faces(&pattern.built(&blank))
            })
    }
}

/// Every blank in the loaded chunks.
pub(crate) type Blanks = Notes<LiveBlank>;

impl Notes<LiveBlank> {
    /// Look up a blank that is struck, unlike clay.
    pub(crate) fn stone(
        &self,
        pos: BlockPos,
        content: &Content,
    ) -> Option<LiveBlank> {
        self.get(pos).copied().filter(|live| {
            content.blocks.work(live.block) == Some(Work::Knapping)
        })
    }

    /// Follow a new block. A blank always starts without any work.
    pub(crate) fn edit(
        this: &mut impl DerefMut<Target = Self>,
        pos: BlockPos,
        block: BlockId,
        def: &BlockDef,
    ) {
        if def.work().is_some() {
            let progress = None;
            Self::set(this, pos, LiveBlank { block, progress });
        } else {
            Self::forget(this, pos);
        }
    }

    /// Take over the progress on a known blank. Labels rely on the name of its piece.
    pub(crate) fn update(
        this: &mut impl DerefMut<Target = Self>,
        BlankChanged { pos, blank }: BlankChanged,
        content: &Content,
    ) {
        let known = content.items.def(blank.output).is_some();
        match this.get(pos).copied().filter(|_| known) {
            Some(live) => Self::set(this, pos, live.with(blank)),
            None => tracing::debug!("ignored {blank:?} at {pos:?}"),
        }
    }
}

/// Marks a model with frames around the voxels that are left to do, by the width of their
/// lines in pixels from close by.
#[derive(Component)]
pub(crate) struct Framed(pub(crate) f32);

/// The model of one blank together with the state that it shows.
#[derive(Component)]
struct BlankModel {
    pos: BlockPos,
    shown: (LiveBlank, u8),
}

/// Draw a blank and what is left to do: waste in orange, missing clay as empty frames.
#[derive(SystemParam)]
pub(crate) struct BlankMesher<'w> {
    content: Res<'w, ClientContent>,
    assets: Res<'w, ClientAssets>,
    meshes: ResMut<'w, Assets<Mesh>>,
    frames: ResMut<'w, Assets<GizmoAsset>>,
}

impl BlankMesher<'_> {
    // Linear factors for the pale texture of a stone. Two tones make the voxels countable.
    const KEPT: [[f32; 3]; 2] = [[0.47; 3], [0.57; 3]];
    const WASTE: [[f32; 3]; 2] = [[1., 0.32, 0.05], [0.83, 0.26, 0.04]];

    /// Upload the work so far and the frames of all that is still missing.
    ///
    /// A pack without the pattern cannot tell what is left to do.
    fn draw(
        &mut self,
        (live, level): (LiveBlank, u8),
    ) -> (Handle<Mesh>, Handle<GizmoAsset>) {
        let content = &self.content.0;
        let def = content.blocks.def(live.block).expect("registered blank");
        let uvs = def
            .art
            .textures
            .each_ref()
            .map(|t| self.assets.atlas.uv(t.path()));
        let shaped = live.pattern(content);
        let mut frames = Handle::default();
        let data = if def.work() == Some(Work::Clay) {
            let sides = if let Some((blank, pattern)) = shaped {
                let todo = pattern.todo(&blank);
                let mut missing = GizmoAsset::new();
                let color = Color::BLACK;
                Self::outline(&mut missing, blank.layer, &todo, color);
                frames = self.frames.add(missing);
                live.sides(content)
            } else {
                // Until somebody chooses a shape, the clay is the lump of its block.
                def.shape.boxes().iter().flat_map(ShapeBox::faces).collect()
            };
            let sides = sides.into_iter().map(|side| (side, PackedTint::WHITE));
            ChunkMeshData::of_faces(sides, &uvs, level)
        } else {
            let todo = shaped.map(|(blank, pattern)| pattern.todo(&blank));
            let voxels =
                live.progress.map_or(Pattern::WHOLE, |blank| blank.voxels);
            ChunkMeshData::of_layer(&voxels, &uvs, level, |x, z| {
                let waste = todo.is_some_and(|todo| todo.has(x, z));
                let tones = if waste { Self::WASTE } else { Self::KEPT };
                let [even, odd] = tones;
                PackedTint::from(if (x + z) % 2 == 0 { even } else { odd })
            })
        };
        // Between the choice of a shape and the first dab there is no clay to show.
        let mesh = if data.positions.is_empty() {
            Handle::default()
        } else {
            self.meshes.add(Terrain::mesh(data))
        };
        (mesh, frames)
    }

    /// Draw a thin frame around every one of these voxels of a layer, each edge only once.
    ///
    /// Between two of them only the upper edge shows, or a wide layer would be a tangle.
    pub(crate) fn outline(
        frames: &mut GizmoAsset,
        layer: u8,
        todo: &VoxelLayer,
        color: Color,
    ) {
        let mut line = |from: U8Vec3, to: U8Vec3| {
            let [from, to] = [from, to].map(|end| end.as_vec3() / 16.);
            frames.line(from, to, color);
        };
        let ends = 0..=VoxelLayer::SIZE;
        for (x, z) in
            ends.clone().flat_map(|x| ends.clone().map(move |z| (x, z)))
        {
            // A step off the first row or column wraps to a voxel that never exists.
            let [west, north] = [x, z].map(|at: u8| at.wrapping_sub(1));
            let around = [(x, z), (west, z), (x, north), (west, north)];
            let around = around.map(|(x, z)| todo.has(x, z));
            let [here, beside, behind, _] = around;
            let foot = U8Vec3::new(x, layer, z);
            let top = foot + U8Vec3::Y;
            for (along, next) in [(U8Vec3::X, behind), (U8Vec3::Z, beside)] {
                if here || next {
                    line(top, top + along);
                }
                if here != next {
                    line(foot, foot + along);
                }
            }
            if around.contains(&true) && around.contains(&false) {
                line(foot, top);
            }
        }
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
        mut mesher: BlankMesher<'_>,
        mut models: Query<'_, '_, (Entity, &mut Self, &mut Mesh3d, &mut Gizmo)>,
        mut missing: Local<'_, HashSet<BlockPos>>,
    ) {
        missing.extend(blanks.iter().map(|(pos, _)| pos));
        for (entity, mut model, mut mesh, mut frames) in &mut models {
            let pos = model.pos;
            let Some(&blank) = blanks.get(pos) else {
                commands.entity(entity).despawn();
                continue;
            };
            missing.remove(&pos);
            let next = (blank, light.sample(pos));
            if model.shown != next {
                model.shown = next;
                (mesh.0, frames.handle) = mesher.draw(next);
            }
        }
        for pos in missing.drain() {
            let blank = *blanks.get(pos).expect("listed blank");
            let shown = (blank, light.sample(pos));
            let (mesh, handle) = mesher.draw(shown);
            let mesh = Mesh3d(mesh);
            let layer = RenderLayer::Opaque;
            let model = terrain.spawn(&mut commands, &origin, pos, layer, mesh);
            let frames = Gizmo {
                handle,
                // Many lines share a plane with the clay or the ground.
                depth_bias: -0.001,
                ..default()
            };
            let this = Self { pos, shown };
            commands.entity(model).insert((this, frames, Framed(1.)));
        }
    }
}

impl Framed {
    /// Up to this many blocks away the frames show in full.
    const NEAR: f32 = 4.;

    /// Let the frames grow paler with the distance, or they would run into a black clump.
    fn fade(
        camera: Single<'_, '_, &Transform, With<WorldCamera>>,
        mut models: Query<'_, '_, (&Transform, &mut Gizmo, &Self)>,
    ) {
        for (at, mut frames, Self(width)) in &mut models {
            let far = camera.translation.distance(at.translation + 0.5);
            // Bevy makes a line below one pixel paler instead of thinner.
            frames.line_config.width = width * (Self::NEAR / far).min(1.);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use std::collections::BTreeSet;

    use super::*;
    use crate::tests::Harness;
    use bevy::ecs::system::RunSystemOnce;
    use voxelith_core::{ChunkPos, ChunkStorage, ItemId};
    use voxelith_protocol::{ChunkData, ColumnUnload, TerrainEvent};

    impl LiveBlank {
        /// Choose a shape, finish its first layers and do these strokes on the next one.
        pub(crate) fn shaped(
            content: &Content,
            [block, output]: [&str; 2],
            layers: u8,
            strokes: &[(u8, u8)],
        ) -> Self {
            let block = content.blocks.id(block).unwrap();
            let output = content.items.id(output).unwrap();
            let pattern = content.patterns.get(block, output).unwrap();
            let mut blank = pattern.start();
            while blank.layer < layers {
                let next = pattern.todo(&blank).voxels().next().unwrap();
                blank = pattern.shape(blank, next).unwrap();
            }
            for &stroke in strokes {
                blank = pattern.shape(blank, stroke).unwrap();
            }
            let progress = Some(blank);
            Self { block, progress }
        }

        /// The shipped blank on its way to the head of an axe, whole or without a corner.
        pub(crate) fn axe(content: &Content, struck: bool) -> Self {
            let strokes = [(3, 3)];
            let strokes = if struck { &strokes[..] } else { &[] };
            let names = ["base:stone-blank", "base:stone-axe-head"];
            Self::shaped(content, names, 0, strokes)
        }

        /// The shipped lump on its way to a pot.
        pub(crate) fn pot(
            content: &Content,
            layers: u8,
            dabs: &[(u8, u8)],
        ) -> Self {
            let names = ["base:clay-lump", "base:flowerpot-raw"];
            Self::shaped(content, names, layers, dabs)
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
            Self::with(|content| LiveBlank::axe(content, true))
        }

        /// Stream a layer with an untouched blank and one with this work on it.
        fn with(live: impl Fn(&Content) -> LiveBlank) -> Self {
            let mut session = Harness::bundled(None);
            let world = session.0.world_mut();
            let content = &world.resource::<ClientContent>().0;
            let LiveBlank { block, progress } = live(content);
            let work = progress.unwrap();
            let mut cells = ChunkStorage::Uniform(BlockId::AIR);
            for index in [Self::FIRST, Self::LAST] {
                cells.set(index, block);
            }
            world.write_message(TerrainEvent::Data(
                ChunkData::builder()
                    .pos(Self::CHUNK)
                    .cells(cells.into())
                    // The second entry names a cell without any blank.
                    .blanks(BTreeMap::from([
                        (Self::LAST, work),
                        (LocalIndex(77), work),
                    ]))
                    .build(),
            ));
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
            self.send(Harness::edit(Self::CHUNK.block(index), block));
        }

        /// Read the mirror in the order of the cells.
        fn blanks(&self) -> Vec<(LocalIndex, Option<Blank>)> {
            let blanks = self.session.0.world().resource::<Blanks>();
            let mut list: Vec<_> = blanks
                .iter()
                .map(|(pos, live)| {
                    assert_eq!(pos.chunk(), Self::CHUNK);
                    assert_eq!(live.block, self.block);
                    (pos.local(), live.progress)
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
            // Without any clay there is no mesh.
            let meshes = world.resource::<Assets<Mesh>>();
            let corners = meshes.get(&handle).map_or(0, Mesh::count_vertices);
            Some((id, handle, corners, at))
        }

        /// List the lines of the frames on a cell in voxels. All are black and none is double.
        fn frames(&mut self, index: LocalIndex) -> BTreeSet<[[u8; 3]; 2]> {
            let (model, ..) = self.model(index).unwrap();
            let world = self.session.0.world();
            let handle = &world.get::<Gizmo>(model).unwrap().handle;
            let assets = world.resource::<Assets<GizmoAsset>>();
            let Some(art) = assets.get(handle).map(GizmoAsset::buffer) else {
                return BTreeSet::new();
            };
            assert!(art.strip_positions.is_empty());
            assert!(art.list_colors.iter().all(|c| *c == LinearRgba::BLACK));
            let lines = art.list_positions.as_chunks::<2>().0;
            let frames: BTreeSet<_> = lines
                .iter()
                .map(|line| {
                    line.map(|end| {
                        let voxel = (end * 16.).as_u8vec3();
                        assert_eq!(voxel.as_vec3() / 16., end);
                        voxel.to_array()
                    })
                })
                .collect();
            assert_eq!(frames.len(), lines.len());
            frames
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
        let is_open = |yard: &Yard, index| {
            let world = yard.session.0.world();
            let live =
                world.resource::<Blanks>().get(Yard::CHUNK.block(index))?;
            Some(live.is_open(&world.resource::<ClientContent>().0))
        };
        assert_eq!(is_open(&yard, Yard::FIRST), Some(true));
        assert_eq!(is_open(&yard, Yard::LAST), Some(false));
        assert_eq!(is_open(&yard, LocalIndex(77)), None);
        // A choice alone does not touch the voxels.
        let chosen = Blank {
            voxels: Pattern::WHOLE,
            ..work
        };
        for index in [Yard::FIRST, LocalIndex(5)] {
            let pos = Yard::CHUNK.block(index);
            yard.send(TerrainEvent::Blank(BlankChanged { pos, blank: chosen }));
        }
        assert_eq!(is_open(&yard, Yard::FIRST), Some(true));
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
        yard.send(TerrainEvent::Unload(ColumnUnload(Yard::CHUNK.0.xz())));
        assert!(yard.blanks().is_empty());
    }

    /// Terrain without any blank is no news for whoever waits for one, and neither is the same
    /// work once more.
    #[test]
    fn plain_terrain_leaves_the_blanks_alone() {
        let mut yard = Yard::new();
        let changed = |yard: &Yard| {
            let world = yard.session.0.world();
            world.get_resource_ref::<Blanks>().unwrap().last_changed()
        };
        let before = changed(&yard);
        let far = ChunkPos(Yard::CHUNK.0 + IVec3::X);
        yard.send(Harness::layer(far, ChunkStorage::Uniform(BlockId::AIR)));
        let content = &yard.session.0.world().resource::<ClientContent>().0;
        let granite = content.blocks.id("base:granite").unwrap();
        yard.put(LocalIndex(9), granite);
        yard.put(LocalIndex(9), BlockId::AIR);
        yard.send(TerrainEvent::Unload(ColumnUnload(far.0.xz())));
        let pos = Yard::CHUNK.block(Yard::LAST);
        let blank = yard.work;
        yard.send(TerrainEvent::Blank(BlankChanged { pos, blank }));
        assert_eq!(changed(&yard), before);
        let pos = Yard::CHUNK.block(Yard::FIRST);
        yard.send(TerrainEvent::Blank(BlankChanged { pos, blank }));
        assert_ne!(changed(&yard), before);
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
        // Waste is orange and needs no frame.
        assert!(yard.frames(Yard::LAST).is_empty());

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
        yard.send(TerrainEvent::Unload(ColumnUnload(Yard::CHUNK.0.xz())));
        assert!(yard.model(Yard::LAST).is_none());
    }

    /// Clay shows the lump of its block, and later all that lies there among empty frames.
    #[test]
    fn clay_grows_into_its_frames() {
        let mut yard =
            Yard::with(|content| LiveBlank::pot(content, 2, &[(4, 7)]));
        let world = yard.session.0.world();
        let content = Arc::clone(&world.resource::<ClientContent>().0);
        let def = content.blocks.def(yard.block).unwrap();
        let pattern = content.patterns.get(yard.block, yard.work.output);
        let pattern = pattern.unwrap();
        let pos = Yard::CHUNK.block(Yard::FIRST);
        let live = |yard: &Yard| {
            yard.session
                .0
                .world()
                .resource::<Blanks>()
                .get(pos)
                .copied()
        };
        let (_, mut shown, corners, _) = yard.model(Yard::FIRST).unwrap();
        assert_eq!(corners, 4 * 6 * def.shape.boxes().len());
        assert!(yard.frames(Yard::FIRST).is_empty());
        assert_eq!(live(&yard).unwrap().progress, None);
        for (layers, dabs) in [
            (0, &[][..]),
            (0, &[(7, 7)]),
            (2, &[]),
            (6, &[(4, 7), (8, 4)]),
        ] {
            let next = LiveBlank::pot(&content, layers, dabs);
            let blank = next.progress.unwrap();
            yard.send(TerrainEvent::Blank(BlankChanged { pos, blank }));
            assert_eq!(live(&yard), Some(next));
            assert_eq!(next.pattern(&content), Some((blank, pattern)));
            let is_open = next.is_open(&content);
            assert_eq!(is_open, layers == 0 && dabs.is_empty());
            // The choice alone removes the lump and shows nothing but frames.
            let (_, mesh, corners, _) = yard.model(Yard::FIRST).unwrap();
            assert_ne!(mesh, shown);
            assert_eq!(corners == 0, is_open);
            let built = VoxelLayer::faces(&pattern.built(&blank)).len();
            assert_eq!(corners, 4 * built);
            // Each missing voxel has a frame on top and one on every free side.
            let todo = pattern.todo(&blank);
            let mut frames = BTreeSet::new();
            for (x, z) in todo.voxels() {
                for (beside, [a, b]) in [
                    ((x - 1, z), [(x, z), (x, z + 1)]),
                    ((x + 1, z), [(x + 1, z), (x + 1, z + 1)]),
                    ((x, z - 1), [(x, z), (x + 1, z)]),
                    ((x, z + 1), [(x, z + 1), (x + 1, z + 1)]),
                ] {
                    let corner = |(x, z), up| [x, layers + up, z];
                    frames.insert([corner(a, 1), corner(b, 1)]);
                    if !todo.has(beside.0, beside.1) {
                        frames.insert([corner(a, 0), corner(b, 0)]);
                        frames.insert([corner(a, 0), corner(a, 1)]);
                        frames.insert([corner(b, 0), corner(b, 1)]);
                    }
                }
            }
            assert_eq!(yard.frames(Yard::FIRST), frames);
            // Nothing new means no new mesh.
            yard.send(TerrainEvent::Blank(BlankChanged { pos, blank }));
            assert_eq!(yard.model(Yard::FIRST).unwrap().1, mesh);
            shown = mesh;
        }
        // A snapshot carries the same work as single changes.
        let (_, _, corners, _) = yard.model(Yard::LAST).unwrap();
        let built = VoxelLayer::faces(&pattern.built(&yard.work)).len();
        assert_eq!(corners, 4 * built);
        assert!(!yard.frames(Yard::LAST).is_empty());
    }

    /// Lines keep their width on the screen, so far away they have to turn pale.
    #[test]
    fn distant_frames_turn_pale() {
        let mut yard = Yard::with(|content| LiveBlank::pot(content, 2, &[]));
        let (model, _, _, at) = yard.model(Yard::LAST).unwrap();
        let world = yard.session.0.world_mut();
        let width = |world: &World| {
            world.get::<Gizmo>(model).unwrap().line_config.width
        };
        // Every frame takes care of it, not only this test.
        assert!(width(world) <= 1.);
        for (far, expected) in
            [(0., 1.), (2., 1.), (4., 1.), (8., 0.5), (40., 0.1)]
        {
            let mut camera =
                world.query_filtered::<&mut Transform, With<WorldCamera>>();
            camera.single_mut(world).unwrap().translation =
                at + 0.5 + Vec3::X * far;
            world.run_system_once(Framed::fade).unwrap();
            assert!((width(world) - expected).abs() < 1e-4, "{far} blocks");
        }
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
            assert_eq!(live.unwrap().progress, known);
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
            assert_eq!(mesh.is_none(), def.work().is_some(), "{}", def.code);
        }
    }
}
