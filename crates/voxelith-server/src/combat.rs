//! Stabs with a weapon in the hand. Thrown weapons fly with the dropped items.
use std::time::Duration;

use bevy::prelude::*;
use bevy_replicon::prelude::*;
use voxelith_core::{BlockPos, Gear, Ray, WeaponDef};
use voxelith_protocol::{Carrying, PlayerPose, Stab};

use crate::{
    PlayerInventory, PlayerVitals, WorldClock,
    movement::{Gait, Movement},
    playlog::{News, Note},
    session::Session,
    wildlife::Beasts,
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
    /// Resolve every stab by what the server knows, in the order of the requests.
    pub(crate) fn receive(
        world: Movement<'_>,
        clock: Res<'_, WorldClock>,
        (sessions, carriers): (
            Query<'_, '_, &Session>,
            Query<'_, '_, (), With<Carrying>>,
        ),
        mut players: Fighters<'_, '_>,
        mut beasts: Beasts<'_, '_>,
        (mut requests, mut notes): (
            MessageReader<'_, '_, FromClient<Stab>>,
            MessageWriter<'_, Note>,
        ),
    ) {
        for request in requests.read() {
            if let ClientId::Client(client) = request.client_id
                && let Ok(&Session { player, .. }) = sessions.get(client)
                && let Err(reason) = if carriers.contains(player) {
                    Err("both arms carry an animal")
                } else {
                    let now = clock.elapsed;
                    Self::stab(player, &world, now, &mut players, &mut beasts)
                }
            {
                tracing::debug!("rejected stab of player {player}: {reason}");
                let news = News::Refused("stab", reason);
                notes.write(Note { player, news });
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
                let body = PlayerPose::bounds_at(pose.position);
                Some((line.distance(&body)?, id))
            })
            .min_by(|(a, _), (b, _)| a.total_cmp(b))
    }

    /// Stab the nearest living player or animal in sight. A stab into the air costs only time.
    fn stab(
        player: Entity,
        world: &Movement<'_>,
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
        let Some(Gear::Spear(weapon)) =
            held.and_then(|stack| stack.usable_gear(&world.content().items))
        else {
            return Err("no weapon in the main hand");
        };
        if now < combat.ready {
            return Err("too soon after the last one");
        }
        let sight = Ray {
            max_dist: WeaponDef::REACH,
            ..pose.ray(pose.look())
        };
        if world.cell(BlockPos::from(sight.origin)).is_none() {
            return Err("chunk not loaded");
        }
        combat.ready = now + WeaponDef::STAB_INTERVAL;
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
            let blow = (weapon.stab, sight.origin);
            let body = (pose, gait.is_low());
            state.strike(blow, now, body, &mut inventory, world)
        } else {
            beasts.strike(target, player, weapon.stab);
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
    use voxelith_core::{
        BlockId, Chunk, ChunkPos, DamageCause, GameMode, Inventory, ItemStack,
        Vitals,
    };
    use voxelith_protocol::{PlayerName, ReplicatedVitals};

    use super::*;
    use crate::{
        ChunkMap, WorldSave, deeds::Record, save::SaveQueue, sleep::RespawnBed,
        tests::Harness, world::Registry,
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
