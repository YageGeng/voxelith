//! Shared wire protocol and in-process transport for separate Bevy apps.

mod animals;
mod local;
mod map;
mod player;
mod power;
mod session;
mod terrain;
mod trade;

use bevy::prelude::*;
use bevy_replicon::prelude::*;

pub use animals::*;
pub use local::{
    Backlog,
    // Session teardown closes the transport by dropping this resource.
    LocalClient,
    LocalClientPlugin,
    LocalEndpoint,
    LocalServerPlugin,
    LocalTransport,
};
pub use map::*;
pub use player::*;
pub use power::*;
pub use session::*;
pub use terrain::*;
pub use trade::*;

/// Version 47 shows water wheels with their water, and what pumps and presses are missing.
pub const PROTOCOL_VERSION: u32 = 48;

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
            .add_client_message::<Craft>(Channel::Ordered)
            .add_client_message::<WriteSign>(Channel::Ordered)
            .add_client_message::<TradeRequest>(Channel::Ordered)
            .add_client_message::<Stab>(Channel::Ordered)
            .add_client_message::<SetDown>(Channel::Ordered)
            .add_client_message::<Pat>(Channel::Ordered)
            // A line that is thrown and pulled in within one tick must not stay out.
            .add_client_message::<LineRequest>(Channel::Ordered)
            // A newer picture of a column must not lose against an older one.
            .add_client_message::<Survey>(Channel::Ordered)
            .add_client_message::<SheetRequest>(Channel::Ordered)
            .add_client_message::<WaypointRequest>(Channel::Ordered)
            // Survival requests and private feedback share the registration order.
            .add_client_message::<Respawn>(Channel::Ordered)
            .add_client_message::<Rise>(Channel::Ordered)
            .add_server_message::<BedNotice>(Channel::Ordered)
            .add_server_message::<WorkStopped>(Channel::Ordered)
            .add_server_message::<FellingTime>(Channel::Ordered)
            .add_server_message::<LineLanded>(Channel::Ordered)
            .add_server_message::<Hurt>(Channel::Ordered)
            .add_server_message::<BodyWarmth>(Channel::Ordered)
            .add_server_message::<Progress>(Channel::Ordered)
            .add_server_message::<StallView>(Channel::Ordered)
            .add_server_message::<VillageHint>(Channel::Ordered)
            .add_server_message::<LandTaken>(Channel::Ordered)
            .add_server_message::<Welcome>(Channel::Ordered)
            // Confirm the effective radius before publishing the new subscription.
            .add_server_message::<ViewDistanceConfirmed>(Channel::Ordered)
            // Reconciliation applies each snapshot in delivery order, even for the same ack.
            .add_server_message::<InventorySnapshot>(Channel::Ordered)
            .add_server_message::<Rejected>(Channel::Ordered)
            // A rejection must leave before disconnect, even between replication ticks.
            .make_message_independent::<Rejected>()
            .add_server_message::<TimeSync>(Channel::Ordered)
            .add_server_message::<TerrainEvent>(Channel::Ordered)
            .add_server_message::<Correction>(Channel::Ordered)
            .add_server_message::<SheetData>(Channel::Ordered)
            .add_server_message::<SurveyReceipt>(Channel::Ordered)
            .add_server_message::<WaypointList>(Channel::Ordered)
            .add_server_message::<ReadingList>(Channel::Ordered)
            .add_server_message::<ProspectNews>(Channel::Ordered)
            // Somebody has to mend that, so nobody may miss it.
            .add_server_message::<ShaftBreak>(Channel::Ordered)
            // A sound that comes too late is worth nothing.
            .add_server_message::<AnimalCall>(Channel::Unreliable)
            .add_server_message::<WorldNoise>(Channel::Unreliable)
            .replicate::<PlayerName>()
            .replicate::<PlayerPose>()
            .replicate::<ReplicatedVitals>()
            .replicate::<Carrying>()
            .replicate::<AnimalLook>()
            .replicate::<AnimalPose>()
            .replicate::<AnimalAct>()
            .replicate::<AnimalCare>()
            .replicate::<AnimalTraits>()
            .replicate::<Angler>()
            .replicate::<FishLook>()
            .replicate::<FishCourse>()
            .replicate::<LedBy>()
            // Both peers must register the same public drop components.
            .replicate::<DroppedItem>()
            .replicate::<ItemPosition>()
            .replicate::<ItemHeading>()
            // Pits have their own lifetime, independent of moving drops.
            .replicate::<FirePit>()
            .replicate::<ShaftParts>()
            .replicate::<Runnel>()
            .replicate::<ShaftPace>();
    }
}
