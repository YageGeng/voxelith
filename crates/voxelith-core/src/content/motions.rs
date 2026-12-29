//! Find the motions of the traveller, which only clients read and play.
use std::{collections::BTreeMap, path::PathBuf};

use super::{
    ContentError,
    def::Remap,
    pack::{Known, PackBook, PackFile},
};

/// The file of every motion by its name. A later pack replaces motions of the same name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MotionBook(pub BTreeMap<String, PathBuf>);

impl PackBook for MotionBook {
    const DIRECTORY: &'static str = "motions";

    /// Remember the file. The client knows the skeleton that it has to fit.
    fn read(
        &mut self,
        file: &PackFile<'_>,
        _known: Known<'_>,
    ) -> Result<(), ContentError> {
        let name = file.path.file_stem().unwrap_or_default();
        self.0
            .insert(name.to_string_lossy().into_owned(), file.path.clone());
        Ok(())
    }

    /// Keep everything, since no motion names a block or an item.
    fn remapped(&self, _ids: &Remap<'_>) -> Self {
        self.clone()
    }
}
