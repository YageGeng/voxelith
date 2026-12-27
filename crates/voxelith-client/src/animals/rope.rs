//! Show the ropes between the player and the animals on the other end.
use bevy::{math::DVec3, prelude::*};
use voxelith_core::{HeldSlot, ToolKind};
use voxelith_protocol::LedBy;

use super::{Animal, AnimalModels};
use crate::{
    ClientContent, ClientInventory,
    cord::{Cords, Hold, Slack},
    vitals::LocalVitals,
};

/// The lines of all ropes. They are only drawn, so nothing of them stays behind.
#[derive(Default, Reflect, GizmoConfigGroup)]
pub(super) struct Rope;

impl Rope {
    /// A rope this long hangs straight. A longer one has slipped off a moment ago.
    const LENGTH: f32 = 11.;
    const SEGMENTS: u8 = 12;
    const COLOR: Vec3 = Vec3::new(0.42, 0.32, 0.17);
    const HOLD: Hold = Hold {
        near: Vec3::new(0.32, -0.3, -0.7),
        body: Vec3::new(0.35, 0.95, -0.3),
    };

    /// Tell how thick ropes are.
    pub(super) fn config() -> GizmoConfig {
        Cords::config(14.)
    }

    /// Hang a rope from the hand to the neck of every animal that this player leads.
    // shortcut: nobody else is visible yet, so no rope of theirs is either.
    pub(super) fn draw(
        mut gizmos: Gizmos<'_, '_, Self>,
        (player, vitals, content): (
            Res<'_, ClientInventory>,
            Res<'_, LocalVitals>,
            Res<'_, ClientContent>,
        ),
        models: Res<'_, AnimalModels>,
        cords: Cords<'_, '_>,
        animals: Query<'_, '_, (&Animal, &LedBy)>,
    ) {
        let bags = &player.inventory;
        let holds = |hand| {
            let tool = bags.held(hand);
            tool.and_then(|it| it.usable_tool(&content.0.items))
                == Some(ToolKind::Rope)
        };
        let right = holds(bags.main_hand());
        if !right && !holds(HeldSlot::Offhand) {
            return;
        }
        let hand = cords.hand(&Self::HOLD, right);
        for (animal, holder) in &animals {
            let species = models.0.get(&animal.figure.look.species);
            let Some(species) = species.filter(|_| vitals.is(&holder.0)) else {
                continue;
            };
            let pose = animal.course.shown();
            let scale = species.model.scale(animal.figure.look.grown);
            let neck = Quat::from_rotation_y(pose.yaw)
                * Vec3::new(0., species.height, -0.4)
                * scale;
            let neck = cords.relative(pose.position) + neck;
            let long = hand.distance(neck);
            if long > Self::LENGTH {
                continue;
            }
            let slack = Slack {
                segments: Self::SEGMENTS,
                sag: (Self::LENGTH - long) * 0.03,
                color: Self::COLOR,
            };
            let lit = pose.position + DVec3::Y * 0.5;
            cords.hang(&mut gizmos, [hand, neck], &slack, lit);
        }
    }
}
