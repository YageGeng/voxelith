//! Authoritative survival and respawn transitions.
use std::time::Duration;

use bevy::{
    ecs::system::SystemParam,
    math::{DVec3, Vec3Swizzles},
    prelude::*,
};
use bevy_replicon::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::{
    BlockPos, Blow, Content, DamageCause, Exposure, FallTracker, Feat, Force,
    GameMode, Hearth, ShapeBox, Shield, UseAction, Vitals, VitalsInput,
};
use voxelith_protocol::{
    BodyWarmth, Carrying, Correction, Hurt, Noise, PlayerPose, Posture,
    ReplicatedVitals, Respawn, WorkStopped,
};

use crate::{
    DeathPenalty, DropSpawn, HeldUse, PlayerInventory, WorldClock, WorldRules,
    WorldSave,
    combat::Combat,
    deeds::Record,
    fire::Fires,
    movement::Gait,
    playlog::News,
    reports::Reports,
    rooms::Surroundings,
    session::Session,
    sleep::{BedSearch, RespawnBed, Sleep},
    smithing::HammerArm,
    wildlife::{Voices, Wildlife},
    world::Terrain,
};

/// A blow on its way to a player, from wherever the attacker stands.
#[derive(Clone, Debug, TypedBuilder)]
pub(crate) struct Assault {
    pub(crate) force: Force,
    pub(crate) cause: DamageCause,
    pub(crate) from: DVec3,
    pub(crate) now: Duration,
}

/// Keep validated fall history private while exposing the core meters to gameplay.
#[derive(Component, TypedBuilder)]
#[require(Combat, Gait, HammerArm)]
#[builder(builder_method(vis = ""), builder_type(vis = "pub(crate)"))]
pub struct PlayerVitals {
    pub vitals: Vitals,
    #[builder(default)]
    fall: FallTracker,
    // Applied hits await their feedback, and maybe a death, later in the same tick.
    #[builder(default)]
    pending_hits: Vec<DamageCause>,
    // A shield has met a blow since the last feedback, whatever got through.
    #[builder(default)]
    blocked: bool,
    // What the body used up since the playlog last heard of it.
    #[builder(default)]
    burnt: f64,
    #[builder(default, setter(skip))]
    sample: Option<Sample>,
    // What the owner has heard last about the own warmth.
    #[builder(default)]
    told: Option<BodyWarmth>,
}

/// The last look at the surroundings of a body.
#[derive(Clone, Copy)]
struct Sample {
    /// Nothing where the terrain was not loaded.
    exposure: Option<Exposure>,
    /// The bed around the body, whose blanket counts from the first moment to the last.
    bed: Option<BlockPos>,
    at: Duration,
}

impl From<Vitals> for PlayerVitals {
    /// Start admission and respawn without movement history or unreported hits.
    fn from(vitals: Vitals) -> Self {
        Self::builder().vitals(vitals).build()
    }
}

/// Apply feedback and death effects identically for every source of damage.
#[derive(SystemParam)]
pub(crate) struct DamageEffects<'w, 's> {
    commands: Commands<'w, 's>,
    // The world penalty applies independently of a player's mode override.
    rules: Res<'w, WorldRules>,
    hurts: MessageWriter<'w, ToClients<Hurt>>,
    drops: MessageWriter<'w, DropSpawn>,
    reports: Reports<'w>,
    holds: Query<'w, 's, &'static HeldUse>,
    stops: MessageWriter<'w, ToClients<WorkStopped>>,
}

impl DamageEffects<'_, '_> {
    /// Report every applied hit, resolving a lethal batch only once.
    fn resolve(
        &mut self,
        client: Entity,
        player: Entity,
        pose: &PlayerPose,
        inventory: &mut PlayerInventory,
        state: &mut PlayerVitals,
    ) {
        // Nobody keeps a pan or a crucible level through a blow, nor a tool on an anvil. What
        // is in there stays there.
        if state.pending_hits.iter().any(DamageCause::is_blow)
            && let Ok(hold) = self.holds.get(player)
            && matches!(
                hold.action,
                UseAction::Pan { .. }
                    | UseAction::Pour { .. }
                    | UseAction::Mend { .. }
            )
        {
            self.stops.write(hold.stopped(client.into(), false));
            self.commands.entity(player).remove::<HeldUse>();
        }
        for cause in state.pending_hits.drain(..) {
            self.hurts.write(ToClients {
                targets: SendTargets::Single(client.into()),
                message: Hurt { cause },
            });
        }
        let Some(cause) = state.vitals.dead.clone() else {
            return;
        };
        // Mining revalidates the dead player through Edits::target before advancing.
        tracing::info!("player {player} died from {cause:?}");
        // A respawn in this very tick moves the body and forgets the cause.
        let news = News::Died(cause, pose.position);
        self.reports.note(player, news);
        // A new life in this tick must not go on with what the old one was about to do.
        self.commands.entity(player).remove::<HeldUse>();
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
    /// How often to look at the weather, the walls and the fires around a player.
    const SAMPLE: Duration = Duration::from_millis(500);

    /// Take some satiety for hard work. An empty stomach has nothing left to give.
    pub(crate) fn toil(&mut self, satiety: f32) {
        let before = self.vitals.satiety;
        self.vitals.satiety = (before - satiety).max(0.);
        self.burnt += f64::from(before) - f64::from(self.vitals.satiety);
    }

    /// Apply a validated landing now. Its feedback follows in [`Self::settle`].
    pub(crate) fn track_fall(
        &mut self,
        feet_y: f64,
        grounded: bool,
        wet: bool,
        now: f64,
    ) {
        if let Some(amount) = self.fall.update(feet_y, grounded, wet)
            && self.vitals.damage(amount, &DamageCause::Fall, now)
        {
            self.pending_hits.push(DamageCause::Fall);
        }
    }

    /// Take a blow, and tell whether it has met the body or at least a shield or armour.
    ///
    /// Stabs, thrown weapons, teeth and hooves end here alike. Whether somebody really is
    /// that low comes from the server. Feedback and death follow in [`Self::settle`], which
    /// has to run after the caller.
    pub(crate) fn take(
        &mut self,
        assault: &Assault,
        (pose, low): (&PlayerPose, bool),
        inventory: &mut PlayerInventory,
        content: &Content,
    ) -> bool {
        let Assault {
            force,
            cause,
            from,
            now,
        } = assault;
        let now = now.as_secs_f64();
        if inventory.mode != GameMode::Survival
            || !self.vitals.is_exposed(cause, now)
        {
            return false;
        }
        let ahead = pose.look().xz().normalize_or_zero();
        let way = (*from - pose.position).xz().normalize_or(ahead);
        let blow = Blow {
            force: *force,
            front: ahead.dot(way) >= Shield::ARC,
            raised: low,
        };
        let (damage, blocked) = inventory.parry(blow, content);
        self.blocked |= blocked;
        if self.vitals.damage(damage, cause, now) {
            self.pending_hits.push(cause.clone());
        } else {
            self.vitals.deflect(cause, now);
        }
        true
    }

    /// Take a blow by the weapon of another player, if this world allows that at all.
    pub(crate) fn strike(
        &mut self,
        (force, from): (Force, DVec3),
        now: Duration,
        body: (&PlayerPose, bool),
        inventory: &mut PlayerInventory,
        world: &Terrain<'_>,
    ) -> bool {
        let assault = Assault::builder()
            .force(force)
            .cause(DamageCause::Spear)
            .from(from)
            .now(now)
            .build();
        world.rules().pvp
            && self.take(&assault, body, inventory, world.content())
    }

    /// Advance only online survival players using the last accepted eye position.
    pub(crate) fn tick(
        world: Terrain<'_>,
        (fires, mut around): (Res<'_, Fires>, Surroundings<'_>),
        // Cooldowns use the same pause-aware instant as landing damage.
        (time, clock): (Res<'_, Time<Fixed>>, Res<'_, WorldClock>),
        sessions: Query<'_, '_, &Session>,
        mut players: Query<
            '_,
            '_,
            (&PlayerPose, &PlayerInventory, &mut Self, &mut Gait, &Sleep),
        >,
    ) {
        let hours = time.delta_secs_f64()
            * clock.calendar().game_hours_per_real_second();
        for session in &sessions {
            let Ok((pose, inventory, mut state, mut gait, sleep)) =
                players.get_mut(session.player)
            else {
                continue;
            };
            // The cold slows walking and sprinting alike.
            let sprinting = gait.sprints(time.delta());
            // A lethal landing skips passive changes.
            if inventory.mode == GameMode::Survival
                && state.vitals.dead.is_none()
            {
                let underwater = pose.eye_underwater(|pos| world.is_fluid(pos));
                let before = state.vitals.satiety;
                let at = clock.elapsed;
                let bed = sleep.bed();
                let recent = state.sample.filter(|sample| {
                    sample.bed == bed
                        && at.saturating_sub(sample.at) < Self::SAMPLE
                });
                let sample = recent.unwrap_or_else(|| Sample {
                    exposure: around.exposure(pose, inventory, bed),
                    bed,
                    at,
                });
                state.sample = Some(sample);
                let armor = inventory.inventory.armor(world.content());
                let hits = state.vitals.tick(
                    &VitalsInput::builder()
                        .dt(time.delta_secs())
                        .now(clock.elapsed.as_secs_f64())
                        .sprinting(sprinting)
                        .eye_underwater(underwater)
                        .asleep(sleep.0.is_some())
                        .hours(hours)
                        .burden(armor.map_or(0., |it| it.hunger))
                        .exposure(sample.exposure)
                        .build(),
                );
                state.pending_hits.extend(hits);
                state.burnt +=
                    f64::from(before) - f64::from(state.vitals.satiety);
                // Flames occupy the whole cell for damage, independent of collision geometry.
                let blocks = fires.blocks;
                if pose.bounds().intersects(|pos, out| {
                    let cell = world.cell(pos);
                    let lit = cell
                        .filter(|cell| {
                            // The walls of an oven keep its fire inside.
                            !matches!(
                                blocks.hearth(cell.block),
                                Some((Hearth::Oven, _))
                            )
                        })
                        .and_then(|cell| blocks.is_lit(cell.block));
                    if lit == Some(true) {
                        out.push(ShapeBox::FULL.to_aabb(pos));
                    }
                }) && state.vitals.damage(
                    // Keep contact damage with the other survival constants.
                    Vitals::FIRE_DAMAGE,
                    &DamageCause::Fire,
                    clock.elapsed.as_secs_f64(),
                ) {
                    state.pending_hits.push(DamageCause::Fire);
                }
            }
        }
    }

    /// Report the hits since the last call, wake whoever slept and let the dead drop
    /// everything.
    ///
    /// This runs again after every source of damage. The drops of a death thus become items
    /// in the same tick, before the player can disconnect or the server can stop.
    pub(crate) fn settle(
        sessions: Query<'_, '_, (Entity, &Session)>,
        mut players: Query<
            '_,
            '_,
            (&PlayerPose, &mut PlayerInventory, &mut Self, &mut Sleep),
        >,
        mut effects: DamageEffects<'_, '_>,
        mut voices: Voices<'_, '_>,
    ) {
        for (client, &Session { player, .. }) in &sessions {
            let Ok((pose, mut inventory, mut state, mut sleep)) =
                players.get_mut(player)
            else {
                continue;
            };
            if std::mem::take(&mut state.bypass_change_detection().blocked) {
                voices.noise(Noise::ShieldBlock, pose.eye());
                effects.reports.did(player, Feat::Block);
            }
            if state.pending_hits.is_empty() {
                continue;
            }
            if let Some(asleep) = &mut sleep.0 {
                asleep.disturbed = true;
            }
            effects.resolve(client, player, pose, &mut inventory, &mut state);
        }
    }

    /// Tell the playlog once per tick what the body has used up, however long that tick was.
    pub(crate) fn note(
        mut players: Query<'_, '_, (Entity, &mut Self)>,
        mut reports: Reports<'_>,
    ) {
        for (player, mut state) in &mut players {
            if state.burnt != 0. {
                let burnt = std::mem::take(&mut state.burnt);
                reports.note(player, News::Satiety(-burnt));
            }
        }
    }

    /// Teleport after action processing so queued dead input cannot move the new body.
    ///
    /// An animal in the arms has to get away first, which takes the land where its holder died.
    pub(crate) fn respawn(
        (save, clock, wildlife): (
            Res<'_, WorldSave>,
            Res<'_, WorldClock>,
            Res<'_, Wildlife>,
        ),
        (mut requests, mut waiting): (
            MessageReader<'_, '_, FromClient<Respawn>>,
            Local<'_, Vec<ClientId>>,
        ),
        mut sessions: Query<'_, '_, &mut Session>,
        mut players: Query<
            '_,
            '_,
            (
                &mut PlayerPose,
                &mut Self,
                &mut RespawnBed,
                &mut Record,
                Has<Carrying>,
            ),
        >,
        mut beds: BedSearch<'_>,
        mut corrections: MessageWriter<'_, ToClients<Correction>>,
    ) {
        let mut asking = std::mem::take(&mut *waiting);
        let known = asking.len();
        // A dead player can click many times while the land is loading.
        for request in requests.read() {
            if !asking.contains(&request.client_id) {
                asking.push(request.client_id);
            }
        }
        for (i, id) in asking.into_iter().enumerate() {
            let ClientId::Client(client) = id else {
                continue;
            };
            let Ok(mut session) = sessions.get_mut(client) else {
                continue;
            };
            let Ok((mut pose, mut state, mut bed, mut record, carries)) =
                players.get_mut(session.player)
            else {
                continue;
            };
            if state.vitals.dead.is_none() {
                continue;
            }
            // It would stay in the arms for good where no land can take it, so there it comes
            // along into the new life.
            if carries && !wildlife.is_sealed(pose.position) {
                if i >= known {
                    tracing::debug!(
                        "player {} respawns once the animal is gone",
                        session.player
                    );
                }
                waiting.push(id);
                continue;
            }
            // Neither the old peak nor the old displacement budget crosses lives.
            session.allowance.reset();
            pose.position =
                beds.place(id, &mut bed).unwrap_or_else(|| save.spawn());
            pose.posture = Posture::Standing;
            *state = state.vitals.respawned().into();
            record.born = clock.time().total_hours;
            tracing::info!(
                "player {} respawned at {:?}",
                session.player,
                pose.position
            );
            corrections.write(ToClients {
                targets: SendTargets::Single(id),
                message: Correction {
                    position: pose.position,
                },
            });
        }
    }

    /// Publish the final meters without replicating changes to fall history alone, and tell
    /// the owners how warm they are.
    pub(crate) fn publish(
        sessions: Query<'_, '_, (Entity, &Session)>,
        mut players: Query<
            '_,
            '_,
            (&mut Self, &mut ReplicatedVitals),
            Changed<Self>,
        >,
        mut news: MessageWriter<'_, ToClients<BodyWarmth>>,
    ) {
        for (state, mut replica) in &mut players {
            replica.set_if_neq(ReplicatedVitals::from(&state.vitals));
        }
        for (client, session) in &sessions {
            let Ok((mut state, _)) = players.get_mut(session.player) else {
                continue;
            };
            let warmth = BodyWarmth::from(&state.vitals);
            if state.told != Some(warmth) {
                // This is no change of the body.
                state.bypass_change_detection().told = Some(warmth);
                news.write(ToClients {
                    targets: SendTargets::Single(client.into()),
                    message: warmth,
                });
            }
        }
    }
}
