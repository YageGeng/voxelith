use crate::player::Motion;
use bevy::{math::DVec3, prelude::*};
use voxelith_core::BlockPos;

/// The integer anchor shared by the camera, layer transforms and selection.
#[derive(Resource, Default)]
pub struct RenderOrigin(pub IVec3);

/// The exact world position of static geometry, even when the render frame moves.
#[derive(Component)]
pub(super) struct Anchor(BlockPos);

impl RenderOrigin {
    const RECENTER: f64 = 512.;

    /// Subtract in simulation precision before narrowing the small offset.
    pub fn relative(&self, world: DVec3) -> Vec3 {
        (world - self.0.as_dvec3()).as_vec3()
    }

    /// Keep static geometry at this position, also when the origin moves later.
    pub(crate) fn pin(&self, pos: BlockPos) -> impl Bundle + use<> {
        let at = self.relative(pos.0.as_dvec3());
        (Anchor(pos), Transform::from_translation(at))
    }

    /// Shift only transforms when the eye leaves the local precision radius.
    pub(super) fn recenter(
        mut origin: ResMut<'_, Self>,
        motion: Res<'_, Motion>,
        mut anchored: Query<'_, '_, (&Anchor, &mut Transform)>,
    ) {
        let eye = motion.pose.eye();
        if eye.distance_squared(origin.0.as_dvec3())
            <= Self::RECENTER * Self::RECENTER
        {
            return;
        }
        origin.0 = eye.floor().as_ivec3();
        for (Anchor(pos), mut transform) in &mut anchored {
            transform.translation = origin.relative(pos.0.as_dvec3());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{render::MeshQueue, tests::Harness};
    use voxelith_core::{BlockId, ChunkPos, ChunkStorage, LocalIndex};

    /// Preserve fractional eye offsets that would disappear in absolute f32 space.
    #[test]
    fn relative_is_exact_far_from_origin() {
        let origin = RenderOrigin(IVec3::new(
            29_000_000,
            voxelith_core::SEA_LEVEL,
            -29_000_000,
        ));
        let offset = DVec3::new(0.125, 0.75, -0.25);
        assert_eq!(
            origin.relative(origin.0.as_dvec3() + offset),
            offset.as_vec3()
        );
    }

    /// Moving the eye across the threshold must reposition every existing layer.
    #[test]
    fn recenter_moves_existing_chunks() {
        let mut mirror = Harness::new();
        let pos = ChunkPos(IVec3::new(-17, 5, 1));
        mirror.fill_air_except(pos);
        let mut storage = ChunkStorage::Uniform(BlockId::AIR);
        for id in 1..=4 {
            storage.set(LocalIndex(id), BlockId(id));
        }
        mirror.send_layer(pos, storage);
        mirror.settle();
        let world = mirror.0.world_mut();
        let layers = world.resource::<MeshQueue>().layers(pos).to_vec();
        assert_eq!(layers.iter().flatten().count(), 4);
        world.resource_mut::<Motion>().pose.position =
            DVec3::new(-513.25, f64::from(voxelith_core::SEA_LEVEL), 35.5);
        mirror.0.update();
        let world = mirror.0.world();
        assert_eq!(
            world.resource::<RenderOrigin>().0,
            IVec3::new(-514, 161, 35)
        );
        for (entity, _) in layers.iter().flatten() {
            let anchor = world.get::<Anchor>(*entity).unwrap();
            assert_eq!(anchor.0, pos.origin());
            assert_eq!(
                world.get::<Transform>(*entity).unwrap().translation,
                Vec3::new(-30., -1., -3.)
            );
        }
    }
}
