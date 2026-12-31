//! Tell what a furnace for steel lacks, what bakes in it, and what glowing steel is ready for.
use bevy::math::IVec3;
use voxelith_core::{
    Face, Hot, ItemStack, MasonryFlaw, Quality, Quench, QuenchStop, Retort,
    RetortSpot, RetortStop, Temper,
};
use voxelith_protocol::ForgeWork;

use super::{Insight, Label};
use crate::{i18n::Locale, interaction::Aim};

/// What water would do to the steel in the hand right now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::hud) struct Dip {
    /// The rounded heat, only for the text.
    pub(super) degrees: u16,
    pub(super) water: Result<Quench, QuenchStop>,
}

impl Label<'_> {
    /// Tell where in the furnace a cell is, so many steps from the middle. A cell beside a corner
    /// belongs to the wall that is farther away.
    pub(super) fn place(&self, step: IVec3) -> String {
        let text = |key: &str| self.locale.text(key).to_owned();
        let layer = text(match step.y {
            0 => "retort.layer0",
            1 => "retort.layer1",
            _ => "retort.layer2",
        });
        let along = |step: IVec3| {
            let side = Face::ALL.into_iter().find(|it| it.normal() == step)?;
            Some(text(&format!("retort.short.{side:?}").to_lowercase()))
        };
        let far = step.abs();
        let step = step.signum();
        let sides = [step.with_x(0).with_y(0), step.with_z(0).with_y(0)];
        let side = match sides.map(along) {
            [Some(a), Some(b)] if far.x != far.z => {
                let (a, b) = if far.z > far.x { (a, b) } else { (b, a) };
                self.locale.format("retort.beside", &[("a", a), ("b", b)])
            },
            [Some(a), Some(b)] => {
                self.locale.format("retort.corner", &[("a", a), ("b", b)])
            },
            [Some(a), None] | [None, Some(a)] => {
                self.locale.format("retort.edge", &[("a", a)])
            },
            [None, None] => text("retort.middle"),
        };
        let place = [("layer", layer), ("side", side)];
        self.locale.format("retort.place", &place)
    }

    /// Explain what is wrong with the furnace.
    fn flaw(&self, flaw: MasonryFlaw) -> String {
        match flaw {
            MasonryFlaw::Wall(step) => {
                let place = [("place", self.place(step))];
                self.locale.format(flaw.key(), &place)
            },
            _ => self.locale.text(flaw.key()).to_owned(),
        }
    }

    /// Describe a furnace for steel from either of its parts: what is wrong with it, what is in
    /// it, and what to do there next.
    pub(super) fn retort(&self, aim: &Aim) -> Option<Vec<String>> {
        let Aim::Retort {
            spot,
            lit,
            replica,
            flaw,
            ..
        } = *aim
        else {
            return None;
        };
        let (content, locale) = (self.content, self.locale);
        let text = |key| locale.text(key).to_owned();
        let def = content.fire.as_ref()?.retort?;
        let block = match spot {
            RetortSpot::Grate => def.cold,
            RetortSpot::Casket => def.casket,
        };
        let mut parts = vec![self.block(block)?];
        // The title stays bare until the replica arrives.
        let Some(pit) = replica else {
            return Some(parts);
        };
        let inside = pit.retort?;
        let name =
            |item| Some(locale.item(content.items.def(item)?).to_owned());
        if let Some(done) = inside.done(&def) {
            let mut args = vec![
                ("name", name(done.item)?),
                ("count", done.count.to_string()),
            ];
            let hot = match self.insight {
                Insight::Blooms(degrees) if degrees > Hot::COLD => {
                    Some(degrees)
                },
                _ => None,
            };
            let key = if hot.is_some() {
                "retort.done_hot"
            } else {
                "retort.done"
            };
            args.extend(hot.map(|it| ("degrees", it.to_string())));
            parts.push(locale.format(key, &args));
            let warning = hot.and_then(|it| self.too_hot(it));
            parts.push(warning.unwrap_or_else(|| text("retort.take")));
            return Some(parts);
        }
        // An open door only matters as soon as something burns, and what nobody sees only
        // before that.
        let flaw = flaw.filter(|it| match it {
            MasonryFlaw::Ajar => lit,
            MasonryFlaw::Unknown => !lit,
            _ => true,
        });
        parts.extend(flaw.map(|it| self.flaw(it)));
        if flaw.is_some_and(|it| it != MasonryFlaw::Ajar) && !lit {
            return Some(parts);
        }
        for stack in [inside.goods, inside.carbon].into_iter().flatten() {
            let args = [
                ("name", name(stack.item)?),
                ("count", stack.count.to_string()),
                ("most", def.batch.to_string()),
            ];
            parts.push(locale.format("retort.holds", &args));
        }
        parts.extend(self.baking(&inside, lit)?);
        if pit.fuel_minutes > 0 {
            let hours = Self::hours(pit.fuel_minutes);
            parts.push(locale.format("retort.burns", &hours));
        }
        if !lit && inside.sealed {
            parts.push(text(if pit.fuel_minutes > 0 {
                "retort.light"
            } else if inside.baked > 0. {
                "retort.paused"
            } else {
                "retort.stoke"
            }));
        }
        // The server knows more about the walls than a client that does not see them all.
        if lit && (flaw.is_some() || !inside.whole) {
            parts.push(text("retort.stopped"));
        }
        Some(parts)
    }

    /// Tell what the casket still needs, or for how long it has to bake.
    fn baking(&self, inside: &Retort, lit: bool) -> Option<Vec<String>> {
        let (content, locale) = (self.content, self.locale);
        let def = content.fire.as_ref()?.retort?;
        let count = |key: &str, count: u16| {
            locale.format(key, &[("count", count.to_string())])
        };
        let (charge, batches) = match inside.ready(&def, content) {
            Ok(ready) => ready,
            Err(RetortStop::Carbon(more)) => {
                return Some(vec![count("retort.carbon_more", more)]);
            },
            Err(RetortStop::Uneven(each)) => {
                return Some(vec![count("retort.uneven_by", each)]);
            },
            Err(stop) => return Some(vec![locale.text(stop.key()).to_owned()]),
        };
        if inside.sealed && (lit || inside.baked > 0.) {
            let left = self.span(inside.left(&def, content)?);
            return Some(vec![locale.format("retort.left", &[("time", left)])]);
        }
        let (item, made) = charge.output;
        let made = made * batches;
        let args = [
            ("time", self.span(charge.hours.into())),
            ("name", locale.item(content.items.def(item)?).to_owned()),
            ("count", made.to_string()),
        ];
        let takes = locale.format("retort.takes", &args);
        let next = (!inside.sealed)
            .then(|| locale.text(RetortStop::Unsealed.key()).to_owned());
        Some([takes].into_iter().chain(next).collect())
    }

    /// Tell how hot the steel in the hand is, and whether water is good for it now.
    pub(super) fn glowing(&self) -> Option<Vec<String>> {
        let Insight::Dip(dip) = self.insight else {
            return None;
        };
        let bags = &self.player.inventory;
        let held = bags.held(bags.main_hand())?;
        let mut parts = vec![self.locale.stack(held, self.content)?];
        parts.extend(self.dip(held, dip));
        Some(parts)
    }

    /// Tell what water would do to a hot piece.
    pub(super) fn dip(&self, held: &ItemStack, dip: Dip) -> Vec<String> {
        let text = |key| self.locale.text(key).to_owned();
        let shown = [("degrees", dip.degrees.to_string())];
        let mut parts = vec![self.locale.format("forge.degrees", &shown)];
        let temper = held.quality.temper().unwrap_or_default();
        let [ease, most] = Temper::EASE;
        let cools = held.hot.is_some_and(|it| {
            (ease..=most).contains(&{ it.degrees }) && temper.stress > 0
        });
        match dip.water {
            _ if cools => parts.push(text("quench.easing")),
            Err(stop) => parts.push(text(stop.key())),
            Ok(Quench { risk, .. }) => {
                parts.push(text("quench.window"));
                parts.push(self.risk(risk));
            },
        }
        parts
    }

    /// Tell how likely the next dip cracks a piece.
    fn risk(&self, percent: u8) -> String {
        let risk = [("percent", percent.to_string())];
        self.locale.format("quality.risk", &risk)
    }

    /// Tell what somebody can do with a head in the coals of a forge, by what the server knows
    /// about its heat.
    pub(super) fn heated(
        &self,
        work: &ItemStack,
        forge: &ForgeWork,
        lit: bool,
    ) -> Vec<String> {
        let Some(def) = self.content.items.def(work.item) else {
            return Vec::new();
        };
        let temper = work.quality.temper();
        let Some(temper) = temper.filter(|_| self.content.hardens(def)) else {
            return Vec::new();
        };
        let mut parts = Vec::new();
        if forge.dips {
            parts.push(self.locale.text("quench.window").to_owned());
            parts.push(self.risk(temper.risk()));
        } else if temper.stress > 0 && forge.eases {
            // In dead coals it cools down as it does in the hand.
            let key = if lit { "quench.ease" } else { "quench.easing" };
            parts.push(self.locale.text(key).to_owned());
        }
        parts
    }
}

impl Locale<'_> {
    /// List what water has made of a piece for its tooltip: the gains, the dips and the risk.
    pub(crate) fn temper(
        &self,
        quality: Quality,
        is_tool: bool,
    ) -> Vec<String> {
        let Quality::Fine(temper) = quality else {
            return Vec::new();
        };
        let percent = |key: &str, share: u8| {
            let args = [("percent", share.to_string())];
            (share > 0).then(|| self.format(key, &args))
        };
        let gains = [
            percent("quality.fine_uses", temper.endurance()),
            percent("quality.fine_power", temper.power()),
        ];
        let gains: Vec<_> = gains.into_iter().flatten().collect();
        let mut lines = Vec::new();
        if !gains.is_empty() {
            let args = [("lines", gains.join(" · "))];
            lines.push(self.format("quality.fine", &args));
        }
        // Nobody puts a finished tool into the water any more.
        if is_tool {
            return lines;
        }
        if temper.dips() > 0 {
            let args = [
                ("count", temper.dips().to_string()),
                ("most", Temper::MOST.to_string()),
            ];
            lines.push(self.format("quality.dips", &args));
        }
        if temper.coated {
            lines.push(self.text("quality.coated").to_owned());
        }
        if temper.dips() < Temper::MOST {
            lines.extend(percent("quality.risk", temper.risk()));
            if temper.stress > 0 {
                let args = [("count", temper.stress.to_string())];
                lines.push(self.format("quality.stress", &args));
            }
        }
        lines
    }
}
