//! Tell how the animal under the crosshair or in the arms fares.
use voxelith_core::Sex;
use voxelith_protocol::AnimalCare;

use super::Label;
use crate::animals::{Arms, Sighted};

impl Label<'_> {
    /// Name an animal, and tell what a carcass within reach is good for.
    pub(super) fn animal(
        &self,
        sighted: Sighted,
        near: bool,
    ) -> Option<Vec<String>> {
        let locale = self.locale;
        let def = self.content.animals.def(sighted.species)?;
        let mut parts = vec![locale.text(&def.name_key()).to_owned()];
        if !sighted.grown {
            parts.push(locale.text("wildlife.young").to_owned());
        } else if def.husbandry.is_some() && !sighted.dead {
            let sex = match sighted.sex {
                Sex::Female => "wildlife.female",
                Sex::Male => "wildlife.male",
            };
            parts.push(locale.text(sex).to_owned());
        }
        if let Some(mut care) = sighted.care.filter(|_| !sighted.dead) {
            // Whoever leads it keeps the wool as well.
            care.shear &= !sighted.taken;
            parts.extend(self.care(care, near));
        }
        if sighted.dead {
            parts.push(locale.text("wildlife.carcass").to_owned());
            if near {
                parts.push(locale.text("wildlife.butcher").to_owned());
            }
        }
        Some(parts)
    }

    /// Tell how an animal fares that belongs to people, with what it lacks first.
    fn care(&self, care: AnimalCare, near: bool) -> Vec<String> {
        let locale = self.locale;
        let mut parts = Vec::new();
        if !care.kept {
            return parts;
        }
        let count = [("count", care.generation.to_string())];
        parts.push(locale.format("care.generation", &count));
        let percent = [("percent", care.weight.to_string())];
        parts.push(locale.format("care.weight", &percent));
        for (tells, key) in [
            (!care.fed, "care.hungry"),
            (!care.watered, "care.thirsty"),
            (care.ill, "care.ill"),
            (care.crowded, "care.crowded"),
            (care.foul, "care.foul"),
            (care.expecting, "care.expecting"),
            (care.milk, "care.milk"),
            (care.shear, "care.wool"),
            (care.led && near, "care.led"),
            (care.bell, "care.bell"),
        ] {
            if tells {
                parts.push(locale.text(key).to_owned());
            }
        }
        if let Some(days) = care.bald_days {
            let days = [("days", days.to_string())];
            parts.push(locale.format("care.shorn", &days));
        }
        parts
    }

    /// Tell what the arms are full with, for how long, and how to get rid of it.
    pub(in crate::hud) fn arms(&self, arms: &Arms) -> Option<Vec<String>> {
        let locale = self.locale;
        let carrying = arms.0.as_ref()?;
        let animals = &self.content.animals;
        let species = animals.id(&carrying.look.species);
        // Without the species in the pack, its code still tells more than nothing.
        let name = species.and_then(|id| animals.def(id)).map_or_else(
            || carrying.look.species.to_string(),
            |def| locale.text(&def.name_key()).to_owned(),
        );
        let seconds = carrying.seconds.to_string();
        Some(vec![
            locale.format("carry.animal", &[("animal", name)]),
            locale.format("carry.seconds", &[("seconds", seconds)]),
            locale.text("carry.set_down").to_owned(),
        ])
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU16;

    use bevy::prelude::*;
    use voxelith_core::Plenty;
    use voxelith_protocol::{Angler, Hook};

    use super::*;
    use crate::{
        ClientContent, fishing::OwnLine, hud::selection::SelectionPanel,
        interaction::Aim,
    };

    /// Animals show their names, and a carcass or a full pair of arms says what to do.
    #[test]
    fn animal_labels() {
        use voxelith_core::Sex;
        use voxelith_protocol::{AnimalLook, Carrying};
        let mut app = SelectionPanel::selection_app();
        app.update();
        let animals = &app.world().resource::<ClientContent>().0.animals;
        let species = animals.id("base:rabbit").unwrap();
        for (grown, dead, near, expected) in [
            (true, false, true, "兔 · 雌"),
            (false, false, true, "兔 · 幼崽"),
            (true, true, true, "兔 · 尸体 · 拿刀按住右键屠宰"),
            (true, true, false, "兔 · 尸体"),
        ] {
            let sighted = Sighted::builder()
                .entity(Entity::PLACEHOLDER)
                .species(species)
                .grown(grown)
                .dead(dead)
                .sex(Sex::Female)
                .build();
            app.insert_resource(Aim::Animal { sighted, near });
            app.update();
            assert_eq!(SelectionPanel::shown(&mut app), expected);
        }
        // Whoever keeps animals sees what they lack.
        let animals = &app.world().resource::<ClientContent>().0.animals;
        let species = animals.id("base:cow").unwrap();
        let care = AnimalCare::builder()
            .generation(2)
            .weight(85)
            .fed(true)
            .watered(true)
            .expecting(false)
            .milk(true);
        let fine = care.clone().kept(true).build();
        let poor = AnimalCare::builder()
            .generation(2)
            .weight(85)
            .kept(true)
            .fed(false)
            .watered(false)
            .expecting(true)
            .milk(false)
            .led(true)
            .bell(true)
            .build();
        let mut owned = care.clone().kept(true).build();
        let ill = care.clone().kept(true).ill(true);
        let ill = ill.crowded(true).foul(true).build();
        for (care, expected) in [
            (
                ill,
                "牛 · 雌 · 第 2 代 · 肥瘦 85% · 病了，停产 · 圈里太挤，容易生病 · 粪便太多，容易生病 · 可以挤奶",
            ),
            (care.build(), "牛 · 雌"),
            (fine, "牛 · 雌 · 第 2 代 · 肥瘦 85% · 可以挤奶"),
            (
                poor,
                "牛 · 雌 · 第 2 代 · 肥瘦 85% · 饿了 · 没水喝 · 快有小的了 · 牵着 · 挂着铃铛",
            ),
        ] {
            let sighted = Sighted::builder()
                .entity(Entity::PLACEHOLDER)
                .species(species)
                .grown(true)
                .dead(false)
                .sex(Sex::Female)
                .care(Some(care))
                .build();
            let near = true;
            app.insert_resource(Aim::Animal { sighted, near });
            app.update();
            assert_eq!(SelectionPanel::shown(&mut app), expected);
        }
        // Sheep tell when shears are of use, but not to those who do not lead them.
        let animals = &app.world().resource::<ClientContent>().0.animals;
        let species = animals.id("base:sheep").unwrap();
        for (shear, taken, days, expected) in [
            (true, false, 0, "羊 · 雄 · 第 2 代 · 肥瘦 85% · 可以剪毛"),
            (true, true, 0, "羊 · 雄 · 第 2 代 · 肥瘦 85%"),
            (
                false,
                false,
                300,
                "羊 · 雄 · 第 2 代 · 肥瘦 85% · 毛还要长 300 天",
            ),
        ] {
            (owned.milk, owned.shear) = (false, shear);
            owned.bald_days = NonZeroU16::new(days);
            let sighted = Sighted::builder()
                .entity(Entity::PLACEHOLDER)
                .species(species)
                .grown(true)
                .dead(false)
                .sex(Sex::Male)
                .taken(taken)
                .care(Some(owned))
                .build();
            app.insert_resource(Aim::Animal {
                sighted,
                near: true,
            });
            app.update();
            assert_eq!(SelectionPanel::shown(&mut app), expected);
        }
        // The line in the water matters more than whatever swims there.
        let items = &app.world().resource::<ClientContent>().0.items;
        let [dough, fish] =
            ["base:dough", "base:raw-fish"].map(|code| items.id(code).unwrap());
        for (plenty, hook, bites, expected) in [
            (
                Plenty::Many,
                Hook::Bait(dough),
                None,
                "鱼很多 · 钩上是面团 · 浮漂一沉就再按右键",
            ),
            (
                Plenty::Some,
                Hook::Robbed,
                None,
                "有些鱼 · 饵被吃了，收回来重新挂 · 浮漂一沉就再按右键",
            ),
            (Plenty::None, Hook::Bare, None, "这里没有鱼 · 钩是空的"),
            (Plenty::Few, Hook::Bare, Some(fish), "咬钩了，快按右键！"),
        ] {
            let line = Angler::builder()
                .float(bevy::math::DVec3::ZERO)
                .plenty(plenty)
                .hook(hook)
                .bites(bites);
            app.insert_resource(OwnLine(Some(line.build())));
            app.update();
            assert_eq!(SelectionPanel::shown(&mut app), expected);
        }
        app.insert_resource(OwnLine::default());
        let look = AnimalLook::builder()
            .species("base:rabbit".into())
            .sex(Sex::Male)
            .grown(true)
            .build();
        app.insert_resource(Aim::Other);
        app.insert_resource(Arms(Some(Carrying { look, seconds: 7 })));
        app.update();
        assert_eq!(
            SelectionPanel::shown(&mut app),
            "抱着兔 · 7 秒后挣脱 · 按右键放下，对准空陷阱可以关进去"
        );
    }
}
