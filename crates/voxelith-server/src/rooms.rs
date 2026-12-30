//! The closed spaces around containers and players, as the server knows them.
use std::sync::Arc;

use bevy::{ecs::system::SystemParam, math::DVec3, prelude::*};
use voxelith_core::{
    BlockDef, BlockPos, BlockRegistry, ColumnPos, Exposure, Room, Rooms, Space,
    Span, Survey,
};
use voxelith_protocol::PlayerPose;

use crate::{
    ChunkMap, PlayerInventory, fire::Fires, weather::Weather, world::Registry,
};

/// Answers about spaces, which last until the terrain around them changes.
///
/// Whoever changes resident terrain has to report it here, see [`Rooms::edit`].
#[derive(Resource, Default, Deref, DerefMut)]
pub(crate) struct ServerRooms(Rooms);

impl ServerRooms {
    /// Describe the space around a cell of the resident terrain.
    pub(crate) fn around(
        &mut self,
        pos: BlockPos,
        chunks: &ChunkMap,
        blocks: &BlockRegistry,
    ) -> Arc<Survey> {
        let layer = |at| Some(&chunks.0.get(&at)?.cells);
        self.0.survey(pos, blocks, layer)
    }

    /// Look for a cellar around a container and note down what it does to the food there.
    ///
    /// While part of the space is not loaded, the last note stays valid.
    pub(crate) fn note_cellar(
        &mut self,
        pos: BlockPos,
        chunks: &mut ChunkMap,
        blocks: &BlockRegistry,
    ) -> Option<f32> {
        let survey = self.around(pos, chunks, blocks);
        let chunk = chunks.0.get_mut(&pos.chunk())?;
        let known = chunk.cellars.get(&pos.local()).copied();
        if survey.space == Space::Unknown {
            return known;
        }
        let cellar = survey.space.cellar();
        if cellar != known {
            tracing::debug!(
                "the cellar around {pos:?} went from {known:?} to {cellar:?}"
            );
            chunk.dirty = true;
            match cellar {
                Some(rate) => chunk.cellars.insert(pos.local(), rate),
                None => chunk.cellars.remove(&pos.local()),
            };
        }
        cellar
    }

    /// Bring the notes for all containers with food in these columns up to date.
    ///
    /// This has to run before any terrain leaves and before every save. Later on nobody could
    /// tell whether a wall in another column was still there. It is cheap, because only
    /// spaces with changes are searched again.
    pub(crate) fn note_cellars(
        &mut self,
        chunks: &mut ChunkMap,
        blocks: &BlockRegistry,
        concerned: impl Fn(ColumnPos) -> bool,
    ) {
        let layers = chunks.0.iter();
        let stocked: Vec<_> = layers
            .filter(|(pos, chunk)| {
                !chunk.chests.is_empty() && concerned(pos.column())
            })
            .flat_map(|(pos, chunk)| {
                let full = chunk.chests.iter().filter(|(_, it)| it.food() > 0);
                full.map(|(&index, _)| pos.block(index))
            })
            .collect();
        for pos in stocked {
            self.note_cellar(pos, chunks, blocks);
        }
    }
}

/// Everything around a player that warms or cools.
#[derive(SystemParam)]
pub(crate) struct Surroundings<'w> {
    chunks: Res<'w, ChunkMap>,
    registry: Res<'w, Registry>,
    fires: Res<'w, Fires>,
    rooms: ResMut<'w, ServerRooms>,
    weather: Weather<'w>,
}

impl Surroundings<'_> {
    /// Sample what a body is exposed to, or nothing where the terrain is not loaded.
    pub(crate) fn exposure(
        &mut self,
        pose: &PlayerPose,
        player: &PlayerInventory,
        (bed, wetness): (Option<BlockPos>, f32),
    ) -> Option<Exposure> {
        let head = BlockPos::from(pose.eye());
        let feet = BlockPos::from(pose.position);
        // The client judges rain and snow at the feet as well.
        let weather = self.weather.now(feet)?;
        let blocks = &self.registry.0.blocks;
        let survey = self.rooms.around(head, &self.chunks, blocks);
        let room = match &survey.space {
            Space::Closed(room) => Some(room),
            _ => None,
        };
        let warm = room.is_some_and(Room::is_warm);
        let layer = |at| Some(&self.chunks.0.get(&at)?.cells);
        let in_water = self
            .chunks
            .block(feet)
            .is_some_and(|block| blocks.is_fluid(block));
        let soaking = if in_water {
            Exposure::WATER_SOAKING
        } else if weather.is_rain() && !blocks.is_sheltered(head, layer) {
            Exposure::RAIN_SOAKING * weather.precipitation
        } else {
            0.
        };
        let mut heat = 0_f32;
        // Only a small room or a few steps outdoors can hold a fire that matters.
        let near = room.map_or_else(
            || {
                let reach = Exposure::FIRE_REACH.ceil() as i32;
                Span::around(feet, IVec3::splat(reach))
            },
            |room| room.span,
        );
        for pit in self.fires.around(near) {
            // Nothing is warmer than right beside a fire.
            if heat >= 1. {
                break;
            }
            let center = pit.0.as_dvec3() + DVec3::splat(0.5);
            let distance = pose.position.distance(center);
            let reached = match room {
                Some(_) => survey.contains(pit),
                None => distance < Exposure::FIRE_REACH,
            };
            // A torch burns without any warmth.
            let block = self.chunks.block(pit);
            let warms = block.and_then(|id| self.fires.blocks.is_lit(id));
            if !reached || warms != Some(true) {
                continue;
            }
            heat = heat.max(match room {
                // Only the walls of a small room keep the heat together.
                Some(_) if warm => 1.,
                Some(_) => Exposure::fire_at(distance),
                None => {
                    // The walls around a fire keep its heat from whoever stands outside.
                    let fire = self.rooms.around(pit, &self.chunks, blocks);
                    if matches!(fire.space, Space::Closed(_)) {
                        continue;
                    }
                    Exposure::fire_at(distance)
                },
            });
        }
        let air = weather.temperature;
        let bed = bed.and_then(|at| blocks.def(self.chunks.block(at)?));
        let blanket = bed.map_or(0., BlockDef::bedding);
        Some(
            Exposure::builder()
                .air(if warm {
                    air.max(Exposure::ROOM_MIN)
                } else {
                    air
                })
                .clothes(
                    player.inventory.warmth(wetness, &self.registry.0)
                        + blanket,
                )
                .fire(heat)
                .soaking(soaking)
                .build(),
        )
    }
}
