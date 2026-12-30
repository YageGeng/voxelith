//! Show a picture of the map with everything that moves over it, in the corner as well as on
//! the whole page.
use bevy::{
    asset::RenderAssetUsages,
    ecs::system::SystemParam,
    image::ImageSampler,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};
use voxelith_core::BlockPos;
use voxelith_protocol::{AnimalAct, AnimalCare, AnimalPose, SheetRequest};

use super::{
    art::{Kit, MapArt},
    chart::Chart,
    easel::{Easel, Layers},
    frame::Frame,
};
use crate::{
    Motion,
    chunks::WorldBounds,
    i18n::Locale,
    ui::{Shown, palette},
};

/// A picture of the map, which is a little larger than what shows of it.
#[derive(Component, Default)]
pub(super) struct Canvas {
    /// What is painted, and which version of the map.
    picture: Option<(Frame, Layers, u64)>,
    /// What the numbers at the edge stand for: the part that shows, whether there are any
    /// marks, their version, and the cell of the player, from which the distances count.
    measured: Option<(Frame, bool, u64, IVec2)>,
}

/// The player on a map.
#[derive(Component)]
pub(super) struct Arrow;

/// An icon that does not move along with the land. It is a node of its own, so that nobody has
/// to paint the land again for it.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Badge {
    /// A pinned waypoint, which stays at the edge when its place is beyond.
    Pin,
    /// An animal with a bell, as far as the client hears of it.
    Bell,
}

/// Tells how far away a pinned waypoint beyond the edge is.
#[derive(Component)]
pub(super) struct Milestone;

/// The numbers at the edge of a canvas.
type Milestones<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static ChildOf,
        &'static mut Node,
        &'static mut Text,
    ),
    (With<Milestone>, Without<Badge>),
>;

/// The players on their canvases.
type Arrows<'w, 's> = Query<
    'w,
    's,
    (
        &'static ChildOf,
        &'static mut Node,
        &'static mut UiTransform,
        &'static mut Visibility,
    ),
    (With<Arrow>, Without<Milestone>, Without<Badge>),
>;

/// The icons that lie over the pictures.
type Badges<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Badge,
        &'static mut Node,
        &'static mut ImageNode,
    ),
>;

/// The pictures themselves.
type Canvases<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Canvas,
        &'static mut ImageNode,
        &'static Children,
    ),
    Without<Badge>,
>;

/// Shows the same map on every canvas.
#[derive(SystemParam)]
pub(super) struct Plotter<'w, 's> {
    pub(super) chart: ResMut<'w, Chart>,
    pub(super) motion: Res<'w, Motion>,
    kit: Kit<'w>,
    locale: Locale<'w>,
    bounds: Res<'w, WorldBounds>,
    time: Res<'w, Time<Real>>,
    images: ResMut<'w, Assets<Image>>,
    requests: MessageWriter<'w, SheetRequest>,
    canvases: Canvases<'w, 's>,
    milestones: Milestones<'w, 's>,
    arrows: Arrows<'w, 's>,
    badges: Badges<'w, 's>,
    animals: Query<
        'w,
        's,
        (&'static AnimalPose, &'static AnimalCare, &'static AnimalAct),
    >,
    commands: Commands<'w, 's>,
}

impl Plotter<'_, '_> {
    /// So many pixels are painted beyond each edge. Until the view has moved that far, another
    /// part of the same picture shows, which costs nothing.
    const MARGIN: u32 = 128;

    /// Fill a node with an empty canvas and the player on it.
    pub(super) fn spawn<'a>(
        parent: &'a mut ChildSpawnerCommands<'_>,
        art: &MapArt,
    ) -> EntityCommands<'a> {
        let mut canvas = parent.spawn((
            Canvas::default(),
            ImageNode::default(),
            Node {
                width: percent(100),
                height: percent(100),
                overflow: Overflow::clip(),
                ..default()
            },
        ));
        canvas.with_children(|canvas| {
            let edge = MapArt::ICON as f32;
            canvas.spawn((
                Arrow,
                Pickable::IGNORE,
                ImageNode::new(art.arrow.clone()),
                Visibility::Hidden,
                Node {
                    position_type: PositionType::Absolute,
                    width: px(edge),
                    height: px(edge),
                    ..default()
                },
            ));
        });
        canvas
    }

    /// Show a frame on a canvas, and ask for whatever the client does not know of it yet.
    pub(super) fn show(
        &mut self,
        entity: Entity,
        frame: Frame,
        layers: Layers,
    ) {
        self.turn(entity, &frame);
        self.decorate(entity, &frame, layers);
        if layers.land {
            self.chart.want(
                frame.sheets(),
                self.bounds.border,
                self.time.elapsed(),
                &mut self.requests,
            );
        }
        self.paint(entity, &frame, layers);
        let here = BlockPos::from(self.motion.pose.position).0.xz();
        let sight = Some((frame, layers.marks, self.chart.marked(), here));
        let Ok((mut canvas, ..)) = self.canvases.get_mut(entity) else {
            return;
        };
        if canvas.measured != sight || self.locale.is_changed() {
            canvas.measured = sight;
            self.measure(entity, &frame, layers, here);
        }
    }

    /// Bring the right part of the picture onto the canvas. It is only painted again when the
    /// view leaves it, or when something in it has changed.
    fn paint(&mut self, entity: Entity, frame: &Frame, layers: Layers) {
        let Ok((mut canvas, mut node, _)) = self.canvases.get_mut(entity)
        else {
            return;
        };
        let known = canvas.picture.filter(|(picture, old, version)| {
            *old == layers
                && *version == self.chart.version(picture.sheets(), layers)
        });
        let window = known.and_then(|(picture, ..)| picture.window(frame));
        if window.is_some() {
            if node.rect != window {
                node.rect = window;
            }
            return;
        }
        let picture = frame.grown(Self::MARGIN);
        let version = self.chart.version(picture.sheets(), layers);
        let first = canvas.picture.is_none();
        canvas.picture = Some((picture, layers, version));
        node.rect = picture.window(frame);
        let easel = Easel::builder()
            .art(&self.kit.art)
            .chart(&self.chart)
            .frame(picture)
            .layers(layers)
            .build();
        let mut image = Image::new(
            Extent3d {
                width: picture.size.x,
                height: picture.size.y,
                ..default()
            },
            TextureDimension::D2,
            easel.paint().into_flattened(),
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::RENDER_WORLD,
        );
        image.sampler = ImageSampler::nearest();
        // A new node shows an empty picture that belongs to all of them.
        if first {
            node.image = self.images.add(image);
        } else if let Err(err) = self.images.insert(node.image.id(), image) {
            tracing::error!("cannot replace the picture of a map: {err}");
        }
    }

    /// Put the player onto the canvas, looking the same way as in the world.
    fn turn(&mut self, canvas: Entity, frame: &Frame) {
        let pose = &self.motion.pose;
        let pixel = frame.pixel(pose.position.xz());
        for (parent, mut node, mut transform, mut visibility) in
            &mut self.arrows
        {
            if parent.parent() != canvas {
                continue;
            }
            let corner = pixel.round() - MapArt::ICON as f32 / 2.;
            let (left, top) = (px(corner.x), px(corner.y));
            if (node.left, node.top) != (left, top) {
                (node.left, node.top) = (left, top);
            }
            // A turn to the left counts up in the world, and one to the right on the screen.
            transform.set_if_neq(UiTransform {
                rotation: Rot2::radians(-pose.yaw),
                ..UiTransform::IDENTITY
            });
            visibility.set_if_neq(Visibility::shown(frame.contains(pixel)));
        }
    }

    /// Lay the pinned waypoints over the picture, and a bell for each living animal that wears
    /// one. The later ones lie on top.
    fn decorate(&mut self, canvas: Entity, frame: &Frame, layers: Layers) {
        let Ok((.., children)) = self.canvases.get(canvas) else {
            return;
        };
        let art = &self.kit.art;
        let pins = self.chart.points.iter().filter_map(|(_, point)| {
            let spot = frame.spot(point).filter(|_| point.pinned)?;
            Some((Badge::Pin, spot.pixel.floor(), art.icon(point.icon)))
        });
        let bells = self.animals.iter().filter_map(|(pose, care, act)| {
            let pixel = frame.pixel(pose.position.xz());
            let shows =
                care.bell && *act != AnimalAct::Dead && frame.contains(pixel);
            shows.then(|| (Badge::Bell, pixel.round(), &art.bell))
        });
        let mut icons = pins.chain(bells).filter(|_| layers.marks).map(
            |(badge, pixel, image)| {
                let corner = pixel - MapArt::ICON as f32 / 2.;
                (badge, px(corner.x), px(corner.y), image)
            },
        );
        for child in children.iter() {
            let Ok((mut old, mut node, mut picture)) =
                self.badges.get_mut(child)
            else {
                continue;
            };
            let Some((badge, left, top, image)) = icons.next() else {
                self.commands.entity(child).despawn();
                continue;
            };
            old.set_if_neq(badge);
            if (node.left, node.top) != (left, top) {
                (node.left, node.top) = (left, top);
            }
            if picture.image != *image {
                picture.image = image.clone();
            }
        }
        for (badge, left, top, image) in icons {
            self.commands.spawn((
                badge,
                ChildOf(canvas),
                Pickable::IGNORE,
                ImageNode::new(image.clone()),
                // The player stays on top.
                ZIndex(-1),
                Node {
                    position_type: PositionType::Absolute,
                    left,
                    top,
                    width: px(MapArt::ICON as f32),
                    height: px(MapArt::ICON as f32),
                    ..default()
                },
            ));
        }
    }

    /// Write the distances beside the icons at the edge.
    fn measure(
        &mut self,
        canvas: Entity,
        frame: &Frame,
        layers: Layers,
        here: IVec2,
    ) {
        let points = self.chart.points.iter().filter(|_| layers.marks);
        let beyond = points.filter_map(|(_, point)| {
            let spot = frame.spot(point).filter(|spot| spot.beyond)?;
            Some((spot.pixel, Self::distance(&self.locale, here, point.pos)))
        });
        let mut beyond = beyond.map(|(pixel, words)| {
            // The number reaches from the icon to the side with more room, both ways.
            let Vec2 {
                x: width,
                y: height,
            } = frame.size.as_vec2();
            let icon = MapArt::ICON as f32 / 2.;
            let [left, right] = if pixel.x < width / 2. {
                [px(pixel.x - icon), auto()]
            } else {
                [auto(), px(width - pixel.x - icon)]
            };
            let [top, bottom] = if pixel.y < height / 2. {
                [px(pixel.y + icon + 1.), auto()]
            } else {
                [auto(), px(height - pixel.y + icon + 1.)]
            };
            (UiRect::new(left, right, top, bottom), Text(words))
        });
        let old = self.milestones.iter_mut();
        for (entity, _, mut node, mut text) in
            old.filter(|(_, parent, ..)| parent.parent() == canvas)
        {
            let Some((place, words)) = beyond.next() else {
                self.commands.entity(entity).despawn();
                continue;
            };
            let next = Self::beside(place);
            node.set_if_neq(next);
            text.set_if_neq(words);
        }
        for (place, words) in beyond {
            self.commands.spawn((
                Milestone,
                ChildOf(canvas),
                Pickable::IGNORE,
                words,
                self.kit.font.at(12.),
                TextLayout::no_wrap(),
                TextColor(palette::TEXT),
                BackgroundColor(palette::HUD.with_alpha(0.7)),
                Self::beside(place),
            ));
        }
    }

    /// Lay a number out at a fixed place of its canvas.
    fn beside(place: UiRect) -> Node {
        Node {
            position_type: PositionType::Absolute,
            left: place.left,
            right: place.right,
            top: place.top,
            bottom: place.bottom,
            padding: UiRect::horizontal(px(3)),
            ..default()
        }
    }

    /// Say how far a place is from the player.
    pub(super) fn distance(
        locale: &Locale<'_>,
        here: IVec2,
        place: IVec2,
    ) -> String {
        let way = place.as_dvec2() - here.as_dvec2();
        let blocks = [("value", format!("{:.0}", way.length()))];
        locale.format("unit.blocks", &blocks)
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};
    use voxelith_core::ColumnPos;

    use bevy::{ecs::system::RunSystemOnce, math::DVec2};
    use voxelith_core::{MapRule, Waypoint, WaypointIcon};

    use super::*;
    use crate::{
        map::{frame::Zoom, tests::Desk},
        tests::Harness,
    };

    /// A number at the edge tells how far away a pinned waypoint is.
    #[test]
    fn distances_follow_the_player() {
        let mut desk = Desk::new(MapRule::Full);
        desk.give([
            Desk::point("a", 1000, 34, true),
            Desk::point("b", -1, 40, true),
            Desk::point("c", 1000, 34, false),
        ]);
        assert_eq!(desk.count::<Milestone>(), 1);
        assert!(desk.texts().contains(&"1001 格".to_owned()));
        let mut motion = desk.0.0.world_mut().resource_mut::<Motion>();
        motion.pose.position.x += 100.;
        desk.0.0.update();
        assert!(desk.texts().contains(&"901 格".to_owned()));
        desk.give([]);
        assert_eq!(desk.count::<Milestone>(), 0);
    }

    /// The picture is only painted again for a change that shows, or when the view leaves it.
    #[test]
    fn a_resting_map_costs_nothing() {
        let mut session = Harness::bundled(None);
        session.0.update();
        session.0.update();
        let look = |session: &mut Harness| {
            let world = session.0.world_mut();
            let mut all = world.query::<(&Canvas, &ImageNode)>();
            let (canvas, node) = all.single(world).unwrap();
            let (picture, ..) = canvas.picture.unwrap();
            (picture, node.rect.unwrap().min.x)
        };
        let (mut picture, mut left) = look(&mut session);
        assert_eq!(left, Plotter::MARGIN as f32);
        // Less than a cell does not even move the picture, and whole cells only move it, until
        // there is no more of it.
        let margin = f64::from(Plotter::MARGIN);
        for (by, moved, repaints) in [
            (0., 0., false),
            (0.25, 0., false),
            (1., 1., false),
            (margin - 1., margin - 1., false),
            (1., 0., true),
        ] {
            let mut motion = session.0.world_mut().resource_mut::<Motion>();
            motion.pose.position.x += by;
            for _ in 0..3 {
                session.0.update();
            }
            let now = look(&mut session);
            assert_eq!(now.0 != picture, repaints, "{by}");
            let start = if repaints { margin as f32 } else { left };
            assert_eq!(now.1, start + moved as f32, "{by}");
            (picture, left) = now;
        }
    }

    /// A new picture of the land and another waypoint show at once, and a pinned one leaves the
    /// land alone.
    #[test]
    fn changes_reach_the_picture() {
        let mut desk = Desk::new(MapRule::Full);
        desk.give([]);
        let version = |desk: &mut Desk| {
            desk.0.0.update();
            let world = desk.0.0.world_mut();
            let canvas = world.query::<&Canvas>().single(world).unwrap();
            canvas.picture.unwrap().2
        };
        let before = version(&mut desk);
        assert_eq!(version(&mut desk), before);
        let mut chart = desk.0.0.world_mut().resource_mut::<Chart>();
        chart.draw(ColumnPos::default(), &Desk::tile(7), Duration::ZERO);
        let drawn = version(&mut desk);
        assert!(drawn > before);
        desk.give([Desk::point("", 3, 40, false)]);
        assert!(version(&mut desk) > drawn);
    }

    /// Pinned waypoints lie over the picture in their order, one node for each, and go away with
    /// their marks.
    #[test]
    fn pins_lie_over_the_picture() {
        let mut desk = Desk::new(MapRule::Full);
        let icons = |desk: &mut Desk| -> Vec<_> {
            let world = desk.0.0.world_mut();
            let mut canvases =
                world.query_filtered::<&Children, With<Canvas>>();
            let children = canvases.single(world).unwrap().to_vec();
            let art = world.resource::<MapArt>();
            let icons = children.iter().filter_map(|&child| {
                world.get::<Badge>(child)?;
                let image = &world.get::<ImageNode>(child)?.image;
                let icon = WaypointIcon::ALL.into_iter();
                let icon = icon.clone().find(|it| art.icon(*it) == image);
                Some((icon.unwrap(), world.get::<Node>(child)?.left))
            });
            icons.collect()
        };
        let point = |icon, x, pinned| Waypoint {
            icon,
            ..Desk::point("", x, 34, pinned)
        };
        let [cave, home] = [WaypointIcon::Cave, WaypointIcon::Home];
        desk.give([
            point(cave, 0, true),
            point(WaypointIcon::Camp, 5, false),
            point(home, 1000, true),
        ]);
        // The player stands half a cell from the middle, and the edge is 10 pixels away.
        let shown = icons(&mut desk);
        assert_eq!(shown.len(), 2);
        assert_eq!((shown[0].0, shown[1]), (cave, (home, px(150. - 8.))));
        desk.give([point(home, 1000, true)]);
        assert_eq!(icons(&mut desk), [(home, px(150. - 8.))]);
        desk.give([]);
        assert!(icons(&mut desk).is_empty());
    }

    /// Every map has a picture of its own. The one that new nodes begin with is never drawn, and
    /// belongs to the whole interface.
    #[test]
    fn maps_do_not_share_their_pictures() {
        let mut desk = Desk::new(MapRule::Full);
        for _ in 0..2 {
            desk.tap(KeyCode::KeyM);
            let world = desk.0.0.world_mut();
            let mut maps = world.query_filtered::<&ImageNode, With<Canvas>>();
            let maps: Vec<_> =
                maps.iter(world).map(|it| it.image.id()).collect();
            assert_eq!(maps.len(), 2);
            assert_ne!(maps[0], maps[1]);
            let images = world.resource::<Assets<Image>>();
            for id in maps {
                assert_ne!(id, ImageNode::default().image.id());
                assert!(images.get(id).unwrap().width() >= 160);
            }
            desk.tap(KeyCode::KeyM);
        }
    }

    /// A living animal with a bell is on both maps where it stands, for as long as the client
    /// hears of it. None of that paints the land again.
    #[test]
    fn animals_with_bells_show_on_the_map() {
        let mut desk = Desk::new(MapRule::Full);
        let here = desk.0.0.world().resource::<Motion>().pose.position;
        let care = |bell| {
            AnimalCare::builder()
                .generation(1)
                .weight(100)
                .fed(true)
                .watered(true)
                .expecting(false)
                .milk(false)
                .bell(bell)
                .build()
        };
        let place = |x| AnimalPose {
            position: here + bevy::math::DVec3::X * x,
            yaw: 0.,
        };
        let world = desk.0.0.world_mut();
        let near = (place(20.), care(true), AnimalAct::Idle);
        let near = world.spawn(near).id();
        world.spawn((place(30.), care(false), AnimalAct::Idle));
        world.spawn((place(40.), care(true), AnimalAct::Dead));
        // Beyond the corner, but not beyond the whole page.
        world.spawn((place(150.), care(true), AnimalAct::Idle));
        desk.0.0.update();
        desk.0.0.update();
        let left = |desk: &mut Desk| -> f32 {
            let world = desk.0.0.world_mut();
            let mut all = world.query::<(&Node, &Badge)>();
            let (node, badge) = all.single(world).unwrap();
            assert_eq!(*badge, Badge::Bell);
            let Val::Px(left) = node.left else {
                panic!("no pixels");
            };
            left
        };
        // The player is in the middle of a picture of 160 pixels, and the icon has 16.
        let before = left(&mut desk);
        assert!((before - (80. + 20. - 8.)).abs() <= 1., "{before}");
        // It walks, and its node with it.
        let marked = desk.0.0.world().resource::<Chart>().marked();
        *desk.0.0.world_mut().get_mut::<AnimalPose>(near).unwrap() = place(25.);
        desk.0.0.update();
        assert!((left(&mut desk) - before - 5.).abs() < 1e-3);
        desk.tap(KeyCode::KeyM);
        assert_eq!(desk.count::<Badge>(), 1 + 2);
        // The marks are a layer that anybody can switch off.
        desk.toggle_marks();
        assert_eq!(desk.count::<Badge>(), 1);
        desk.0.0.world_mut().despawn(near);
        desk.0.0.update();
        desk.0.0.update();
        assert_eq!(desk.count::<Badge>(), 0);
        assert_eq!(desk.0.0.world().resource::<Chart>().marked(), marked);
    }

    /// How long the canvas of a large map takes for a drag, one pixel after the other.
    #[test]
    #[ignore = "a measurement for release builds"]
    fn measure_a_drag() {
        let mut session = Harness::bundled(None);
        session.0.update();
        session.0.update();
        let world = session.0.world_mut();
        let mut chart = world.resource_mut::<Chart>();
        for x in -128..128 {
            for z in -128..128 {
                let tile = Desk::tile(if (x + z) % 2 == 0 { 5 } else { 9 });
                chart.draw(ColumnPos::new(x, z), &tile, Duration::ZERO);
            }
        }
        let canvas = world.query_filtered::<Entity, With<Canvas>>();
        let canvas = { canvas }.single(world).unwrap();
        for size in [(160, 160), (1560, 900), (2140, 1260), (3260, 1930)] {
            let size = UVec2::from(size);
            let mut times = Vec::new();
            for step in 0..4 * Plotter::MARGIN {
                let center = DVec2::new(f64::from(step), 0.);
                let frame = Frame::around(center, size, Zoom::default());
                let show = move |mut plotter: Plotter<'_, '_>| {
                    let start = Instant::now();
                    plotter.paint(canvas, &frame, Layers::ALL);
                    start.elapsed()
                };
                times.push(world.run_system_once(show).unwrap());
            }
            let all: Duration = times.iter().sum();
            let worst = times.iter().max().unwrap();
            let mean = all / times.len() as u32;
            println!("{size}: {mean:?} per pixel, at most {worst:?}");
        }
    }
}
