//! Show what the game knows about the space around the player.
use std::sync::Arc;

use bevy::{ecs::system::SystemParam, prelude::*};
use voxelith_core::{
    AirSide, BlockId, BlockPos, CellarFlaw, Face, FoodDef, Leak, Room, Rooms,
    Space, Survey,
};

use crate::{
    AppState, ClientChunks, ClientContent, ClientSet, Motion, Paused,
    climate::{ClientClimate, ClientClock},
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

/// How fast food spoils, compared with a box at 20 °C, in the steps that people see. Finer
/// ones would redraw a label with every breeze.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Rate(f32);

impl From<f32> for Rate {
    /// Round to hundredths.
    fn from(rate: f32) -> Self {
        Self((rate * 100.).round() / 100.)
    }
}

impl Rate {
    /// Say it in the words of a language.
    pub(crate) fn words(self, locale: &Locale<'_>) -> String {
        locale.format("cellar.rate", &[("rate", format!("{:.2}", self.0))])
    }
}

/// What a place does to the food in a container there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Keeping {
    pub(crate) rate: Rate,
    pub(crate) place: Place,
}

/// The kind of place around a container, with the first reason against a cellar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// Nobody expects a cellar here, or the terrain has not arrived yet.
    Elsewhere,
    Cellar,
    /// The air gets out through this cell.
    Draft(BlockPos),
    /// No cellar is as large as this, whether it is closed or not.
    Large,
    /// The sun shines in through the window in this cell.
    Sunlight(BlockPos),
    /// This block is on that side of the room and no wall for a cellar.
    Wall(Face, BlockId, BlockPos),
}

/// Everything that decides how long food keeps in some place.
#[derive(SystemParam)]
pub(crate) struct Larder<'w> {
    rooms: ResMut<'w, ClientRooms>,
    chunks: Res<'w, ClientChunks>,
    content: Res<'w, ClientContent>,
    climate: Res<'w, ClientClimate>,
    clock: Res<'w, ClientClock>,
}

impl Larder<'_> {
    /// Tell how fast food spoils in a closed container now, by the rules of the server.
    /// `None` without a climate.
    pub(crate) fn rate(&mut self, pos: BlockPos, factor: f32) -> Option<f32> {
        let weather = self.climate.weather_at(pos, &self.clock.now())?;
        let layer = |chunk| self.chunks.snapshot(chunk);
        // The answers last, and nothing else in the game depends on a change of them.
        let rooms = &mut self.rooms.bypass_change_detection().0;
        let survey = rooms.survey(pos, &self.content.0.blocks, layer);
        let cellar = survey.space.cellar();
        Some(FoodDef::decay(weather.temperature, cellar, factor))
    }

    /// Describe the space around a cell by the rules of the server.
    pub(crate) fn survey(&mut self, pos: BlockPos) -> Arc<Survey> {
        let layer = |chunk| self.chunks.snapshot(chunk);
        let rooms = &mut self.rooms.bypass_change_detection().0;
        rooms.survey(pos, &self.content.0.blocks, layer)
    }

    /// Judge the place of a container by the rules of the server. `None` without a climate.
    pub(crate) fn keeping(
        &mut self,
        pos: BlockPos,
        factor: f32,
    ) -> Option<Keeping> {
        let rate = self.rate(pos, factor)?.into();
        let blocks = &self.content.0.blocks;
        let layer = |chunk| self.chunks.snapshot(chunk);
        // The survey behind the rate is still at hand.
        let rooms = &mut self.rooms.bypass_change_detection().0;
        let (survey, leak) = rooms.inspect(pos, blocks, layer);
        let place = match &survey.space {
            Space::Closed(room) => match room.flaw() {
                None => Place::Cellar,
                Some(CellarFlaw::Sunlight((cell, face))) => {
                    Place::Sunlight(BlockPos(cell.0 + face.normal()))
                },
                Some(CellarFlaw::Wall((cell, face))) => {
                    let block = |pos: BlockPos| {
                        Some(layer(pos.chunk())?.get(pos.local()))
                    };
                    // A slab can close the side from within the cell.
                    let own = block(cell)
                        .and_then(|id| blocks.def(id))
                        .is_some_and(|def| def.seals(face));
                    let wall = if own {
                        cell
                    } else {
                        BlockPos(cell.0 + face.normal())
                    };
                    let id = block(wall).unwrap_or(BlockId::AIR);
                    Place::Wall(face, id, wall)
                },
            },
            Space::Drafty => {
                let gap = |(cell, face): AirSide| {
                    Place::Draft(BlockPos(cell.0 + face.normal()))
                };
                match leak {
                    Some(Leak::Gap(side)) => gap(side),
                    Some(Leak::Limit(_)) => Place::Large,
                    // Out in the open the sky is no news.
                    Some(Leak::Sky(side))
                        if blocks.is_sheltered(pos, layer) =>
                    {
                        gap(side)
                    },
                    _ => Place::Elsewhere,
                }
            },
            _ => Place::Elsewhere,
        };
        Some(Keeping { rate, place })
    }
}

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
        let eye = BlockPos::from(self.motion.pose.eye());
        let blocks = &self.content.0.blocks;
        let layer = |chunk| self.chunks.snapshot(chunk);
        let rooms = &mut self.rooms.0;
        let (survey, leak) = rooms.inspect(eye, blocks, layer);
        (survey, leak.map(Leak::side))
    }

    /// Describe the space in one line of the debug panel. Not every world lets it tell a
    /// place.
    pub(crate) fn line(&mut self, locale: &Locale<'_>, places: bool) -> String {
        let (survey, leak) = self.survey();
        match &survey.space {
            Space::Filled => locale.text("debug.room.filled").to_owned(),
            Space::Unknown => locale.text("debug.room.unknown").to_owned(),
            Space::Drafty => {
                let (cell, face) = leak.expect("a draft has a way out");
                let gap = cell.0 + face.normal();
                let [x, y, z] = gap.to_array().map(|at| at.to_string());
                let limit = Room::CELLAR.to_string();
                locale.format(
                    if places {
                        "debug.room.drafty"
                    } else {
                        "debug.room.drafty_plain"
                    },
                    &[("limit", limit), ("x", x), ("y", y), ("z", z)],
                )
            },
            Space::Closed(room) => {
                let [x, y, z] =
                    room.span.size().to_array().map(|size| size.to_string());
                locale.format(
                    match (room.cellar(), room.is_warm()) {
                        (Some(_), _) => "debug.room.cellar",
                        (None, true) => "debug.room.enclosed",
                        (None, false) => "debug.room.hall",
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
    use voxelith_protocol::{ColumnClimate, ColumnUnload, TerrainEvent};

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
            let pack = if code == "air" { "core" } else { "base" };
            blocks.id(&format!("{pack}:{code}")).expect(code)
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
            self.told(true)
        }

        /// Read the line of a world that may keep the places for itself.
        fn told(&mut self, places: bool) -> String {
            let world = self.0.0.world_mut();
            let read = move |mut view: RoomView<'_>, locale: Locale<'_>| {
                view.line(&locale, places)
            };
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
        // The roof lies in the same layer, so a window needs a shaft to the sky. Glass
        // is no wall for a cellar even below the ground.
        let glass = Visit::id(&visit.0, "glass");
        visit.put(IVec3::new(0, 3, 0), glass);
        let room = cellar.replace("地窖", "室内").replace("0.40", "0.39");
        assert_eq!(visit.line(), room);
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
                .starts_with("房间: 漏风 (超过 32 格) · 漏点 -18 ")
        );
        assert_eq!(visit.told(false), "房间: 漏风 (超过 32 格)");
        let world = visit.0.0.world_mut();
        world.resource_mut::<Motion>().pose.position.x -= 5.;
        assert_eq!(visit.line(), "房间: 没有空气");
        let column = BlockPos(Visit::AT).column();
        let world = visit.0.0.world_mut();
        world.write_message(TerrainEvent::Unload(ColumnUnload(column)));
        visit.0.0.update();
        assert_eq!(visit.line(), "房间: 未知 (区块未加载)");
    }

    /// A container tells about the first thing that is wrong with the place around it.
    #[test]
    fn containers_judge_their_place() {
        let mut visit = Visit::new();
        let chest = BlockPos(Visit::AT + IVec3::new(3, 0, 2));
        let look = |visit: &mut Visit| {
            let world = visit.0.0.world_mut();
            world
                .run_system_once(move |mut larder: Larder<'_>| {
                    let keeping = larder.keeping(chest, 0.5);
                    keeping.map(|it| (it.rate.0, it.place))
                })
                .unwrap()
        };
        // Without a climate there is nothing to tell.
        assert_eq!(look(&mut visit), None);
        let summer = ColumnClimate::builder()
            .column(chest.column())
            .temperature(Box::new(std::array::from_fn(|_| 35)))
            .rainfall(Box::new(std::array::from_fn(|_| 0)))
            .sea(Box::new(std::array::from_fn(|_| 0)))
            .build();
        let world = visit.0.0.world_mut();
        world.resource_mut::<ClientClimate>().insert(summer);
        assert_eq!(look(&mut visit), Some((0.13, Place::Cellar)));
        let mut place = |cell: IVec3, code: &str| {
            let id = Visit::id(&visit.0, code);
            visit.put(cell, id);
            let (rate, place) = look(&mut visit).unwrap();
            assert!(rate > 0.13, "{rate}");
            (place, id, BlockPos(Visit::AT + cell))
        };
        let (found, id, at) = place(IVec3::new(-1, 1, 1), "planks");
        assert_eq!(found, Place::Wall(Face::West, id, at));
        // The sun reaches a window through a shaft, and without the glass it is a leak.
        let window = IVec3::new(0, 3, 0);
        for y in 4..22 {
            place(window.with_y(y), "air");
        }
        let (found, _, at) = place(window, "glass");
        assert_eq!(found, Place::Sunlight(at));
        let (found, ..) = place(window, "air");
        let Place::Draft(gap) = found else {
            panic!("{found:?}");
        };
        assert!(gap.0.xz() == at.0.xz() && gap.0.y >= at.0.y, "{gap:?}");
        // A hole right above the chest is one as well, although the rain gets in.
        for y in 1..22 {
            visit.put(IVec3::new(3, y, 2), BlockId::AIR);
        }
        assert!(matches!(look(&mut visit).unwrap().1, Place::Draft(_)));
        // Out in the open nobody expects a cellar.
        for y in 3..22 {
            for x in 0..4 {
                for z in 0..3 {
                    visit.put(IVec3::new(x, y, z), BlockId::AIR);
                }
            }
        }
        assert_eq!(look(&mut visit).unwrap().1, Place::Elsewhere);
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
