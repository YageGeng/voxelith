//! Work at a block: light it, pour into it, or feed and hammer what is on it.
use std::time::Duration;

use bevy::{math::DVec3, prelude::*};
use voxelith_core::UseAction;
use voxelith_protocol::{Noise, PlayerPose};

use super::{Endings, HeldUse, Progress};
use crate::reports::Why;
use crate::{Edits, PlayerInventory, wildlife::Voices};

impl HeldUse {
    /// The hammer comes down on a repair once in this time.
    const BLOWS: Duration = Duration::from_millis(500);

    /// Validate the live pit or kiln every tick and charge only whoever lights it.
    pub(crate) fn ignite(
        mut endings: Endings<'_, '_>,
        time: Res<'_, Time<Fixed>>,
        mut edits: Edits<'_, '_>,
        mut players: Query<'_, '_, (Entity, &mut Self, &mut PlayerInventory)>,
    ) {
        for (id, mut action, mut player) in &mut players {
            let UseAction::Ignite { pos, drill } = action.action else {
                continue;
            };
            let allowed = edits.can_ignite(id, pos, &drill);
            match action.progress(&player.inventory, allowed, &time) {
                Progress::Waiting => continue,
                Progress::Done => {
                    // As with mining, creative tools never pay for a successful use.
                    if edits.light(id, pos) {
                        player.wear(action.slot, edits.content());
                    }
                },
                Progress::Broken => {
                    let barred = edits.reach().target(id, pos).err();
                    if let Some(reason) = barred {
                        edits.reports.refuse(id, "light", Some(pos), reason);
                    }
                },
            }
            endings.end(id);
        }
    }

    /// Check the station and the hand every tick, and hand over one batch after the other
    /// for as long as the material lasts.
    pub(crate) fn process(
        mut endings: Endings<'_, '_>,
        time: Res<'_, Time<Fixed>>,
        mut edits: Edits<'_, '_>,
        mut players: Query<
            '_,
            '_,
            (Entity, &PlayerPose, &mut Self, &mut PlayerInventory),
        >,
        mut voices: Voices<'_, '_>,
    ) {
        for (id, pose, mut action, mut player) in &mut players {
            let UseAction::Process {
                pos,
                process: begun,
                ..
            } = action.action
            else {
                continue;
            };
            let slot = action.slot;
            // A station that has changed does something else, so it needs a new press.
            let ready = |edits: &Edits<'_, '_>, player: &PlayerInventory| {
                let process = edits.batch(id, pos, slot, player)?;
                (process.id == begun)
                    .then_some(())
                    .ok_or(Why::Rule("the station has changed"))
            };
            let obstacle = ready(&edits, &player).err();
            if let Some(reason) = obstacle {
                edits.reports.refuse(id, "process", Some(pos), reason);
            }
            let allowed = obstacle.is_none();
            match action.progress(&player.inventory, allowed, &time) {
                Progress::Waiting => continue,
                Progress::Done => {
                    let noise = edits.process(id, pose, pos, slot, &mut player);
                    if let Some(noise) = noise {
                        let middle = pos.0.as_dvec3() + DVec3::splat(0.5);
                        voices.noise(noise, middle);
                    }
                    // The hand goes on by itself for as long as the material lasts.
                    if action.still_held(&player.inventory)
                        && ready(&edits, &player).is_ok()
                    {
                        action.go_on();
                        continue;
                    }
                },
                Progress::Broken => {},
            }
            // The client cannot always tell, such as when new material arrives just after
            // the last batch, and would go on until the button is up.
            endings.stop(id, &action, obstacle == Some(Why::Crowded));
        }
    }

    /// Check the crucible and the mould every tick, and move the metal at the very end. Whoever
    /// stops before that has poured nothing.
    pub(crate) fn pour(
        mut endings: Endings<'_, '_>,
        time: Res<'_, Time<Fixed>>,
        (mut edits, mut voices): (Edits<'_, '_>, Voices<'_, '_>),
        mut players: Query<'_, '_, (Entity, &mut Self, &mut PlayerInventory)>,
    ) {
        for (id, mut action, mut player) in &mut players {
            let UseAction::Pour { pos, .. } = action.action else {
                continue;
            };
            let slot = action.slot;
            let ready = edits.can_cast(id, pos, slot, &player);
            if let Err(reason) = ready {
                edits.reports.refuse(id, "pour", Some(pos), reason);
            }
            match action.progress(&player.inventory, ready.is_ok(), &time) {
                Progress::Waiting => {
                    // Everybody nearby hears the stream from its beginning.
                    if action.elapsed == time.delta() {
                        let middle = pos.0.as_dvec3() + DVec3::splat(0.5);
                        voices.noise(Noise::Pouring, middle);
                    }
                    continue;
                },
                Progress::Done => edits.cast_metal(id, pos, slot, &mut player),
                Progress::Broken => {},
            }
            endings.stop(id, &action, false);
        }
    }

    /// Hammer on a worn tool or on armor, which is as good as it gets at the very end. Whoever
    /// stops before that has spent nothing.
    pub(crate) fn mend(
        mut endings: Endings<'_, '_>,
        time: Res<'_, Time<Fixed>>,
        (mut edits, mut voices): (Edits<'_, '_>, Voices<'_, '_>),
        mut players: Query<'_, '_, (Entity, &mut Self, &mut PlayerInventory)>,
    ) {
        for (id, mut action, mut player) in &mut players {
            let UseAction::Mend { pos, .. } = action.action else {
                continue;
            };
            let main = player.inventory.main_hand() == action.slot;
            let ready = edits.can_mend(id, pos, &player).map(|_| ());
            let ready = ready
                .and(main.then_some(()).ok_or(Why::Rule("the other hand")));
            if let Err(reason) = ready {
                edits.reports.refuse(id, "mend", Some(pos), reason);
            }
            let before = action.elapsed;
            let progress =
                action.progress(&player.inventory, ready.is_ok(), &time);
            // One blow after the other, the first of them at once.
            let blow = |at: Duration| {
                at.as_nanos().div_ceil(HeldUse::BLOWS.as_nanos())
            };
            if progress != Progress::Broken
                && blow(before) != blow(action.elapsed)
            {
                let middle = pos.0.as_dvec3() + DVec3::splat(0.5);
                voices.noise(Noise::Hammer, middle);
            }
            match progress {
                Progress::Waiting => continue,
                Progress::Done => edits.mend(id, pos, &mut player),
                Progress::Broken => {},
            }
            endings.stop(id, &action, false);
        }
    }
}
