//! The contents of the handbook in one language, with what the search looks through.
use std::{collections::HashMap, rc::Rc};

use typed_builder::TypedBuilder;
use voxelith_climate::{CalendarConfig, StartSeason};
use voxelith_core::{
    Content, GuideText, GuideWriter, ItemId, Page, Translations, Way, Ways,
};

use super::scribe::Scribe;
use crate::{
    i18n::{Locale, Words},
    input::{Action, Keymap},
};

/// Everything that a new book is made of.
#[derive(TypedBuilder)]
pub(super) struct Press<'a> {
    content: &'a Content,
    lang: &'a Translations,
    keymap: &'a Keymap,
    locale: &'a Locale<'a>,
    calendar: &'a CalendarConfig,
}

/// One line of the list. The search looks through every installed language.
#[derive(TypedBuilder)]
pub(super) struct Entry {
    pub(super) page: Page,
    pub(super) title: String,
    #[builder(default)]
    titles: String,
    #[builder(default)]
    body: String,
}

/// A finished handbook. It is made once for each language of a session.
#[derive(TypedBuilder)]
pub(crate) struct Book {
    pub(super) locale: String,
    pub(super) ways: Ways,
    /// The texts of the guides, in their order. Some may not fit the content of a server.
    pub(super) texts: Vec<Option<GuideText>>,
    /// All guides, then all items, with those of creative players last.
    pub(super) entries: Vec<Entry>,
    /// The page for a player who points at nothing.
    #[builder(default)]
    pub(super) home: Option<Page>,
}

impl Entry {
    /// Rank a match, or drop the entry: a whole title beats a part of it, and that the text.
    fn rank(&self, words: &[&str]) -> Option<u8> {
        let all = |text: &dyn Fn(&str) -> bool| words.iter().all(|w| text(w));
        if all(&|word| self.titles.contains(word)) {
            let query = words.join(" ");
            let whole = self.titles.lines().any(|title| title == query);
            return Some(u8::from(!whole));
        }
        all(&|word| self.titles.contains(word) || self.body.contains(word))
            .then_some(2)
    }
}

impl Book {
    /// The guide for the first evening, which opens unless something is aimed at.
    const HOME: &str = "base:first-day";

    /// Tell the guides when the worlds of a season begin, and how far off the winter is.
    fn start(season: &str) -> Option<[u32; 2]> {
        let start: StartSeason = season.parse().ok()?;
        Some([start.month(), start.months_to_winter()])
    }

    /// Check the texts of all languages at startup, and warn about whatever is missing.
    ///
    /// A pack with a wrong value in a guide does not start. One without guides does.
    pub(crate) fn check(
        content: &Content,
        lang: &Translations,
    ) -> Result<(), String> {
        let key = |name: &str| name.parse::<Action>().ok().map(|_| "".into());
        for locale in lang.languages() {
            let writer = GuideWriter::builder()
                .content(content)
                .lang(lang)
                .locale(locale)
                .hour_seconds(1.)
                .winter_days(1.)
                .key(&key)
                .start(&Self::start)
                .build();
            writer.write().map_err(|err| {
                tracing::error!("cannot write the handbook in {locale}: {err}");
                err.to_string()
            })?;
        }
        for gap in content.handbook_gaps(lang) {
            tracing::warn!("the handbook has a gap: {gap}");
        }
        Ok(())
    }

    /// Tell whether a page can be shown.
    pub(super) fn has(&self, page: Page) -> bool {
        self.entries.iter().any(|entry| entry.page == page)
    }

    /// Find entries for all words of a query, best matches first.
    pub(super) fn search(&self, query: &str) -> Vec<usize> {
        let query = query.to_lowercase();
        let words: Vec<_> = query.split_whitespace().collect();
        let entries = self.entries.iter().enumerate();
        let mut found: Vec<_> = entries
            .filter_map(|(index, entry)| Some((entry.rank(&words)?, index)))
            .collect();
        found.sort_unstable();
        found.into_iter().map(|(_, index)| index).collect()
    }

    /// List the other guides that a text names in quotes.
    pub(super) fn mentions(&self, text: &GuideText) -> Vec<usize> {
        let names = |title: &str| {
            text.body.iter().any(|paragraph| {
                let text = &paragraph.text;
                text.contains(&format!("《{title}》"))
                    || text.contains(&format!("\"{title}\""))
            })
        };
        let guides = self.texts.iter().enumerate();
        guides
            .filter(|(_, other)| {
                other.as_ref().is_some_and(|other| {
                    other.title != text.title && names(&other.title)
                })
            })
            .map(|(index, _)| index)
            .collect()
    }
}

impl From<Press<'_>> for Book {
    /// Write all guides, and collect the words of every page in every language.
    fn from(press: Press<'_>) -> Self {
        let Press {
            content,
            lang,
            keymap,
            locale,
            calendar,
        } = press;
        let current = locale.code();
        let hour = calendar.game_hours_per_real_second().recip();
        let key = |name: &str| {
            let action = name.parse::<Action>().ok()?;
            Some(keymap.label(action, locale))
        };
        let write = |code: &str| {
            let writer = GuideWriter::builder()
                .content(content)
                .lang(lang)
                .locale(code)
                .hour_seconds(hour)
                .winter_days(f64::from(calendar.days_per_year()) / 4.)
                .key(&key)
                .start(&Self::start)
                .build();
            writer.each().collect::<Vec<_>>()
        };
        let ways = Ways::from(content);
        let scribe = |code| Scribe {
            content,
            words: Words { lang, code },
            page: None,
        };
        // All texts were checked at startup, but with everything that the own packs have.
        let guides = content.handbook.guides.iter();
        let texts: Vec<_> = write(current)
            .into_iter()
            .zip(guides)
            .map(|(text, guide)| {
                text.inspect_err(|err| {
                    tracing::warn!(
                        "leaving out the guide {} on this server: {err}",
                        guide.code
                    );
                })
                .ok()
            })
            .collect();
        let mut items: Vec<(ItemId, _)> = content.items.iter().collect();
        items.sort_by_key(|(_, def)| content.items.is_creative(def));
        let here = scribe(current);
        let guides = texts.iter().enumerate().filter_map(|(index, text)| {
            let entry = Entry::builder()
                .page(Page::Guide(index))
                .title(text.as_ref()?.title.clone())
                .build();
            Some(entry)
        });
        let mut entries: Vec<_> = guides
            .chain(items.iter().map(|&(id, _)| {
                Entry::builder()
                    .page(Page::Item(id))
                    .title(here.item(id).to_owned())
                    .build()
            }))
            .collect();
        for code in lang.languages() {
            let scribe = scribe(code);
            let texts = write(code);
            // Most ways are on several pages, with the same words.
            let mut captions: HashMap<*const Way, Rc<str>> = HashMap::new();
            for entry in &mut entries {
                let (title, body) = match entry.page {
                    Page::Guide(index) => {
                        let Some(Ok(text)) = texts.get(index) else {
                            continue;
                        };
                        let body = text.body.iter().map(|p| p.text.as_str());
                        let goals = text.goals.iter().map(String::as_str);
                        let body: Vec<_> = body.chain(goals).collect();
                        (text.title.as_str(), body.join("\n"))
                    },
                    Page::Item(id) => {
                        let mut body = scribe.facts(id);
                        for way in ways.sources(id).chain(ways.uses(id)) {
                            let text =
                                captions.entry(way).or_insert_with(|| {
                                    let caption = scribe.way(way);
                                    let mut words = vec![caption.action];
                                    words.extend(caption.details);
                                    words.extend(scribe.names(way));
                                    words.join("\n").into()
                                });
                            body.push(text.to_string());
                        }
                        (scribe.item(id), body.join("\n"))
                    },
                };
                for (text, more) in
                    [(&mut entry.titles, title), (&mut entry.body, &body)]
                {
                    text.push_str(&more.to_lowercase());
                    text.push('\n');
                }
            }
        }
        let mut guides = content.handbook.guides.iter();
        let first = guides
            .position(|guide| guide.code == Self::HOME)
            .map(Page::Guide)
            .filter(|page| entries.iter().any(|entry| entry.page == *page));
        let home = first.or_else(|| Some(entries.first()?.page));
        Self::builder()
            .home(home)
            .locale(current.to_owned())
            .ways(ways)
            .texts(texts)
            .entries(entries)
            .build()
    }
}
