//! Paint the known land with the readings and the waypoints that lie on it.
use bevy::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::{
    CHUNK_SIZE, ColumnPos, MapTile, OreSign, Reading, WaypointIcon,
};

use super::{
    art::{MapArt, Rgba},
    chart::Chart,
    frame::Frame,
};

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
    art: &'a MapArt,
    chart: &'a Chart,
    frame: Frame,
    layers: Layers,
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
    fn of<'a>(
        self,
        chart: &Chart,
        reading: &'a Reading,
    ) -> Option<&'a OreSign> {
        match self {
            Self::Richest => reading.signs.first(),
            Self::One(ore) => {
                let ore = chart.ores().nth(ore)?;
                reading.signs.iter().find(|sign| sign.ore == ore)
            },
        }
    }
}

impl Easel<'_> {
    /// The radius of a reading in pixels.
    const DOT: i32 = 5;
    const RIM: Rgba = [20, 16, 24, u8::MAX];
    /// Stands for land that has nothing of the chosen ore.
    const BARREN: Rgba = [128, 128, 128, u8::MAX];

    /// Paint the whole picture. Pinned waypoints keep to the edges of what shows and not to
    /// the land, so they are no part of it.
    pub(super) fn paint(&self) -> Vec<Rgba> {
        let mut canvas = self.paper();
        if self.layers.land {
            self.land(&mut canvas);
        }
        if let Some(choice) = self.layers.readings {
            self.readings(&mut canvas, choice);
        }
        if self.layers.marks {
            let points = self.chart.points.iter();
            for (_, point) in points.filter(|it| !it.1.pinned) {
                if let Some(spot) = self.frame.spot(point) {
                    self.stamp(&mut canvas, spot.pixel, point.icon);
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
        for (column, tile) in self.chart.tiles(self.frame.sheets()) {
            self.tile(canvas, column, tile);
        }
    }

    /// Paint the part of one column that is on the canvas.
    #[expect(
        clippy::cast_sign_loss,
        clippy::indexing_slicing,
        reason = "both ranges are clipped to the canvas and to the tile"
    )]
    fn tile(&self, canvas: &mut [Rgba], column: ColumnPos, tile: &MapTile) {
        let Frame { origin, size, zoom } = self.frame;
        let corner = column.origin();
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
            let sign = choice.of(self.chart, reading);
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

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::math::DVec2;

    use super::*;
    use crate::{
        map::{frame::Zoom, tests::Desk},
        tests::Harness,
    };

    /// Every zoom puts each cell where its place on the screen is.
    #[test]
    fn frames_agree_with_the_picture() {
        let mut session = Harness::bundled(None);
        let world = session.0.world_mut();
        let [red, blue] = [[248, 0, 0], [0, 0, 248]].map(MapTile::pack);
        let mut chart = world.resource_mut::<Chart>();
        // A checkerboard of columns around the middle of the world.
        for x in -3..3 {
            for z in -3..3 {
                let color = if (x + z) % 2 == 0 { red } else { blue };
                let tile = Desk::tile(color);
                chart.draw(ColumnPos::new(x, z), &tile, Duration::ZERO);
            }
        }
        let chart = world.resource::<Chart>();
        let art = world.resource::<MapArt>();
        for steps in -9..9 {
            let zoom = Zoom::default().step(steps);
            let size = UVec2::new(101, 60);
            let frame = Frame::around(DVec2::new(-20.5, 7.), size, zoom);
            let easel = Easel::builder().art(art).chart(chart).frame(frame);
            let picture = easel.layers(Layers::ALL).build().paint();
            assert_eq!(picture.len(), 101 * 60);
            for y in 0..60 {
                for x in 0..101 {
                    let pixel = UVec2::new(x, y).as_vec2() + 0.5;
                    let place = frame.place(pixel);
                    assert!(frame.pixel(place).distance(pixel) < 0.01);
                    let IVec2 { x: cx, y: cz } =
                        (place / 32.).floor().as_ivec2();
                    let known = (-3..3).contains(&cx) && (-3..3).contains(&cz);
                    let [r, _, b, a] = picture[(y * 101 + x) as usize];
                    let color = if !known {
                        [false, false]
                    } else if (cx + cz) % 2 == 0 {
                        [true, false]
                    } else {
                        [false, true]
                    };
                    assert_eq!([r > 240 && b < 9, b > 240 && r < 9], color);
                    assert_eq!(a, 255);
                }
            }
        }
    }
}
