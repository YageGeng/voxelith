//! Show the own line in the water and the fish around it, and tell what is going on there.
mod line;
mod shoal;
mod spray;

use bevy::prelude::*;
use voxelith_core::{Content, Plenty};
use voxelith_protocol::{Angler, Hook, PlayerName};

use crate::{
    ClientLight, ClientSet, ClientState, Paused, avatar::AvatarSet,
    cord::Cords, i18n::Locale, session::SessionResources, view::WorldCamera,
    vitals::LocalVitals,
};
use line::{Line, Tackle};
use shoal::Swimmer;

pub(crate) struct FishingPlugin;

impl Plugin for FishingPlugin {
    /// The label needs the line even where nothing can draw it.
    fn build(&self, app: &mut App) {
        if app.world().contains_resource::<GizmoConfigStore>() {
            app.insert_gizmo_config(Tackle, Cords::config(5.));
        }
        app.session_resource::<OwnLine>()
            .session_resource::<Line>()
            .add_systems(
                Update,
                (
                    OwnLine::sync.run_if(resource_exists::<LocalVitals>),
                    (
                        (Line::follow, Line::show)
                            .chain()
                            .run_if(not(Paused::is_paused)),
                        Line::draw,
                    )
                        .chain()
                        .run_if(
                            in_state(ClientState::Playing)
                                .and_then(Tackle::is_known),
                        ),
                )
                    .chain()
                    .after(WorldCamera::follow)
                    // The line starts at the rod where this frame shows it.
                    .after(AvatarSet)
                    .in_set(ClientSet::Present),
            )
            .add_systems(
                Update,
                Swimmer::swim
                    .after(ClientLight::update)
                    .in_set(ClientSet::Present)
                    .run_if(in_state(ClientState::Playing))
                    .run_if(not(Paused::is_paused)),
            );
    }
}

/// The line of this player, while it is in the water.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct OwnLine(pub(crate) Option<Angler>);

impl OwnLine {
    /// Follow the server, which alone knows about the fish.
    fn sync(
        mut line: ResMut<'_, Self>,
        local: Res<'_, LocalVitals>,
        anglers: Query<'_, '_, (&PlayerName, &Angler)>,
    ) {
        line.set_if_neq(Self(local.own(anglers).copied()));
    }

    /// Tell how many fish there are and what is on the hook, or that the time has come.
    pub(crate) fn words(
        &self,
        locale: &Locale<'_>,
        content: &Content,
    ) -> Option<Vec<String>> {
        let angler = self.0?;
        if angler.bites.is_some() {
            return Some(vec![locale.text("fishing.bites").to_owned()]);
        }
        let plenty = locale.text(match angler.plenty {
            Plenty::None => "fishing.none",
            Plenty::Few => "fishing.few",
            Plenty::Some => "fishing.some",
            Plenty::Many => "fishing.many",
        });
        let hook = match angler.hook {
            Hook::Bare => locale.text("fishing.bare").to_owned(),
            Hook::Robbed => locale.text("fishing.eaten").to_owned(),
            Hook::Bait(item) => {
                let def = content.items.def(item);
                let name = def.map_or("", |def| locale.item(def)).to_owned();
                locale.format("fishing.baited", &[("item", name)])
            },
        };
        let mut words = vec![plenty.to_owned(), hook];
        if angler.plenty != Plenty::None {
            words.push(locale.text("fishing.waits").to_owned());
        }
        Some(words)
    }
}
