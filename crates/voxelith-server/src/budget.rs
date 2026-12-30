//! How much one client may ask of the server within a tick.
use std::time::Duration;

use bevy::{ecs::system::SystemParam, prelude::*};
use bevy_replicon::prelude::*;

use crate::{
    PlayerInventory, ServerPlugin,
    reports::Reports,
    session::{Peers, Session},
};

/// The actions that a client has asked for in this tick, whatever became of them.
///
/// Each one can cost a look at the terrain or a message to everybody around, and the whole
/// world waits for that. Moves have a limit of their own, see
/// [`Allowance`](crate::movement::Allowance). Input that only counts once per tick, such as
/// the block to mine or the button that is held, needs none.
#[derive(Component, Default, PartialEq)]
pub(crate) struct Budget(u32);

impl Budget {
    /// So many actions of a client are served in one tick. That is far more than any hands
    /// can do, even if a whole second of clicks arrives at once.
    pub(crate) const ACTIONS: u32 = 64;

    /// Charge one action, and tell whether that still was within the limit.
    fn charge(&mut self) -> bool {
        self.0 = self.0.saturating_add(1);
        self.0 <= Self::ACTIONS
    }

    /// Start over for the next tick. Whoever has asked for too much learns what became of it,
    /// because the screen can show things that never happened.
    pub(crate) fn settle(
        mut clients: Query<'_, '_, (&Session, &mut Self)>,
        mut players: Query<'_, '_, &mut PlayerInventory>,
        mut reports: Reports<'_>,
    ) {
        for (&Session { player, .. }, mut budget) in &mut clients {
            let asked = budget.0;
            // Nothing is written for a client that rests.
            budget.set_if_neq(Self(0));
            if asked <= Self::ACTIONS {
                continue;
            }
            tracing::warn!("player {player} asked for {asked} actions at once");
            reports.refuse(player, "request", None, "too many in one tick");
            if let Ok(mut inventory) = players.get_mut(player) {
                inventory.queue_snapshot();
            }
        }
    }
}

/// When a hand may strike again, by the clock that stops with the world.
#[derive(Default)]
pub(crate) struct Cooldown {
    ready: Duration,
}

impl Cooldown {
    /// Blows that a client sends at its pace can still arrive a little closer together.
    const JITTER: Duration = ServerPlugin::TICK.saturating_mul(2);

    /// Tell for which moment a blow at this one counts, unless the last one is too recent.
    ///
    /// An early one counts for the end of the pause, so that it wins nothing, and whoever it
    /// hits is not still safe from the last.
    pub(crate) fn due(&self, now: Duration) -> Option<Duration> {
        let due = self.ready.max(now);
        (due <= now + Self::JITTER).then_some(due)
    }

    /// Begin the pause after a blow. An early one makes it longer.
    pub(crate) fn rest(&mut self, now: Duration, pause: Duration) {
        self.ready = self.ready.max(now) + pause;
    }
}

/// Something that the player of a client asks for.
pub(crate) struct Request<'a, T> {
    pub(crate) client: ClientId,
    pub(crate) player: Entity,
    pub(crate) message: &'a T,
}

/// The requests of one kind from everybody who is in the game, in the order of their
/// arrival.
#[derive(SystemParam)]
pub(crate) struct Requests<'w, 's, T: Message> {
    sent: MessageReader<'w, 's, FromClient<T>>,
    peers: Peers<'w, 's>,
    budgets: Query<'w, 's, &'static mut Budget>,
}

impl<T: Message> Requests<'_, '_, T> {
    /// Read whatever the budgets of the clients still allow.
    pub(crate) fn read(&mut self) -> impl Iterator<Item = Request<'_, T>> {
        let all = self.read_all();
        all.filter_map(|(granted, request)| granted.then_some(request))
    }

    /// Read also those beyond the budget, for whoever has to take note of them. Nobody may
    /// serve them.
    pub(crate) fn read_all(
        &mut self,
    ) -> impl Iterator<Item = (bool, Request<'_, T>)> {
        self.sent.read().filter_map(|sent| {
            let client = sent.client_id;
            let player = self.peers.player(client)?;
            let mut budget = self.budgets.get_mut(client.entity()?).ok()?;
            let request = Request {
                client,
                player,
                message: &sent.message,
            };
            Some((budget.charge(), request))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Blows that come a little early count for the end of the pause, so nobody gains any
    /// time over a longer while.
    #[test]
    fn early_blows_win_nothing() {
        let pause = Duration::from_millis(500);
        let early = Cooldown::JITTER;
        let start = Duration::from_secs(9);
        let mut hand = Cooldown::default();
        assert_eq!(hand.due(start), Some(start));
        hand.rest(start, pause);
        let second = start + pause;
        let sooner = second.saturating_sub(early);
        assert_eq!(hand.due(sooner), Some(second));
        let too_soon = sooner.saturating_sub(Duration::from_nanos(1));
        assert_eq!(hand.due(too_soon), None);
        hand.rest(sooner, pause);
        assert_eq!(hand.due(second), None);
        assert_eq!(hand.due(second + pause), Some(second + pause));
    }
}
