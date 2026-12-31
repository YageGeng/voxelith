//! Tell what a place does to the thing that stands there.
use voxelith_core::{BlockId, BlockPos, Climate, HiveStage, Room};

use super::{Insight, Label};
use crate::rooms::Place;

impl Label<'_> {
    /// Tell what a hive still lacks, or what a wild nest is good for.
    pub(super) fn hive(&self, block: BlockId) -> Option<Vec<String>> {
        let locale = self.locale;
        let bees = self.content.bees.as_ref()?;
        let mut parts = vec![self.block(block)?];
        if block == bees.wild {
            parts.push(locale.text("hive.wild").to_owned());
            return Some(parts);
        }
        // Nobody can tell before all the land around has arrived.
        let Insight::Meadow(meadow) = self.insight else {
            return Some(parts);
        };
        let empty = bees.stage(block) == Some(HiveStage::Empty);
        if empty && meadow.colonies == 0 {
            let reach = [("reach", bees.reach.x.to_string())];
            parts.push(locale.format("hive.alone", &reach));
            return Some(parts);
        }
        let flowers = [
            ("count", meadow.flowers.to_string()),
            ("need", meadow.need().to_string()),
        ];
        let key = if meadow.flowers < meadow.need() {
            "hive.few_flowers"
        } else if empty {
            "hive.swarms"
        } else {
            "hive.gathers"
        };
        parts.push(locale.format(key, &flowers));
        Some(parts)
    }

    /// Name a container and how fast food spoils there. A room that is no cellar tells why, and a
    /// hopper where it leads.
    pub(super) fn container(&self, block: BlockId) -> Option<Vec<String>> {
        let locale = self.locale;
        let mut parts = vec![self.block(block)?];
        if let Insight::Outlet(goal) = self.insight {
            let goal = goal.and_then(|goal| self.block(goal));
            parts.push(goal.map_or_else(
                || locale.text("hopper.nowhere").to_owned(),
                |goal| locale.format("hopper.into", &[("block", goal)]),
            ));
            return Some(parts);
        }
        // The climate can arrive after the terrain.
        let Insight::Keeping(keeping) = self.insight else {
            return Some(parts);
        };
        let at = |pos: BlockPos| {
            let [x, y, z] = pos.0.to_array();
            let place = self.places.then(|| format!("({x}, {y}, {z})"));
            ("at", place.unwrap_or_default())
        };
        let flaw = match keeping.place {
            Place::Elsewhere => None,
            Place::Cellar => Some(locale.text("cellar.yes").to_owned()),
            Place::Draft(gap) => {
                Some(locale.format("cellar.draft", &[at(gap)]))
            },
            Place::Large => {
                let limit = [("limit", Room::CELLAR.to_string())];
                Some(locale.format("cellar.large", &limit))
            },
            Place::Sunlight(window) => {
                Some(locale.format("cellar.sunlight", &[at(window)]))
            },
            Place::Wall(face, block, pos) => {
                let side = locale.text(face.key());
                let args = [
                    ("side", side.to_owned()),
                    ("block", self.block(block)?),
                    at(pos),
                ];
                Some(locale.format("cellar.wall", &args))
            },
        };
        // Without the place its gap at the end is left.
        parts.extend(flaw.map(|flaw| flaw.trim_end().to_owned()));
        parts.push(keeping.rate.words(locale));
        Some(parts)
    }

    /// Tell whether a cutting likes the place, or else why it will die.
    pub(super) fn cutting(&self, block: BlockId) -> Option<Vec<String>> {
        let locale = self.locale;
        let Insight::Cutting { climate, days } = self.insight else {
            return None;
        };
        let days = [("days", days.to_string())];
        let mut parts = vec![self.block(block)?];
        let reason = match climate {
            Climate::Suitable => {
                parts.push(locale.format("cutting.grows", &days));
                return Some(parts);
            },
            Climate::TooCold => "cutting.too_cold",
            Climate::TooHot => "cutting.too_hot",
            Climate::TooDry => "cutting.too_dry",
        };
        parts.push(locale.text(reason).to_owned());
        parts.push(locale.format("cutting.withers", &days));
        Some(parts)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use bevy::prelude::*;
    use voxelith_core::{Face, MapRule, Meadow};

    use super::*;
    use crate::{
        ClientContent,
        hud::selection::{SelectionPanel, SelectionText},
        interaction::Aim,
        map::Chart,
        rooms::Keeping,
    };

    /// A container tells how fast its food spoils, and what is wrong with a cellar.
    #[test]
    fn container_label_text() {
        let mut app = SelectionPanel::selection_app();
        app.update();
        let blocks = &app.world().resource::<ClientContent>().0.blocks;
        let [vessel, planks] = ["storage-vessel", "planks"]
            .map(|code| blocks.id(&format!("base:{code}")).unwrap());
        let at = BlockPos(IVec3::new(-3, 60, 12));
        let sides = [
            ("屋顶", "above"),
            ("地面", "below"),
            ("北面", "to the north"),
            ("南面", "to the south"),
            ("东面", "to the east"),
            ("西面", "to the west"),
        ];
        let faces = [
            Face::Up,
            Face::Down,
            Face::North,
            Face::South,
            Face::East,
            Face::West,
        ];
        let walls = faces.into_iter().zip(sides).map(|(face, (zh, en))| {
            (
                Some(Place::Wall(face, planks, at)),
                format!(
                    "储物罐 · 不是地窖：{zh}是木板 (-3, 60, 12) · 腐烂 0.50×"
                ),
                en,
            )
        });
        let others = [
            (None, "储物罐", "Storage Vessel"),
            (
                Some(Place::Elsewhere),
                "储物罐 · 腐烂 0.50×",
                "Storage Vessel",
            ),
            (Some(Place::Cellar), "储物罐 · 地窖 · 腐烂 0.50×", "Cellar"),
            (
                Some(Place::Draft(at)),
                "储物罐 · 不是地窖：漏风 (-3, 60, 12) · 腐烂 0.50×",
                "(-3, 60, 12)",
            ),
            (
                Some(Place::Large),
                "储物罐 · 不是地窖：太大，每边最多 32 格 · 腐烂 0.50×",
                "too large",
            ),
            (
                Some(Place::Sunlight(at)),
                "储物罐 · 不是地窖：有阳光 (-3, 60, 12) · 腐烂 0.50×",
                "(-3, 60, 12)",
            ),
        ];
        let others = others.map(|(place, zh, en)| (place, zh.to_owned(), en));
        for (place, zh, en) in others.into_iter().chain(walls) {
            app.insert_resource(Aim::Container {
                pos: at,
                block: vessel,
            });
            let rate = 0.5.into();
            let keeping = place.map(|place| Keeping { rate, place });
            app.insert_resource(
                keeping.map_or(Insight::None, Insight::Keeping),
            );
            for language in ["zh_cn", "en_us"] {
                let world = app.world_mut();
                world.resource_mut::<crate::Settings>().language =
                    language.into();
                app.update();
                let world = app.world_mut();
                let mut label =
                    world.query_filtered::<&Text, With<SelectionText>>();
                let words = SelectionPanel::words(label.single(world).unwrap());
                if language == "zh_cn" {
                    assert_eq!(words, zh);
                } else {
                    assert!(words.contains(en), "{words}");
                }
            }
        }
    }

    /// A world without coordinates still tells what is wrong with a cellar, but not where.
    #[test]
    fn plain_worlds_hide_the_place_of_a_flaw() {
        let mut app = SelectionPanel::selection_app();
        app.insert_resource(Chart::from(MapRule::Plain));
        app.update();
        let blocks = &app.world().resource::<ClientContent>().0.blocks;
        let [block, planks] = ["storage-vessel", "planks"]
            .map(|code| blocks.id(&format!("base:{code}")).unwrap());
        let pos = BlockPos(IVec3::new(-3, 60, 12));
        for (place, zh, en) in [
            (Place::Draft(pos), "不是地窖：漏风", "Not a cellar: gap"),
            (
                Place::Sunlight(pos),
                "不是地窖：有阳光",
                "Not a cellar: sunlight",
            ),
            (
                Place::Wall(Face::Up, planks, pos),
                "不是地窖：屋顶是木板",
                "Not a cellar: Planks above",
            ),
        ] {
            app.insert_resource(Aim::Container { pos, block });
            let rate = 0.5.into();
            app.insert_resource(Insight::Keeping(Keeping { rate, place }));
            for (language, expected) in [("zh_cn", zh), ("en_us", en)] {
                let world = app.world_mut();
                let mut settings = world.resource_mut::<crate::Settings>();
                settings.language = language.into();
                app.update();
                let words = SelectionPanel::shown(&mut app);
                let parts: Vec<_> = words.split(" · ").collect();
                assert_eq!(parts[1], expected);
            }
        }
    }

    /// A cutting tells its days, and what is wrong with the place, in either language.
    #[test]
    fn cutting_label_text() {
        let mut app = SelectionPanel::selection_app();
        app.update();
        let content = Arc::clone(&app.world().resource::<ClientContent>().0);
        let block = content.blocks.id("base:strawberry-cutting").unwrap();
        let mut label = app
            .world_mut()
            .query_filtered::<&Text, With<SelectionText>>();
        for (climate, days, zh, en) in [
            (
                Climate::Suitable,
                9,
                "野草莓插条 · 气候合适，约 9 天后长成",
                "Wild Strawberry Cutting · Suits the climate, grows up in about 9 d",
            ),
            (
                Climate::TooCold,
                12,
                "野草莓插条 · 这里太冷，活不了 · 约 12 天后枯死",
                "Wild Strawberry Cutting · Too cold here to survive · Withers in about 12 d",
            ),
            (
                Climate::TooHot,
                1,
                "野草莓插条 · 这里太热，活不了 · 约 1 天后枯死",
                "Wild Strawberry Cutting · Too hot here to survive · Withers in about 1 d",
            ),
            (
                Climate::TooDry,
                3,
                "野草莓插条 · 这里太干，活不了 · 约 3 天后枯死",
                "Wild Strawberry Cutting · Too dry here to survive · Withers in about 3 d",
            ),
        ] {
            for (language, expected) in [("zh_cn", zh), ("en_us", en)] {
                let world = app.world_mut();
                world.resource_mut::<crate::Settings>().language =
                    language.into();
                let pos = BlockPos(IVec3::ZERO);
                world.insert_resource(Aim::Cutting { pos, block });
                world.insert_resource(Insight::Cutting { climate, days });
                app.update();
                assert_eq!(
                    SelectionPanel::words(label.single(app.world()).unwrap()),
                    expected
                );
            }
        }
    }

    /// A hive tells what the bees still lack, and only a wild nest warns of its stings.
    #[test]
    fn hives_tell_what_they_lack() {
        let mut app = SelectionPanel::selection_app();
        app.update();
        let blocks = app.world().resource::<ClientContent>().0.blocks.clone();
        let id = |code: &str| blocks.id(&format!("base:{code}")).unwrap();
        let meadow = |flowers, colonies| Some(Meadow { flowers, colonies });
        let bees = "住着蜂的蜂箱";
        for (code, meadow, expected) in [
            ("skep", None, "蜂箱".to_owned()),
            ("skep", meadow(9, 0), "蜂箱 · 8 格内没有蜂群".into()),
            ("skep", meadow(7, 1), "蜂箱 · 花不够：7 / 8".into()),
            ("skep", meadow(8, 1), "蜂箱 · 等蜂住进来，花 8 / 8".into()),
            ("skep-bees", meadow(4, 0), format!("{bees} · 花不够：4 / 5")),
            (
                "skep-bees",
                meadow(6, 0),
                format!("{bees} · 正在攒蜜，花 6 / 5"),
            ),
            ("wild-beehive", None, "野蜂窝 · 拆开得蜜脾，会被蜇".into()),
        ] {
            app.insert_resource(Aim::Hive {
                pos: BlockPos(IVec3::ZERO),
                block: id(code),
            });
            app.insert_resource(meadow.map_or(Insight::None, Insight::Meadow));
            app.update();
            assert_eq!(SelectionPanel::shown(&mut app), expected, "{code}");
        }
    }
}
