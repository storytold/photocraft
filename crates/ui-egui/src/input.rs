pub(super) mod alt_grab;
pub(super) mod blend_keys;
pub(crate) mod gradient_enter;
pub mod hold_keys;
pub mod nudge_bundle;
pub(super) mod opacity_keys;
pub mod pen_barrel;
pub mod shortcut_dispatch;
pub mod shortcuts;
pub mod spring_tools;
pub mod stylus;
pub(super) mod tool_shortcuts;
pub mod touch_twins;
pub mod window_keys;

#[cfg(test)]
mod adjustment_brush_digit_keys_tests;
#[cfg(test)]
mod magic_eraser_digit_keys_tests;
#[cfg(test)]
mod mixer_digit_keys_tests;
#[cfg(test)]
mod toggle_point_paragraph_key_tests;
#[cfg(test)]
mod toggle_preview_mode_tests;
