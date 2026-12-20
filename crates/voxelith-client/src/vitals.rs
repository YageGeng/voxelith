//! Local survival state shared by movement, interactions and presentation.
use crate::session::SessionResources;
use bevy::prelude::*;
use voxelith_core::{DamageCause, Vitals};
use voxelith_protocol::{PlayerName, ReplicatedVitals};

use crate::ClientState;

pub(crate) struct VitalsPlugin;

impl Plugin for VitalsPlugin {
    /// Apply replicated life transitions before input sampling and any fixed ticks.
    fn build(&self, app: &mut App) {
        app.session_cleanup::<LocalVitals>().add_systems(
            RunFixedMainLoop,
            LocalVitals::sync
                .in_set(RunFixedMainLoopSystems::BeforeFixedMainLoop)
                .run_if(in_state(ClientState::Playing)),
        );
    }
}

/// Keep public remote replicas out of input prediction and the local HUD.
#[derive(Resource)]
pub(crate) struct LocalVitals {
    pub name: String,
    pub meters: Option<Vitals>,
}

// Changed includes new vitals. A late name can also identify an existing replica.
type VitalsUpdate = Or<(Changed<ReplicatedVitals>, Added<PlayerName>)>;

impl LocalVitals {
    /// Retain the last known state during replication gaps, especially after death.
    pub(crate) fn sync(
        mut local: ResMut<'_, Self>,
        players: Query<'_, '_, (&PlayerName, &ReplicatedVitals), VitalsUpdate>,
    ) {
        if let Some((_, replica)) =
            players.iter().find(|(name, _)| name.0 == local.name)
            && local.meters != Some(replica.0)
        {
            local.meters = Some(replica.0);
        }
    }

    /// Permit existing controls before the first vitals packet reaches a playing client.
    pub(crate) fn alive(local: Option<Res<'_, Self>>) -> bool {
        local.is_some_and(|local| local.dead().is_none())
    }

    /// Read the server's cause instead of inferring death from a display fraction.
    pub(crate) fn dead(&self) -> Option<DamageCause> {
        self.meters.and_then(|v| v.dead)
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
        let owner = session.0.world_mut().spawn(ReplicatedVitals(dead)).id();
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
            Some(DamageCause::Fall)
        );
    }
}
