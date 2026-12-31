//! The handbook inside the game: guides written by packs, and a page for every item.
mod quote;
mod text;
mod ways;

use std::{collections::BTreeSet, path::PathBuf};

use serde::Deserialize;
use typed_builder::TypedBuilder;

pub(crate) use quote::Quotable;
pub use text::{GuideText, GuideWriter, Paragraph};
pub use ways::{Step, Way, Ways};

use super::{
    BlockDef, BlockRegistry, Content, ContentError, ItemId, ItemRegistry,
    Translations,
    def::Remap,
    pack::{Known, PackBook, PackFile},
};
use crate::{BlockId, Deeds, Feat};

/// A code, or an object that names a whole group of items.
#[derive(Deserialize)]
#[serde(untagged, expecting = "expected a code or an object with a tag")]
enum SubjectFile {
    Code(String),
    Tag(TagFile),
}

/// All items of one group.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TagFile {
    tag: String,
}

/// One goal: things to obtain, or a feat.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GoalFile {
    code: String,
    #[serde(default)]
    obtain: Vec<SubjectFile>,
    feat: Option<Feat>,
}

/// One way to store food, which the table of a guide compares with the others.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoreFile {
    code: String,
    container: String,
    #[serde(default)]
    cellar: bool,
}

/// One guide. The language files of the pack hold its texts.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GuideFile {
    code: String,
    order: u32,
    icon: String,
    image: Option<String>,
    #[serde(default)]
    about: Vec<SubjectFile>,
    #[serde(default)]
    goals: Vec<GoalFile>,
    #[serde(default)]
    table: Vec<StoreFile>,
    /// Whether the page begins with what is wrong with the shafts nearby.
    #[serde(default)]
    diagnosis: bool,
}

/// One line that the handbook ticks off.
#[derive(Clone, Debug)]
pub struct Goal {
    pub code: String,
    /// The player must have had something out of every group.
    groups: Vec<BTreeSet<String>>,
    pub feat: Option<Feat>,
}

impl Goal {
    /// Check whether a player has done all that the goal asks for.
    pub fn is_met(&self, deeds: &Deeds) -> bool {
        self.feat.is_none_or(|feat| deeds.feats.contains(&feat))
            && self
                .groups
                .iter()
                .all(|group| !group.is_disjoint(&deeds.items))
    }
}

/// One column in a table about how long food keeps.
#[derive(Clone, Debug)]
pub struct Larder {
    pub code: String,
    /// The block that holds the food.
    container: String,
    cellar: bool,
}

impl Larder {
    /// Name its text among those of its guide.
    fn key(&self) -> String {
        format!("store.{}", self.code)
    }
}

/// One guide. It refers to everything by code, so it holds for the IDs of any server.
#[derive(Clone, Debug, TypedBuilder)]
pub struct Guide {
    pub code: String,
    order: u32,
    /// The item that stands for the guide in the list.
    pub icon: String,
    #[builder(default)]
    pub image: Option<PathBuf>,
    /// The items and blocks that the guide explains, with all groups spelled out.
    pub about: BTreeSet<String>,
    pub goals: Vec<Goal>,
    /// The guide ends with a table of all food if there is anything to compare.
    pub table: Vec<Larder>,
    /// The guide begins with what is wrong with the shafts nearby.
    #[builder(default)]
    pub diagnosis: bool,
}

impl Guide {
    /// Derive the key of one of its texts, such as `guide.base.kiln.title`.
    pub fn key(&self, name: &str) -> String {
        format!("{}.{name}", Translations::key("guide", &self.code))
    }

    /// List the keys of all its texts.
    fn keys(&self) -> impl Iterator<Item = String> {
        let goals = self.goals.iter().map(|goal| self.key(&goal.key()));
        let stores = self.table.iter().map(|store| self.key(&store.key()));
        [self.key("title"), self.key("text")]
            .into_iter()
            .chain(goals)
            .chain(stores)
    }
}

impl Goal {
    /// Name its text among those of its guide.
    fn key(&self) -> String {
        format!("goal.{}", self.code)
    }
}

/// Whatever the handbook can open.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Page {
    Item(ItemId),
    /// A position in the list of guides.
    Guide(usize),
}

/// All guides in the order of the list.
#[derive(Clone, Debug, Default)]
pub struct Handbook {
    pub guides: Vec<Guide>,
}

/// Resolve the references of one guide against blocks and items.
struct GuideLoader<'a> {
    file: &'a PackFile<'a>,
    blocks: &'a BlockRegistry,
    items: &'a ItemRegistry,
}

impl GuideLoader<'_> {
    /// Resolve the whole file.
    fn load(&self) -> Result<Guide, ContentError> {
        let file = self.file;
        let raw: GuideFile = file.read()?;
        file.item("icon", &raw.icon, self.items)?;
        let image = raw.image.map(|name| file.texture("image", &name));
        let mut about = BTreeSet::new();
        for (index, subject) in raw.about.iter().enumerate() {
            about.extend(self.subject(subject, &format!("about[{index}]"))?);
        }
        let goals = raw
            .goals
            .into_iter()
            .enumerate()
            .map(|(index, goal)| self.goal(goal, &format!("goals[{index}]")))
            .collect::<Result<_, _>>()?;
        let table = raw.table.into_iter().enumerate();
        let table = table
            .map(|(index, store)| {
                let container = file.qualified(&store.container);
                let block = self.blocks.id(&container);
                let block = block.and_then(|id| self.blocks.def(id));
                if block.is_none_or(|def| def.container.is_none()) {
                    let key = format!("table[{index}].container");
                    let reason = format!("{container} stores nothing");
                    return Err(file.invalid(key, reason));
                }
                file.check_name(&format!("table[{index}].code"), &store.code)?;
                Ok(Larder {
                    code: store.code,
                    container,
                    cellar: store.cellar,
                })
            })
            .collect::<Result<_, _>>()?;
        Ok(Guide::builder()
            .code(file.define("code", &raw.code)?)
            .order(raw.order)
            .icon(file.qualified(&raw.icon))
            .image(image.transpose()?)
            .about(about)
            .goals(goals)
            .table(table)
            .diagnosis(raw.diagnosis)
            .build())
    }

    /// Spell out a group, or check a single code. Blocks without an item count as well.
    fn subject(
        &self,
        subject: &SubjectFile,
        key: &str,
    ) -> Result<BTreeSet<String>, ContentError> {
        match subject {
            SubjectFile::Tag(TagFile { tag }) => {
                let tag =
                    self.file.tag(format!("{key}.tag"), tag, self.items)?;
                Ok(self
                    .items
                    .iter()
                    .filter(|(_, def)| def.tags.contains(&tag))
                    .map(|(_, def)| def.code.clone())
                    .collect())
            },
            SubjectFile::Code(name) => {
                let code = self.file.qualified(name);
                if self.items.id(&code).is_none()
                    && self.blocks.id(&code).is_none()
                {
                    let reason = format!("unknown item or block {code}");
                    return Err(self.file.invalid(key, reason));
                }
                Ok([code].into())
            },
        }
    }

    /// Resolve one goal, which nobody could miss or reach if it asked for nothing.
    fn goal(&self, raw: GoalFile, key: &str) -> Result<Goal, ContentError> {
        self.file.check_name(&format!("{key}.code"), &raw.code)?;
        if raw.obtain.is_empty() && raw.feat.is_none() {
            return Err(self.file.invalid(key, "expected obtain or feat"));
        }
        let mut groups = Vec::with_capacity(raw.obtain.len());
        for (index, subject) in raw.obtain.iter().enumerate() {
            let key = format!("{key}.obtain[{index}]");
            let group = self.subject(subject, &key)?;
            // A block without an item never gets into a bag.
            if !group.iter().any(|code| self.items.id(code).is_some()) {
                return Err(self.file.invalid(key, "expected an item"));
            }
            groups.push(group);
        }
        Ok(Goal {
            code: raw.code,
            groups,
            feat: raw.feat,
        })
    }
}

impl PackBook for Handbook {
    const DIRECTORY: &'static str = "handbook";

    /// Put one guide in its place among those of all packs.
    fn read(
        &mut self,
        file: &PackFile<'_>,
        known: Known<'_>,
    ) -> Result<(), ContentError> {
        let Known { blocks, items, .. } = known;
        let loader = GuideLoader {
            file,
            blocks,
            items,
        };
        let guide = loader.load()?;
        if self.guides.iter().any(|other| other.code == guide.code) {
            let reason = format!("duplicate guide {}", guide.code);
            return Err(file.invalid("code", reason));
        }
        let place = (guide.order, &guide.code);
        let place = self
            .guides
            .partition_point(|it| (it.order, &it.code) < place);
        self.guides.insert(place, guide);
        Ok(())
    }

    /// Guides name everything by its code, which is the same everywhere.
    fn remapped(&self, _: &Remap<'_>) -> Self {
        self.clone()
    }
}

impl Handbook {
    /// List the guides that explain something, or that share a subject with another guide.
    pub fn related<'a>(
        &'a self,
        about: &'a BTreeSet<String>,
    ) -> impl Iterator<Item = usize> + 'a {
        let guides = self.guides.iter().enumerate();
        guides
            .filter(|(_, guide)| !guide.about.is_disjoint(about))
            .map(|(index, _)| index)
    }

    /// Find the page for a block in the world, or none if nothing explains it.
    ///
    /// Its own item comes first, then a guide about it, then whatever it drops. The other
    /// half of a door or a bed knows as much as the one that a player looks at.
    pub fn page(&self, block: BlockId, content: &Content) -> Option<Page> {
        let blocks = &content.blocks;
        let seen = blocks.def(block)?;
        let other = seen.partner().and_then(|half| blocks.def(half.block));
        let halves = || [Some(seen), other].into_iter().flatten();
        let own = |def: &BlockDef| content.items.id(def.family());
        let guide = |def: &BlockDef| {
            let about = |guide: &Guide| guide.about.contains(def.family());
            self.guides.iter().position(about)
        };
        let drop = |def: &BlockDef| Some(def.mining.drops.first()?.item);
        halves()
            .find_map(own)
            .map(Page::Item)
            .or_else(|| halves().find_map(guide).map(Page::Guide))
            .or_else(|| halves().find_map(drop).map(Page::Item))
    }
}

impl Content {
    /// List what the handbook leaves out, each with the file that has to change.
    ///
    /// Loading does not fail because of it, so that other packs work without a guide.
    pub fn handbook_gaps(&self, lang: &Translations) -> Vec<String> {
        let mut gaps = Vec::new();
        let guides = &self.handbook.guides;
        let ways = Ways::from(self);
        for (id, def) in self.items.iter() {
            let code = &def.code;
            let (pack, _) = code.split_once(':').unwrap_or_default();
            if !guides.iter().any(|guide| guide.about.contains(code)) {
                gaps.push(format!(
                    "no guide mentions the item {code}: add it to \"about\" in \
                     one of {pack}/handbook/*.json"
                ));
            }
            let creative = self.items.is_creative(def);
            let obtainable = ways.sources(id).next().is_some();
            if creative == obtainable {
                let reason = if creative {
                    "has the tag \"creative\", but survival players can get it: \
                     remove the tag"
                } else {
                    "cannot be obtained: add a recipe or a drop, or the tag \
                     \"creative\""
                };
                gaps.push(format!(
                    "the item {code} {reason} in {pack}/blocks or {pack}/items"
                ));
            }
        }
        let mut keys: BTreeSet<_> =
            guides.iter().flat_map(Guide::keys).collect();
        let texts = keys.clone();
        keys.extend(ways.name_keys(self));
        for locale in lang.languages() {
            for key in keys.iter().filter(|key| !lang.defines(locale, key)) {
                // All packs share the groups of items.
                let pack = match key.split('.').collect::<Vec<_>>()[..] {
                    ["tag", ..] => "<pack>",
                    [_, pack, ..] => pack,
                    _ => "",
                };
                gaps.push(format!(
                    "the text {key} is missing: add it to \
                     {pack}/lang/{locale}.json"
                ));
            }
            let surplus = lang
                .keys(locale)
                .filter(|key| key.starts_with("guide."))
                .filter(|key| !texts.contains(*key));
            for key in surplus {
                let pack = key.split('.').nth(1).unwrap_or_default();
                gaps.push(format!(
                    "no guide uses the text {key}: remove it from \
                     {pack}/lang/{locale}.json"
                ));
            }
        }
        gaps
    }
}
