//! Show the own line in the water, and tell what the fish are doing.
use std::any::TypeId;

use bevy::{math::DVec3, prelude::*};
use voxelith_core::{Plenty, ToolKind};
use voxelith_protocol::{Angler, PlayerName};

use crate::{
    ClientContent, ClientInventory, ClientSet, ClientState,
    avatar::{AvatarSet, Side},
    cord::{Cords, Slack},
    i18n::Locale,
    session::SessionResources,
    view::WorldCamera,
    vitals::LocalVitals,
};

pub(crate) struct FishingPlugin;

impl Plugin for FishingPlugin {
    /// The label needs the line even where nothing can draw it.
    fn build(&self, app: &mut App) {
        if app.world().contains_resource::<GizmoConfigStore>() {
            app.insert_gizmo_config(Tackle, Cords::config(5.));
        }
        app.session_resource::<OwnLine>().add_systems(
            Update,
            (
                OwnLine::sync.run_if(resource_exists::<LocalVitals>),
                Tackle::draw.run_if(
                    in_state(ClientState::Playing).and_then(Tackle::is_known),
                ),
            )
                .chain()
                .after(WorldCamera::follow)
                // The line starts at the rod where this frame shows it.
                .after(AvatarSet)
                .in_set(ClientSet::Present),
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

    /// Tell what to wait for, or that the time has come.
    pub(crate) fn words(&self, locale: &Locale<'_>) -> Option<Vec<String>> {
        let angler = self.0?;
        if angler.bites {
            return Some(vec![locale.text("fishing.bites").to_owned()]);
        }
        let plenty = locale.text(match angler.plenty {
            Plenty::None => "fishing.none",
            Plenty::Few => "fishing.few",
            Plenty::Some => "fishing.some",
            Plenty::Many => "fishing.many",
        });
        let mut words = vec![plenty.to_owned()];
        if angler.plenty != Plenty::None {
            words.push(locale.text("fishing.waits").to_owned());
        }
        Some(words)
    }
}

/// The cord and the float, which are only drawn, so nothing of them stays behind.
#[derive(Default, Reflect, GizmoConfigGroup)]
struct Tackle;

impl Tackle {
    const SEGMENTS: u8 = 14;
    const CORD: Vec3 = Vec3::new(0.62, 0.6, 0.52);
    const FLOAT: Vec3 = Vec3::new(0.55, 0.07, 0.04);
    /// Half of the edge of the float, and how far a fish pulls it down.
    const SIZE: f32 = 0.06;
    const SUNK: f32 = 0.14;

    /// Tell whether this boot can draw lines at all.
    fn is_known(store: Option<Res<'_, GizmoConfigStore>>) -> bool {
        let id = TypeId::of::<Self>();
        store.is_some_and(|store| store.get_config_dyn(&id).is_some())
    }

    /// Hang the cord between the rod and the float, which bobs until a fish pulls it down.
    // shortcut: nobody else is visible yet, so no line of theirs is either.
    fn draw(
        mut gizmos: Gizmos<'_, '_, Self>,
        (line, player, content): (
            Res<'_, OwnLine>,
            Res<'_, ClientInventory>,
            Res<'_, ClientContent>,
        ),
        time: Res<'_, Time>,
        cords: Cords<'_, '_>,
    ) {
        let Some(angler) = line.0 else { return };
        let bags = &player.inventory;
        let rod = Side::ALL.into_iter().find_map(|side| {
            let stack = bags.held(side.slot(bags))?;
            let tool = stack.usable_tool(&content.0.items);
            (tool == Some(ToolKind::Rod))
                .then(|| cords.start(side, stack.item))?
        });
        let Some(tip) = rod else { return };
        let beat = time.elapsed_secs();
        let (dip, slack) = if angler.bites {
            (Self::SUNK + 0.04 * (beat * 25.).sin(), 0.02)
        } else {
            (0.02 * (beat * 2.).sin(), 0.12)
        };
        let float = cords.relative(angler.float) - Vec3::Y * dip;
        // The cell of the water itself lies in the shade of its surface.
        let lit = angler.float + DVec3::Y;
        let slack = Slack {
            segments: Self::SEGMENTS,
            sag: tip.distance(float) * slack,
            color: Self::CORD,
        };
        cords.hang(&mut gizmos, [tip, float], &slack, lit);
        // A few strokes side by side look solid from here.
        for turn in 0..4 {
            let angle = turn as f32 * std::f32::consts::FRAC_PI_4;
            let way = Vec3::new(angle.cos(), 0., angle.sin()) * Self::SIZE;
            for step in 0..4 {
                let up = Vec3::Y * (step as f32 / 3. - 0.5) * 2. * Self::SIZE;
                let color = if step < 2 { Self::CORD } else { Self::FLOAT };
                let color = cords.shade(color, lit);
                gizmos.line(float + up - way, float + up + way, color);
            }
        }
    }
}
