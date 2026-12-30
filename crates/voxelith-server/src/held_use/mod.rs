//! Server-timed holds bind each bite, ignition, throw, batch of work or stretch with a pan to
//! the original hand and target.
mod animals;
mod hands;
mod stations;

use std::time::Duration;

use bevy::{
    ecs::{
        entity::EntityHashMap,
        schedule::ScheduleConfigs,
        system::{ScheduleSystem, SystemParam},
    },
    prelude::*,
};
use bevy_replicon::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::{Content, HeldSlot, Inventory, UseAction};
use voxelith_protocol::{Carrying, Hold, HoldUse, PlayerPose, WorkStopped};

use crate::{
    ChunkMap, PlayerInventory, PlayerVitals, edits::Reach, movement::Gait,
    session::Peers, world::Registry,
};

/// All actions bind the same hand and timer, even while the other hand changes.
#[derive(Component, TypedBuilder)]
pub(crate) struct HeldUse {
    slot: HeldSlot,
    pub(crate) action: UseAction,
    /// The number that the client gave to this press, for the news of its end alone.
    press: u32,
    #[builder(default)]
    elapsed: Duration,
    /// The button is up, which is when a bow shoots.
    #[builder(default)]
    released: bool,
    /// The animal that a hand works on. Another one takes the whole time again.
    #[builder(default)]
    animal: Option<Entity>,
    /// Whether the feet have moved since, even if they are back by now. Nobody washes a pan
    /// on the way.
    #[builder(default)]
    moved: bool,
}

/// What a player did to held actions since the last tick.
#[derive(Default)]
pub(crate) struct Presses {
    /// Every start and end in order. The starts have lost their numbers, which decide nothing.
    uses: Vec<HoldUse>,
    /// The number of the last start.
    press: u32,
}

impl Presses {
    /// Add what a client asks for.
    fn push(&mut self, mut message: HoldUse) {
        if let HoldUse::Start(hold) = &mut message {
            self.press = std::mem::take(&mut hold.press);
        }
        self.uses.push(message);
    }

    /// Tell whether the first thing that happened to a drawn bow was that the button went up.
    /// A string that first got another hand or target is only relaxed.
    fn let_go(&self, bow: &HeldUse) -> bool {
        let draw = HoldUse::Start(Hold {
            slot: bow.slot,
            target: None,
            press: 0,
        });
        self.uses.iter().find(|&&it| it != draw) == Some(&HoldUse::Release)
    }
}

/// A player with a hold, together with everything that it can change about them.
type Handler<'a> = (
    Entity,
    &'a PlayerPose,
    &'a mut HeldUse,
    &'a mut PlayerInventory,
    &'a mut PlayerVitals,
    &'a Gait,
);

/// Ends what players hold, for whatever reason.
#[derive(SystemParam)]
pub(crate) struct Endings<'w, 's> {
    commands: Commands<'w, 's>,
    peers: Peers<'w, 's>,
    stops: MessageWriter<'w, ToClients<WorkStopped>>,
}

impl Endings<'_, '_> {
    /// Take the hold away. The client sees by itself that it is over.
    pub(crate) fn end(&mut self, player: Entity) {
        self.commands.entity(player).remove::<HeldUse>();
    }

    /// Take the hold away and tell the client, which cannot always foresee it.
    pub(crate) fn stop(
        &mut self,
        player: Entity,
        hold: &HeldUse,
        crowded: bool,
    ) {
        self.end(player);
        if let Some(client) = self.peers.client(player) {
            self.stops.write(ToClients {
                targets: SendTargets::Single(client),
                message: WorkStopped {
                    press: hold.press,
                    crowded,
                },
            });
        }
    }
}

/// How far a held action has got after another tick.
#[derive(PartialEq, Eq)]
enum Progress {
    /// It needs more time.
    Waiting,
    Done,
    /// The hand or the target does not allow it any more.
    Broken,
}

impl PlayerInventory {
    /// Capture the original stack and pre-drain hunger before inventory input.
    fn prepare_hold(
        &self,
        hold: Hold,
        state: &PlayerVitals,
        (content, chunks): (&Content, &ChunkMap),
        carries: bool,
    ) -> Option<HeldUse> {
        let Hold {
            slot,
            target,
            press,
        } = hold;
        // Selection travels separately and applies later this tick. All actions
        // must pass still_held against that selection before gaining any time.
        Reach::free_hand(state, carries).ok()?;
        let stack =
            self.inventory.held(slot).filter(|stack| stack.count > 0)?;
        let action = match target {
            // Only the next ticks tell whether water or an animal is in sight.
            None => {
                let hungry = state.vitals.can_eat(self.mode);
                let action = UseAction::bare(stack, hungry, content)?;
                // Nobody draws an empty string.
                self.inventory
                    .feeds(action, &content.items)
                    .then_some(action)?
            },
            Some(pos) => {
                let block = content.blocks.target(chunks.cell(pos)?);
                let other = self.inventory.other_hand(slot);
                let other = self.inventory.held(other);
                UseAction::at(pos, block, (stack, other), content)?
            },
        };
        let hold = HeldUse::builder().slot(slot).action(action);
        Some(hold.press(press).build())
    }
}

impl HeldUse {
    /// Install all timed actions in the order of one tick.
    pub(crate) fn resolve() -> ScheduleConfigs<ScheduleSystem> {
        (
            Self::eat,
            Self::ignite,
            Self::throw,
            Self::process,
            Self::pour,
            Self::mend,
            Self::shoot,
            Self::handle,
            Self::pan,
        )
            .chain()
    }

    /// Let another tick of the action pass, if the hand still holds what it began with and
    /// everything else allows it. Every timed action goes through here.
    fn progress(
        &mut self,
        inventory: &Inventory,
        allowed: bool,
        time: &Time<Fixed>,
    ) -> Progress {
        if !allowed || !self.still_held(inventory) {
            return Progress::Broken;
        }
        // Exact fixed steps complete an action without a floating-point tolerance.
        self.elapsed += time.delta();
        if self.elapsed < self.action.duration() {
            Progress::Waiting
        } else {
            Progress::Done
        }
    }

    /// Take note of a step.
    pub(crate) fn step(&mut self) {
        self.moved = true;
    }

    /// Let go of everything before a pause. No release would reach anybody in there.
    pub(crate) fn rest(
        mut endings: Endings<'_, '_>,
        holds: Query<'_, '_, Entity, With<Self>>,
    ) {
        for player in &holds {
            endings.end(player);
        }
    }

    /// Start over with the next bite, batch or stretch while the button is still down.
    fn go_on(&mut self) {
        self.elapsed = Duration::ZERO;
    }

    /// Resolve the last use or release before this tick's passive satiety drain.
    pub(crate) fn receive(
        mut commands: Commands<'_, '_>,
        (registry, chunks): (Res<'_, Registry>, Res<'_, ChunkMap>),
        peers: Peers<'_, '_>,
        mut players: Query<
            '_,
            '_,
            (
                &PlayerInventory,
                &PlayerVitals,
                Option<&mut Self>,
                Has<Carrying>,
            ),
        >,
        mut requests: MessageReader<'_, '_, FromClient<HoldUse>>,
        mut latest: Local<'_, EntityHashMap<Presses>>,
    ) {
        for request in requests.read() {
            if let Some(player) = peers.player(request.client_id) {
                let presses = latest.entry(player).or_default();
                presses.push(request.message);
            }
        }
        // A press right after a shot has to wait until the arrow is gone.
        let mut waiting = Vec::new();
        for (id, presses) in latest.drain() {
            let Presses { uses, press } = &presses;
            // A release or retarget followed by a new press in one tick still breaks continuity.
            let interrupted = uses.iter().any(|it| Some(it) != uses.first());
            let input = match uses.last() {
                Some(&HoldUse::Start(hold)) => Some(Hold {
                    press: *press,
                    ..hold
                }),
                _ => None,
            };
            let Ok((player, state, mut current, carries)) = players.get_mut(id)
            else {
                continue;
            };
            // Letting go of a bow is what shoots. Any other change only relaxes the string.
            if let Some(old) = &mut current
                && matches!(old.action, UseAction::Draw(_))
                && presses.let_go(old)
            {
                old.released = true;
                if let Some(hold) = input {
                    let mut next = Presses::default();
                    next.push(HoldUse::Start(hold));
                    waiting.push((id, next));
                }
                continue;
            }
            let start = input.and_then(|hold| {
                let world = (&*registry.0, &*chunks);
                player.prepare_hold(hold, state, world, carries)
            });
            match (start, current) {
                // Retransmissions preserve time only for the same hand, stack and target.
                (Some(start), Some(mut old))
                    if !interrupted
                        && old.slot == start.slot
                        && old.action == start.action =>
                {
                    old.press = start.press;
                },
                (Some(start), _) => {
                    commands.entity(id).insert(start);
                },
                (None, Some(_)) => {
                    commands.entity(id).remove::<Self>();
                },
                (None, None) => {},
            }
        }
        latest.extend(waiting);
    }

    /// Authorize the original hand after inventory input and on every subsequent tick.
    pub(crate) fn still_held(&self, inventory: &Inventory) -> bool {
        // Share the comparison with prediction, including intermediate inventory transitions.
        inventory.still_holds(self.slot, self.action)
    }
}

#[cfg(test)]
mod tests {

    use voxelith_core::{GameMode, ItemStack, Vitals};

    use super::*;
    use crate::session::Session;

    /// Run receive alone so an erroneous insertion cannot be hidden by tick.
    #[test]
    fn non_food_never_starts_eating() {
        let content = crate::tests::Harness::pack();
        let mut inventory = Inventory::default();
        let stick = content.items.id("base:stick").unwrap();
        inventory.hotbar[0] = ItemStack::fresh(stick, 1, &content);
        let mut app = App::new();
        app.insert_resource(Registry(content))
            .insert_resource(ChunkMap(Default::default()))
            .add_message::<FromClient<HoldUse>>()
            .add_systems(Update, HeldUse::receive);
        let player = app
            .world_mut()
            .spawn((
                PlayerInventory::builder()
                    .inventory(inventory)
                    .mode(GameMode::Survival)
                    .build(),
                PlayerVitals::from(Vitals::fresh().respawned()),
            ))
            .id();
        let client = app
            .world_mut()
            .spawn(Session {
                player,
                allowance: default(),
            })
            .id();
        app.world_mut().write_message(FromClient {
            client_id: ClientId::Client(client),
            message: HoldUse::Start(Hold {
                // Keep this request on the selected hand to isolate the food check.
                slot: HeldSlot::Hotbar(0),
                target: None,
                press: 1,
            }),
        });
        app.update();
        assert!(app.world().get::<HeldUse>(player).is_none());
    }
}
