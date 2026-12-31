//! The sixteen colors of the dyes, which blocks and clothes share.
use serde::{Deserialize, Serialize};

/// What color somebody has given to a garment. The order is that of the colored blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Dye {
    White,
    Silver,
    Gray,
    Black,
    Brown,
    Red,
    Orange,
    Yellow,
    Lime,
    Green,
    Cyan,
    Sky,
    Blue,
    Purple,
    Magenta,
    Pink,
}

impl Dye {
    /// Tell the key of its name and its color in sRGB, the one that the pictures of the colored
    /// blocks are painted with.
    fn look(self) -> (&'static str, [u8; 3]) {
        match self {
            Self::White => ("dye.white", [230, 225, 214]),
            Self::Silver => ("dye.silver", [169, 167, 159]),
            Self::Gray => ("dye.gray", [95, 97, 99]),
            Self::Black => ("dye.black", [38, 37, 42]),
            Self::Brown => ("dye.brown", [118, 80, 47]),
            Self::Red => ("dye.red", [169, 58, 50]),
            Self::Orange => ("dye.orange", [214, 122, 44]),
            Self::Yellow => ("dye.yellow", [224, 184, 63]),
            Self::Lime => ("dye.lime", [147, 180, 68]),
            Self::Green => ("dye.green", [76, 115, 56]),
            Self::Cyan => ("dye.cyan", [47, 133, 135]),
            Self::Sky => ("dye.sky", [114, 169, 207]),
            Self::Blue => ("dye.blue", [58, 78, 155]),
            Self::Purple => ("dye.purple", [117, 67, 150]),
            Self::Magenta => ("dye.magenta", [180, 80, 143]),
            Self::Pink => ("dye.pink", [222, 152, 166]),
        }
    }

    /// Name the text that puts the color before the name of an item.
    pub fn key(self) -> &'static str {
        self.look().0
    }

    /// Tell the color itself, in sRGB.
    pub fn rgb(self) -> [u8; 3] {
        self.look().1
    }
}
