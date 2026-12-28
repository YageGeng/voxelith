//! The pictures of the sky that every session shares.
use std::{path::Path, sync::Arc};

use bevy::prelude::*;
use voxelith_mesh::clouds::CloudDensity;

use crate::atlas::PixelArt;

/// The base pack supplies both the sky sprites and the cloud mesher's density field.
#[derive(Resource)]
pub struct Environment {
    pub sun: Handle<Image>,
    pub phases: [Handle<Image>; 4],
    pub clouds: Arc<CloudDensity>,
}

impl Environment {
    /// Decode environment assets at boot so invalid files use the normal failure screen.
    pub fn load(
        root: &Path,
        images: &mut Assets<Image>,
    ) -> Result<Self, String> {
        let directory = root.join("base/textures/environment");
        let open = |name: &str| {
            let path = directory.join(name);
            image::open(&path)
                .map_err(|err| format!("{}: {err}", path.display()))
        };
        let mut sprite = |name| {
            Ok::<_, String>(images.add(Image::from(PixelArt(open(name)?))))
        };
        // The mesher indexes one cell per texel on the generated 256-square map.
        let map = open("clouds.png")?.into_luma8();
        if map.dimensions() != (256, 256) {
            return Err(format!(
                "{}: expected a 256x256 cloud map",
                directory.join("clouds.png").display()
            ));
        }
        let density = map
            .into_raw()
            .into_boxed_slice()
            .try_into()
            .expect("validated cloud dimensions");
        Ok(Self {
            sun: sprite("sun.png")?,
            phases: [
                sprite("moon_new.png")?,
                sprite("moon_first_quarter.png")?,
                sprite("moon_full.png")?,
                sprite("moon_third_quarter.png")?,
            ],
            clouds: Arc::new(CloudDensity(density)),
        })
    }
}
