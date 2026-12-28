//! Show the ropes between the player and the animals on the other end.
use bevy::{math::DVec3, prelude::*};
use voxelith_core::{Individual, ToolKind};
use voxelith_protocol::LedBy;

use super::Animal;
use crate::{
    ClientContent, ClientInventory,
    avatar::Side,
    cord::{Cords, Slack},
    vitals::LocalVitals,
};

/// The lines of all ropes. They are only drawn, so nothing of them stays behind.
#[derive(Default, Reflect, GizmoConfigGroup)]
pub(super) struct Rope;

impl Rope {
    /// A rope this long hangs straight. A longer one has slipped off a moment ago, though the
    /// hand and the neck may lie a block farther apart than the feet that the server measures.
    const LENGTH: f32 = Individual::ROPE as f32 + 1.;
    const SEGMENTS: u8 = 12;
    const COLOR: Vec3 = Vec3::new(0.42, 0.32, 0.17);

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
        cords: Cords<'_, '_>,
        animals: Query<'_, '_, (&Animal, &LedBy)>,
    ) {
        let bags = &player.inventory;
        let coil = Side::ALL.into_iter().find_map(|side| {
            let stack = bags.held(side.slot(bags))?;
            let kind = stack.usable_tool(&content.0.items)?;
            (kind == ToolKind::Rope).then(|| cords.start(side, stack.item))?
        });
        let Some(hand) = coil else { return };
        for (animal, holder) in &animals {
            if !vitals.is(&holder.0) {
                continue;
            }
            // The rope follows the neck wherever the present clip bends it.
            let neck = animal.figure.neck();
            let Some(neck) = neck.and_then(|id| cords.joint(id)) else {
                continue;
            };
            let pose = animal.course.shown();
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
