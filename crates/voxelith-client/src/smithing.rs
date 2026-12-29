//! Mirror the metal on the anvils of the loaded world, and draw how hot it is and what is
//! left to do.
use bevy::{
    ecs::system::SystemParam, math::DVec3, platform::collections::HashSet,
    prelude::*,
};
use typed_builder::TypedBuilder;
use voxelith_core::{
    Bar, BlockDef, BlockId, BlockPos, Content, Face, Facing, HammerMode,
    ItemStack, RenderLayer, VoxelFace, Workpiece,
};
use voxelith_mesh::{ChunkMeshData, PackedTint};
use voxelith_protocol::{Noise, WorldNoise};

use crate::{
    ClientAssets, ClientClock, ClientContent, ClientLight, ClientSet,
    ClientState, Paused, WorldCamera,
    blanks::{BlankMesher, Framed},
    chunks::{Notes, TerrainQuery},
    cord::Cords,
    items::Glow,
    render::{RenderOrigin, Terrain},
    session::SessionResources,
};

pub(crate) struct SmithingPlugin;

impl Plugin for SmithingPlugin {
    /// Draw after lighting and after the origin has settled for this frame.
    fn build(&self, app: &mut App) {
        // Nothing draws lines without a window, as in most tests.
        if app.world().contains_resource::<GizmoConfigStore>() {
            app.insert_gizmo_config(Glint, Cords::config(Sparks::WIDTH));
        }
        app.session_resource::<Hammering>().add_systems(
            Update,
            (
                AnvilModel::sync.in_set(ClientSet::Present),
                Sparks::fly
                    .after(WorldCamera::follow)
                    .in_set(ClientSet::Present)
                    .run_if(not(Paused::is_paused).and_then(Glint::is_known)),
            )
                .run_if(in_state(ClientState::Playing)),
        );
    }
}

/// Whatever lies on the anvils in the loaded chunks.
pub(crate) type Anvils = Notes<ItemStack>;

/// How the player uses the hammer, until the next key or click changes that.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Hammering {
    pub(crate) mode: HammerMode,
    /// Quarter turns clockwise from the way that the player looks.
    turns: u8,
}

impl Hammering {
    /// Point the pushes a quarter further to the right.
    pub(crate) fn turn(&mut self) {
        self.turns = (self.turns + 1) % 4;
    }

    /// Find the direction of a push for somebody who looks this way.
    pub(crate) fn way(self, yaw: f32) -> Facing {
        let ahead = Facing::from_yaw(yaw) as usize;
        let mut ways = Facing::ALL.into_iter().cycle();
        let way = ways.nth(ahead + usize::from(self.turns));
        way.expect("an endless circle")
    }

    /// Name the way to use the hammer by its text key.
    pub(crate) fn key(self) -> &'static str {
        match self.mode {
            HammerMode::Flatten => "hammer.flatten",
            HammerMode::Push => "hammer.push",
            HammerMode::Split => "hammer.split",
        }
    }

    /// Name the direction of a push by its text key, as the player sees it.
    pub(crate) fn side(self) -> &'static str {
        match self.turns {
            0 => "hammer.ahead",
            1 => "hammer.right",
            2 => "hammer.back",
            _ => "hammer.left",
        }
    }
}

/// Everything that decides how the metal on one anvil looks.
#[derive(Clone, Copy, PartialEq, TypedBuilder)]
struct Shown {
    block: BlockId,
    stack: ItemStack,
    light: u8,
    glow: Glow,
}

/// The model of the metal on one anvil together with the state that it shows.
#[derive(Component)]
struct AnvilModel {
    pos: BlockPos,
    shown: Shown,
}

/// Look up the anvils and what lies on them.
#[derive(SystemParam)]
struct Smithy<'w> {
    content: Res<'w, ClientContent>,
    anvils: Res<'w, Anvils>,
    clock: Res<'w, ClientClock>,
    light: Res<'w, ClientLight>,
    terrain: TerrainQuery<'w>,
}

impl Smithy<'_> {
    /// Look at one anvil. Only metal shows, which a changed pack may not know any more.
    fn look(&self, pos: BlockPos) -> Option<Shown> {
        let stack = *self.anvils.get(pos)?;
        let content = &self.content.0;
        content.workpiece(&stack)?;
        let block = self.terrain.target(pos)?;
        content.blocks.def(block)?.anvil()?;
        let hours = self.clock.now().total_hours;
        let degrees = stack.degrees(hours);
        // The anvil itself lets no light into its cell.
        let light = self.light.sample(BlockPos(pos.0 + IVec3::Y));
        Some(
            Shown::builder()
                .block(block)
                // The color tells the heat.
                .stack(ItemStack { hot: None, ..stack })
                .light(light)
                .glow(Glow::new(degrees))
                .build(),
        )
    }
}

/// Draw metal in the color of its heat, with green frames where it is missing and purple ones
/// where it is too much.
#[derive(SystemParam)]
struct AnvilMesher<'w> {
    content: Res<'w, ClientContent>,
    assets: Res<'w, ClientAssets>,
    meshes: ResMut<'w, Assets<Mesh>>,
    frames: ResMut<'w, Assets<GizmoAsset>>,
}

impl AnvilMesher<'_> {
    /// The darker one of two tones, which make the voxels countable.
    const TONE: f32 = 0.82;
    /// Where metal is missing, and where there is too much of it.
    const FRAMES: [Color; 2] =
        [Color::srgb(0.16, 0.95, 0.3), Color::srgb(0.5, 0., 0.85)];

    /// Upload the metal in its color.
    fn draw(&mut self, shown: &Shown) -> Handle<Mesh> {
        let content = &self.content.0;
        let piece = content.workpiece(&shown.stack).expect("checked metal");
        let def = content.blocks.def(shown.block).expect("checked anvil");
        let data = self.metal(&piece, def, shown);
        self.meshes.add(Terrain::mesh(data))
    }

    /// Upload the frames around everything that is left to do, however hot it is.
    fn frame(&mut self, shown: &Shown) -> Handle<GizmoAsset> {
        let content = &self.content.0;
        let piece = content.workpiece(&shown.stack).expect("checked metal");
        let def = content.blocks.def(shown.block).expect("checked anvil");
        let mut frames = GizmoAsset::new();
        if let Some((shape, billet)) = piece.shape {
            let layers = billet.bar.layers().into_iter();
            let goals = shape.goal.layers();
            for (y, (now, goal)) in
                (def.working_face()..).zip(layers.zip(goals))
            {
                let [missing, extra] = Self::FRAMES;
                BlankMesher::outline(&mut frames, y, &(goal - now), missing);
                BlankMesher::outline(&mut frames, y, &(now - goal), extra);
            }
        }
        self.frames.add(frames)
    }

    /// Show every open side of the metal, on top of its anvil.
    fn metal(
        &self,
        piece: &Workpiece<'_>,
        anvil: &BlockDef,
        shown: &Shown,
    ) -> ChunkMeshData {
        let atlas = &self.assets.atlas;
        let glow = shown.glow.color();
        let billet = self.content.0.items.def(piece.metal.billet);
        let billet = billet.expect("the piece of a metal");
        let uvs = match (glow, &billet.model) {
            (Some(_), _) => [atlas.white(); 6],
            (None, Some(model)) => {
                model.textures.each_ref().map(|it| atlas.uv(it.path()))
            },
            (None, None) => [atlas.uv(&billet.texture); 6],
        };
        let light = shown.glow.level(shown.light);
        let color = glow.unwrap_or(Vec3::ONE);
        let bar = piece.bar();
        let face = anvil.working_face();
        let sides = Self::sides(&bar).map(|(side, at, height)| {
            let odd = (at.0 + at.1 + height) % 2 == 1;
            let tone = if odd { Self::TONE } else { 1. };
            let tint = PackedTint::from((color * tone).to_array());
            let bounds = Bar::voxel(face, at, height);
            (VoxelFace { face: side, bounds }, tint)
        });
        ChunkMeshData::of_faces(sides, &uvs, light)
    }

    /// List the sides of all voxels that nothing covers, by their column and their height.
    fn sides(bar: &Bar) -> impl Iterator<Item = (Face, (u8, u8), u8)> + '_ {
        Bar::columns()
            .flat_map(|at| (1..=bar.height(at)).map(move |y| (at, y)))
            .flat_map(|(at, y)| Face::ALL.map(|face| (face, at, y)))
            .filter(|&(face, (x, z), y)| match face {
                Face::Up => bar.height((x, z)) == y,
                // Metal lies firmly on the anvil and on itself.
                Face::Down => false,
                _ => {
                    let step = face.normal();
                    // A step off the first column wraps to one that never exists.
                    let [x, z] = [(x, step.x), (z, step.z)]
                        .map(|(at, step)| at.wrapping_add_signed(step as i8));
                    bar.height((x, z)) < y
                },
            })
    }
}

impl AnvilModel {
    /// Thin lines would drown in the glow.
    const LINE: f32 = 3.;

    /// Keep one model on every loaded anvil and rebuild it only for a visible change.
    fn sync(
        mut commands: Commands<'_, '_>,
        smithy: Smithy<'_>,
        (origin, terrain): (Res<'_, RenderOrigin>, Res<'_, Terrain>),
        mut mesher: AnvilMesher<'_>,
        mut models: Query<'_, '_, (Entity, &mut Self, &mut Mesh3d, &mut Gizmo)>,
        mut missing: Local<'_, HashSet<BlockPos>>,
    ) {
        missing.extend(smithy.anvils.iter().map(|(pos, _)| pos));
        for (entity, mut model, mut mesh, mut frames) in &mut models {
            let Some(next) = smithy.look(model.pos) else {
                commands.entity(entity).despawn();
                continue;
            };
            missing.remove(&model.pos);
            let last = model.shown;
            if last != next {
                model.shown = next;
                mesh.0 = mesher.draw(&next);
            }
            if (last.block, last.stack) != (next.block, next.stack) {
                frames.handle = mesher.frame(&next);
            }
        }
        for pos in missing.drain() {
            let Some(shown) = smithy.look(pos) else {
                continue;
            };
            let handle = mesher.frame(&shown);
            let mesh = Mesh3d(mesher.draw(&shown));
            let layer = RenderLayer::Opaque;
            let model = terrain.spawn(&mut commands, &origin, pos, layer, mesh);
            let frames = Gizmo {
                handle,
                // Many lines share a plane with the metal or the anvil.
                depth_bias: -0.001,
                ..default()
            };
            let this = Self { pos, shown };
            commands
                .entity(model)
                .insert((this, frames, Framed(Self::LINE)));
        }
    }
}

/// The lines of flying sparks, which are thinner than any other.
#[derive(Default, Reflect, GizmoConfigGroup)]
struct Glint;

impl Glint {
    /// Tell whether anything draws these lines, which takes a window.
    fn is_known(store: Option<Res<'_, GizmoConfigStore>>) -> bool {
        store.is_some_and(|store| store.get_config::<Self>().is_some())
    }
}

/// One glowing crumb on its way to the ground.
struct Spark {
    at: DVec3,
    /// Blocks per second.
    speed: Vec3,
    /// Seconds until it has burnt out.
    left: f32,
}

/// Everything that still flies. Nobody else needs to know of it.
#[derive(Default)]
struct Sparks(Vec<Spark>);

impl Sparks {
    const COUNT: usize = 18;
    const LIFE: f32 = 0.45;
    const GRAVITY: f32 = 9.;
    /// A spark looks like a streak as long as its way in this time.
    const STREAK: f32 = 0.03;
    const WIDTH: f32 = 9.;
    /// The color of a fresh spark, brighter than anything else.
    const COLOR: Vec3 = Vec3::new(1., 0.8, 0.4);

    /// Throw some sparks out from where a hammer has hit.
    fn burst(&mut self, at: DVec3) {
        self.0.extend((0..Self::COUNT).map(|_| {
            let way = Vec2::from_angle(fastrand::f32() * std::f32::consts::TAU);
            let out = way * (0.5 + fastrand::f32() * 1.6);
            Spark {
                at,
                speed: out.extend(0.6 + fastrand::f32() * 1.8).xzy(),
                left: Self::LIFE * (0.5 + fastrand::f32() * 0.5),
            }
        }));
    }

    /// Let all sparks fall for a moment, and forget those that have burnt out.
    fn advance(&mut self, seconds: f32) {
        for spark in &mut self.0 {
            spark.speed.y -= Self::GRAVITY * seconds;
            spark.at += (spark.speed * seconds).as_dvec3();
            spark.left -= seconds;
        }
        self.0.retain(|spark| spark.left > 0.);
    }

    /// Follow every blow that the server lets us hear.
    fn fly(
        mut sparks: Local<'_, Self>,
        mut noises: MessageReader<'_, '_, WorldNoise>,
        time: Res<'_, Time>,
        origin: Res<'_, RenderOrigin>,
        mut gizmos: Gizmos<'_, '_, Glint>,
    ) {
        for noise in noises.read() {
            if noise.noise == Noise::Hammer {
                sparks.burst(noise.position);
            }
        }
        sparks.advance(time.delta_secs());
        for spark in &sparks.0 {
            let Vec3 { x, y, z } = Self::COLOR;
            let left = spark.left / Self::LIFE;
            let color = Color::linear_rgba(x, y, z, left.sqrt());
            let at = origin.relative(spark.at);
            gizmos.line(at, at - spark.speed * Self::STREAK, color);
        }
    }
}

impl Anvils {
    /// Take over what lies on an anvil that the client knows.
    pub(crate) fn change(
        this: &mut impl std::ops::DerefMut<Target = Self>,
        pos: BlockPos,
        block: Option<BlockId>,
        stack: Option<ItemStack>,
        content: &Content,
    ) {
        let anvil = block
            .and_then(|block| content.blocks.def(block))
            .and_then(BlockDef::anvil);
        match stack.filter(|_| anvil.is_some()) {
            Some(stack) => Self::set(this, pos, stack),
            None => Self::forget(this, pos),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::FRAC_PI_2;

    use super::*;
    use crate::tests::Harness;
    use voxelith_core::{Billet, ChunkPos, HammerBlow, Hot, Load, Smithing};
    use voxelith_protocol::{AnvilChanged, TerrainEvent};

    impl Harness {
        /// Where the only anvil of a session stands.
        pub(crate) const ANVIL: BlockPos = BlockPos(IVec3::new(4, 4, 5));

        /// Stream a layer with nothing but an empty anvil.
        pub(crate) fn smithy() -> Self {
            let mut session = Self::bundled(None);
            session.block(ChunkPos(IVec3::ZERO), BlockId::AIR);
            let world = session.0.world_mut();
            let content = &world.resource::<ClientContent>().0;
            let anvil = content.blocks.id("base:copper-anvil").unwrap();
            world.write_message(Self::edit(Self::ANVIL, anvil));
            session.0.update();
            session
        }

        /// Heat an ingot, and begin with a shape if there is one.
        pub(crate) fn metal(
            &self,
            degrees: u16,
            piece: Option<&str>,
        ) -> ItemStack {
            let world = self.0.world();
            let content = &world.resource::<ClientContent>().0;
            let id =
                |code: &str| content.items.id(&format!("base:{code}")).unwrap();
            let hours = world.resource::<ClientClock>().now().total_hours;
            let ingot = id("copper-ingot");
            let shape = piece.map(|code| {
                content.smithing.get(ingot, id(code)).unwrap().start()
            });
            ItemStack {
                item: shape.map_or(ingot, |_| id("copper-billet")),
                hot: Some(Hot::new(degrees, hours)),
                load: shape.map(Load::Billet),
                ..ItemStack::fresh(ingot, 1, content).unwrap()
            }
        }

        /// Deliver what lies on the anvil now.
        pub(crate) fn lay(&mut self, stack: Option<ItemStack>) {
            let pos = Self::ANVIL;
            let news = TerrainEvent::Anvil(AnvilChanged { pos, stack });
            self.0.world_mut().write_message(news);
            self.0.update();
        }

        /// Find the model of the metal: the tint of its first corner, and how many lines of
        /// each color frame the voxels that are left to do.
        fn forged(&mut self) -> Option<(Entity, Vec3, [usize; 2])> {
            let world = self.0.world_mut();
            let mut models =
                world.query::<(Entity, &AnvilModel, &Mesh3d, &Gizmo)>();
            let mut models = models.iter(world);
            let (id, _, mesh, frames) = models.next()?;
            assert!(models.next().is_none(), "two models on one anvil");
            let (id, mesh, frames) =
                (id, mesh.0.clone(), frames.handle.clone());
            let world = self.0.world();
            let art = world.resource::<Assets<GizmoAsset>>();
            let art = art.get(&frames).unwrap().buffer();
            let lines = AnvilMesher::FRAMES.map(|color| {
                let color = LinearRgba::from(color);
                let ends = art.list_colors.iter();
                ends.filter(|&&it| it == color).count() / 2
            });
            let meshes = world.resource::<Assets<Mesh>>();
            let mesh = Terrain::unpack(meshes.get(&mesh).unwrap());
            let tint = <[f32; 3]>::from(mesh.colors[0]);
            Some((id, tint.into(), lines))
        }
    }

    /// The metal shows as soon as it lies there, glows by its heat and goes with its anvil.
    #[test]
    fn metal_follows_its_anvil() {
        let mut session = Harness::smithy();
        assert!(session.forged().is_none());
        let mut shown = Vec::new();
        for degrees in [1000, 700, 400, 20] {
            let ingot = session.metal(degrees, None);
            session.lay(Some(ingot));
            let (_, tint, lines) = session.forged().unwrap();
            // Nobody has chosen a shape, so nothing is left to do.
            assert_eq!(lines, [0, 0]);
            shown.push(tint);
        }
        let [hot, soft, dim, cold] = shown[..] else {
            panic!("four colors");
        };
        assert!(hot.x > 0.8 && hot.y > 0.4 && hot.z < 0.3, "{hot}");
        assert!(soft.y < hot.y && soft.x < hot.x, "{soft}");
        assert!(dim.x < soft.x && dim.y < 0.05, "{dim}");
        // Cold metal shows its own picture, which needs no tint.
        assert!(cold.min_element() > 0.6, "{cold}");
        session.lay(None);
        session.0.update();
        assert!(session.forged().is_none());
        // Something in another place, or in a layer that has left, is nobody's metal.
        let ingot = session.metal(1000, None);
        session.lay(Some(ingot));
        assert!(session.forged().is_some());
        let gone = Harness::edit(Harness::ANVIL, BlockId::AIR);
        session.0.world_mut().write_message(gone);
        session.0.update();
        session.lay(Some(ingot));
        session.0.update();
        assert!(session.forged().is_none());
    }

    /// Green frames stand where metal is missing, and purple ones where it is too much.
    #[test]
    fn frames_tell_what_is_left() {
        let mut session = Harness::smithy();
        let saw = session.metal(1000, Some("copper-saw-blade"));
        session.lay(Some(saw));
        let (model, _, [missing, extra]) = session.forged().unwrap();
        assert!(missing > 0 && extra > 0);
        let content = &session.0.world().resource::<ClientContent>().0;
        let (shape, billet) = content.workpiece(&saw).unwrap().shape.unwrap();
        let goal = shape.goal;
        let blow = HammerBlow {
            at: (8, 4),
            mode: HammerMode::Flatten,
            way: Facing::North,
        };
        let bar = shape.strike(billet.bar, blow).unwrap();
        let struck = Smithing::stroke(11, blow, &billet.bar, &bar).unwrap();
        assert_eq!((struck.min, struck.max), ([7, 12, 7], [10, 13, 10]));
        let work = |bar| ItemStack {
            load: Some(Load::Billet(Billet {
                bar,
                struck: true,
                ..billet
            })),
            ..saw
        };
        session.lay(Some(work(bar)));
        let (same, _, [less, _]) = session.forged().unwrap();
        assert_eq!(same, model);
        assert!(less < missing, "{less} {missing}");
        // This never stays on an anvil, but it shows that nothing is left over.
        session.lay(Some(work(goal)));
        assert_eq!(session.forged().unwrap().2, [0, 0]);
    }

    /// Cooling changes the color of the metal, and in the end not even that. The frames only
    /// follow the work.
    #[test]
    fn cooling_draws_no_frames() {
        let mut session = Harness::smithy();
        let handles = |session: &mut Harness| {
            let world = session.0.world_mut();
            let mut models =
                world.query_filtered::<(&Mesh3d, &Gizmo), With<AnvilModel>>();
            let (mesh, frames) = models.single(world).unwrap();
            (mesh.0.clone(), frames.handle.clone())
        };
        let mut seen = Vec::new();
        for degrees in [1000, 900, 280, 150, 20] {
            let saw = session.metal(degrees, Some("copper-saw-blade"));
            session.lay(Some(saw));
            seen.push(handles(&mut session));
        }
        // An ingot out of the fire a minute ago looks like one that never was in there.
        let mut saw = session.metal(20, Some("copper-saw-blade"));
        saw.hot = None;
        session.lay(Some(saw));
        seen.push(handles(&mut session));
        let meshes = seen.iter().map(|(mesh, _)| mesh);
        let meshes: std::collections::HashSet<_> = meshes.collect();
        assert_eq!(meshes.len(), 3, "two colors and the plain picture");
        assert!(seen.iter().all(|(_, frames)| *frames == seen[0].1));
        let knife = session.metal(20, Some("copper-knife-blade"));
        session.lay(Some(knife));
        assert_ne!(handles(&mut session).1, seen[0].1);
    }

    /// A push goes where the player looks, and one click turns it to the right.
    #[test]
    fn pushes_turn_with_the_player() {
        let mut hammering = Hammering::default();
        for (turns, ways, side) in [
            (0, [Facing::North, Facing::West], "hammer.ahead"),
            (1, [Facing::East, Facing::North], "hammer.right"),
            (2, [Facing::South, Facing::East], "hammer.back"),
            (3, [Facing::West, Facing::South], "hammer.left"),
        ] {
            assert_eq!(hammering.turns, turns);
            // A positive yaw looks to the left.
            let seen = [0., FRAC_PI_2].map(|yaw| hammering.way(yaw));
            assert_eq!(seen, ways);
            assert_eq!(hammering.side(), side);
            hammering.turn();
        }
        assert_eq!(hammering, Hammering::default());
    }

    /// Sparks fall, and all of them burn out soon.
    #[test]
    fn sparks_burn_out() {
        let mut sparks = Sparks::default();
        sparks.burst(DVec3::new(4.5, 4.75, 5.5));
        assert_eq!(sparks.0.len(), Sparks::COUNT);
        let steps = (0..60).take_while(|_| {
            sparks.advance(1. / 60.);
            !sparks.0.is_empty()
        });
        assert!((10..40).contains(&steps.count()));
    }
}
