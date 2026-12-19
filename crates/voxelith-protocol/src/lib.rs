//! Shared wire protocol and in-process transport for separate Bevy apps.

mod local;
mod messages;

use bevy::prelude::*;
use bevy_replicon::prelude::*;

pub use local::{
    LocalClientPlugin, LocalEndpoint, LocalServerPlugin, LocalTransport,
};
pub use messages::*;

/// Version 4 adds per-chunk environmental deltas.
pub const PROTOCOL_VERSION: u32 = 4;

/// Install after RepliconPlugins on both sides of the connection.
pub struct ProtocolPlugin;

impl Plugin for ProtocolPlugin {
    /// Register matching channels and replication rules in both apps.
    fn build(&self, app: &mut App) {
        app.add_client_message::<Hello>(Channel::Ordered)
            .add_client_message::<PlayerMove>(Channel::Unreliable)
            .add_client_message::<EditBlock>(Channel::Ordered)
            .add_server_message::<Welcome>(Channel::Ordered)
            .add_server_message::<Rejected>(Channel::Ordered)
            // A rejection must leave before disconnect, even between replication ticks.
            .make_message_independent::<Rejected>()
            .add_server_message::<TimeSync>(Channel::Ordered)
            // Replicon batches by registration order before the local FIFO drains.
            .add_server_message::<ColumnClimate>(Channel::Ordered)
            .add_server_message::<ChunkData>(Channel::Ordered)
            .add_server_message::<ChunkUnload>(Channel::Ordered)
            .add_server_message::<BlockBatch>(Channel::Ordered)
            .add_server_message::<BlockChanged>(Channel::Ordered)
            .add_server_message::<Correction>(Channel::Ordered)
            .replicate::<PlayerName>()
            .replicate::<PlayerPose>();
    }
}
