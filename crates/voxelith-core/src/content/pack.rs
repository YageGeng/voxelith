//! Find the files of content packs and name the place of every error in them.
use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;

use serde::{Deserialize, Deserializer, de::DeserializeOwned};
use serde_json::Value;

use super::{
    AnimalBook, BlockRegistry, CastBook, ContentError, Crop, FoodDef, Handbook,
    ItemId, ItemRegistry, LiquidBook, MealBook, MetalBook, MotionBook,
    PatternLinks, PowerBook, ProcessBook, RecipeBook, SmithingBook, StableBook,
    SteepBook, StrapBook, TagId, TraderBook, Translations, TrapBook,
    blocks::BlockLinks, colormap::Colormaps, def::Remap,
};
use crate::{Apiary, BlockId, FireContent, Kiln};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PackInfo {
    id: String,
}

/// All blocks and items, which the files after them refer to.
#[derive(Clone, Copy)]
pub(super) struct Known<'a> {
    pub(super) blocks: &'a BlockRegistry,
    /// What the files of the blocks say about them, without the air.
    pub(super) links: &'a [BlockLinks<'a>],
    pub(super) items: &'a ItemRegistry,
}

/// Content with a directory of its own, whose files add to one book for all packs.
///
/// Packs can do without any of them. The empty book is then as good as any other.
pub(super) trait PackBook: Default {
    const DIRECTORY: &'static str;

    /// Add what one file says, or refuse what contradicts the files before it.
    fn read(
        &mut self,
        file: &PackFile<'_>,
        known: Known<'_>,
    ) -> Result<(), ContentError>;

    /// Follow the blocks and items into the registry of a server, and leave out what it
    /// lacks.
    fn remapped(&self, ids: &Remap<'_>) -> Self;

    /// Read all files in the order of the packs and of their names.
    fn load(
        packs: &[PackLoader],
        known: Known<'_>,
    ) -> Result<Self, ContentError> {
        let mut book = Self::default();
        for file in PackLoader::files(packs, Self::DIRECTORY)? {
            book.read(&file, known)?;
        }
        Ok(book)
    }
}

/// The directory of one pack and the namespace of everything in it.
pub(super) struct PackLoader {
    pub(super) root: PathBuf,
    pub(super) id: String,
    /// Every file as it was when somebody read it first, so that the fingerprint is about the
    /// same texts as everything else.
    pub(super) texts: RefCell<BTreeMap<PathBuf, Rc<str>>>,
}

impl PackLoader {
    /// The models of blocks, items and animals.
    const MODELS: &str = "models";
    pub(super) const SOUNDS: &str = "sounds";
    const TEXTURES: &str = "textures";
    const WORLDGEN: &str = "worldgen";
    /// The directories that give a pack a purpose.
    const CONTENT: [&str; 28] = [
        AnimalBook::DIRECTORY,
        <Option<Apiary>>::DIRECTORY,
        BlockRegistry::DIRECTORY,
        CastBook::DIRECTORY,
        PatternLinks::CLAY,
        Colormaps::DIRECTORY,
        Crop::DIRECTORY,
        Handbook::DIRECTORY,
        <Option<FireContent>>::DIRECTORY,
        ItemRegistry::DIRECTORY,
        <Option<Kiln>>::DIRECTORY,
        PatternLinks::STONE,
        Translations::DIRECTORY,
        LiquidBook::DIRECTORY,
        StrapBook::DIRECTORY,
        MealBook::DIRECTORY,
        MetalBook::DIRECTORY,
        Self::MODELS,
        MotionBook::DIRECTORY,
        PowerBook::DIRECTORY,
        ProcessBook::DIRECTORY,
        RecipeBook::DIRECTORY,
        SmithingBook::DIRECTORY,
        StableBook::DIRECTORY,
        SteepBook::DIRECTORY,
        TraderBook::DIRECTORY,
        TrapBook::DIRECTORY,
        // The generator reads these itself, from the only pack that has them.
        Self::WORLDGEN,
    ];
    /// The directories whose files somebody asks for by name.
    const NAMED: [&str; 2] = [Self::MODELS, Self::WORLDGEN];
    /// The directories that only one of two peers reads. They may differ.
    const PRIVATE: [&str; 4] = [
        Handbook::DIRECTORY,
        Translations::DIRECTORY,
        MotionBook::DIRECTORY,
        Self::WORLDGEN,
    ];
    /// The directories that only serve the others.
    const AUXILIARY: [&str; 2] = [Self::SOUNDS, Self::TEXTURES];

    /// Identify every pack in directory order, shared by definitions and translations.
    pub(super) fn discover(
        content_root: &Path,
    ) -> Result<Vec<Self>, ContentError> {
        let root =
            content_root
                .canonicalize()
                .map_err(|source| ContentError::Io {
                    file: content_root.to_owned(),
                    source,
                })?;
        Self::entries(&root)?
            .into_iter()
            .filter(|path| path.is_dir())
            .map(|root| {
                let mut pack = Self {
                    root,
                    id: String::new(),
                    texts: RefCell::default(),
                };
                let file = PackFile {
                    path: pack.root.join("pack.json"),
                    pack: &pack,
                };
                let info: PackInfo = file.read()?;
                file.check_name("id", &info.id)?;
                pack.check_directories(&file)?;
                pack.id = info.id;
                Ok(pack)
            })
            .collect()
    }

    /// Refuse a pack without content, and any directory or file that nobody would ever read.
    /// A misspelled one would otherwise vanish without a word.
    fn check_directories(
        &self,
        info: &PackFile<'_>,
    ) -> Result<(), ContentError> {
        let mut filled = false;
        for path in Self::entries(&self.root)? {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            if !path.is_dir() {
                // Authors may add a license or a picture, but no more content.
                let stray = PackFile {
                    pack: self,
                    path: path.clone(),
                };
                let known = path == info.path || !stray.is_json();
                let reason = "expected this file in a directory of the pack";
                stray.check([(known, ".", reason)])?;
                continue;
            }
            let content = Self::CONTENT.contains(&&*name);
            if !content && !Self::AUXILIARY.contains(&&*name) {
                let reason = format!("unknown directory {name}");
                return Err(info.invalid(".", reason));
            }
            filled |= content;
            // Other files name each model, picture and sound, and the generator checks its
            // own directory.
            if content && !Self::NAMED.contains(&&*name) {
                self.check_files(&path)?;
            }
        }
        info.check([(filled, ".", "the pack has no content")])
    }

    /// Refuse everything in a directory of content that is no JSON file.
    fn check_files(&self, directory: &Path) -> Result<(), ContentError> {
        for path in Self::entries(directory)? {
            let file = PackFile { pack: self, path };
            let reason =
                "expected nothing but .json files here, and no directories";
            let plain = file.is_json() && file.path.is_file();
            file.check([(plain, ".", reason)])?;
            let stem = file.path.file_stem().unwrap_or_default();
            file.check_name(".", &stem.to_string_lossy())?;
        }
        Ok(())
    }

    /// List the JSON files in one directory of all packs.
    pub(super) fn files<'a>(
        packs: &'a [Self],
        directory: &str,
    ) -> Result<Vec<PackFile<'a>>, ContentError> {
        let mut files = Vec::new();
        for pack in packs {
            files.extend(pack.json_files(directory)?);
        }
        Ok(files)
    }

    /// List the JSON files in one directory, which most packs do without.
    fn json_files(
        &self,
        directory: &str,
    ) -> Result<Vec<PackFile<'_>>, ContentError> {
        let files = match Self::entries(&self.root.join(directory)) {
            Err(ContentError::Io { source, .. })
                if source.kind() == ErrorKind::NotFound =>
            {
                return Ok(Vec::new());
            },
            files => files?,
        };
        Ok(files
            .into_iter()
            .map(|path| PackFile { pack: self, path })
            .filter(PackFile::is_json)
            .collect())
    }

    /// Sum up the rules of all packs, so that two peers can tell whether they agree. All of
    /// them have to be loaded by now.
    ///
    /// The result depends on neither the place of the packs nor the names of their own
    /// directories, and it is the same on every platform and in every build. Their order
    /// counts, because the first of two meals that fit a pot is the one that comes out.
    pub(super) fn fingerprint(packs: &[Self]) -> u64 {
        // FNV-1a never changes, unlike the hashers of the standard library.
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        let mut feed = |bytes: &[u8]| {
            // Version control may have changed the ends of the lines.
            let bytes = bytes.iter().filter(|&&byte| byte != b'\r');
            // No text contains the closing zero, so that nothing can move into its neighbour.
            for &byte in bytes.chain(&[0]) {
                hash = (hash ^ u64::from(byte))
                    .wrapping_mul(0x0000_0100_0000_01b3);
            }
        };
        for pack in packs {
            // Whatever has been read counts, even if somebody has moved it since.
            let texts = pack.texts.borrow();
            let rules = texts.iter().filter_map(|(path, text)| {
                let name = path.strip_prefix(&pack.root).ok()?;
                let directory = name.iter().next()?.to_str()?;
                let shared = Self::CONTENT.contains(&directory)
                    && !Self::PRIVATE.contains(&directory);
                shared.then_some((name, text))
            });
            let mut rules = rules.peekable();
            // A pack with nothing but texts is nobody else's business.
            if rules.peek().is_some() {
                feed(pack.id.as_bytes());
            }
            for (name, text) in rules {
                for part in name.components() {
                    feed(part.as_os_str().as_encoded_bytes());
                }
                feed(text.as_bytes());
            }
        }
        hash
    }

    /// List a directory in a fixed order, without what editors and version control keep there
    /// for themselves.
    ///
    /// Propagate iteration failures so incomplete packs cannot load.
    fn entries(dir: &Path) -> Result<Vec<PathBuf>, ContentError> {
        let io_error = |source| ContentError::Io {
            file: dir.to_owned(),
            source,
        };
        // Filesystem iteration order must not affect colormap IDs.
        let mut entries = fs::read_dir(dir)
            .map_err(io_error)?
            .map(|entry| entry.map(|e| e.path()).map_err(io_error))
            .collect::<Result<Vec<_>, _>>()?;
        entries.retain(|path| {
            let name = path.file_name().unwrap_or_default();
            !name.as_encoded_bytes().starts_with(b".")
        });
        entries.sort_unstable();
        Ok(entries)
    }
}

/// One JSON file with the pack that resolves its references.
#[derive(Clone)]
pub(super) struct PackFile<'a> {
    pub(super) pack: &'a PackLoader,
    /// Errors show this path, which also names the variant of a template.
    pub(super) path: PathBuf,
}

impl PackFile<'_> {
    /// Require a real value where a key is present. Only its omission is left to Serde's
    /// default, so an explicit null is malformed.
    pub(super) fn present<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<T>, D::Error> {
        T::deserialize(deserializer).map(Some)
    }

    /// Read the original text, so that a template can be expanded in it.
    pub(super) fn text(&self) -> Result<Rc<str>, ContentError> {
        if let Some(text) = self.pack.texts.borrow().get(&self.path) {
            return Ok(Rc::clone(text));
        }
        let text = fs::read_to_string(&self.path);
        let text: Rc<str> = text
            .map_err(|source| ContentError::Io {
                file: self.path.clone(),
                source,
            })?
            .into();
        let mut texts = self.pack.texts.borrow_mut();
        texts.insert(self.path.clone(), Rc::clone(&text));
        Ok(text)
    }

    /// Name one of the things that a template expands into. Only errors show this, while
    /// textures resolve against the original pack.
    pub(super) fn about(&self, name: &str) -> Self {
        let mut file = self.clone();
        file.path.as_mut_os_string().push(format!("#{name}"));
        file
    }

    /// Read a file without variants.
    pub(super) fn read<T: DeserializeOwned>(&self) -> Result<T, ContentError> {
        self.parse(&self.text()?)
    }

    /// Attach the source file and nested key path to schema errors.
    pub(super) fn parse<T: DeserializeOwned>(
        &self,
        text: &str,
    ) -> Result<T, ContentError> {
        let error = |path: String, source| ContentError::Json {
            file: self.path.clone(),
            path,
            source,
        };
        let mut json = serde_json::Deserializer::from_str(text);
        let data = serde_path_to_error::deserialize(&mut json)
            .map_err(|e| error(e.path().to_string(), e.into_inner()))?;
        // A streaming deserializer alone would silently accept trailing data.
        json.end().map_err(|source| error(".".into(), source))?;
        Ok(data)
    }

    /// Attach the source file and nested key path to schema errors of changed JSON.
    pub(super) fn convert<T: DeserializeOwned>(
        &self,
        json: Value,
    ) -> Result<T, ContentError> {
        serde_path_to_error::deserialize(json).map_err(|e| ContentError::Json {
            file: self.path.clone(),
            path: e.path().to_string(),
            source: e.into_inner(),
        })
    }

    /// Report the first rule that does not hold. Each rule comes with whether it holds,
    /// the key that it is about and the reason to give otherwise.
    pub(super) fn check<K: Into<String>, R: Into<String>>(
        &self,
        rules: impl IntoIterator<Item = (bool, K, R)>,
    ) -> Result<(), ContentError> {
        match rules.into_iter().find(|(holds, ..)| !holds) {
            Some((_, key, reason)) => Err(self.invalid(key, reason)),
            None => Ok(()),
        }
    }

    /// Preserve the JSON key when a reference or value fails semantic validation.
    pub(super) fn invalid(
        &self,
        key: impl Into<String>,
        reason: impl Into<String>,
    ) -> ContentError {
        let (path, reason) = (key.into(), reason.into());
        tracing::error!("{}: {path}: {reason}", self.path.display());
        ContentError::Invalid {
            file: self.path.clone(),
            path,
            reason,
        }
    }

    /// Recognize the only kind of file that holds content.
    fn is_json(&self) -> bool {
        self.path.extension().is_some_and(|ext| ext == "json")
    }

    /// Require the alphabet of all codes, which leaves the colon to separate them from the
    /// ID of their pack.
    pub(super) fn check_name(
        &self,
        key: &str,
        name: &str,
    ) -> Result<(), ContentError> {
        let letters = |c| matches!(c, 'a'..='z' | '0'..='9' | '_' | '-');
        self.check([(
            !name.is_empty() && name.chars().all(letters),
            key,
            format!("{name:?}: expected letters of a-z, digits, _ and -"),
        )])
    }

    /// Name a new definition of this file by one of its keys.
    pub(super) fn define(
        &self,
        key: &str,
        name: &str,
    ) -> Result<String, ContentError> {
        self.check_name(key, name)?;
        Ok(self.code(name))
    }

    /// Complete the code of a definition in this pack.
    pub(super) fn code(&self, name: &str) -> String {
        format!("{}:{name}", self.pack.id)
    }

    /// Complete a reference that leaves out the pack it lives in.
    pub(super) fn qualified(&self, name: &str) -> String {
        if name.contains(':') {
            name.to_owned()
        } else {
            self.code(name)
        }
    }

    /// Find the item that a key refers to, in this pack or a named one.
    pub(super) fn item(
        &self,
        key: impl Into<String>,
        name: &str,
        items: &ItemRegistry,
    ) -> Result<ItemId, ContentError> {
        let code = self.qualified(name);
        items
            .id(&code)
            .ok_or_else(|| self.invalid(key, format!("unknown item {code}")))
    }

    /// Refuse a list that names one item twice. The code with the pack in front is the same
    /// item as the short one.
    pub(super) fn check_unique(
        &self,
        key: &str,
        items: impl IntoIterator<Item = ItemId>,
    ) -> Result<(), ContentError> {
        let mut seen = HashSet::new();
        if items.into_iter().all(|item| seen.insert(item)) {
            return Ok(());
        }
        Err(self.invalid(key, "names the same item twice"))
    }

    /// Find an item that comes about without a pot or a barrel.
    pub(super) fn product(
        &self,
        key: &str,
        name: &str,
        items: &ItemRegistry,
    ) -> Result<ItemId, ContentError> {
        let item = self.item(key, name, items)?;
        self.check_product(key, item, items)?;
        Ok(item)
    }

    /// Refuse a meal, which would come about without anything in it, and a liquid, which would
    /// come about without a vessel.
    pub(super) fn check_product(
        &self,
        key: &str,
        item: ItemId,
        items: &ItemRegistry,
    ) -> Result<(), ContentError> {
        let food = items.def(item).and_then(|def| def.food);
        self.check([
            (
                !food.as_ref().is_some_and(FoodDef::is_meal),
                key,
                "a meal only comes out of a pot",
            ),
            (
                !items.is_liquid(item),
                key,
                "a liquid only comes out of a barrel",
            ),
        ])
    }

    /// Find the group of items that a key refers to. All packs share the same groups.
    pub(super) fn tag(
        &self,
        key: impl Into<String>,
        name: &str,
        items: &ItemRegistry,
    ) -> Result<TagId, ContentError> {
        items
            .tag(name)
            .ok_or_else(|| self.invalid(key, format!("unknown tag {name}")))
    }

    /// Find the block that a key refers to, in this pack or a named one.
    pub(super) fn block(
        &self,
        key: impl Into<String>,
        name: &str,
        blocks: &BlockRegistry,
    ) -> Result<BlockId, ContentError> {
        let code = self.qualified(name);
        blocks
            .id(&code)
            // Air is what remains without a block, not something to refer to.
            .filter(|&id| id != BlockId::AIR)
            .ok_or_else(|| self.invalid(key, format!("unknown block {code}")))
    }

    /// Find the picture that a key refers to, always in this pack.
    pub(super) fn texture(
        &self,
        key: impl Into<String>,
        name: &str,
    ) -> Result<PathBuf, ContentError> {
        self.asset(PackLoader::TEXTURES, name, "png")
            .ok_or_else(|| self.invalid(key, format!("missing texture {name}")))
    }

    /// Find the model that a key refers to, always in this pack.
    pub(super) fn model(
        &self,
        key: impl Into<String>,
        name: &str,
    ) -> Result<Self, ContentError> {
        let path = self.asset(PackLoader::MODELS, name, "json");
        let path = path.ok_or_else(|| {
            self.invalid(key, format!("missing model {name}"))
        })?;
        Ok(Self {
            pack: self.pack,
            path,
        })
    }

    /// Find a file by its pack-relative name without leaving its directory.
    pub(super) fn asset(
        &self,
        directory: &str,
        name: &str,
        extension: &str,
    ) -> Option<PathBuf> {
        let path = self
            .pack
            .root
            .join(directory)
            .join(format!("{name}.{extension}"));
        (Path::new(name)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
            && path.is_file())
        .then_some(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whatever happens to the files while a pack loads, the sum tells what has been read.
    #[test]
    fn the_fingerprint_sums_up_what_has_been_read() {
        let dir = tempfile::tempdir().unwrap();
        let blocks = dir.path().join("test/blocks");
        fs::create_dir_all(&blocks).unwrap();
        let info = dir.path().join("test/pack.json");
        fs::write(info, r#"{"id":"test"}"#).unwrap();
        let first = blocks.join("first.json");
        fs::write(&first, "1").unwrap();
        let load = || PackLoader::discover(dir.path()).unwrap();
        let read = |packs: &[PackLoader]| {
            for file in PackLoader::files(packs, "blocks").unwrap() {
                file.text().unwrap();
            }
        };
        let packs = load();
        read(&packs);
        let sum = PackLoader::fingerprint(&packs);
        fs::remove_file(&first).unwrap();
        fs::write(blocks.join("second.json"), "2").unwrap();
        assert_eq!(PackLoader::fingerprint(&packs), sum);
        // The next session reads other rules.
        let later = load();
        read(&later);
        assert_ne!(PackLoader::fingerprint(&later), sum);
    }
}
