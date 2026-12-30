//! What the prospecting pick in the hand is doing, and what it has found.
use bevy::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::{
    Amount, Findings, OreSign, ProspectMode, SampleFit, Samples, ToolKind,
};
use voxelith_protocol::{NewReading, ProspectNews, Welcome};

use crate::{
    ClientContent, ClientInventory, ClientSet,
    i18n::Locale,
    input::{Action, Keymap},
    map::Minimap,
    session::SessionResources,
    ui::{Shown, UiFont, palette},
};

pub(crate) struct ProspectingPlugin;

impl Plugin for ProspectingPlugin {
    /// Take the news in before anything shows them.
    fn build(&self, app: &mut App) {
        app.session_resource::<Prospecting>().add_systems(
            Update,
            (Prospecting::fade, Prospecting::follow)
                .chain()
                .in_set(ClientSet::Mirror),
        );
    }
}

/// The present use of a prospecting pick, with the last find of each.
#[derive(Resource, Debug, TypedBuilder)]
pub(crate) struct Prospecting {
    #[builder(default)]
    mode: ProspectMode,
    /// Whether this world lets anybody count the ore around a sample.
    #[builder(default = true)]
    nodes: bool,
    #[builder(default)]
    density: Option<NewReading>,
    #[builder(default)]
    node: Option<Vec<(String, Amount)>>,
    /// The last sample was in vain, because the land around it was missing.
    #[builder(default)]
    blind: bool,
    /// The seconds for which the last find stays on the screen, whatever the hand holds. The
    /// pick can have broken with this very sample.
    #[builder(default)]
    fresh: f32,
    /// The use that the last find belongs to.
    #[builder(default)]
    found: ProspectMode,
}

impl Default for Prospecting {
    /// Begin without any find.
    fn default() -> Self {
        Self::builder().build()
    }
}

impl From<&Welcome> for Prospecting {
    /// Follow the rules of the world.
    fn from(welcome: &Welcome) -> Self {
        Self::builder().nodes(welcome.nodes).build()
    }
}

impl Prospecting {
    const FRESH: f32 = 10.;

    /// The names of all steps from the poorest to the richest land.
    pub(crate) const LEVELS: [&str; OreSign::LEVELS as usize] = [
        "prospect.level_1",
        "prospect.level_2",
        "prospect.level_3",
        "prospect.level_4",
        "prospect.level_5",
    ];

    /// Tell whether this world lets anybody count the ore around a sample.
    pub(crate) fn has_nodes(&self) -> bool {
        self.nodes
    }

    /// Tell how the pick is used now.
    pub(crate) fn mode(&self) -> ProspectMode {
        self.mode
    }

    /// Go on to the other use, unless this world has only one.
    pub(crate) fn switch(&mut self) -> bool {
        if self.nodes {
            self.mode = self.mode.next();
        }
        self.nodes
    }

    /// Remember the last find of each use.
    fn follow(
        mut own: ResMut<'_, Self>,
        mut news: MessageReader<'_, '_, ProspectNews>,
    ) {
        for found in news.read() {
            own.blind = *found == ProspectNews::Blind;
            own.fresh = Self::FRESH;
            own.found = match found {
                ProspectNews::Density(reading) => {
                    own.density = Some(reading.clone());
                    ProspectMode::Density
                },
                ProspectNews::Node(ores) => {
                    own.node = Some(ores.clone());
                    ProspectMode::Node
                },
                ProspectNews::Blind => ProspectMode::Node,
            };
        }
    }

    /// Let the last find go after a while.
    fn fade(mut own: ResMut<'_, Self>, time: Res<'_, Time>) {
        if own.fresh > 0. {
            let left = (own.fresh - time.delta_secs()).max(0.);
            own.bypass_change_detection().fresh = left;
            if left == 0. {
                own.set_changed();
            }
        }
    }

    /// Name an ore by its code.
    pub(crate) fn ore(locale: &Locale<'_>, ore: &str) -> String {
        locale.text(&format!("ore.{ore}")).to_owned()
    }

    /// Name one of the steps from poor to rich.
    fn level(level: u8) -> &'static str {
        let known = Self::LEVELS.get(usize::from(level));
        known.copied().unwrap_or_default()
    }

    /// Write out everything that a whole reading tells about an ore.
    pub(crate) fn sign(locale: &Locale<'_>, sign: &OreSign) -> String {
        let args = [
            ("ore", Self::ore(locale, &sign.ore)),
            ("level", locale.text(Self::level(sign.level())).to_owned()),
            ("odds", format!("{:.1}", f64::from(sign.odds) / 10.)),
        ];
        locale.format("prospect.sign", &args)
    }

    /// Name an amount by its text key.
    fn amount(amount: Amount) -> &'static str {
        match amount {
            Amount::Trace => "prospect.trace",
            Amount::Little => "prospect.little",
            Amount::Medium => "prospect.medium",
            Amount::Much => "prospect.much",
            Amount::Plenty => "prospect.plenty",
        }
    }

    /// Write out the last find of the present use, line by line. Without a key there is no pick
    /// that could switch, and the last find of all shows.
    fn lines(&self, locale: &Locale<'_>, key: Option<String>) -> Vec<String> {
        let shown = if key.is_some() { self.mode } else { self.found };
        let mode = match shown {
            ProspectMode::Density => "prospect.density",
            ProspectMode::Node => "prospect.node",
        };
        let mode = ("mode", locale.text(mode).to_owned());
        let mut lines = vec![match key.filter(|_| self.nodes) {
            Some(key) => locale.format("prospect.title", &[mode, ("key", key)]),
            None => locale.format("prospect.only", &[mode]),
        }];
        match shown {
            ProspectMode::Density => {
                lines.extend(self.density_lines(locale));
            },
            ProspectMode::Node => match &self.node {
                _ if self.blind => {
                    lines.push(locale.text("prospect.blind").into());
                },
                None => lines.push(locale.text("prospect.node_idle").into()),
                Some(ores) if ores.is_empty() => {
                    lines.push(locale.text("prospect.node_none").into());
                },
                Some(ores) => lines.extend(ores.iter().map(|(ore, much)| {
                    let much = locale.text(Self::amount(*much)).to_owned();
                    let args =
                        [("ore", Self::ore(locale, ore)), ("amount", much)];
                    locale.format("prospect.around", &args)
                })),
            },
        }
        lines
    }

    /// Tell how far the samples have come, and what they say.
    fn density_lines(&self, locale: &Locale<'_>) -> Vec<String> {
        let Some(new) = &self.density else {
            return vec![locale.text("prospect.idle").into()];
        };
        let mut lines = Vec::new();
        match new.fit {
            SampleFit::Good => {},
            SampleFit::Near => {
                lines.push(locale.text("prospect.near").to_owned());
            },
            SampleFit::Far => lines.push(locale.text("prospect.far").into()),
        }
        lines.push(if new.is_whole() {
            let kept = if new.kept {
                "prospect.kept"
            } else {
                "prospect.whole"
            };
            locale.text(kept).to_owned()
        } else {
            let args = [
                ("count", new.samples.to_string()),
                ("most", Samples::WHOLE.to_string()),
            ];
            locale.format("prospect.progress", &args)
        });
        let (signs, nothing): (Vec<_>, _) = match &new.findings {
            Findings::Names(ores) => {
                let ores = ores.iter().map(|ore| Self::ore(locale, ore));
                (ores.collect(), "prospect.unclear")
            },
            Findings::Levels(ores) => {
                let ores = ores.iter().map(|(ore, level)| {
                    let level = locale.text(Self::level(*level));
                    format!("{}  {level}", Self::ore(locale, ore))
                });
                (ores.collect(), "prospect.unclear")
            },
            Findings::Whole(reading) => {
                let signs = reading.signs.iter();
                let signs = signs.map(|sign| Self::sign(locale, sign));
                (signs.collect(), "prospect.none")
            },
        };
        if signs.is_empty() {
            lines.push(locale.text(nothing).to_owned());
        }
        lines.extend(signs);
        lines
    }
}

/// The box below the small map that shows for as long as the pick is in the main hand.
#[derive(Component)]
pub(crate) struct ProspectPanel;

impl ProspectPanel {
    /// Lay out the empty box.
    pub(crate) fn bundle(font: &UiFont) -> impl Bundle + use<> {
        (
            Self,
            Text::default(),
            font.at(16.),
            TextColor(palette::TEXT),
            Node {
                position_type: PositionType::Absolute,
                top: px(Minimap::BELOW),
                right: px(Minimap::MARGIN),
                max_width: px(320),
                padding: UiRect::axes(px(12), px(8)),
                ..default()
            },
            BackgroundColor(palette::HUD.with_alpha(0.8)),
            Visibility::Hidden,
        )
    }

    /// Follow the hand, the news, the language and the key that switches.
    pub(crate) fn update(
        prospecting: Res<'_, Prospecting>,
        player: Res<'_, ClientInventory>,
        content: Res<'_, ClientContent>,
        (locale, keymap): (Locale<'_>, Res<'_, Keymap>),
        panel: Single<'_, '_, (&mut Text, &mut Visibility), With<Self>>,
    ) {
        if !prospecting.is_changed()
            && !player.is_changed()
            && !locale.is_changed()
            && !keymap.is_changed()
        {
            return;
        }
        let bags = &player.inventory;
        let held = bags.held(bags.main_hand());
        let tool = held.and_then(|it| it.usable_tool(&content.0.items));
        let holds = tool == Some(ToolKind::Prospector);
        let shows = holds || prospecting.fresh > 0.;
        let (mut text, mut visibility) = panel.into_inner();
        visibility.set_if_neq(Visibility::shown(shows));
        if shows {
            let key = holds.then(|| keymap.label(Action::SwitchMode, &locale));
            let lines = prospecting.lines(&locale, key);
            text.set_if_neq(Text(lines.join("\n")));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use bevy::{math::IVec2, time::TimeUpdateStrategy};
    use voxelith_core::{ItemStack, Reading};

    use super::*;
    use crate::{Settings, i18n::Lang, tests::Harness};

    impl Harness {
        /// Read the box below the small map while it is on the screen.
        fn finds(&mut self) -> Option<String> {
            self.0.update();
            let world = self.0.world_mut();
            let (text, visibility) = world
                .query_filtered::<(&Text, &Visibility), With<ProspectPanel>>()
                .single(world)
                .expect("one box");
            (*visibility != Visibility::Hidden).then(|| text.0.clone())
        }
    }

    /// The box tells every step of a reading, and what is around a sample, for as long as the
    /// pick is in the hand.
    #[test]
    fn the_box_follows_the_pick() {
        let mut session = Harness::bundled(None);
        session.0.insert_resource(Lang::bundled());
        let step = Duration::from_millis(250);
        session
            .0
            .insert_resource(TimeUpdateStrategy::ManualDuration(step));
        let world = session.0.world_mut();
        world.resource_mut::<Settings>().language = "zh_cn".into();
        assert_eq!(session.finds(), None);
        let content = &session.0.world().resource::<ClientContent>().0;
        let pick = content.items.id("base:copper-prospecting-pick").unwrap();
        let pick = ItemStack::fresh(pick, 1, content);
        session.player().inventory.hotbar[0] = pick;
        let title = "探矿镐：密度　[R] 切换\n";
        let idle = format!("{title}挖一块岩石，开始采样");
        assert_eq!(session.finds(), Some(idle.clone()));
        // Another key for the switch shows at once, although nothing else has changed.
        let keys = r#"[{"context": "world", "bindings": {"r": null, "j": "switch_mode"}}]"#;
        crate::input::Input::bind(&mut session.0, keys);
        let text = session.finds().unwrap();
        assert!(text.starts_with("探矿镐：密度　[J] 切换\n"), "{text}");
        session.0.insert_resource(Keymap::default());
        assert_eq!(session.finds(), Some(idle));
        let signs = [("native-copper", 85, 113), ("coal", 30, 81)];
        let signs = signs.map(|(ore, density, odds)| OreSign {
            ore: ore.into(),
            density,
            odds,
        });
        let whole = Reading {
            pos: IVec2::ZERO,
            signs: signs.into(),
        };
        for (samples, fit, kept, expected) in [
            (1, SampleFit::Good, false, "样本 1/3\n自然铜"),
            (
                1,
                SampleFit::Near,
                false,
                "离已有的样本太近，不算数\n样本 1/3\n自然铜",
            ),
            (
                2,
                SampleFit::Good,
                false,
                "样本 2/3\n自然铜  很高\n黑煤  低",
            ),
            (
                3,
                SampleFit::Good,
                true,
                "读数完整，已记到地图上\n自然铜  很高  11.3‰\n黑煤  低  8.1‰",
            ),
            (
                1,
                SampleFit::Far,
                false,
                "离第一个样本太远，从这块重新数\n样本 1/3\n自然铜",
            ),
        ] {
            let reading = NewReading::builder()
                .samples(samples)
                .fit(fit)
                .findings(Samples::reveal(samples, whole.clone()))
                .kept(kept)
                .build();
            let news = ProspectNews::Density(reading);
            session.0.world_mut().write_message(news);
            assert_eq!(session.finds(), Some(format!("{title}{expected}")));
        }
        assert!(session.0.world_mut().resource_mut::<Prospecting>().switch());
        let title = "探矿镐：节点　[R] 切换\n";
        for (ores, expected) in [
            (None, "挖一块岩石，数一数附近的矿"),
            (Some(vec![]), "附近没有矿"),
            (
                Some(vec![
                    ("native-copper".to_owned(), Amount::Medium),
                    ("quartz".to_owned(), Amount::Trace),
                ]),
                "自然铜  中等\n石英  微量",
            ),
        ] {
            if let Some(ores) = ores {
                let news = ProspectNews::Node(ores);
                session.0.world_mut().write_message(news);
            }
            assert_eq!(session.finds(), Some(format!("{title}{expected}")));
        }
        let news = ProspectNews::Blind;
        session.0.world_mut().write_message(news);
        let blind = "附近的地还没加载好，等一下再挖";
        assert_eq!(session.finds(), Some(format!("{title}{blind}")));
        // Whatever the last use of a pick has found stays for a while. Nothing switches then,
        // and an earlier change of the use does not hide the find.
        assert!(session.0.world_mut().resource_mut::<Prospecting>().switch());
        session.player().inventory.hotbar[0] = None;
        let last = format!("探矿镐：节点\n{blind}");
        assert_eq!(session.finds(), Some(last));
        for _ in 0..50 {
            session.0.update();
        }
        assert_eq!(session.finds(), None);
    }
}
