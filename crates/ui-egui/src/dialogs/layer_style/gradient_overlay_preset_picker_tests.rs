//! #14911: the Gradient Overlay page's gradient row is a thumbnail with an arrow to the Gradients panel's presets in
//! their folders and Reverse beside it; a click on the thumbnail opens the Gradient Editor dialog (colour and
//! transparency stops, midpoints, Smoothness), whose OK applies and whose Cancel leaves the overlay as it was; the
//! colour midpoints travel through `layer.layerStyle.gradientOverlay` and change the result as measured.

use craft::imaging::layer_style::{EffectId, EffectKind, StyleValue};
use craft::imaging::ui::layer_style::{GradientAction, GradientKey, HostedLayerStyle};
use craft::theme::Srgba;
use craft::ui::dialog::{DialogId, StackDialog as _};
use egui::accesskit::Role;
use egui::{Modifiers, PointerButton, Pos2, Rect, pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable as _;
use photocraft_doc::Effect;
use photocraft_engine::presets::gradients::GradientPreset;
use photocraft_engine::presets::{Group, PresetsExt};
use serde_json::{Value, json};

use super::gradient_field::{GradientEditorDialog, preset_action};
use super::tests::{app_with_layer, cancel, draft, edit, first_of, harness, layer_effects, ok, param};
use super::{Child, gradient_presets, open, take};
use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The reference application's red channel at x 200 down the orange rectangle, black to white, Classic, Smoothness
/// 100 %, Linear, angle 90, scale 100, with midpoint 25 on the second colour stop (the issue's measurement).
const MEASURED: [(usize, i32); 12] =
    [(75, 255), (76, 254), (94, 242), (112, 225), (131, 204), (149, 181), (150, 179), (168, 155), (187, 128), (205, 56), (223, 4), (224, 2)];

/// The issue's test document: 400 x 300 px at 72 ppi, RGB 8 bit, a white Background and a pixel layer with an orange
/// (255,128,0) rectangle at x 100..299, y 75..224, active.
fn test_document() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300, "resolution": 72, "background": "#ffffff"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let id = app.session.active().unwrap().active_layer.unwrap();
    app.session
        .edit("orange", |doc, _| {
            let surf = doc.layer_mut(id).unwrap().surface_mut().unwrap();
            let r = photocraft_geom::Rect::from_xywh(100, 75, 200, 150);
            let px = photocraft_raster::from_rgba(&surf.format(), [1.0, 128.0 / 255.0, 0.0, 1.0]);
            surf.write_region(r, &px.repeat(200 * 150));
            Ok(())
        })
        .unwrap();
    app
}

/// The overlay of the issue's measurement without its midpoint: black to white, Classic, Smoothness 100 %.
fn black_to_white() -> Value {
    json!({"stops": [[0, "#000000"], [1, "#ffffff"]], "method": "classic", "smoothness": 100, "style": "linear", "angle": 90, "scale": 100, "blend": "Normal", "opacity": 100})
}

/// The composite's red channel at x 200 for each measured row.
fn red_column(app: &PhotocraftApp) -> Vec<i32> {
    let d = app.session.active().unwrap();
    let px = photocraft_compose::render(&d.doc, d.doc.bounds()).into_px();
    MEASURED.iter().map(|&(y, _)| (px[y * 400 + 200][0] * 255.0).round() as i32).collect()
}

fn assert_measured_column(app: &PhotocraftApp) {
    let got = red_column(app);
    for (&(y, want), g) in MEASURED.iter().zip(&got) {
        assert!((g - want).abs() <= 2, "red at (200, {y}): {g}, the reference gives {want}; column {got:?}");
    }
}

/// The active layer's Gradient Overlay.
fn overlay_effect(app: &PhotocraftApp) -> Effect {
    layer_effects(&app.session).into_iter().find(|e| matches!(e, Effect::GradientOverlay { .. })).expect("a Gradient Overlay")
}

/// The draft's gradient of `overlay`.
fn stops_of(app: &PhotocraftApp, id: DialogId, overlay: EffectId) -> craft::color_ui::gradient::GradientStops {
    match param(&draft(app, id).style, overlay, "stops") {
        Some(StyleValue::Gradient(stops)) => stops,
        other => panic!("the overlay's stops are a gradient, not {other:?}"),
    }
}

/// The open Gradient Editor child of the Layer Style dialog.
fn editor(app: &PhotocraftApp) -> DialogId {
    match &app.layer_style_child {
        Some((_, Child::Gradient { id, .. })) => *id,
        _ => panic!("the Gradient Editor is open"),
    }
}

/// Asks for the Gradient Editor on `overlay`'s gradient as automation does (`ui.dialog.set` of `editGradient`) and
/// lets the app answer the ask.
fn ask_for_editor(app: &mut PhotocraftApp, id: DialogId, overlay: EffectId) -> DialogId {
    let ctx = app.ctx().clone();
    let dialog = app.framework.dialogs.get_mut_by_id::<HostedLayerStyle>(id).expect("the Layer Style dialog is open");
    dialog.set_json_field(&ctx, "editGradient", json!({"effect": overlay.key(), "key": "stops"})).expect("the Gradient field takes the ask");
    take(app, &ctx);
    editor(app)
}

/// Sets `field` of the open Gradient Editor `child`, as `ui.dialog.set` does.
fn set_in_editor(app: &mut PhotocraftApp, child: DialogId, field: &str, value: Value) {
    let ctx = app.ctx().clone();
    let dialog = app.framework.dialogs.get_mut_by_id::<GradientEditorDialog>(child).expect("the Gradient Editor is open");
    dialog.set_json_field(&ctx, field, value).expect("the editor takes the value");
}

/// A primary click at `at`: the pointer moves there, presses and releases.
fn click_at(h: &mut H, at: Pos2) {
    h.event(egui::Event::PointerMoved(at));
    h.run_steps(2);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(4);
}

/// The Gradient field: the thumbnail with the arrow at its right end.
fn gradient_field(h: &H) -> Rect {
    h.get_by_role_and_label(Role::ComboBox, "Gradient").rect()
}

fn thumbnail(field: Rect) -> Pos2 {
    pos2(field.left() + field.height() / 2.0, field.center().y)
}

fn arrow(field: Rect) -> Pos2 {
    pos2(field.right() - field.height() / 2.0, field.center().y)
}

/// The library the tests offer: "Basics" with Foreground to Background and Black, White, and "Pastels" with Mint.
fn library(app: &mut PhotocraftApp) {
    app.session.presets_mut().gradients = vec![
        Group::new("Basics", vec![GradientPreset::foreground_to_background(), GradientPreset::new("Black, White", &["#000000", "#ffffff"])]),
        Group::new("Pastels", vec![GradientPreset::new("Mint", &["#c8f7dc", "#ffffff"])]),
    ];
}

/// Done when: the row shows the gradient as a thumbnail with an arrow button right of it and Reverse beside it.
#[test]
fn the_gradient_row_is_a_thumbnail_with_reverse_beside_it() {
    let mut app = app_with_layer(32);
    let _ = open(&mut app, Some(EffectKind::GradientOverlay.key())).unwrap();
    let h = harness(app);
    let field = gradient_field(&h);
    let reverse = h.get_by_role_and_label(Role::CheckBox, "Reverse").rect();
    assert!(reverse.left() >= field.right(), "Reverse follows the field: {reverse:?} after {field:?}");
    assert!(reverse.top() < field.bottom() && reverse.bottom() > field.top(), "Reverse is on the field's line: {reverse:?} beside {field:?}");
}

/// Done when: the arrow opens the presets in their folders; a single click applies a preset, with the foreground and
/// background baked in, and the popup stays open; Escape closes it and keeps the pick.
#[test]
fn the_arrow_offers_the_gradients_panel_folders_and_a_click_applies_a_preset() {
    let mut app = app_with_layer(32);
    library(&mut app);
    app.session.tools.foreground = [1.0, 0.0, 0.0, 1.0];
    let folders = gradient_presets(&app);
    // The factory gradient leads at the top level (a folder with no name), then the library's folders.
    assert_eq!(folders.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), ["", "Basics", "Pastels"], "the library's folders, in order");
    assert!(folders[1].presets[0].1.color[0].color.same_rgb8(Srgba::rgb(1.0, 0.0, 0.0)), "Foreground to Background starts at the foreground");

    let id = open(&mut app, Some(EffectKind::GradientOverlay.key())).unwrap();
    let overlay = first_of(&app, id, EffectKind::GradientOverlay);
    let mut h = harness(app);
    let field = gradient_field(&h);
    click_at(&mut h, arrow(field));
    assert!(h.query_all_by_label("Basics").next().is_some() && h.query_all_by_label("Pastels").next().is_some(), "the arrow opens the folders");
    assert!(h.state().layer_style_child.is_none(), "the arrow opens no Gradient Editor");

    h.query_all_by_label("Mint").next().expect("the Mint row").click();
    h.run_steps(4);
    let picked = stops_of(h.state(), id, overlay);
    assert!(picked.color[0].color.same_rgb8(Srgba::rgb(200.0 / 255.0, 247.0 / 255.0, 220.0 / 255.0)), "one click applies Mint: {picked:?}");
    assert!(h.query_all_by_label("Basics").next().is_some(), "the popup stays open after a click");

    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!(h.query_all_by_label("Pastels").next().is_none(), "Escape closes the popup");
    assert_eq!(stops_of(h.state(), id, overlay), picked, "Escape keeps the pick");
}

/// The popup's New button saves the overlay's gradient as a preset, and Delete removes the preset it names, through
/// the Gradients panel's commands.
#[test]
fn new_and_delete_edit_the_gradient_library() {
    let mut app = app_with_layer(32);
    library(&mut app);
    app.run("layer.layerStyle.gradientOverlay", json!({"stops": [[0, "#102030"], [1, "#405060"]], "method": "classic"})).unwrap();
    let id = open(&mut app, Some(EffectKind::GradientOverlay.key())).unwrap();
    let mut h = harness(app);
    let at = arrow(gradient_field(&h));
    click_at(&mut h, at);
    h.get_by_label("New gradient preset").click();
    h.run_steps(4);
    let count = |app: &PhotocraftApp| app.session.presets().gradients.iter().map(|g| g.items.len()).sum::<usize>();
    assert_eq!(count(h.state()), 4, "New adds a preset");
    let added = gradient_presets(h.state()).into_iter().flat_map(|g| g.presets).find(|(name, _)| name == "Custom").expect("the new preset").1;
    assert!(added.color[0].color.same_rgb8(Srgba::rgb(16.0 / 255.0, 32.0 / 255.0, 48.0 / 255.0)), "the preset holds the overlay's gradient: {added:?}");

    // The popup's folder 1 is the library's first: the factory gradient leads at the top level.
    preset_action(h.state_mut(), GradientAction::Delete(GradientKey::preset(1, 1)));
    let names: Vec<String> = h.state().session.presets().gradients[0].items.iter().map(|p| p.name.clone()).collect();
    assert!(!names.iter().any(|n| n == "Black, White"), "Delete removes the preset it names: {names:?}");
    assert_eq!(count(h.state()), 3);
    assert!(h.state().framework.dialogs.get_by_id::<HostedLayerStyle>(id).is_some(), "the Layer Style dialog stays open");
}

/// Done when: a click on the thumbnail opens a Gradient Editor dialog on the overlay's gradient; its OK applies the
/// midpoint, which reaches the document through the command and gives the measured column.
#[test]
fn the_thumbnail_opens_the_gradient_editor_and_its_ok_gives_the_measured_column() {
    let mut app = test_document();
    app.run("layer.layerStyle.gradientOverlay", black_to_white()).unwrap();
    let id = open(&mut app, Some(EffectKind::GradientOverlay.key())).unwrap();
    let overlay = first_of(&app, id, EffectKind::GradientOverlay);
    let mut h = harness(app);
    let at = thumbnail(gradient_field(&h));
    click_at(&mut h, at);
    let child = editor(h.state());
    let fields = h.state().framework.dialogs.get_by_id::<GradientEditorDialog>(child).and_then(|d| d.json_fields()).expect("the editor's fields");
    assert_eq!(fields["stops"], json!([[0.0, "#000000"], [1.0, "#ffffff"]]), "the editor starts from the overlay's gradient");
    assert_eq!(fields["smoothness"], json!(100.0), "and its Smoothness");

    set_in_editor(h.state_mut(), child, "midpoints", json!([0.25]));
    ok(h.state_mut(), child);
    h.run_steps(2);
    assert!(h.state().layer_style_child.is_none(), "OK closes the editor");
    assert!((stops_of(h.state(), id, overlay).color[0].midpoint - 0.25).abs() < 1e-6, "OK applies the midpoint to the page");
    ok(h.state_mut(), id);
    let Effect::GradientOverlay { interpolation: Some(source), .. } = overlay_effect(h.state()) else { panic!("the overlay keeps its method") };
    assert_eq!(source.midpoints, [0.25], "the document keeps the midpoint");
    assert_measured_column(h.state());
}

/// Done when: Cancel leaves the overlay unchanged; while the editor is open the page previews its gradient.
#[test]
fn cancel_in_the_gradient_editor_leaves_the_overlay_unchanged() {
    let mut app = app_with_layer(32);
    app.run("layer.layerStyle.gradientOverlay", json!({"stops": [[0, "#ff0000"], [1, "#0000ff"]], "method": "smooth"})).unwrap();
    let id = open(&mut app, Some(EffectKind::GradientOverlay.key())).unwrap();
    let overlay = first_of(&app, id, EffectKind::GradientOverlay);
    let before = draft(&app, id).style.effect(overlay).unwrap().params.clone();
    let child = ask_for_editor(&mut app, id, overlay);
    set_in_editor(&mut app, child, "midpoints", json!([0.7]));
    set_in_editor(&mut app, child, "smoothness", json!(40));
    let ctx = app.ctx().clone();
    take(&mut app, &ctx);
    assert!((stops_of(&app, id, overlay).color[0].midpoint - 0.7).abs() < 1e-6, "the page previews the editor's midpoint");
    assert_eq!(param(&draft(&app, id).style, overlay, "smoothness"), Some(StyleValue::Number(40.0)), "and its Smoothness");

    cancel(&mut app, child);
    assert!(app.layer_style_child.is_none(), "Cancel closes the editor");
    assert_eq!(draft(&app, id).style.effect(overlay).unwrap().params, before, "Cancel leaves the overlay as it was");
}

/// Done when: the command accepts midpoints, and midpoint 25 on the second colour stop gives the reference
/// application's column within 2 levels.
#[test]
fn midpoint_25_through_the_command_gives_the_measured_column() {
    let mut app = test_document();
    let mut params = black_to_white();
    params["midpoints"] = json!([0.25]);
    app.run("layer.layerStyle.gradientOverlay", params).unwrap();
    assert_measured_column(&app);
}

/// Midpoints the gradient cannot hold are refused, not dropped: out of range, not a number, or a count that does not
/// match the segments of the stops given with them.
#[test]
fn the_command_refuses_midpoints_it_cannot_hold() {
    let mut app = app_with_layer(32);
    for midpoints in [json!([0.99]), json!(["half"]), json!([0.3, 0.6]), json!(0.3)] {
        let mut params = black_to_white();
        params["midpoints"] = midpoints.clone();
        assert!(app.run("layer.layerStyle.gradientOverlay", params).is_err(), "{midpoints} is refused");
    }
    // Without stops the count is checked against the ones the method bakes: two ends, one segment.
    let params = json!({"from": "#000000", "to": "#ffffff", "method": "classic", "midpoints": [0.3, 0.5, 0.7]});
    assert!(app.run("layer.layerStyle.gradientOverlay", params).is_err(), "three midpoints on a two-stop gradient are refused");
}

/// The Gradient Editor's automation fields refuse what the command refuses, and new stops of another count start every
/// segment halfway, as the command does.
#[test]
fn the_gradient_editor_refuses_what_the_command_refuses() {
    let mut app = app_with_layer(32);
    app.run("layer.layerStyle.gradientOverlay", black_to_white()).unwrap();
    let id = open(&mut app, Some(EffectKind::GradientOverlay.key())).unwrap();
    let overlay = first_of(&app, id, EffectKind::GradientOverlay);
    let child = ask_for_editor(&mut app, id, overlay);
    let ctx = app.ctx().clone();
    let editor = app.framework.dialogs.get_mut_by_id::<GradientEditorDialog>(child).expect("the Gradient Editor is open");
    let before = editor.current().clone();
    for (field, value) in [
        ("midpoints", json!(0.3)),
        ("midpoints", json!([0.99])),
        ("midpoints", json!([0.3, 0.6])),
        ("stops", json!([[0, "#000000"], [1, 7]])),
        ("opacityStops", json!([[0, "half"], [1, 100]])),
    ] {
        assert!(editor.set_json_field(&ctx, field, value.clone()).is_err(), "{field} {value} is refused");
        assert_eq!(editor.current(), &before, "a refused value leaves the gradient as it was");
    }
    editor.set_json_field(&ctx, "midpoints", json!([0.25])).unwrap();
    editor.set_json_field(&ctx, "stops", json!([[0, "#000000"], [0.5, "#808080"], [1, "#ffffff"]])).unwrap();
    let midpoints: Vec<f32> = editor.current().stops.color.iter().map(|s| s.midpoint).collect();
    assert!(midpoints.iter().all(|m| (m - 0.5).abs() < 1e-6), "a new stop count starts every segment halfway: {midpoints:?}");
}

/// An overlay's midpoints open on the page, and OK without edits leaves the overlay exactly as it was.
#[test]
fn an_overlay_keeps_its_midpoints_through_an_unchanged_ok() {
    let mut app = app_with_layer(32);
    let mut params = black_to_white();
    params["midpoints"] = json!([0.25]);
    app.run("layer.layerStyle.gradientOverlay", params).unwrap();
    let original = overlay_effect(&app);
    let id = open(&mut app, Some(EffectKind::GradientOverlay.key())).unwrap();
    let overlay = first_of(&app, id, EffectKind::GradientOverlay);
    assert!((stops_of(&app, id, overlay).color[0].midpoint - 0.25).abs() < 1e-6, "the page shows the overlay's midpoint");
    ok(&mut app, id);
    assert_eq!(overlay_effect(&app), original, "an unchanged OK keeps the overlay");
}

/// An overlay without a recorded method (its stops are used as they are) takes a midpoint set in the Gradient Editor:
/// the edit reaches the document with a method that bakes it, on all of the overlay's stops, instead of being dropped.
#[test]
fn a_midpoint_on_an_overlay_without_a_method_reaches_the_document() {
    let mut app = app_with_layer(32);
    app.run("layer.layerStyle.gradientOverlay", json!({"stops": [[0, "#ff0000"], [0.5, "#00ff00"], [1, "#0000ff"]]})).unwrap();
    assert!(matches!(overlay_effect(&app), Effect::GradientOverlay { interpolation: None, .. }), "the overlay starts without a method");
    let id = open(&mut app, Some(EffectKind::GradientOverlay.key())).unwrap();
    let overlay = first_of(&app, id, EffectKind::GradientOverlay);
    let child = ask_for_editor(&mut app, id, overlay);
    set_in_editor(&mut app, child, "midpoints", json!([0.25, 0.5]));
    ok(&mut app, child);
    let ctx = app.ctx().clone();
    take(&mut app, &ctx);
    ok(&mut app, id);
    let Effect::GradientOverlay { interpolation: Some(source), .. } = overlay_effect(&app) else { panic!("the overlay takes a method for its midpoint") };
    assert_eq!(source.stops.len(), 3, "the midpoints stay on the overlay's own stops: {:?}", source.stops);
    assert_eq!(source.midpoints, [0.25, 0.5], "the document keeps the midpoint");
}

/// The popup follows the library while the dialog is open, and Delete removes the preset that was clicked even when the
/// library moved after the popup was built.
#[test]
fn the_popup_follows_the_library_and_delete_acts_on_the_clicked_preset() {
    let mut app = app_with_layer(32);
    library(&mut app);
    let _ = open(&mut app, Some(EffectKind::GradientOverlay.key())).unwrap();
    let mut h = harness(app);
    h.run_steps(2);

    // The library moves (as an import answered in a later question does) before the clicked Delete is answered.
    h.state_mut().session.presets_mut().gradients.reverse();
    preset_action(h.state_mut(), GradientAction::Delete(GradientKey::preset(1, 1)));
    let names: Vec<String> = h.state().session.presets().gradients.iter().flat_map(|g| g.items.iter().map(|p| p.name.clone())).collect();
    assert!(!names.iter().any(|n| n == "Black, White"), "Delete removes the preset the popup showed there: {names:?}");
    assert!(names.iter().any(|n| n == "Mint"), "and no other: {names:?}");

    h.state_mut().session.presets_mut().gradients.push(Group::new("Fresh", vec![GradientPreset::new("Sky", &["#87ceeb", "#ffffff"])]));
    h.run_steps(4);
    let at = arrow(gradient_field(&h));
    click_at(&mut h, at);
    assert!(h.query_all_by_label("Fresh").next().is_some(), "the popup shows a folder added while the dialog is open");
}

/// Two Deletes answered in one pass each act on the preset the popup showed where it was clicked: the first one's edit
/// does not shift what the second names.
#[test]
fn deletes_in_one_pass_act_on_the_presets_the_popup_showed() {
    let mut app = app_with_layer(32);
    library(&mut app);
    let _ = open(&mut app, Some(EffectKind::GradientOverlay.key())).unwrap();
    let mut h = harness(app);
    h.run_steps(2);

    // Both clicks name the first preset of the library's first folder, as the popup showed it.
    preset_action(h.state_mut(), GradientAction::Delete(GradientKey::preset(1, 0)));
    preset_action(h.state_mut(), GradientAction::Delete(GradientKey::preset(1, 0)));
    let names: Vec<String> = h.state().session.presets().gradients.iter().flat_map(|g| g.items.iter().map(|p| p.name.clone())).collect();
    assert!(names.iter().any(|n| n == "Black, White"), "the preset that moved into the clicked place stays: {names:?}");
    assert_eq!(names.len(), 2, "only the clicked preset goes: {names:?}");
}

/// Smoothness alone, changed in the Gradient Editor on an overlay without a recorded method, bakes the stops the
/// editor showed: the overlay keeps every one of them instead of a rebuild from its end colours.
#[test]
fn smoothness_on_an_overlay_without_a_method_keeps_its_stops() {
    let mut app = app_with_layer(32);
    app.run("layer.layerStyle.gradientOverlay", json!({"stops": [[0, "#ff0000"], [0.5, "#00ff00"], [1, "#0000ff"]]})).unwrap();
    assert!(matches!(overlay_effect(&app), Effect::GradientOverlay { interpolation: None, .. }), "the overlay starts without a method");
    let id = open(&mut app, Some(EffectKind::GradientOverlay.key())).unwrap();
    let overlay = first_of(&app, id, EffectKind::GradientOverlay);
    let child = ask_for_editor(&mut app, id, overlay);
    set_in_editor(&mut app, child, "smoothness", json!(40));
    ok(&mut app, child);
    let ctx = app.ctx().clone();
    take(&mut app, &ctx);
    ok(&mut app, id);
    let Effect::GradientOverlay { interpolation: Some(source), .. } = overlay_effect(&app) else { panic!("the overlay takes a method for its Smoothness") };
    assert_eq!(source.stops.len(), 3, "the middle stop stays: {:?}", source.stops);
    assert!(source.smoothness < 100.0, "the document keeps the Smoothness: {}", source.smoothness);
}

/// The command refuses midpoints it would not bake, on an overlay left without a method, and takes halfway ones there.
#[test]
fn the_command_refuses_midpoints_without_a_method() {
    let mut app = app_with_layer(32);
    let params = json!({"from": "#000000", "to": "#ffffff", "midpoints": [0.3]});
    assert!(app.run("layer.layerStyle.gradientOverlay", params).is_err(), "a midpoint without a method is refused");
    let params = json!({"from": "#000000", "to": "#ffffff", "method": "custom", "midpoints": [0.3]});
    assert!(app.run("layer.layerStyle.gradientOverlay", params).is_err(), "so is one with custom");
    let params = json!({"from": "#000000", "to": "#ffffff", "midpoints": [0.5]});
    assert!(app.run("layer.layerStyle.gradientOverlay", params).is_ok(), "halfway is no midpoint");
}

/// The Gradient Editor takes every colour form the command takes: `[r, g, b]` stops are kept, not skipped.
#[test]
fn the_gradient_editor_keeps_rgb_stops() {
    let mut app = app_with_layer(32);
    app.run("layer.layerStyle.gradientOverlay", black_to_white()).unwrap();
    let id = open(&mut app, Some(EffectKind::GradientOverlay.key())).unwrap();
    let overlay = first_of(&app, id, EffectKind::GradientOverlay);
    let child = ask_for_editor(&mut app, id, overlay);
    set_in_editor(&mut app, child, "stops", json!([[0, [1, 0, 0]], [0.5, "#00ff00"], [1, "#0000ff"]]));
    let editor = app.framework.dialogs.get_by_id::<GradientEditorDialog>(child).expect("the Gradient Editor is open");
    let stops = &editor.current().stops.color;
    assert_eq!(stops.len(), 3, "every stop is kept: {stops:?}");
    assert!(stops[0].color.r > stops[0].color.g, "the first stop is red: {:?}", stops[0].color);
}

/// Halfway midpoints on an overlay without a method are taken only as many as its stops have segments.
#[test]
fn the_command_refuses_halfway_midpoints_of_another_count_without_a_method() {
    let mut app = app_with_layer(32);
    let params = json!({"from": "#000000", "to": "#ffffff", "midpoints": [0.5, 0.5]});
    assert!(app.run("layer.layerStyle.gradientOverlay", params).is_err(), "two midpoints on a two-stop gradient are refused");
    let params = json!({"stops": [[0, "#000000"], [0.5, "#808080"], [1, "#ffffff"]], "midpoints": [0.5]});
    assert!(app.run("layer.layerStyle.gradientOverlay", params).is_err(), "one midpoint on a three-stop gradient is refused");
}

/// The style preset writer refuses midpoints the layer commands refuse, instead of storing them.
#[test]
fn a_new_style_refuses_midpoints_the_commands_refuse() {
    let mut app = app_with_layer(32);
    let mut overlay = black_to_white();
    overlay["midpoints"] = json!([0.3, 0.6]);
    assert!(app.run("style.presets.new", json!({"name": "Odd", "effects": [["gradientOverlay", overlay]]})).is_err(), "a count off the stops is refused");
    let mut overlay = black_to_white();
    overlay["midpoints"] = json!([0.3]);
    assert!(app.run("style.presets.new", json!({"name": "Fine", "effects": [["gradientOverlay", overlay]]})).is_ok(), "a matching one is saved");
}

/// An overlay without a method (black to blue, its stops used as they are), the Gradients panel holding one imported
/// preset whose midpoints are not halfway, and the Layer Style dialog open on the overlay in a harness with the
/// preset picked from the popup, which is closed again. Gives the harness, the dialog, the overlay and the layer.
fn imported_preset_picked_on_an_overlay_without_a_method() -> (H, DialogId, EffectId, photocraft_doc::LayerId) {
    let mut app = app_with_layer(32);
    app.run("layer.layerStyle.gradientOverlay", json!({"stops": [[0, "#000000"], [1, "#0000ff"]]})).unwrap();
    assert!(matches!(overlay_effect(&app), Effect::GradientOverlay { interpolation: None, .. }), "the overlay starts without a method");
    let mut imported = GradientPreset::new("Imported", &["#000000", "#808080", "#ffffff"]);
    imported.color_midpoints = vec![0.5, 0.25, 0.7];
    app.session.presets_mut().gradients = vec![Group::new("Imports", vec![imported])];
    let layer = app.session.active().unwrap().active_layer.unwrap();
    let id = open(&mut app, Some(EffectKind::GradientOverlay.key())).unwrap();
    let overlay = first_of(&app, id, EffectKind::GradientOverlay);
    let mut h = harness(app);
    let field = gradient_field(&h);
    click_at(&mut h, arrow(field));
    h.query_all_by_label("Imported").next().expect("the Imported row").click();
    h.run_steps(4);
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert_eq!(stops_of(h.state(), id, overlay).color.len(), 3, "the pick applies the imported preset");
    (h, id, overlay, layer)
}

/// The Gradient Overlays of the style presets.
fn saved_overlays(app: &PhotocraftApp) -> Vec<Effect> {
    app.session
        .presets()
        .styles
        .iter()
        .flat_map(|g| g.items.iter())
        .flat_map(|st| st.effects.iter())
        .filter(|e| matches!(e, Effect::GradientOverlay { .. }))
        .cloned()
        .collect()
}

/// An imported preset picked in the popup on an overlay without a method gives it Classic (#24546 review): New Style
/// saves the style with the preset's midpoints instead of refusing it, and OK brings them to the document instead of
/// dropping them.
#[test]
fn a_picked_presets_midpoints_on_an_overlay_without_a_method_reach_a_new_style_and_the_document() {
    let (mut h, id, _, layer) = imported_preset_picked_on_an_overlay_without_a_method();
    let app = h.state_mut();
    let before = saved_overlays(app);
    super::save_new_style(app, id, layer);
    assert!(!app.ui.status_error, "New Style saves the style: {}", app.ui.status);
    let saved: Vec<Effect> = saved_overlays(app).into_iter().filter(|e| !before.contains(e)).collect();
    let [Effect::GradientOverlay { interpolation: Some(source), .. }] = &saved[..] else { panic!("the saved style bakes the midpoints: {saved:?}") };
    assert!((source.midpoints[0] - 0.25).abs() < 1e-6 && (source.midpoints[1] - 0.7).abs() < 1e-6, "with the preset's midpoints: {:?}", source.midpoints);

    ok(app, id);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    let Effect::GradientOverlay { interpolation: Some(source), .. } = overlay_effect(app) else { panic!("the overlay takes a method for the midpoints") };
    assert_eq!(source.stops.len(), 3, "the preset's stops: {:?}", source.stops);
    assert!((source.midpoints[0] - 0.25).abs() < 1e-6 && (source.midpoints[1] - 0.7).abs() < 1e-6, "the document keeps the midpoints: {:?}", source.midpoints);
}

/// The same pick on the Stroke page (#24546 review): a gradient stroke without a method, which the page shows as
/// Custom, takes Classic with the imported preset, so OK brings the preset's midpoints to the document instead of
/// dropping them while the thumbnail shows them.
#[test]
fn a_picked_presets_midpoints_on_a_stroke_without_a_method_reach_the_document() {
    let stroke_fill = |app: &PhotocraftApp| {
        layer_effects(&app.session)
            .into_iter()
            .find_map(|e| match e {
                Effect::Stroke(s) => Some(s.fill),
                _ => None,
            })
            .expect("a Stroke")
    };
    let mut app = app_with_layer(32);
    app.run("layer.layerStyle.stroke", json!({"size": 4, "fillType": "gradient", "stops": [[0, "#000000"], [1, "#0000ff"]]})).unwrap();
    assert!(stroke_fill(&app).interpolation.is_none(), "the stroke starts without a method");
    let mut imported = GradientPreset::new("Imported", &["#000000", "#808080", "#ffffff"]);
    imported.color_midpoints = vec![0.5, 0.25, 0.7];
    app.session.presets_mut().gradients = vec![Group::new("Imports", vec![imported])];
    let id = open(&mut app, Some(EffectKind::Stroke.key())).unwrap();
    let stroke = first_of(&app, id, EffectKind::Stroke);
    let mut h = harness(app);
    let field = gradient_field(&h);
    click_at(&mut h, arrow(field));
    h.query_all_by_label("Imported").next().expect("the Imported row").click();
    h.run_steps(4);
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert_eq!(stops_of(h.state(), id, stroke).color.len(), 3, "the pick applies the imported preset");

    let app = h.state_mut();
    ok(app, id);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    let Some(source) = stroke_fill(app).interpolation else { panic!("the stroke takes a method for the midpoints") };
    assert_eq!(source.stops.len(), 3, "the preset's stops: {:?}", source.stops);
    assert!((source.midpoints[0] - 0.25).abs() < 1e-6 && (source.midpoints[1] - 0.7).abs() < 1e-6, "the document keeps the midpoints: {:?}", source.midpoints);
}

/// Custom chosen on the page after such a pick stays Custom, and New Style still saves the style: Custom bakes no
/// midpoints, so they stay out of it as they stay out of OK.
#[test]
fn custom_chosen_after_a_pick_with_midpoints_stays_and_new_style_saves() {
    let (mut h, id, overlay, layer) = imported_preset_picked_on_an_overlay_without_a_method();
    edit(h.state_mut(), id, |d| d.set_param(overlay, "method", StyleValue::Text("custom".into())));
    h.run_steps(4);
    assert_eq!(param(&draft(h.state(), id).style, overlay, "method"), Some(StyleValue::Text("custom".into())), "the page keeps Custom");
    let app = h.state_mut();
    let before = saved_overlays(app).len();
    super::save_new_style(app, id, layer);
    assert!(!app.ui.status_error, "New Style saves the style: {}", app.ui.status);
    assert_eq!(saved_overlays(app).len(), before + 1, "a style with the overlay is saved");
}

/// An imported preset's colour midpoints come with it in the popup: a .grd keeps one per stop, for the segment that
/// ends there.
#[test]
fn the_popup_carries_an_imported_presets_midpoints() {
    let mut app = app_with_layer(32);
    let mut imported = GradientPreset::new("Imported", &["#000000", "#808080", "#ffffff"]);
    imported.color_midpoints = vec![0.5, 0.25, 0.7];
    app.session.presets_mut().gradients = vec![Group::new("Imports", vec![imported])];
    let folders = gradient_presets(&app);
    let (_, stops) = folders.iter().flat_map(|g| g.presets.iter()).find(|(name, _)| name == "Imported").expect("the imported preset");
    let midpoints: Vec<f32> = stops.color.iter().take(2).map(|s| s.midpoint).collect();
    assert!((midpoints[0] - 0.25).abs() < 1e-6 && (midpoints[1] - 0.7).abs() < 1e-6, "the preset's midpoints, one per segment: {midpoints:?}");
}

/// The Classic the Gradient Editor gave an overlay without a method stays the editor's across a second session: putting
/// the midpoints back halfway there still bakes every stop the editor showed on OK.
#[test]
fn an_editor_classic_keeps_its_stops_across_editor_sessions() {
    let mut app = app_with_layer(32);
    app.run("layer.layerStyle.gradientOverlay", json!({"stops": [[0, "#ff0000"], [0.5, "#00ff00"], [1, "#0000ff"]]})).unwrap();
    let id = open(&mut app, Some(EffectKind::GradientOverlay.key())).unwrap();
    let overlay = first_of(&app, id, EffectKind::GradientOverlay);
    let ctx = app.ctx().clone();
    for midpoints in [json!([0.25, 0.5]), json!([0.5, 0.5])] {
        let child = ask_for_editor(&mut app, id, overlay);
        set_in_editor(&mut app, child, "midpoints", midpoints);
        ok(&mut app, child);
        take(&mut app, &ctx);
    }
    ok(&mut app, id);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    let Effect::GradientOverlay { interpolation: Some(source), .. } = overlay_effect(&app) else { panic!("the overlay takes the editor's method") };
    assert_eq!(source.stops.len(), 3, "the middle stop stays: {:?}", source.stops);
}

/// A midpoint edited on an overlay whose recorded stops are more than a command takes applies: the unedited stops stay
/// out of the command, and the overlay keeps its own.
#[test]
fn a_midpoint_on_a_recorded_gradient_with_many_stops_applies() {
    use photocraft_color::Color;
    use photocraft_engine::layer_style::MAX_STOPS;

    let mut app = app_with_layer(32);
    app.run("layer.layerStyle.gradientOverlay", black_to_white()).unwrap();
    let n = MAX_STOPS + 1;
    let at = |i: usize| i as f32 / (n - 1) as f32;
    let stops: Vec<(f32, Color)> = (0..n).map(|i| (at(i), Color::rgb(at(i), 0.0, 1.0 - at(i)))).collect();
    let state = app.session.active_mut().unwrap();
    let active_layer = state.active_layer.unwrap();
    let loaded = &mut std::sync::Arc::make_mut(state.doc_mut()).layer_mut(active_layer).unwrap().effects.items[0];
    let Effect::GradientOverlay { interpolation, .. } = loaded else { panic!("an overlay") };
    *interpolation = Some(photocraft_doc::effects::GradientInterpolation::new("classic", 100.0, stops.clone()));

    let id = open(&mut app, Some(EffectKind::GradientOverlay.key())).unwrap();
    let overlay = first_of(&app, id, EffectKind::GradientOverlay);
    let child = ask_for_editor(&mut app, id, overlay);
    let mut midpoints = vec![json!(0.5); n - 1];
    midpoints[0] = json!(0.25);
    set_in_editor(&mut app, child, "midpoints", Value::Array(midpoints));
    ok(&mut app, child);
    let ctx = app.ctx().clone();
    take(&mut app, &ctx);
    ok(&mut app, id);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    let Effect::GradientOverlay { interpolation: Some(source), .. } = overlay_effect(&app) else { panic!("the overlay keeps its method") };
    assert_eq!(source.stops, stops, "the overlay keeps its recorded stops");
    assert!((source.midpoints[0] - 0.25).abs() < 1e-6, "and takes the midpoint: {:?}", &source.midpoints[..2]);
}

/// A gradient stroke's midpoints are refused where the command would not bake them, as an overlay's are.
#[test]
fn the_command_refuses_stroke_midpoints_it_would_not_bake() {
    let mut app = app_with_layer(32);
    let stops = json!([[0, "#000000"], [1, "#ffffff"]]);
    for params in [
        json!({"fillType": "gradient", "stops": stops, "midpoints": [0.3]}),
        json!({"fillType": "gradient", "stops": stops, "method": "classic", "midpoints": [0.3, 0.7]}),
        json!({"fillType": "gradient", "method": "classic", "midpoints": [0.3, 0.7]}),
        json!({"stops": stops, "method": "classic", "midpoints": [0.3]}),
    ] {
        assert!(app.run("layer.layerStyle.stroke", params.clone()).is_err(), "{params} is refused");
    }
    let params = json!({"fillType": "gradient", "stops": stops, "method": "classic", "midpoints": [0.3]});
    assert!(app.run("layer.layerStyle.stroke", params).is_ok(), "a midpoint with a method is taken");
}

/// Custom chosen on the Stroke page after a pick with midpoints: New Style and OK leave the midpoints out, which
/// Custom does not bake, instead of being refused.
#[test]
fn custom_chosen_on_a_stroke_after_a_pick_with_midpoints_applies() {
    let mut app = app_with_layer(32);
    app.run("layer.layerStyle.stroke", json!({"size": 4, "fillType": "gradient", "stops": [[0, "#000000"], [1, "#0000ff"]]})).unwrap();
    let mut imported = GradientPreset::new("Imported", &["#000000", "#808080", "#ffffff"]);
    imported.color_midpoints = vec![0.5, 0.25, 0.7];
    app.session.presets_mut().gradients = vec![Group::new("Imports", vec![imported])];
    let layer = app.session.active().unwrap().active_layer.unwrap();
    let id = open(&mut app, Some(EffectKind::Stroke.key())).unwrap();
    let stroke = first_of(&app, id, EffectKind::Stroke);
    let mut h = harness(app);
    let field = gradient_field(&h);
    click_at(&mut h, arrow(field));
    h.query_all_by_label("Imported").next().expect("the Imported row").click();
    h.run_steps(4);
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    edit(h.state_mut(), id, |d| d.set_param(stroke, "method", StyleValue::Text("custom".into())));
    h.run_steps(4);

    let app = h.state_mut();
    super::save_new_style(app, id, layer);
    assert!(!app.ui.status_error, "New Style saves the style: {}", app.ui.status);
    ok(app, id);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    let applied = layer_effects(&app.session).into_iter().find_map(|e| match e {
        Effect::Stroke(s) => Some(s.paint),
        _ => None,
    });
    let Some(photocraft_doc::FxPaint::Gradient(gradient)) = applied else { panic!("a gradient stroke: {applied:?}") };
    assert_eq!(gradient.stops.len(), 3, "OK applies the picked stops: {:?}", gradient.stops);
}

/// Delete removes the row that was clicked, not an earlier preset of the same name nor one of its name in a subfolder.
#[test]
fn delete_in_the_popup_removes_the_clicked_row_and_no_like_named_one() {
    let mut app = app_with_layer(32);
    let preset = |color: &str| GradientPreset::new("Same", &[color, "#ffffff"]);
    let mut folder = Group::new("Mine", vec![preset("#ff0000"), preset("#00ff00")]);
    folder.subgroups = vec![Group::new("Nested", vec![preset("#0000ff")])];
    app.session.presets_mut().gradients = vec![folder.clone()];
    let _ = open(&mut app, Some(EffectKind::GradientOverlay.key())).unwrap();

    preset_action(&mut app, GradientAction::Delete(GradientKey::preset(1, 1)));
    assert!(!app.ui.status_error, "{}", app.ui.status);
    folder.items.pop();
    assert_eq!(app.session.presets().gradients, [folder]);
}

/// Smoothness on a gradient without a method that holds more stops than a command takes cannot be applied: the editor
/// leaves the gradient as it was and says so, and OK still applies the dialog's other edits.
#[test]
fn smoothness_on_too_many_stops_without_a_method_leaves_ok_working() {
    use photocraft_color::Color;
    use photocraft_engine::layer_style::MAX_STOPS;

    let mut app = app_with_layer(32);
    app.run("layer.layerStyle.gradientOverlay", json!({"stops": [[0, "#000000"], [1, "#ffffff"]]})).unwrap();
    let n = MAX_STOPS + 1;
    let at = |i: usize| i as f32 / (n - 1) as f32;
    let stops: Vec<(f32, Color)> = (0..n).map(|i| (at(i), Color::rgb(at(i), 0.0, 1.0 - at(i)))).collect();
    let state = app.session.active_mut().unwrap();
    let active_layer = state.active_layer.unwrap();
    let loaded = &mut std::sync::Arc::make_mut(state.doc_mut()).layer_mut(active_layer).unwrap().effects.items[0];
    let Effect::GradientOverlay { gradient, .. } = loaded else { panic!("an overlay") };
    gradient.stops = stops.clone();

    let id = open(&mut app, Some(EffectKind::GradientOverlay.key())).unwrap();
    let overlay = first_of(&app, id, EffectKind::GradientOverlay);
    let child = ask_for_editor(&mut app, id, overlay);
    set_in_editor(&mut app, child, "smoothness", json!(50));
    ok(&mut app, child);
    let ctx = app.ctx().clone();
    take(&mut app, &ctx);
    assert!(app.ui.status_error, "the status line says why Smoothness is not taken");
    app.ui.status_error = false;
    edit(&mut app, id, |d| d.set_param(overlay, "opacity", StyleValue::Number(50.0)));
    ok(&mut app, id);
    assert!(!app.ui.status_error, "{}", app.ui.status);
    let Effect::GradientOverlay { common, gradient, interpolation, .. } = overlay_effect(&app) else { panic!("an overlay") };
    assert!((common.opacity - 0.5).abs() < 1e-6, "the other edit applies");
    assert_eq!(gradient.stops, stops, "the gradient keeps every stop");
    assert!(interpolation.is_none());
}

/// Opens the Gradient Overlay preset popup if it is not already open.
fn open_popup(h: &mut H) {
    if h.query_all_by_label("Gradient options").next().is_none() {
        let at = arrow(gradient_field(h));
        click_at(h, at);
    }
}

/// Opens the Gradient Overlay preset popup's gear menu ("Gradient options") and clicks `label`.
fn choose_gear(h: &mut H, label: &str) {
    use egui_kittest::kittest::NodeT as _;
    open_popup(h);
    h.get_by_label("Gradient options").click();
    h.run_steps(4);
    h.query_all_by_label(label)
        .find(|node| matches!(node.accesskit_node().role(), Role::MenuItem | Role::MenuItemRadio | Role::MenuItemCheckBox))
        .unwrap_or_else(|| panic!("the gear menu has no row labelled {label:?}"))
        .click();
    h.run_steps(4);
}

/// The open Rename Gradient child dialog of the Layer Style dialog.
fn rename_child(app: &PhotocraftApp) -> DialogId {
    match &app.layer_style_child {
        Some((_, Child::RenameGradient { id, .. })) => *id,
        _ => panic!("the Rename Gradient dialog is open"),
    }
}

/// #25642: Rename Gradient… in the popup's gear menu opens the Rename Gradient child dialog, renames the selected
/// preset through `gradient.presets.edit`, updates the popup immediately, and keeps Layer Style open.
#[test]
fn rename_gradient_in_the_gear_menu_renames_the_selected_preset_and_updates_the_popup() {
    use super::gradient_field::RenameGradientDialog;

    let mut app = app_with_layer(32);
    library(&mut app);
    let id = open(&mut app, Some(EffectKind::GradientOverlay.key())).unwrap();
    let mut h = harness(app);
    open_popup(&mut h);
    h.query_all_by_label("Mint").next().expect("the Mint row").click();
    h.run_steps(4);

    // Opening Rename Gradient… pre-fills the preset's current name; Cancel changes nothing.
    choose_gear(&mut h, "Rename Gradient…");
    let child = rename_child(h.state());
    let fields = h.state().framework.dialogs.get_by_id::<RenameGradientDialog>(child).and_then(|d| d.json_fields()).expect("rename dialog fields");
    assert_eq!(fields["name"], json!("Mint"));
    cancel(h.state_mut(), child);
    h.run_steps(4);
    assert!(h.state().layer_style_child.is_none(), "Cancel closes the rename dialog");
    assert_eq!(h.state().session.presets().gradients[1].items[0].name, "Mint", "Cancel leaves the preset unchanged");
    assert!(h.state().framework.dialogs.get_by_id::<HostedLayerStyle>(id).is_some(), "Layer Style stays open");

    // Empty/whitespace names cannot be confirmed; a valid name renames the preset and updates the popup.
    choose_gear(&mut h, "Rename Gradient…");
    let child = rename_child(h.state());
    let ctx = h.state().ctx().clone();
    {
        let dialog = h.state_mut().framework.dialogs.get_mut_by_id::<RenameGradientDialog>(child).expect("rename dialog");
        dialog.set_json_field(&ctx, "name", json!("   ")).unwrap();
        assert!(dialog.confirm(&ctx).is_none(), "whitespace-only name is refused");
        dialog.set_json_field(&ctx, "name", json!("Spearmint")).unwrap();
    }
    ok(h.state_mut(), child);
    h.run_steps(4);
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
    assert!(h.state().layer_style_child.is_none(), "OK closes the rename dialog");
    assert_eq!(h.state().session.presets().gradients[1].items[0].name, "Spearmint", "OK renames the preset in the library");
    assert!(h.state().framework.dialogs.get_by_id::<HostedLayerStyle>(id).is_some(), "Layer Style stays open");
    open_popup(&mut h);
    assert!(h.query_all_by_label("Spearmint").next().is_some(), "the popup shows the renamed preset");
    assert!(h.query_all_by_label("Mint").next().is_none(), "the old name is gone from the popup");

    // Renaming to an existing preset's name reports an error and keeps the preset unchanged.
    choose_gear(&mut h, "Rename Gradient…");
    let child = rename_child(h.state());
    {
        let dialog = h.state_mut().framework.dialogs.get_mut_by_id::<RenameGradientDialog>(child).expect("rename dialog");
        dialog.set_json_field(&ctx, "name", json!("Black, White")).unwrap();
    }
    ok(h.state_mut(), child);
    h.run_steps(4);
    assert!(h.state().ui.status_error, "duplicate rename reports an error");
    assert_eq!(h.state().session.presets().gradients[1].items[0].name, "Spearmint", "duplicate rename leaves the preset unchanged");

    // The factory gradient is not a library preset and cannot be renamed.
    h.state_mut().ui.status_error = false;
    preset_action(h.state_mut(), GradientAction::Rename(GradientKey::preset(0, 0)));
    assert!(h.state().ui.status_error, "factory gradient cannot be renamed");
    assert!(h.state().layer_style_child.is_none(), "no rename dialog opens for a non-preset");
}

/// #25642: when two groups contain presets with the same name (e.g. after Append Default Gradients), renaming the
/// preset in the second group renames only that group's preset and leaves the first group untouched.
#[test]
fn rename_gradient_in_second_group_leaves_first_group_untouched() {
    use super::gradient_field::RenameGradientDialog;

    let mut app = app_with_layer(32);
    app.session.presets_mut().gradients = vec![
        Group::new("Basics", vec![GradientPreset::new("Black, White", &["#000000", "#ffffff"])]),
        Group::new("Basics 1", vec![GradientPreset::new("Black, White", &["#000000", "#ffffff"])]),
    ];
    let _ = open(&mut app, Some(EffectKind::GradientOverlay.key())).unwrap();
    let mut h = harness(app);

    // Group 0 is the factory gradient, group 1 is "Basics", group 2 is "Basics 1".
    preset_action(h.state_mut(), GradientAction::Rename(GradientKey::preset(2, 0)));
    let child = rename_child(h.state());
    let ctx = h.state().ctx().clone();
    {
        let dialog = h.state_mut().framework.dialogs.get_mut_by_id::<RenameGradientDialog>(child).expect("rename dialog");
        dialog.set_json_field(&ctx, "name", json!("Second Copy")).unwrap();
    }
    ok(h.state_mut(), child);
    h.run_steps(4);
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
    assert_eq!(h.state().session.presets().gradients[0].items[0].name, "Black, White", "first group stays untouched");
    assert_eq!(h.state().session.presets().gradients[1].items[0].name, "Second Copy", "second group's preset is renamed");
}

/// #25642: Export Selected Gradients… in the popup's gear menu runs `gradient.presets.exportGrd` and writes the
/// selected preset to a `.grd` file chosen in the save dialog.
#[test]
fn export_selected_gradients_in_the_gear_menu_writes_a_grd_file() {
    use std::sync::{Arc, Mutex};

    use craft::host::{Picked, ScriptedFiles};

    type Writes = Arc<Mutex<Vec<(String, Vec<u8>)>>>;
    let files = Arc::new(ScriptedFiles::held());
    let writes: Writes = Arc::default();
    let sink = writes.clone();
    let services = crate::Services {
        files: Some(files.clone()),
        write: Some(Box::new(move |path: &str, bytes: &[u8]| {
            sink.lock().map_err(|e| e.to_string())?.push((path.to_string(), bytes.to_vec()));
            Ok(())
        })),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    library(&mut app);
    let original = app.session.presets().gradients[1].items[0].clone();
    let id = open(&mut app, Some(EffectKind::GradientOverlay.key())).unwrap();
    let mut h = harness(app);
    open_popup(&mut h);
    h.query_all_by_label("Mint").next().expect("the Mint row").click();
    h.run_steps(4);

    // Cancel in the save dialog writes nothing and does not report an error.
    choose_gear(&mut h, "Export Selected Gradients…");
    let request = files.requests().pop().expect("a save dialog was asked");
    assert_eq!(request.file_name.as_deref(), Some("Mint.grd"), "suggested filename uses the preset name");
    assert_eq!(request.suggested_extension.as_deref(), Some("grd"));
    files.answer(Picked::Cancelled).expect("cancel save dialog");
    h.state_mut().poll_file_dialog();
    h.run_steps(3);
    assert!(writes.lock().unwrap().is_empty(), "Cancel writes nothing");
    assert!(!h.state().ui.status_error, "Cancel is not an error: {}", h.state().ui.status);

    // Answering with a path writes a valid .grd holding the selected preset alone.
    choose_gear(&mut h, "Export Selected Gradients…");
    let path = std::env::temp_dir().join("photocraft-layer-style-mint-export.grd");
    files.answer(Picked::Paths(vec![path])).expect("the save dialog is open");
    h.state_mut().poll_file_dialog();
    h.run_steps(3);
    let written = writes.lock().unwrap().clone();
    assert_eq!(written.len(), 1, "one .grd file is written");
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
    assert!(h.state().framework.dialogs.get_by_id::<HostedLayerStyle>(id).is_some(), "Layer Style stays open");

    let mut reader = photocraft_engine::Session::new();
    let data = photocraft_engine::paint::tile::b64_encode(&written[0].1);
    let reply = reader.execute("gradient.presets.importGrd", json!({"data": data, "group": "Exported"})).expect("valid .grd file");
    assert_eq!(reply["count"], json!(1), "one gradient exported");
    let imported = reader.presets().gradients.iter().find(|g| g.name == "Exported").expect("Exported group");
    let items = imported.all_items();
    assert_eq!(items.len(), 1);
    assert!(items[0].name.starts_with("Mint"), "{}", items[0].name);
    assert_eq!((&items[0].stops, &items[0].opacity), (&original.stops, &original.opacity), "exported stops match Mint");

    // The factory gradient is not a library preset and cannot be exported.
    preset_action(h.state_mut(), GradientAction::Export(GradientKey::preset(0, 0)));
    assert!(h.state().ui.status_error, "factory gradient cannot be exported");
}

/// #25642: when two groups contain same-named presets with different stops (e.g. after Append Default Gradients),
/// exporting the second group's preset writes that group's stops and folder, not the first group's.
#[test]
fn export_gradient_in_second_group_exports_that_groups_stops() {
    use std::sync::{Arc, Mutex};

    use craft::host::{Picked, ScriptedFiles};

    type Writes = Arc<Mutex<Vec<(String, Vec<u8>)>>>;
    let files = Arc::new(ScriptedFiles::held());
    let writes: Writes = Arc::default();
    let sink = writes.clone();
    let services = crate::Services {
        files: Some(files.clone()),
        write: Some(Box::new(move |path: &str, bytes: &[u8]| {
            sink.lock().map_err(|e| e.to_string())?.push((path.to_string(), bytes.to_vec()));
            Ok(())
        })),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    let first_preset = GradientPreset::new("Shared", &["#000000", "#ffffff"]);
    let second_preset = GradientPreset::new("Shared", &["#ff0000", "#0000ff"]);
    app.session.presets_mut().gradients = vec![Group::new("Basics", vec![first_preset]), Group::new("Basics 1", vec![second_preset.clone()])];
    let _ = open(&mut app, Some(EffectKind::GradientOverlay.key())).unwrap();
    let mut h = harness(app);

    // Group 0 is the factory gradient, group 1 is "Basics", group 2 is "Basics 1".
    preset_action(h.state_mut(), GradientAction::Export(GradientKey::preset(2, 0)));
    let path = std::env::temp_dir().join("photocraft-layer-style-second-group-export.grd");
    files.answer(Picked::Paths(vec![path])).expect("the save dialog is open");
    h.state_mut().poll_file_dialog();
    h.run_steps(3);
    let written = writes.lock().unwrap().clone();
    assert_eq!(written.len(), 1, "one .grd file is written");
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);

    let mut reader = photocraft_engine::Session::new();
    let data = photocraft_engine::paint::tile::b64_encode(&written[0].1);
    let reply = reader.execute("gradient.presets.importGrd", json!({"data": data, "group": "Exported"})).expect("valid .grd file");
    assert_eq!(reply["count"], json!(1), "one gradient exported");
    let imported = reader.presets().gradients.iter().find(|g| g.name == "Exported").expect("Exported group");
    assert_eq!(imported.subgroups.len(), 1, "exported preset preserves its source group folder");
    assert_eq!(imported.subgroups[0].name, "Basics 1", "exported folder is the second group");
    assert_eq!(imported.subgroups[0].items.len(), 1);
    let item = &imported.subgroups[0].items[0];
    assert_eq!(item.name, "Shared");
    assert_eq!((&item.stops, &item.opacity), (&second_preset.stops, &second_preset.opacity), "exported stops match the second group's preset");
}

/// #25642: the five display modes in the popup's gear menu (Text Only, Small Thumbnail, Large Thumbnail, Small List,
/// Large List) check their radio item and change the popup's layout.
#[test]
fn the_five_display_modes_in_the_gear_menu_change_the_popups_layout() {
    use egui::accesskit::Toggled;
    use egui_kittest::kittest::NodeT as _;

    const VIEWS: [&str; 5] = ["Text Only", "Small Thumbnail", "Large Thumbnail", "Small List", "Large List"];

    let mut app = app_with_layer(32);
    library(&mut app);
    let _ = open(&mut app, Some(EffectKind::GradientOverlay.key())).unwrap();
    let mut h = harness(app);
    open_popup(&mut h);

    let mut shown = std::collections::BTreeMap::new();
    for view in VIEWS {
        choose_gear(&mut h, view);
        // Re-open the gear menu to check that only the chosen view is marked active.
        h.get_by_label("Gradient options").click();
        h.run_steps(4);
        let checked: Vec<&str> = VIEWS
            .iter()
            .copied()
            .filter(|label| {
                h.query_all_by_label(label)
                    .find(|node| matches!(node.accesskit_node().role(), Role::MenuItem | Role::MenuItemRadio | Role::MenuItemCheckBox))
                    .is_some_and(|node| node.accesskit_node().toggled() == Some(Toggled::True))
            })
            .collect();
        assert_eq!(checked, vec![view], "only {view} is checked");
        h.key_press(egui::Key::Escape);
        h.run_steps(3);

        let rect = h.query_all_by_label("Mint").next().expect("Mint is shown in the popup").rect();
        shown.insert(view, rect);
    }

    let (small, large) = (shown["Small Thumbnail"], shown["Large Thumbnail"]);
    assert!(large.width() > small.width() && large.height() > small.height(), "Large Thumbnail draws larger tiles: {small:?} vs {large:?}");
    for list in ["Text Only", "Small List", "Large List"] {
        assert!(shown[list].width() > large.width(), "{list} shows rows across the popup, wider than a tile: {:?} vs {large:?}", shown[list]);
    }
    let (small_list, large_list) = (shown["Small List"], shown["Large List"]);
    assert!(
        large_list.height() > small_list.height() || large_list.width() > small_list.width(),
        "Large List draws larger list rows than Small List: {large_list:?} vs {small_list:?}"
    );
    assert!(small_list.height() >= shown["Text Only"].height(), "Text Only has no room for a thumbnail: {small_list:?} vs {:?}", shown["Text Only"]);
}
