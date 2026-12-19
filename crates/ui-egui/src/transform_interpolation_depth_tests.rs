//! #17881: on a 32-bit RGB document Free Transform's Interpolation menu lists Bicubic greyed, and a stored Bicubic shows
//! and commits as Bilinear without being overwritten: the next 8-bit document shows Bicubic again. A choice picked on a
//! 32-bit document is kept for the next document. At 8 and 16 bit nothing changes.

use craft::draw::ui::transform::Interpolation;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

const INTERPOLATION: &str = "Interpolation";

/// A document of `depth` bits with a filled pixel layer, the stored interpolation `stored`, in the desktop shell.
fn harness(depth: u32, stored: Option<Interpolation>) -> AppHarness {
    let mut h = Harness::builder().with_size(egui::vec2(2400.0, 1000.0)).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.ui.tool_options.transform.interpolation = stored;
        new_pixel_document(&mut app, depth);
        app
    });
    h.run_steps(4);
    h
}

fn new_pixel_document(app: &mut PhotocraftApp, depth: u32) {
    app.run("file.new", json!({"width": 400, "height": 300, "depth": depth})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("edit.fill", json!({"color": "#c03020"})).unwrap();
}

fn open(h: &mut AppHarness) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(4);
    assert!(h.state().ui.transform.is_some(), "Free Transform opens a box");
}

fn session_interpolation(h: &AppHarness) -> Interpolation {
    h.state().ui.transform.as_ref().expect("an open box").session.interpolation()
}

/// What the closed Interpolation menu shows.
fn shown(h: &AppHarness) -> Option<String> {
    h.get_by_role_and_label(Role::ComboBox, INTERPOLATION).accesskit_node().value().map(|v| v.to_string())
}

/// Opens the Interpolation menu and reads which entries can be picked.
fn entries_enabled(h: &mut AppHarness) -> Vec<(String, bool)> {
    h.get_by_role_and_label(Role::ComboBox, INTERPOLATION).click();
    h.run_steps(3);
    ["Bicubic", "Bilinear", "Nearest Neighbor"]
        .into_iter()
        .map(|label| (label.to_owned(), !h.get_by_role_and_label(Role::ListBoxOption, label).accesskit_node().is_disabled()))
        .collect()
}

#[test]
fn a_32_bit_document_greys_bicubic_and_shows_bilinear() {
    for depth in [8, 16, 32] {
        let mut h = harness(depth, None);
        open(&mut h);
        let limited = depth == 32;
        let expected = if limited { Interpolation::Bilinear } else { Interpolation::Bicubic };
        assert_eq!(session_interpolation(&h), expected, "the box opens with the depth's interpolation at {depth} bit");
        assert_eq!(shown(&h).as_deref(), Some(if limited { "Bilinear" } else { "Bicubic" }), "the menu shows it at {depth} bit");
        let enabled = entries_enabled(&mut h);
        for (label, on) in &enabled {
            assert_eq!(*on, !(limited && label == "Bicubic"), "{label} at {depth} bit: {enabled:?}");
        }
        assert_eq!(h.state().ui.tool_options.transform.interpolation, None, "opening stores nothing at {depth} bit");
    }
}

#[test]
fn a_greyed_bicubic_cannot_be_picked() {
    let mut h = harness(32, Some(Interpolation::NearestNeighbor));
    open(&mut h);
    let _ = entries_enabled(&mut h);
    h.get_by_role_and_label(Role::ListBoxOption, "Bicubic").click();
    h.run_steps(4);
    assert_eq!(session_interpolation(&h), Interpolation::NearestNeighbor, "a click on the greyed Bicubic picks nothing");
    assert_eq!(h.state().ui.tool_options.transform.interpolation, Some(Interpolation::NearestNeighbor), "and stores nothing");
}

#[test]
fn a_stored_bicubic_stays_for_the_next_8_bit_document() {
    let mut h = harness(32, Some(Interpolation::Bicubic));
    open(&mut h);
    assert_eq!(session_interpolation(&h), Interpolation::Bilinear);
    crate::transform_tool::cancel(h.state_mut());
    h.run_steps(2);
    assert_eq!(h.state().ui.tool_options.transform.interpolation, Some(Interpolation::Bicubic), "the stored choice is not overwritten");

    new_pixel_document(h.state_mut(), 8);
    h.run_steps(4);
    open(&mut h);
    assert_eq!(session_interpolation(&h), Interpolation::Bicubic, "an 8-bit document shows Bicubic again");
    assert_eq!(shown(&h).as_deref(), Some("Bicubic"));
}

#[test]
fn a_choice_picked_on_a_32_bit_document_is_kept_for_the_next_document() {
    let mut h = harness(32, Some(Interpolation::Bicubic));
    open(&mut h);
    let _ = entries_enabled(&mut h);
    h.get_by_role_and_label(Role::ListBoxOption, "Nearest Neighbor").click();
    h.run_steps(4);
    assert_eq!(session_interpolation(&h), Interpolation::NearestNeighbor);
    crate::transform_tool::cancel(h.state_mut());
    h.run_steps(2);

    for depth in [8, 32] {
        new_pixel_document(h.state_mut(), depth);
        h.run_steps(4);
        open(&mut h);
        assert_eq!(session_interpolation(&h), Interpolation::NearestNeighbor, "the {depth}-bit document opens with the picked choice");
        crate::transform_tool::cancel(h.state_mut());
        h.run_steps(2);
    }
}
