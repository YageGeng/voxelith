//! Everything alive in one column besides its plants, as the disk keeps it.
use std::borrow::Cow;

use glam::IVec2;
use serde::{Deserialize, Serialize};
use typed_builder::TypedBuilder;

use crate::{
    BlockPos, CodecError, Content, Herd, Hive, Individual, Plight, School,
};

/// The herds, the fish and the bees of one column.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Fauna {
    pub herds: Vec<Herd>,
    /// Nobody has ever fished here without one.
    pub school: Option<School>,
    /// The hives that people have put up. Wild nests need no record.
    pub hives: Vec<Hive>,
}

/// One herd on the disk. Codes replace the IDs of the session.
#[derive(Serialize, Deserialize, TypedBuilder)]
struct SavedHerd<'a> {
    species: &'a str,
    home: BlockPos,
    room: u8,
    stock: f64,
    hour: f64,
    animals: Cow<'a, [Individual]>,
}

impl SavedHerd<'_> {
    /// Refuse numbers that no herd of this column could ever have.
    fn is_valid(&self, column: IVec2) -> bool {
        self.home.in_world()
            && self.home.column() == column
            && (0. ..=f64::from(self.room)).contains(&self.stock)
            && self.hour.is_finite()
            && self.animals.iter().all(|own| {
                // Animals in traps move to the column of the trap.
                let trap = match own.plight {
                    Plight::Trapped { trap, .. } => trap,
                    _ => self.home,
                };
                own.is_valid() && trap.column() == column
            })
    }
}

/// The layout of the file of one column.
#[derive(Serialize, Deserialize)]
struct SavedFauna<'a> {
    #[serde(borrow)]
    herds: Vec<SavedHerd<'a>>,
    school: Option<School>,
    hives: Cow<'a, [Hive]>,
}

impl Fauna {
    /// Freeze everything that lives in a column.
    pub fn to_saved_bytes(&self, content: &Content) -> Vec<u8> {
        let herds = self
            .herds
            .iter()
            .map(|herd| {
                SavedHerd::builder()
                    .species(&herd.def(content).code)
                    .home(herd.home)
                    .room(herd.room)
                    .stock(herd.stock)
                    .hour(herd.hour)
                    .animals(Cow::Borrowed(&herd.animals))
                    .build()
            })
            .collect();
        let saved = SavedFauna {
            herds,
            school: self.school,
            hives: Cow::Borrowed(&self.hives),
        };
        postcard::to_stdvec(&saved).expect("animals serialize into a vector")
    }

    /// Restore the animals of a column. Species that the packs no longer have are gone.
    pub fn from_saved_bytes(
        bytes: &[u8],
        column: IVec2,
        content: &Content,
    ) -> Result<Self, CodecError> {
        let (saved, rest) = postcard::take_from_bytes::<SavedFauna<'_>>(bytes)?;
        if !rest.is_empty() {
            let what = "trailing bytes after the hives".to_owned();
            return Err(CodecError::Corrupt(what));
        }
        let place = |hive: &Hive| hive.pos.column() == column;
        if !saved.school.is_none_or(|it| it.is_valid())
            || !saved.hives.iter().all(|it| it.is_valid() && place(it))
        {
            let what = "invalid fish or bees".to_owned();
            return Err(CodecError::Corrupt(what));
        }
        let mut herds: Vec<Herd> = Vec::with_capacity(saved.herds.len());
        for it in saved.herds {
            if !it.is_valid(column) {
                return Err(CodecError::Corrupt(format!(
                    "invalid herd of {}",
                    it.species
                )));
            }
            let Some(species) = content.animals.id(it.species) else {
                tracing::warn!(
                    "a saved herd of unknown {} is gone",
                    it.species
                );
                continue;
            };
            let herd = Herd::builder()
                .species(species)
                .home(it.home)
                .room(it.room)
                .stock(it.stock)
                .hour(it.hour)
                .animals(it.animals.into_owned())
                .build();
            // Animals find their herd by its species and by whether it is wild.
            let twin = |old: &Herd| {
                old.species == species && old.is_wild() == herd.is_wild()
            };
            if herds.iter().any(twin) {
                return Err(CodecError::Corrupt(format!(
                    "two herds of {}",
                    it.species
                )));
            }
            herds.push(herd);
        }
        Ok(Self {
            herds,
            school: saved.school,
            hives: saved.hives.into_owned(),
        })
    }
}
