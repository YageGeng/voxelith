//! Expand validated block templates before any registry or texture lookup.
use std::collections::HashSet;

use serde::{Deserialize, Deserializer};

use super::{ContentError, blocks::Block, pack::PackFile};

impl Block {
    pub(super) const VARIANT: &str = "{variant}";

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

    /// Read every block of a file. The original schema is checked before any substitution.
    pub(super) fn read(
        file: PackFile<'_>,
    ) -> Result<Vec<(Self, PackFile<'_>)>, ContentError> {
        let text = file.text()?;
        let block: Self = file.parse(&text)?;
        let Some(names) = &block.variants else {
            return Ok(vec![(block, file)]);
        };
        Self::validate_variants(&file, &block.code, names)?;
        names
            .iter()
            .map(|name| {
                // Only diagnostics use the suffix. Textures resolve against the original pack.
                let mut variant = file.clone();
                variant.path.as_mut_os_string().push(format!("#{name}"));
                let block =
                    variant.parse(&text.replace(Self::VARIANT, name))?;
                Ok((block, variant))
            })
            .collect()
    }

    /// Check every name before expansion so replacements cannot change JSON syntax.
    fn validate_variants(
        file: &PackFile<'_>,
        code: &str,
        names: &[String],
    ) -> Result<(), ContentError> {
        if names.is_empty() {
            return Err(
                file.invalid("variants", "expected at least one variant")
            );
        }
        let mut seen = HashSet::with_capacity(names.len());
        for (index, name) in names.iter().enumerate() {
            let invalid = |reason| {
                Err(file.invalid(format!("variants[{index}]"), reason))
            };
            if name.is_empty()
                || !name
                    .bytes()
                    .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-'))
            {
                return invalid("expected a name matching [a-z0-9-]+");
            }
            if !seen.insert(name) {
                return invalid("duplicate variant name");
            }
        }
        if !code.contains(Self::VARIANT) {
            return Err(
                file.invalid("code", "expected a code containing {variant}")
            );
        }
        Ok(())
    }
}
