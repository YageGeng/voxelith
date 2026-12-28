//! Let the player hear where bees live.
use std::time::Duration;

use bevy::{math::DVec3, prelude::*, time::common_conditions::on_timer};
use voxelith_core::{BlockPos, Vicinity};

use crate::{
    ClientContent, ClientSet, ClientState, Paused, chunks::ClientChunks,
    player::Motion,
};

pub(crate) struct BeesPlugin;

/// The hum of a calm colony, which every client hears by itself in the blocks around.
#[derive(Message)]
pub(crate) struct Hum(pub(crate) DVec3);

impl Plugin for BeesPlugin {
    /// Listen as often as a hum lasts.
    fn build(&self, app: &mut App) {
        app.add_message::<Hum>().add_systems(
            Update,
            Self::listen
                .in_set(ClientSet::Present)
                .run_if(in_state(ClientState::Playing))
                .run_if(not(Paused::is_paused))
                .run_if(on_timer(Self::PAUSE)),
        );
    }
}

impl BeesPlugin {
    const PAUSE: Duration = Duration::from_millis(2600);
    /// How far the ear looks for bees. The hum itself is hardly louder at the edge.
    const REACH: IVec3 = IVec3::new(16, 10, 16);

    /// Let the nearest colony be heard, which needs no word from the server.
    fn listen(
        content: Res<'_, ClientContent>,
        chunks: Res<'_, ClientChunks>,
        motion: Res<'_, Motion>,
        mut hums: MessageWriter<'_, Hum>,
    ) {
        let Some(bees) = &content.0.bees else { return };
        let ear = BlockPos::from(motion.pose.position);
        let around = Vicinity {
            center: ear,
            reach: Self::REACH,
        };
        let near = around
            .find(|pos| chunks.snapshot(pos), |id| bees.is_colony(id))
            .into_iter()
            .min_by_key(|(at, _)| at.0.distance_squared(ear.0));
        if let Some((at, _)) = near {
            hums.write(Hum(at.0.as_dvec3() + DVec3::splat(0.5)));
        }
    }
}
