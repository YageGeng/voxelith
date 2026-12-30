//! Show the traders at their places, on the same skeleton as the traveller.
use std::{f32::consts::FRAC_PI_2, time::Duration};

use bevy::{
    math::DVec3, platform::collections::HashSet, prelude::*,
    time::common_conditions::on_timer,
};
use voxelith_core::{BlockId, BlockPos, Face, Furniture, Span, Stall};
use voxelith_protocol::PlayerPose;

use super::{Avatar, AvatarSet, AvatarSkin, HandInput, pose::AvatarInput};
use crate::{
    ClientClock, ClientContent, ClientSet, ClientState, Motion, Paused,
    chunks::ClientChunks,
};

pub(crate) struct KeeperPlugin;

/// Somebody who stands in the place of a block and never leaves it.
#[derive(Component, Debug, PartialEq, Eq, Hash, Clone)]
struct Keeper {
    foot: BlockPos,
    /// How many quarters the place is turned from the north.
    turn: u8,
    /// The code of the profession. Another week brings another traveller to a camp.
    trader: String,
}

impl Plugin for KeeperPlugin {
    /// Look around for traders now and then, but turn their heads in every frame.
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            (
                Keeper::gather
                    .run_if(on_timer(Self::PAUSE))
                    .run_if(in_state(ClientState::Playing)),
                Keeper::watch.run_if(not(Paused::is_paused)),
            )
                .chain()
                .before(AvatarSet)
                .in_set(ClientSet::Present)
                .run_if(resource_exists::<AvatarSkin>),
        );
    }
}

impl KeeperPlugin {
    const PAUSE: Duration = Duration::from_millis(500);
}

impl Keeper {
    /// How far away a figure can be seen, in blocks.
    const REACH: IVec3 = IVec3::new(72, 40, 72);
    /// Whoever comes this near is looked at.
    const NOTICE: f64 = 7.;
    /// The share of the way to the new sight that is left after a second.
    const EASE: f32 = 0.02;

    /// Let a figure stand in every place of a trader around, and in no other.
    fn gather(
        mut commands: Commands<'_, '_>,
        (content, chunks, clock): (
            Res<'_, ClientContent>,
            Res<'_, ClientChunks>,
            Res<'_, ClientClock>,
        ),
        (skin, motion): (Res<'_, AvatarSkin>, Res<'_, Motion>),
        (mut meshes, mut parts): (
            ResMut<'_, Assets<Mesh>>,
            Local<'_, Vec<Handle<Mesh>>>,
        ),
        known: Query<'_, '_, (Entity, &Self)>,
    ) {
        let content = &content.0;
        if content.traders.iter().next().is_none() {
            return;
        }
        let hours = clock.now().total_hours;
        // The lower half has the feet in it.
        let is_foot = |id: BlockId| {
            content.blocks.def(id).is_some_and(|def| {
                def.furniture() == Some(Furniture::Trader)
                    && def.partner().is_some_and(|it| it.side == Face::Up)
            })
        };
        let here = BlockPos::from(motion.pose.position);
        let mut wanted: HashSet<Self> = Span::around(here, Self::REACH)
            .find(|pos| chunks.snapshot(pos), is_foot)
            .into_iter()
            .filter_map(|(foot, block)| {
                let stall = Stall::at(foot, block, hours, content)?;
                let turn = content.blocks.def(block)?.facing()? as u8;
                let trader = stall.trader.code.clone();
                Some(Self { foot, turn, trader })
            })
            .collect();
        for (entity, keeper) in &known {
            if !wanted.remove(keeper) {
                commands.entity(entity).despawn();
            }
        }
        for keeper in wanted {
            let trader =
                content.traders.iter().find(|it| it.code == keeper.trader);
            let Some(look) = skin.traders.get(&keeper.trader) else {
                continue;
            };
            let holds = trader.and_then(|trader| trader.holds);
            let hand = HandInput::builder().item(holds.map(Into::into)).build();
            let feet = keeper.foot.0.as_dvec3() + DVec3::new(0.5, 0., 0.5);
            let input = AvatarInput::builder()
                .position(feet)
                .yaw(keeper.rest())
                .grounded(true)
                .hands([hand, HandInput::default()])
                .build();
            let traveler = &skin.wardrobe.traveler;
            // All traders share the meshes of their parts. The skin is dressed once for the
            // whole run, so they never go stale.
            if parts.is_empty() {
                *parts = traveler.upload(&mut meshes);
            }
            let mut root = commands.spawn((keeper, Visibility::Inherited));
            Avatar::assemble(&mut root, traveler, (&parts, look), input);
        }
    }

    /// Tell which way this one looks while nobody is near.
    fn rest(&self) -> f32 {
        -f32::from(self.turn) * FRAC_PI_2
    }

    /// Look at the player who has come near, and straight ahead otherwise.
    fn watch(
        motion: Res<'_, Motion>,
        time: Res<'_, Time>,
        mut keepers: Query<'_, '_, (&Self, &mut AvatarInput)>,
    ) {
        let eye = motion.pose.eye();
        let left = Self::EASE.powf(time.delta_secs());
        for (keeper, mut input) in &mut keepers {
            let way =
                eye - (input.position + DVec3::Y * PlayerPose::EYE_HEIGHT);
            let (yaw, pitch) = if way.length() < Self::NOTICE {
                let level = way.x.hypot(way.z);
                ((-way.x).atan2(-way.z) as f32, way.y.atan2(level) as f32)
            } else {
                (keeper.rest(), 0.)
            };
            // The short way around.
            let turn = voxelith_core::wrap_angle(yaw - input.yaw);
            let nod = pitch - input.pitch;
            // Whoever has come to rest changes nothing.
            if turn.abs() + nod.abs() > 1e-4 {
                input.yaw += turn * (1. - left);
                input.pitch += nod * (1. - left);
            }
        }
    }
}
