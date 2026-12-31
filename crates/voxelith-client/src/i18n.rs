//! Player-facing text resolved by key in the language chosen in the settings.
use std::{
    borrow::Cow,
    f64::consts::{FRAC_PI_4, TAU},
    sync::LazyLock,
};

use bevy::{ecs::system::SystemParam, math::DVec2, prelude::*, ui::UiSystems};
use voxelith_core::{
    Blend, BlockDef, Content, FoodCategory, Garment, GarmentSlot, Gear,
    ItemDef, ItemId, ItemStack, MixError, Nourishment, PlainFood, Translations,
};

use crate::{ClientContent, Settings};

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

impl Lang {
    /// The directions from the north on clockwise, by the keys of their names.
    const WINDS: [&str; 8] = [
        "wind.north",
        "wind.northeast",
        "wind.east",
        "wind.southeast",
        "wind.south",
        "wind.southwest",
        "wind.west",
        "wind.northwest",
    ];

    /// Find the key for the direction of a way over the land.
    pub(crate) fn compass(way: DVec2) -> &'static str {
        // North is at the negative end of the second axis.
        let turn = way.x.atan2(-way.y).rem_euclid(TAU);
        #[expect(clippy::cast_sign_loss, reason = "a turn from the north on")]
        let wind = (turn / FRAC_PI_4).round() as usize;
        let mut winds = Self::WINDS.iter().cycle();
        winds.nth(wind).unwrap_or(&"wind.north")
    }

    /// Put the values into a text in the order that its translation has chosen.
    pub(crate) fn fill(mut rest: &str, args: &[(&str, String)]) -> String {
        let mut text = String::with_capacity(rest.len());
        // A single pass never expands braces that came from a value, such as a world name.
        while let Some((before, tail)) = rest.split_once('{')
            && let Some((name, after)) = tail.split_once('}')
        {
            text.push_str(before);
            if let Some((_, value)) = args.iter().find(|(n, _)| *n == name) {
                text.push_str(value);
            } else {
                // Leave a mistyped placeholder visible, like a missing key.
                text.extend(["{", name, "}"]);
            }
            rest = after;
        }
        text.push_str(rest);
        text
    }
}

/// All texts in one language, whether or not the player has chosen it.
#[derive(Clone, Copy)]
pub(crate) struct Words<'a> {
    pub(crate) lang: &'a Translations,
    pub(crate) code: &'a str,
}

impl<'a> Words<'a> {
    /// Show a missing key as itself, so gaps are visible rather than blank.
    pub(crate) fn text(self, key: &'a str) -> &'a str {
        self.lang.get(self.code, key).unwrap_or(key)
    }

    /// Substitute only caller-provided values, in the order chosen by the translation.
    pub(crate) fn format(self, key: &str, args: &[(&str, String)]) -> String {
        Lang::fill(self.lang.get(self.code, key).unwrap_or(key), args)
    }

    /// Name a tag of items by its name, falling back to the key.
    pub(crate) fn tag(self, name: &str) -> String {
        let key = format!("tag.{name}");
        self.lang.get(self.code, &key).map_or(key, str::to_owned)
    }

    /// Name an item, falling back to its code.
    pub(crate) fn item(self, def: &'a ItemDef) -> &'a str {
        self.lang.item_name(self.code, def)
    }

    /// Name an item as a part of something else, see [`Locale::ingredient`].
    pub(crate) fn ingredient(self, def: &'a ItemDef) -> &'a str {
        let key = Translations::key("ingredient", &def.code);
        // Most names suit both uses as they are.
        let name = self.lang.get(self.code, &key);
        name.unwrap_or_else(|| self.item(def))
    }

    /// Name a block, also one without an item.
    pub(crate) fn block(self, def: &'a BlockDef) -> &'a str {
        self.lang.block_name(self.code, def)
    }

    /// Name a trader by the profession.
    pub(crate) fn trader(self, code: &'a str) -> &'a str {
        self.lang.trader_name(self.code, code)
    }

    /// Tell what a piece adds to each portion of a meal, with a text of the caller's choice.
    pub(crate) fn stewed(self, key: &str, food: &PlainFood) -> Option<String> {
        let args = [("satiety", food.stew?.to_string())];
        Some(self.format(key, &args))
    }

    /// Tell what a pinch adds to each portion of a meal.
    pub(crate) fn seasoning(self, def: &ItemDef) -> Option<String> {
        let args = [("satiety", def.seasoning?.to_string())];
        Some(self.format("handbook.seasoning", &args))
    }

    /// Tell what a shield keeps off, if this is one.
    pub(crate) fn shield(self, def: &ItemDef) -> Option<String> {
        let Some(Gear::Shield(shield)) = def.gear() else {
            return None;
        };
        let args = [
            ("lowered", shield.lowered.to_string()),
            ("raised", shield.raised.to_string()),
        ];
        Some(self.format("shield.tip", &args))
    }

    /// Tell what a garment is good for: a new one with its place on the body, or one that a
    /// player owns with the hours or blows that are `left`.
    pub(crate) fn garment(
        self,
        garment: &Garment,
        left: Option<u16>,
    ) -> String {
        let warmth = left.map_or(garment.warmth, |left| garment.warmth(left));
        let armor = garment.armor;
        let share = armor.map_or(0., |it| (it.share * 100.).round());
        let args = [
            ("warmth", ((warmth * 10.).round() / 10.).to_string()),
            ("hours", left.unwrap_or(garment.life).to_string()),
            ("flat", armor.map_or(0., |it| it.flat).to_string()),
            ("share", share.to_string()),
            ("level", armor.map_or(0, |it| it.level).to_string()),
        ];
        let key = match (left, garment.slot) {
            (None, GarmentSlot::Upper) => "handbook.upper",
            (None, GarmentSlot::Lower) => "handbook.lower",
            (Some(_), GarmentSlot::Upper | GarmentSlot::Lower) => "garment.tip",
            (
                left,
                GarmentSlot::Lining | GarmentSlot::Mail | GarmentSlot::Plate,
            ) => left.map_or("handbook.armor", |_| "armor.tip"),
        };
        let mut line = self.format(key, &args);
        let costs = [
            ("armor.slows", armor.map_or(0., |it| it.slows)),
            ("armor.hunger", armor.map_or(0., |it| it.hunger)),
        ];
        for (key, cost) in costs.into_iter().filter(|(_, cost)| *cost > 0.) {
            let percent = (cost * 100.).round().to_string();
            line += self.text("handbook.comma");
            line += &self.format(key, &[("percent", percent)]);
        }
        if let Some(armor) = armor.filter(|it| it.sways > 0.) {
            line += self.text("handbook.comma");
            let args = [("degrees", armor.sways.to_string())];
            line += &self.format("armor.sways", &args);
        }
        if armor.is_some() && garment.warmth > 0. {
            line += self.text("handbook.comma");
            let key = if garment.soaks {
                "armor.warms_dry"
            } else {
                "armor.warms"
            };
            line += &self.format(key, &args);
        }
        // Whoever owns one gets to know about its place in a line of its own.
        if let (None, Some(layer)) = (left, self.layer(garment, None)) {
            line += self.text("handbook.comma");
            line += &layer;
        }
        line
    }

    /// Tell which layer a piece of armor is, how many it needs beneath it, and what it still
    /// stops over the ones that are there, if any of them is missing.
    pub(crate) fn layer(
        self,
        garment: &Garment,
        beneath: Option<u8>,
    ) -> Option<String> {
        let armor = garment.armor?;
        let mut parts = vec![self.text(garment.slot.key()).to_owned()];
        if armor.needs > 0 {
            let args = [("count", armor.needs.to_string())];
            parts.push(self.format("armor.needs", &args));
        }
        let missing = beneath.map(|it| armor.needs.saturating_sub(it));
        if let (Some(beneath), Some(missing @ 1..)) = (beneath, missing) {
            let share = (armor.over(beneath).share * 100.).round();
            let args =
                [("count", missing.to_string()), ("share", share.to_string())];
            parts.push(self.format("armor.gap", &args));
        }
        Some(parts.join(self.text("handbook.comma")))
    }
}

/// Resolve labels from language settings and translations alone.
#[derive(SystemParam)]
pub(crate) struct Locale<'w> {
    settings: Res<'w, Settings>,
    lang: Res<'w, Lang>,
}

impl Locale<'_> {
    /// Use the chosen language while the packs offer it, else the nearest to the system's.
    pub(crate) fn code(&self) -> &str {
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

    /// Write in the present language.
    pub(crate) fn words(&self) -> Words<'_> {
        Words {
            lang: &self.lang.0,
            code: self.code(),
        }
    }

    /// Look up a text in the present language.
    pub(crate) fn text<'a>(&'a self, key: &'a str) -> &'a str {
        self.words().text(key)
    }

    /// Fill in a text of the present language.
    pub(crate) fn format(&self, key: &str, args: &[(&str, String)]) -> String {
        self.words().format(key, args)
    }

    /// Name a tag of items in the present language.
    pub(crate) fn tag(&self, name: &str) -> String {
        self.words().tag(name)
    }

    /// Name an item in the present language.
    pub(crate) fn item<'a>(&'a self, def: &'a ItemDef) -> &'a str {
        self.words().item(def)
    }

    /// Name an item as a part of something else, such as a berry in a meal or the metal of an
    /// ingot in a crucible.
    pub(crate) fn ingredient<'a>(&'a self, def: &'a ItemDef) -> &'a str {
        self.words().ingredient(def)
    }

    /// Tell what is in a crucible: how much of it and what comes of it, and then the share of
    /// every pure metal if there are several.
    pub(crate) fn blend(
        &self,
        blend: &Blend<ItemId>,
        most: u16,
        content: &Content,
    ) -> Option<Vec<String>> {
        let metal = content.metals.molten(blend)?.metal;
        let name = |item| {
            let def = content.items.def(item)?;
            Some(self.ingredient(def).to_owned())
        };
        let args = [
            ("metal", name(metal.ingot)?),
            ("units", blend.units().to_string()),
            ("most", most.to_string()),
        ];
        let mut lines = vec![self.format("metal.units", &args)];
        if blend.parts().count() > 1 {
            let mut pure = content.metals.pure(blend);
            pure.sort_by_key(|&(_, amount)| std::cmp::Reverse(amount));
            let all: u32 = pure.iter().map(|(_, amount)| amount).sum();
            let shares = pure.into_iter().filter_map(|(item, amount)| {
                // One decimal tells on which side of a limit the share is.
                let share = f64::from(amount * 1000 / all.max(1)) / 10.;
                Some(format!("{} {share}%", name(item)?))
            });
            let shares: Vec<_> = shares.collect();
            lines.push(shares.join(self.text("handbook.comma")));
        }
        Some(lines)
    }

    /// Name a stack, which for a meal tells what went into it.
    pub(crate) fn stack(
        &self,
        stack: &ItemStack,
        content: &Content,
    ) -> Option<String> {
        let def = content.items.def(stack.item)?;
        // A changed pack can take an ingredient away, and the kind of the meal with it.
        let Some((meal, kind)) = stack.meal.and_then(|meal| {
            Some((meal, content.meals.kind(&meal, &content.items)?))
        }) else {
            let name = self.item(def).to_owned();
            return Some(match stack.tint {
                Some(dye) => self.format(dye.key(), &[("item", name)]),
                None => name,
            });
        };
        // The base already gives the meal its name, so whatever was added comes first. What
        // no such meal goes without needs no word.
        let base = kind.base;
        let mut names: Vec<(bool, &str)> = Vec::new();
        for def in meal
            .items
            .into_iter()
            .flatten()
            .filter(|&item| kind.requires != Some(item))
            .filter_map(|item| content.items.def(item))
        {
            let group = def.food.and_then(|food| Some(food.plain()?.category));
            let name = self.ingredient(def);
            let named =
                (group.is_some_and(|group| base.contains(&group)), name);
            if !names.contains(&named) {
                names.push(named);
            }
        }
        names.sort_by_key(|&(base, _)| base);
        let names: Vec<_> =
            names.into_iter().take(2).map(|(_, name)| name).collect();
        let items = names.join(self.text("meal.and"));
        let bowl = content.items.def(kind.output)?;
        let key = Translations::key("meal", &bowl.code);
        let name = self.format(&key, &[("items", items)]);
        // A bowl goes without saying, but a crock tells how much is left in it.
        Some(if stack.item == kind.output {
            name
        } else {
            let args = [
                ("vessel", self.item(def).to_owned()),
                ("meal", name),
                ("count", meal.portions.to_string()),
            ];
            self.format("meal.vessel", &args)
        })
    }

    /// Tell what a piece of food does for somebody who is hungry enough for all of it.
    pub(crate) fn nourishment(&self, food: &Nourishment) -> String {
        let groups = FoodCategory::ALL.into_iter().filter_map(|group| {
            let gain = food.gain(group);
            (gain >= 1.)
                .then(|| format!("{} +{gain:.0}", self.text(group.key())))
        });
        let satiety = [("satiety", format!("{:.0}", food.total()))];
        let mut parts = vec![self.format("food.satiety", &satiety)];
        parts.extend(groups);
        parts.join(" · ")
    }

    /// Say why the things in a pot do not cook.
    pub(crate) fn mix_error(&self, error: MixError) -> &str {
        self.text(match error {
            MixError::Empty | MixError::NoBase => "pot.no_base",
            MixError::Spoilt => "pot.spoilt",
            MixError::Uneven => "pot.uneven",
            MixError::Unknown => "pot.unknown",
            MixError::Extra => "pot.extra",
        })
    }

    /// Name a block in the present language.
    pub(crate) fn block<'a>(&'a self, def: &'a BlockDef) -> &'a str {
        self.words().block(def)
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
    key: Cow<'static, str>,
    args: Vec<(&'static str, String)>,
}

impl From<&'static str> for LocalizedText {
    /// Show a fixed text without placeholders.
    fn from(key: &'static str) -> Self {
        Cow::Borrowed(key).into()
    }
}

impl From<Cow<'static, str>> for LocalizedText {
    /// Show a text whose key may come from the pack.
    fn from(key: Cow<'static, str>) -> Self {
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
                text.set_if_neq(Text(locale.format(&label.key, &label.args)));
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
            lang.0.get(Translations::FALLBACK, &self.key).is_some()
        }

        /// Name a text of the game itself apart from its language.
        pub(crate) fn key(&self) -> &'static str {
            let Cow::Borrowed(key) = self.key else {
                panic!("{} belongs to the pack", self.key);
            };
            key
        }
    }

    /// Values are inserted verbatim and an unknown placeholder stays visible.
    #[test]
    fn format_expands_each_placeholder_once() {
        // Formatting labels must work without installing the input plugin.
        let mut world = World::new();
        world.insert_resource(Settings::builder().language("zh_cn").build());
        world.init_resource::<Lang>();
        let text = world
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
