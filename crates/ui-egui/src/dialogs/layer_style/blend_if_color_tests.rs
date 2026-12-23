//! #14860: in an RGB document the Blend If bars ramp from black to the picked channel's colour (Gray to white); CMYK,
//! Lab and Grayscale documents keep the black to white ramp for every entry, and handles and dragging are unchanged.
use egui::accesskit::Role;
use egui::{Color32, Shape, TextureId, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::tests::{DialogId, draft};
use super::{BLENDING, open};
use crate::PhotocraftApp;

/// The app on a new `mode` document whose active layer is a pixel layer.
fn harness(mode: &'static str) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(vec2(1440.0, 1600.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("prefs.set", json!({"path": "interface.language", "value": "en"})).unwrap();
        app.run("file.new", json!({"width": 32, "height": 32, "mode": mode})).unwrap();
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

/// The labels of the Blend If list's entries, in order. Leaves the list closed.
fn entries(h: &mut Harness<'static, Box<PhotocraftApp>>) -> Vec<String> {
    h.query_all_by_role(Role::ComboBox).find(|n| n.accesskit_node().label().as_deref() == Some("Blend If:")).expect("the Blend If list").click();
    h.run_steps(6);
    let mut options: Vec<_> = h.query_all_by_role(Role::ListBoxOption).map(|n| (n.rect().top(), n.accesskit_node().label().unwrap_or_default())).collect();
    options.sort_by(|a, b| a.0.total_cmp(&b.0));
    h.key_press(egui::Key::Escape);
    h.run_steps(6);
    options.into_iter().map(|(_, label)| label).collect()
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

/// Done when: RGB with Red, Green or Blue ramps both bars to pure red, green or blue; Gray stays black to white; the
/// pick changes no range.
#[test]
fn an_rgb_documents_blend_if_bars_ramp_to_the_picked_channels_colour() {
    let mut h = harness("rgb");
    let id = open_blending(&mut h);
    let before = draft(h.state(), id).style.blending.blend_if.clone();
    let names = entries(&mut h);
    assert_eq!(names.len(), 4, "Gray and one entry per RGB channel: {names:?}");
    assert_ramps_to(&h, Color32::WHITE, &names[0]);
    let colours = [Color32::from_rgb(255, 0, 0), Color32::from_rgb(0, 255, 0), Color32::from_rgb(0, 0, 255), Color32::WHITE];
    for (name, end) in names[1..].iter().chain(std::iter::once(&names[0])).zip(colours) {
        pick(&mut h, name);
        assert_ramps_to(&h, end, name);
        assert_eq!(draft(h.state(), id).style.blending.blend_if, before, "picking {name} changes the view, not the ranges");
    }
}

/// Done when: CMYK, Lab and Grayscale documents keep today's black to white ramp for every entry.
#[test]
fn other_modes_keep_the_black_to_white_ramp_for_every_entry() {
    for mode in ["cmyk", "lab", "grayscale"] {
        let mut h = harness(mode);
        open_blending(&mut h);
        assert_ramps_to(&h, Color32::WHITE, &format!("the first entry of a {mode} document"));
        let names = entries(&mut h);
        for name in names.iter().skip(1) {
            pick(&mut h, name);
            assert_ramps_to(&h, Color32::WHITE, &format!("{name} of a {mode} document"));
        }
    }
}
