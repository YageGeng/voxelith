//! Shared wire protocol and in-process transport for separate Bevy apps.

mod local;
mod messages;

use bevy::prelude::*;
use bevy_replicon::prelude::*;

pub use local::{
    LocalClientPlugin, LocalEndpoint, LocalServerPlugin, LocalTransport,
};
pub use messages::*;

/// Version 6 adds harvesting, survival feedback and respawn.
pub const PROTOCOL_VERSION: u32 = 6;

/// Install after RepliconPlugins on both sides of the connection.
pub struct ProtocolPlugin;

impl Plugin for ProtocolPlugin {
    /// Register matching channels and replication rules in both apps.
    fn build(&self, app: &mut App) {
        app.add_client_message::<Hello>(Channel::Ordered)
            .add_client_message::<PlayerMove>(Channel::Unreliable)
            // Ordering is per message type. Mining changes share a channel,
            // and placement carries its slot independently of selection.
            .add_client_message::<InventoryRequest>(Channel::Ordered)
            .add_client_message::<MiningTarget>(Channel::Ordered)
            // Keep use and release ordered across both v6 peers.
            .add_client_message::<UseItem>(Channel::Ordered)
            .add_client_message::<PlaceBlock>(Channel::Ordered)
            // Register harvest requests on both peers before client input lands.
            .add_client_message::<Harvest>(Channel::Ordered)
            // Survival requests and private feedback share the v6 registration order.
            .add_client_message::<Respawn>(Channel::Ordered)
            .add_server_message::<Hurt>(Channel::Ordered)
            .add_server_message::<Welcome>(Channel::Ordered)
            .add_server_message::<InventorySnapshot>(Channel::Ordered)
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
            .replicate::<PlayerPose>()
            .replicate::<ReplicatedVitals>()
            // Both peers must register the same public drop components.
            .replicate::<DroppedItem>()
            .replicate::<ItemPosition>();
    }
}
