//! Stabs with a weapon in the hand. Thrown weapons fly with the dropped items.
use std::time::Duration;

use bevy::prelude::*;
use voxelith_core::{BlockPos, Gear, Ray};
use voxelith_protocol::{Carrying, PlayerPose, Stab};

use crate::{
    PlayerInventory, PlayerVitals, ServerPlugin, WorldClock,
    budget::{Request, Requests},
    edits::Reach,
    movement::Gait,
    wildlife::Beasts,
    world::Terrain,
};

/// When a player may stab again, by the clock that stops with the world.
#[derive(Component, Default)]
pub(crate) struct Combat {
    ready: Duration,
}

/// Everybody who can stab or be stabbed.
pub(crate) type Fighters<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static PlayerPose,
        &'static mut PlayerInventory,
        &'static mut PlayerVitals,
        &'static mut Combat,
        &'static Gait,
    ),
>;

impl Combat {
    /// Stabs that a client sends at the pace of its weapon can still arrive a little closer
    /// together.
    const JITTER: Duration = ServerPlugin::TICK.saturating_mul(2);

    /// Begin the pause after a stab with some weapon, unless the last one is not over. Tell
    /// for which moment the stab counts.
    ///
    /// An early one counts for the end of the pause, so that it wins nothing, and whoever it
    /// hits is not still safe from the last.
    fn strike(
        &mut self,
        now: Duration,
        interval: Duration,
    ) -> Option<Duration> {
        let due = self.ready.max(now);
        if due > now + Self::JITTER {
            return None;
        }
        self.ready = due + interval;
        Some(due)
    }

    /// Resolve every stab by what the server knows, in the order of the requests.
    pub(crate) fn receive(
        world: Terrain<'_>,
        clock: Res<'_, WorldClock>,
        carriers: Query<'_, '_, (), With<Carrying>>,
        mut players: Fighters<'_, '_>,
        mut beasts: Beasts<'_, '_>,
        mut requests: Requests<'_, '_, Stab>,
    ) {
        for Request { player, .. } in requests.read() {
            let stabbed = if carriers.contains(player) {
                Err(Reach::LADEN)
            } else {
                let now = clock.elapsed;
                Self::stab(player, &world, now, &mut players, &mut beasts)
            };
            if let Err(reason) = stabbed {
                beasts.reports.refuse(player, "stab", None, reason);
            }
        }
    }

    /// Find the first living player on a line, other than whoever attacks.
    pub(crate) fn target(
        attacker: Entity,
        line: &Ray,
        players: &Fighters<'_, '_>,
    ) -> Option<(f64, Entity)> {
        players
            .iter()
            .filter(|(id, _, _, state, ..)| {
                *id != attacker && state.vitals.dead.is_none()
            })
            .filter_map(|(id, pose, ..)| {
                let body = pose.bounds();
                Some((line.distance(&body)?, id))
            })
            .min_by(|(a, _), (b, _)| a.total_cmp(b))
    }

    /// Stab the nearest living player or animal in sight. A stab into the air costs only time.
    fn stab(
        player: Entity,
        world: &Terrain<'_>,
        now: Duration,
        players: &mut Fighters<'_, '_>,
        beasts: &mut Beasts<'_, '_>,
    ) -> Result<(), &'static str> {
        let (_, pose, inventory, state, mut combat, _) =
            players.get_mut(player).map_err(|_gone| "player missing")?;
        if state.vitals.dead.is_some() {
            return Err("player dead");
        }
        let slot = inventory.inventory.main_hand();
        let held = inventory.inventory.held(slot);
        let gear =
            held.and_then(|stack| stack.usable_gear(&world.content().items));
        let Some(thrust) = gear.and_then(Gear::thrust) else {
            return Err("no weapon in the main hand");
        };
        let sight = Ray {
            max_dist: thrust.reach,
            ..pose.ray(pose.look())
        };
        if world.cell(BlockPos::from(sight.origin)).is_none() {
            return Err("chunk not loaded");
        }
        // The pause belongs to the weapon that has just been used, whatever comes next.
        let due = combat
            .strike(now, thrust.interval)
            .ok_or("too soon after the last one")?;
        let person = Self::target(player, &sight, players);
        let animal = beasts.target(&sight);
        let nearest = [person, animal]
            .into_iter()
            .flatten()
            .min_by(|(a, _), (b, _)| a.total_cmp(b));
        let Some((max_dist, target)) = nearest else {
            return Ok(());
        };
        // A spear goes through the bars of a trap.
        let cage = beasts.cage(target);
        let wall = world.aim(&Ray { max_dist, ..sight });
        if wall.is_some_and(|at| Some(at) != cage) {
            return Err("a block is in the way");
        }
        let hurt = if let Ok((_, pose, mut inventory, mut state, _, gait)) =
            players.get_mut(target)
        {
            let blow = (thrust.force, sight.origin);
            let body = (pose, gait.is_low());
            state.strike(blow, due, body, &mut inventory, world)
        } else {
            beasts.strike(target, player, thrust.force.damage);
            true
        };
        if hurt {
            tracing::debug!("{player} stabbed {target} from {max_dist} blocks");
            let (_, _, mut inventory, ..) =
                players.get_mut(player).expect("checked above");
            inventory.wear(slot, world.content());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use bevy::{ecs::system::RunSystemOnce, math::DVec3};
    use bevy_replicon::prelude::*;
    use voxelith_core::{
        BlockId, Chunk, ChunkPos, DamageCause, GameMode, Inventory, ItemStack,
        Vitals,
    };
    use voxelith_protocol::{PlayerName, ReplicatedVitals};

    use super::*;
    use crate::{
        ChunkMap, Marks, Prospector, WorldSave, deeds::Record, save::SaveQueue,
        session::Session, sleep::RespawnBed, tests::Harness, world::Registry,
    };

    /// The server can stop right after the tick of a deadly stab. What the victim had is then
    /// on the ground, and only there.
    #[test]
    fn a_shutdown_after_a_deadly_stab_saves_the_drops() {
        let mut h = Harness::new("deadly-stab");
        let world = h.app.world_mut();
        let content = Arc::clone(&world.resource::<Registry>().0);
        let stack = |code| {
            let item = content.items.id(code).unwrap();
            ItemStack::fresh(item, 1, &content)
        };
        let mut chunks = world.resource_mut::<ChunkMap>();
        for pos in ChunkPos::column_layers(IVec2::ZERO) {
            chunks.0.insert(pos, Chunk::uniform(BlockId::AIR));
        }
        let place = DVec3::new(16., 100., 20.);
        let [attacker, _victim] = [
            ("Attacker", 0., "base:stone-spear"),
            ("Victim", 2., "base:stick"),
        ]
        .map(|(name, distance, code)| {
            let mut inventory = Inventory::default();
            inventory.hotbar[0] = stack(code);
            let vitals = Vitals::builder()
                .health(1.)
                .satiety(Vitals::MAX_SATIETY)
                .air(Vitals::MAX_AIR)
                .build();
            let player = world.spawn((
                PlayerName(name.into()),
                PlayerPose::builder()
                    .position(place - DVec3::Z * distance)
                    .yaw(0.)
                    .pitch(0.)
                    .build(),
                PlayerInventory::builder()
                    .inventory(inventory)
                    .mode(GameMode::Survival)
                    .build(),
                ReplicatedVitals::from(&vitals),
                PlayerVitals::from(vitals),
                RespawnBed(None),
                Marks(default()),
                Prospector::default(),
                Record::builder().born(0.).build(),
            ));
            let player = player.id();
            let session = Session {
                player,
                allowance: default(),
            };
            world.spawn(session).id()
        });
        world.write_message(FromClient {
            client_id: ClientId::Client(attacker),
            message: Stab,
        });
        world.run_schedule(FixedUpdate);
        world.run_system_once(SaveQueue::flush).unwrap().unwrap();
        let save = world.resource::<WorldSave>();
        let victim = save.load_player("Victim").unwrap().unwrap();
        assert_eq!(victim.vitals.dead, Some(DamageCause::Spear));
        assert_eq!(victim.inventory.resolve(&content), Inventory::default());
        let layer = BlockPos(place.as_ivec3()).chunk();
        let chunk = save.load_chunk(layer, &content).unwrap().unwrap();
        let lying: Vec<_> = chunk.items.iter().map(|it| it.stack).collect();
        assert_eq!(lying, [stack("base:stick").unwrap()]);
    }
}
