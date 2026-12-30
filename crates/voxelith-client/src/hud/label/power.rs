//! Tell how something turns, and what keeps it from doing so.
use voxelith_core::{PartKind, SEA_LEVEL, SiteFlaw, Task};
use voxelith_protocol::{EngineState, MillView};

use super::Label;
use crate::{interaction::Aim, shafts::ShaftNews};

impl Label<'_> {
    /// Name a part, tell its speed and its load, and then what is wrong with it. A hub also
    /// tells what the hands can do there.
    pub(super) fn shaft(
        &self,
        aim: &Aim,
        news: &ShaftNews,
    ) -> Option<Vec<String>> {
        let locale = self.locale;
        let mut parts = match *aim {
            Aim::Station { block, .. } => self.station(block)?,
            _ => vec![self.block(news.block)?],
        };
        parts.extend(news.mill.iter().flat_map(|mill| self.wind(mill)));
        // Whole numbers will do for everything that turns quickly.
        let rpm = if news.rpm < 10. {
            format!("{:.1}", news.rpm)
        } else {
            format!("{:.0}", news.rpm)
        };
        parts.push(if news.rpm > 0. {
            locale.format("power.speed", &[("rpm", rpm)])
        } else {
            locale.text("power.still").to_owned()
        });
        if news.strain > 0 {
            let strain = [("strain", news.strain.to_string())];
            parts.push(locale.format("power.load", &strain));
        }
        let part = self.content.power.part(news.block)?;
        match (part.kind, news.engine) {
            // It has let go of a shaft that is fast enough without it.
            (PartKind::Machine(machine), Some(EngineState::Slow))
                if news.rpm >= machine.least_rpm =>
            {
                parts.push(locale.text("power.heavy").to_owned());
            },
            (PartKind::Machine(machine), Some(EngineState::Slow)) => {
                let least = [("least", machine.least_rpm.to_string())];
                parts.push(locale.format("power.slow", &least));
            },
            (PartKind::Machine(machine), Some(EngineState::Idle)) => {
                let key = match machine.task {
                    Task::Batches { .. } => "power.idle",
                    Task::Beats { .. } => "power.anvil",
                };
                parts.push(locale.text(key).to_owned());
            },
            (PartKind::Machine(_), Some(EngineState::Cold)) => {
                parts.push(locale.text("power.cold").to_owned());
            },
            (PartKind::Clutch { open }, _) => {
                let key = if open { "power.close" } else { "power.open" };
                parts.push(locale.text(key).to_owned());
            },
            (PartKind::Brake { set }, _) => {
                let key = if set { "power.release" } else { "power.hold" };
                parts.push(locale.text(key).to_owned());
            },
            _ => {},
        }
        parts.extend(news.trouble.map(|it| {
            let place = it.place().filter(|_| self.places);
            let at = place.map(|at| {
                let [x, y, z] = at.0.to_array();
                format!("({x}, {y}, {z})")
            });
            let at = [("at", at.unwrap_or_default())];
            // Without the place its gap at the end is left.
            locale.format(it.key(), &at).trim_end().to_owned()
        }));
        Some(parts)
    }

    /// Tell the wind at a hub, and what costs it the most.
    fn wind(&self, mill: &MillView) -> Vec<String> {
        let locale = self.locale;
        let site = mill.site;
        let wind = [("wind", format!("{:.1}", mill.wind))];
        let mut parts = vec![locale.format("wind.speed", &wind)];
        parts.extend(site.flaw().map(|flaw| {
            let value = match flaw {
                SiteFlaw::Roofed => String::new(),
                SiteFlaw::Low => (site.height - SEA_LEVEL).to_string(),
                SiteFlaw::Hidden => {
                    format!("{:.0}", (1. - site.open) * 100.)
                },
                SiteFlaw::Crowded => site.crowd.to_string(),
            };
            locale.format(flaw.key(), &[("value", value)])
        }));
        parts
    }
}
