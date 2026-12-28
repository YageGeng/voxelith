//! Shared colors for menu pages, inventory cells and gameplay overlays.
use bevy::prelude::Color;

pub(crate) const GOLD: Color = Color::srgb(1., 0.78, 0.39);
pub(crate) const PANEL: Color = Color::srgb(0.105, 0.15, 0.18);
pub(crate) const DARK: Color = Color::srgb(0.04, 0.07, 0.09);
pub(crate) const EDGE: Color = Color::srgb(0.33, 0.42, 0.47);
pub(crate) const SELECTED: Color = Color::srgb(0.34, 0.28, 0.17);
pub(crate) const HOVER: Color = Color::srgb(0.24, 0.32, 0.37);
pub(crate) const TEXT: Color = Color::srgb(0.91, 0.925, 0.933);
pub(crate) const MUTED: Color = Color::srgb(0.72, 0.81, 0.85);
pub(crate) const OVERLAY: Color = Color::srgba(0.01, 0.025, 0.04, 0.60);
pub(crate) const GRADIENT_START: Color = Color::srgb(0.045, 0.075, 0.1);
pub(crate) const GRADIENT_END: Color = Color::srgb(0.13, 0.22, 0.26);
// The bar of a tool that is about to break moves between these two.
pub(crate) const ALARM: Color = Color::srgb(0.72, 0.18, 0.15);
pub(crate) const ALARM_GLOW: Color = Color::srgb(0.95, 0.28, 0.22);
// Each HUD panel and survival track sets its own opacity.
pub(crate) const HUD: Color = Color::srgb(0.02, 0.04, 0.06);
/// A reason to act, but no alarm.
pub(crate) const TROUBLE: Color = Color::srgb(0.851, 0.643, 0.604);
