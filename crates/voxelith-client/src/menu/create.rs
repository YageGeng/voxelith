use super::{
    Field, Form, MenuAction, MenuScreen, SessionRequest, SliderKind, Toggle,
    Worlds,
    widgets::{Controls, Pick},
};
use crate::{i18n::Locale, ui::Style};
use bevy::prelude::*;
use voxelith_climate::CalendarConfig;
use voxelith_core::GameMode;
use voxelith_server::{Catalog, DeathPenalty, WorldRules};

impl MenuScreen {
    /// Suggest the name in the player's language, which the save then keeps.
    const DEFAULT_NAME: &str = "create.default_name";

    /// Reuse the listed names for both the initial suggestion and final submission.
    pub(super) fn create(
        mut commands: Commands<'_, '_>,
        controls: Controls<'_>,
        worlds: Res<'_, Worlds>,
        locale: Locale<'_>,
    ) {
        let name = worlds.unique_name(locale.text(Self::DEFAULT_NAME));
        let font = &controls.font;
        Self::Create.page(
            &mut commands,
            false,
            MenuScreen::CREATE_WIDTH,
            |panel| {
                font.heading(panel, "create.title");
                font.field(panel, "create.name", Field::Name, &name);
                font.field(panel, "create.seed", Field::Seed, "");
                for kind in [Toggle::Creative, Toggle::Keep, Toggle::Pvp] {
                    controls.toggle(panel, kind);
                }
                controls.seasons(panel);
                controls.picks(panel, "create.map", &Pick::MAPS);
                controls.picks(panel, "create.panning", &Pick::YIELDS);
                controls.picks(panel, "create.ore", &Pick::ORES);
                controls.toggle(panel, Toggle::Nodes);
                controls.toggle(panel, Toggle::Wear);
                for kind in [SliderKind::Day, SliderKind::Month] {
                    controls.slider(panel, kind);
                }
                font.actions(
                    panel,
                    &[
                        ("create.submit", MenuAction::Create, true),
                        ("menu.cancel", MenuAction::Back, true),
                    ],
                );
            },
        );
    }
}

impl Form<'_, '_> {
    /// Ignore surrounding whitespace without changing the text currently being edited.
    pub(super) fn text(&self, field: Field) -> String {
        self.fields
            .iter()
            .find(|(f, _)| **f == field)
            .map(|(_, editor)| editor.value().to_string().trim().to_owned())
            .unwrap_or_default()
    }

    /// Give text seeds a reproducible FNV-1a mapping independent of Rust's default hasher.
    fn seed(text: &str) -> i64 {
        if text.is_empty() {
            return fastrand::i64(..);
        }
        text.parse().unwrap_or_else(|_| {
            text.bytes().fold(0xcbf29ce484222325_u64, |hash, b| {
                (hash ^ u64::from(b)).wrapping_mul(0x100000001b3)
            }) as i64
        })
    }

    /// Freeze the widget values into one new-world request before leaving the page.
    #[expect(
        clippy::cast_sign_loss,
        reason = "The month slider uses the positive WorldRules range"
    )]
    pub(super) fn request(
        &self,
        worlds: &Worlds,
        catalog: &Catalog,
    ) -> SessionRequest {
        let name = self.text(Field::Name);
        let name = worlds.unique_name(if name.is_empty() {
            self.locale.text(MenuScreen::DEFAULT_NAME)
        } else {
            &name
        });
        let dir = catalog.new_folder(&name);
        let mut calendar = CalendarConfig::default();
        for (kind, value) in &self.sliders {
            match kind {
                SliderKind::Day => {
                    calendar.minutes_per_day = f64::from(value.0)
                },
                SliderKind::Month => calendar.days_per_month = value.0 as u32,
                _ => {},
            }
        }
        let checked =
            |kind| self.toggles.iter().any(|(t, on)| *t == kind && on);
        let mut creation = WorldRules::builder()
            .name(name)
            .seed(Self::seed(&self.text(Field::Seed)))
            .game_mode(if checked(Toggle::Creative) {
                GameMode::Creative
            } else {
                GameMode::Survival
            })
            .death_penalty(if checked(Toggle::Keep) {
                DeathPenalty::Keep
            } else {
                DeathPenalty::Drop
            })
            .pvp(checked(Toggle::Pvp))
            .nodes(checked(Toggle::Nodes))
            .wear(checked(Toggle::Wear))
            .calendar(calendar)
            .build();
        for (pick, style) in &self.picks {
            if *style == Style::Selected {
                match *pick {
                    Pick::Season(season) => creation.start_season = season,
                    Pick::Map(rule) => creation.map = rule,
                    Pick::Panning(rule) => creation.panning = rule,
                    Pick::Ore(rule) => creation.ore = rule,
                }
            }
        }
        SessionRequest {
            dir,
            creation: Some(creation),
        }
    }
}
