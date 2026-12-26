//! Show what the game knows about the space around the player.
use std::sync::Arc;

use bevy::{ecs::system::SystemParam, prelude::*};
use voxelith_core::{AirSide, BlockPos, Room, Rooms, Space, Survey};

use crate::{
    AppState, ClientChunks, ClientContent, ClientSet, Motion, Paused,
    i18n::Locale,
    input::{Action, Input},
    render::RenderOrigin,
    session::SessionResources,
};

pub(crate) struct RoomPlugin;

impl Plugin for RoomPlugin {
    /// Draw nothing until the player asks for the lines.
    fn build(&self, app: &mut App) {
        app.session_resource::<RoomLines>().add_systems(
            Update,
            (
                RoomLines::toggle.run_if(not(Paused::is_paused)),
                RoomLines::update.run_if(RoomLines::shown),
            )
                .chain()
                .in_set(ClientSet::Present),
        );
    }
}

/// The spaces of the mirrored terrain, whose messages keep them up to date.
#[derive(Resource, Default)]
pub(crate) struct ClientRooms(pub(crate) Rooms);

/// Everything needed to judge the space of the player.
#[derive(SystemParam)]
pub(crate) struct RoomView<'w> {
    rooms: ResMut<'w, ClientRooms>,
    chunks: Res<'w, ClientChunks>,
    content: Res<'w, ClientContent>,
    motion: Res<'w, Motion>,
}

impl RoomView<'_> {
    /// Judge the cell of the eyes, so that shallow water or a chest do not matter. A
    /// drafty space comes with the way out from there.
    fn survey(&mut self) -> (Arc<Survey>, Option<AirSide>) {
        let eye = BlockPos(self.motion.pose.eye().floor().as_ivec3());
        let blocks = &self.content.0.blocks;
        let layer = |chunk| self.chunks.snapshot(chunk);
        let rooms = &mut self.rooms.0;
        let survey = rooms.survey(eye, blocks, layer);
        (survey, rooms.leak(eye, blocks, layer))
    }

    /// Describe the space in one line of the debug panel.
    pub(crate) fn line(&mut self, locale: &Locale<'_>) -> String {
        let (survey, leak) = self.survey();
        match &survey.space {
            Space::Filled => locale.text("debug.room.filled").to_owned(),
            Space::Unknown => locale.text("debug.room.unknown").to_owned(),
            Space::Drafty => {
                let (cell, face) = leak.expect("a draft has a way out");
                let gap = cell.0 + face.normal();
                let [x, y, z] = gap.to_array().map(|at| at.to_string());
                let limit = Room::LIMIT.to_string();
                locale.format(
                    "debug.room.drafty",
                    &[("limit", limit), ("x", x), ("y", y), ("z", z)],
                )
            },
            Space::Closed(room) => {
                let [x, y, z] =
                    room.span.size().to_array().map(|size| size.to_string());
                locale.format(
                    if room.is_cellar() {
                        "debug.room.cellar"
                    } else {
                        "debug.room.enclosed"
                    },
                    &[
                        ("x", x),
                        ("y", y),
                        ("z", z),
                        ("cells", room.cells.to_string()),
                        ("sun", room.sunlit.len().to_string()),
                        ("insulation", format!("{:.2}", room.insulation)),
                    ],
                )
            },
        }
    }
}

/// The lines around the space of the player, and the answer that they show.
#[derive(Resource, Default)]
struct RoomLines {
    on: bool,
    drawn: Option<(Arc<Survey>, Option<AirSide>, Entity)>,
}

impl RoomLines {
    /// Closer to the eye than the walls that the lines lie on.
    const BIAS: f32 = -0.002;

    /// Skip all work without the lines. Conditions also run while no world is open.
    fn shown(lines: Option<Res<'_, Self>>) -> bool {
        lines.is_some_and(|lines| lines.on)
    }

    /// Switch the lines, which leave nothing behind when they are off.
    fn toggle(
        mut commands: Commands<'_, '_>,
        input: Res<'_, Input>,
        mut lines: ResMut<'_, Self>,
    ) {
        if !input.just_pressed(Action::ToggleRooms) {
            return;
        }
        lines.on = !lines.on;
        tracing::debug!("room lines shown: {}", lines.on);
        if let Some((.., old)) = lines.drawn.take() {
            commands.entity(old).despawn();
        }
    }

    /// Draw again only for another answer.
    fn update(
        mut commands: Commands<'_, '_>,
        mut lines: ResMut<'_, Self>,
        mut view: RoomView<'_>,
        origin: Res<'_, RenderOrigin>,
        mut assets: ResMut<'_, Assets<GizmoAsset>>,
    ) {
        let (survey, leak) = view.survey();
        if let Some((shown, marked, old)) = &lines.drawn {
            // Nothing but the leak shows in a draft, whichever answer it belongs to.
            let same = leak.is_some() || Arc::ptr_eq(shown, &survey);
            if same && *marked == leak {
                return;
            }
            commands.entity(*old).despawn();
        }
        let sketch = Sketch::from((&*survey, leak));
        let root = commands
            .spawn((
                DespawnOnExit(AppState::Session),
                origin.pin(sketch.corner),
                Visibility::default(),
            ))
            .with_children(|root| {
                for (i, (pen, strokes)) in
                    sketch.strokes.into_iter().enumerate()
                {
                    if strokes.is_empty() {
                        continue;
                    }
                    let mut drawing = GizmoAsset::new();
                    for [from, to] in strokes {
                        drawing.line(from, to, pen.color);
                    }
                    root.spawn(Gizmo {
                        handle: assets.add(drawing),
                        line_config: GizmoLineConfig {
                            width: pen.width,
                            ..default()
                        },
                        // Every pen covers the ones before it.
                        depth_bias: Self::BIAS * (1. + 0.1 * i as f32),
                    });
                }
            })
            .id();
        lines.drawn = Some((survey, leak, root));
    }
}

/// A line of one color, in pixels of the screen.
#[derive(Clone, Copy)]
struct Pen {
    color: Color,
    width: f32,
}

/// The lines of one space relative to a cell, in the order of the pens.
struct Sketch {
    corner: BlockPos,
    strokes: [(Pen, Vec<[Vec3; 2]>); 6],
}

impl From<(&Survey, Option<AirSide>)> for Sketch {
    /// Outline a room and mark its windows, or mark the leak of a drafty space.
    fn from((survey, leak): (&Survey, Option<AirSide>)) -> Self {
        let (mut outline, mut windows, mut leaks) =
            (Vec::new(), Vec::new(), Vec::new());
        let corner = match (&survey.space, leak) {
            (Space::Closed(room), _) => {
                let corner = BlockPos(room.span.min);
                outline = Self::outline(survey, room);
                for &side in &room.sunlit {
                    windows.extend(Self::window(corner, side));
                }
                corner
            },
            (_, Some(leak)) => {
                leaks.extend(Self::leak(leak.0, leak));
                leak.0
            },
            _ => BlockPos(IVec3::ZERO),
        };
        // A paler or darker edge keeps each line visible in the dark and in the sun.
        let [ink, sun, wind] = Self::PENS;
        let strokes = [
            (ink[0], outline.clone()),
            (ink[1], outline),
            (sun[0], windows.clone()),
            (sun[1], windows),
            (wind[0], leaks.clone()),
            (wind[1], leaks),
        ];
        Self { corner, strokes }
    }
}

impl Sketch {
    /// The edge and the core of the outline, the windows and the leak.
    ///
    /// Without antialiasing only whole pixels keep a line even.
    const PENS: [[Pen; 2]; 3] = [
        [
            Pen {
                color: Color::srgba(0.922, 0.91, 0.878, 0.08),
                width: 3.,
            },
            Pen {
                color: Color::srgba(0.063, 0.071, 0.086, 0.92),
                width: 1.,
            },
        ],
        [
            Pen {
                color: Color::srgba(0.071, 0.078, 0.094, 0.45),
                width: 4.,
            },
            Pen {
                color: Color::srgba(0.902, 0.769, 0.353, 0.95),
                width: 2.,
            },
        ],
        [
            Pen {
                color: Color::srgba(1., 0.961, 0.933, 0.16),
                width: 4.,
            },
            Pen {
                color: Color::srgba(0.784, 0.294, 0.243, 0.95),
                width: 2.,
            },
        ],
    ];

    /// Follow the edges where the walls of a room meet, each straight run as one line.
    fn outline(survey: &Survey, room: &Room) -> Vec<[Vec3; 2]> {
        let size = room.span.size();
        let mut lines = Vec::new();
        for axes in [
            [IVec3::X, IVec3::Y, IVec3::Z],
            [IVec3::Y, IVec3::Z, IVec3::X],
            [IVec3::Z, IVec3::X, IVec3::Y],
        ] {
            let [along, u, v] = axes;
            let [length, width, height] = axes.map(|axis| size.dot(axis));
            // Whether an edge shows at this place. The four cells around it decide.
            let edge = |at: IVec3| {
                let [a, b, c, d] = [IVec3::ZERO, u, v, u + v].map(|back| {
                    survey.contains(BlockPos(room.span.min + at - back))
                });
                // Two cells side by side make a flat wall, two across a corner do not.
                (a ^ b ^ c ^ d) || (a == d && a != b)
            };
            for i in 0..=width {
                for j in 0..=height {
                    let foot = u * i + v * j;
                    let mut start = None;
                    // One step beyond the end closes the last run.
                    for step in 0..=length {
                        let at = foot + along * step;
                        if step < length && edge(at) {
                            start.get_or_insert(at);
                        } else if let Some(from) = start.take() {
                            lines.push([from.as_vec3(), at.as_vec3()]);
                        }
                    }
                }
            }
        }
        lines
    }

    /// Find the middle of a side and two steps from there to its edges.
    fn plane(corner: BlockPos, (cell, face): AirSide) -> [Vec3; 3] {
        let normal = face.normal().as_vec3();
        let middle = (cell.0 - corner.0).as_vec3() + 0.5 + normal * 0.5;
        // The second step points up on a wall.
        let across = normal.zxy().abs();
        let (u, v) = if across.y > 0. {
            (normal.yzx().abs(), across)
        } else {
            (across, normal.yzx().abs())
        };
        [middle, u * 0.5, v * 0.5]
    }

    /// Mark a window by a diamond and a short ray towards the sky.
    fn window(
        corner: BlockPos,
        side: AirSide,
    ) -> impl Iterator<Item = [Vec3; 2]> {
        let [middle, u, v] = Self::plane(corner, side);
        let tips = [u, v, -u, -v].map(|step| middle + step);
        let [a, b, c, d] = tips;
        let ray = [middle, middle + Vec3::Y * 0.8];
        [[a, b], [b, c], [c, d], [d, a], ray].into_iter()
    }

    /// Mark a leak by a dashed frame and a small cross.
    fn leak(
        corner: BlockPos,
        side: AirSide,
    ) -> impl Iterator<Item = [Vec3; 2]> {
        let [middle, u, v] = Self::plane(corner, side);
        let corners = [u + v, v - u, -u - v, u - v];
        let next = corners.into_iter().cycle().skip(1);
        let dashes =
            corners.into_iter().zip(next).flat_map(move |(from, to)| {
                [0., 0.4, 0.8].map(|start| {
                    [start, start + 0.2]
                        .map(|part| middle + from.lerp(to, part))
                })
            });
        let cross =
            [u + v, u - v].map(|arm| [middle - arm * 0.5, middle + arm * 0.5]);
        dashes.chain(cross)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Harness;
    use bevy::{ecs::system::RunSystemOnce, math::DVec3};
    use voxelith_core::{BlockId, ChunkStorage};
    use voxelith_protocol::{ColumnUnload, TerrainEvent};

    /// A player in a small house of real blocks.
    struct Visit(Harness);

    impl Visit {
        /// The lowest corner of the air, which the player stands in.
        const AT: IVec3 = IVec3::new(-18, 170, 47);
        const SIZE: IVec3 = IVec3::new(4, 3, 3);

        /// Stream one column with the house in it.
        fn new() -> Self {
            let mut mirror = Harness::bundled(None);
            let chunk = BlockPos(Self::AT).chunk();
            mirror.fill_air_except(chunk);
            let earth = Self::id(&mirror, "rammed-earth");
            let mut layer = ChunkStorage::Uniform(earth);
            let [width, height, depth] = Self::SIZE.to_array();
            for x in 0..width {
                for y in 0..height {
                    for z in 0..depth {
                        let cell = BlockPos(Self::AT + IVec3::new(x, y, z));
                        layer.set(cell.local(), BlockId::AIR);
                    }
                }
            }
            mirror.send_layer(chunk, layer);
            let world = mirror.0.world_mut();
            world.resource_mut::<Motion>().pose.position =
                Self::AT.as_dvec3() + DVec3::new(1.5, 0., 1.5);
            mirror.0.update();
            Self(mirror)
        }

        /// Resolve a shipped block.
        fn id(mirror: &Harness, code: &str) -> BlockId {
            let blocks = &mirror.0.world().resource::<ClientContent>().0.blocks;
            blocks.id(&format!("base:{code}")).expect(code)
        }

        /// Press a key for one frame.
        fn tap(&mut self, key: KeyCode) {
            Harness::press_key(&mut self.0.0, key);
            self.0.0.update();
            Harness::release_key(&mut self.0.0, key);
            self.0.0.update();
        }

        /// Change one cell through the event stream of the server.
        fn put(&mut self, cell: IVec3, id: BlockId) {
            let edit = Harness::edit(BlockPos(Self::AT + cell), id);
            self.0.0.world_mut().write_message(edit);
            self.0.0.update();
        }

        /// Read the line of the debug panel.
        fn line(&mut self) -> String {
            let world = self.0.0.world_mut();
            let read =
                |mut view: RoomView<'_>, locale: Locale<'_>| view.line(&locale);
            world.run_system_once(read).unwrap()
        }

        /// Count the drawings, which come in pairs of an edge and a core.
        fn drawings(&mut self) -> usize {
            let world = self.0.0.world_mut();
            world.query::<&Gizmo>().iter(world).count()
        }
    }

    /// The line follows edits, streaming and the player, in the words of the language.
    #[test]
    fn debug_line_describes_the_space() {
        let mut visit = Visit::new();
        let cellar = "房间: 地窖 4×3×3 (36 格) · 阳光泄漏 0 · 保温 0.40";
        assert_eq!(visit.line(), cellar);
        // The roof lies in the same layer, so a window needs a shaft to the sky.
        let glass = Visit::id(&visit.0, "glass");
        visit.put(IVec3::new(0, 3, 0), glass);
        assert_eq!(visit.line(), cellar.replace("0.40", "0.39"));
        for y in 4..22 {
            visit.put(IVec3::new(0, y, 0), BlockId::AIR);
        }
        assert_eq!(
            visit.line(),
            "房间: 室内 4×3×3 (36 格) · 阳光泄漏 1 · 保温 0.39"
        );
        visit.put(IVec3::new(0, 3, 0), BlockId::AIR);
        assert!(
            visit
                .line()
                .starts_with("房间: 漏风 (超过 14 格) · 漏点 -18 ")
        );
        let world = visit.0.0.world_mut();
        world.resource_mut::<Motion>().pose.position.x -= 5.;
        assert_eq!(visit.line(), "房间: 没有空气");
        let column = BlockPos(Visit::AT).chunk().0.xz();
        let world = visit.0.0.world_mut();
        world.write_message(TerrainEvent::Unload(ColumnUnload(column)));
        visit.0.0.update();
        assert_eq!(visit.line(), "房间: 未知 (区块未加载)");
    }

    /// The panel itself shows the line once it is open.
    #[test]
    fn f3_includes_the_room() {
        let mut visit = Visit::new();
        visit.tap(KeyCode::F3);
        let world = visit.0.0.world_mut();
        let mut texts = world.query::<&Text>();
        assert!(
            texts
                .iter(world)
                .any(|text| text.0.contains("\n房间: 地窖"))
        );
    }

    /// F4 draws only while it is on, and again only for another answer.
    #[test]
    fn f4_outlines_the_room_until_it_is_off() {
        let mut visit = Visit::new();
        assert_eq!(visit.drawings(), 0);
        visit.tap(KeyCode::F4);
        assert_eq!(visit.drawings(), 2);
        let shown = |visit: &Visit| {
            let lines = visit.0.0.world().resource::<RoomLines>();
            lines.drawn.as_ref().map(|(.., root)| *root)
        };
        let first = shown(&visit);
        assert!(first.is_some());
        // Neither time nor a step within the room draws anything.
        let world = visit.0.0.world_mut();
        world.resource_mut::<Motion>().pose.position.x += 1.;
        visit.0.0.update();
        assert_eq!(shown(&visit), first);
        let door = Visit::id(&visit.0, "fence-gate-open");
        visit.put(IVec3::new(-1, 1, 1), door);
        assert_ne!(shown(&visit), first);
        visit.tap(KeyCode::F4);
        assert_eq!((visit.drawings(), shown(&visit)), (0, None));
    }

    /// Lines stay as they are above the world, over missing terrain and before a gap.
    #[test]
    fn f4_draws_once_wherever_the_player_waits() {
        let mut visit = Visit::new();
        visit.put(IVec3::new(-1, 1, 1), BlockId::AIR);
        visit.tap(KeyCode::F4);
        let missing = DVec3::new(5000., 170., 5000.);
        let above = Visit::AT.as_dvec3().with_y(390.);
        let home = Visit::AT.as_dvec3() + DVec3::new(1.5, 0., 1.5);
        let mut roots = Vec::new();
        for place in [missing, above, home] {
            let world = visit.0.0.world_mut();
            world.resource_mut::<Motion>().pose.position = place;
            visit.0.0.update();
            let shown = |visit: &Visit| {
                let lines = visit.0.0.world().resource::<RoomLines>();
                lines.drawn.as_ref().map(|(.., root)| *root)
            };
            let root = shown(&visit).expect("a drawing");
            visit.0.0.update();
            assert_eq!(shown(&visit), Some(root), "{place}");
            assert!(!roots.contains(&root));
            roots.push(root);
        }
    }

    /// A box has twelve edges, whatever its size, and a niche adds its own.
    #[test]
    fn outlines_join_straight_runs() {
        let mut visit = Visit::new();
        let edges = |visit: &mut Visit| {
            let world = visit.0.0.world_mut();
            let survey = world
                .run_system_once(|mut view: RoomView<'_>| view.survey())
                .unwrap();
            Sketch::from((&*survey.0, survey.1)).strokes[1].1.clone()
        };
        let lines = edges(&mut visit);
        assert_eq!(lines.len(), 12);
        let total: f32 = lines.iter().map(|[a, b]| a.distance(*b)).sum();
        assert!((total - 4. * (4. + 3. + 3.)).abs() < 1e-4);
        visit.put(IVec3::new(-1, 1, 1), BlockId::AIR);
        assert_eq!(edges(&mut visit).len(), 24);
    }

    /// Marks lie on their side of the cell. The leak stays inside, the ray points up.
    #[test]
    fn marks_lie_on_the_side_of_the_cell() {
        let corner = BlockPos(IVec3::new(5, 60, -9));
        let cell = BlockPos(corner.0 + IVec3::new(1, 2, 3));
        for face in voxelith_core::Face::ALL {
            let normal = face.normal().as_vec3();
            let middle = Vec3::new(1.5, 2.5, 3.5) + normal * 0.5;
            let on_plane = |at: Vec3| {
                let step = at - middle;
                step.dot(normal).abs() < 1e-5
                    && step.abs().max_element() < 0.5 + 1e-5
            };
            let leak: Vec<_> = Sketch::leak(corner, (cell, face)).collect();
            assert_eq!(leak.len(), 14);
            assert!(leak.iter().flatten().all(|&at| on_plane(at)), "{face:?}");
            let window: Vec<_> = Sketch::window(corner, (cell, face)).collect();
            let (ray, diamond) = window.split_last().unwrap();
            assert!(diamond.iter().flatten().all(|&at| on_plane(at)));
            assert_eq!(*ray, [middle, middle + Vec3::Y * 0.8]);
        }
    }
}
