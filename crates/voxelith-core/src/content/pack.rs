//! Find the files of content packs and name the place of every error in them.
use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;

use super::{
    AnimalBook, BlockRegistry, ContentError, Crop, FoodDef, Handbook, ItemId,
    ItemRegistry, MealBook, PatternLinks, ProcessBook, RecipeBook, StableBook,
    TagId, Translations, TrapBook, blocks::BlockLinks, colormap::Colormaps,
    def::Remap,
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
}

impl PackLoader {
    /// The models of blocks, items and animals.
    const MODELS: &str = "models";
    pub(super) const SOUNDS: &str = "sounds";
    const TEXTURES: &str = "textures";
    /// The directories that give a pack a purpose.
    const CONTENT: [&str; 19] = [
        AnimalBook::DIRECTORY,
        <Option<Apiary>>::DIRECTORY,
        BlockRegistry::DIRECTORY,
        PatternLinks::CLAY,
        Colormaps::DIRECTORY,
        Crop::DIRECTORY,
        Handbook::DIRECTORY,
        <Option<FireContent>>::DIRECTORY,
        ItemRegistry::DIRECTORY,
        <Option<Kiln>>::DIRECTORY,
        PatternLinks::STONE,
        Translations::DIRECTORY,
        MealBook::DIRECTORY,
        Self::MODELS,
        ProcessBook::DIRECTORY,
        RecipeBook::DIRECTORY,
        StableBook::DIRECTORY,
        TrapBook::DIRECTORY,
        // The generator reads these itself, from the only pack that has them.
        "worldgen",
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
                };
                let file = PackFile {
                    path: pack.root.join("pack.json"),
                    pack: &pack,
                };
                let info: PackInfo = file.read()?;
                pack.check_directories(&file)?;
                pack.id = info.id;
                Ok(pack)
            })
            .collect()
    }

    /// Refuse a pack without content, and any directory that nobody would ever read. A
    /// misspelled one would otherwise vanish without a word.
    fn check_directories(
        &self,
        info: &PackFile<'_>,
    ) -> Result<(), ContentError> {
        let mut filled = false;
        for path in Self::entries(&self.root)? {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            // Editors and version control keep their own things there.
            if name.starts_with('.') || !path.is_dir() {
                continue;
            }
            let content = Self::CONTENT.contains(&&*name);
            if !content && !Self::AUXILIARY.contains(&&*name) {
                let reason = format!("unknown directory {name}");
                return Err(info.invalid(".", reason));
            }
            filled |= content;
        }
        info.check([(filled, ".", "the pack has no content")])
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
            .filter(|file| file.extension().is_some_and(|ext| ext == "json"))
            .map(|path| PackFile { pack: self, path })
            .collect())
    }

    /// Propagate directory iteration failures so incomplete packs cannot load.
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
    /// Read the original text, so that a template can be expanded in it.
    pub(super) fn text(&self) -> Result<String, ContentError> {
        fs::read_to_string(&self.path).map_err(|source| ContentError::Io {
            file: self.path.clone(),
            source,
        })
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

    /// Name a definition of this file in the namespace of its pack.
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

    /// Find an item that comes about without a pot.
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

    /// Refuse a meal, which would come about without anything in it.
    pub(super) fn check_product(
        &self,
        key: &str,
        item: ItemId,
        items: &ItemRegistry,
    ) -> Result<(), ContentError> {
        let food = items.def(item).and_then(|def| def.food);
        self.check([(
            !food.as_ref().is_some_and(FoodDef::is_meal),
            key,
            "a meal only comes out of a pot",
        )])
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
