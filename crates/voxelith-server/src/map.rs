//! Keep the maps that the clients draw, and the waypoints on them.
//!
//! A map stays open while the world is paused, so nothing here belongs to
//! [`Gameplay`](crate::Gameplay). The memory only holds what the disk does not have yet.
use bevy::{
    ecs::entity::EntityHashMap,
    prelude::*,
    tasks::{Task, futures::check_ready},
};
use bevy_replicon::prelude::*;
use voxelith_core::{
    CHUNK_SIZE, Feat, GameMode, MapRule, MapSheet, MapTile, WaypointError,
    Waypoints, WorldBorder,
};
use voxelith_protocol::{
    PlayerName, PlayerPose, SheetData, SheetRequest, Survey, SurveyReceipt,
    WaypointList, WaypointRequest,
};

use crate::{
    PlayerInventory, WorldRules,
    deeds::Record,
    save::SaveQueue,
    session::{Peers, Session},
};

/// How many requests of one kind each client has sent in this tick.
///
/// They come during a pause as well, when no [`Budget`](crate::budget::Budget) starts over.
#[derive(Default)]
pub(crate) struct Quota(EntityHashMap<u32>);

impl Quota {
    /// No client draws or clicks so often in a tick, even if a whole second arrives at once.
    const REQUESTS: u32 = 64;

    /// Count one request, and tell whether that still was within the limit.
    fn grants(&mut self, client: ClientId) -> bool {
        let Some(client) = client.entity() else {
            return false;
        };
        let asked = self.0.entry(client).or_default();
        *asked = asked.saturating_add(1);
        if *asked == Self::REQUESTS + 1 {
            tracing::warn!("client {client} asks too much of its map at once");
        }
        *asked <= Self::REQUESTS
    }
}

/// The waypoints of one player, which are saved together with the inventory.
#[derive(Component, Debug)]
pub(crate) struct Marks(pub(crate) Waypoints);

impl Marks {
    /// Carry out what the players want with their waypoints, in the order of arrival.
    pub(crate) fn edit(
        mut requests: MessageReader<'_, '_, FromClient<WaypointRequest>>,
        peers: Peers<'_, '_>,
        mut players: Query<'_, '_, (&mut Self, &mut Record, &PlayerInventory)>,
        rules: Res<'_, WorldRules>,
        mut quota: Local<'_, Quota>,
    ) {
        quota.0.clear();
        for request in requests.read() {
            let client = request.client_id;
            let Some(player) = peers.player(client) else {
                continue;
            };
            let (true, Ok((mut marks, mut record, own))) =
                (quota.grants(client), players.get_mut(player))
            else {
                continue;
            };
            // Whoever is refused gets the list as well, to see what has become of it.
            match marks.apply(&request.message, rules.border) {
                // No report would last through a pause.
                Ok(()) => {
                    if own.mode == GameMode::Survival
                        && matches!(request.message, WaypointRequest::Add(_))
                    {
                        record.accomplish(Feat::Mark);
                    }
                },
                Err(reason) => {
                    tracing::debug!("refused a waypoint of {player}: {reason}");
                },
            }
        }
    }

    /// Carry out one change, or tell why nothing happens.
    fn apply(
        &mut self,
        request: &WaypointRequest,
        border: i32,
    ) -> Result<(), WaypointError> {
        let border = WorldBorder(border);
        match request {
            WaypointRequest::Add(point) => self.0.add(point.clone(), border),
            WaypointRequest::Change(id, point) => {
                self.0.change(*id, point.clone(), border)
            },
            WaypointRequest::Remove(id) => self.0.remove(*id),
        }
    }

    /// Send the whole list on arrival and after every request.
    pub(crate) fn publish(
        sessions: Query<'_, '_, (Entity, &Session)>,
        players: Query<'_, '_, &Self, Changed<Self>>,
        mut lists: MessageWriter<'_, ToClients<WaypointList>>,
    ) {
        for (client, session) in &sessions {
            if let Ok(marks) = players.get(session.player) {
                lists.write(ToClients {
                    targets: SendTargets::Single(client.into()),
                    message: WaypointList(marks.0.clone()),
                });
            }
        }
    }
}

/// The sheets of the own map that a client waits for while workers read their files.
#[derive(Component, Default)]
pub(crate) struct Cartographer(Vec<(IVec2, Task<SheetData>)>);

impl Cartographer {
    /// So many sheets of one client can be on their way. A client that knows its place never
    /// asks for more than half of that.
    const PENDING: usize = 16;
    /// The server may have a player a little behind the place where the client is.
    const REACH: f64 = MapTile::REACH + CHUNK_SIZE as f64;

    /// Tell whether the players of this world have a map at all.
    pub(crate) fn is_allowed(rules: Res<'_, WorldRules>) -> bool {
        rules.map != MapRule::Off
    }

    /// Take over what the players have seen around themselves, and tell them when that is done.
    /// Even whoever is refused hears of it, so that no client waits for ever.
    pub(crate) fn survey(
        mut surveys: MessageReader<'_, '_, FromClient<Survey>>,
        peers: Peers<'_, '_>,
        players: Query<'_, '_, (&PlayerName, &PlayerPose)>,
        (mut queue, rules): (ResMut<'_, SaveQueue>, Res<'_, WorldRules>),
        mut receipts: MessageWriter<'_, ToClients<SurveyReceipt>>,
        mut quota: Local<'_, Quota>,
    ) {
        quota.0.clear();
        let border = WorldBorder(rules.border);
        for survey in surveys.read() {
            let Some(player) = peers.player(survey.client_id) else {
                continue;
            };
            let Survey { column, tile } = &survey.message;
            receipts.write(ToClients {
                targets: SendTargets::Single(survey.client_id),
                message: SurveyReceipt(*column),
            });
            let (true, Ok((name, pose))) =
                (quota.grants(survey.client_id), players.get(player))
            else {
                continue;
            };
            let [x, _, z] = pose.position.to_array();
            let distance = MapTile::distance_squared(*column, x, z);
            if distance > Self::REACH.powi(2)
                || !border.contains_column(*column)
            {
                tracing::debug!("{player} cannot see the column {column}");
                continue;
            }
            if let Err(err) = queue.chart(&name.0, *column, tile.clone()) {
                tracing::error!("cannot keep the map of {player}: {err}");
            }
        }
    }

    /// Let workers look for the sheets that somebody wants to see. A request that nobody works
    /// on gets its answer at once.
    pub(crate) fn look_up(
        mut requests: MessageReader<'_, '_, FromClient<SheetRequest>>,
        mut clients: Query<'_, '_, (&Session, &mut Self)>,
        players: Query<'_, '_, &PlayerName>,
        (queue, rules): (Res<'_, SaveQueue>, Res<'_, WorldRules>),
        mut sheets: MessageWriter<'_, ToClients<SheetData>>,
        mut quota: Local<'_, Quota>,
    ) {
        quota.0.clear();
        let border = WorldBorder(rules.border);
        for request in requests.read() {
            let client = request.client_id;
            let found = client.entity().map(|it| clients.get_mut(it));
            let Some(Ok((session, mut own))) = found else {
                continue;
            };
            let granted = quota.grants(client);
            let SheetRequest(pos) = request.message;
            // The answer that is on its way will do for this one as well.
            if own.0.iter().any(|(other, _)| *other == pos) {
                continue;
            }
            let player = session.player;
            let task = if !MapSheet::is_inside(pos, border) {
                Err("the sheet is outside of the world".to_owned())
            } else if !granted || own.0.len() >= Self::PENDING {
                Err("too many sheets at once".to_owned())
            } else {
                let name = players.get(player).map_err(|it| it.to_string());
                name.and_then(|name| {
                    let task = queue.sheet(&name.0, pos);
                    task.map_err(|err| err.to_string())
                })
            };
            match task {
                Ok(task) => own.0.push((pos, task)),
                Err(reason) => {
                    tracing::debug!("no map for {player}: {reason}");
                    sheets.write(ToClients {
                        targets: SendTargets::Single(client),
                        message: SheetData {
                            pos,
                            sheet: MapSheet::default(),
                            whole: false,
                        },
                    });
                },
            }
        }
    }

    /// Hand out the sheets that the workers have found, however they have ended up.
    pub(crate) fn deliver(
        mut clients: Query<'_, '_, (Entity, &mut Self)>,
        mut sheets: MessageWriter<'_, ToClients<SheetData>>,
    ) {
        for (client, mut own) in &mut clients {
            own.0.retain_mut(|(_, task)| {
                let Some(message) = check_ready(task) else {
                    return true;
                };
                sheets.write(ToClients {
                    targets: SendTargets::Single(client.into()),
                    message,
                });
                false
            });
        }
    }
}
