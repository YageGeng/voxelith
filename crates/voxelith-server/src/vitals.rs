//! Authoritative survival and respawn transitions.
use bevy::{ecs::system::SystemParam, prelude::*};
use bevy_replicon::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::{
    DamageCause, FallTracker, GameMode, ShapeBox, Vitals, VitalsInput,
};
use voxelith_protocol::{
    Correction, Hurt, PlayerPose, ReplicatedVitals, Respawn,
};

use crate::{
    DeathPenalty, DropSpawn, PlayerInventory, WorldClock, WorldRules,
    WorldSave,
    fire::Fires,
    movement::Movement,
    playlog::{News, Note},
    session::Session,
    sleep::{BedSearch, RespawnBed, Sleep},
};

/// Keep validated fall history private while exposing the core meters to gameplay.
#[derive(Component, TypedBuilder)]
#[builder(builder_method(vis = ""), builder_type(vis = "pub(crate)"))]
pub struct PlayerVitals {
    pub vitals: Vitals,
    #[builder(default)]
    fall: FallTracker,
    // Applied hits await one feedback and death pass before player actions.
    #[builder(default)]
    pending_hits: Vec<DamageCause>,
    // What the body used up since the playlog last heard of it.
    #[builder(default)]
    burnt: f64,
}

impl From<Vitals> for PlayerVitals {
    /// Start admission and respawn without movement history or unreported hits.
    fn from(vitals: Vitals) -> Self {
        Self::builder().vitals(vitals).build()
    }
}

/// Apply feedback and death effects identically for movement and timed hits.
#[derive(SystemParam)]
pub(crate) struct DamageEffects<'w> {
    // The world penalty applies independently of a player's mode override.
    rules: Res<'w, WorldRules>,
    hurts: MessageWriter<'w, ToClients<Hurt>>,
    drops: MessageWriter<'w, DropSpawn>,
    notes: MessageWriter<'w, Note>,
}

impl DamageEffects<'_> {
    /// Report every applied hit, resolving a lethal batch only once.
    fn resolve(
        &mut self,
        client: Entity,
        player: Entity,
        pose: &PlayerPose,
        inventory: &mut PlayerInventory,
        state: &mut PlayerVitals,
    ) {
        for cause in state.pending_hits.drain(..) {
            self.hurts.write(ToClients {
                targets: SendTargets::Single(client.into()),
                message: Hurt { cause },
            });
        }
        let Some(cause) = state.vitals.dead else {
            return;
        };
        // Mining revalidates the dead player through Edits::target before advancing.
        tracing::info!("player {player} died from {cause:?}");
        // A respawn in this very tick moves the body and forgets the cause.
        let news = News::Died(cause, pose.position);
        self.notes.write(Note { player, news });
        if self.rules.death_penalty == DeathPenalty::Keep {
            return;
        }
        // Drain transient slots directly: closing the grid would merge stacks.
        for stack in inventory.inventory.slots_mut().filter_map(Option::take) {
            self.drops.write(
                DropSpawn::builder()
                    .pos(pose.position)
                    .stack(stack)
                    .velocity(Vec3::ZERO)
                    .keep_separate(true)
                    .build(),
            );
        }
        inventory.queue_snapshot();
    }
}

impl PlayerVitals {
    const SPRINT_THRESHOLD: f64 =
        (PlayerPose::WALK_SPEED + PlayerPose::SPRINT_SPEED) / 2.;

    /// Apply a validated landing now and defer its feedback to the survival tick.
    pub(crate) fn track_fall(
        &mut self,
        feet_y: f64,
        grounded: bool,
        wet: bool,
        now: f64,
    ) {
        if let Some(amount) = self.fall.update(feet_y, grounded, wet)
            && self.vitals.damage(amount, DamageCause::Fall, now)
        {
            self.pending_hits.push(DamageCause::Fall);
        }
    }

    /// Advance only online survival players using the last accepted eye position.
    pub(crate) fn tick(
        world: Movement<'_>,
        fires: Res<'_, Fires>,
        // Cooldowns use the same pause-aware instant as landing damage.
        (time, clock): (Res<'_, Time<Fixed>>, Res<'_, WorldClock>),
        mut sessions: Query<'_, '_, (Entity, &mut Session)>,
        mut players: Query<
            '_,
            '_,
            (&PlayerPose, &mut PlayerInventory, &mut Self, &mut Sleep),
        >,
        mut effects: DamageEffects<'_>,
    ) {
        for (client, mut session) in &mut sessions {
            // Six walking samples cover 100 ms even if delivered in a single 50 ms tick.
            let sprinting = session.horizontal_motion.take().is_some_and(
                |(distance, elapsed, samples)| {
                    let sampled = f64::from(samples) / PlayerPose::MOVEMENT_HZ;
                    distance
                        > Self::SPRINT_THRESHOLD
                            * elapsed.as_secs_f64().max(sampled)
                },
            );
            let Ok((pose, mut inventory, mut state, mut sleep)) =
                players.get_mut(session.player)
            else {
                continue;
            };
            if inventory.mode != GameMode::Survival {
                continue;
            }
            // A lethal landing skips passive changes but still needs its effects this tick.
            if state.vitals.dead.is_none() {
                let underwater = pose.eye_underwater(|pos| world.is_fluid(pos));
                let before = state.vitals.satiety;
                let hits = state.vitals.tick(
                    &VitalsInput::builder()
                        .dt(time.delta_secs())
                        .now(clock.elapsed.as_secs_f64())
                        .sprinting(sprinting)
                        .eye_underwater(underwater)
                        .asleep(sleep.0.is_some())
                        .build(),
                );
                state.pending_hits.extend(hits);
                state.burnt +=
                    f64::from(before) - f64::from(state.vitals.satiety);
                // Flames occupy the whole cell for damage, independent of collision geometry.
                let blocks = fires.blocks;
                if PlayerPose::bounds_at(pose.position).intersects(
                    |pos, out| {
                        let cell = world.cell(pos);
                        let lit =
                            cell.and_then(|cell| blocks.is_lit(cell.block));
                        if lit == Some(true) {
                            out.push(ShapeBox::FULL.to_aabb(pos));
                        }
                    },
                ) && state.vitals.damage(
                    // Keep contact damage with the other survival constants.
                    Vitals::FIRE_DAMAGE,
                    DamageCause::Fire,
                    clock.elapsed.as_secs_f64(),
                ) {
                    state.pending_hits.push(DamageCause::Fire);
                }
            }
            if !state.pending_hits.is_empty() {
                if let Some(asleep) = &mut sleep.0 {
                    asleep.disturbed = true;
                }
                effects.resolve(
                    client,
                    session.player,
                    pose,
                    &mut inventory,
                    &mut state,
                );
            }
        }
    }

    /// Tell the playlog once per tick what the body has used up, however long that tick was.
    pub(crate) fn note(
        mut players: Query<'_, '_, (Entity, &mut Self)>,
        mut notes: MessageWriter<'_, Note>,
    ) {
        for (player, mut state) in &mut players {
            if state.burnt != 0. {
                let burnt = std::mem::take(&mut state.burnt);
                let news = News::Satiety(-burnt);
                notes.write(Note { player, news });
            }
        }
    }

    /// Teleport after action processing so queued dead input cannot move the new body.
    pub(crate) fn respawn(
        save: Res<'_, WorldSave>,
        mut requests: MessageReader<'_, '_, FromClient<Respawn>>,
        mut sessions: Query<'_, '_, &mut Session>,
        mut players: Query<
            '_,
            '_,
            (&mut PlayerPose, &mut Self, &mut RespawnBed),
        >,
        mut beds: BedSearch<'_>,
        mut corrections: MessageWriter<'_, ToClients<Correction>>,
    ) {
        for request in requests.read() {
            let ClientId::Client(client) = request.client_id else {
                continue;
            };
            let Ok(mut session) = sessions.get_mut(client) else {
                continue;
            };
            let Ok((mut pose, mut state, mut bed)) =
                players.get_mut(session.player)
            else {
                continue;
            };
            if state.vitals.dead.is_none() {
                continue;
            }
            // Neither the old peak nor the old displacement budget crosses lives.
            session.last_move = None;
            pose.position = beds
                .place(request.client_id, &mut bed)
                .unwrap_or_else(|| save.spawn());
            *state = Vitals::respawned().into();
            tracing::info!(
                "player {} respawned at {:?}",
                session.player,
                pose.position
            );
            corrections.write(ToClients {
                targets: SendTargets::Single(request.client_id),
                message: Correction {
                    position: pose.position,
                },
            });
        }
    }

    /// Publish the final meters without replicating changes to fall history alone.
    pub(crate) fn publish(
        mut players: Query<
            '_,
            '_,
            (&Self, &mut ReplicatedVitals),
            Changed<Self>,
        >,
    ) {
        for (state, mut replica) in &mut players {
            replica.set_if_neq(state.vitals.into());
        }
    }
}
