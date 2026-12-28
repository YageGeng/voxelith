//! Local survival state shared by movement, interactions and presentation.
use crate::session::SessionResources;
use bevy::prelude::*;
use voxelith_core::{DamageCause, Vitals};
use voxelith_protocol::{BodyWarmth, PlayerName, ReplicatedVitals};

use crate::ClientState;

pub(crate) struct VitalsPlugin;

impl Plugin for VitalsPlugin {
    /// Apply replicated life transitions before input sampling and any fixed ticks.
    fn build(&self, app: &mut App) {
        app.session_cleanup::<LocalVitals>().add_systems(
            RunFixedMainLoop,
            (
                // The first news can arrive before the world is ready to play.
                LocalVitals::feel.run_if(resource_exists::<LocalVitals>),
                LocalVitals::sync.run_if(in_state(ClientState::Playing)),
            )
                .chain()
                .in_set(RunFixedMainLoopSystems::BeforeFixedMainLoop),
        );
    }
}

/// Keep public remote replicas out of input prediction and the local HUD.
#[derive(Resource)]
pub(crate) struct LocalVitals {
    pub name: String,
    pub meters: Option<Vitals>,
    /// What the server tells only this player.
    pub warmth: BodyWarmth,
}

// Changed includes new vitals. A late name can also identify an existing replica.
type VitalsUpdate = Or<(Changed<ReplicatedVitals>, Added<PlayerName>)>;

impl LocalVitals {
    /// Take over the latest warmth, with or without other news about the body.
    fn feel(
        mut local: ResMut<'_, Self>,
        mut news: MessageReader<'_, '_, BodyWarmth>,
    ) {
        if let Some(&warmth) = news.read().last() {
            local.warmth = warmth;
            if let Some(meters) = &mut local.meters {
                warmth.apply(meters);
            }
        }
    }

    /// Retain the last known state during replication gaps, especially after death.
    pub(crate) fn sync(
        local: ResMut<'_, Self>,
        players: Query<'_, '_, (&PlayerName, &ReplicatedVitals), VitalsUpdate>,
    ) {
        if let Some(replica) = local.own(players) {
            let mut meters = replica.0.clone();
            local.warmth.apply(&mut meters);
            local
                .map_unchanged(|it| &mut it.meters)
                .set_if_neq(Some(meters));
        }
    }

    /// Tell whether this is the name of the local player.
    pub(crate) fn is(&self, name: &str) -> bool {
        self.name == name
    }

    /// Pick out what the server tells about the local player.
    pub(crate) fn own<'a, T>(
        &self,
        players: impl IntoIterator<Item = (&'a PlayerName, T)>,
    ) -> Option<T> {
        let mut players = players.into_iter();
        let (_, own) = players.find(|(name, _)| self.is(&name.0))?;
        Some(own)
    }

    /// Permit existing controls before the first vitals packet reaches a playing client.
    pub(crate) fn alive(local: Option<Res<'_, Self>>) -> bool {
        local.is_some_and(|local| local.dead().is_none())
    }

    /// Read the server's cause instead of inferring death from a display fraction.
    pub(crate) fn dead(&self) -> Option<&DamageCause> {
        self.meters.as_ref()?.dead.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Harness;

    /// A delayed identity must reveal death, and losing the replica must not revive the player.
    #[test]
    fn late_name_and_replication_gap_preserve_death() {
        let mut session = Harness::new();
        let mut dead = Vitals::fresh();
        dead.health = 0.;
        dead.dead = Some(DamageCause::Fall);
        let owner = session
            .0
            .world_mut()
            .spawn(ReplicatedVitals(dead.clone()))
            .id();
        session.0.update();
        assert!(session.0.world().resource::<LocalVitals>().meters.is_none());
        session
            .0
            .world_mut()
            .entity_mut(owner)
            .insert(PlayerName("Player".into()));
        session.0.update();
        assert_eq!(
            session.0.world().resource::<LocalVitals>().meters,
            Some(dead)
        );
        session.0.world_mut().despawn(owner);
        session.0.update();
        assert_eq!(
            session.0.world().resource::<LocalVitals>().dead(),
            Some(&DamageCause::Fall)
        );
    }
}
