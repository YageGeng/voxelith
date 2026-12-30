//! The pictures of the interface that belong to the map.
use bevy::{ecs::system::SystemParam, prelude::*};
use typed_builder::TypedBuilder;
use voxelith_core::{MapTile, WaypointIcon};

use crate::ui::{Embedded, UiFont};

/// A color of the screen with its opacity.
pub(super) type Rgba = [u8; 4];

/// The pictures of the interface that belong to the map.
#[derive(Resource, TypedBuilder)]
pub(super) struct MapArt {
    /// The ground where nobody has been, as rows of pixels.
    pub(super) paper: Vec<Rgba>,
    /// The pixels of every icon in the order of [`WaypointIcon::ALL`].
    pub(super) stamps: Vec<Vec<Rgba>>,
    /// What each pixel of a tile looks like on the canvas. Nothing covers the paper where
    /// nobody has been.
    pub(super) colors: Vec<Rgba>,
    /// The same icons for lists and buttons.
    icons: Vec<Handle<Image>>,
    pub(super) arrow: Handle<Image>,
    /// Stands for an animal with a bell.
    pub(super) bell: Handle<Image>,
}

impl MapArt {
    /// The edges of the paper and of an icon in pixels.
    pub(super) const PAPER: usize = 64;
    pub(super) const ICON: usize = 16;

    /// Embed the picture of a waypoint.
    fn file(icon: WaypointIcon) -> &'static [u8] {
        match icon {
            WaypointIcon::Home => {
                include_bytes!("../../../../assets/ui/map/home.png")
            },
            WaypointIcon::Camp => {
                include_bytes!("../../../../assets/ui/map/camp.png")
            },
            WaypointIcon::Cave => {
                include_bytes!("../../../../assets/ui/map/cave.png")
            },
            WaypointIcon::Ore => {
                include_bytes!("../../../../assets/ui/map/ore.png")
            },
            WaypointIcon::Prospect => {
                include_bytes!("../../../../assets/ui/map/prospect.png")
            },
            WaypointIcon::Ruin => {
                include_bytes!("../../../../assets/ui/map/ruin.png")
            },
            WaypointIcon::Trader => {
                include_bytes!("../../../../assets/ui/map/trader.png")
            },
            WaypointIcon::Danger => {
                include_bytes!("../../../../assets/ui/map/danger.png")
            },
        }
    }

    /// Name an icon in the language files.
    pub(super) fn label(icon: WaypointIcon) -> &'static str {
        match icon {
            WaypointIcon::Home => "waypoint.home",
            WaypointIcon::Camp => "waypoint.camp",
            WaypointIcon::Cave => "waypoint.cave",
            WaypointIcon::Ore => "waypoint.ore",
            WaypointIcon::Prospect => "waypoint.prospect",
            WaypointIcon::Ruin => "waypoint.ruin",
            WaypointIcon::Trader => "waypoint.trader",
            WaypointIcon::Danger => "waypoint.danger",
        }
    }

    /// Decode a picture for the canvas, which has exactly this edge.
    fn pixels(file: &[u8], edge: usize) -> Vec<Rgba> {
        let picture = image::load_from_memory(file)
            .expect("the embedded picture is valid")
            .into_rgba8();
        assert_eq!(picture.dimensions(), (edge as u32, edge as u32));
        picture.pixels().map(|pixel| pixel.0).collect()
    }

    /// Mix the color of one kind of pixel.
    fn color(pixel: u16) -> Rgba {
        MapTile::unpack(pixel)
            .map_or([0; 4], |[red, green, blue]| [red, green, blue, u8::MAX])
    }

    /// Look up the picture of a waypoint for a text, a button or a map.
    pub(super) fn icon(&self, icon: WaypointIcon) -> &Handle<Image> {
        let handle = self.icons.get(icon as usize);
        handle.expect("one picture per icon")
    }
}

impl FromWorld for MapArt {
    /// Upload the icons, and keep the pixels that go onto the canvas.
    fn from_world(world: &mut World) -> Self {
        let mut images = world.resource_mut::<Assets<Image>>();
        let paper = include_bytes!("../../../../assets/ui/map/paper.png");
        let arrow = include_bytes!("../../../../assets/ui/map/arrow.png");
        let bell = include_bytes!("../../../../assets/ui/map/bell.png");
        let files = WaypointIcon::ALL.map(Self::file);
        let stamps = files.map(|file| Self::pixels(file, Self::ICON));
        let icons = files.map(|file| Embedded(file).load(&mut images));
        Self::builder()
            .paper(Self::pixels(paper, Self::PAPER))
            .stamps(stamps.into())
            .colors((0..=u16::MAX).map(Self::color).collect())
            .icons(icons.into())
            .arrow(Embedded(arrow).load(&mut images))
            .bell(Embedded(bell).load(&mut images))
            .build()
    }
}

/// What all parts of the map page are made with.
#[derive(SystemParam)]
pub(super) struct Kit<'w> {
    pub(super) art: Res<'w, MapArt>,
    pub(super) font: Res<'w, UiFont>,
}
