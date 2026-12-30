//! What a player knows of the land: a picture of it, seen from above, and marks on it.
mod reading;
mod waypoint;
pub use reading::{OreSign, Reading, Readings};
pub use waypoint::{
    Waypoint, WaypointError, WaypointIcon, WaypointName, Waypoints,
};

use std::{collections::BTreeMap, fmt, sync::Arc};

use glam::IVec2;
use serde::{
    Deserialize, Deserializer, Serialize, Serializer,
    de::{Error, Visitor},
};

use crate::{
    CHUNK_BITS, COLUMN_CELLS, CodecError, ColumnPos, WorldBorder,
    chunk::Checksummed, content::Quotable,
};

/// How much the players of a world may know about where they are.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum MapRule {
    #[default]
    Full,
    /// There is a map, but nothing in the game tells any coordinates.
    Plain,
    /// There is neither a map nor a waypoint.
    Off,
}

/// The picture of one column, one pixel per cell in the order of [`crate::LocalIndex::column`].
///
/// Copies share the same pixels, so nobody has to keep count of them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MapTile(Arc<[u16; COLUMN_CELLS]>);

impl Quotable for MapTile {
    /// Tell how far the map grows around a player.
    fn rule(field: &str) -> Option<f64> {
        (field == "reach").then_some(Self::REACH)
    }
}

impl MapTile {
    /// How far a player sees the land well enough to draw it, from the feet to the middle of
    /// a column.
    pub const REACH: f64 = 128.;
    /// Stands for a cell that nobody has seen.
    const UNSEEN: u16 = 0;
    /// The darkest color that differs from an unseen cell.
    const BLACK: u16 = 1;

    /// Squeeze a color of the screen into the 5, 6 and 5 bits of a pixel.
    pub fn pack([red, green, blue]: [u8; 3]) -> u16 {
        let bits = |value: u8, bits: u32| {
            let most = (1 << bits) - 1;
            (u16::from(value) * most + 127) / 255
        };
        let color = bits(red, 5) << 11 | bits(green, 6) << 5 | bits(blue, 5);
        color.max(Self::BLACK)
    }

    /// Restore the color of a pixel, or nothing if nobody has seen the cell.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "every channel is scaled to one byte"
    )]
    pub fn unpack(pixel: u16) -> Option<[u8; 3]> {
        let byte = |shift: u32, bits: u32| {
            let most = (1 << bits) - 1;
            ((u32::from(pixel >> shift) & most) * 255 / most) as u8
        };
        (pixel != Self::UNSEEN).then(|| [byte(11, 5), byte(5, 6), byte(0, 5)])
    }

    /// Read all pixels in their order.
    pub fn pixels(&self) -> &[u16; COLUMN_CELLS] {
        &self.0
    }

    /// Tell how far the middle of a column is from a place, squared, in blocks. Any column
    /// that a message can name will do.
    pub fn distance_squared(column: ColumnPos, x: f64, z: f64) -> f64 {
        let edge = f64::from(1 << CHUNK_BITS);
        let middle = (column.as_dvec2() + 0.5) * edge;
        middle.distance_squared(glam::DVec2::new(x, z))
    }
}

impl From<Box<[u16; COLUMN_CELLS]>> for MapTile {
    /// Take over a finished picture.
    fn from(pixels: Box<[u16; COLUMN_CELLS]>) -> Self {
        Self(pixels.into())
    }
}

impl Serialize for MapTile {
    /// Write two bytes for every pixel, whatever its color is, and all of them at once.
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        let bytes = self.0.map(u16::to_le_bytes);
        to.serialize_bytes(bytes.as_flattened())
    }
}

impl<'de> Deserialize<'de> for MapTile {
    /// Read all pixels at once.
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        from.deserialize_bytes(Pixels)
    }
}

/// Takes in the bytes of a tile.
struct Pixels;

impl Visitor<'_> for Pixels {
    type Value = MapTile;

    /// Describe a tile in an error.
    fn expecting(&self, text: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(text, "two bytes for each of {COLUMN_CELLS} pixels")
    }

    /// Refuse a picture of any other size, whether it comes from a file or from a client.
    fn visit_bytes<E: Error>(self, bytes: &[u8]) -> Result<MapTile, E> {
        let (pixels, rest) = bytes.as_chunks();
        if pixels.len() != COLUMN_CELLS || !rest.is_empty() {
            return Err(E::invalid_length(bytes.len(), &self));
        }
        let mut tile = Box::new([MapTile::UNSEEN; COLUMN_CELLS]);
        for (pixel, bytes) in tile.iter_mut().zip(pixels) {
            *pixel = u16::from_le_bytes(*bytes);
        }
        Ok(tile.into())
    }
}

/// A sheet of the map, counted in sheets of [`MapSheet::COLUMNS`] columns along X and Z.
#[derive(
    Copy, Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct SheetPos(pub IVec2);

impl std::fmt::Display for SheetPos {
    /// Write the sheet like its vector, such as `[3, -4]`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl std::ops::Deref for SheetPos {
    type Target = IVec2;

    /// Read the numbers of a sheet like those of any other vector.
    fn deref(&self) -> &IVec2 {
        &self.0
    }
}

/// The known part of 8 by 8 columns, which share one file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "BTreeMap<u8, MapTile>")]
pub struct MapSheet(BTreeMap<u8, MapTile>);

impl MapSheet {
    /// The columns along one edge occupy this many bits.
    const BITS: u32 = 3;
    /// The columns along one edge.
    pub const COLUMNS: i32 = 1 << Self::BITS;
    /// The cells along one edge.
    pub const CELLS: i32 = Self::COLUMNS << CHUNK_BITS;
    /// The columns of a whole sheet.
    pub const TILES: u8 = 1 << (2 * Self::BITS);

    /// Name the sheet that a column is on.
    pub fn of(column: ColumnPos) -> SheetPos {
        SheetPos(column.0 >> Self::BITS)
    }

    /// Name the place of a column on its sheet.
    #[expect(
        clippy::cast_sign_loss,
        clippy::cast_possible_truncation,
        reason = "the masked bits are small and positive"
    )]
    pub fn slot(column: ColumnPos) -> u8 {
        let place = column.0 & (Self::COLUMNS - 1);
        (place.x | place.y << Self::BITS) as u8
    }

    /// Find the column in one place of a sheet.
    pub fn column(sheet: SheetPos, slot: u8) -> ColumnPos {
        let slot = i32::from(slot);
        let place = IVec2::new(slot & (Self::COLUMNS - 1), slot >> Self::BITS);
        ColumnPos((sheet.0 << Self::BITS) + place)
    }

    /// Tell whether any column of a sheet lies between the walls of the world.
    pub fn is_inside(sheet: SheetPos, border: WorldBorder) -> bool {
        let (first, last) = border.chunk_range().into_inner();
        // The columns themselves could be too far out for a number.
        let range = first >> Self::BITS..=last >> Self::BITS;
        range.contains(&sheet.x) && range.contains(&sheet.y)
    }

    /// Tell whether nothing on the sheet is known.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Count the bytes that the pixels of the sheet take in memory.
    pub fn size(&self) -> usize {
        self.0.len() * size_of::<[u16; COLUMN_CELLS]>()
    }

    /// Look up a column, which has to be on this sheet.
    pub fn get(&self, column: ColumnPos) -> Option<&MapTile> {
        self.0.get(&Self::slot(column))
    }

    /// Draw a column, which has to be on this sheet, over whatever was there.
    pub fn insert(&mut self, column: ColumnPos, tile: MapTile) {
        self.0.insert(Self::slot(column), tile);
    }

    /// Put a newer version of the same sheet over this one.
    pub fn overlay(&mut self, newer: &Self) {
        let tiles = newer.0.iter();
        self.0
            .extend(tiles.map(|(&slot, tile)| (slot, tile.clone())));
    }

    /// List everything that is known together with its place.
    pub fn tiles(&self) -> impl Iterator<Item = (u8, &MapTile)> {
        self.0.iter().map(|(&slot, tile)| (slot, tile))
    }

    /// Freeze the sheet for its file.
    pub fn to_saved_bytes(&self) -> Vec<u8> {
        Checksummed(self).to_bytes()
    }

    /// Restore a sheet, or tell what is wrong with its file.
    pub fn from_saved_bytes(bytes: &[u8]) -> Result<Self, CodecError> {
        Ok(Checksummed::from_bytes(bytes)?.0)
    }
}

impl TryFrom<BTreeMap<u8, MapTile>> for MapSheet {
    type Error = &'static str;

    /// Refuse columns that are not on a sheet.
    fn try_from(tiles: BTreeMap<u8, MapTile>) -> Result<Self, Self::Error> {
        if tiles.keys().any(|&slot| slot >= Self::TILES) {
            return Err("a map sheet has 64 tiles");
        }
        Ok(Self(tiles))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Everything seen differs from the unseen, and a saved color comes back as it was.
    #[test]
    fn colors_survive_their_pixels() {
        assert_eq!(MapTile::unpack(0), None);
        let near = |a: u8, b: u8| a.abs_diff(b) <= 8;
        for color in [[0; 3], [255; 3], [90, 130, 60], [1, 2, 3], [40, 80, 160]]
        {
            let pixel = MapTile::pack(color);
            let shown = MapTile::unpack(pixel).unwrap();
            assert!(color.iter().zip(shown).all(|(&a, b)| near(a, b)));
            assert_eq!(MapTile::pack(shown), pixel, "{color:?}");
        }
        assert_eq!(MapTile::unpack(MapTile::pack([255; 3])), Some([255; 3]));
    }

    /// Every column has one place, also to the west and to the north of the middle.
    #[test]
    fn columns_find_their_sheet() {
        for (x, z, sheet) in [
            (0, 0, [0, 0]),
            (7, 8, [0, 1]),
            (-1, -8, [-1, -1]),
            (-9, 63, [-2, 7]),
            (i32::MIN, i32::MAX, [i32::MIN >> 3, i32::MAX >> 3]),
        ] {
            let column = ColumnPos::new(x, z);
            let sheet = SheetPos(IVec2::from(sheet));
            assert_eq!(MapSheet::of(column), sheet);
            assert_eq!(MapSheet::column(sheet, MapSheet::slot(column)), column);
        }
        let slots = 0..MapSheet::TILES;
        let places =
            slots.map(|slot| MapSheet::column(SheetPos(IVec2::ONE), slot));
        assert!(places.map(MapSheet::slot).eq(0..MapSheet::TILES));
    }

    /// A sheet counts as soon as one of its columns has a cell in the world, and no number is
    /// too large to ask about.
    #[test]
    fn sheets_end_with_the_world() {
        let border = WorldBorder(257);
        for (x, z, inside) in [
            (0, 0, true),
            (1, -2, true),
            (2, 0, false),
            (0, -3, false),
            (i32::MAX, 0, false),
            (0, i32::MIN, false),
            // Its columns would wrap around into the middle of the world.
            (1 << 29, 1 << 29, false),
        ] {
            let sheet = SheetPos(IVec2::new(x, z));
            assert_eq!(MapSheet::is_inside(sheet, border), inside, "{sheet:?}");
        }
    }

    /// A sheet comes back from its file. Any flipped bit and any wrong size are found out.
    #[test]
    fn sheets_round_trip_and_reject_damage() {
        let tile = |color| MapTile::from(Box::new([color; COLUMN_CELLS]));
        let mut sheet = MapSheet::default();
        let column = ColumnPos::new(-1, 5);
        sheet.insert(column, tile(7));
        let mut newer = MapSheet::default();
        newer.insert(column, tile(8));
        newer.insert(ColumnPos::default(), tile(9));
        sheet.overlay(&newer);
        assert_eq!(sheet, newer);
        let bytes = sheet.to_saved_bytes();
        // The count, two places with their lengths, the pixels and the checksum.
        assert_eq!(bytes.len(), 1 + 2 * (1 + 2 + 2048) + 4);
        assert_eq!(MapSheet::from_saved_bytes(&bytes).unwrap(), sheet);
        for at in [0, 5, 3000, bytes.len() - 1] {
            let mut damaged = bytes.clone();
            damaged[at] ^= 4;
            MapSheet::from_saved_bytes(&damaged).unwrap_err();
        }
        MapSheet::from_saved_bytes(&bytes[..bytes.len() - 1]).unwrap_err();
        MapSheet::from_saved_bytes(&[]).unwrap_err();
        // A sound checksum does not make up for a wrong place or size.
        for (slot, size) in [(64_u8, 2048), (0, 2047), (0, 2050), (0, 0)] {
            let raw = BTreeMap::from([(slot, vec![1_u8; size])]);
            let bytes = Checksummed(raw).to_bytes();
            MapSheet::from_saved_bytes(&bytes).unwrap_err();
        }
    }
}
