//! Expand validated block templates before any registry or texture lookup.
use std::collections::HashSet;
use std::fmt;

use serde::{
    Deserialize, Deserializer,
    de::{DeserializeOwned, Error, IgnoredAny, MapAccess, SeqAccess, Visitor},
};
use serde_json::{Map, Value};

use super::{ContentError, pack::PackFile};

/// The names that a template expands into, and whether they differ in more than the name.
pub(super) enum Variants {
    /// A list of names. Only the placeholder tells them apart.
    Named(Vec<String>),
    /// Each name with the values that it has in place of those of the template. A key is
    /// the path of its value, spelled as in error messages: `shape.boxes[7]`. The index
    /// after the last one adds a value.
    Changed(Vec<String>),
}

impl Variants {
    /// The names of either form, in the order of the file.
    fn names(&self) -> &[String] {
        let (Self::Named(names) | Self::Changed(names)) = self;
        names
    }
}

impl<'de> Deserialize<'de> for Variants {
    /// Tell the two forms apart without losing repeated names or the path of an error.
    fn deserialize<D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Self, D::Error> {
        deserializer.deserialize_any(VariantsVisitor)
    }
}

/// The changed values of one name, of which only the paths matter at first.
struct Changes;

impl<'de> Deserialize<'de> for Changes {
    /// Refuse a path that is there twice, because the last value would win in silence.
    fn deserialize<D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Self, D::Error> {
        deserializer.deserialize_map(ChangesVisitor)
    }
}

/// Reads the paths of [`Changes`].
struct ChangesVisitor;

impl<'de> Visitor<'de> for ChangesVisitor {
    type Value = Changes;

    /// Say what a name comes with.
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a map from paths to values")
    }

    /// Look at every path.
    fn visit_map<A: MapAccess<'de>>(
        self,
        mut map: A,
    ) -> Result<Self::Value, A::Error> {
        let mut seen = HashSet::new();
        while let Some((path, _)) = map.next_entry::<String, IgnoredAny>()? {
            // Either could turn into another path of the same variant later.
            if path.contains(['/', '{']) {
                let reason = format!(
                    "expected {path} to have neither a slash nor a placeholder"
                );
                return Err(A::Error::custom(reason));
            }
            if !seen.insert(Variants::pointer(&path)) {
                let reason = format!("duplicate path {path}");
                return Err(A::Error::custom(reason));
            }
        }
        Ok(Changes)
    }
}

/// Reads a list of names, or a map from names to changed values.
struct VariantsVisitor;

impl<'de> Visitor<'de> for VariantsVisitor {
    type Value = Variants;

    /// Say what the field may hold.
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a list of names, or a map from names to changed values")
    }

    /// Read the form that only lists names.
    fn visit_seq<A: SeqAccess<'de>>(
        self,
        mut seq: A,
    ) -> Result<Self::Value, A::Error> {
        let mut names = Vec::new();
        while let Some(name) = seq.next_element()? {
            names.push(name);
        }
        Ok(Variants::Named(names))
    }

    /// Read the form with changes. Their values are read once the placeholder is gone.
    fn visit_map<A: MapAccess<'de>>(
        self,
        mut map: A,
    ) -> Result<Self::Value, A::Error> {
        let mut names = Vec::new();
        while let Some((name, Changes)) = map.next_entry()? {
            names.push(name);
        }
        Ok(Variants::Changed(names))
    }
}

/// A file that can stand for several blocks or items.
pub(super) trait Template: DeserializeOwned {
    const VARIANT: &str = "{variant}";
    const ROCK: &str = "{rock}";
    /// The key of the code that has to differ between the variants.
    const CODE: &str = "code";

    /// Borrow the code, which has to differ between the variants.
    fn code(&self) -> &str;

    /// Lend the variants, if there are any.
    fn variants(&self) -> Option<&Variants>;

    /// List the rocks in each of which all variants occur.
    fn rocks(&self) -> Option<&[String]> {
        None
    }

    /// Read everything in a file: all variants in each of the rocks, if there are any. The
    /// original schema is checked before any substitution.
    fn read(
        file: PackFile<'_>,
    ) -> Result<Vec<(Self, PackFile<'_>)>, ContentError> {
        let text = file.text()?;
        let block: Self = file.parse(&text)?;
        let Some(rocks) = block.rocks() else {
            return Self::read_variants(block, file, &text);
        };
        let field = ("rocks", Self::ROCK);
        let code = (Self::CODE, block.code());
        Variants::check(&file, code, field, rocks)?;
        let mut blocks = Vec::new();
        for name in rocks {
            let rock = file.about(name);
            let text = text.replace(Self::ROCK, name);
            let block = rock.parse(&text)?;
            blocks.extend(Self::read_variants(block, rock, &text)?);
        }
        Ok(blocks)
    }

    /// Read every variant of a template that no longer depends on a rock.
    fn read_variants<'a>(
        block: Self,
        file: PackFile<'a>,
        text: &str,
    ) -> Result<Vec<(Self, PackFile<'a>)>, ContentError> {
        let Some(variants) = block.variants() else {
            return Ok(vec![(block, file)]);
        };
        let field = ("variants", Self::VARIANT);
        let code = (Self::CODE, block.code());
        Variants::check(&file, code, field, variants.names())?;
        variants
            .names()
            .iter()
            .map(|name| {
                let variant = file.about(name);
                let text = text.replace(Self::VARIANT, name);
                let block = match variants {
                    Variants::Named(_) => variant.parse(&text)?,
                    Variants::Changed(_) => variant
                        .convert(Variants::changed(&variant, &text, name)?)?,
                };
                Ok((block, variant))
            })
            .collect()
    }
}

impl Variants {
    /// Turn a key such as `drops[0].count` into a JSON pointer. All spellings of one place give
    /// the same one.
    fn pointer(key: &str) -> String {
        key.replace('[', ".")
            .replace(']', "")
            .split('.')
            .map(|part| match part.parse::<usize>() {
                Ok(index) => format!("/{index}"),
                Err(_) => format!("/{part}"),
            })
            .collect()
    }

    /// Put the values of one variant in the places that their keys name.
    fn changed(
        file: &PackFile<'_>,
        text: &str,
        name: &str,
    ) -> Result<Value, ContentError> {
        let mut fields: Map<String, Value> = file.parse(text)?;
        let variants = fields.remove("variants").unwrap_or_default();
        let changes = variants.get(name).and_then(Value::as_object);
        let mut block = Value::Object(fields);
        for (key, value) in changes.into_iter().flatten() {
            let path = Self::pointer(key);
            let (parent, last) = path.rsplit_once('/').unwrap_or(("", &path));
            let place = last.parse().unwrap_or(usize::MAX);
            if path.split('/').nth(1) == Some("variants") {
                let reason = "the variants themselves cannot change";
                return Err(file.invalid(format!("variants.{name}"), reason));
            }
            match block.pointer_mut(parent) {
                Some(Value::Object(fields)) => {
                    fields.insert(last.to_owned(), value.clone());
                },
                Some(Value::Array(list)) if place <= list.len() => {
                    // Replaces nothing right after the last value.
                    let old = place..list.len().min(place + 1);
                    list.splice(old, [value.clone()]);
                },
                _ => {
                    return Err(file.invalid(
                        format!("variants.{name}"),
                        format!("the template has no place {key}"),
                    ));
                },
            }
        }
        Ok(block)
    }

    /// Check every name before expansion so replacements cannot change JSON syntax.
    fn check(
        file: &PackFile<'_>,
        (key, code): (&str, &str),
        (field, placeholder): (&str, &str),
        names: &[String],
    ) -> Result<(), ContentError> {
        if names.is_empty() {
            return Err(file.invalid(field, "expected at least one name"));
        }
        let mut seen = HashSet::with_capacity(names.len());
        for (index, name) in names.iter().enumerate() {
            let invalid =
                |reason| Err(file.invalid(format!("{field}[{index}]"), reason));
            if name.is_empty()
                || !name
                    .bytes()
                    .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-'))
            {
                return invalid("expected a name matching [a-z0-9-]+");
            }
            if !seen.insert(name) {
                return invalid("duplicate name");
            }
        }
        if !code.contains(placeholder) {
            let reason = format!("expected a code containing {placeholder}");
            return Err(file.invalid(key, reason));
        }
        Ok(())
    }
}
