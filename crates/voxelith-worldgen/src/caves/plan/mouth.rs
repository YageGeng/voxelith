//! Find the place where a cave opens in the ground, and dig down to its first hall.
use std::f64::consts::TAU;

use glam::{DVec2, DVec3, IVec2, IVec3};
use voxelith_core::{BlockPos, CHUNK_SIZE};

use super::{
    Gauge, Planner,
    shapes::{Hall, Passage},
};

impl Planner<'_> {
    /// Mouths stay so far away from the edge of the square that the columns there never see the
    /// sky from below, and also from the origin, where a world begins that has no land to choose
    /// from.
    const MARGIN: i32 = CHUNK_SIZE + 46;
    /// So far along its course a mouth may still be open to the sky.
    pub(super) const OPENING: f64 = 34.;
    /// The slope from the ground down to the first hall.
    const MOUTH: Gauge = Gauge {
        length: (26., 46.),
        width: (1.9, 2.8),
        height: (4., 5.2),
    };

    /// Draw a place for a mouth on dry land.
    fn site(&mut self) -> Option<IVec2> {
        let room = self.area.max - self.area.min + 1 - 2 * Self::MARGIN;
        let shift = IVec2::new(self.below(room.x), self.below(room.y));
        let p = self.area.min + Self::MARGIN + shift;
        // The climate costs less than the land.
        let region = self.world.region((p.x, p.y).into());
        (p.abs().max_element() >= Self::MARGIN
            && region.climate(p.x, p.y).offshore < 0.
            && self.rock.is_dry(p))
        .then_some(p)
    }

    /// Stand on the natural ground in the middle of a line.
    fn foot(&self, p: IVec2) -> (BlockPos, DVec3) {
        let mouth = IVec3::new(p.x, self.rock.glimpse(p) + 1, p.y);
        (BlockPos(mouth), mouth.as_dvec3() + DVec3::new(0.5, 0., 0.5))
    }

    /// Lead a slope from the ground into the first hall, best of all straight into a hill.
    pub(super) fn slope_mouth(&mut self) -> Option<(BlockPos, Hall)> {
        const SITES: u32 = 6;
        const HEADINGS: i32 = 8;
        /// Look at the ground so far away.
        const NEAR: f64 = 7.;
        const FAR: f64 = 18.;
        /// A cliff is as good as any steep hill.
        const CLIFF: [i32; 2] = [8, 16];
        /// The course turns so far away from the best heading, and bends by so much of its
        /// length.
        const TURN: f64 = 0.3;
        const BEND: f64 = 0.2;
        const LEAST_SLOPE: f64 = 0.42;
        let mut best: Option<(i32, IVec2, DVec2)> = None;
        for _ in 0..SITES {
            let Some(p) = self.site() else { continue };
            let ground = self.rock.glimpse(p);
            let turn = self.way();
            for heading in 0..HEADINGS {
                let angle = TAU * f64::from(heading) / f64::from(HEADINGS);
                let way = turn.rotate(DVec2::from_angle(angle));
                let rise = |far: f64| {
                    let there = p.as_dvec2() + way * far;
                    self.rock.glimpse(there.floor().as_ivec2()) - ground
                };
                // The ground must not fall away below the first steps.
                let near = rise(NEAR);
                let score = near.min(CLIFF[0]) * 2;
                let beaten =
                    best.is_some_and(|(old, ..)| score + CLIFF[1] <= old);
                if near < 0 || beaten {
                    continue;
                }
                let far = rise(FAR);
                let score = score + far.min(CLIFF[1]);
                if far >= -2 && best.is_none_or(|(old, ..)| score > old) {
                    best = Some((score, p, way));
                }
            }
        }
        let (_, p, way) = best?;
        let (mouth, from) = self.foot(p);
        (0..Self::TRIES).find_map(|_| {
            let length = self.range(Self::MOUTH.length);
            let radius = self.range((5., 9.));
            let way = way.rotate(DVec2::from_angle(self.range((-TURN, TURN))));
            let slope = self.range((LEAST_SLOPE, Self::SLOPE - 0.03));
            let out = way * (length + radius * Hall::EDGE);
            let fall = (length * slope).round();
            let hall = Hall {
                center: from + DVec3::new(out.x, -fall, out.y),
                radius,
            };
            let passage = Passage::builder()
                .from(from)
                .to(hall.edge(-way))
                .bend(self.range((-BEND, BEND)) * length)
                .width(self.range(Self::MOUTH.width))
                .height(self.range(Self::MOUTH.height))
                .opens(true)
                .build();
            self.join(&passage, hall, &[], true)
                .then_some((mouth, hall))
        })
    }

    /// Let the ground fall in above the first hall.
    pub(super) fn shaft_mouth(&mut self) -> Option<(BlockPos, Hall)> {
        (0..Self::TRIES).find_map(|_| {
            let p = self.site()?;
            let (mouth, from) = self.foot(p);
            let radius = self.range((6., 10.));
            let out = self.way() * radius * self.range((0., Self::ASLANT));
            let deep = self.range((15., 30.)).round();
            let hall = Hall {
                center: from + DVec3::new(out.x, -deep, out.y),
                radius,
            };
            self.sink(from, hall, &[], true).then_some((mouth, hall))
        })
    }
}
