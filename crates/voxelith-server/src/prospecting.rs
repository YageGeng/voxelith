//! Tell players what their prospecting picks find, and keep the readings for their maps.
use std::{cmp::Reverse, collections::BTreeMap};

use bevy::prelude::*;
use bevy_replicon::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::{
    Amount, BlockId, BlockPos, Feat, GameMode, MapRule, ProspectMode, Readings,
    Samples, Span, WorldBorder,
};
use voxelith_protocol::{NewReading, ProspectNews, ReadingList};
use voxelith_worldgen::Generator;

use crate::{
    ChunkMap, PlayerInventory, WorldRules, WorldSave,
    reports::Reports,
    session::{Peers, Session},
};

/// A player has broken a piece of natural rock or ore with a prospecting pick.
#[derive(Message, Clone, Copy, Debug, TypedBuilder)]
pub(crate) struct Sampled {
    pub(crate) player: Entity,
    pub(crate) pos: BlockPos,
    pub(crate) mode: ProspectMode,
    /// The block is still there, because nobody knows yet what is around it.
    pub(crate) blind: bool,
}

/// What a player has read with a prospecting pick. The samples of a reading that is not
/// whole yet are forgotten at the end of the session.
#[derive(Component, Debug, Default)]
pub(crate) struct Prospector {
    pub(crate) readings: Readings,
    samples: Samples,
}

impl From<Readings> for Prospector {
    /// Go on with what a save knows.
    fn from(readings: Readings) -> Self {
        Self {
            readings,
            samples: Samples::default(),
        }
    }
}

impl Prospector {
    /// Read every sample of the tick, in the order of the work.
    pub(crate) fn read(
        mut samples: MessageReader<'_, '_, Sampled>,
        mut players: Query<'_, '_, (&mut Self, &PlayerInventory)>,
        (save, rules, chunks): (
            Res<'_, WorldSave>,
            Res<'_, WorldRules>,
            Res<'_, ChunkMap>,
        ),
        peers: Peers<'_, '_>,
        mut news: MessageWriter<'_, ToClients<ProspectNews>>,
        mut reports: Reports<'_>,
    ) {
        for &Sampled {
            player,
            pos,
            mode,
            blind,
        } in samples.read()
        {
            let Ok((mut own, bags)) = players.get_mut(player) else {
                continue;
            };
            let survives = bags.mode == GameMode::Survival;
            let found = match mode {
                _ if blind => ProspectNews::Blind,
                ProspectMode::Density => {
                    let maps = rules.map != MapRule::Off;
                    let new = own.sample(pos, &save.generator, maps);
                    if survives && new.is_whole() {
                        reports.did(player, Feat::Prospect);
                    }
                    ProspectNews::Density(new)
                },
                ProspectMode::Node => {
                    let around = Self::feel(pos, &save.generator, &chunks);
                    if survives && !around.is_empty() {
                        reports.did(player, Feat::Probe);
                    }
                    ProspectNews::Node(around)
                },
            };
            tracing::debug!("{player} prospected at {pos:?}: {found:?}");
            if let Some(client) = peers.client(player) {
                news.write(ToClients {
                    targets: SendTargets::Single(client),
                    message: found,
                });
            }
        }
    }

    /// Add one sample to the reading in work, and write a whole one down if there is a map.
    fn sample(
        &mut self,
        pos: BlockPos,
        world: &Generator,
        maps: bool,
    ) -> NewReading {
        let fit = self.samples.add(pos);
        let first = self.samples.first().unwrap_or(pos);
        let samples = self.samples.count();
        let whole = self.samples.is_whole();
        let reading = world.prospect(first.0.xz());
        if whole {
            self.samples = Samples::default();
        }
        let kept = whole && maps && self.readings.insert(reading.clone());
        NewReading::builder()
            .samples(samples)
            .fit(fit)
            .findings(Samples::reveal(samples, reading))
            .kept(kept)
            .build()
    }

    /// Name all cells whose ore a sample tells about.
    fn around(pos: BlockPos) -> Span {
        Span::around(pos, IVec3::splat(Amount::RADIUS))
    }

    /// Tell whether everything around a sample is loaded, as far as there is a world. A part
    /// that is missing could hold all of the ore.
    pub(crate) fn sees(
        pos: BlockPos,
        chunks: &ChunkMap,
        border: WorldBorder,
    ) -> bool {
        Self::around(pos)
            .chunks()
            .filter(|layer| border.contains_column(layer.0.xz()))
            .all(|layer| chunks.0.contains_key(&layer))
    }

    /// Count the ore around a sample, as it is now. The most plentiful one comes first.
    fn feel(
        pos: BlockPos,
        world: &Generator,
        chunks: &ChunkMap,
    ) -> Vec<(String, Amount)> {
        let Span { min, max } = Self::around(pos);
        let mut blocks: BTreeMap<u16, u16> = BTreeMap::new();
        // Most cells have the same block as the one before, so they are counted together.
        let (mut last, mut run) = (BlockId::AIR, 0);
        // Neither the sky nor the ground below the world has any chunks.
        for layer in Self::around(pos).chunks() {
            let Some(chunk) = chunks.0.get(&layer) else {
                continue;
            };
            let own = Span::from(layer);
            let (min, max) = (min.max(own.min), max.min(own.max));
            for y in min.y..=max.y {
                for z in min.z..=max.z {
                    for x in min.x..=max.x {
                        let at = BlockPos(IVec3::new(x, y, z)).local();
                        let block = chunk.cell(at).occupant();
                        if block != last {
                            *blocks.entry(last.0).or_default() += run;
                            (last, run) = (block, 0);
                        }
                        run += 1;
                    }
                }
            }
        }
        *blocks.entry(last.0).or_default() += run;
        let mut ores: BTreeMap<&str, u16> = BTreeMap::new();
        for (block, count) in blocks {
            if let Some(ore) = world.ore_in(BlockId(block)) {
                *ores.entry(ore).or_default() += count;
            }
        }
        let ores = ores.into_iter();
        let mut ores: Vec<_> = ores
            .filter_map(|(ore, count)| {
                Some((ore.to_owned(), Amount::of(count)?))
            })
            .collect();
        ores.sort_by_key(|&(_, amount)| Reverse(amount));
        ores
    }

    /// Send everything that a player has read before on arrival.
    pub(crate) fn publish(
        sessions: Query<'_, '_, (Entity, &Session), Added<Session>>,
        players: Query<'_, '_, &Self>,
        mut lists: MessageWriter<'_, ToClients<ReadingList>>,
    ) {
        for (client, session) in &sessions {
            if let Ok(own) = players.get(session.player) {
                lists.write(ToClients {
                    targets: SendTargets::Single(client.into()),
                    message: ReadingList(own.readings.clone()),
                });
            }
        }
    }
}
