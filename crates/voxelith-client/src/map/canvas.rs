//! Put the known land and the waypoints into one picture, for the corner as well as for the
//! whole page.
use bevy::{
    asset::RenderAssetUsages,
    ecs::system::SystemParam,
    image::ImageSampler,
    math::DVec2,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockPos, CHUNK_SIZE, MapSheet, MapTile, OreSign, Reading, Waypoint,
    WaypointIcon,
};
use voxelith_protocol::{AnimalAct, AnimalCare, AnimalPose, SheetRequest};

use super::Chart;
use crate::{
    Motion,
    i18n::Locale,
    ui::{Embedded, Shown, UiFont, palette},
};

/// A color of the screen with its opacity.
type Rgba = [u8; 4];

/// The pictures of the interface that belong to the map.
#[derive(Resource, TypedBuilder)]
pub(super) struct MapArt {
    /// The ground where nobody has been, as rows of pixels.
    paper: Vec<Rgba>,
    /// The pixels of every icon in the order of [`WaypointIcon::ALL`].
    stamps: Vec<Vec<Rgba>>,
    /// What each pixel of a tile looks like on the canvas. Nothing covers the paper where
    /// nobody has been.
    colors: Vec<Rgba>,
    /// The same icons for lists and buttons.
    icons: Vec<Handle<Image>>,
    arrow: Handle<Image>,
    /// Stands for an animal with a bell.
    bell: Handle<Image>,
}

impl MapArt {
    /// The edges of the paper and of an icon in pixels.
    const PAPER: usize = 64;
    pub(super) const ICON: usize = 16;

    /// Embed the picture of a waypoint.
    fn file(icon: WaypointIcon) -> &'static [u8] {
        match icon {
            WaypointIcon::Home => {
                include_bytes!("../../../../assets/ui/map/home.png")
            },
            WaypointIcon::Camp => {
                include_bytes!("../../../../assets/ui/map/camp.png")
            },
            WaypointIcon::Cave => {
                include_bytes!("../../../../assets/ui/map/cave.png")
            },
            WaypointIcon::Ore => {
                include_bytes!("../../../../assets/ui/map/ore.png")
            },
            WaypointIcon::Prospect => {
                include_bytes!("../../../../assets/ui/map/prospect.png")
            },
            WaypointIcon::Ruin => {
                include_bytes!("../../../../assets/ui/map/ruin.png")
            },
            WaypointIcon::Trader => {
                include_bytes!("../../../../assets/ui/map/trader.png")
            },
            WaypointIcon::Danger => {
                include_bytes!("../../../../assets/ui/map/danger.png")
            },
        }
    }

    /// Name an icon in the language files.
    pub(super) fn label(icon: WaypointIcon) -> &'static str {
        match icon {
            WaypointIcon::Home => "waypoint.home",
            WaypointIcon::Camp => "waypoint.camp",
            WaypointIcon::Cave => "waypoint.cave",
            WaypointIcon::Ore => "waypoint.ore",
            WaypointIcon::Prospect => "waypoint.prospect",
            WaypointIcon::Ruin => "waypoint.ruin",
            WaypointIcon::Trader => "waypoint.trader",
            WaypointIcon::Danger => "waypoint.danger",
        }
    }

    /// Decode a picture for the canvas, which has exactly this edge.
    fn pixels(file: &[u8], edge: usize) -> Vec<Rgba> {
        let picture = image::load_from_memory(file)
            .expect("the embedded picture is valid")
            .into_rgba8();
        assert_eq!(picture.dimensions(), (edge as u32, edge as u32));
        picture.pixels().map(|pixel| pixel.0).collect()
    }

    /// Mix the color of one kind of pixel.
    fn color(pixel: u16) -> Rgba {
        MapTile::unpack(pixel)
            .map_or([0; 4], |[red, green, blue]| [red, green, blue, u8::MAX])
    }

    /// Show an icon beside a text or on a button.
    pub(super) fn icon(&self, icon: WaypointIcon) -> ImageNode {
        let handle = self.icons.get(icon as usize);
        ImageNode::new(handle.expect("one picture per icon").clone())
    }
}

impl FromWorld for MapArt {
    /// Upload the icons, and keep the pixels that go onto the canvas.
    fn from_world(world: &mut World) -> Self {
        let mut images = world.resource_mut::<Assets<Image>>();
        let paper = include_bytes!("../../../../assets/ui/map/paper.png");
        let arrow = include_bytes!("../../../../assets/ui/map/arrow.png");
        let bell = include_bytes!("../../../../assets/ui/map/bell.png");
        let files = WaypointIcon::ALL.map(Self::file);
        let stamps = files.map(|file| Self::pixels(file, Self::ICON));
        let icons = files.map(|file| Embedded(file).load(&mut images));
        Self::builder()
            .paper(Self::pixels(paper, Self::PAPER))
            .stamps(stamps.into())
            .colors((0..=u16::MAX).map(Self::color).collect())
            .icons(icons.into())
            .arrow(Embedded(arrow).load(&mut images))
            .bell(Embedded(bell).load(&mut images))
            .build()
    }
}

/// How large a cell is on the canvas, as a power of two in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Zoom(i32);

impl Zoom {
    /// From half a pixel to four of them.
    const LEAST: i32 = -1;
    const MOST: i32 = 2;

    /// Take so many steps closer, or away for less than zero.
    pub(super) fn step(self, steps: i32) -> Self {
        Self(self.0.saturating_add(steps).clamp(Self::LEAST, Self::MOST))
    }

    /// Tell how many pixels a cell has.
    fn scale(self) -> f64 {
        f64::from(self.0).exp2()
    }

    /// Turn a number of cells into pixels. It has to be even, because two of them can share
    /// a pixel.
    fn pixels(self, cells: i32) -> i32 {
        if self.0 < 0 {
            cells >> -self.0
        } else {
            cells << self.0
        }
    }

    /// Turn a number of pixels into cells.
    fn cells(self, pixels: i32) -> i32 {
        if self.0 < 0 {
            pixels << -self.0
        } else {
            pixels >> self.0
        }
    }
}

/// The part of the world that a canvas shows. North is up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Frame {
    /// The upper left corner in pixels from the middle of the world.
    origin: IVec2,
    pub(super) size: UVec2,
    zoom: Zoom,
}

impl Frame {
    /// Keep an icon at the edge this far inside.
    const INSET: f32 = 10.;

    /// Put a place into the middle. It has to lie in the world, where no number overflows.
    pub(super) fn around(center: DVec2, size: UVec2, zoom: Zoom) -> Self {
        let middle = (center * zoom.scale()).floor().as_ivec2();
        Self {
            origin: middle - (size / 2).as_ivec2(),
            size,
            zoom,
        }
    }

    /// Show the same canvas around another place and from another height.
    pub(super) fn zoomed(&self, center: DVec2, zoom: Zoom) -> Self {
        Self::around(center, self.size, zoom)
    }

    /// Find a place of the world on the canvas, or beyond its edges.
    pub(super) fn pixel(&self, place: DVec2) -> Vec2 {
        (place * self.zoom.scale() - self.origin.as_dvec2()).as_vec2()
    }

    /// Find the place in the world behind a pixel.
    pub(super) fn place(&self, pixel: Vec2) -> DVec2 {
        (pixel.as_dvec2() + self.origin.as_dvec2()) / self.zoom.scale()
    }

    /// Tell whether a pixel is on the canvas.
    fn contains(&self, pixel: Vec2) -> bool {
        pixel.cmpge(Vec2::ZERO).all() && pixel.cmple(self.size.as_vec2()).all()
    }

    /// Name the first and the last sheet that show.
    fn sheets(&self) -> [IVec2; 2] {
        let last = self.origin + self.size.as_ivec2() - 1;
        [self.origin, last].map(|IVec2 { x, y }| {
            let cell = IVec2::new(self.zoom.cells(x), self.zoom.cells(y));
            cell.div_euclid(IVec2::splat(MapSheet::CELLS))
        })
    }

    /// Find the icon of a waypoint. A pinned one stays at the edge when its place is farther
    /// out, in the direction that leads there.
    pub(super) fn spot(&self, point: &Waypoint) -> Option<Spot> {
        let pixel = self.pixel(point.pos.as_dvec2() + 0.5);
        if !point.pinned {
            return self.contains(pixel).then_some(Spot {
                pixel,
                beyond: false,
            });
        }
        let middle = self.size.as_vec2() / 2.;
        let room = (middle - Self::INSET).max(Vec2::ONE);
        let way = pixel - middle;
        let excess = (way.abs() / room).max_element();
        Some(Spot {
            pixel: middle + way / excess.max(1.),
            beyond: excess > 1.,
        })
    }
}

/// Where the icon of a waypoint is on the canvas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Spot {
    pub(super) pixel: Vec2,
    /// The place itself lies outside of the picture.
    beyond: bool,
}

/// Which ore the readings on the map are about.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum OreChoice {
    /// The one that each place is richest in.
    #[default]
    Richest,
    /// One of the ores that the chart lists.
    One(usize),
}

/// What the player wants to see.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Layers {
    pub(super) land: bool,
    pub(super) marks: bool,
    pub(super) readings: Option<OreChoice>,
}

impl Layers {
    pub(super) const ALL: Self = Self {
        land: true,
        marks: true,
        readings: None,
    };
}

/// Paints one frame out of everything that the client knows.
#[derive(TypedBuilder)]
pub(super) struct Easel<'a> {
    pub(super) art: &'a MapArt,
    pub(super) chart: &'a Chart,
    pub(super) frame: Frame,
    pub(super) layers: Layers,
}

impl OreChoice {
    /// The colors from the poorest to the richest land.
    pub(super) const RAMP: [[u8; 3]; OreSign::LEVELS as usize] = [
        [62, 44, 110],
        [140, 48, 116],
        [212, 72, 66],
        [244, 146, 42],
        [255, 232, 120],
    ];

    /// Find what a reading says about the chosen ore.
    pub(super) fn of<'a>(
        self,
        ores: &[String],
        reading: &'a Reading,
    ) -> Option<&'a OreSign> {
        match self {
            Self::Richest => reading.signs.first(),
            Self::One(ore) => {
                let ore = ores.get(ore)?;
                reading.signs.iter().find(|sign| sign.ore == *ore)
            },
        }
    }
}

impl Easel<'_> {
    /// The radius of a reading in pixels.
    pub(super) const DOT: i32 = 5;
    const RIM: Rgba = [20, 16, 24, u8::MAX];
    /// Stands for land that has nothing of the chosen ore.
    const BARREN: Rgba = [128, 128, 128, u8::MAX];

    /// Paint the whole picture.
    pub(super) fn paint(&self) -> Vec<Rgba> {
        let mut canvas = self.paper();
        if self.layers.land {
            self.land(&mut canvas);
        }
        if let Some(choice) = self.layers.readings {
            self.readings(&mut canvas, choice);
        }
        if self.layers.marks {
            // The pinned ones matter more, so they lie on top.
            for pinned in [false, true] {
                let points = self.chart.points.iter();
                for (_, point) in points.filter(|it| it.1.pinned == pinned) {
                    if let Some(spot) = self.frame.spot(point) {
                        self.stamp(&mut canvas, spot.pixel, point.icon);
                    }
                }
            }
        }
        canvas
    }

    /// Cover everything with paper, which moves along with the land.
    #[expect(
        clippy::indexing_slicing,
        reason = "the remainders stay within the paper"
    )]
    fn paper(&self) -> Vec<Rgba> {
        const EDGE: usize = MapArt::PAPER;
        let UVec2 { x: width, y } = self.frame.size;
        let corner = self.frame.origin.rem_euclid(IVec2::splat(EDGE as i32));
        let corner = corner.as_usizevec2();
        let mut canvas = Vec::with_capacity(width as usize * y as usize);
        for row in 0..y as usize {
            let row = (row + corner.y) % EDGE * EDGE;
            let row = &self.art.paper[row..row + EDGE];
            let mut left = width as usize;
            let mut from = corner.x;
            while left > 0 {
                let part = &row[from..EDGE.min(from + left)];
                canvas.extend_from_slice(part);
                left -= part.len();
                from = 0;
            }
        }
        canvas
    }

    /// Paint all columns that somebody has seen.
    fn land(&self, canvas: &mut [Rgba]) {
        let [first, last] = self.frame.sheets();
        for y in first.y..=last.y {
            for x in first.x..=last.x {
                let pos = IVec2::new(x, y);
                let Some(known) = self.chart.sheets.get(&pos) else {
                    continue;
                };
                for (slot, tile) in known.sheet.tiles() {
                    self.tile(canvas, MapSheet::column(pos, slot), tile);
                }
            }
        }
    }

    /// Paint the part of one column that is on the canvas.
    #[expect(
        clippy::cast_sign_loss,
        clippy::indexing_slicing,
        reason = "both ranges are clipped to the canvas and to the tile"
    )]
    fn tile(&self, canvas: &mut [Rgba], column: IVec2, tile: &MapTile) {
        let Frame { origin, size, zoom } = self.frame;
        let corner = column * CHUNK_SIZE;
        let corner =
            IVec2::new(zoom.pixels(corner.x), zoom.pixels(corner.y)) - origin;
        let end = (corner + zoom.pixels(CHUNK_SIZE)).min(size.as_ivec2());
        let start = corner.max(IVec2::ZERO);
        if start.cmpge(end).any() {
            return;
        }
        for y in start.y..end.y {
            let row = (zoom.cells(y - corner.y) * CHUNK_SIZE) as usize;
            let cells = &tile.pixels()[row..row + CHUNK_SIZE as usize];
            let row = y as usize * size.x as usize;
            let target =
                &mut canvas[row + start.x as usize..row + end.x as usize];
            for (x, target) in (start.x..).zip(target) {
                let cell = cells[zoom.cells(x - corner.x) as usize];
                let color = self.art.colors[usize::from(cell)];
                if color[3] > 0 {
                    *target = color;
                }
            }
        }
    }

    /// Paint a dot for every reading, which is the brighter the richer the land is.
    fn readings(&self, canvas: &mut [Rgba], choice: OreChoice) {
        for reading in self.chart.readings.iter() {
            let pixel = self.frame.pixel(reading.pos.as_dvec2() + 0.5);
            // Most of many readings lie far beyond the edges.
            let reach = Vec2::splat(Self::DOT as f32 + 1.);
            let end = self.frame.size.as_vec2() + reach;
            if pixel.cmplt(-reach).any() || pixel.cmpgt(end).any() {
                continue;
            }
            let sign = choice.of(&self.chart.ores, reading);
            // A place without the ore tells something as well.
            let color = sign.map_or(Self::BARREN, |sign| {
                let level = OreChoice::RAMP.get(usize::from(sign.level()));
                let [red, green, blue] = *level.expect("one color per level");
                [red, green, blue, u8::MAX]
            });
            self.dot(canvas, pixel, color);
        }
    }

    /// Tell whether the dot of a reading covers a pixel, both counted in the picture.
    pub(super) fn covers(dot: Vec2, pixel: Vec2) -> bool {
        let step = pixel.floor().as_ivec2() - dot.floor().as_ivec2();
        // The square of a long way does not fit into the number.
        step.abs().max_element() <= Self::DOT
            && step.length_squared() <= Self::DOT * Self::DOT
    }

    /// Paint one round dot with a dark rim.
    fn dot(&self, canvas: &mut [Rgba], pixel: Vec2, color: Rgba) {
        let size = self.frame.size.as_ivec2();
        let middle = pixel.floor().as_ivec2();
        let reach = -Self::DOT..=Self::DOT;
        for step in reach
            .clone()
            .flat_map(|y| reach.clone().map(move |x| IVec2::new(x, y)))
        {
            let away = step.length_squared();
            let place = middle + step;
            let inside = place.cmpge(IVec2::ZERO).all()
                && place.cmplt(size).all()
                && away <= Self::DOT * Self::DOT;
            let rim = away > (Self::DOT - 1) * (Self::DOT - 1);
            if inside
                && let Ok(index) = usize::try_from(place.y * size.x + place.x)
                && let Some(target) = canvas.get_mut(index)
            {
                *target = if rim { Self::RIM } else { color };
            }
        }
    }

    /// Put an icon with its middle onto a pixel.
    fn stamp(&self, canvas: &mut [Rgba], pixel: Vec2, icon: WaypointIcon) {
        const EDGE: usize = MapArt::ICON;
        let Some(stamp) = self.art.stamps.get(icon as usize) else {
            return;
        };
        let size = self.frame.size.as_ivec2();
        let corner = pixel.floor().as_ivec2() - (EDGE / 2) as i32;
        for (y, row) in (corner.y..).zip(stamp.chunks(EDGE)) {
            for (x, &color) in (corner.x..).zip(row) {
                let place = IVec2::new(x, y);
                let inside = place.cmpge(IVec2::ZERO).all()
                    && place.cmplt(size).all()
                    && color[3] >= 128;
                if inside
                    && let Ok(index) = usize::try_from(y * size.x + x)
                    && let Some(target) = canvas.get_mut(index)
                {
                    *target = color;
                }
            }
        }
    }
}

/// A picture of the map with everything that changes its look.
#[derive(Component, Default)]
pub(super) struct Canvas {
    shown: Option<(Frame, Layers, u32)>,
    /// The cell of the player, from which the distances count.
    here: IVec2,
}

/// The player on a map.
#[derive(Component)]
pub(super) struct Arrow;

/// An animal with a bell on a map, as far as the client hears of it.
#[derive(Component)]
pub(super) struct Bell;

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
    With<Milestone>,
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
    (With<Arrow>, Without<Milestone>),
>;

/// The animals with a bell on their canvases.
type Bells<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static ChildOf, &'static mut Node),
    (With<Bell>, Without<Arrow>, Without<Milestone>),
>;

/// Shows the same map on every canvas.
#[derive(SystemParam)]
pub(super) struct Plotter<'w, 's> {
    pub(super) chart: ResMut<'w, Chart>,
    pub(super) motion: Res<'w, Motion>,
    art: Res<'w, MapArt>,
    font: Res<'w, UiFont>,
    locale: Locale<'w>,
    images: ResMut<'w, Assets<Image>>,
    requests: MessageWriter<'w, SheetRequest>,
    canvases: Query<'w, 's, (&'static mut Canvas, &'static mut ImageNode)>,
    milestones: Milestones<'w, 's>,
    arrows: Arrows<'w, 's>,
    bells: Bells<'w, 's>,
    animals: Query<
        'w,
        's,
        (&'static AnimalPose, &'static AnimalCare, &'static AnimalAct),
    >,
    commands: Commands<'w, 's>,
}

impl Plotter<'_, '_> {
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
    /// The picture is only painted again if something in it has changed.
    pub(super) fn show(
        &mut self,
        entity: Entity,
        frame: Frame,
        layers: Layers,
    ) {
        self.turn(entity, &frame);
        self.chime(entity, &frame, layers);
        if layers.land {
            self.chart.want(frame.sheets(), &mut self.requests);
        }
        let Ok((mut canvas, mut node)) = self.canvases.get_mut(entity) else {
            return;
        };
        let here = BlockPos::from(self.motion.pose.position).0.xz();
        let changes = self.chart.changes(frame.sheets(), layers);
        let shown = Some((frame, layers, changes));
        let repaint = canvas.shown != shown;
        if repaint {
            let first = canvas.shown.is_none();
            canvas.shown = shown;
            let easel = Easel::builder()
                .art(&self.art)
                .chart(&self.chart)
                .frame(frame)
                .layers(layers)
                .build();
            let picture = easel.paint().into_flattened();
            let size = Extent3d {
                width: frame.size.x,
                height: frame.size.y,
                ..default()
            };
            let mut picture = Image::new(
                size,
                TextureDimension::D2,
                picture,
                TextureFormat::Rgba8UnormSrgb,
                RenderAssetUsages::RENDER_WORLD,
            );
            picture.sampler = ImageSampler::nearest();
            // A new node shows an empty picture that belongs to all of them.
            if first {
                node.image = self.images.add(picture);
            } else if let Err(err) =
                self.images.insert(node.image.id(), picture)
            {
                tracing::error!("cannot replace the picture of a map: {err}");
            }
        }
        if repaint || canvas.here != here || self.locale.is_changed() {
            canvas.here = here;
            self.measure(entity, &frame, layers, here);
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

    /// Put a bell onto the canvas for each living animal that wears one. They walk around, so
    /// they are nodes of their own and never have the picture painted again.
    fn chime(&mut self, canvas: Entity, frame: &Frame, layers: Layers) {
        let living = self.animals.iter().filter(|(_, care, act)| {
            layers.marks && care.bell && **act != AnimalAct::Dead
        });
        let mut places = living
            .map(|(pose, ..)| frame.pixel(pose.position.xz()))
            .filter(|&pixel| frame.contains(pixel))
            .map(|pixel| {
                let corner = pixel.round() - MapArt::ICON as f32 / 2.;
                (px(corner.x), px(corner.y))
            });
        let old = self.bells.iter_mut();
        for (entity, _, mut node) in
            old.filter(|(_, parent, _)| parent.parent() == canvas)
        {
            let Some((left, top)) = places.next() else {
                self.commands.entity(entity).despawn();
                continue;
            };
            if (node.left, node.top) != (left, top) {
                (node.left, node.top) = (left, top);
            }
        }
        for (left, top) in places {
            self.commands.spawn((
                Bell,
                ChildOf(canvas),
                Pickable::IGNORE,
                ImageNode::new(self.art.bell.clone()),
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
            Some((spot.pixel, Self::distance(&self.locale, here, point)))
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
                self.font.at(12.),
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

    /// Say how far a waypoint is from the player.
    pub(super) fn distance(
        locale: &Locale<'_>,
        here: IVec2,
        point: &Waypoint,
    ) -> String {
        let way = point.pos.as_dvec2() - here.as_dvec2();
        let blocks = [("value", format!("{:.0}", way.length()))];
        locale.format("unit.blocks", &blocks)
    }
}
