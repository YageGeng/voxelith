//! The closed spaces around containers and players, as the server knows them.
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use bevy::{ecs::system::SystemParam, math::DVec3, prelude::*};
use voxelith_core::{
    BlockDef, BlockPos, BlockRegistry, ChunkPos, ColumnPos, Exposure, Face,
    LocalIndex, Room, Rooms, Space, Span, Survey,
};
use voxelith_protocol::{FarmView, PlayerPose};

use crate::{
    ChunkMap, PlayerInventory, fields::LayerFarms, fire::Fires,
    weather::Weather, world::Registry,
};

/// Answers about spaces, which last until the terrain around them changes.
///
/// Whoever changes resident terrain has to report it here, see [`Rooms::edit`].
#[derive(Resource, Default, Deref, DerefMut)]
pub(crate) struct ServerRooms {
    #[deref]
    rooms: Rooms,
    /// Fields that have other glass above them, which nobody has heard of yet. Whatever else
    /// happens to them until then goes along.
    news: HashMap<ChunkPos, HashSet<LocalIndex>>,
}

impl ServerRooms {
    /// Describe the space around a cell of the resident terrain.
    pub(crate) fn around(
        &mut self,
        pos: BlockPos,
        chunks: &ChunkMap,
        blocks: &BlockRegistry,
    ) -> Arc<Survey> {
        let layer = |at| Some(&chunks.0.get(&at)?.cells);
        self.rooms.survey(pos, blocks, layer)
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

    /// Look again at the glass above the farmland of a column, before an hour passes.
    ///
    /// Next to terrain that is not in memory the last answer stays. Whoever can talk to the
    /// clients tells them later, see [`Self::take_news`].
    pub(crate) fn glaze(
        &mut self,
        column: ColumnPos,
        chunks: &mut ChunkMap,
        blocks: &BlockRegistry,
    ) {
        for layer in ChunkPos::column_layers(column) {
            let Some(chunk) = chunks.0.get(&layer) else {
                continue;
            };
            let fields: Vec<_> =
                chunk.farms.iter().map(|(&at, it)| (at, it.glass)).collect();
            let news = fields.into_iter().filter_map(|(at, known)| {
                let crop = BlockPos(layer.block(at).0 + IVec3::Y);
                let glass = self.glass_above(crop, chunks, blocks)?;
                #[expect(clippy::float_cmp, reason = "the same room again")]
                (glass != known).then_some((at, glass))
            });
            let news: Vec<_> = news.collect();
            if news.is_empty() {
                continue;
            }
            tracing::debug!(
                "{} fields at {layer:?} have other glass",
                news.len()
            );
            let chunk = chunks.0.get_mut(&layer).expect("resident farmland");
            for (at, glass) in news {
                let farm = chunk.farms.get_mut(&at);
                let farm = farm.expect("a record of this moment");
                let old = FarmView::from(&*farm);
                farm.glass = glass;
                if FarmView::from(&*farm) != old {
                    self.news.entry(layer).or_default().insert(at);
                }
            }
            chunk.dirty = true;
        }
    }

    /// Read what the clients have to hear of the fields with other glass above them.
    pub(crate) fn take_news(&mut self, chunks: &ChunkMap) -> Vec<LayerFarms> {
        let news = std::mem::take(&mut self.news).into_iter();
        let views = news.filter_map(|(layer, fields)| {
            let farms = &chunks.0.get(&layer)?.farms;
            let views = fields.into_iter();
            let views =
                views.filter_map(|at| Some((at, farms.get(&at)?.into())));
            Some((layer, views.collect()))
        });
        views.collect()
    }

    /// Look at the glass above all fields of these columns.
    ///
    /// This has to run before any terrain leaves and before the last save of a session. The next
    /// hours can pass on the disk, where nobody sees the roof.
    pub(crate) fn note_glass(
        &mut self,
        chunks: &mut ChunkMap,
        blocks: &BlockRegistry,
        concerned: impl Fn(ColumnPos) -> bool,
    ) {
        let layers = chunks.0.iter();
        let fields = layers.filter(|(_, chunk)| !chunk.farms.is_empty());
        let columns: HashSet<_> = fields
            .map(|(pos, _)| pos.column())
            .filter(|&column| concerned(column))
            .collect();
        for column in columns {
            self.glaze(column, chunks, blocks);
        }
    }

    /// Tell how many degrees warmer it is in this cell because of glass, if that is known.
    ///
    /// Fields in the open have nothing close above them, which is far cheaper to see than that
    /// they are in no room.
    pub(crate) fn glass_above(
        &mut self,
        pos: BlockPos,
        chunks: &ChunkMap,
        blocks: &BlockRegistry,
    ) -> Option<f32> {
        for up in 1..=Room::LIMIT {
            let above = BlockPos(pos.0 + IVec3::Y * up);
            if !above.in_world() {
                break;
            }
            let def = blocks.def(chunks.block(above)?)?;
            if def.seals(Face::Up) || def.seals(Face::Down) {
                return self.around(pos, chunks, blocks).space.greenhouse();
            }
        }
        Some(0.)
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

#[cfg(test)]
mod tests {
    use voxelith_core::{BlockId, Chunk, Farm, FarmWater, Fertility};

    use super::*;

    /// Whatever has happened to a field since somebody saw other glass above it is in the news as
    /// well, and a field that is gone is none.
    #[test]
    fn news_of_glass_are_up_to_date() {
        let layer = ChunkPos(IVec3::new(0, 4, 0));
        let [kept, gone] = [LocalIndex(7), LocalIndex(8)];
        let mut chunks = ChunkMap::default();
        chunks.0.insert(layer, Chunk::uniform(BlockId::AIR));
        let mut rooms = ServerRooms::default();
        rooms.news.insert(layer, HashSet::from([kept, gone]));
        let mut farm = Farm::tilled(Fertility::Medium, FarmWater::Fresh(1), 0);
        farm.glass = 10.;
        farm.moisture = 1.;
        let fields = &mut chunks.0.get_mut(&layer).unwrap().farms;
        fields.insert(kept, farm);
        let news = rooms.take_news(&chunks);
        assert_eq!(news, [(layer, vec![(kept, FarmView::from(&farm))])]);
        assert!(rooms.take_news(&chunks).is_empty());
    }
}
