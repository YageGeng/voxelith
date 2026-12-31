//! Tell what a walled kiln lacks, how hot it gets, and what stands in it.
use voxelith_core::{Chamber, Dome, DomeDef, MasonryFlaw};

use super::Label;
use crate::interaction::Aim;

impl Label<'_> {
    /// Describe a walled kiln from its hearth: what is wrong with it, what it fires, and what to
    /// do there next.
    pub(super) fn dome(&self, aim: &Aim) -> Option<Vec<String>> {
        let Aim::Dome {
            lit,
            replica,
            flaw,
            chamber,
            ..
        } = *aim
        else {
            return None;
        };
        let locale = self.locale;
        let def = self.content.fire.as_ref()?.dome?;
        let mut parts = vec![self.block(def.cold)?];
        // The title stays bare until the replica arrives.
        let Some(pit) = replica else {
            return Some(parts);
        };
        let inside = pit.dome?;
        // Neither the walls nor the coal matter to it any more.
        if inside.fired.is_some() {
            parts.push(locale.text("dome.done").to_owned());
            return Some(parts);
        }
        // An open door only matters as soon as something burns, and what nobody sees only
        // before that.
        let flaw = flaw.filter(|it| match it {
            MasonryFlaw::Ajar => lit,
            MasonryFlaw::Unknown => !lit,
            _ => true,
        });
        parts.extend(flaw.map(|it| match it {
            MasonryFlaw::Wall(step) => {
                locale.format("dome.wall_at", &[("place", self.place(step))])
            },
            _ => locale.text(it.key()).to_owned(),
        }));
        if flaw.is_some_and(|it| it != MasonryFlaw::Ajar) && !lit {
            return Some(parts);
        }
        if inside.heat > 0 && pit.fuel_minutes > 0 {
            let mut args = Self::hours(pit.fuel_minutes).to_vec();
            args.push(("degrees", inside.heat.to_string()));
            parts.push(locale.format("dome.burns", &args));
        }
        parts.extend(self.wares((&inside, &def), chamber, lit));
        if !lit && (chamber.ready > 0 || pit.fuel_minutes == 0) {
            let key = if pit.fuel_minutes > 0 {
                "dome.light"
            } else {
                "dome.stoke"
            };
            parts.push(locale.text(key).to_owned());
        }
        // Nobody wants to find that out after the fire has gone out.
        let minutes = f64::from(pit.fuel_minutes);
        let short = inside.left(&def) - minutes / 60.;
        if chamber.ready > 0 && minutes > 0. && short > 0. {
            let more = [("time", self.span(short.max(0.1)))];
            parts.push(locale.format("dome.short", &more));
        }
        // The server knows more about the walls than a client that does not see them all.
        if lit && (flaw.is_some() || !inside.whole) {
            parts.push(locale.text("retort.stopped").to_owned());
        }
        Some(parts)
    }

    /// Tell what stands in the chamber, and for how long it has to stay in there.
    fn wares(
        &self,
        (inside, def): (&Dome, &DomeDef),
        chamber: Chamber,
        lit: bool,
    ) -> Vec<String> {
        let locale = self.locale;
        let count = |count: u16| ("count", count.to_string());
        let mut parts = Vec::new();
        if inside.heat == 0 {
            // Nobody knows yet what the coal will be good for.
            let raw = chamber.ready + chamber.cool;
            parts.push(if raw > 0 {
                locale.format("dome.raw", &[count(raw)])
            } else {
                locale.text("dome.empty").to_owned()
            });
            return parts;
        }
        if chamber.ready > 0 {
            let time = if lit || inside.baked > 0. {
                inside.left(def)
            } else {
                def.hours.into()
            };
            let args = [count(chamber.ready), ("time", self.span(time))];
            parts.push(locale.format("dome.fires", &args));
        }
        if let Some(needs) = chamber.needs {
            let args = [count(chamber.cool), ("degrees", needs.to_string())];
            parts.push(locale.format("dome.colder", &args));
        }
        if chamber.ready + chamber.cool == 0 {
            parts.push(locale.text("dome.empty").to_owned());
        }
        parts
    }
}
