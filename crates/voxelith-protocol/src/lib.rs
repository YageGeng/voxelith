//! Shared wire protocol and in-process transport for separate Bevy apps.

mod local;
mod messages;

use bevy::prelude::*;
use bevy_replicon::prelude::*;

pub use local::{
    // Session teardown closes the transport by dropping this resource.
    LocalClient,
    LocalClientPlugin,
    LocalEndpoint,
    LocalServerPlugin,
    LocalTransport,
};
pub use messages::*;

/// Version 8 adds ordered pause and view-distance controls.
pub const PROTOCOL_VERSION: u32 = 8;

/// Install after RepliconPlugins on both sides of the connection.
pub struct ProtocolPlugin;

impl Plugin for ProtocolPlugin {
    /// Register matching channels and replication rules in both apps.
    fn build(&self, app: &mut App) {
        app.add_client_message::<Hello>(Channel::Ordered)
            // Preserve the last setting when several changes arrive in one tick.
            .add_client_message::<ViewDistance>(Channel::Ordered)
            .add_client_message::<Pause>(Channel::Ordered)
            .add_client_message::<PlayerMove>(Channel::Unreliable)
            // Ordering is per message type. Mining changes share a channel,
            // and placement carries its slot independently of selection.
            .add_client_message::<InventoryRequest>(Channel::Ordered)
            .add_client_message::<MiningTarget>(Channel::Ordered)
            // Keep use and release ordered across both peers.
            .add_client_message::<HoldUse>(Channel::Ordered)
            .add_client_message::<PlaceBlock>(Channel::Ordered)
            // Resolve instant actions against authoritative terrain and inventory.
            .add_client_message::<Interact>(Channel::Ordered)
            // Survival requests and private feedback share the registration order.
            .add_client_message::<Respawn>(Channel::Ordered)
            .add_server_message::<Hurt>(Channel::Ordered)
            .add_server_message::<Welcome>(Channel::Ordered)
            // Confirm the effective radius before publishing the new subscription.
            .add_server_message::<ViewDistanceConfirmed>(Channel::Ordered)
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
            .replicate::<ItemPosition>()
            // Pits have their own lifetime, independent of moving drops.
            .replicate::<FirePit>();
    }
}
