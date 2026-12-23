//! Track the current mining attempt and draw its crack overlay.
use bevy::prelude::*;
use voxelith_core::{Aabb, BlockId, BlockPos, ItemId};
use voxelith_protocol::MiningTarget;

use super::{Interaction, Outline};
use crate::{chunks::TerrainQuery, render::RenderOrigin};

/// Client-only animation clock. Server block changes remain authoritative.
#[derive(Resource, Default, typed_builder::TypedBuilder)]
pub(super) struct MiningProgress {
    // The previous target must expire together with this world's animation.
    #[builder(default)]
    pub(super) previous: MiningInput,
    #[builder(default)]
    pub(super) bounds: Option<Aabb>,
    pub(super) elapsed: f32,
    #[builder(default, setter(strip_option))]
    required: Option<f32>,
}

impl MiningProgress {
    /// Clamp late frames to the final texture until the server removes the block.
    fn stage(&self) -> Option<usize> {
        let required = self.required.filter(|seconds| *seconds > 0.)?;
        let stage = (self.elapsed / required * Cracks::STAGES as f32)
            .floor()
            .clamp(0., (Cracks::STAGES - 1) as f32);
        // The lower clamp makes conversion to a texture index nonnegative.
        #[expect(
            clippy::cast_sign_loss,
            reason = "clamped to available stages"
        )]
        Some(stage as usize)
    }
}

/// Remember even identical stacks in different slots to restart server timing.
#[derive(Default, PartialEq)]
pub(super) struct MiningInput {
    pub(super) target: Option<(BlockPos, BlockId)>,
    selected: u8,
    held: Option<(ItemId, Option<u16>)>,
}

/// Keep a single overlay and swap only its material as mining advances.
#[derive(Resource)]
pub(crate) struct Cracks(Vec<Handle<StandardMaterial>>);

#[derive(Component)]
pub(super) struct CrackOverlay;

impl Cracks {
    const STAGES: usize = 10;

    /// Validate all ten cutouts before opening the world, like the environment textures.
    pub(crate) fn install(
        app: &mut App,
        root: &std::path::Path,
    ) -> Result<(), String> {
        let mut stages = Vec::with_capacity(Self::STAGES);
        for stage in 0..Self::STAGES {
            let path = root
                .join(format!("base/textures/misc/destroy_stage_{stage}.png"));
            let pixels = image::open(&path)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            let mut image = Image::from_dynamic(
                pixels,
                true,
                bevy::asset::RenderAssetUsages::RENDER_WORLD,
            );
            image.sampler = bevy::image::ImageSampler::nearest();
            let texture =
                app.world_mut().resource_mut::<Assets<Image>>().add(image);
            stages.push(
                app.world_mut()
                    .resource_mut::<Assets<StandardMaterial>>()
                    .add(StandardMaterial {
                        base_color_texture: Some(texture),
                        alpha_mode: AlphaMode::Mask(0.5),
                        unlit: true,
                        ..default()
                    }),
            );
        }
        app.insert_resource(Self(stages));
        Ok(())
    }

    /// Allocate a unit cube to scale to the hit bounds when visible.
    pub(super) fn spawn(
        mut commands: Commands<'_, '_>,
        mut meshes: ResMut<'_, Assets<Mesh>>,
    ) {
        commands.spawn((
            CrackOverlay,
            // Keep this root scoped to its world, including the saving screen.
            DespawnOnExit(crate::AppState::Session),
            Mesh3d(meshes.add(Cuboid::default())),
            MeshMaterial3d::<StandardMaterial>::default(),
            Transform::default(),
            Visibility::Hidden,
        ));
    }

    /// Follow the current floating origin, hiding instant and inaccessible targets.
    pub(super) fn show(
        cracks: Res<'_, Self>,
        progress: Res<'_, MiningProgress>,
        origin: Res<'_, RenderOrigin>,
        overlay: Single<
            '_,
            '_,
            (
                &mut Transform,
                &mut MeshMaterial3d<StandardMaterial>,
                &mut Visibility,
            ),
            With<CrackOverlay>,
        >,
    ) {
        let (mut transform, mut material, mut visibility) =
            overlay.into_inner();
        let Some((bounds, stage)) = progress.bounds.zip(progress.stage())
        else {
            visibility.set_if_neq(Visibility::Hidden);
            return;
        };
        // Keep the crack inside the outline but above the selected surface.
        transform.set_if_neq(Outline::transform(&origin, bounds, 0.002));
        // Do not dirty the material component between stage transitions.
        let handle = cracks.0.get(stage).expect("bounded crack stage");
        if material.0 != *handle {
            material.0 = handle.clone();
        }
        visibility.set_if_neq(Visibility::Visible);
    }
}

impl Interaction<'_, '_> {
    /// Ignore pickup counts while still restarting on slot, item, durability or block changes.
    pub(super) fn mine(
        &mut self,
        target: Option<BlockPos>,
        terrain: &TerrainQuery<'_>,
    ) {
        let bar = &self.player.inventory;
        let input = MiningInput {
            target: target.and_then(|pos| Some((pos, terrain.block(pos)?))),
            selected: bar.selected,
            // Mining never falls back to the off-hand.
            held: bar
                .held(bar.main_hand())
                .map(|stack| (stack.item, stack.durability)),
        };
        if self.progress.previous == input {
            if target.is_some() {
                self.progress.elapsed += self.time.delta_secs();
            }
            return;
        }
        if target.is_some() || self.progress.previous.target.is_some() {
            self.targets.write(MiningTarget(target));
        }
        self.progress.elapsed = 0.;
        let content = &self.target.content.0;
        let held = input.held.and_then(|(item, _)| content.items.def(item));
        self.progress.required = input
            .target
            .and_then(|(_, id)| content.blocks.def(id))
            .and_then(|block| block.mining_seconds(held, self.player.mode));
        self.progress.previous = input;
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Aim, UseProgress};
    use super::*;
    use voxelith_core::ItemStack;

    /// Exercise real hold transitions as well as the boundaries of the displayed stage.
    #[test]
    fn crack_stage_follows_local_formula() {
        use crate::tests::Harness;
        use bevy::ecs::system::SystemState;
        use voxelith_core::{ChunkPos, GameMode};
        let mut session = Harness::bundled(Some(vec![
            "core:air".into(),
            "base:granite".into(),
        ]));
        session.block(ChunkPos(IVec3::ZERO), BlockId(1));
        session.0.update();
        let world = session.0.world_mut();
        world.init_resource::<Aim>();
        world.init_resource::<MiningProgress>();
        world.init_resource::<UseProgress>();
        let mut state =
            SystemState::<(Interaction<'_, '_>, TerrainQuery<'_>)>::new(world);
        let (mut input, terrain) = state.get_mut(world).unwrap();
        let target = Some(BlockPos(IVec3::new(3, 4, 5)));
        input.mine(target, &terrain);
        assert_eq!(input.progress.stage(), None);
        // Use stack defaults so non-food fixtures carry no spoilage.
        let pick = ItemStack::builder()
            .item(
                input
                    .target
                    .content
                    .0
                    .items
                    .id("base:stone-pickaxe")
                    .unwrap(),
            )
            .count(1)
            .durability(Some(100))
            .build();
        // A held-stack change must restart the same target even without a new press.
        input.player.inventory.hotbar[0] = Some(pick);
        input.player.inventory.hotbar[1] = Some(pick);
        input.mine(target, &terrain);
        assert_eq!(input.progress.required, Some(2.));
        for (elapsed, stage) in
            [(0., 0), (0.19, 0), (0.2, 1), (1., 5), (1.99, 9), (4., 9)]
        {
            input.progress.elapsed = elapsed;
            assert_eq!(input.progress.stage(), Some(stage));
        }
        input.mine(target, &terrain);
        assert_eq!(input.progress.stage(), Some(9));
        input.player.inventory.selected = 1;
        input.mine(target, &terrain);
        assert_eq!(input.progress.stage(), Some(0));
        input.mine(None, &terrain);
        assert_eq!(input.progress.stage(), None);
        input.player.mode = GameMode::Creative;
        input.mine(target, &terrain);
        assert_eq!(input.progress.required, Some(0.));
        assert_eq!(input.progress.stage(), None);
        // Changing held items replaces the target without a separate stop.
        assert_eq!(world.resource::<Messages<MiningTarget>>().len(), 5);
    }

    /// A replicated pickup changes count without resetting the clock or resending a target.
    #[test]
    fn pickup_into_held_stack_keeps_mining() {
        use crate::tests::Harness;
        use bevy::ecs::system::SystemState;
        use voxelith_core::ChunkPos;
        let mut session = Harness::bundled(Some(vec![
            "core:air".into(),
            "base:planks".into(),
        ]));
        session.block(ChunkPos(IVec3::ZERO), BlockId(1));
        session.0.update();
        let world = session.0.world_mut();
        world.init_resource::<Aim>();
        world.init_resource::<MiningProgress>();
        world.init_resource::<UseProgress>();
        let mut state =
            SystemState::<(Interaction<'_, '_>, TerrainQuery<'_>)>::new(world);
        let (mut input, terrain) = state.get_mut(world).unwrap();
        let target = Some(BlockPos(IVec3::new(3, 4, 5)));
        input.player.inventory.hotbar[0] = Some(
            ItemStack::builder()
                .item(input.target.content.0.items.id("base:planks").unwrap())
                .count(1)
                .build(),
        );
        input.mine(target, &terrain);
        input.progress.elapsed = 1.;
        input.player.inventory.hotbar[0].as_mut().unwrap().count += 1;
        input.mine(target, &terrain);
        assert_eq!(input.progress.stage(), Some(Cracks::STAGES / 2));
        assert_eq!(world.resource::<Messages<MiningTarget>>().len(), 1);
    }

    /// Render the real crack component against slab and snow selection boxes.
    #[test]
    fn crack_matches_partial_shape() {
        use crate::tests::Harness;
        use bevy::ecs::system::RunSystemOnce;
        use voxelith_core::ChunkPos;
        let mut session = Harness::bundled(Some(vec![
            "core:air".into(),
            "base:slab-planks".into(),
            "base:snow-layer-1".into(),
        ]));
        let pos = BlockPos(IVec3::new(3, 4, 5));
        let world = session.0.world_mut();
        world.insert_resource(Cracks(vec![default(); Cracks::STAGES]));
        world.run_system_once(Cracks::spawn).unwrap();
        for (id, height) in [(1, 0.5), (2, 0.125)] {
            session.block(ChunkPos(IVec3::ZERO), BlockId(id));
            session.0.update();
            let world = session.0.world_mut();
            let bounds = world
                .run_system_once(move |terrain: TerrainQuery<'_>| {
                    let mut boxes = Vec::new();
                    terrain.selection_boxes(pos, &mut boxes);
                    Outline::bounds(&boxes)
                })
                .unwrap();
            world.insert_resource(
                MiningProgress::builder()
                    .bounds(bounds)
                    .elapsed(0.5)
                    .required(1.)
                    .build(),
            );
            world.run_system_once(Cracks::show).unwrap();
            let mut overlay = world.query_filtered::<(&Transform, &Visibility), With<CrackOverlay>>();
            let (transform, visibility) = overlay.single(world).unwrap();
            assert_eq!(*visibility, Visibility::Visible);
            assert_eq!(
                transform.translation,
                Vec3::new(3.5, 4. + height / 2., 5.5)
            );
            assert_eq!(transform.scale, Vec3::new(1., height, 1.) + 0.002);
        }
    }
}
