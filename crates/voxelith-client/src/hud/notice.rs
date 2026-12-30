//! Say something to the player for a moment, such as why a pot stays empty.
use bevy::prelude::*;
use voxelith_protocol::LandTaken;

/// The last remark, by its text key, and the seconds for which it stays on the screen.
#[derive(Resource, Default)]
pub(crate) struct Notice(Option<(&'static str, f32)>);

impl Notice {
    const SECONDS: f32 = 4.;

    /// Show a remark in place of the last one.
    pub(crate) fn say(&mut self, key: &'static str) {
        self.0 = Some((key, Self::SECONDS));
    }

    /// Take back whatever is still on the screen.
    pub(crate) fn clear(&mut self) {
        self.0 = None;
    }

    /// Name the text that is due right now.
    pub(crate) fn key(&self) -> Option<&'static str> {
        self.0.map(|(key, _)| key)
    }

    /// Tell why nothing happens on the land of others.
    pub(crate) fn warn(
        mut notice: ResMut<'_, Self>,
        mut news: MessageReader<'_, '_, LandTaken>,
    ) {
        if news.read().count() > 0 {
            notice.say("land.taken");
        }
    }

    /// Let the remark run out.
    pub(crate) fn fade(mut notice: ResMut<'_, Self>, time: Res<'_, Time>) {
        if let Some((_, left)) = &mut notice.bypass_change_detection().0 {
            *left -= time.delta_secs();
            if *left <= 0. {
                notice.clear();
            }
        }
    }
}
