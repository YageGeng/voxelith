//! The animal in the arms of the local player, who can do nothing else with them.
use bevy::prelude::*;
use voxelith_core::BlockPos;
use voxelith_protocol::{Carrying, PlayerName};

use super::{AnimalModels, Clip, Figure, Joints, Playback};
use crate::{
    ClientLight, Motion, WorldCamera,
    avatar::{Avatar, LocalAvatar},
    view::Perspective,
    vitals::LocalVitals,
};

/// What the server says that the local player carries.
#[derive(Resource, Default, PartialEq)]
pub(crate) struct Arms(pub(crate) Option<Carrying>);

impl Arms {
    /// Follow the own replica. A gap in replication changes nothing.
    pub(crate) fn sync(
        mut arms: ResMut<'_, Self>,
        local: Res<'_, LocalVitals>,
        players: Query<'_, '_, (&PlayerName, Option<&Carrying>)>,
    ) {
        if let Some(carrying) = local.own(players)
            && arms.0.as_ref() != carrying
        {
            tracing::debug!("carrying {carrying:?} now");
            arms.0 = carrying.cloned();
        }
    }
}

/// The root of the carried animal, below the camera or below the traveller.
#[derive(Component)]
pub(super) struct Burden {
    figure: Figure,
    playback: Playback,
    first_person: bool,
}

/// The one body that the local player has, without looking at any replica.
type Holder<'w, 's> = Single<'w, 's, Entity, With<LocalAvatar>>;

impl Burden {
    /// Lay the animal across both arms, with its head to the left.
    fn place(first_person: bool, scale: f32) -> Transform {
        let at = if first_person {
            Vec3::new(0., -0.62, -1.15)
        } else {
            Vec3::new(0., 0.95, -0.42)
        };
        Transform::from_translation(at)
            .with_rotation(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2))
            .with_scale(Vec3::splat(scale))
    }

    /// Attach the animal wherever the view shows it, and take it away afterwards.
    pub(super) fn sync(
        mut commands: Commands<'_, '_>,
        (arms, models): (Res<'_, Arms>, Res<'_, AnimalModels>),
        (view, vitals): (Res<'_, Perspective>, Res<'_, LocalVitals>),
        camera: Single<'_, '_, Entity, With<WorldCamera>>,
        holder: Holder<'_, '_>,
        burdens: Query<'_, '_, (Entity, &Self)>,
    ) {
        let first_person = *view == Perspective::First;
        let look = arms
            .0
            .as_ref()
            .filter(|_| vitals.dead().is_none())
            .map(|carrying| &carrying.look);
        for (entity, burden) in &burdens {
            if Some(&burden.figure.look) == look
                && burden.first_person == first_person
            {
                return;
            }
            commands.entity(entity).despawn();
        }
        let Some(look) = look else { return };
        let Some(species) = models.0.get(&look.species) else {
            if arms.is_changed() {
                tracing::error!(
                    "cannot show a carried animal without a model: {}",
                    look.species
                );
            }
            return;
        };
        let parent = if first_person { *camera } else { *holder };
        let root = commands
            .spawn((
                ChildOf(parent),
                Self::place(first_person, species.model.scale(look.grown)),
                Visibility::Inherited,
            ))
            .id();
        let figure =
            Figure::spawn(&mut commands, species, root, look, first_person);
        commands.entity(root).insert(Self {
            figure,
            playback: Playback {
                clip: Clip::Held,
                ..default()
            },
            first_person,
        });
    }

    /// Let it struggle in the light around the chest.
    pub(super) fn animate(
        time: Res<'_, Time>,
        (light, motion): (Res<'_, ClientLight>, Res<'_, Motion>),
        mut burdens: Query<'_, '_, &mut Self>,
        mut joints: Joints<'_, '_>,
    ) {
        for mut burden in &mut burdens {
            let Self {
                figure, playback, ..
            } = &mut *burden;
            let model = &figure.species.model;
            let share =
                playback.advance(model, Clip::Held, time.delta_secs(), 0.);
            let level = light.sample(BlockPos::from(Avatar::chest(
                motion.pose.position,
                motion.pose.posture,
            )));
            figure.show(playback, share, level, &mut joints);
        }
    }
}
