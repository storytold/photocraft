//! #17881: on a 32-bit RGB or Grayscale document Free Transform's Interpolation menu lists Bicubic, Smoother and Sharper greyed, and a stored Bicubic shows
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
const ENTRIES: [&str; 6] = ["Nearest Neighbor", "Bilinear", "Bicubic", "Bicubic Smoother", "Bicubic Sharper", "Bicubic Automatic"];

/// A document of `depth` bits with a filled pixel layer, the stored interpolation `stored`, in the desktop shell.
fn harness(depth: u32, stored: Option<Interpolation>) -> AppHarness {
    harness_in("rgb", depth, stored)
}

fn harness_in(mode: &'static str, depth: u32, stored: Option<Interpolation>) -> AppHarness {
    let mut h = Harness::builder().with_size(egui::vec2(2400.0, 1000.0)).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("prefs.set", json!({"path": "interface.language", "value": "en"})).unwrap();
        app.ui.tool_options.transform.interpolation = stored;
        new_document_in(&mut app, mode, depth);
        app
    });
    h.run_steps(4);
    h
}

fn new_pixel_document(app: &mut PhotocraftApp, depth: u32) {
    new_document_in(app, "rgb", depth);
}

fn new_document_in(app: &mut PhotocraftApp, mode: &str, depth: u32) {
    app.run("file.new", json!({"width": 400, "height": 300, "mode": mode, "depth": depth})).unwrap();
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
    ENTRIES.into_iter().map(|label| (label.to_owned(), !h.get_by_role_and_label(Role::ListBoxOption, label).accesskit_node().is_disabled())).collect()
}

#[test]
fn a_32_bit_document_greys_bicubic_and_shows_bilinear() {
    for (mode, depth) in [("rgb", 8), ("rgb", 16), ("rgb", 32), ("gray", 8), ("gray", 16), ("gray", 32)] {
        let mut h = harness_in(mode, depth, Some(Interpolation::Bicubic));
        open(&mut h);
        let limited = depth == 32;
        let expected = if limited { Interpolation::Bilinear } else { Interpolation::Bicubic };
        assert_eq!(session_interpolation(&h), expected, "the box opens with the depth's interpolation at {depth} bit {mode}");
        assert_eq!(shown(&h).as_deref(), Some(if limited { "Bilinear" } else { "Bicubic" }), "the menu shows it at {depth} bit {mode}");
        let enabled = entries_enabled(&mut h);
        for (label, on) in &enabled {
            assert_eq!(
                *on,
                !(limited && ["Bicubic", "Bicubic Smoother", "Bicubic Sharper"].contains(&label.as_str())),
                "{label} at {depth} bit {mode}: {enabled:?}"
            );
        }
        assert_eq!(h.state().ui.tool_options.transform.interpolation, Some(Interpolation::Bicubic), "opening stores nothing at {depth} bit {mode}");
    }
}

/// The engine samples a targeted layer mask or alpha channel by the depth's rule even under a shape layer, which keeps
/// every entry when its own content moves: the box over the channel opens on Bilinear and greys Bicubic.
#[test]
fn a_targeted_alpha_channel_under_a_shape_layer_follows_the_depth_rule() {
    let mut h = harness_in("gray", 32, Some(Interpolation::Bicubic));
    h.state_mut().run("shape.create", json!({"kind": "rect", "rect": [100, 100, 120, 80], "fill": "#808080"})).unwrap();
    h.run_steps(2);
    open(&mut h);
    assert_eq!(session_interpolation(&h), Interpolation::Bicubic, "the shape layer itself keeps Bicubic");
    crate::transform_tool::cancel(h.state_mut());
    h.run_steps(2);

    h.state_mut().run("channel.new", json!({"name": "Alpha 1", "fill": "white"})).unwrap();
    h.state_mut().run("channel.target", json!({"channel": "Alpha 1"})).unwrap();
    h.run_steps(2);
    open(&mut h);
    assert!(h.state().ui.transform.as_ref().is_some_and(|t| t.target.is_some()), "the box is over the channel");
    assert_eq!(session_interpolation(&h), Interpolation::Bilinear, "the channel opens on Bilinear");
    assert!(entries_enabled(&mut h).iter().all(|(label, on)| *on == !["Bicubic", "Bicubic Smoother", "Bicubic Sharper"].contains(&label.as_str())));
}

#[test]
fn new_photo_transform_uses_automatic_after_a_nearest_pick() {
    let mut h = harness(8, Some(Interpolation::NearestNeighbor));
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    h.state_mut().run("select.rect", json!({"x": 40, "y": 30, "width": 160, "height": 120})).unwrap();
    h.state_mut().run("edit.fill", json!({"color": "#c03020"})).unwrap();
    h.state_mut().run("select.deselect", json!({})).unwrap();
    h.run_steps(4);
    open(&mut h);
    assert_eq!(session_interpolation(&h), Interpolation::BicubicAutomatic);
    let _ = entries_enabled(&mut h);
    h.get_by_role_and_label(Role::ListBoxOption, "Nearest Neighbor").click();
    h.run_steps(4);
    assert_eq!(session_interpolation(&h), Interpolation::NearestNeighbor);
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

/// #15898: the menu lists the six methods in the reference's order, starts on General › Image Interpolation until one
/// is picked, and the picked method is the one `edit.transform` gets.
#[test]
fn the_menu_lists_six_methods_from_the_preference_and_commits_the_pick() {
    let mut h = harness(8, None);
    open(&mut h);
    assert_eq!(shown(&h).as_deref(), Some("Bicubic Automatic"), "the preference as it ships");
    assert!(entries_enabled(&mut h).iter().all(|(_, on)| *on));
    let tops: Vec<f32> = ENTRIES.iter().map(|label| h.get_by_role_and_label(Role::ListBoxOption, label).rect().top()).collect();
    assert!(tops.windows(2).all(|pair| pair[0] < pair[1]), "the reference's order, top to bottom: {tops:?}");

    h.get_by_role_and_label(Role::ListBoxOption, "Bicubic Sharper").click();
    h.run_steps(4);
    h.state_mut().ui.transform.as_mut().expect("an open box").edit_box(|b| *b = b.scaled_about_pivot(2.0, 2.0));
    crate::transform_tool::commit(h.state_mut());
    h.run_steps(4);
    let journal = &h.state().session.journal;
    let (_, params) = journal.iter().rev().find(|(id, _)| id == "edit.transform").expect("the commit runs the command");
    assert_eq!(params["interpolation"], "bicubicSharper");

    let mut h = harness(8, None);
    h.state_mut().session.edit_prefs(|p| p.general.image_interpolation = photocraft_engine::prefs::Interpolation::BicubicSmoother);
    open(&mut h);
    assert_eq!(shown(&h).as_deref(), Some("Bicubic Smoother"), "a changed preference moves the start");
}
