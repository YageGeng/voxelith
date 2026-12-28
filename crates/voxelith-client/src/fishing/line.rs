//! The cord between the rod and the float, and how both of them move.
use std::{any::TypeId, f32::consts::TAU};

use bevy::{math::DVec3, prelude::*};
use typed_builder::TypedBuilder;
use voxelith_core::{BlockPos, ItemId};
use voxelith_protocol::{Angler, FishCourse, LineLanded};

use super::{OwnLine, spray::Spray};
use crate::{
    AppState, ClientContent, ClientInventory, ClientLight,
    avatar::Side,
    cord::Cords,
    items::{ItemLook, ItemRenderer},
    render::RenderOrigin,
};

/// The width of the cord and the drops, which are only drawn, so nothing of them stays
/// behind.
#[derive(Default, Reflect, GizmoConfigGroup)]
pub(super) struct Tackle;

impl Tackle {
    /// Tell whether this boot can draw lines at all.
    pub(super) fn is_known(store: Option<Res<'_, GizmoConfigStore>>) -> bool {
        let id = TypeId::of::<Self>();
        store.is_some_and(|store| store.get_config_dyn(&id).is_some())
    }
}

/// A chain of points that fall, and that never get farther apart than the cord allows.
struct Cord {
    /// Where each point is and where it was one step before, from the rod to the float.
    points: [[DVec3; 2]; Self::POINTS],
    /// Seconds that no step has covered yet.
    owed: f64,
}

impl Cord {
    const POINTS: usize = 16;
    /// One step of the calculation, in seconds, and how often it pulls the points together.
    const STEP: f64 = 1. / 120.;
    const ROUNDS: usize = 24;
    const GRAVITY: f64 = 9.8;
    /// What the air leaves of the speed after one step, and what the water does.
    const AIR: f64 = 0.97;
    const WATER: f64 = 0.7;
    /// The cord floats on the water. Nobody would see it below the surface.
    const FLOATS: f64 = 0.015;
    /// Longer than this nothing is calculated after a slow frame.
    const MOST: f64 = 0.1;

    /// Begin with everything rolled up in one place.
    fn new(at: DVec3) -> Self {
        Self {
            points: [[at; 2]; Self::POINTS],
            owed: 0.,
        }
    }

    /// Let a cord of this length hang between two places for some time, on top of water at
    /// this height.
    fn advance(
        &mut self,
        ends: [DVec3; 2],
        length: f64,
        surface: f64,
        seconds: f64,
    ) {
        self.owed = (self.owed + seconds).min(Self::MOST);
        while self.owed >= Self::STEP {
            self.owed -= Self::STEP;
            self.step(ends, length, surface);
        }
        // The ends follow every frame, also between two steps.
        let [first, .., last] = &mut self.points;
        for (point, end) in [(first, ends[0]), (last, ends[1])] {
            *point = [end; 2];
        }
    }

    /// Move all points by one step of time.
    fn step(&mut self, [from, to]: [DVec3; 2], length: f64, surface: f64) {
        let fall = DVec3::NEG_Y * Self::GRAVITY * Self::STEP * Self::STEP;
        // A rod below the water would drag the cord through the ground.
        let floor = (surface + Self::FLOATS).min(from.y);
        for [at, before] in &mut self.points {
            let slow = if at.y <= floor {
                Self::WATER
            } else {
                Self::AIR
            };
            let speed = (*at - *before) * slow;
            *before = *at;
            *at += speed + fall;
        }
        let part = length / (Self::POINTS - 1) as f64;
        for _ in 0..Self::ROUNDS {
            let [first, .., last] = &mut self.points;
            first[0] = from;
            last[0] = to;
            for i in 1..Self::POINTS {
                let Ok([a, b]) = self.points.get_disjoint_mut([i - 1, i])
                else {
                    continue;
                };
                let way = b[0] - a[0];
                let far = way.length();
                // A cord pulls, but it never pushes.
                if far > part {
                    let pull = way * ((far - part) / far * 0.5);
                    a[0] += pull;
                    b[0] -= pull;
                }
            }
            for [at, _] in &mut self.points {
                at.y = at.y.max(floor);
            }
        }
    }

    /// List the points from the rod to the float.
    fn points(&self) -> impl Iterator<Item = DVec3> {
        self.points.iter().map(|&[at, _]| at)
    }
}

/// A line that has been thrown, until it is all back.
#[derive(TypedBuilder)]
struct Thrown {
    angler: Angler,
    rod: ItemId,
    cord: Cord,
    /// Where the float is, and where it has started to fly.
    float: DVec3,
    from: DVec3,
    /// Seconds since the cast, since the bite, and since somebody pulled it in.
    #[builder(default)]
    flown: f32,
    #[builder(default)]
    bitten: f32,
    #[builder(default)]
    back: Option<f32>,
    /// What the server says has come out of the water.
    #[builder(default)]
    landed: Option<ItemId>,
    /// The length of the cord compared with the shortest way.
    #[builder(default = 1.05)]
    slack: f32,
}

impl Thrown {
    /// The float is in the air for so long after a cast, and on its way back.
    const FLIGHT: f32 = 0.6;
    const RETURN: f32 = 0.45;
    /// How high above the straight way it flies.
    const ARC: f32 = 1.3;
    const HOP: f32 = 0.7;
    /// How far it bobs up and down, how far a fish pulls it down, and how fast.
    const BOB: f32 = 0.025;
    const SUNK: f32 = 0.3;
    const PULL: f32 = 0.08;
    /// While a fish pulls, the water splashes again after so many seconds.
    const SPLASHES: f32 = 0.22;
    /// The length of the cord compared with the shortest way while something pulls at it. It
    /// has to be shorter, since a cord under its own weight is never quite straight.
    const TIGHT: f32 = 0.94;
    /// The middle of the float lies so far above the surface.
    const LIFT: f64 = 0.04;
    const TIE: f64 = 0.12;

    /// Throw a line from the tip of the rod, or find one that is out there already.
    fn new(angler: Angler, rod: ItemId, tip: Option<DVec3>) -> Self {
        let from = tip.unwrap_or(angler.float);
        Self::builder()
            .angler(angler)
            .rod(rod)
            .cord(Cord::new(from))
            .float(from)
            .from(from)
            .flown(if tip.is_some() { 0. } else { Self::FLIGHT })
            .build()
    }

    /// Take over the news about the hook.
    fn hear(&mut self, angler: Angler, spray: &mut Spray) {
        if angler.bites.is_some() && self.angler.bites.is_none() {
            self.bitten = 0.;
            spray.splash(angler.float, 1.);
        }
        self.angler = angler;
    }

    /// Begin to pull it in.
    fn pull(&mut self, spray: &mut Spray) {
        self.back = Some(0.);
        self.from = self.float;
        spray.splash(self.angler.float, 0.7);
    }

    /// Find a point on the way of something that flies in an arc.
    fn arc(from: DVec3, to: DVec3, share: f32, height: f32) -> DVec3 {
        let up = 4. * share * (1. - share) * height;
        from.lerp(to, share.into()) + DVec3::Y * f64::from(up)
    }

    /// Move the float and the cord. Tells whether any of it is still out there.
    fn advance(&mut self, tip: DVec3, seconds: f32, spray: &mut Spray) -> bool {
        let water = self.angler.float;
        // How long the cord is in the end, compared with the shortest way.
        let goal = if let Some(back) = &mut self.back {
            *back += seconds;
            let share = (*back / Self::RETURN).min(1.);
            self.float = Self::arc(self.from, tip, share, Self::HOP);
            if share >= 1. {
                return false;
            }
            Self::TIGHT
        } else if self.flown < Self::FLIGHT {
            self.flown += seconds;
            let share = (self.flown / Self::FLIGHT).min(1.);
            self.float = Self::arc(self.from, water, share, Self::ARC);
            if share >= 1. {
                spray.splash(water, 0.45);
            }
            1.04
        } else if self.angler.bites.is_some() {
            let before = self.bitten;
            self.bitten += seconds;
            let beat = |time: f32| (time / Self::SPLASHES).floor();
            if beat(before) < beat(self.bitten) {
                spray.splash(water, 0.4);
            }
            let sunk = (self.bitten / Self::PULL).min(1.) * Self::SUNK;
            let tug = 0.05 * (self.bitten * 25.).sin();
            self.float = water - DVec3::Y * f64::from(sunk + tug);
            Self::TIGHT
        } else {
            self.flown = (self.flown + seconds) % 1000.;
            let bob = Self::BOB * (self.flown * 0.35 * TAU).sin();
            let goal = water + DVec3::Y * f64::from(bob);
            // It comes up again without a jump.
            let share = 1. - (-seconds / 0.12).exp();
            self.float = self.float.lerp(goal, share.into());
            1.05
        };
        // A pull goes through the cord at once, but it gets loose bit by bit.
        let time = if goal < self.slack { 0.04 } else { 0.3 };
        let share = 1. - (-seconds / time).exp();
        self.slack += (goal - self.slack) * share;
        // The cord is tied to the upper end of the float.
        let ends = [tip, self.float + DVec3::Y * Self::TIE];
        let length = tip.distance(self.float) * f64::from(self.slack);
        self.cord.advance(ends, length, water.y, seconds.into());
        true
    }
}

/// The line of this player as it is drawn, which goes on a little after the server is done.
#[derive(Resource, Default)]
pub(super) struct Line {
    thrown: Option<Thrown>,
    spray: Spray,
}

/// The float, or what comes out of the water with it.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub(super) enum Prop {
    Float,
    Catch,
}

impl Line {
    const COLOR: Vec3 = Vec3::new(0.62, 0.6, 0.52);

    /// Follow the news about the own line, and move the cord.
    // shortcut: nobody else is visible yet, so no line of theirs is either.
    pub(super) fn follow(
        mut line: ResMut<'_, Self>,
        (own, player, content): (
            Res<'_, OwnLine>,
            Res<'_, ClientInventory>,
            Res<'_, ClientContent>,
        ),
        (turned, mut landed): (
            Query<'_, '_, &FishCourse, Changed<FishCourse>>,
            MessageReader<'_, '_, LineLanded>,
        ),
        time: Res<'_, Time>,
        cords: Cords<'_, '_>,
    ) {
        let Self { thrown, spray } = &mut *line;
        let seconds = time.delta_secs();
        spray.advance(seconds);
        // The water hides most of a fish, but not where it turns.
        for course in &turned {
            spray.ripple(course.from);
        }
        let rod = player.inventory.rod(&content.0.items);
        let rod = rod.map(|stack| stack.item);
        let tip = rod.and_then(|rod| cords.start(Side::Right, rod));
        let tip = tip.map(|tip| cords.absolute(tip));
        match (own.0, &mut *thrown) {
            (Some(angler), Some(old)) if old.back.is_none() => {
                old.hear(angler, spray);
            },
            // The next cast can be quicker than the way back.
            (Some(angler), _) => {
                *thrown = rod.map(|rod| Thrown::new(angler, rod, tip));
            },
            (None, Some(old)) if old.back.is_none() => old.pull(spray),
            _ => {},
        }
        // This travels on its own, so it can come before or after the line is gone.
        if let Some(LineLanded(item)) = landed.read().last()
            && let Some(thrown) = thrown
        {
            thrown.landed = Some(*item);
        }
        // Without the rod in the hand there is nothing left to hang on.
        thrown.take_if(|it| {
            rod != Some(it.rod)
                || tip.is_some_and(|tip| !it.advance(tip, seconds, spray))
        });
    }

    /// Draw the cord and the drops where they are. Lines last for one frame only, so this
    /// goes on while the world is paused.
    pub(super) fn draw(
        line: Res<'_, Self>,
        mut gizmos: Gizmos<'_, '_, Tackle>,
        cords: Cords<'_, '_>,
    ) {
        line.spray.draw(&mut gizmos, &cords);
        // Nobody sees where the cord begins from inside the head.
        let seen = |it: &&Thrown| cords.start(Side::Right, it.rod).is_some();
        if let Some(thrown) = line.thrown.as_ref().filter(seen) {
            // The cell of the water itself lies in the shade of its surface.
            let lit = thrown.angler.float + DVec3::Y;
            let points = thrown.cord.points().map(|at| cords.relative(at));
            gizmos.linestrip(points, cords.shade(Self::COLOR, lit));
        }
    }

    /// Show the float, and on its way back also what hangs on the hook.
    pub(super) fn show(
        mut commands: Commands<'_, '_>,
        line: Res<'_, Self>,
        (origin, light): (Res<'_, RenderOrigin>, Res<'_, ClientLight>),
        mut props: Query<'_, '_, (Entity, &Prop, &mut Transform)>,
        mut items: ItemRenderer<'_, '_>,
    ) {
        for prop in [Prop::Float, Prop::Catch] {
            let wanted = line.thrown.as_ref().and_then(|it| {
                let hook = it.landed.filter(|_| it.back.is_some());
                match prop {
                    Prop::Float => Some((ItemLook::float(it.rod), it)),
                    Prop::Catch => Some((hook?.into(), it)),
                }
            });
            let old = props.iter_mut().find(|(_, it, _)| **it == prop);
            let Some((look, thrown)) = wanted else {
                if let Some((id, ..)) = old {
                    commands.entity(id).despawn();
                }
                continue;
            };
            let (middle, turn) = thrown.place(prop);
            let at = origin.relative(middle);
            let Some(mut place) = items.afloat(look, at, turn) else {
                continue;
            };
            place.scale *= thrown.size();
            let id = match old {
                Some((id, _, mut old)) => {
                    old.set_if_neq(place);
                    id
                },
                None => {
                    let session = DespawnOnExit(AppState::Session);
                    commands.spawn((prop, place, session)).id()
                },
            };
            // The float itself is in the shade of the water as soon as it dips in.
            let lit = middle.max(thrown.angler.float.with_x(middle.x));
            let level = light.sample(BlockPos::from(lit + DVec3::Y * 0.5));
            items.display(id, Some(look), level, None);
        }
    }
}

impl Thrown {
    /// Tell how large the props appear. The tip of the rod is right before the eye, where
    /// they would cover half of the view.
    fn size(&self) -> f32 {
        let [tip, _] = self.cord.points[0];
        (tip.distance(self.float) as f32 / 3.).clamp(0.2, 1.)
    }

    /// Tell where the middle of a prop is and how it is turned.
    fn place(&self, prop: Prop) -> (DVec3, Quat) {
        match prop {
            Prop::Float => {
                let flies = self.back.is_some() || self.flown < Self::FLIGHT;
                let sway = if flies {
                    (self.flown * 14.).sin() * 0.7
                } else {
                    (self.flown * 1.7).sin() * 0.12
                };
                let middle = self.float + DVec3::Y * Self::LIFT;
                (middle, Quat::from_rotation_z(sway))
            },
            Prop::Catch => {
                // It hangs with its head up, and struggles.
                let beat = self.back.unwrap_or_default() * 30.;
                let turn = Quat::from_rotation_x(TAU / 4.)
                    * Quat::from_rotation_y(beat.sin() * 0.4);
                (self.float - DVec3::Y * 0.45, turn)
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use voxelith_core::Plenty;
    use voxelith_protocol::Hook;

    impl Cord {
        /// Tell how far the middle hangs below the straight way.
        fn sag(&self) -> f64 {
            let points: Vec<_> = self.points().collect();
            let last = points.len() - 1;
            let straight =
                |i: usize| points[0].lerp(points[last], i as f64 / last as f64);
            let drops = points.iter().enumerate();
            drops.map(|(i, at)| straight(i).y - at.y).fold(0., f64::max)
        }
    }

    /// A pause stops the line in the air, but nobody loses sight of it.
    #[test]
    fn pauses_hold_the_line_in_sight() {
        use crate::{Paused, avatar::AvatarSkin, tests::Harness};
        use bevy::{gizmos::gizmos::GizmoStorage, time::TimeUpdateStrategy};
        use std::time::Duration;
        use voxelith_protocol::PlayerName;
        let mut app = Harness::stores();
        app.init_resource::<GizmoStorage<Tackle, ()>>();
        let mut store = GizmoConfigStore::default();
        store.insert(GizmoConfig::default(), Tackle);
        app.insert_resource(store);
        let mut session = Harness::bundled_in(app, None);
        session.equip("base:fishing-rod");
        let angler = Angler::builder()
            .float(Harness::pose().position + DVec3::new(0., -1., -5.))
            .plenty(Plenty::Many)
            .hook(Hook::Bare)
            .build();
        let app = &mut session.0;
        app.insert_resource(AvatarSkin::default()).insert_resource(
            TimeUpdateStrategy::ManualDuration(Duration::from_millis(20)),
        );
        app.world_mut().spawn((PlayerName("Player".into()), angler));
        for _ in 0..4 {
            app.update();
        }
        // Only the drawing system touches this storage, in every frame that it runs in.
        let show = |app: &mut App| {
            let world = app.world();
            let drawn = world.resource_ref::<GizmoStorage<Tackle, ()>>();
            let before = drawn.last_changed();
            app.update();
            let world = app.world();
            let drawn = world.resource_ref::<GizmoStorage<Tackle, ()>>();
            let thrown = world.resource::<Line>().thrown.as_ref();
            let flown = thrown.expect("thrown line").flown;
            (drawn.last_changed() != before, flown)
        };
        let (drawn, flown) = show(app);
        assert!(drawn && flown > 0., "{flown}");
        app.world_mut().resource_mut::<Paused>().0 = true;
        let held = show(app);
        assert!(held.0, "a pause hides the line");
        assert_eq!(show(app), held);
    }

    /// A long cord hangs down and comes to rest, a short one is straight, and none of them
    /// sinks into the water.
    #[test]
    fn cords_hang_and_tighten() {
        let ends = [DVec3::new(0., 3., 0.), DVec3::new(7., 0., 0.)];
        let way = ends[0].distance(ends[1]);
        let mut cord = Cord::new(ends[0]);
        let mut settle = |length: f64, surface: f64| {
            for _ in 0..600 {
                cord.advance(ends, length, surface, 1. / 60.);
            }
            let points: Vec<_> = cord.points().collect();
            assert_eq!([points[0], points[Cord::POINTS - 1]], ends);
            let long: f64 =
                points.windows(2).map(|it| it[0].distance(it[1])).sum();
            assert!(long < length.max(way) * 1.02, "{long} of {length}");
            let before = points.clone();
            cord.advance(ends, length, surface, 0.1);
            let moved = cord.points().zip(before);
            let moved = moved.map(|(a, b)| a.distance(b)).fold(0., f64::max);
            assert!(moved < 0.02, "{moved}");
            let lowest = points.iter().map(|at| at.y).fold(9., f64::min);
            (cord.sag(), lowest)
        };
        let (deep, lowest) = settle(way * 1.1, -50.);
        assert!((1. ..2.5).contains(&deep), "{deep}");
        assert!(lowest < -0.1, "{lowest}");
        let (shallow, lowest) = settle(way * 1.1, 0.);
        assert!(lowest >= 0., "{lowest}");
        assert!(shallow > 0.5, "{shallow}");
        let (tight, _) = settle(way * f64::from(Thrown::TIGHT), 0.);
        assert!(tight < 0.1, "{tight}");
    }

    /// The float flies for a bit more than half a second, bobs, goes under when something
    /// bites, and comes back to the rod in the end.
    #[test]
    fn floats_fly_bob_and_sink() {
        let tip = DVec3::new(0., 63., 0.);
        let mut angler = Angler::builder()
            .float(DVec3::new(5., 60.875, 0.))
            .plenty(Plenty::Many)
            .hook(Hook::Bare)
            .build();
        let mut spray = Spray::default();
        let mut line = Thrown::new(angler, ItemId(1), Some(tip));
        let mut highest = 0_f64;
        let mut run = |line: &mut Thrown, frames: usize| {
            let mut out = true;
            for _ in 0..frames {
                out = line.advance(tip, 1. / 60., &mut spray);
                highest = highest.max(line.float.y);
            }
            out
        };
        assert!(run(&mut line, 20));
        let ahead = line.float.x;
        assert!((2. ..4.).contains(&ahead), "{ahead}");
        assert!(run(&mut line, 20));
        assert!(line.float.distance(angler.float) < 0.1);
        assert!(run(&mut line, 200));
        assert!(line.float.distance(angler.float) < 0.05);
        angler.bites = Some(ItemId(2));
        line.hear(angler, &mut Spray::default());
        assert!(run(&mut line, 10));
        assert!(line.float.y < angler.float.y - 0.2);
        assert!((line.slack - Thrown::TIGHT).abs() < 0.02);
        line.pull(&mut Spray::default());
        assert!(run(&mut line, 26));
        assert!(!run(&mut line, 3));
        assert!(highest > 63., "{highest}");
        // Whoever comes back to a line finds it in the water.
        let line = Thrown::new(angler, ItemId(1), None);
        assert_eq!((line.float, line.flown), (angler.float, Thrown::FLIGHT));
    }
}
