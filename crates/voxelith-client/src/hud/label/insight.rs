//! Look up what only the HUD wants to know about the block under the crosshair.
use std::time::Duration;

use bevy::{ecs::system::SystemParam, prelude::*};
use typed_builder::TypedBuilder;
use voxelith_core::{BlockId, BlockPos, Climate, Meadow, Regrowth};
use voxelith_protocol::{FarmView, FirePit};

use crate::{
    ClientContent,
    chunks::{Farms, Tended, TerrainQuery},
    climate::{ClientClimate, ClientClock},
    fires::PitIndex,
    interaction::Aim,
    rooms::{Keeping, Larder},
};

/// What the place and the hour do to the aimed block, as far as the client knows yet.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq)]
pub(in crate::hud) enum Insight {
    #[default]
    None,
    /// How a cutting likes the place, and the days until that shows.
    Cutting { climate: Climate, days: u32 },
    /// The days until a station is done with what is in there.
    Days(u32),
    /// How long food keeps in a container.
    Keeping(Keeping),
    /// What the bees find around their hive.
    Meadow(Meadow),
    /// How long a kiln still burns.
    Fire(FirePit),
    /// The record of the soil.
    Farm(FarmView),
}

/// The land around one hive, which takes a while to look over.
#[derive(Clone, Copy, TypedBuilder)]
pub(super) struct Lookout {
    pos: BlockPos,
    block: BlockId,
    /// When to look again.
    until: Duration,
    #[builder(default)]
    meadow: Option<Meadow>,
}

/// Everything that decides how a block fares.
#[derive(SystemParam)]
pub(in crate::hud) struct Surroundings<'w, 's> {
    content: Res<'w, ClientContent>,
    clock: Res<'w, ClientClock>,
    climate: Res<'w, ClientClimate>,
    tended: Res<'w, Tended>,
    farms: Res<'w, Farms>,
    larder: Larder<'w>,
    terrain: TerrainQuery<'w>,
    index: Res<'w, PitIndex>,
    pits: Query<'w, 's, &'static FirePit>,
    time: Res<'w, Time>,
    lookout: Local<'s, Option<Lookout>>,
}

impl Surroundings<'_, '_> {
    /// How long the land around a hive counts as looked over. Its label may lag that much.
    const LOOKOUT: Duration = Duration::from_millis(500);

    /// Count the days until a plant or a filled bin is due.
    fn days_left(&self, pos: BlockPos, growth: Regrowth) -> Option<u32> {
        let planted = self.tended.at(pos)?;
        let left = growth.due(pos, planted) - self.clock.now().total_hours;
        // The server looks after plants once an hour, so the last day never ends early.
        #[expect(clippy::cast_sign_loss, reason = "at least one day is left")]
        let days = (left / 24.).ceil().max(1.) as u32;
        Some(days)
    }

    /// Foretell what becomes of a cutting or a filled bin by the rules of the server.
    fn growth(&self, pos: BlockPos, block: BlockId) -> Option<Insight> {
        let blocks = &self.content.0.blocks;
        let growth = blocks.def(block)?.timed()?;
        let days = self.days_left(pos, growth)?;
        if !growth.is_cutting() {
            return Some(Insight::Days(days));
        }
        let (mean, rain) = self.climate.annual_at(pos)?;
        let climate = growth.climate(blocks, mean, rain);
        Some(Insight::Cutting { climate, days })
    }

    /// Look around a hive, but at the same one only every now and then.
    fn meadow(&mut self, pos: BlockPos, block: BlockId) -> Option<Insight> {
        let bees = self.content.0.bees.as_ref()?;
        // A wild nest only warns of its stings.
        if block == bees.wild {
            return None;
        }
        let now = self.time.elapsed();
        let known = self.lookout.filter(|known| {
            (known.pos, known.block) == (pos, block) && now < known.until
        });
        let lookout = known.unwrap_or_else(|| {
            Lookout::builder()
                .pos(pos)
                .block(block)
                .until(now + Self::LOOKOUT)
                .meadow(bees.survey(pos, |at| self.terrain.layer(at)))
                .build()
        });
        *self.lookout = Some(lookout);
        lookout.meadow.map(Insight::Meadow)
    }

    /// Find whatever there is to know about the target.
    fn about(&mut self, aim: &Aim) -> Option<Insight> {
        match *aim {
            Aim::Cutting { pos, block } | Aim::Station { pos, block } => {
                self.growth(pos, block)
            },
            Aim::Hive { pos, block } => self.meadow(pos, block),
            Aim::Container { pos, block } => {
                let container =
                    self.content.0.blocks.def(block)?.container.as_ref()?;
                let factor = container.spoilage;
                self.larder.keeping(pos, factor).map(Insight::Keeping)
            },
            Aim::Kiln { pos, .. } => {
                // Terrain and entity replication can arrive in different frames.
                let kiln = *self.index.0.get(&pos)?;
                self.pits.get(kiln).ok().copied().map(Insight::Fire)
            },
            Aim::Field { soil, .. } => self.farms.at(soil).map(Insight::Farm),
            _ => None,
        }
    }
}

impl Insight {
    /// Keep up with the crosshair, and report only what makes a difference.
    pub(in crate::hud) fn update(
        aim: Res<'_, Aim>,
        mut insight: ResMut<'_, Self>,
        mut around: Surroundings<'_, '_>,
    ) {
        insight.set_if_neq(around.about(&aim).unwrap_or_default());
    }
}

#[cfg(test)]
mod tests {
    use voxelith_core::{CellState, ChunkPos};
    use voxelith_protocol::{BlockBatch, PlantTended, TerrainEvent};

    use super::*;
    use crate::tests::Harness;

    /// Bins and pans are no plants, but their labels count the days all the same.
    #[test]
    fn stations_count_their_days() {
        let mut session = Harness::bundled(None);
        session.block(ChunkPos(IVec3::ZERO), BlockId::AIR);
        let content = session.0.world().resource::<ClientContent>().0.clone();
        let pos = BlockPos(IVec3::new(7, 7, 9));
        for (block, about) in content.blocks.iter() {
            let Some(growth) = about.becomes else {
                continue;
            };
            session.0.insert_resource(Aim::Station { pos, block });
            let world = session.0.world_mut();
            world.write_message(Harness::edit(pos, CellState::from(block)));
            let news = PlantTended { pos, hour: 0 };
            world.write_message(TerrainEvent::Tended(news));
            session.0.update();
            let world = session.0.world();
            let now = world.resource::<ClientClock>().now().total_hours;
            #[expect(clippy::cast_sign_loss, reason = "a day is left")]
            let days = ((growth.due(pos, 0) - now) / 24.).ceil().max(1.) as u32;
            let insight = *world.resource::<Insight>();
            assert_eq!(insight, Insight::Days(days), "{}", about.code);
        }
    }

    /// The label foretells a cutting from the replicated hour and the local climate.
    #[test]
    fn cuttings_foretell_their_end() {
        let mut session = Harness::bundled(None);
        session.block(ChunkPos(IVec3::ZERO), BlockId::AIR);
        let content = session.0.world().resource::<ClientContent>().0.clone();
        let block = content.blocks.id("base:strawberry-cutting").unwrap();
        let growth = content.blocks.def(block).unwrap().regrows().unwrap();
        let pos = BlockPos(IVec3::new(7, 7, 9));
        session.0.insert_resource(Aim::Cutting { pos, block });
        // The map counts in half degrees and in shares of 255.
        for (half_degrees, rain, climate) in [
            (20, 200, Climate::Suitable),
            (-20, 200, Climate::TooCold),
            (60, 200, Climate::TooHot),
            (20, 40, Climate::TooDry),
        ] {
            let grid = Harness::climate_of(IVec2::ZERO, half_degrees, rain, 0);
            let world = session.0.world_mut();
            world.write_message(TerrainEvent::Climate(grid));
            world.write_message(Harness::edit(pos, CellState::from(block)));
            session.0.update();
            let world = session.0.world();
            if world.resource::<Tended>().at(pos).is_none() {
                // Without its hour nobody can tell the day.
                assert_eq!(*world.resource::<Insight>(), Insight::None);
            }
            for hour in [12, 0] {
                let news = PlantTended { pos, hour };
                let world = session.0.world_mut();
                world.write_message(TerrainEvent::Tended(news));
                session.0.update();
                let world = session.0.world();
                let now = world.resource::<ClientClock>().now().total_hours;
                let left = (growth.due(pos, hour) - now) / 24.;
                assert!((9. ..=14.).contains(&left), "{left}");
                #[expect(clippy::cast_sign_loss, reason = "checked above")]
                let days = left.ceil() as u32;
                let expected = Insight::Cutting { climate, days };
                assert_eq!(*world.resource::<Insight>(), expected);
            }
        }
        // Snow around the cutting changes nothing, but its bush counts no days.
        let snow = content.blocks.id("base:snow-layer-1").unwrap();
        let bush = content.blocks.id("base:berry-bush-strawberry").unwrap();
        let snowed = CellState {
            block: snow,
            inner: Some(content.blocks.id("base:grass-short").unwrap()),
        };
        let other = BlockPos(pos.0 + IVec3::X);
        for (at, cell, kept) in [
            (other, snowed, true),
            (pos, CellState::from(block), true),
            (pos, CellState::from(bush), false),
        ] {
            session.0.world_mut().write_message(Harness::edit(at, cell));
            session.0.update();
            let tended = session.0.world().resource::<Tended>();
            assert_eq!(tended.at(pos).is_some(), kept, "{cell:?}");
            // A layer without any cutting takes up no room.
            assert_eq!(tended.0.is_empty(), !kept, "{cell:?}");
        }
    }

    /// The land around a hive is looked over at once, and then only twice per second. Nobody
    /// looks around a wild nest.
    #[test]
    fn hives_are_looked_around_now_and_then() {
        let mut session = Harness::bundled(None);
        for (x, y, z) in (-1..=1)
            .flat_map(|x| (-1..=1).map(move |z| (x, z)))
            .flat_map(|(x, z)| (0..=1).map(move |y| (x, y, z)))
        {
            session.block(ChunkPos(IVec3::new(x, y, z)), BlockId::AIR);
        }
        let millis = Duration::from_millis(100);
        session.0.insert_resource(
            bevy::time::TimeUpdateStrategy::ManualDuration(millis),
        );
        let content = session.0.world().resource::<ClientContent>().0.clone();
        let id = |code: &str| content.blocks.id(code).unwrap();
        let (skep, wild) = (id("base:skep"), id("base:wild-beehive"));
        let poppy = CellState::from(id("base:flower-poppy"));
        let pos = BlockPos(IVec3::new(8, 16, 8));
        let look = |session: &mut Harness, block, flowers: &[i32]| {
            let changes = flowers
                .iter()
                .map(|&x| (BlockPos(IVec3::new(x, 16, 9)).local(), poppy));
            let batch = BlockBatch {
                chunk: pos.chunk(),
                changes: changes.collect(),
            };
            let world = session.0.world_mut();
            world.write_message(TerrainEvent::Batch(batch));
            world.insert_resource(Aim::Hive { pos, block });
            session.0.update();
            match *session.0.world().resource::<Insight>() {
                Insight::Meadow(meadow) => Some(meadow.flowers),
                _ => None,
            }
        };
        assert_eq!(look(&mut session, skep, &[4]), Some(1));
        for _ in 0..4 {
            assert_eq!(look(&mut session, skep, &[5]), Some(1));
        }
        assert_eq!(look(&mut session, skep, &[]), Some(2));
        assert_eq!(look(&mut session, wild, &[]), None);
    }
}
