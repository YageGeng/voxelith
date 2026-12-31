//! Let bearings run dry, belts and sails wear, and mud and snow gather, until somebody looks
//! after them.
//!
//! Only the calendar counts. The cell of a part remembers when somebody has built it or looked
//! after it, and a part that is worn is another block, so that everything else follows from that.
use bevy::{platform::collections::HashSet, prelude::*};
use typed_builder::TypedBuilder;
use voxelith_climate::GameTime;
use voxelith_core::{
    BlockId, BlockPos, Content, ItemId, ItemStack, PartKind, PowerNode, Strung,
    Windmill,
};

use super::{Machinery, Mill, Network, Yard, run::Land};
use crate::{ChunkMap, environment::Environment, terrain::TerrainWriter};

/// Something that gets worse by itself.
#[derive(Clone, Copy, Debug, TypedBuilder)]
pub(super) struct Chore {
    pos: BlockPos,
    /// The hour since which it is as good as new, if anybody has written that down.
    #[builder(default)]
    since: Option<u32>,
    days: u32,
    into: Worn,
}

/// What becomes of it.
#[derive(Clone, Copy, Debug)]
enum Worn {
    Part(BlockId),
    /// The strap that belongs to a pulley.
    Strap(ItemId),
}

/// What has to happen to a part now.
#[derive(Clone, Copy, Debug)]
pub(super) enum Care {
    /// It is new, and somebody has to write down since when.
    Mark(BlockPos),
    /// It has got too old.
    Turn(BlockPos, BlockId),
    /// Snow comes or goes, which makes nothing any younger.
    Snow(BlockPos, BlockId),
    Fray(BlockPos, ItemId),
}

impl Chore {
    /// List what can wear at one part of a network.
    pub(super) fn of(
        node: &PowerNode,
        block: BlockId,
        chunks: &ChunkMap,
        content: &Content,
    ) -> impl Iterator<Item = Self> + use<> {
        let pos = node.pos;
        // The sails below the snow get as old as any others.
        let power = &content.power;
        let bare = power.mended(block).filter(|_| power.is_snowy(block));
        let part = power.wears(bare.unwrap_or(block));
        let part = part.map(|it| (it.days, Worn::Part(it.into)));
        let strap = node.strap.filter(|it| it.owner(pos) == pos);
        let strap = strap.and_then(|it| content.straps.kind(it.item)?.wears);
        let strap = strap.map(|(days, into)| (days, Worn::Strap(into)));
        let chunk = chunks.0.get(&pos.chunk());
        let since = chunk.and_then(|it| it.tended.get(&pos.local()).copied());
        part.into_iter().chain(strap).map(move |(days, into)| {
            Self::builder()
                .pos(pos)
                .since(since)
                .days(days)
                .into(into)
                .build()
        })
    }

    /// Find out whether anything is due at this hour.
    fn look(&mut self, hour: u32) -> Option<Care> {
        const DAY: u32 = 24;
        let Some(since) = self.since else {
            self.since = Some(hour);
            return Some(Care::Mark(self.pos));
        };
        let due = hour >= since.saturating_add(self.days * DAY);
        due.then_some(match self.into {
            Worn::Part(into) => Care::Turn(self.pos, into),
            Worn::Strap(into) => Care::Fray(self.pos, into),
        })
    }
}

impl Mill {
    /// Above so many degrees the snow slides off again.
    const THAW: f32 = 1.;

    /// Let it snow on the sails, or thaw.
    fn snow(&mut self, block: BlockId, land: &Land<'_>) -> Option<Care> {
        let power = &land.content.power;
        let snowy = power.snowy(block);
        let bare = power.mended(block).filter(|_| power.is_snowy(block));
        if snowy.is_none() && bare.is_none() {
            // Worn sails and empty hubs keep no snow, so new ones there begin without any.
            self.snow = Default::default();
            return None;
        }
        let now = land.time.total_hours;
        let (gathered, last) = &mut self.snow;
        let hours = last.replace(now).map_or(0., |last| now - last);
        let climate = land.loader.climate(self.pos.column())?;
        let weather = climate.weather_at(self.pos, &land.instant);
        if weather.temperature > Self::THAW {
            *gathered = 0.;
            return bare.map(|bare| Care::Snow(self.pos, bare));
        }
        // More of it on top makes no difference, so whoever sweeps it off begins anew.
        let snowy = snowy?;
        if weather.precipitation > 0. && weather.is_snow() {
            *gathered += hours.max(0.);
        }
        if *gathered < Windmill::SNOWED {
            return None;
        }
        *gathered = 0.;
        Some(Care::Snow(self.pos, snowy))
    }
}

impl Network {
    /// Look after everything that wears, but only now and then.
    pub(super) fn care(&mut self, seconds: f32, land: &Land<'_>) -> Vec<Care> {
        self.rest -= seconds;
        if self.rest > 0. {
            return Vec::new();
        }
        self.rest = Machinery::PATROL;
        let hour = u32::try_from(land.time.whole_hours()).unwrap_or_default();
        let chores = self.chores.iter_mut();
        let mut cares: Vec<_> = chores.filter_map(|it| it.look(hour)).collect();
        let blocks = &self.blocks;
        let turned = cares.iter().filter_map(|it| match it {
            Care::Turn(pos, _) => Some(*pos),
            _ => None,
        });
        let turned: HashSet<_> = turned.collect();
        for mill in &mut self.mills {
            // Two changes of the same sails would undo each other.
            if !turned.contains(&mill.pos)
                && let Some(&block) = blocks.get(mill.node)
            {
                cares.extend(mill.snow(block, land));
            }
        }
        cares
    }
}

impl Machinery {
    /// List the parts of the same network that have run dry, the nearest ones first.
    pub(crate) fn dry_around(
        &self,
        pos: BlockPos,
        yard: &Yard<'_>,
    ) -> Vec<BlockPos> {
        let network = self.owners.get(&pos);
        let network = network.and_then(|it| self.networks.get(&it.0));
        let nodes = network.into_iter().flat_map(|it| &it.shafts.nodes);
        let dry = nodes.filter(|it| {
            let block = yard.chunks.block(it.pos);
            let power = &yard.content.power;
            it.part.kind == PartKind::Bearing
                && block.is_some_and(|it| power.mended(it).is_some())
        });
        let mut dry: Vec<_> = dry.map(|it| it.pos).collect();
        dry.sort_unstable_by_key(|it| {
            (it.0.distance_squared(pos.0), it.0.to_array())
        });
        dry
    }
}

impl TerrainWriter<'_, '_> {
    /// Tell since which hour a part is as good as new.
    pub(crate) fn tended(&self, pos: BlockPos) -> Option<u32> {
        let chunk = self.chunks.0.get(&pos.chunk())?;
        chunk.tended.get(&pos.local()).copied()
    }

    /// Write down what time has done to the mills.
    pub(super) fn look_after(
        &mut self,
        environment: &mut Environment,
        cares: Vec<Care>,
        time: GameTime,
    ) {
        let hour = u32::try_from(time.whole_hours()).unwrap_or_default();
        let (mut cells, mut ages) = (Vec::new(), Vec::new());
        for care in cares {
            match care {
                Care::Mark(pos) => self.tend(pos, hour),
                Care::Turn(pos, into) => cells.push((pos, into.into())),
                Care::Snow(pos, into) => {
                    cells.push((pos, into.into()));
                    ages.extend(self.tended(pos).map(|hour| (pos, hour)));
                },
                Care::Fray(pos, item) => self.fray(pos, item, hour),
            }
        }
        if !cells.is_empty() {
            tracing::debug!("{} parts of mills need some care", cells.len());
            self.commit(environment, &cells);
        }
        for (pos, hour) in ages {
            self.tend(pos, hour);
        }
    }

    /// Exchange the strap on a pulley for a worn one of the same length.
    fn fray(&mut self, pos: BlockPos, item: ItemId, hour: u32) {
        let chunk = self.chunks.0.get(&pos.chunk());
        let strung = chunk.and_then(|it| it.strap(pos.local())).copied();
        let yard = Yard {
            chunks: &self.chunks,
            content: &self.registry.0,
        };
        // Its other end can be out of memory, and then nothing turns there anyway.
        if let Some(Strung { way, stack }) = strung
            && yard.is_whole(pos)
            && let Some(stack) =
                ItemStack::fresh(item, stack.count, yard.content)
        {
            self.string(pos, Strung { way, stack }, hour);
        }
    }
}
