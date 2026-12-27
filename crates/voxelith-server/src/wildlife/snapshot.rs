//! Freeze the animals for the disk, whether they are entities or numbers.
use std::sync::Arc;

use bevy::{ecs::system::SystemParam, prelude::*};
use voxelith_core::{Fauna, Herd};

use super::{Animal, Pack, Packs, Wildlife};

/// Everything that belongs to a herd. Whoever is in somebody's arms belongs to none, and is
/// in the file of that player instead.
#[derive(SystemParam)]
pub(crate) struct HerdSnapshots<'w, 's> {
    wildlife: ResMut<'w, Wildlife>,
    animals: Query<'w, 's, &'static Animal>,
}

impl Pack {
    /// Copy the herd for the disk. The hours that nobody has worked out yet for animals in
    /// the care of people are not over.
    fn settled(&self) -> Herd {
        let mut herd = self.herd.clone();
        if !herd.is_wild() {
            herd.hour = self.kept;
        }
        herd
    }
}

impl Packs {
    /// Tell whether the disk may know another state. Whoever is awake changes all the time.
    fn is_news(&self) -> bool {
        self.dirty || self.list.iter().any(|pack| pack.awake)
    }

    /// Copy all herds with the present state of their animals.
    fn freeze(&self, animals: &Query<'_, '_, &Animal>) -> Arc<Fauna> {
        let herds = self.list.iter().map(|pack| {
            let mut herd = pack.settled();
            let awake =
                pack.members.iter().filter_map(|&it| animals.get(it).ok());
            herd.animals.extend(awake.map(|animal| animal.own));
            herd
        });
        self.fauna(herds.collect())
    }

    /// Put everything of a column together for its file.
    fn fauna(&self, herds: Vec<Herd>) -> Arc<Fauna> {
        Arc::new(Fauna {
            herds,
            school: self.school,
            hives: self.hives.clone(),
        })
    }
}

impl HerdSnapshots<'_, '_> {
    /// List the columns whose animals the disk may not know in this state.
    pub(crate) fn changed(
        &mut self,
    ) -> impl Iterator<Item = (IVec2, Arc<Fauna>)> {
        let animals = &self.animals;
        self.wildlife
            .columns
            .iter_mut()
            .filter(|(_, packs)| packs.is_news())
            .map(move |(&column, packs)| {
                packs.dirty = false;
                (column, packs.freeze(animals))
            })
    }

    /// Take the animals of a column out of memory, and return what the disk has to know.
    pub(crate) fn unload(
        &mut self,
        column: IVec2,
        commands: &mut Commands<'_, '_>,
    ) -> Option<Arc<Fauna>> {
        let mut packs = self.wildlife.columns.remove(&column)?;
        let news = packs.is_news();
        for pack in packs.list.iter_mut().filter(|pack| pack.awake) {
            pack.stow(self.animals.as_readonly(), commands);
        }
        news.then(|| {
            packs.fauna(packs.list.iter().map(Pack::settled).collect())
        })
    }
}
