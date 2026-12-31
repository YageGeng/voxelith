//! Tell the clients how everything around them turns.
use std::{collections::BTreeMap, ops::Add};

use bevy::{platform::collections::HashMap, prelude::*};
use bevy_replicon::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::{BlockPos, ColumnPos, PartKind, PowerPart};
use voxelith_protocol::{
    EngineState, EngineView, LinkView, MillView, ShaftPace, ShaftPart,
    ShaftParts, WheelView,
};

use super::{Machinery, Network};
use crate::views::Landmark;

/// The part of a network in one column, and its replica.
#[derive(TypedBuilder)]
#[builder(builder_method(vis = ""), builder_type(vis = ""))]
pub(super) struct Shown {
    pub(super) entity: Entity,
    column: ColumnPos,
    /// The places of its parts in the list of the network.
    places: Vec<usize>,
    /// What the clients have been told.
    parts: ShaftParts,
    pace: ShaftPace,
}

impl Machinery {
    /// Send what has changed, but the numbers only a few times in a second.
    pub(crate) fn publish(
        mut machinery: ResMut<'_, Self>,
        time: Res<'_, Time<Fixed>>,
        mut commands: Commands<'_, '_>,
    ) {
        if machinery.networks.is_empty() && machinery.retired.is_empty() {
            return;
        }
        let machinery = &mut *machinery;
        for entity in machinery.retired.drain(..) {
            commands.entity(entity).despawn();
        }
        for (&number, network) in &mut machinery.networks {
            network.publish(number, time.delta_secs(), &mut commands);
        }
    }
}

impl Network {
    /// The seconds between two reports.
    const REPORT: f32 = 0.3;

    /// Send the parts once, and afterwards every number that looks different.
    fn publish(
        &mut self,
        number: u32,
        seconds: f32,
        commands: &mut Commands<'_, '_>,
    ) {
        self.silent += seconds;
        if self.silent < Self::REPORT {
            return;
        }
        self.silent = 0.;
        if std::mem::take(&mut self.outdated) {
            self.lay_out(number, commands);
            return;
        }
        let mut shown = std::mem::take(&mut self.shown);
        for it in &mut shown {
            let pace = self.pace(&it.places, it.column, Some(&it.pace));
            if pace != it.pace {
                commands.entity(it.entity).insert(pace.clone());
                it.pace = pace;
            }
        }
        self.shown = shown;
    }

    /// Sort all parts by their columns. Whatever looks the same as before in one of them stays
    /// with the clients, so that a clutch does not send a whole workshop again.
    fn lay_out(&mut self, number: u32, commands: &mut Commands<'_, '_>) {
        let mut columns = BTreeMap::<_, Vec<_>>::new();
        for (place, node) in self.shafts.nodes.iter().enumerate() {
            let column = node.pos.column();
            let places = columns.entry(column.to_array()).or_default();
            places.push(place);
        }
        let old = std::mem::take(&mut self.shown);
        let mut old: HashMap<_, _> =
            old.into_iter().map(|it| (it.column, it)).collect();
        for places in columns.into_values() {
            let first = places.first();
            let first = first.and_then(|&it| self.shafts.nodes.get(it));
            let Some(column) = first.map(|it| it.pos.column()) else {
                continue;
            };
            let known = old.remove(&column);
            let last = known.as_ref().map(|it| &it.pace);
            let pace = self.pace(&places, column, last);
            let parts = ShaftParts {
                network: number,
                parts: self.parts(&places),
            };
            let entity = match known {
                Some(known) => {
                    let mut entity = commands.entity(known.entity);
                    if known.parts != parts {
                        // The numbers belong to these parts, so they go together.
                        entity.insert((parts.clone(), pace.clone()));
                    } else if known.pace != pace {
                        entity.insert(pace.clone());
                    }
                    known.entity
                },
                None => {
                    let news = (parts.clone(), pace.clone(), Landmark(column));
                    commands.spawn((Replicated, news)).id()
                },
            };
            let shown = Shown::builder().column(column).places(places);
            let shown = shown.pace(pace).parts(parts);
            self.shown.push(shown.entity(entity).build());
        }
        for gone in old.into_values() {
            commands.entity(gone.entity).despawn();
        }
    }

    /// Copy what clients need to draw some parts.
    fn parts(&self, places: &[usize]) -> Vec<ShaftPart> {
        let parts = places.iter().filter_map(|&at| {
            let node = self.shafts.nodes.get(at)?;
            let part = ShaftPart::builder().pos(node.pos).turn(node.turn);
            let part = part.block(*self.blocks.get(at)?);
            let part = part.from(node.from).sides(node.sides);
            Some(part.strap(node.strap).build())
        });
        parts.collect()
    }

    /// Round the present numbers. Small changes keep the old ones.
    #[expect(clippy::cast_sign_loss, reason = "shares are never negative")]
    fn pace(
        &self,
        places: &[usize],
        column: ColumnPos,
        old: Option<&ShaftPace>,
    ) -> ShaftPace {
        let within = |part: f32, new: f32, old: Option<f32>| {
            let old = old.filter(|old| (new - old).abs() < part * old.abs());
            old.unwrap_or(new)
        };
        let steady = |new: f32, old: Option<f32>| within(0.02, new, old);
        // Clients let nobody shift before the server would, so that moment has to be exact.
        // The same goes for what they read about a machine that is hardly fast enough.
        let mut nodes =
            places.iter().filter_map(|&at| self.shafts.nodes.get(at));
        let known = steady(self.rpm, old.map(|it| it.rpm));
        let differs = nodes.any(|node| {
            let [seen, real] =
                [known, self.rpm].map(|rpm| rpm * node.turn.abs());
            let shifts = node.part.kind.is_shifted()
                && (seen < PowerPart::SHIFT) != (real < PowerPart::SHIFT);
            let machine = match node.part.kind {
                PartKind::Machine(machine) => Some(machine),
                _ => None,
            };
            shifts
                || machine
                    .is_some_and(|it| it.runs_at(seen) != it.runs_at(real))
        });
        let rpm = if differs { self.rpm } else { known };
        // Steps of five, but never a hundred for a little more than that. A mill that only
        // runs free has nothing but the rest of a sum.
        let percent = |share: f32| {
            let steps = if share > 0.002 { share * 20. } else { 0. };
            (steps.ceil() * 5.).min(250.) as u8
        };
        let strain = places.iter().map(|&at| {
            let share = self.balance.strain.get(at).copied();
            percent(share.unwrap_or_default())
        });
        // Both ends of a strap show it, and they can lie in two columns.
        let ends = |at: usize| {
            let node = self.shafts.nodes.get(at);
            let ends = node.and_then(|node| {
                Some([node.pos, BlockPos(node.pos.0 + node.strap?.way)])
            });
            let ends = ends.into_iter().flatten();
            ends.filter(|it| it.column() == column)
        };
        let links = self.balance.links.iter();
        let links = links.map(|&(at, share)| (at, percent(share)));
        let links = links.filter(|it| it.1 > 0).flat_map(|(at, strain)| {
            ends(at).map(move |pos| LinkView { pos, strain })
        });
        let mills = self.mills.iter().filter(|it| it.pos.column() == column);
        let mills = mills.filter_map(|mill| {
            let known = old.into_iter().flat_map(|old| &old.mills);
            let known = known.clone().find(|it| it.pos == mill.pos);
            let wind = steady(mill.wind, known.map(|it| it.wind));
            let view = MillView::builder().pos(mill.pos).wind(wind);
            Some(view.site(mill.site?).build())
        });
        let wheels = self.wheels.iter().filter(|it| it.pos.column() == column);
        let wheels = wheels.filter_map(|wheel| {
            let known = old.and_then(|it| it.wheel(wheel.pos));
            Some(WheelView {
                pos: wheel.pos,
                kw: steady(wheel.kw(), known.map(|it| it.kw)),
                site: wheel.site?,
            })
        });
        let slipping = self.balance.slipping().into_iter();
        let slipping = slipping.flat_map(ends);
        let engines = self.engines.iter();
        let engines = engines.filter(|it| it.pos.column() == column);
        let engines = engines.map(|it| {
            let node = self.shafts.nodes.get(it.node);
            let turn = node.map_or(0., |node| node.turn.abs());
            let [now, soon] = [self.rpm, self.balance.speed]
                .map(|rpm| it.kind.runs_at(rpm * turn));
            let state = match it.state {
                EngineState::Working if !now && soon => EngineState::Starting,
                // It runs out on a flywheel.
                EngineState::Working if !now => EngineState::Slow,
                state => state,
            };
            EngineView { pos: it.pos, state }
        });
        // The sum of nothing would be a zero below zero. Every breath of wind changes this one in
        // all columns, so it can be further off than the rest.
        let peaks = self.mills.iter().map(|it| it.kind.peak(it.wind));
        let wet = self.wheels.iter().map(|it| it.kind.peak(it.kw()));
        let peaks = peaks.chain(wet);
        let busy = self.engines.iter().filter(|it| !it.state.is_resting());
        ShaftPace::builder()
            .rpm(rpm)
            .strain(strain.collect())
            .trouble(self.trouble)
            .gives(within(
                0.1,
                peaks.fold(0., f32::add),
                old.map(|it| it.gives),
            ))
            .takes(busy.map(|it| it.kind.kw).fold(0., f32::add))
            .links(links.collect())
            .slipping(slipping.collect())
            .mills(mills.collect())
            .wheels(wheels.collect())
            .engines(engines.collect())
            .build()
    }
}

#[cfg(test)]
mod tests {
    use bevy::math::IVec3;
    use voxelith_core::{BlockId, Chunk, ChunkPos, PowerNetwork};

    use super::*;
    use crate::{ChunkMap, power::Yard, tests::Harness};

    /// A machine that gathers speed is not at work yet, and one that a flywheel leaves is too
    /// slow. The speed beside that says the same, however little is missing.
    #[test]
    fn machines_tell_which_way_they_go() {
        let content = Harness::pack();
        let mut chunks = ChunkMap::default();
        let pos = BlockPos(IVec3::new(8, 200, 8));
        let mut chunk = Chunk::uniform(BlockId::AIR);
        let block = content.blocks.id("base:frame-saw").unwrap();
        chunk.set_environment(pos.local(), block);
        chunks.0.insert(pos.chunk(), chunk);
        let yard = Yard {
            chunks: &chunks,
            content: &content,
        };
        let shafts = PowerNetwork::explore(pos, &content.power, &yard);
        let mut network = Network::new(shafts.unwrap(), &chunks, &content);
        let idle = network.pace(&[0], pos.column(), None);
        assert_eq!(format!("{:.1} {:.1}", idle.gives, idle.takes), "0.0 0.0");
        network.engines[0].state = EngineState::Working;
        let mut told: Option<ShaftPace> = None;
        for (rpm, target, state) in [
            (9., 20., EngineState::Starting),
            (14.9, 20., EngineState::Starting),
            (15.01, 20., EngineState::Working),
            (14.99, 5., EngineState::Slow),
        ] {
            (network.rpm, network.balance.speed) = (rpm, target);
            let pace = network.pace(&[0], pos.column(), told.as_ref());
            assert_eq!(pace.engines[0].state, state, "{rpm}");
            assert_eq!(pace.rpm >= 15., rpm >= 15., "{rpm}");
            told = Some(pace);
        }
    }

    /// Whoever could shift now, or no longer, learns of it at once, even beside a faster shaft on
    /// which nobody can.
    #[test]
    fn every_lever_counts_for_itself() {
        let content = Harness::pack();
        let mut chunks = ChunkMap::default();
        let first = BlockPos(IVec3::new(8, 200, 8));
        let air = Chunk::uniform(BlockId::AIR);
        chunks.0.insert(ChunkPos(IVec3::new(0, 6, 0)), air);
        for (z, code) in ["gearbox-high", "gearbox"].into_iter().enumerate() {
            let pos = BlockPos(first.0 - IVec3::Z * z as i32);
            let chunk = chunks.0.get_mut(&pos.chunk()).unwrap();
            let block = content.blocks.id(&format!("base:{code}")).unwrap();
            chunk.set_environment(pos.local(), block);
        }
        let yard = Yard {
            chunks: &chunks,
            content: &content,
        };
        let shafts = PowerNetwork::explore(first, &content.power, &yard);
        let mut network = Network::new(shafts.unwrap(), &chunks, &content);
        assert_eq!(network.shafts.nodes.len(), 2);
        let column = first.column();
        for speeds in [[3.01, 2.99], [2.99, 3.01]] {
            let mut told = None;
            for rpm in speeds {
                network.rpm = rpm;
                let pace = network.pace(&[0, 1], column, told.as_ref());
                assert!((pace.rpm - rpm).abs() < 1e-6, "{speeds:?}");
                told = Some(pace);
            }
        }
    }
}
