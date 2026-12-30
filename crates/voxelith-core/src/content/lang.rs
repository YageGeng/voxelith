//! Display strings in flat `<locale>.json` maps from key to text.
//!
//! The game's own interface texts live in `assets/lang`. Each content pack names its blocks and
//! items in its `lang` directory.
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use super::{BlockDef, ContentError, ItemDef, PackLoader};

/// Display strings of the game and its installed packs in every language.
#[derive(Clone, Debug)]
pub struct Translations {
    /// Texts by key, per lowercase locale code such as `en_us`.
    locales: BTreeMap<String, HashMap<String, String>>,
}

impl Default for Translations {
    /// Embed the interface texts so the failure page stays readable without any content on disk.
    fn default() -> Self {
        let locales = [
            ("en_us", include_str!("../../../../assets/lang/en_us.json")),
            ("zh_cn", include_str!("../../../../assets/lang/zh_cn.json")),
        ]
        .map(|(code, json)| {
            let table = serde_json::from_str(json)
                .expect("embedded language files are valid");
            (code.to_owned(), table)
        });
        Self {
            locales: locales.into(),
        }
    }
}

impl Translations {
    pub(super) const DIRECTORY: &str = "lang";
    /// Language consulted when the selected one lacks a key.
    pub const FALLBACK: &str = "en_us";
    /// Key holding a language's name written in that language.
    pub const NAME_KEY: &str = "language.name";

    /// Overlay each pack's language files on the interface texts in directory order, so later
    /// packs win.
    pub fn load(content_root: &Path) -> Result<Self, ContentError> {
        let mut translations = Self::default();
        let packs = PackLoader::discover(content_root)?;
        for file in PackLoader::files(&packs, Self::DIRECTORY)? {
            let table: HashMap<String, String> = file.read()?;
            let code = file
                .path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .ok_or_else(|| {
                    file.invalid(".", "invalid language filename")
                })?;
            translations
                .locales
                .entry(code.to_owned())
                .or_default()
                .extend(table);
        }
        Ok(translations)
    }

    /// Text of `key` in `locale`, then in English, or `None` when neither defines it.
    pub fn get(&self, locale: &str, key: &str) -> Option<&str> {
        [locale, Self::FALLBACK].into_iter().find_map(|code| {
            self.locales.get(code)?.get(key).map(String::as_str)
        })
    }

    /// Whether `locale` itself has a text for `key`, without help from English.
    pub fn defines(&self, locale: &str, key: &str) -> bool {
        self.locales
            .get(locale)
            .is_some_and(|table| table.contains_key(key))
    }

    /// Keys of all texts that `locale` itself has.
    pub fn keys(&self, locale: &str) -> impl Iterator<Item = &str> {
        let table = self.locales.get(locale).into_iter();
        table.flat_map(HashMap::keys).map(String::as_str)
    }

    /// Item name in `locale`. Untranslated items show their code.
    pub fn item_name<'a>(&'a self, locale: &str, def: &'a ItemDef) -> &'a str {
        let kind = if def.block.is_some() { "block" } else { "item" };
        self.name(locale, kind, &def.code)
    }

    /// Block name in `locale`, also for the blocks that have no item.
    pub fn block_name<'a>(
        &'a self,
        locale: &str,
        def: &'a BlockDef,
    ) -> &'a str {
        self.name(locale, "block", def.family())
    }

    /// Trader name in `locale`, by the code of the profession.
    pub fn trader_name<'a>(&'a self, locale: &str, code: &'a str) -> &'a str {
        self.name(locale, "trader", code)
    }

    /// Derive the key of a definition from its code, which also stands in for a missing text.
    fn name<'a>(&'a self, locale: &str, kind: &str, code: &'a str) -> &'a str {
        self.get(locale, &Self::key(kind, code)).unwrap_or(code)
    }

    /// The one rule that turns a code such as `base:kiln` into a key such as `block.base.kiln`.
    pub fn key(kind: &str, code: &str) -> String {
        format!("{kind}.{}", code.replace(':', "."))
    }

    /// Whether `locale` is selectable. A file without a language name only overlays texts.
    pub fn offers(&self, locale: &str) -> bool {
        self.defines(locale, Self::NAME_KEY)
    }

    /// Selectable languages, ordered by code.
    pub fn languages(&self) -> impl Iterator<Item = &str> {
        self.locales
            .keys()
            .map(String::as_str)
            .filter(|code| self.offers(code))
    }

    /// The selectable locale nearest to `wanted`: itself, another region, else English.
    pub fn closest<'a>(&'a self, wanted: &'a str) -> &'a str {
        if self.offers(wanted) {
            return wanted;
        }
        // `zh_tw` reads `zh_cn` sooner than English.
        let language = wanted.split('_').next();
        self.languages()
            .find(|code| code.split('_').next() == language)
            .unwrap_or(Self::FALLBACK)
    }
}
