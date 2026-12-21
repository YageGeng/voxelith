//! Player-facing text resolved by key in the language chosen in the settings.
use std::sync::LazyLock;

use bevy::{ecs::system::SystemParam, prelude::*, ui::UiSystems};
use voxelith_core::{ItemDef, Translations};

use crate::{
    ClientContent, Settings,
    input::{Action, Facts, Keymap},
};

/// Install the texts independently of menus and gameplay, which both display them.
pub(crate) struct I18nPlugin;

impl Plugin for I18nPlugin {
    /// Fill labels after every page or HUD change but before the same frame is laid out.
    fn build(&self, app: &mut App) {
        app.init_resource::<Lang>().add_systems(
            PostUpdate,
            LocalizedText::refresh.before(UiSystems::Content),
        );
    }
}

/// Every installed text, or only the embedded interface texts until the packs are loaded.
#[derive(Resource, Default)]
pub(crate) struct Lang(pub Translations);

/// Resolve texts against the current preference for labels built from live values.
#[derive(SystemParam)]
pub(crate) struct Locale<'w> {
    settings: Res<'w, Settings>,
    lang: Res<'w, Lang>,
    keymap: Res<'w, Keymap>,
}

impl Locale<'_> {
    /// Use the chosen language while the packs offer it, else the nearest to the system's.
    fn code(&self) -> &str {
        let chosen = self.settings.language.as_str();
        if self.lang.0.offers(chosen) {
            chosen
        } else {
            self.lang.0.closest(Self::system())
        }
    }

    /// Locale code requested by the desktop, such as `ja_jp` for `ja_JP.UTF-8`, read once.
    ///
    /// shortcut: reads only POSIX variables, so Windows and macOS start in English until the
    /// player picks a language. Query the platform locale once those builds ship.
    fn system() -> &'static str {
        static LOCALE: LazyLock<String> = LazyLock::new(|| {
            let lang = ["LC_ALL", "LC_MESSAGES", "LANG"].into_iter().find_map(
                |name| std::env::var(name).ok().filter(|v| !v.is_empty()),
            );
            // Drop the encoding and modifier: `zh_CN.UTF-8@pinyin` asks for `zh_cn`.
            let locale = lang
                .as_deref()
                .and_then(|lang| lang.split(['.', '@']).next())
                .unwrap_or(Translations::FALLBACK)
                .to_ascii_lowercase();
            tracing::info!("system language {lang:?} asks for {locale}");
            locale
        });
        &LOCALE
    }

    /// Whether cached labels may be stale. Other preference edits also report a change.
    pub(crate) fn is_changed(&self) -> bool {
        self.settings.is_changed() || self.lang.is_changed()
    }

    /// Show a missing key as itself, so gaps are visible rather than blank.
    pub(crate) fn text<'a>(&'a self, key: &'a str) -> &'a str {
        self.lang.0.get(self.code(), key).unwrap_or(key)
    }

    /// Replace each `{name}` of the text, whose order may differ between languages.
    ///
    /// `{key:action}` shows the current keys of an action in a container.
    pub(crate) fn format(&self, key: &str, args: &[(&str, String)]) -> String {
        let mut rest = self.text(key);
        let mut text = String::with_capacity(rest.len());
        // A single pass never expands braces that came from a value, such as a world name.
        while let Some((before, tail)) = rest.split_once('{')
            && let Some((name, after)) = tail.split_once('}')
        {
            text.push_str(before);
            if let Some((_, value)) = args.iter().find(|(n, _)| *n == name) {
                text.push_str(value);
            } else if let Some(action) = name
                .strip_prefix("key:")
                .and_then(|name| Action::try_from(name).ok())
            {
                text.push_str(&self.keys(action));
            } else {
                // Leave a mistyped placeholder visible, like a missing key.
                text.extend(["{", name, "}"]);
            }
            rest = after;
        }
        text.push_str(rest);
        text
    }

    /// Show the current keys of an action, such as `Ctrl+Q`.
    ///
    /// Only the help of the container screen names keys so far.
    fn keys(&self, action: Action) -> String {
        let Some(keys) = self.keymap.keys(action, Facts::HOVERING) else {
            return "—".into();
        };
        let label = |name: &str| {
            let text = self.lang.0.get(self.code(), &format!("key.{name}"));
            // Letters and function keys read the same in every language.
            text.map_or_else(|| name.to_uppercase(), Into::into)
        };
        keys.split('-').map(label).collect::<Vec<_>>().join("+")
    }

    /// Name an item, falling back to its code.
    pub(crate) fn item<'a>(&'a self, def: &'a ItemDef) -> &'a str {
        self.lang.0.item_name(self.code(), def)
    }
}

/// Pair item definitions with the language used to name them.
#[derive(SystemParam)]
pub(crate) struct ItemNames<'w> {
    pub(crate) content: Res<'w, ClientContent>,
    pub(crate) locale: Locale<'w>,
}

/// A label that follows the current language, including while its page stays open.
#[derive(Component)]
#[require(Text)]
pub(crate) struct LocalizedText {
    key: &'static str,
    args: Vec<(&'static str, String)>,
}

impl From<&'static str> for LocalizedText {
    /// Show a fixed text without placeholders.
    fn from(key: &'static str) -> Self {
        Self {
            key,
            args: Vec::new(),
        }
    }
}

impl LocalizedText {
    /// Bind one placeholder to a value that does not depend on the language.
    pub(crate) fn with(mut self, name: &'static str, value: String) -> Self {
        self.args.push((name, value));
        self
    }

    /// Resolve new labels, or all of them after a preference edit, and write only real changes.
    fn refresh(
        locale: Locale<'_>,
        mut labels: Query<'_, '_, (Ref<'_, Self>, &mut Text)>,
    ) {
        let relabel = locale.is_changed();
        for (label, mut text) in &mut labels {
            if relabel || label.is_changed() {
                text.set_if_neq(Text(locale.format(label.key, &label.args)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Harness;
    use bevy::ecs::system::RunSystemOnce;
    use std::path::Path;
    use voxelith_core::BlockRegistry;

    impl Lang {
        /// Include the shipped item names, which the embedded interface texts lack.
        pub(crate) fn bundled() -> Self {
            let root = Path::new(BlockRegistry::BUNDLED_CONTENT);
            Self(Translations::load(root).unwrap())
        }
    }

    impl LocalizedText {
        /// Check that a displayed label has a text in the installed languages.
        pub(crate) fn resolves(&self, lang: &Lang) -> bool {
            lang.0.get(Translations::FALLBACK, self.key).is_some()
        }
    }

    /// Values are inserted verbatim and an unknown placeholder stays visible.
    #[test]
    fn format_expands_each_placeholder_once() {
        let mut app = Harness::base().0;
        let text = app
            .world_mut()
            .run_system_once(|locale: Locale<'_>| {
                let name = "{name} {x".to_owned();
                (
                    locale.format("worlds.delete_question", &[("name", name)]),
                    locale.format("unit.days", &[]),
                )
            })
            .unwrap();
        assert_eq!(text.0, "确定删除「{name} {x」？此操作无法撤销");
        assert_eq!(text.1, "{value} 天");
    }

    /// An open page follows the preference, and other edits leave its labels untouched.
    #[test]
    fn labels_follow_language_changes() {
        let mut app = Harness::base().0;
        let label =
            LocalizedText::from("unit.minutes").with("value", "5".into());
        let id = app.world_mut().spawn(label).id();
        for (language, expected) in [("zh_cn", "5 分钟"), ("en_us", "5 min")]
        {
            app.world_mut().resource_mut::<Settings>().language =
                language.into();
            app.update();
            assert_eq!(app.world().get::<Text>(id).unwrap().0, expected);
        }
        app.world_mut().clear_trackers();
        app.world_mut().resource_mut::<Settings>().fov = 90.;
        app.update();
        let text = app.world().entity(id).get_ref::<Text>().unwrap();
        assert!(!text.is_changed());
    }
}
