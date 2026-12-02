//! #17795: the Quick Mask button paints three distinct glyphs and follows the current document.

use egui::accesskit::{Role, Toggled};
use egui::{Rect, Shape, TextureId};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::{PhotocraftApp, QUICK_MASK};
use crate::input::shortcut_dispatch::tests::app_harness;

const LABEL: &str = "Edit in Quick Mask Mode";

fn icon_texture(shape: &Shape, button: Rect, found: &mut Vec<(f32, TextureId)>) {
    match shape {
        Shape::Vec(shapes) => shapes.iter().for_each(|shape| icon_texture(shape, button, found)),
        Shape::PaintChunk(shapes) => shapes.iter().for_each(|shape| icon_texture(&shape.shape, button, found)),
        Shape::Mesh(mesh) if mesh.texture_id != TextureId::default() && button.contains(mesh.calc_bounds().center()) => {
            found.push((mesh.calc_bounds().center().distance(button.center()), mesh.texture_id));
        }
        _ => {}
    }
}

/// Read the glyph that was actually painted inside the accessible button's bounds: the mesh nearest its center, so a
/// glyph painted over the button by the rail above it (the footer is drawn under the rail's last row) is not mistaken
/// for the button's own icon.
fn glyph(h: &Harness<'_, Box<PhotocraftApp>>, pressed: Toggled) -> TextureId {
    let button = h.get_by_role_and_label(Role::Button, LABEL);
    assert_eq!(button.accesskit_node().toggled(), Some(pressed));
    let mut found = Vec::new();
    for shape in &h.output().shapes {
        icon_texture(&shape.shape, button.rect(), &mut found);
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.into_iter().next().map(|(_, texture)| texture).expect("Quick Mask button paints a glyph")
}

#[test]
fn the_quick_mask_glyph_tracks_color_indicates_and_the_active_document() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    for name in ["First", "Second"] {
        app.run("file.new", json!({"width": 64, "height": 64, "name": name})).unwrap();
    }
    assert!(app.session.set_active(0));
    let mut h = app_harness(app);

    let off = glyph(&h, Toggled::False);
    h.state_mut().run(QUICK_MASK, json!({"on": true})).unwrap();
    h.run_steps(3);
    let masked = glyph(&h, Toggled::True);
    assert_ne!(masked, off);

    // The options command changes the indicator without toggling the mask or touching the toolbar.
    h.state_mut().run("channel.options", json!({"channel": "quickMask", "indicates": "selected"})).unwrap();
    h.run_steps(3);
    let selected = glyph(&h, Toggled::True);
    assert_ne!(selected, off);
    assert_ne!(selected, masked);

    // The session now defaults to Selected Areas. The second document is still off until it enters Quick Mask.
    assert!(h.state_mut().session.set_active(1));
    h.run_steps(3);
    assert_eq!(glyph(&h, Toggled::False), off);
    h.state_mut().run(QUICK_MASK, json!({"on": true})).unwrap();
    h.state_mut().run("channel.options", json!({"channel": "quickMask", "indicates": "masked"})).unwrap();
    h.run_steps(3);
    assert_eq!(glyph(&h, Toggled::True), masked);

    // The session default changed again, but the first document still marks Selected Areas.
    assert!(h.state_mut().session.set_active(0));
    h.run_steps(3);
    assert_eq!(glyph(&h, Toggled::True), selected);

    h.get_by_role_and_label(Role::Button, LABEL).click();
    h.run_steps(3);
    assert_eq!(glyph(&h, Toggled::False), off);
}
