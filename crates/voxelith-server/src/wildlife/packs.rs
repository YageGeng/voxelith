//! Everything alive in one column, and whether the disk knows about it.
use std::sync::Arc;

use bevy::prelude::*;
use typed_builder::TypedBuilder;
use voxelith_core::{AnimalId, BlockPos, Fauna, Herd, Hive, School};

use super::{Animal, Pack};
use crate::world::Stamp;

/// Everything alive in one resident column.
#[derive(TypedBuilder)]
pub(super) struct Packs {
    pub(super) list: Vec<Pack>,
    /// Nobody has ever fished here without one.
    #[builder(default)]
    school: Option<School>,
    /// How many places of the ground plan have water, for as long as the layers are still
    /// the same.
    #[builder(default)]
    pub(super) surface: Option<(Stamp, usize)>,
    pub(super) hives: Vec<Hive>,
    /// Whether somebody has looked for hives here since the column came into memory. From
    /// then on every change is reported.
    #[builder(default)]
    pub(super) searched: bool,
    /// Whether the disk has another state than this one. One file holds the herds, the fish
    /// and the hives, so one mark is enough for all of them.
    #[builder(default)]
    dirty: bool,
}

impl From<Fauna> for Packs {
    /// Take over a column as the disk has it.
    fn from(fauna: Fauna) -> Self {
        Self::builder()
            .list(fauna.herds.into_iter().map(Pack::from).collect())
            .school(fauna.school)
            .hives(fauna.hives)
            .build()
    }
}

impl Packs {
    /// Remember that the disk has to hear of this column.
    pub(super) fn touch(&mut self) {
        self.dirty = true;
    }

    /// Tell what somebody has found out about the fish so far.
    pub(super) fn school(&self) -> Option<School> {
        self.school
    }

    /// Write down how the fish are doing.
    pub(super) fn set_school(&mut self, school: School) {
        self.dirty |= self.school != Some(school);
        self.school = Some(school);
    }

    /// Return everything that the disk may not know yet, which it does from now on.
    pub(super) fn take_news(
        &mut self,
        animals: Query<'_, '_, &'static Animal>,
    ) -> Option<Arc<Fauna>> {
        // Whoever is awake changes all the time.
        let news = self.dirty || self.list.iter().any(|pack| pack.awake);
        self.dirty = false;
        if !news {
            return None;
        }
        let herds = self.list.iter().map(|pack| {
            // The hours that nobody has worked out yet for animals in the care of people
            // are not over.
            let hour = if pack.herd.is_wild() {
                pack.herd.hour
            } else {
                pack.kept
            };
            Herd {
                hour,
                animals: pack.everyone(animals).copied().collect(),
                ..pack.herd
            }
        });
        Some(Arc::new(Fauna {
            herds: herds.collect(),
            school: self.school,
            hives: self.hives.clone(),
        }))
    }

    /// Find the wild herd of a species, or the one that players have put together.
    pub(super) fn find(
        &mut self,
        species: AnimalId,
        wild: bool,
    ) -> Option<&mut Pack> {
        self.list.iter_mut().find(|pack| {
            pack.herd.species == species && pack.herd.is_wild() == wild
        })
    }

    /// Find the herd that takes over an animal that was put down or caught here, or start
    /// it. That never is a wild herd, whose land has no part in the animal.
    pub(super) fn host(
        &mut self,
        species: AnimalId,
        home: BlockPos,
        hour: f64,
    ) -> &mut Pack {
        self.touch();
        let found =
            |pack: &Pack| pack.herd.species == species && !pack.herd.is_wild();
        let place = self.list.iter().position(found).unwrap_or_else(|| {
            let herd = Herd::builder()
                .species(species)
                .home(home)
                .room(0)
                .stock(0.)
                .hour(hour);
            self.list.push(herd.build().into());
            self.list.len() - 1
        });
        self.list.get_mut(place).expect("found or pushed")
    }
}
