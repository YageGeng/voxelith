//! Tell how something turns, and what keeps it from doing so.
use voxelith_core::{
    BlockId, PartKind, PowerPart, SEA_LEVEL, SiteFlaw, Task, Trouble, WaterFlaw,
};
use voxelith_protocol::{EngineState, MillView, WheelView};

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
        let care = self.upkeep(news.block);
        let mut parts = match *aim {
            // Whatever is worn needs only one thing.
            Aim::Station { block, .. } if care.is_none() => {
                self.station(block)?
            },
            _ => vec![self.block(news.block)?],
        };
        parts.extend(care);
        parts.extend(news.mill.iter().flat_map(|mill| self.wind(mill)));
        parts.extend(news.wheel.iter().flat_map(|wheel| self.water(wheel)));
        // Whole numbers will do for everything that turns quickly.
        let write = |rpm: f32| {
            let digits = usize::from(rpm < 10.);
            format!("{rpm:.digits$}")
        };
        let rpm = write(news.rpm);
        parts.push(if let Some(front) = news.front.filter(|it| *it > 0.) {
            let args = [("rpm", rpm), ("front", write(front))];
            locale.format("power.gears", &args)
        } else if news.rpm > 0. {
            locale.format("power.speed", &[("rpm", rpm)])
        } else {
            locale.text("power.still").to_owned()
        });
        let part = self.content.power.part(news.block)?;
        parts.extend(self.load(news.strain, part.limit));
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
                    Task::Batches { tool: Some(_), .. } => "power.capped",
                    Task::Batches { .. } => "power.idle",
                    Task::Beats { .. } => "power.anvil",
                    Task::Blow => "power.draft",
                    // Pumps always tell what they miss.
                    Task::Lift { .. } => "power.idle",
                };
                parts.push(locale.text(key).to_owned());
            },
            (PartKind::Machine(_), Some(EngineState::Lacks(hitch))) => {
                parts.push(locale.text(hitch.key()).to_owned());
            },
            (PartKind::Machine(_), Some(EngineState::Starting)) => {
                parts.push(locale.text("power.starting").to_owned());
            },
            (PartKind::Machine(_), Some(EngineState::Cold)) => {
                parts.push(locale.text("power.cold").to_owned());
            },
            (PartKind::Machine(_), Some(EngineState::Slipping)) => {
                parts.push(locale.text("power.slipping").to_owned());
            },
            (PartKind::Gearbox { .. }, _) => {
                let gear = [("gear", part.gear().unwrap_or_default())];
                parts.push(locale.format("power.gear", &gear));
            },
            (PartKind::Freewheel { loose: true }, _) => {
                parts.push(locale.text("power.loose").to_owned());
            },
            (PartKind::Governor { set: true }, _) => {
                parts.push(locale.text("power.governed").to_owned());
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
        if self.content.power.shifted(news.block).is_some() {
            let turns = news.rpm >= PowerPart::SHIFT;
            let key = if turns {
                "power.turning"
            } else {
                "power.shift"
            };
            parts.push(locale.text(key).to_owned());
        }
        if part.kind == PartKind::Pulley {
            parts.extend(self.strap(news));
        }
        // Whoever looks at the belt itself has just read that.
        let trouble = news
            .trouble
            .filter(|it| !(news.slips && matches!(it, Trouble::Slip(_))));
        parts.extend(trouble.map(|it| {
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

    /// Tell how much something bears, in percent of its limit in N·m, and what is left of that.
    fn load(&self, strain: u8, limit: Option<f32>) -> Option<String> {
        let strained = ("strain", strain.to_string());
        // Nobody could tell the last few of so many N·m apart.
        let left = limit.map(|limit| {
            let left = limit * (1. - f32::from(strain) / 100.);
            (left / 50.).round() * 50.
        });
        let text = match left.filter(|left| *left > 0.) {
            Some(left) => {
                let left = ("left", left.to_string());
                self.locale.format("power.margin", &[strained, left])
            },
            None => self.locale.format("power.load", &[strained]),
        };
        (strain > 0).then_some(text)
    }

    /// Tell what goes around a pulley and what that bears, or how to hang something up there.
    fn strap(&self, news: &ShaftNews) -> Vec<String> {
        let locale = self.locale;
        let Some(strap) = news.strap else {
            return vec![locale.text("strap.off").to_owned()];
        };
        let def = self.content.items.def(strap.item);
        let name = def.map_or("", |def| locale.item(def)).to_owned();
        let key = if news.slips {
            "strap.slips"
        } else {
            "strap.on"
        };
        let mut parts = vec![locale.format(key, &[("name", name)])];
        parts.extend(self.load(news.pull, Some(strap.limit)));
        // A new one takes the place of a worn one right away.
        let fresh = self.content.straps.fresh(strap.item);
        parts.extend(fresh.and_then(|item| {
            let name = locale.item(self.content.items.def(item)?);
            let name = [("name", name.to_owned())];
            Some(locale.format("strap.worn", &name))
        }));
        parts
    }

    /// Tell what is wrong with a part that is worn, dirty or below snow, and what to do about it.
    fn upkeep(&self, block: BlockId) -> Option<String> {
        let power = &self.content.power;
        power.mended(block)?;
        let key = match power.part(block)?.kind {
            PartKind::Rotor(_) if power.is_snowy(block) => "care.snow",
            PartKind::Rotor(_) => "care.sails",
            PartKind::Wheel(_) => "care.wheel",
            _ => "care.bearing",
        };
        Some(self.locale.text(key).to_owned())
    }

    /// Tell what the water does at a wheel, and what costs it the most.
    fn water(&self, wheel: &WheelView) -> Vec<String> {
        let locale = self.locale;
        let site = wheel.site;
        let kw = [("kw", format!("{:.1}", wheel.kw))];
        let key = if site.over {
            "water.over"
        } else {
            "water.under"
        };
        let speed = (wheel.kw > 0.).then(|| locale.format(key, &kw));
        let flaw = site.flaw().map(|flaw| {
            let value = match flaw {
                WaterFlaw::Shared => site.sharers.to_string(),
                WaterFlaw::Low => format!("{:.0}", site.level * 100.),
                _ => String::new(),
            };
            locale.format(flaw.key(), &[("value", value)])
        });
        speed.into_iter().chain(flaw).collect()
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
