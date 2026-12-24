//! Expand validated block templates before any registry or texture lookup.
use std::collections::HashSet;

use serde::{Deserialize, Deserializer};

use super::{
    ContentError, PackLoader,
    blocks::{Block, BlockFile},
};

impl Block {
    /// Require a real value when the field is present, leaving omission to Serde's default.
    pub(super) fn deserialize_present<'de, T, D>(
        deserializer: D,
    ) -> Result<Option<T>, D::Error>
    where
        T: Deserialize<'de>,
        D: Deserializer<'de>,
    {
        T::deserialize(deserializer).map(Some)
    }
}

impl BlockFile<'_> {
    pub(super) const VARIANT: &str = "{variant}";

    /// Read once and parse the original schema before substituting any text.
    pub(super) fn load(self) -> Result<(), ContentError> {
        let source = std::fs::read_to_string(self.file).map_err(|source| {
            ContentError::Io {
                file: self.file.to_owned(),
                source,
            }
        })?;
        let block: Block =
            PackLoader::parse_json(self.file, source.as_bytes())?;
        let Some(names) = block.variants else {
            return self.resolve(block);
        };
        self.validate_variants(&block.code, &names)?;
        for name in names {
            // Only diagnostics use the suffix. Textures resolve against the original pack.
            let mut file = self.file.to_owned();
            file.as_mut_os_string().push(format!("#{name}"));
            let expanded = source.replace(Self::VARIANT, &name);
            let block = PackLoader::parse_json(&file, expanded.as_bytes())?;
            BlockFile {
                loader: self.loader,
                pack: self.pack,
                file: &file,
            }
            .resolve(block)?;
        }
        Ok(())
    }

    /// Check every name before expansion so replacements cannot change JSON syntax.
    fn validate_variants(
        &self,
        code: &str,
        names: &[String],
    ) -> Result<(), ContentError> {
        if names.is_empty() {
            return Err(ContentError::invalid(
                self.file,
                "variants",
                "expected at least one variant",
            ));
        }
        let mut seen = HashSet::with_capacity(names.len());
        for (index, name) in names.iter().enumerate() {
            let invalid = |reason| {
                ContentError::invalid(
                    self.file,
                    format!("variants[{index}]"),
                    reason,
                )
            };
            if name.is_empty()
                || !name
                    .bytes()
                    .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-'))
            {
                return Err(invalid("expected a name matching [a-z0-9-]+"));
            }
            if !seen.insert(name) {
                return Err(invalid("duplicate variant name"));
            }
        }
        if !code.contains(Self::VARIANT) {
            return Err(ContentError::invalid(
                self.file,
                "code",
                "expected a code containing {variant}",
            ));
        }
        Ok(())
    }
}
