//! #25946: Preferences › Interface › Standard Screen Mode's colour list has Select Custom Color… under a separator. It opens the Color
//! Picker at the remembered custom colour; OK sets Custom with the picked colour and Cancel changes nothing. The
//! separate custom colour row is gone, and the remembered colour starts at #6090c0.
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const PICKER: &str = "Color Picker (Standard Screen Mode Canvas Color)";
const ENTRIES: [&str; 7] = ["Default", "Black", "Dark Gray", "Medium Gray", "Light Gray", "Custom", "Select Custom Color…"];

/// Preferences open on the Interface page, after `values` were saved.
fn harness(values: Value) -> H {
    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 1000.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.background_jobs = false;
        app.run("prefs.set", json!({"values": {"interface.language": "en"}})).unwrap();
        if values.as_object().is_some_and(|v| !v.is_empty()) {
            app.run("prefs.set", json!({"values": values})).unwrap();
        }
        crate::prefs_ui::open_preferences(&mut app, "interface");
        app
    });
    h.run_steps(5);
    h
}

/// The open window's draft of the Interface page.
fn draft(h: &H) -> Value {
    h.state().framework.dialogs.open_dialogs().into_iter().find(|dialog| dialog.key.as_deref() == Some("preferences")).unwrap().fields.unwrap()["values"]["interface"].clone()
}

/// Opens the Standard Screen Mode colour dropdown and returns its entries' labels, top to bottom.
fn open_dropdown(h: &mut H) -> Vec<String> {
    h.get_by_role_and_label(Role::ComboBox, "Standard Screen Mode color").scroll_to_me();
    h.run_steps(4);
    h.get_by_role_and_label(Role::ComboBox, "Standard Screen Mode color").click();
    h.run_steps(4);
    let mut options: Vec<_> = h.query_all_by_role(Role::ListBoxOption).map(|n| (n.rect().top(), n.accesskit_node().label().unwrap_or_default())).collect();
    options.sort_by(|a, b| a.0.total_cmp(&b.0));
    options.into_iter().map(|(_, label)| label).collect()
}

fn choose(h: &mut H, label: &str) {
    let labels = open_dropdown(h);
    assert!(labels.iter().any(|l| l == label), "{label} is listed: {labels:?}");
    h.query_all_by_role(Role::ListBoxOption).find(|n| n.accesskit_node().label().as_deref() == Some(label)).unwrap().click();
    h.run_steps(4);
}

/// The Color Picker Select Custom Color… opened.
fn picker(h: &H) -> craft::ui::dialog::DialogId {
    h.get_by_role_and_label(Role::Dialog, PICKER);
    h.state().framework.dialogs.open_dialogs().last().unwrap().id
}

#[test]
fn the_dropdown_lists_select_custom_color_last_and_the_separate_custom_row_is_gone() {
    let mut h = harness(json!({}));
    let labels = open_dropdown(&mut h);
    assert_eq!(labels, ENTRIES, "the entries, in the measured order");
    let selects = h.query_all_by_role(Role::ComboBox).filter(|n| n.accesskit_node().label().is_some_and(|l| l == "Standard Screen Mode color")).count();
    let names: Vec<_> = h.query_all_by_role(Role::ComboBox).filter_map(|n| n.accesskit_node().label()).collect();
    assert_eq!(selects, 1, "one colour control for the Standard slot: {names:?}");
    assert!(
        h.query_all_by_label_contains("Canvas Custom Color").next().is_none() && h.query_all_by_label_contains("Canvas custom color").next().is_none(),
        "no separate custom colour row"
    );
}

#[test]
fn select_custom_color_opens_the_picker_at_the_default_and_ok_sets_custom_with_the_picked_colour() {
    let mut h = harness(json!({"interface.canvasColor": "black"}));
    choose(&mut h, "Select Custom Color…");
    let id = picker(&h);
    assert_eq!(crate::color_picker_ui::testing::current(h.state(), id).unwrap().color.to_hex(), "#6090c0", "opens at the remembered colour");
    let ctx = h.ctx.clone();
    crate::color_picker_ui::testing::set_color(h.state_mut(), id, "#2a5d3c");
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    let values = draft(&h);
    assert_eq!(values["canvasColor"], "custom", "OK chooses Custom");
    assert_eq!(values["canvasCustomColor"], "#2a5d3c", "with the picked colour");
    crate::prefs_ui::apply_window(h.state_mut()).unwrap();
    let saved = &h.state().session.prefs().interface;
    assert_eq!((serde_json::to_value(saved.canvas_color).unwrap(), saved.canvas_custom_color.as_str()), (json!("custom"), "#2a5d3c"));
}

#[test]
fn cancel_in_the_picker_changes_nothing() {
    let mut h = harness(json!({"interface.canvasColor": "lightGray", "interface.canvasCustomColor": "#7b3f8e"}));
    let before = draft(&h);
    choose(&mut h, "Select Custom Color…");
    let id = picker(&h);
    assert_eq!(crate::color_picker_ui::testing::current(h.state(), id).unwrap().color.to_hex(), "#7b3f8e", "opens at the saved custom colour");
    let ctx = h.ctx.clone();
    crate::color_picker_ui::testing::set_color(h.state_mut(), id, "#2a5d3c");
    crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(4);
    assert_eq!(draft(&h), before, "the draft is unchanged");
}

#[test]
fn custom_applies_the_remembered_colour_without_opening_the_picker() {
    let mut h = harness(json!({"interface.canvasCustomColor": "#7b3f8e"}));
    let dialogs = h.state().framework.dialogs.open_dialogs().len();
    choose(&mut h, "Custom");
    assert_eq!(h.state().framework.dialogs.open_dialogs().len(), dialogs, "no picker opens");
    assert_eq!(draft(&h)["canvasColor"], "custom");
    assert_eq!(draft(&h)["canvasCustomColor"], "#7b3f8e", "the remembered colour stays");
}

#[test]
fn the_remembered_colour_defaults_to_6090c0_and_saved_values_still_load_and_set() {
    let defaults = photocraft_engine::prefs::Interface::default();
    assert_eq!(defaults.canvas_custom_color, "#6090c0");
    let mut session = photocraft_engine::Session::new();
    session.execute("prefs.set", json!({"values": {"interface.canvasCustomColor": "#7b3f8e"}})).unwrap();
    assert_eq!(session.prefs().interface.canvas_custom_color, "#7b3f8e", "prefs.set still writes it");
    let mut stored = serde_json::to_value(&defaults).unwrap();
    stored["canvasCustomColor"] = json!("#7b3f8e");
    let loaded: photocraft_engine::prefs::Interface = serde_json::from_value(stored).unwrap();
    assert_eq!(loaded.canvas_custom_color, "#7b3f8e", "a saved colour is kept");
}
