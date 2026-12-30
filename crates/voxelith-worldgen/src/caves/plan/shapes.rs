//! Work out which cells the passages, halls and shafts of a cave take.
use std::f64::consts::{PI, TAU};

use glam::{DVec2, DVec3, IVec2, Vec3Swizzles};
use typed_builder::TypedBuilder;

use super::{Planner, rock::Rock};
use crate::{area::IRect, caves::Hollow};

/// The hollows that one passage, hall or shaft would add, at most one per line.
pub(super) struct Dig {
    /// Nothing outside of it is dug.
    area: IRect,
    /// The hollows of the area row by row. Those without any height are none.
    cells: Box<[Hollow]>,
}

impl Dig {
    const NONE: Hollow = Hollow {
        start: 0,
        end: 0,
        open: false,
    };

    /// Start with room for an area.
    pub(super) fn new(area: IRect) -> Self {
        let size = area.max - area.min + 1;
        let count = size.element_product().cast_unsigned() as usize;
        Self {
            area,
            cells: vec![Self::NONE; count].into(),
        }
    }

    /// Find the place for the hollow of a line, unless it lies outside.
    pub(super) fn line(&mut self, p: IVec2) -> Option<&mut Hollow> {
        let at = p - self.area.min;
        let width = self.area.max.x - self.area.min.x + 1;
        let index = (at.y * width + at.x).cast_unsigned() as usize;
        let inside = self.area.contains(p);
        self.cells.get_mut(index).filter(|_| inside)
    }

    /// Leave the rock of a line alone.
    pub(super) fn fill(&mut self, p: IVec2) {
        if let Some(line) = self.line(p) {
            *line = Self::NONE;
        }
    }

    /// List all hollows with their lines.
    pub(super) fn iter(&self) -> impl Iterator<Item = (IVec2, Hollow)> {
        let lines = self.area.cells().zip(self.cells.iter().copied());
        lines.filter(|(_, it)| it.start < it.end)
    }
}

/// A round room with a fairly level floor.
#[derive(Clone, Copy)]
pub(super) struct Hall {
    /// The feet in the middle of the floor.
    pub(super) center: DVec3,
    pub(super) radius: f64,
}

impl Hall {
    /// Passages begin and end at this part of the way from the middle to the wall.
    pub(super) const EDGE: f64 = 0.7;
    /// No wall gets farther away from the middle than so many times the radius.
    pub(super) const REACH: f64 = 1.3;

    /// Find the floor right before the wall in some direction, where a passage begins.
    pub(super) fn edge(&self, way: DVec2) -> DVec3 {
        let out = way * self.radius * Self::EDGE;
        self.center + DVec3::new(out.x, 0., out.y)
    }

    /// Tell whether a line is so close that new pieces may run into the hall there.
    pub(super) fn holds(&self, p: IVec2) -> bool {
        /// The cells beside the wall belong to the joint as well.
        const BESIDE: f64 = 3.;
        let reach = self.radius * Self::REACH + BESIDE;
        p.as_dvec2().distance(self.center.xz()) <= reach
    }
}

/// The course of one passage.
#[derive(Clone, Copy, TypedBuilder)]
pub(super) struct Passage {
    pub(super) from: DVec3,
    to: DVec3,
    /// How far the middle of the course is pulled to the side.
    #[builder(default)]
    bend: f64,
    width: f64,
    height: f64,
    /// It begins on the natural ground, and nothing covers its first blocks.
    #[builder(default)]
    pub(super) opens: bool,
    /// It gets lower and narrower up to its end.
    #[builder(default)]
    tapers: bool,
}

/// One point on the course of a passage.
#[derive(Clone, Copy, TypedBuilder)]
struct Step {
    at: DVec3,
    /// The way from the beginning.
    along: f64,
    width: f64,
    height: f64,
    /// The sky shows here.
    open: bool,
}

impl Step {
    /// No wall gets farther away from the course than so many times the width.
    const REACH: f64 = 1.25;

    /// Find the lines that this step can claim, with a bank on both sides.
    fn area(&self, bank: f64) -> IRect {
        let reach = (self.width * Self::REACH + bank).ceil() as i32;
        IRect::centered(self.at.xz(), reach)
    }
}

impl IRect {
    /// Reach so far from one place to all sides.
    pub(super) fn centered(middle: DVec2, reach: i32) -> Self {
        let cell = middle.floor().as_ivec2();
        Self {
            min: cell - reach,
            max: cell + reach,
        }
    }

    /// Cover both areas.
    fn union(self, other: Self) -> Self {
        Self {
            min: self.min.min(other.min),
            max: self.max.max(other.max),
        }
    }
}

impl Planner<'_> {
    /// So much of the width of a passage or a shaft its walls bend in and out.
    const ROUGH: f64 = 0.22;
    /// Layers of the noise with nothing to do with each other are so many blocks apart.
    const LAYER: f64 = 25.;

    /// Bend walls, floors and ceilings slowly along all three axes.
    fn wave(&self, p: IVec2, y: f64) -> f64 {
        const LENGTH: f64 = 9.;
        let q = p.as_dvec2() / LENGTH;
        // Raw noise hardly ever gets near its limits.
        (1.7 * self.noise.sample(q.x, y / LENGTH, q.y)).clamp(-1., 1.)
    }

    /// Follow the course of a passage, and return its steps with its whole length.
    fn course(&mut self, passage: &Passage) -> (Vec<Step>, f64) {
        /// Points on the course per block.
        const DENSE: f64 = 2.;
        /// A passage gets wider and higher along its way, or the other way round.
        const VARIED: f64 = 0.32;
        /// The part of its width and height that one loses up to its end.
        const TAPER: f64 = 0.45;
        const LOWEST: f64 = 2.6;
        let Passage { from, to, .. } = *passage;
        let across = to.xz() - from.xz();
        let straight = across.length().max(1.);
        let aside = across.perp() / straight;
        let pull = (from.xz() + to.xz()) * 0.5 + aside * passage.bend;
        // Long passages also swing from side to side.
        let swing = (straight / 14.).min(3.) * self.range((0.4, 1.));
        let turns = straight / self.range((18., 30.)) * TAU;
        let phase = self.range((0., TAU));
        let count = ((straight + passage.bend.abs()) * DENSE).ceil().max(2.);
        let mut points = Vec::new();
        let mut length = 0.;
        let mut last = from.xz();
        for i in 0..=count as i32 {
            let t = f64::from(i) / count;
            let curve = from.xz().lerp(pull, t).lerp(pull.lerp(to.xz(), t), t);
            let sway = swing * (turns * t + phase).sin() * (PI * t).sin();
            let at = curve + aside * sway;
            length += at.distance(last);
            last = at;
            points.push((at, length));
        }
        let steps = points.into_iter().map(|(at, along)| {
            let t = along / length.max(f64::EPSILON);
            let y = from.y + (to.y - from.y) * t;
            let cell = at.floor().as_ivec2();
            let wider = 1. + VARIED * self.wave(cell, y + 4. * Self::LAYER);
            let left = if passage.tapers { 1. - TAPER * t } else { 1. };
            let height = (passage.height * wider * left).max(LOWEST);
            let top = y + height;
            let open = passage.opens
                && f64::from(self.rock.natural(cell) + 1) - top
                    < f64::from(Self::LIP);
            Step::builder()
                .at(DVec3::new(at.x, y, at.y))
                .along(along)
                .width(passage.width * wider * left)
                .height(height)
                .open(open)
                .build()
        });
        (steps.collect(), length)
    }

    /// Work out the hollows of a passage, unless it is meant for walking and too steep. Each
    /// line belongs to the nearest step, so that the floor follows the course without any
    /// ledges.
    pub(super) fn passage(
        &mut self,
        passage: &Passage,
        walks: bool,
    ) -> Option<(Dig, f64)> {
        /// The banks of an open mouth reach so far to both sides, and rise so steeply.
        const BANK: f64 = 4.;
        const RISE: f64 = 1.2;
        /// Rubble lies along the walls, from this part of the way to them on.
        const RUBBLE: f64 = 0.7;
        /// Whoever asks for a passage may add a few lines beside its end.
        const SPARE: i32 = 4;
        let (steps, length) = self.course(passage);
        let fall = (passage.to.y - passage.from.y).abs();
        if walks && fall > length * Self::SLOPE {
            return None;
        }
        // The covered steps next to them claim as much, or banks would grow around them.
        let bank = if passage.opens { BANK } else { 0. };
        let end = IRect::centered(passage.to.xz(), SPARE);
        let areas = steps.iter().map(|step| step.area(bank));
        let area = areas.fold(end, IRect::union);
        let row = (area.max.x - area.min.x + 1).cast_unsigned() as usize;
        let mut nearest = vec![(f64::INFINITY, None); area.cells().count()];
        for step in &steps {
            let own = step.area(bank);
            let skipped = (own.min - area.min).as_usizevec2();
            let width = (own.max.x - own.min.x + 1).cast_unsigned() as usize;
            let rows = nearest.chunks_mut(row).skip(skipped.y);
            for (z, cells) in (own.min.y..=own.max.y).zip(rows) {
                let cells = cells.iter_mut().skip(skipped.x).take(width);
                for (x, cell) in (own.min.x..).zip(cells) {
                    let p = IVec2::new(x, z);
                    let away = (p.as_dvec2() + 0.5).distance(step.at.xz());
                    if away < cell.0 {
                        *cell = (away, Some(step));
                    }
                }
            }
        }
        let mut dig = Dig::new(area);
        let claimed = area.cells().zip(nearest).zip(&mut dig.cells);
        for ((p, (away, step)), cell) in claimed {
            let Some(step) = step else { continue };
            // No wave gets the wall of a covered step as far as this.
            if !step.open && away >= step.width * (1. + Self::ROUGH) {
                continue;
            }
            let wave = self.wave(p, step.at.y);
            let wall = step.width * (1. + Self::ROUGH * wave);
            let part = away / wall;
            let floor = step.at.y.round();
            // Only a mouth has anything to do with the ground.
            let ground = if passage.opens {
                self.rock.natural(p) + 1
            } else {
                i32::MAX
            };
            let hollow = if part < 1. {
                let rubble = part > RUBBLE
                    && self.wave(p, step.at.y + 2. * Self::LAYER) > 0.15;
                let arch = step.height * (1. - 0.8 * part * part).sqrt();
                Hollow {
                    start: floor as i32 + i32::from(rubble && !step.open),
                    end: (floor + arch + 0.8 * wave).round() as i32,
                    open: step.open,
                }
            } else if step.open {
                Hollow {
                    start: (floor + (away - wall) * RISE).ceil() as i32,
                    end: ground,
                    open: true,
                }
            } else {
                continue;
            };
            let Hollow { start, end, open } = hollow;
            let open = open
                || passage.opens
                    && step.along < Self::OPENING
                    && ground - end < Self::LIP;
            let end = if open { ground } else { end };
            // The first steps of a mouth still lie on the ground, and nobody squeezes through
            // gaps of a single cell.
            if end - start >= if open { 1 } else { 2 } {
                *cell = Hollow { start, end, open };
            }
        }
        Some((dig, length))
    }

    /// Work out the hollows of a hall with a dome above it.
    pub(super) fn hall(&mut self, hall: &Hall) -> Dig {
        /// So much of the radius the walls bend in and out.
        const ROUGH: f64 = 0.28;
        /// The floor rises and falls by so many blocks before the walls.
        const HUMP: f64 = 2.2;
        /// So much of the height has come off the ceiling, or still hangs from it.
        const RAGGED: f64 = 0.35;
        let Hall { center, radius } = *hall;
        let height = 3.2 + radius * self.range((0.3, 0.55));
        // Halls are longer than wide, and turned to anywhere.
        let (turned, flat) = (self.way(), self.range((0.7, 1.)));
        let middle = center.xz();
        let reach = (radius * Hall::REACH).ceil() as i32;
        let area = IRect::centered(middle, reach);
        let mut dig = Dig::new(area);
        for (p, cell) in area.cells().zip(&mut dig.cells) {
            let out = (p.as_dvec2() + 0.5 - middle).rotate(turned);
            let round = DVec2::new(out.x, out.y / flat).length();
            // No wave gets the wall as far as this.
            if round >= radius * (1. + ROUGH) {
                continue;
            }
            let part = round / (radius * (1. + ROUGH * self.wave(p, center.y)));
            if part >= 1. {
                continue;
            }
            // The middle stays level, because passages and dens rely on it.
            let hump = HUMP * part * self.wave(p, center.y + 2. * Self::LAYER);
            let start = (center.y + hump).round() as i32;
            // Blocks have come off the ceiling in some places, and hang low in others.
            let ragged = RAGGED * height * self.wave(p, center.y + Self::LAYER);
            let dome = (height + ragged) * (1. - part.powi(3)).sqrt();
            let end = (center.y + dome).round() as i32;
            if end - start >= 2 {
                *cell = Hollow {
                    start,
                    end,
                    open: false,
                };
            }
        }
        dig
    }

    /// Work out the hollows of a shaft down to a floor. The mouth of one widens at the ground.
    pub(super) fn shaft(
        &mut self,
        from: DVec3,
        floor: f64,
        opens: bool,
    ) -> Dig {
        /// The open end widens by so much on so many blocks.
        const FUNNEL: f64 = 3.;
        const RIM: f64 = 5.;
        /// It winds around its middle, so far away and a full circle on so many blocks.
        const WINDING: f64 = 0.9;
        const TURN: f64 = 6.;
        /// It gets there on so many blocks.
        const EASE: f64 = 8.;
        let radius = self.range((1.6, 2.4));
        let phase = self.range((0., TAU));
        let top = if opens { from.y } else { from.y + 1. };
        let widest = radius + if opens { FUNNEL } else { 0. };
        let reach = (widest * Step::REACH + WINDING).ceil() as i32 + 1;
        let mut dig = Dig::new(IRect::centered(from.xz(), reach));
        for y in floor as i32..top as i32 {
            let height = f64::from(y);
            // It winds a little on its way down, but begins right below its start.
            let turn = DVec2::from_angle(phase + height / TURN);
            let depth = ((from.y - height) / EASE).min(1.);
            let middle = from.xz() + turn * WINDING * depth;
            let rim = ((height - from.y + RIM) / RIM).max(0.) * FUNNEL;
            let wide = radius + if opens { rim } else { 0. };
            let reach = (wide * Step::REACH).ceil() as i32;
            for p in IRect::centered(middle, reach).cells() {
                let away = (p.as_dvec2() + 0.5).distance(middle);
                // No wave gets the wall as far as this.
                if away >= wide * (1. + Self::ROUGH)
                    || away >= wide * (1. + Self::ROUGH * self.wave(p, height))
                    || opens && y > self.rock.natural(p)
                {
                    continue;
                }
                let line = dig.line(p).expect("a line around the shaft");
                if line.end == 0 {
                    line.start = y;
                }
                line.end = y + 1;
            }
        }
        if opens {
            let lines = dig.area.cells().zip(&mut dig.cells);
            for (p, line) in lines.filter(|(_, it)| it.start < it.end) {
                // The ground is not level, and whatever remains above would float.
                let ground = self.rock.natural(p) + 1;
                line.open = ground - line.end < Rock::ROOF;
                if line.open {
                    line.end = ground;
                }
            }
        }
        dig
    }
}
