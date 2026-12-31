//! The rules of the game on the shipped content, without a server around them.
mod alloys;
mod barrel;
mod bees;
mod fire;
mod gearing;
mod herd;
mod ironwork;
mod kilnwork;
mod metalwork;
mod pen;
mod pot;
mod power;
mod room;
mod steelwork;
mod vitals;
mod water;

use std::{path::Path, sync::LazyLock};

use voxelith_core::{BlockRegistry, Content};

/// The pack that every world uses.
struct Shipped;

impl Shipped {
    /// Copy the pack. It is loaded only once for all tests.
    fn content() -> Content {
        static PACK: LazyLock<Content> = LazyLock::new(|| {
            Content::load(Path::new(BlockRegistry::BUNDLED_CONTENT))
                .expect("base pack")
        });
        PACK.clone()
    }
}
