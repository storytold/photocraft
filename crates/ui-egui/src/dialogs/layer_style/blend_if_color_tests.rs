//! #14860: in an RGB document the Blend If bars ramp from black to the picked channel's colour (Gray to white); CMYK,
//! Lab and Grayscale documents keep the black to white ramp for every entry, and handles and dragging are unchanged.
use egui::accesskit::Role;
use egui::{Color32, Shape, TextureId, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_color::ColorMode;
use serde_json::json;

use super::tests::{DialogId, draft};
use super::{BLENDING, open};
use crate::PhotocraftApp;

/// The app on a new RGB document whose active layer is a pixel layer.
fn harness() -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(vec2(1440.0, 1600.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("prefs.set", json!({"path": "interface.language", "value": "en"})).unwrap();
        app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app
    });
    h.run_steps(4);
    h
}

/// Opens Layer Style on Blending Options.
fn open_blending(h: &mut Harness<'static, Box<PhotocraftApp>>) -> DialogId {
    let id = open(h.state_mut(), Some(BLENDING)).expect("the Layer Style dialog opens");
    h.run_steps(6);
    id
}

/// Picks `entry` in the Blend If list, the way a user does: open the list, click the entry.
fn pick(h: &mut Harness<'static, Box<PhotocraftApp>>, entry: &str) {
    h.query_all_by_role(Role::ComboBox).find(|n| n.accesskit_node().label().as_deref() == Some("Blend If:")).expect("the Blend If list").click();
    h.run_steps(6);
    h.query_all_by_role(Role::ListBoxOption)
        .find(|n| n.accesskit_node().label().as_deref() == Some(entry))
        .unwrap_or_else(|| panic!("the Blend If entry {entry}"))
        .click();
    h.run_steps(6);
}

/// The far end colour of every Blend If ramp painted in the last frame: a plain colour mesh, much wider than tall,
/// black at its left edge.
fn ramp_ends(h: &Harness<'static, Box<PhotocraftApp>>) -> Vec<Color32> {
    let mut ends = Vec::new();
    for clipped in &h.output().shapes {
        let Shape::Mesh(mesh) = &clipped.shape else { continue };
        if mesh.texture_id != TextureId::default() || mesh.vertices.is_empty() {
            continue;
        }
        let bounds = mesh.calc_bounds();
        if bounds.width() < 4.0 * bounds.height() {
            continue;
        }
        if !mesh.vertices.iter().filter(|v| v.pos.x <= bounds.left()).all(|v| v.color == Color32::BLACK) {
            continue;
        }
        if let Some(right) = mesh.vertices.iter().find(|v| v.pos.x >= bounds.right()).map(|v| v.color) {
            ends.push(right);
        }
    }
    ends
}

fn assert_ramps_to(h: &Harness<'static, Box<PhotocraftApp>>, end: Color32, shown: &str) {
    assert_eq!(ramp_ends(h), [end, end], "with {shown} shown, both Blend If bars ramp from black to {end:?}");
}

/// Done when: RGB with a channel picked ramps both bars to its pure colour; Gray stays black to white; the pick changes
/// no range.
#[test]
fn an_rgb_documents_blend_if_bars_ramp_to_the_picked_channels_colour() {
    let mut h = harness();
    let id = open_blending(&mut h);
    let before = draft(h.state(), id).style.blending.blend_if.clone();
    assert_ramps_to(&h, Color32::WHITE, "Gray");
    for (name, end) in [("Blue", Color32::from_rgb(0, 0, 255)), ("Gray", Color32::WHITE)] {
        pick(&mut h, name);
        assert_ramps_to(&h, end, name);
        assert_eq!(draft(h.state(), id).style.blending.blend_if, before, "picking {name} changes the view, not the ranges");
    }
    // One colour per list entry, in the list's order: Red and Green are not picked above.
    let rgb = |r, g, b| craft::theme::Srgba::rgb(r, g, b);
    assert_eq!(super::blend_if_ramp_ends(ColorMode::Rgb), [craft::theme::Srgba::WHITE, rgb(1.0, 0.0, 0.0), rgb(0.0, 1.0, 0.0), rgb(0.0, 0.0, 1.0)]);
    // No ramp colours: the page draws every bar of the mode black to white (craft-libs' layer_style_blend_if_color).
    for mode in [ColorMode::Cmyk, ColorMode::Lab, ColorMode::Grayscale] {
        assert!(super::blend_if_ramp_ends(mode).is_empty(), "{mode:?} keeps the black to white ramp");
    }
}
