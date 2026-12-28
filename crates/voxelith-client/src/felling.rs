//! Show how a felled tree comes apart, whose blocks the server has just taken away.
use bevy::{ecs::system::SystemParam, math::DVec3, prelude::*};
use typed_builder::TypedBuilder;
use voxelith_core::{Face, RenderLayer, ShapeBox};
use voxelith_light::ChunkLight;
use voxelith_mesh::{ChunkMeshData, PackedTint};
use voxelith_protocol::{TerrainEvent, TreeFelled};

use crate::{
    ClientAssets, ClientClock, ClientContent, ClientLight, ClientSet,
    ClientState, Paused, WorldCamera,
    climate::ClientClimate,
    render::{RenderOrigin, Terrain},
};

pub(crate) struct FellingPlugin;

impl Plugin for FellingPlugin {
    /// Look at a tree before the mirror forgets its colors and its light.
    fn build(&self, app: &mut App) {
        app.add_message::<Thud>().add_systems(
            Update,
            (
                Flakes::shed.before(ClientSet::Mirror),
                Flake::drift
                    .after(WorldCamera::follow)
                    .in_set(ClientSet::Present)
                    .run_if(not(Paused::is_paused)),
            )
                .run_if(in_state(ClientState::Playing)),
        );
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
    climate: ResMut<'w, ClientClimate>,
    clock: Res<'w, ClientClock>,
    light: Res<'w, ClientLight>,
    meshes: ResMut<'w, Assets<Mesh>>,
}

impl Flakes<'_> {
    /// How many pieces a whole crown leaves in the air.
    const COUNT: usize = 160;

    /// Cut a small piece out of the leaves of a tree, in their color of today.
    ///
    /// All pieces share the brightest light of the tree.
    fn mesh(&mut self, tree: &TreeFelled) -> Option<Handle<Mesh>> {
        let blocks = &self.content.0.blocks;
        let (pos, _) = tree.cells.iter().find(|it| it.1 == tree.leaves)?;
        let def = blocks.def(tree.leaves)?;
        let calendar = self.climate.fields.calendar();
        let midpoint = self.clock.now().bucket_midpoint(calendar);
        let tint = def.art.tint.map_or(PackedTint::WHITE, |tint| {
            let column = pos.column();
            let tints = self.climate.column_tints(column, midpoint, blocks);
            tints.packed(tint.colormap, pos.local().column())
        });
        let levels = tree.cells.iter().map(|&(at, _)| self.light.sample(at));
        let [sky, block] = levels.fold([0, 0], |[sky, block], packed| {
            [sky.max(packed & ChunkLight::MAX), block.max(packed >> 4)]
        });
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
        let sides = sides.map(|side| (side, tint));
        let data = ChunkMeshData::of_faces(sides, &uvs, sky | block << 4);
        Some(self.meshes.add(Terrain::mesh(data)))
    }

    /// Fill the place of every crown that has just gone with pieces of its leaves.
    fn shed(
        mut commands: Commands<'_, '_>,
        mut events: MessageReader<'_, '_, TerrainEvent>,
        mut flakes: Flakes<'_>,
        mut thuds: MessageWriter<'_, Thud>,
    ) {
        for event in events.read() {
            let TerrainEvent::Felled(tree) = event else {
                continue;
            };
            let middle = DVec3::splat(0.5);
            if let Some((notch, _)) = tree.cells.first() {
                thuds.write(Thud(notch.0.as_dvec3() + middle));
            }
            // A stump without any leaves has none to lose.
            let Some(mesh) = flakes.mesh(tree) else {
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
