//! Track the current mining attempt and draw its crack overlay.
use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};
use voxelith_core::{
    Aabb, BlockId, BlockPos, Gear, ItemDef, MiningTool, ProspectMode, ToolKind,
    VoxelFace,
};
use voxelith_mesh::{ChunkMeshData, PackedTint, UvRect};
use voxelith_protocol::MiningTarget;

use super::{Interaction, Outline};
use crate::{atlas::PixelArt, chunks::TerrainQuery, render::RenderOrigin};

/// Client-only animation clock. Server block changes remain authoritative.
#[derive(Resource, Default, typed_builder::TypedBuilder)]
pub(super) struct MiningProgress {
    // The previous target must expire together with this world's animation.
    #[builder(default)]
    pub(super) previous: Option<MiningInput>,
    #[builder(default)]
    pub(super) bounds: Option<Aabb>,
    /// The sides of a target that does not fill its bounds.
    #[builder(default)]
    sides: Vec<VoxelFace>,
    pub(super) elapsed: f32,
    #[builder(default, setter(strip_option))]
    required: Option<f32>,
    /// The stage that already shows, which the first answer never takes back.
    #[builder(default)]
    reached: usize,
    /// The server has told the time of a whole tree before.
    #[builder(default)]
    grown: bool,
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
        Some(self.reached.max(stage as usize))
    }

    /// Go on with the time of a whole tree instead of the one of a single block.
    ///
    /// The first answer never takes cracks back. A later one means that the tree has grown
    /// together again when the work seemed to be done, so they show how much is left.
    fn stretch(&mut self, seconds: f32) {
        let shown = self.stage().filter(|_| !self.grown);
        self.reached = shown.unwrap_or(0);
        self.grown = true;
        self.required = Some(seconds);
    }
}

/// A block replacement or a change of mining tool starts a fresh attempt.
#[derive(PartialEq, typed_builder::TypedBuilder)]
pub(super) struct MiningInput {
    pub(super) pos: BlockPos,
    pub(super) block: BlockId,
    pub(super) tool: MiningTool,
    /// A prospecting pick begins anew with its other use.
    #[builder(default)]
    pub(super) mode: ProspectMode,
}

/// Keep a single overlay and swap only its material as mining advances.
#[derive(Resource)]
pub(crate) struct Cracks(Vec<Handle<StandardMaterial>>);

/// The sides that the mesh shows now. Without any it is a unit cube.
#[derive(Component, Default)]
pub(super) struct CrackOverlay(Vec<VoxelFace>);

impl Cracks {
    const STAGES: usize = 10;
    // Keep the crack inside the outline but above the selected surface.
    const CLEARANCE: f32 = 0.001;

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
            let texture = app
                .world_mut()
                .resource_mut::<Assets<Image>>()
                .add(PixelArt(pixels));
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

    /// Lay the picture of a whole block over some sides, or over a cube to scale.
    fn mesh(sides: &[VoxelFace]) -> Mesh {
        if sides.is_empty() {
            return Cuboid::default().into();
        }
        let whole = UvRect {
            min: [0.; 2],
            max: [1.; 2],
        };
        let plain = sides.iter().map(|&side| (side, PackedTint::WHITE));
        let mut data = ChunkMeshData::of_faces(plain, &[whole; 6], 0);
        let normals = sides.iter().flat_map(|side| [side.face.normal(); 4]);
        for (corner, normal) in data.positions.iter_mut().zip(normals) {
            let lift = normal.as_vec3() * Self::CLEARANCE;
            *corner = (Vec3::from(*corner) + lift).into();
        }
        let usage = RenderAssetUsages::default();
        Mesh::new(PrimitiveTopology::TriangleList, usage)
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, data.positions)
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, data.uvs)
            .with_inserted_indices(Indices::U32(data.indices))
    }

    /// Prepare a hidden overlay that waits for something to break.
    pub(super) fn spawn(
        mut commands: Commands<'_, '_>,
        mut meshes: ResMut<'_, Assets<Mesh>>,
    ) {
        commands.spawn((
            CrackOverlay::default(),
            // Keep this root scoped to its world, including the saving screen.
            DespawnOnExit(crate::AppState::Session),
            Mesh3d(meshes.add(Self::mesh(&[]))),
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
        mut meshes: ResMut<'_, Assets<Mesh>>,
        overlay: Single<
            '_,
            '_,
            (
                &mut CrackOverlay,
                &mut Mesh3d,
                &mut Transform,
                &mut MeshMaterial3d<StandardMaterial>,
                &mut Visibility,
            ),
        >,
    ) {
        let (mut shown, mut mesh, mut transform, mut material, mut visibility) =
            overlay.into_inner();
        let Some((bounds, stage)) = progress.bounds.zip(progress.stage())
        else {
            visibility.set_if_neq(Visibility::Hidden);
            return;
        };
        if shown.0 != progress.sides {
            shown.0.clone_from(&progress.sides);
            mesh.0 = meshes.add(Self::mesh(&shown.0));
        }
        // The sides already have their size and their place in the cell.
        let place = if shown.0.is_empty() {
            Outline::transform(&origin, bounds, 2. * Self::CLEARANCE)
        } else {
            let cell = origin.relative(bounds.min.floor());
            Transform::from_translation(cell)
        };
        transform.set_if_neq(place);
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
        // Without a target, changing the selected hand must not send a mining message.
        let input = target.and_then(|pos| {
            let input = MiningInput::builder()
                .pos(pos)
                .block(terrain.target(pos)?)
                .tool(self.player.inventory.mining_tool())
                .mode(self.prospecting.mode());
            Some(input.build())
        });
        let felling = self.pressed.fellings.read().last().copied();
        if self.progress.previous == input {
            if let Some(input) = input {
                // The answer to an axe can arrive after another tool goes on here.
                let items = &self.target.content.0.items;
                let kind = input.tool.def(items).and_then(ItemDef::gear);
                let kind = kind.map(Gear::kind);
                let own = felling.filter(|felling| {
                    // Land of others gives way to no tool at all.
                    let never = felling.seconds == 0.;
                    felling.pos == input.pos
                        && (never || kind == Some(ToolKind::Axe))
                });
                if let Some(felling) = own {
                    self.progress.stretch(felling.seconds);
                }
                self.progress.elapsed += self.time.delta_secs();
                // Somebody else may go on with the work while the player takes it apart.
                let blanks = &self.target.blanks;
                if blanks.is_changed() && blanks.get(input.pos).is_some() {
                    self.progress.sides = terrain.sides(input.pos);
                }
            }
            return;
        }
        let content = &self.target.content.0;
        let block = input
            .as_ref()
            .and_then(|input| content.blocks.def(input.block));
        // The press that cut a plant would take its stub in the next moment, so a stub
        // waits for a new press.
        let spared = self.progress.previous.is_some()
            && block.is_some_and(|block| block.regrows().is_some());
        let target = target.filter(|_| !spared);
        self.requests.targets.write(MiningTarget {
            pos: target,
            mode: self.prospecting.mode(),
        });
        self.progress.elapsed = 0.;
        self.progress.reached = 0;
        self.progress.grown = false;
        self.progress.required = input.as_ref().and_then(|input| {
            let block = block.filter(|_| !spared)?;
            let items = &content.items;
            input.tool.seconds(block, self.player.mode, items)
        });
        self.progress.sides =
            target.map_or_else(Vec::new, |pos| terrain.sides(pos));
        self.progress.previous = input;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::super::{Aim, UseProgress};
    use super::*;
    use crate::{
        ClientContent,
        blanks::{Blanks, LiveBlank},
        tests::Harness,
    };
    use bevy::ecs::system::SystemState;
    use voxelith_core::{ChunkPos, ItemStack};
    use voxelith_protocol::{BlankChanged, FellingTime};

    /// Exercise real hold transitions as well as the boundaries of the displayed stage.
    #[test]
    fn crack_stage_follows_local_formula() {
        use voxelith_core::GameMode;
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

    /// The time of a whole tree arrives late and slows the cracks down, but none closes.
    #[test]
    fn cracks_never_go_back_for_a_tree() {
        let mut session = Harness::bundled(Some(vec![
            "core:air".into(),
            "base:log-oak".into(),
        ]));
        session.block(ChunkPos(IVec3::ZERO), BlockId(1));
        session.equip("base:stone-axe");
        session.0.update();
        let world = session.0.world_mut();
        world.init_resource::<Aim>();
        world.init_resource::<MiningProgress>();
        world.init_resource::<UseProgress>();
        let mut state =
            SystemState::<(Interaction<'_, '_>, TerrainQuery<'_>)>::new(world);
        let pos = BlockPos(IVec3::new(3, 4, 5));
        let (mut input, terrain) = state.get_mut(world).unwrap();
        input.mine(Some(pos), &terrain);
        assert_eq!(input.progress.required, Some(1.));
        input.progress.elapsed = 0.25;
        assert_eq!(input.progress.stage(), Some(2));
        // Somebody else's block and an attempt that is over change nothing.
        for (at, required) in [(pos.0 + IVec3::X, 1.), (pos.0, 14.)] {
            let time = FellingTime {
                pos: BlockPos(at),
                seconds: 14.,
            };
            world.write_message(time);
            let (mut input, terrain) = state.get_mut(world).unwrap();
            input.mine(Some(pos), &terrain);
            assert_eq!(input.progress.required, Some(required));
            assert_eq!(input.progress.stage(), Some(2));
        }
        let (mut input, terrain) = state.get_mut(world).unwrap();
        for (elapsed, stage) in [(4., 2), (4.3, 3), (13.9, 9)] {
            input.progress.elapsed = elapsed;
            assert_eq!(input.progress.stage(), Some(stage));
        }
        // Somebody has closed a gap in the trunk at the very end.
        // The clocks of both ends can differ by a frame.
        input.progress.elapsed = 13.95;
        assert_eq!(input.progress.stage(), Some(9));
        input.progress.stretch(27.9);
        assert_eq!(input.progress.stage(), Some(5));
        input.mine(None, &terrain);
        input.mine(Some(pos), &terrain);
        assert_eq!(input.progress.stage(), Some(0));
        // The answer to the axe is too late for the bare hand that goes on.
        let world = session.0.world_mut();
        let mut player = world.resource_mut::<crate::ClientInventory>();
        player.inventory.hotbar[0] = None;
        let time = FellingTime { pos, seconds: 14. };
        let (mut input, terrain) = state.get_mut(world).unwrap();
        input.mine(Some(pos), &terrain);
        world.write_message(time);
        let (mut input, terrain) = state.get_mut(world).unwrap();
        input.mine(Some(pos), &terrain);
        assert_eq!(input.progress.required, Some(3.));
    }

    /// A replicated pickup changes count without resetting the clock or resending a target.
    #[test]
    fn pickup_into_held_stack_keeps_mining() {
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

    /// Holding the button cuts a reed but leaves its stub, which takes a second press.
    #[test]
    fn a_stub_waits_for_a_new_press() {
        let mut session = Harness::bundled(Some(vec![
            "core:air".into(),
            "base:reed-lower".into(),
            "base:reed-cut".into(),
        ]));
        let pos = Some(BlockPos(IVec3::new(3, 4, 5)));
        let mut mine = |block: u16, target: Option<BlockPos>| {
            session.block(ChunkPos(IVec3::ZERO), BlockId(block));
            session.0.update();
            let world = session.0.world_mut();
            world.init_resource::<Aim>();
            world.init_resource::<MiningProgress>();
            world.init_resource::<UseProgress>();
            let mut state = SystemState::<(
                Interaction<'_, '_>,
                TerrainQuery<'_>,
            )>::new(world);
            let (mut input, terrain) = state.get_mut(world).unwrap();
            input.mine(target, &terrain);
            state.apply(world);
            let mut sent = world.resource_mut::<Messages<MiningTarget>>();
            sent.drain().collect::<Vec<_>>()
        };
        assert_eq!(mine(1, pos), [MiningTarget::from(pos)]);
        assert_eq!(mine(2, pos), [MiningTarget::from(None)]);
        assert_eq!(mine(2, pos), []);
        assert_eq!(mine(2, None), [MiningTarget::from(None)]);
        assert_eq!(mine(2, pos), [MiningTarget::from(pos)]);
    }

    /// Render the real crack component against slab and snow selection boxes.
    #[test]
    fn crack_matches_partial_shape() {
        use bevy::ecs::system::RunSystemOnce;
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

    /// The cracks climb with the work of another player, and the attempt goes on.
    #[test]
    fn cracks_follow_the_work_of_others() {
        let mut session = Harness::click_scene();
        let world = session.0.world_mut();
        let content = Arc::clone(&world.resource::<ClientContent>().0);
        let mut state =
            SystemState::<(Interaction<'_, '_>, TerrainQuery<'_>)>::new(world);
        // The scene has a started pot there.
        let pos = BlockPos(IVec3::new(14, 4, 5));
        for layer in 1..4 {
            let blank = LiveBlank::pot(&content, layer, &[]).progress.unwrap();
            let change = BlankChanged { pos, blank };
            let mut blanks = world.resource_mut::<Blanks>();
            Blanks::update(&mut blanks, change, &content);
            let (mut input, terrain) = state.get_mut(world).unwrap();
            input.mine(Some(pos), &terrain);
            let sides = input.progress.sides.iter();
            let top = sides.map(|side| side.bounds.max[1]).max();
            assert_eq!(top, Some(layer));
            input.progress.elapsed += 1.;
        }
        assert_eq!(world.resource::<MiningProgress>().elapsed, 3.);
        assert_eq!(world.resource::<Messages<MiningTarget>>().len(), 1);
    }

    /// The cracks of one blank have nothing to do with the work on another one.
    #[test]
    fn cracks_ignore_other_blanks() {
        let mut session = Harness::click_scene();
        let world = session.0.world_mut();
        let content = Arc::clone(&world.resource::<ClientContent>().0);
        let mut state =
            SystemState::<(Interaction<'_, '_>, TerrainQuery<'_>)>::new(world);
        let started = BlockPos(IVec3::new(14, 4, 5));
        // A raw pot has sides of its own, and the started one follows only its own work.
        for (x, own) in [(15, false), (14, true)] {
            let pos = BlockPos(IVec3::new(x, 4, 5));
            let (mut input, terrain) = state.get_mut(world).unwrap();
            input.mine(Some(pos), &terrain);
            assert!(!input.progress.sides.is_empty(), "{x}");
            input.progress.sides.clear();
            let blank = LiveBlank::pot(&content, 2 + u8::from(own), &[]);
            let blank = blank.progress.unwrap();
            let change = BlankChanged {
                pos: started,
                blank,
            };
            let mut blanks = world.resource_mut::<Blanks>();
            Blanks::update(&mut blanks, change, &content);
            assert!(blanks.is_changed());
            let (mut input, terrain) = state.get_mut(world).unwrap();
            input.mine(Some(pos), &terrain);
            assert_eq!(!input.progress.sides.is_empty(), own, "{x}");
        }
    }

    /// Cracks lie on what a block shows, so none of them hangs over the opening of a pot.
    #[test]
    fn cracks_follow_the_sides_of_a_shape() {
        use bevy::ecs::system::RunSystemOnce;
        let mut session = Harness::click_scene();
        let world = session.0.world_mut();
        world.insert_resource(Cracks(vec![default(); Cracks::STAGES]));
        world.run_system_once(Cracks::spawn).unwrap();
        // Each block has this many voxels at its highest point.
        for (block, x, height, voxels) in [
            ("a lump", 13, 4., 9.),
            ("the first dab on a lump", 14, 1., 9.),
            ("a raw pot", 15, 7., 36.),
            ("a chest", 10, 14., 196.),
            ("a stone without a corner", 12, 1., 99.),
        ] {
            let pos = BlockPos(IVec3::new(x, 4, 5));
            world
                .run_system_once(
                    move |mut input: Interaction<'_, '_>,
                          terrain: TerrainQuery<'_>| {
                        let mut boxes = Vec::new();
                        terrain.selection_boxes(pos, &mut boxes);
                        input.progress.bounds = Outline::bounds(&boxes);
                        input.mine(Some(pos), &terrain);
                    },
                )
                .unwrap();
            world.run_system_once(Cracks::show).unwrap();
            let mut overlay = world
                .query_filtered::<(&Transform, &Visibility, &Mesh3d), With<CrackOverlay>>();
            let (transform, visibility, mesh) = overlay.single(world).unwrap();
            assert_eq!(*visibility, Visibility::Visible, "{block}");
            let mesh = world.resource::<Assets<Mesh>>().get(&mesh.0).unwrap();
            let top = 4. + height / 16. + Cracks::CLEARANCE;
            let area: f32 = mesh
                .triangles()
                .unwrap()
                .map(|side| side.vertices.map(|corner| *transform * corner))
                .filter(|side| side.iter().all(|at| (at.y - top).abs() < 1e-5))
                .map(|[a, b, c]| (b - a).cross(c - a).length() / 2.)
                .sum();
            assert!((area * 256. - voxels).abs() < 2., "{block}: {area}");
            let place = pos.0.as_vec3();
            for corner in mesh.triangles().unwrap().flat_map(|t| t.vertices) {
                let inside = *transform * corner - place;
                let limit = -0.0011..=1.0011;
                assert!(
                    inside.to_array().iter().all(|at| limit.contains(at)),
                    "{block} at {inside}"
                );
            }
        }
    }
}
