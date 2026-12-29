//! Persistent preferences shared by the window, menus and gameplay sessions.

use std::{
    collections::BTreeSet,
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
};

use bevy::{
    prelude::*,
    window::{MonitorSelection, PresentMode, PrimaryWindow, WindowMode},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use typed_builder::TypedBuilder;

use crate::{
    Cli, ClientSet, WorldCamera,
    i18n::I18nPlugin,
    input::{Action, Input, InputPlugin},
};

/// Apply preferences for the entire window lifetime, including the title screen.
pub struct SettingsPlugin;

impl Plugin for SettingsPlugin {
    /// Publish live edits before mirror consumers inspect view distance and lighting.
    fn build(&self, app: &mut App) {
        // Window changes cover resizing, DPI changes and entering or leaving fullscreen.
        let window_changed =
            any_match_filter::<(With<PrimaryWindow>, Changed<Window>)>;
        // Keep preferences active outside gameplay and in headless sessions.
        app.add_plugins((I18nPlugin, InputPlugin))
            .init_resource::<Settings>()
            .init_resource::<UiScale>()
            .add_systems(
                Update,
                (
                    Settings::toggle_fullscreen
                        .run_if(resource_exists::<DataDir>),
                    Settings::apply.run_if(
                        resource_changed::<Settings>.or_eager(window_changed),
                    ),
                )
                    .chain()
                    .before(ClientSet::Mirror),
            );
    }
}

/// Keep worlds and preferences under the same platform-specific root.
#[derive(Resource)]
pub struct DataDir(pub PathBuf);

impl From<&Cli> for DataDir {
    /// Prefer an explicit portable directory, even on platforms without a data root.
    fn from(cli: &Cli) -> Self {
        Self(cli.data_dir.clone().unwrap_or_else(|| {
            dirs::data_dir()
                .unwrap_or_else(|| PathBuf::from("."))
                .join("voxelith")
        }))
    }
}

impl DataDir {
    /// Locate the catalog of world folders.
    pub fn saves(&self) -> PathBuf {
        self.0.join("saves")
    }

    /// Locate the player's own key bindings.
    pub(crate) fn keymap(&self) -> PathBuf {
        self.0.join("keymap.json")
    }

    /// Resolve every offline operation against the same saves directory.
    pub(crate) fn catalog(&self) -> voxelith_server::Catalog {
        voxelith_server::Catalog::new(self.saves())
    }

    /// Locate the preferences shared by all worlds.
    pub fn settings(&self) -> PathBuf {
        self.0.join("settings.json")
    }
}

/// Store user preferences independently of CLI overrides and server limits.
#[derive(
    Resource, Serialize, Deserialize, TypedBuilder, Debug, Clone, PartialEq,
)]
pub struct Settings {
    #[builder(default = 8)]
    pub view_distance: u32,
    #[builder(default = 70.)]
    pub fov: f32,
    #[builder(default = 0.5)]
    pub brightness: f32,
    #[builder(default)]
    pub fullscreen: bool,
    #[builder(default)]
    pub vsync: bool,
    #[builder(default = 1.)]
    pub ui_scale: f32,
    #[builder(default = 1.)]
    pub sensitivity: f32,
    #[builder(default)]
    pub invert_y: bool,
    /// How loud everything is. Nothing plays at zero.
    #[builder(default = 0.8)]
    pub volume: f32,
    /// Locale code such as `zh_cn`. Empty or unavailable codes follow the system.
    #[builder(default, setter(into))]
    pub language: String,
    /// Show short hints during the first days.
    #[builder(default = true)]
    pub hints: bool,
    /// Show the small map in the corner, in worlds that have one.
    #[builder(default = true)]
    pub minimap: bool,
    /// Hints that the player no longer needs in any world.
    #[builder(default)]
    pub learned: BTreeSet<String>,
}

impl Default for Settings {
    /// Share defaults between first launch and partial-file recovery.
    fn default() -> Self {
        Self::builder().build()
    }
}

impl Settings {
    // Share the persisted limits with controls and the integrated host.
    pub(crate) const MIN_VIEW_DISTANCE: u32 = 2;
    pub(crate) const MAX_VIEW_DISTANCE: u32 = 16;
    pub(crate) const MIN_FOV: f32 = 30.;
    pub(crate) const MAX_FOV: f32 = 110.;
    pub(crate) const MIN_BRIGHTNESS: f32 = 0.;
    pub(crate) const MAX_BRIGHTNESS: f32 = 1.;
    pub(crate) const MIN_UI_SCALE: f32 = 0.75;
    pub(crate) const MAX_UI_SCALE: f32 = 2.;
    pub(crate) const UI_SCALE_STEP: f32 = 0.25;
    // Fit the 852×449 creative panel, including its scrollbar, with a small outer margin.
    pub(crate) const MIN_UI_SIZE: Vec2 = Vec2::new(880., 480.);
    pub(crate) const MIN_SENSITIVITY: f32 = 0.1;
    pub(crate) const MAX_SENSITIVITY: f32 = 2.;
    pub(crate) const MIN_VOLUME: f32 = 0.;
    pub(crate) const MAX_VOLUME: f32 = 1.;

    /// Recover each field independently and report at most one warning per file.
    ///
    /// A file with anything unreadable in it is kept under another name, because the next
    /// change of a setting replaces it.
    pub fn load(path: &Path) -> Self {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(err) => {
                // Nobody has changed any setting before the first launch.
                if err.kind() != io::ErrorKind::NotFound {
                    tracing::warn!("cannot read {}: {err}", path.display());
                }
                return Self::default();
            },
        };
        let fields = match serde_json::from_slice::<Map<String, Value>>(&bytes)
        {
            Ok(fields) => fields,
            Err(err) => {
                tracing::warn!(
                    "cannot load {}: {err}, using defaults",
                    path.display()
                );
                Self::keep_damaged(path, &bytes);
                return Self::default();
            },
        };
        let (settings, invalid) = Self::merged(fields);
        if !invalid.is_empty() {
            Self::keep_damaged(path, &bytes);
        }
        let clamped = settings.clone().clamped();
        if !invalid.is_empty() || clamped != settings {
            tracing::warn!(
                "adjusted settings in {}, defaulted fields: {invalid:?}, clamped: {}",
                path.display(),
                clamped != settings
            );
        }
        clamped
    }

    /// Put the fields of a file over the defaults, and name those that do not fit.
    ///
    /// The defaults name every field that there is, so a new one needs no entry here. Those
    /// that a file does not know yet keep their default.
    fn merged(fields: Map<String, Value>) -> (Self, Vec<String>) {
        let mut settings = Self::default();
        let mut invalid = Vec::new();
        for (name, mut value) in fields {
            // Clamp signed and oversized integers before narrowing to a column count.
            if name == "view_distance" && (value.is_i64() || value.is_u64()) {
                let distance = value.as_u64().unwrap_or(0);
                value = distance.min(u32::MAX.into()).into();
            }
            let mut all = serde_json::to_value(&settings)
                .expect("settings serialize into an object");
            // A later version of the game may know more of them.
            let Some(field) = all.get_mut(&name) else {
                continue;
            };
            *field = value;
            match serde_json::from_value::<Self>(all) {
                // A number beyond its type becomes infinite, which no file can hold. The next
                // field would then find nothing that it could go into.
                Ok(changed)
                    if serde_json::to_value(&changed).is_ok_and(|all| {
                        all.get(&name).is_some_and(|it| !it.is_null())
                    }) =>
                {
                    settings = changed;
                },
                _ => invalid.push(name),
            }
        }
        (settings, invalid)
    }

    /// Keep what was in a file that cannot be read as a whole, so that its owner can still
    /// repair it. The file itself may have changed since.
    fn keep_damaged(path: &Path, bytes: &[u8]) {
        let copy = path.with_added_extension("damaged");
        // Replace an older copy. Whatever a link in its place leads to stays as it is, also
        // where nobody may remove the link.
        let _ = fs::remove_file(&copy);
        let kept = fs::File::create_new(&copy)
            .and_then(|mut file| file.write_all(bytes));
        match kept {
            Ok(()) => tracing::warn!("kept a copy in {}", copy.display()),
            Err(err) => {
                tracing::warn!("cannot copy {}: {err}", path.display());
            },
        }
    }

    /// Write only explicit preferences, creating the directory on first save.
    ///
    /// The old file stays until the new one is complete. The game does not wait for the disk,
    /// which takes a third of a frame. A power cut right now can only cost preferences.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let bytes = serde_json::to_vec_pretty(&self.clone().clamped())?;
        // Two games can share the directory, and nobody may write through a link.
        let temp =
            path.with_added_extension(format!("{}.tmp", std::process::id()));
        let _ = fs::remove_file(&temp);
        let mut file = fs::File::create_new(&temp)?;
        file.write_all(&bytes)?;
        fs::rename(&temp, path)
    }

    /// Write to the data directory. A failure costs only the preferences of this session.
    pub(crate) fn store(&self, data: &DataDir) {
        let path = data.settings();
        if let Err(err) = self.save(&path) {
            tracing::warn!("cannot save {}: {err}", path.display());
        }
    }

    /// Bound numeric preferences and snap interface scaling to quarter steps.
    pub fn clamped(mut self) -> Self {
        self.view_distance = self
            .view_distance
            .clamp(Self::MIN_VIEW_DISTANCE, Self::MAX_VIEW_DISTANCE);
        self.fov = self.fov.clamp(Self::MIN_FOV, Self::MAX_FOV);
        self.brightness = self
            .brightness
            .clamp(Self::MIN_BRIGHTNESS, Self::MAX_BRIGHTNESS);
        self.ui_scale =
            (self.ui_scale.clamp(Self::MIN_UI_SCALE, Self::MAX_UI_SCALE)
                / Self::UI_SCALE_STEP)
                .round()
                * Self::UI_SCALE_STEP;
        self.sensitivity = self
            .sensitivity
            .clamp(Self::MIN_SENSITIVITY, Self::MAX_SENSITIVITY);
        self.volume = self.volume.clamp(Self::MIN_VOLUME, Self::MAX_VOLUME);
        self
    }

    /// Resolve both display modes identically at startup and during live edits.
    fn display_modes(&self) -> (WindowMode, PresentMode) {
        let mode = if self.fullscreen {
            WindowMode::BorderlessFullscreen(MonitorSelection::Current)
        } else {
            WindowMode::Windowed
        };
        let present = if self.vsync {
            PresentMode::AutoVsync
        } else {
            PresentMode::AutoNoVsync
        };
        (mode, present)
    }

    /// Limit the live scale to the logical viewport while preserving the slider preference.
    pub(crate) fn effective_ui_scale(&self, size: Vec2) -> f32 {
        self.ui_scale.min((size / Self::MIN_UI_SIZE).min_element())
    }

    /// Configure the primary window before the platform creates it.
    pub fn window(&self) -> Window {
        let (mode, present_mode) = self.display_modes();
        Window {
            title: "Voxelith".into(),
            mode,
            present_mode,
            ..default()
        }
    }

    /// Persist the shortcut independently of whether the settings screen is open.
    fn toggle_fullscreen(
        input: Res<'_, Input>,
        data: Res<'_, DataDir>,
        mut settings: ResMut<'_, Self>,
    ) {
        if input.just_pressed(Action::ToggleFullscreen) {
            settings.fullscreen = !settings.fullscreen;
            settings.store(&data);
        }
    }

    /// Update display preferences without replacing the user's resized window.
    fn apply(
        settings: Res<'_, Self>,
        scale: ResMut<'_, UiScale>,
        mut windows: Query<'_, '_, &mut Window, With<PrimaryWindow>>,
        // A menu or overlay projection must keep its own field of view.
        mut cameras: Query<'_, '_, &mut Projection, With<WorldCamera>>,
    ) {
        let window = windows.single_mut().ok();
        // Headless sessions have no size limit. Keep the last scale while minimized.
        let size = window.as_ref().map_or(Vec2::INFINITY, |w| w.size());
        if size.min_element() > 0. {
            scale
                .map_unchanged(|scale| &mut scale.0)
                .set_if_neq(settings.effective_ui_scale(size));
        }
        // Resizing alone must not rewrite display modes or camera projections.
        if !settings.is_changed() {
            return;
        }
        if let Some(mut window) = window {
            let (mode, present) = settings.display_modes();
            if window.mode != mode || window.present_mode != present {
                window.mode = mode;
                window.present_mode = present;
            }
        }
        let fov = settings.fov.to_radians();
        // Only mark projections changed when the perspective angle actually differs.
        for projection in &mut cameras {
            if let Some(mut angle) =
                projection.filter_map_unchanged(|projection| match projection {
                    Projection::Perspective(camera) => Some(&mut camera.fov),
                    _ => None,
                })
            {
                angle.set_if_neq(fov);
            }
        }
    }
}
