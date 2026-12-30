//! Which part of the world a canvas shows, and where everything lies on it.
use bevy::{math::DVec2, prelude::*};
use voxelith_core::{MapSheet, Waypoint};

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
    pub(super) fn pixels(self, cells: i32) -> i32 {
        if self.0 < 0 {
            cells >> -self.0
        } else {
            cells << self.0
        }
    }

    /// Turn a number of pixels into cells.
    pub(super) fn cells(self, pixels: i32) -> i32 {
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
    pub(super) origin: IVec2,
    pub(super) size: UVec2,
    pub(super) zoom: Zoom,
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

    /// Add so many pixels on every side.
    pub(super) fn grown(&self, margin: u32) -> Self {
        Self {
            origin: self.origin - margin.cast_signed(),
            size: self.size + 2 * margin,
            zoom: self.zoom,
        }
    }

    /// Find the pixels of this frame that show the same land as another one, if all of it is
    /// on here.
    pub(super) fn window(&self, view: &Self) -> Option<Rect> {
        let corner = view.origin - self.origin;
        let end = corner + view.size.as_ivec2();
        let inside = view.zoom == self.zoom
            && corner.cmpge(IVec2::ZERO).all()
            && end.cmple(self.size.as_ivec2()).all();
        inside.then(|| Rect::from_corners(corner.as_vec2(), end.as_vec2()))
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
    pub(super) fn contains(&self, pixel: Vec2) -> bool {
        pixel.cmpge(Vec2::ZERO).all() && pixel.cmple(self.size.as_vec2()).all()
    }

    /// Name the first and the last sheet that show.
    pub(super) fn sheets(&self) -> [IVec2; 2] {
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
    pub(super) beyond: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::tests::Desk;

    /// A pinned waypoint stays at the edge on the way to its place. Others leave the map.
    #[test]
    fn pinned_waypoints_stay_at_the_edge() {
        let size = UVec2::splat(160);
        let frame = Frame::around(DVec2::splat(0.5), size, default());
        let spot = |x, z, pinned| {
            Some(frame.spot(&Desk::point("", x, z, pinned))?.pixel)
        };
        assert_eq!(spot(30, -10, true), spot(30, -10, false));
        assert_eq!(spot(300, 0, false), None);
        let far = spot(3000, -1500, true).unwrap();
        assert!((far.x - 150.).abs() < 0.1 && (far.y - 45.).abs() < 0.5);
    }

    /// Another part of the same land lies elsewhere in a larger picture, as long as all of it is
    /// there.
    #[test]
    fn frames_contain_their_neighbours() {
        let size = UVec2::new(100, 60);
        let at = |x, steps| {
            let zoom = Zoom::default().step(steps);
            Frame::around(DVec2::new(x, 7.), size, zoom)
        };
        let picture = at(0., 1).grown(20);
        assert_eq!(picture.size, UVec2::new(140, 100));
        for (x, left) in [(0., 20.), (10., 40.), (-10., 0.)] {
            let window = Rect::new(left, 20., left + 100., 80.);
            assert_eq!(picture.window(&at(x, 1)), Some(window), "{x}");
        }
        assert_eq!(picture.window(&at(10.5, 1)), None);
        assert_eq!(picture.window(&at(0., 0)), None);
        assert_eq!(picture.window(&picture.grown(1)), None);
    }
}
