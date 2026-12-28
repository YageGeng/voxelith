//! Show how a felled tree comes apart, whose blocks the server has just taken away.
use bevy::{ecs::system::SystemParam, math::DVec3, prelude::*};
use typed_builder::TypedBuilder;
use voxelith_core::{BlockRegistry, Face, RenderLayer, ShapeBox};
use voxelith_light::ChunkLight;
use voxelith_mesh::{ChunkMeshData, PackedTint};
use voxelith_protocol::TreeFelled;

use crate::{
    ClientAssets, ClientClock, ClientContent, ClientLight, ClientSet,
    ClientState, Paused, WorldCamera,
    climate::ClientClimate,
    render::{RenderOrigin, Terrain},
};

pub(crate) struct FellingPlugin;

impl Plugin for FellingPlugin {
    /// Show the pieces in the frame in which the mirror clears the tree.
    fn build(&self, app: &mut App) {
        app.add_message::<Thud>().add_systems(
            Update,
            (
                Flakes::shed
                    .after(ClientSet::Mirror)
                    .before(ClientSet::Present),
                Flake::drift
                    .after(WorldCamera::follow)
                    .in_set(ClientSet::Present)
                    .run_if(not(Paused::is_paused)),
            )
                .run_if(in_state(ClientState::Playing)),
        );
    }
}

/// A felled tree as the mirror has shown it last. The edits that follow take away its light
/// and its color, so nobody could look them up any more.
#[derive(Message)]
pub(crate) struct Fallen {
    tree: TreeFelled,
    /// The color of its leaves today.
    tint: PackedTint,
    /// The brightest light of the tree, in the packing of a mesh.
    light: u8,
}

impl Fallen {
    /// Take the last look at a tree, before any of its cells is cleared.
    pub(crate) fn new(
        tree: TreeFelled,
        blocks: &BlockRegistry,
        climate: &mut ClientClimate,
        clock: &ClientClock,
        light: &ClientLight,
    ) -> Self {
        let leaf = tree.cells.iter().find(|it| it.1 == tree.leaves);
        let art = blocks.def(tree.leaves).and_then(|def| def.art.tint);
        let tint = leaf.zip(art).map_or(PackedTint::WHITE, |((pos, _), it)| {
            let midpoint =
                clock.now().bucket_midpoint(climate.fields.calendar());
            let tints = climate.column_tints(pos.column(), midpoint, blocks);
            tints.packed(it.colormap, pos.local().column())
        });
        let levels = tree.cells.iter().map(|&(at, _)| light.sample(at));
        let [sky, block] = levels.fold([0, 0], |[sky, block], packed| {
            [sky.max(packed & ChunkLight::MAX), block.max(packed >> 4)]
        });
        Self {
            tree,
            tint,
            light: sky | block << 4,
        }
    }
}

/// A tree has come down here.
#[derive(Message)]
pub(crate) struct Thud(pub(crate) DVec3);

/// Everything that decides how the pieces of the leaves look.
#[derive(SystemParam)]
struct Flakes<'w> {
    content: Res<'w, ClientContent>,
    assets: Res<'w, ClientAssets>,
    terrain: Res<'w, Terrain>,
    meshes: ResMut<'w, Assets<Mesh>>,
}

impl Flakes<'_> {
    /// How many pieces a whole crown leaves in the air.
    const COUNT: usize = 160;

    /// Cut a small piece out of the leaves of a tree, in their color of today.
    ///
    /// All pieces share the brightest light of the tree.
    fn mesh(&mut self, fallen: &Fallen) -> Option<Handle<Mesh>> {
        let Fallen { tree, tint, light } = fallen;
        tree.cells.iter().find(|it| it.1 == tree.leaves)?;
        let def = self.content.0.blocks.def(tree.leaves)?;
        // All sides show the same picture here, as only one of them is left.
        let leaf = def.art.textures.first()?.path();
        let uvs = [self.assets.atlas.find(leaf)?; 6];
        let piece = ShapeBox {
            min: [6, 7, 6],
            max: [9, 8, 10],
        };
        // The other sides of a box are darker, but a leaf is as bright from below.
        let sides = piece.faces().into_iter();
        let sides = sides.filter(|side| side.face == Face::Up);
        let sides = sides.map(|side| (side, *tint));
        let data = ChunkMeshData::of_faces(sides, &uvs, *light);
        Some(self.meshes.add(Terrain::mesh(data)))
    }

    /// Fill the place of every crown that has just gone with pieces of its leaves.
    fn shed(
        mut commands: Commands<'_, '_>,
        mut events: MessageReader<'_, '_, Fallen>,
        mut flakes: Flakes<'_>,
        mut thuds: MessageWriter<'_, Thud>,
    ) {
        for fallen in events.read() {
            let tree = &fallen.tree;
            let middle = DVec3::splat(0.5);
            if let Some((notch, _)) = tree.cells.first() {
                thuds.write(Thud(notch.0.as_dvec3() + middle));
            }
            // A stump without any leaves has none to lose.
            let Some(mesh) = flakes.mesh(fallen) else {
                continue;
            };
            let leaves = tree.cells.iter().filter(|it| it.1 == tree.leaves);
            let leaves: Vec<_> = leaves.map(|(pos, _)| pos.0).collect();
            let mut rng = fastrand::Rng::new();
            for _ in 0..Self::COUNT {
                let Some(cell) = rng.choice(&leaves) else {
                    break;
                };
                let [x, y, z] = [(); 3].map(|()| rng.f32() - 0.5);
                let turn = Quat::from_rotation_y(rng.f32() * 6.)
                    * Quat::from_rotation_x(rng.f32() * 6.);
                let at = DVec3::new(x.into(), y.into(), z.into());
                commands.spawn((
                    DespawnOnExit(ClientState::Playing),
                    Mesh3d(mesh.clone()),
                    flakes.terrain.surface(RenderLayer::Foliage),
                    Transform::from_rotation(turn),
                    Flake::builder()
                        .at(cell.as_dvec3() + middle + at)
                        .velocity(Vec3::new(x, y, z) * 2.)
                        .left(0.8 + rng.f32())
                        .build(),
                ));
            }
        }
    }
}

/// A piece of the leaves in the air, which nothing stops.
#[derive(Component, TypedBuilder)]
struct Flake {
    at: DVec3,
    velocity: Vec3,
    /// Seconds until it is gone.
    left: f32,
}

impl Flake {
    /// Leaves fall more slowly than anything else.
    const GRAVITY: f32 = 5.;

    /// Let every piece fall for as long as it lasts.
    fn drift(
        mut commands: Commands<'_, '_>,
        time: Res<'_, Time>,
        origin: Res<'_, RenderOrigin>,
        mut flakes: Query<'_, '_, (Entity, &mut Self, &mut Transform)>,
    ) {
        let dt = time.delta_secs();
        for (entity, mut flake, mut transform) in &mut flakes {
            flake.left -= dt;
            if flake.left <= 0. {
                commands.entity(entity).despawn();
                continue;
            }
            flake.velocity.y -= Self::GRAVITY * dt;
            let step = flake.velocity * dt;
            flake.at += step.as_dvec3();
            transform.translation = origin.relative(flake.at);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::time::TimeUpdateStrategy;
    use voxelith_core::{BlockId, BlockPos};
    use voxelith_protocol::TerrainEvent;

    use super::*;
    use crate::tests::Harness;

    impl Harness {
        /// Read the places of all pieces in the air.
        fn flakes(&mut self) -> Vec<DVec3> {
            let world = self.0.world_mut();
            world
                .query::<&Flake>()
                .iter(world)
                .map(|it| it.at)
                .collect()
        }
    }

    /// The edits of the same frame take the tree away, and its whole column may go as well.
    /// The pieces keep the color and the light of the tree, and all of it happens once.
    #[test]
    fn a_crown_looks_the_same_when_its_cells_go_at_once() {
        use voxelith_core::ChunkPos;
        use voxelith_protocol::{BlockBatch, ColumnUnload};

        let mut session = Harness::bundled(None);
        session.0.update();
        let content = &session.0.world().resource::<ClientContent>().0;
        let leaves = content.blocks.id("base:leaves-oak").unwrap();
        let chunk = ChunkPos(IVec3::ZERO);
        let mut thuds =
            session.0.world().resource::<Messages<Thud>>().get_cursor();
        let mut looks = Vec::new();
        for steps in 0..3 {
            session.block(chunk, leaves);
            session.send_climate(chunk.0.xz());
            session.settle();
            let world = session.0.world_mut();
            let old = world.query_filtered::<Entity, With<Flake>>();
            let old: Vec<_> = { old }.iter(world).collect();
            for id in old {
                world.despawn(id);
            }
            let cells = world.resource::<crate::ClientChunks>();
            let cells = cells.snapshot(chunk).unwrap();
            let (at, _) = cells.find(|id| id == leaves).next().unwrap();
            let changes = vec![(at, BlockId::AIR.into())];
            let events = [
                TerrainEvent::Felled(TreeFelled {
                    leaves,
                    cells: vec![(chunk.block(at), leaves)],
                }),
                TerrainEvent::Batch(BlockBatch { chunk, changes }),
                TerrainEvent::Unload(ColumnUnload(chunk.0.xz())),
            ];
            world.write_message_batch(events.into_iter().take(steps + 1));
            session.0.update();
            assert_eq!(session.flakes().len(), Flakes::COUNT);
            let world = session.0.world_mut();
            let messages = world.resource::<Messages<Thud>>();
            assert_eq!(thuds.read(messages).count(), 1);
            let mut meshes = world.query_filtered::<&Mesh3d, With<Flake>>();
            let mesh = meshes.iter(world).next().unwrap().0.id();
            let mesh = world.resource::<Assets<Mesh>>().get(mesh).unwrap();
            let look = Terrain::unpack(mesh);
            looks.push((look.colors, look.light));
            session.0.update();
            assert_eq!(session.flakes().len(), Flakes::COUNT);
        }
        assert_ne!(looks[0].0[0], PackedTint::WHITE);
        assert!(looks.iter().all(|look| *look == looks[0]));
    }

    /// The leaves break into pieces where they were, which sink and vanish. A bare stump
    /// only makes its noise, and a block that nobody knows changes nothing.
    #[test]
    fn crowns_break_into_pieces() {
        let mut session = Harness::bundled(None);
        session.0.update();
        let content = &session.0.world().resource::<ClientContent>().0;
        // The picture of glass lies on another sheet, and planks have no tint.
        let [log, leaves, glass, planks] =
            ["log-oak", "leaves-oak", "glass-red", "planks"].map(|code| {
                content.blocks.id(&format!("base:{code}")).expect(code)
            });
        let foot = IVec3::new(5, 28, 5);
        let cell = |y, block| (BlockPos(foot + IVec3::Y * y), block);
        let mut thuds =
            session.0.world().resource::<Messages<Thud>>().get_cursor();
        for (cells, leaves, flakes) in [
            (vec![cell(0, log), cell(1, BlockId(u16::MAX))], leaves, 0),
            (vec![cell(0, log), cell(6, glass)], glass, 0),
            (vec![cell(0, log), cell(6, planks)], planks, Flakes::COUNT),
            (vec![cell(0, log), cell(6, leaves)], leaves, Flakes::COUNT),
        ] {
            let world = session.0.world_mut();
            let old = world.query_filtered::<Entity, With<Flake>>();
            let old: Vec<_> = { old }.iter(world).collect();
            for id in old {
                world.despawn(id);
            }
            let tree = TreeFelled { leaves, cells };
            session
                .0
                .world_mut()
                .write_message(TerrainEvent::Felled(tree));
            session.0.update();
            assert_eq!(session.flakes().len(), flakes);
            let messages = session.0.world().resource::<Messages<Thud>>();
            let heard: Vec<_> = thuds.read(messages).map(|it| it.0).collect();
            assert_eq!(heard, [foot.as_dvec3() + 0.5]);
        }
        let crown = f64::from(foot.y + 6)..=f64::from(foot.y + 7);
        let before = session.flakes();
        assert!(before.iter().all(|at| crown.contains(&at.y)));
        // The game never takes longer steps than this one.
        let step = Duration::from_millis(250);
        session
            .0
            .insert_resource(TimeUpdateStrategy::ManualDuration(step));
        session.0.update();
        let after = session.flakes();
        assert!(after.iter().zip(&before).all(|(new, old)| new.y < old.y));
        for _ in 0..8 {
            session.0.update();
        }
        assert_eq!(session.flakes().len(), 0);
    }
}
