//! Decide between a stab and mining for each left click with a weapon.
use std::time::Duration;

use bevy::{ecs::system::SystemParam, prelude::*};
use voxelith_core::{Gear, Ray};
use voxelith_protocol::{
    AnimalAct, PlayerName, PlayerPose, ReplicatedVitals, Stab,
};

use super::Interaction;
use crate::chunks::TerrainQuery;

/// Everybody around, and the time until the weapon is ready again.
#[derive(SystemParam)]
pub(super) struct Fight<'w, 's> {
    players: Query<
        'w,
        's,
        (
            &'static PlayerName,
            &'static PlayerPose,
            &'static ReplicatedVitals,
        ),
    >,
    ready: Local<'s, Duration>,
    stabs: MessageWriter<'w, Stab>,
}

impl Fight<'_, '_> {
    /// Measure the way to the nearest living player in sight, other than the local one.
    fn nearest(&self, name: &str, sight: &Ray) -> Option<f64> {
        self.players
            .iter()
            .filter(|(other, _, state)| {
                other.0 != name && state.0.dead.is_none()
            })
            .filter_map(|(_, pose, _)| sight.distance(&pose.bounds()))
            .min_by(f64::total_cmp)
    }
}

impl Interaction<'_, '_> {
    /// Stab with a weapon at whoever stands before the aimed block, or into the open air.
    ///
    /// Anything else leaves the button to mining. The server decides who gets hurt.
    pub(super) fn stab(
        &mut self,
        pose: &PlayerPose,
        blocked: bool,
        terrain: &TerrainQuery<'_>,
    ) -> bool {
        let inventory = &self.player.inventory;
        let content = &self.target.content.0;
        let thrust = inventory
            .held(inventory.main_hand())
            .and_then(|stack| stack.usable_gear(&content.items))
            .and_then(Gear::thrust);
        let Some(thrust) = thrust else {
            return false;
        };
        let sight = Ray {
            max_dist: thrust.reach,
            ..pose.ray(pose.look())
        };
        let living = |act| act != AnimalAct::Dead;
        let prey = self.target.quarry.nearest(&content.animals, &sight, living);
        let prey = prey.map(|(way, it)| (way, it.cage));
        let rival = self.fight.nearest(&self.local.name, &sight);
        let nearest = rival
            .map(|way| (way, None))
            .into_iter()
            .chain(prey)
            .min_by(|(a, _), (b, _)| a.total_cmp(b));
        let fighting = match nearest {
            Some((max_dist, cage)) => Ray { max_dist, ..sight }
                .cast(|pos, out| terrain.selection_boxes(pos, out))
                // A spear goes through the bars of a trap.
                .is_none_or(|hit| Some(hit.pos) == cage),
            None => !blocked,
        };
        let now = self.time.elapsed();
        let ready = *self.fight.ready;
        if fighting && now >= ready {
            // The pause ends within a frame. The next one makes up for the rest of that, or
            // every stab would come a little later than the weapon allows.
            let held = now.saturating_sub(ready) < self.time.delta();
            let begin = if held { ready } else { now };
            *self.fight.ready = begin + thrust.interval;
            self.fight.stabs.write(Stab);
        }
        fighting
    }
}

#[cfg(test)]
mod tests {
    use super::super::Pointer;
    use super::*;
    use crate::{ClientContent, interaction::Motion, tests::Harness};
    use bevy::math::DVec3;
    use voxelith_core::{BlockPos, DamageCause, Vitals};
    use voxelith_protocol::MiningTarget;

    impl Harness {
        /// Click with a spear, with somebody at this point of the line to the granite.
        fn thrust(z: Option<f64>, dead: bool) -> Self {
            Self::thrust_with("base:stone-spear", z, dead)
        }

        /// Click with some weapon in the same place.
        fn thrust_with(weapon: &str, z: Option<f64>, dead: bool) -> Self {
            let mut session = Self::aiming_with(weapon);
            session.0.update();
            let world = session.0.world_mut();
            if let Some(z) = z {
                let mut vitals = Vitals::fresh();
                vitals.dead = dead.then_some(DamageCause::Fall);
                world.spawn((
                    PlayerName("Rival".into()),
                    PlayerPose::builder()
                        .position(DVec3::new(9.5, 3., z))
                        .yaw(0.)
                        .pitch(0.)
                        .build(),
                    ReplicatedVitals(vitals),
                ));
            }
            session
        }

        /// Run the pointer once and list the stabs and the mined cells that it sent.
        fn strike(&mut self) -> (usize, Vec<Option<BlockPos>>) {
            let world = self.0.world_mut();
            world.run_system_cached(Pointer::interact).unwrap();
            let mut mined = world.resource_mut::<Messages<MiningTarget>>();
            let mined = mined.drain().map(|target| target.pos).collect();
            let mut stabs = world.resource_mut::<Messages<Stab>>();
            (stabs.drain().count(), mined)
        }
    }

    /// Whoever stands nearer than the block gets the stab, and the block nothing.
    #[test]
    fn the_nearest_thing_takes_the_click() {
        // The eye is at 11.5 and the granite six blocks further on.
        let granite = Some(BlockPos(IVec3::new(9, 4, 5)));
        for (z, dead, expected) in [
            (None, false, (0, vec![granite])),
            (Some(9.), false, (1, vec![])),
            (Some(7.8), false, (1, vec![])),
            (Some(7.6), false, (0, vec![granite])),
            (Some(9.), true, (0, vec![granite])),
        ] {
            let mut session = Harness::thrust(z, dead);
            assert_eq!(session.strike(), expected, "{z:?} dead={dead}");
        }
        // A block in between protects them, even one without a collision.
        let mut session = Harness::thrust(Some(9.), false);
        let world = session.0.world_mut();
        let blocks = &world.resource::<ClientContent>().0.blocks;
        let grass = blocks.id("base:grass-tall").unwrap();
        let pos = BlockPos(IVec3::new(9, 4, 10));
        world.write_message(Harness::edit(pos, grass));
        session.0.update();
        assert_eq!(session.strike(), (0, vec![Some(pos)]));
    }

    /// A sword is ready sooner, but it leaves whoever only a spear reaches to the next step.
    #[test]
    fn a_sword_is_shorter_and_faster() {
        let sword = "base:copper-sword";
        let granite = Some(BlockPos(IVec3::new(9, 4, 5)));
        // The eye is at 11.5, and a body reaches out a third of a block.
        for (z, expected) in [(8.3, (1, vec![])), (8.1, (0, vec![granite]))] {
            let mut session = Harness::thrust_with(sword, Some(z), false);
            assert_eq!(session.strike(), expected, "{z}");
        }
        let mut session = Harness::thrust_with(sword, Some(9.), false);
        assert_eq!(session.strike(), (1, vec![]));
        for (millis, expected) in [(450, 0), (50, 1)] {
            let mut time = session.0.world_mut().resource_mut::<Time>();
            time.advance_by(Duration::from_millis(millis));
            assert_eq!(session.strike(), (expected, vec![]), "{millis}");
        }
        // Frames never end with the pause, but that does not add up.
        let mut stabs = 0;
        for _ in 0..340 {
            let mut time = session.0.world_mut().resource_mut::<Time>();
            time.advance_by(Duration::from_millis(30));
            stabs += session.strike().0;
        }
        assert_eq!(stabs, 20, "in 10.2 seconds");
    }

    /// A spear reaches a prisoner through the bars and the living over the dead.
    #[test]
    fn stabs_choose_the_living() {
        use voxelith_core::Sex;
        use voxelith_protocol::{AnimalLook, AnimalPose};
        let trap = BlockPos(IVec3::new(9, 4, 9));
        for (code, act, dead, expected) in [
            ("cage-trap-shut", AnimalAct::Held, false, (1, vec![])),
            ("air", AnimalAct::Idle, true, (1, vec![])),
            ("granite", AnimalAct::Idle, false, (0, vec![Some(trap)])),
        ] {
            let mut session = Harness::thrust(None, false);
            let world = session.0.world_mut();
            let blocks = &world.resource::<ClientContent>().0.blocks;
            let block = if code == "air" {
                voxelith_core::BlockId::AIR
            } else {
                blocks.id(&format!("base:{code}")).unwrap()
            };
            world.write_message(Harness::edit(trap, block));
            // The animal is in the cell or right behind it, and a carcass before it.
            let behind = if code == "granite" { 8.2 } else { 9.5 };
            let animals = [(behind, act, true), (10.5, AnimalAct::Dead, dead)];
            for (z, act, _) in animals.into_iter().filter(|it| it.2) {
                let look = AnimalLook::builder()
                    .species("base:rabbit".into())
                    .sex(Sex::Male)
                    .grown(true)
                    .build();
                let position = DVec3::new(9.5, 4.4, z);
                let pose = AnimalPose { position, yaw: 0. };
                world.spawn((look, pose, act));
            }
            session.0.update();
            assert_eq!(session.strike(), expected, "{code}");
        }
    }

    /// Holding the button repeats the stab at the pace of the server, also into the air.
    #[test]
    fn stabs_keep_their_distance() {
        let mut session = Harness::thrust(None, false);
        let mut motion = session.0.world_mut().resource_mut::<Motion>();
        motion.pose.yaw = std::f32::consts::PI;
        assert_eq!(session.strike(), (1, vec![]));
        let wait = |session: &mut Harness, millis| {
            let mut time = session.0.world_mut().resource_mut::<Time>();
            time.advance_by(Duration::from_millis(millis));
        };
        wait(&mut session, 750);
        assert_eq!(session.strike(), (0, vec![]));
        wait(&mut session, 50);
        assert_eq!(session.strike(), (1, vec![]));
        // Without the weapon the same button mines or does nothing.
        wait(&mut session, 1000);
        session.player().inventory.hotbar[0] = None;
        assert_eq!(session.strike(), (0, vec![]));
    }
}
