//! #26906: Layer › New Fill Layer › Gradient… and the Layers panel button's Gradient… open the Gradient Fill dialog in
//! front of creating the layer. The canvas and the Layers panel follow the dialog while it is open; OK leaves one
//! "New Gradient Fill Layer" state, Cancel and Escape leave the document as it was, and nothing is remembered.

use craft::layers::ui::filter::LayerFilter;
use craft::layers::ui::panel::{LayersEvent, LayersFooterAction};
use craft::layers::ui::tree::{LayerKind, LayerPart, LayerTree};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{BlendMode, Fill, LayerContent};

use super::*;
use crate::panels::layers_tree::PhotoLayers;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The foreground colour of the issue's measurement, 10,200,30.
const GREEN: [f32; 4] = [10.0 / 255.0, 200.0 / 255.0, 30.0 / 255.0, 1.0];

/// A document with a filled pixel layer "Red" above the Background, active, and the measured foreground colour.
fn app_with_red() -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30, "depth": 8})).unwrap();
    let red = app.run("layer.new.layer", json!({"name": "Red"})).unwrap()["layer"].as_u64().unwrap();
    app.run("select.all", json!({})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.session.tools.foreground = GREEN;
    (app, LayerId(red))
}

/// The open Gradient Fill dialog's id.
fn dialog_of(app: &PhotocraftApp) -> Option<DialogId> {
    app.framework.dialogs.open_dialogs().iter().find(|d| d.key.as_deref() == Some(KEY)).map(|d| d.id)
}

/// Layer › New Fill Layer › Gradient…, as the menu runs it.
fn open_create(app: &mut PhotocraftApp) -> DialogId {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, COMMAND, json!({})).unwrap();
    dialog_of(app).expect("the Gradient Fill dialog is open")
}

fn fields(app: &PhotocraftApp) -> Value {
    app.framework.dialogs.get::<GradientFillDialog>().and_then(|d| d.json_fields()).expect("the dialog's fields")
}

/// Sets a field as `ui.dialog.set` does and lets the app follow, as a frame does.
fn set(app: &mut PhotocraftApp, field: &str, value: Value) -> Result<(), String> {
    let ctx = app.ctx().clone();
    let id = dialog_of(app).expect("the dialog is open");
    let r = app.framework.dialogs.set_json_field(&ctx, id, field, value);
    crate::dialogs::take_results(app, &ctx);
    r
}

fn confirm(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    let id = dialog_of(app).expect("the dialog is open");
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

fn steps(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().history.entries().to_vec()
}

/// The Layers panel's model of the active document.
fn panel(app: &PhotocraftApp) -> PhotoLayers {
    PhotoLayers::new(app, app.session.active().unwrap(), &LayerFilter::default(), false, None)
}

/// The top-level rows the panel lists, bottom to top.
fn rows(tree: &PhotoLayers) -> Vec<LayerId> {
    tree.doc().layers.iter().map(|l| l.id).collect()
}

/// The gradient fill of `layer` in `doc`.
fn gradient_of(doc: &Document, layer: LayerId) -> Fill {
    match &doc.layer(layer).expect("the layer").content {
        LayerContent::Fill(fill @ Fill::Gradient { .. }) => fill.clone(),
        other => panic!("a gradient fill, not {other:?}"),
    }
}

/// The fill of the one gradient fill layer of `doc`.
fn only_gradient(doc: &Document) -> Fill {
    let mut fills = doc.layers.iter().filter_map(|l| match &l.content {
        LayerContent::Fill(fill @ Fill::Gradient { .. }) => Some(fill.clone()),
        _ => None,
    });
    let fill = fills.next().expect("a gradient fill layer");
    assert!(fills.next().is_none(), "one gradient fill layer");
    fill
}

/// The active layer's gradient fill.
fn active_gradient(app: &PhotocraftApp) -> Fill {
    let st = app.session.active().unwrap();
    gradient_of(&st.doc, st.active_layer.unwrap())
}

/// The dialog host drawn as a frame draws it, with the app following each pass.
fn harness(app: Box<PhotocraftApp>) -> H {
    let mut h = Harness::builder().with_size(egui::vec2(1200.0, 900.0)).with_context(app.ctx().clone()).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            app.framework.dialogs.run(ui);
            let ctx = ui.ctx().clone();
            crate::dialogs::take_results(app, &ctx);
        },
        app,
    );
    h.run_steps(4);
    h
}

/// Clicks the one node of `role` whose name is `label`.
fn click(h: &mut H, role: Role, label: &str) {
    let node = h.query_all_by_role(role).find(|n| n.accesskit_node().label().as_deref() == Some(label));
    node.unwrap_or_else(|| panic!("a {role:?} named {label:?}")).click();
    h.run_steps(4);
}

#[test]
fn the_menu_command_opens_the_dialog_with_the_measured_defaults_and_makes_no_layer() {
    let (mut app, _) = app_with_red();
    let before = steps(&app);
    open_create(&mut app);
    assert_eq!(steps(&app), before, "opening the dialog adds no history state");
    let f = fields(&app);
    let shown = (f["style"].as_str(), f["angle"].as_f64(), f["scale"].as_f64(), f["method"].as_str());
    assert_eq!(shown, (Some("linear"), Some(90.0), Some(100.0), Some("smooth")));
    assert_eq!((f["reverse"].as_bool(), f["dither"].as_bool(), f["align"].as_bool()), (Some(false), Some(false), Some(true)));
    // The foreground colour at both ends, opaque to transparent; not the Gradient tool's gradient.
    let colors: Vec<Vec<f64>> = f["stops"].as_array().unwrap().iter().map(|s| s[1].as_array().unwrap().iter().map(|c| c.as_f64().unwrap()).collect()).collect();
    assert_eq!(colors.len(), 2);
    for color in &colors {
        for (got, want) in color.iter().zip(GREEN) {
            assert!((got - f64::from(want)).abs() < 1e-6, "both stops are the foreground colour: {colors:?}");
        }
    }
    assert_eq!(f["transparency"], json!([[0.0, 100.0], [1.0, 0.0]]));
}

#[test]
fn the_command_with_parameters_runs_directly() {
    let (mut app, red) = app_with_red();
    let before = steps(&app).len();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, COMMAND, json!({"angle": 30})).unwrap();
    assert!(dialog_of(&app).is_none(), "explicit parameters open no dialog");
    assert_eq!(steps(&app).len(), before + 1);
    assert_ne!(app.session.active().unwrap().active_layer, Some(red), "the new layer is active");
    let (mut plain, _) = app_with_red();
    plain.run(COMMAND, json!({})).unwrap();
    let angle = |fill: Fill| match fill {
        Fill::Gradient { angle, .. } => angle,
        _ => panic!("the active layer is a gradient fill"),
    };
    assert_ne!(angle(active_gradient(&app)), angle(active_gradient(&plain)), "the given angle reaches the layer");
}

#[test]
fn the_layers_panel_button_opens_the_dialog_too() {
    let (mut app, red) = app_with_red();
    let before = steps(&app);
    let ctx = app.ctx().clone();
    crate::panels::layers_events::apply_layers_events(&mut app, &ctx, vec![LayersEvent::Footer(LayersFooterAction::Adjustment(COMMAND.into()))]);
    assert!(dialog_of(&app).is_some(), "Gradient… of the panel button opens the dialog");
    assert_eq!((steps(&app), app.session.active().unwrap().active_layer), (before, Some(red)), "and makes no layer yet");
}

#[test]
fn the_layers_panel_lists_the_new_layer_and_the_canvas_follows_every_change() {
    let (mut app, red) = app_with_red();
    let doc = app.session.active().unwrap().doc.clone();
    let (before, history) = (rows(&panel(&app)), steps(&app));
    open_create(&mut app);

    let tree = panel(&app);
    let listed_rows = rows(&tree);
    let new = *listed_rows.iter().find(|id| !before.contains(id)).expect("the new layer is listed");
    assert_eq!(listed_rows.len(), before.len() + 1, "one row more while the dialog is open");
    let at = |id: LayerId| listed_rows.iter().position(|l| *l == id).unwrap();
    assert_eq!(at(new), at(red) + 1, "the new layer sits directly above the active layer");
    let info = tree.info(&new);
    assert!(info.name.starts_with("Gradient Fill"), "the row is named as the command names it: {:?}", info.name);
    assert_eq!(info.kind, LayerKind::Fill);
    assert!(info.masks.iter().any(|m| m.part == LayerPart::LayerMask), "the row shows the new layer's mask thumbnail");
    let selection = tree.selection();
    assert_eq!((selection.active, selection.layers), (Some(new), vec![new]), "the new layer is the one selected and active");

    // The canvas shows the document with the layer, and every change of the dialog reaches it.
    let (first, _) = display_doc(&mut app, 0).expect("the canvas previews the new layer");
    let opening = only_gradient(&first);
    for (field, value) in
        [("style", json!("radial")), ("angle", json!(30.0)), ("scale", json!(50.0)), ("reverse", json!(true)), ("preset", json!(preset_name(&app)))]
    {
        let (shown_before, key_before) = display_doc(&mut app, 0).unwrap();
        let version_before = crate::panels::region_versions::canvas(&app);
        set(&mut app, field, value).unwrap();
        let (shown, key) = display_doc(&mut app, 0).unwrap_or_else(|| panic!("the canvas previews after {field} changed"));
        assert_ne!(only_gradient(&shown), only_gradient(&shown_before), "{field} reaches the previewed fill");
        assert_ne!(key, key_before, "{field} gives the canvas new pixels to draw");
        assert_ne!(crate::panels::region_versions::canvas(&app), version_before, "{field} runs the canvas again");
        let listed = listed(&app).unwrap_or_else(|| panic!("the layer stays listed after {field} changed"));
        assert_eq!(gradient_of(listed.doc, listed.layer), only_gradient(&shown), "the panel lists the layer the canvas shows");
    }
    assert_ne!(listed(&app).map(|l| gradient_of(l.doc, l.layer)), Some(opening), "the listed layer is no longer the opening one");

    let st = app.session.active().unwrap();
    assert!(Arc::ptr_eq(&doc, &st.doc), "the preview does not edit the document");
    assert_eq!((st.active_layer, steps(&app)), (Some(red), history), "nor the active layer or the history");
}

/// A gradient of the presets whose stops are not the dialog's opening ones.
fn preset_name(app: &PhotocraftApp) -> String {
    let dialog = app.framework.dialogs.get::<GradientFillDialog>().unwrap();
    let preset = dialog.groups.iter().flat_map(|g| &g.items).find(|item| item.stops != dialog.current.stops);
    preset.expect("a preset other than the opening gradient").name.clone()
}

#[test]
fn cancel_leaves_layers_selection_and_history_as_before() {
    let (mut app, red) = app_with_red();
    app.run("select.all", json!({})).unwrap();
    let doc = app.session.active().unwrap().doc.clone();
    let (before, history) = (rows(&panel(&app)), steps(&app));
    let dialog = open_create(&mut app);
    set(&mut app, "style", json!("diamond")).unwrap();
    assert_ne!(rows(&panel(&app)), before, "the dialog lists its layer");
    let ctx = app.ctx().clone();
    crate::dialogs::cancel(&mut app, &ctx, dialog).unwrap();
    assert_eq!(rows(&panel(&app)), before, "Cancel removes the listed layer");
    let st = app.session.active().unwrap();
    assert!(Arc::ptr_eq(&doc, &st.doc) && st.active_layer == Some(red), "the document, its selection and its active layer are as before");
    assert_eq!(steps(&app), history, "Cancel adds no history state");
    assert!(listed(&app).is_none() && display_doc(&mut app, 0).is_none(), "the preview ends with the dialog");
}

#[test]
fn ok_on_the_untouched_dialog_makes_the_layer_the_command_makes_in_one_state() {
    let (mut app, red) = app_with_red();
    let before = steps(&app).len();
    open_create(&mut app);
    let l = listed(&app).unwrap();
    let shown = l.doc.layer(l.layer).unwrap().clone();
    confirm(&mut app);
    let history = steps(&app);
    assert_eq!(history.len(), before + 1, "OK is one history state");
    assert_eq!(history.last().map(String::as_str), Some("New Gradient Fill Layer"));
    let st = app.session.active().unwrap();
    let made = st.doc.layer(st.active_layer.unwrap()).unwrap();
    let place = |id: LayerId| st.doc.layers.iter().position(|l| l.id == id).unwrap();
    assert_eq!(place(made.id), place(red) + 1, "the layer is directly above the previously active one, and active");
    assert_eq!((made.blend, made.opacity, made.mask.is_some()), (BlendMode::Normal, 1.0, true), "Normal, 100 %, with a mask");
    assert_eq!((&made.name, &made.content), (&shown.name, &shown.content), "OK makes the layer that was previewed");
    assert!(listed(&app).is_none(), "the listing ends with the dialog");

    // The same document through the command without parameters, as before this dialog existed.
    let (mut direct, _) = app_with_red();
    direct.run(COMMAND, json!({})).unwrap();
    assert_eq!(made.content, LayerContent::Fill(active_gradient(&direct)), "an untouched OK makes the command's default layer");
}

#[test]
fn ok_commits_the_changed_values_and_the_next_opening_shows_the_defaults_again() {
    let (mut app, _) = app_with_red();
    open_create(&mut app);
    let opening = fields(&app);
    let preset = preset_name(&app);
    for (field, value) in [
        ("preset", json!(preset)),
        ("style", json!("radial")),
        ("angle", json!(30.0)),
        ("scale", json!(50.0)),
        ("reverse", json!(true)),
        ("dither", json!(true)),
        ("align", json!(false)),
        ("method", json!("perceptual")),
    ] {
        set(&mut app, field, value).unwrap();
    }
    let chosen = fields(&app);
    assert_ne!(chosen["stops"], opening["stops"], "the preset replaced the gradient");
    confirm(&mut app);

    // The same values given to the command by hand.
    let (mut direct, _) = app_with_red();
    let by_hand = json!({
        "stops": chosen["stops"], "transparency": chosen["transparency"], "midpoints": chosen["midpoints"],
        "style": "radial", "angle": 30, "scale": 50, "reverse": true, "dither": true, "align": false, "method": "perceptual",
        // The Smoothness the dialog and its Gradient Editor show.
        "smoothness": chosen["smoothness"],
    });
    assert_eq!(chosen["smoothness"].as_f64(), Some(100.0));
    direct.run(COMMAND, by_hand).unwrap();
    let made = active_gradient(&app);
    assert_eq!(made, active_gradient(&direct), "OK commits every value of the dialog");
    let Fill::Gradient { style, reverse, dither, align, scale, .. } = &made else { panic!("the new layer is a gradient fill") };
    assert_eq!((*style, *reverse, *dither, *align), (photocraft_doc::GradientStyle::Radial, true, true, false));
    assert!(*scale < 1.0, "a scale under 100 % shrinks the fill");

    // The new layer's mask is the target now, which shows the mask's colours: the measured foreground colour again.
    app.session.tools.foreground = GREEN;
    open_create(&mut app);
    assert_eq!(fields(&app), opening, "nothing is remembered: the next opening shows the defaults");
}

#[test]
fn automation_fields_are_checked_as_the_controls_check_them() {
    let (mut app, _) = app_with_red();
    open_create(&mut app);
    let opening = fields(&app);
    for (field, value) in [
        ("angle", json!(400.0)),
        ("scale", json!(0.0)),
        ("scale", json!(1001.0)),
        ("style", json!("spiral")),
        ("method", json!("fast")),
        ("preset", json!("no such gradient")),
        ("stops", json!([[0.0, "#ff0000"]])),
        ("reverse", json!("yes")),
        ("colour", json!("#ff0000")),
    ] {
        assert!(set(&mut app, field, value.clone()).is_err(), "{field} = {value} is refused");
    }
    assert_eq!(fields(&app), opening, "a refused value changes nothing");
    set(&mut app, "angle", json!(-360.0)).unwrap();
    set(&mut app, "scale", json!(1000.0)).unwrap();
    set(&mut app, "stops", json!([[0.0, "#ff0000"], [1.0, [0.0, 0.0, 1.0]]])).unwrap();
    set(&mut app, "transparency", json!([[0.0, 50.0], [1.0, 100.0]])).unwrap();
    set(&mut app, "midpoints", json!([0.25])).unwrap();
    set(&mut app, "smoothness", json!(40.0)).unwrap();
    for (field, value) in [("transparency", json!([[0.0, 50.0]])), ("midpoints", json!([0.25, 0.5])), ("smoothness", json!(101.0))] {
        assert!(set(&mut app, field, value.clone()).is_err(), "{field} = {value} is refused");
    }
    let f = fields(&app);
    assert_eq!((&f["transparency"], &f["midpoints"], &f["smoothness"]), (&json!([[0.0, 50.0], [1.0, 100.0]]), &json!([0.25]), &json!(40.0)));
    assert_eq!((f["angle"].as_f64(), f["scale"].as_f64()), (Some(-360.0), Some(1000.0)), "the ends of the ranges are taken");
    assert_eq!(f["stops"], json!([[0.0, [1.0, 0.0, 0.0, 1.0]], [1.0, [0.0, 0.0, 1.0, 1.0]]]));
}

#[test]
fn a_click_on_the_preview_opens_the_gradient_editor_over_the_dialog() {
    let (mut app, _) = app_with_red();
    open_create(&mut app);
    let opening = fields(&app);
    let mut h = harness(app);
    click(&mut h, Role::Button, "Gradient");
    let editor = h.state().gradient_fill.session.as_ref().and_then(|s| s.editor.as_ref()).map(|(id, _)| *id).expect("the Gradient Editor opens");
    assert!(dialog_of(h.state()).is_some(), "over the Gradient Fill dialog, which stays open");

    // The dialog and its preview follow the editor while it is open; its Cancel puts the gradient back.
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, editor, "stops", json!([[0.0, "#ff0000"], [1.0, "#0000ff"]])).unwrap();
    h.run_steps(2);
    let edited = fields(h.state());
    assert_ne!(edited["stops"], opening["stops"], "the dialog shows the editor's gradient");
    let shown = listed(h.state()).map(|l| gradient_of(l.doc, l.layer)).expect("the preview follows the editor");
    crate::dialogs::cancel(h.state_mut(), &ctx, editor).unwrap();
    h.run_steps(2);
    assert_eq!(fields(h.state()), opening, "the editor's Cancel puts the gradient back");
    assert_ne!(listed(h.state()).map(|l| gradient_of(l.doc, l.layer)), Some(shown), "and the preview with it");

    // Its OK keeps the gradient, in the dialog that is still open.
    click(&mut h, Role::Button, "Gradient");
    let editor = h.state().gradient_fill.session.as_ref().and_then(|s| s.editor.as_ref()).map(|(id, _)| *id).expect("the Gradient Editor opens again");
    h.state_mut().framework.dialogs.set_json_field(&ctx, editor, "stops", json!([[0.0, "#ff0000"], [1.0, "#0000ff"]])).unwrap();
    crate::dialogs::confirm(h.state_mut(), &ctx, editor).unwrap();
    h.run_steps(2);
    assert_eq!(fields(h.state())["stops"], edited["stops"], "the editor's OK keeps its gradient");
    assert!(dialog_of(h.state()).is_some() && h.state().gradient_fill.session.as_ref().is_some_and(|s| s.editor.is_none()));
}

#[test]
fn a_click_in_the_preset_picker_applies_the_preset_and_leaves_the_dialog_and_the_picker_open() {
    let (mut app, _) = app_with_red();
    open_create(&mut app);
    let opening = fields(&app);
    let preset = preset_name(&app);
    let history = steps(&app);
    let mut h = harness(app);
    click(&mut h, Role::Button, "Gradient presets");
    assert!(h.state().framework.dialogs.get::<GradientFillDialog>().unwrap().picker_open(), "the arrow opens the preset picker");
    let cell = h.query_all_by_label(&preset).next().unwrap_or_else(|| panic!("the picker shows {preset:?}"));
    cell.click();
    h.run_steps(4);
    let dialog = h.state().framework.dialogs.get::<GradientFillDialog>().expect("the dialog stays open after a pick");
    assert!(dialog.picker_open(), "the picker stays open after a pick");
    assert_ne!(fields(h.state())["stops"], opening["stops"], "the click applied the preset at once");
    assert!(listed(h.state()).is_some(), "and the preview shows it");

    // Escape closes the picker only.
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    let dialog = h.state().framework.dialogs.get::<GradientFillDialog>().expect("Escape in the picker leaves the dialog open");
    assert!(!dialog.picker_open(), "Escape closes the picker");
    assert_eq!(steps(h.state()), history, "no layer is made yet");
}

#[test]
fn enter_is_ok_and_escape_is_cancel() {
    let (mut app, _) = app_with_red();
    let history = steps(&app);
    open_create(&mut app);
    let mut h = harness(app);
    h.key_press(egui::Key::Escape);
    h.run_steps(4);
    assert!(dialog_of(h.state()).is_none(), "Escape closes the dialog");
    assert_eq!(steps(h.state()), history, "and makes no layer");

    open_create(h.state_mut());
    h.run_steps(4);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert!(dialog_of(h.state()).is_none(), "Enter closes the dialog");
    let after = steps(h.state());
    assert_eq!((after.len(), after.last().map(String::as_str)), (history.len() + 1, Some("New Gradient Fill Layer")), "as OK does");
}

#[test]
fn every_control_has_its_role_and_its_label_as_its_name() {
    let (mut app, _) = app_with_red();
    open_create(&mut app);
    let h = harness(app);
    let named = |role: Role, label: &str| h.query_all_by_role(role).any(|n| n.accesskit_node().label().as_deref() == Some(label));
    for (role, label) in [
        (Role::Button, "Gradient"),
        (Role::Button, "Gradient presets"),
        (Role::ComboBox, "Style"),
        (Role::Slider, "Angle"),
        (Role::SpinButton, "Angle"),
        (Role::SpinButton, "Scale"),
        (Role::CheckBox, "Reverse"),
        (Role::CheckBox, "Dither"),
        (Role::CheckBox, "Align with layer"),
        (Role::ComboBox, "Method"),
        (Role::Button, "OK"),
        (Role::Button, "Cancel"),
    ] {
        assert!(named(role, label), "a {role:?} named {label:?}");
    }
}

#[test]
fn enter_in_the_preset_picker_closes_the_picker_only() {
    let (mut app, _) = app_with_red();
    open_create(&mut app);
    let preset = preset_name(&app);
    let history = steps(&app);
    let mut h = harness(app);
    click(&mut h, Role::Button, "Gradient presets");
    h.query_all_by_label(&preset).next().unwrap_or_else(|| panic!("the picker shows {preset:?}")).click();
    h.run_steps(4);
    let picked = fields(h.state());
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    let dialog = h.state().framework.dialogs.get::<GradientFillDialog>().expect("Enter in the picker leaves the dialog open");
    assert!(!dialog.picker_open(), "Enter closes the picker");
    assert_eq!((fields(h.state()), steps(h.state())), (picked, history), "the picked gradient stays and no layer is made yet");
}

#[test]
fn a_changed_smoothness_or_method_commits_both_as_the_dialog_shows_them() {
    // Each alone would start the command's interpolation from Classic at 0 %.
    for (field, value, by_hand) in [
        ("method", json!("linear"), json!({"method": "linear", "smoothness": 100})),
        ("smoothness", json!(50.0), json!({"method": "smooth", "smoothness": 50})),
    ] {
        let (mut app, _) = app_with_red();
        open_create(&mut app);
        set(&mut app, field, value).unwrap();
        confirm(&mut app);
        let (mut direct, _) = app_with_red();
        direct.run(COMMAND, by_hand).unwrap();
        assert_eq!(active_gradient(&app), active_gradient(&direct), "{field}: the layer has the method and Smoothness the dialog showed");
    }
}

#[test]
fn ok_after_the_active_layer_changed_makes_no_layer_and_says_why() {
    let (mut app, red) = app_with_red();
    open_create(&mut app);
    let background = app.session.active().unwrap().doc.layers.first().map(|l| l.id).filter(|id| *id != red).expect("a layer below");
    app.run("layer.select", json!({"layer": background.0})).unwrap();
    let history = steps(&app);
    confirm(&mut app);
    assert_eq!(steps(&app), history, "the layer is not inserted above another layer than the one previewed");
    assert!(app.ui.status_error && !app.ui.status.is_empty(), "the status line says why");
    assert!(dialog_of(&app).is_none() && listed(&app).is_none());
}
