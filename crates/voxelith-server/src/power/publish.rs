//! Tell the clients how everything around them turns.
use std::collections::BTreeMap;

use bevy::prelude::*;
use bevy_replicon::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::ColumnPos;
use voxelith_protocol::{
    EngineView, MillView, ShaftPace, ShaftPart, ShaftParts,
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
        if self.shown.is_empty() {
            let mut columns = BTreeMap::<_, Vec<_>>::new();
            for (place, node) in self.shafts.nodes.iter().enumerate() {
                let column = node.pos.column();
                let places = columns.entry(column.to_array()).or_default();
                places.push(place);
            }
            self.shown = columns
                .into_values()
                .filter_map(|places| {
                    let first = self.shafts.nodes.get(*places.first()?)?;
                    let column = first.pos.column();
                    let pace = self.pace(&places, column, None);
                    let parts = ShaftParts {
                        network: number,
                        parts: self.parts(&places),
                    };
                    let place = Landmark(column);
                    let replica = (Replicated, parts, pace.clone(), place);
                    Some(
                        Shown::builder()
                            .entity(commands.spawn(replica).id())
                            .column(column)
                            .places(places)
                            .pace(pace)
                            .build(),
                    )
                })
                .collect();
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

    /// Copy what clients need to draw some parts.
    fn parts(&self, places: &[usize]) -> Vec<ShaftPart> {
        let parts = places.iter().filter_map(|&at| {
            let node = self.shafts.nodes.get(at)?;
            let part = ShaftPart::builder().pos(node.pos).turn(node.turn);
            let part = part.block(*self.blocks.get(at)?);
            Some(part.from(node.from).sides(node.sides).build())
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
        let steady = |new: f32, old: Option<f32>| {
            let old = old.filter(|old| (new - old).abs() < 0.02 * old.abs());
            old.unwrap_or(new)
        };
        let strain = places.iter().map(|&at| {
            let share = self.balance.strain.get(at).copied();
            // Steps of five, but never a hundred for a little more than that. A mill that
            // only runs free has nothing but the rest of a sum.
            let steps = share.filter(|&it| it > 0.002).unwrap_or(0.) * 20.;
            (steps.ceil() * 5.).min(250.) as u8
        });
        let mills = self.mills.iter().filter(|it| it.pos.column() == column);
        let mills = mills.filter_map(|mill| {
            let known = old.into_iter().flat_map(|old| &old.mills);
            let known = known.clone().find(|it| it.pos == mill.pos);
            let wind = steady(mill.wind, known.map(|it| it.wind));
            let view = MillView::builder().pos(mill.pos).wind(wind);
            Some(view.site(mill.site?).build())
        });
        let engines = self.engines.iter();
        let engines = engines.filter(|it| it.pos.column() == column);
        let engines = engines.map(|it| EngineView {
            pos: it.pos,
            state: it.state,
        });
        ShaftPace::builder()
            .rpm(steady(self.rpm, old.map(|it| it.rpm)))
            .strain(strain.collect())
            .trouble(self.trouble)
            .mills(mills.collect())
            .engines(engines.collect())
            .build()
    }
}
