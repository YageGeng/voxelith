//! Freeze the animals for the disk, whether they are entities or numbers.
use std::sync::Arc;

use bevy::{ecs::system::SystemParam, prelude::*};
use voxelith_core::{ColumnPos, Fauna};

use super::{Animal, Wildlife};

/// Everything that belongs to a herd. Whoever is in somebody's arms belongs to none, and is
/// in the file of that player instead.
#[derive(SystemParam)]
pub(crate) struct HerdSnapshots<'w, 's> {
    wildlife: ResMut<'w, Wildlife>,
    animals: Query<'w, 's, &'static Animal>,
}

impl HerdSnapshots<'_, '_> {
    /// List the columns whose animals the disk may not know in this state.
    pub(crate) fn changed(
        &mut self,
    ) -> impl Iterator<Item = (ColumnPos, Arc<Fauna>)> {
        let animals = self.animals;
        let Wildlife {
            columns, sealed, ..
        } = &mut *self.wildlife;
        let columns = columns.iter_mut();
        let columns = columns.filter(|(column, _)| !sealed.contains(*column));
        columns.filter_map(move |(&column, packs)| {
            Some((column, packs.take_news(animals)?))
        })
    }

    /// Take the animals of a column out of memory, and return what the disk has to know.
    pub(crate) fn unload(
        &mut self,
        column: ColumnPos,
        commands: &mut Commands<'_, '_>,
    ) -> Option<Arc<Fauna>> {
        let mut packs = self.wildlife.columns.remove(&column)?;
        let sealed = self.wildlife.sealed.remove(&column);
        let news = packs.take_news(self.animals).filter(|_| !sealed);
        for pack in packs.list.iter_mut().filter(|pack| pack.awake) {
            pack.stow(self.animals, commands);
        }
        news
    }
}
