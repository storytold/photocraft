//! #26844: a modal dialog leaves the window behind it as it is, as the reference application does. A dim fading in
//! over the window read as a blink each time a dialog opened from a menu.

use super::tests::{app_with_store, prefs_harness};

/// The see-through fills of the rects the last frame painted over the whole window: a dim over the window behind a
/// dialog is one of them.
fn window_veils(h: &egui_kittest::Harness<'static, Box<crate::PhotocraftApp>>) -> Vec<egui::Color32> {
    let screen = h.ctx.content_rect();
    let mut veils = Vec::new();
    let mut stack: Vec<&egui::Shape> = h.output().shapes.iter().map(|clipped| &clipped.shape).collect();
    while let Some(shape) = stack.pop() {
        match shape {
            egui::Shape::Vec(nested) => stack.extend(nested),
            egui::Shape::Rect(rect) if rect.rect.contains_rect(screen) && (1..255).contains(&rect.fill.a()) => veils.push(rect.fill),
            _ => {}
        }
    }
    veils
}

#[test]
fn a_modal_dialog_does_not_dim_the_window_behind_it() {
    let (_, files) = app_with_store();
    let mut h = prefs_harness(&files, "general", egui::vec2(1280.0, 800.0), |_| {});
    // Past the backdrop's fade-in.
    h.run_steps(30);
    assert!(window_veils(&h).is_empty(), "the window behind Preferences is veiled: {:?}", window_veils(&h));
}
