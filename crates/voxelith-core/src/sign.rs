//! The text on a sign, with the only place that decides what may be written on one.
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::content::Quotable;

/// Text that fits on a sign. It may be empty.
///
/// Messages and saves are deserialized through the same check as typed text.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct SignText(String);

/// Why a text cannot stand on a sign. The message never repeats the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum SignTextError {
    #[error("a sign holds at most {} characters", SignText::MAX_CHARS)]
    TooLong,
    #[error("a sign holds at most {} lines", SignText::MAX_LINES)]
    TooManyLines,
    #[error("a sign holds no control characters but line breaks")]
    Control,
}

impl Quotable for SignText {
    /// Tell how much fits on a sign.
    fn rule(field: &str) -> Option<f64> {
        Some(match field {
            "chars" => Self::MAX_CHARS as f64,
            "lines" => Self::MAX_LINES as f64,
            _ => return None,
        })
    }
}

impl SignText {
    /// Unicode scalar values, with every line break counting as one.
    pub const MAX_CHARS: usize = 48;
    pub const MAX_LINES: usize = 4;

    /// Count characters and lines the way the limits do. Empty text has one line.
    pub fn size(text: &str) -> (usize, usize) {
        (text.chars().count(), text.split('\n').count())
    }

    /// Borrow the text to show it.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for SignText {
    type Error = SignTextError;

    /// Accept text within the limits.
    fn try_from(text: String) -> Result<Self, Self::Error> {
        let (chars, lines) = Self::size(&text);
        if chars > Self::MAX_CHARS {
            return Err(SignTextError::TooLong);
        }
        if lines > Self::MAX_LINES {
            return Err(SignTextError::TooManyLines);
        }
        if text.chars().any(|c| c.is_control() && c != '\n') {
            return Err(SignTextError::Control);
        }
        Ok(Self(text))
    }
}
