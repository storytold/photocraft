//! #32008: Select > Modify > Smooth opens a dialog titled "Smooth Selection" with "Sample Radius" and "Apply effect at
//! canvas bounds", as in the reference application. It used to be titled "Smooth", with names made from the parameter
//! keys. The menu entry, the parameters, the unit, the range and the remembered values stay.

use egui::accesskit::Role;
use egui::{Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::{command_params, dialog_title, params};
use crate::PhotocraftApp;
use crate::new_layer_ui::testing::{fields, set, top};

const SMOOTH: &str = "select.modify.smooth";

type H = Harness<'static, Box<PhotocraftApp>>;

/// The whole app with a rectangular selection.
fn app() -> H {
    let mut h = Harness::builder().with_size(vec2(1600.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.use_en_us_number_region();
        app.run("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
        app.run("select.rect", json!({"x": 16, "y": 16, "width": 32, "height": 32})).unwrap();
        app
    });
    h.run_steps(3);
    h
}

/// Opens the Smooth dialog from the menu.
fn open(h: &mut H) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, SMOOTH, json!({})).unwrap();
    h.run_steps(4);
}

/// The names of the `role` nodes inside the dialog's window, without a caption's colon.
fn names(h: &H, role: Role) -> Vec<String> {
    let ok = h.get_by_role_and_label(Role::Button, "OK").rect();
    let window: Rect = h.ctx.layer_id_at(ok.center()).and_then(|layer| h.ctx.memory(|m| m.area_rect(layer.id))).expect("the dialog's window");
    h.query_all_by_role(role)
        .filter(|n| window.contains(n.rect().center()))
        .map(|n| n.accesskit_node().label().unwrap_or_default().trim_end_matches(':').to_owned())
        .collect()
}

/// The title and the row labels of the Smooth dialog, in the language in use.
fn texts() -> (String, Vec<(String, String)>) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let spec = photocraft_engine::commands::find(SMOOTH).unwrap();
    let rows = params(&mut app, SMOOTH, spec.params).iter().map(|p| (p.key.clone(), p.label.as_str().to_owned())).collect();
    (dialog_title(SMOOTH, spec.label).as_str().to_owned(), rows)
}

fn pair(key: &str, label: &str) -> (String, String) {
    (key.to_owned(), label.to_owned())
}

#[test]
fn the_smooth_dialog_names_itself_and_its_fields() {
    let mut h = app();
    open(&mut h);
    assert!(h.query_all_by_label("Smooth Selection").next().is_some(), "the window shows the title");
    assert_eq!(names(&h, Role::SpinButton), ["Sample Radius"]);
    assert_eq!(names(&h, Role::CheckBox), ["Apply effect at canvas bounds"]);
}

#[test]
fn the_smooth_dialog_s_texts_are_translated() {
    let catalog = "\tSmooth Selection\tLissage de la sélection\n\tSample Radius\tRayon d'échantillonnage\n\tApply effect at canvas bounds\tAppliquer l'effet aux limites\n";
    let (title, rows) = crate::i18n::with_language(crate::i18n::fixture_lang("fr", catalog), texts);
    assert_eq!(title, "Lissage de la sélection");
    assert_eq!(rows, [pair("radius", "Rayon d'échantillonnage"), pair("applyAtCanvasBounds", "Appliquer l'effet aux limites")]);
}

/// Only the dialog's texts are new: the menu entry, the parameters scripts and recorded steps use, and the values the
/// dialog remembers after OK stay.
#[test]
fn the_menu_entry_parameters_and_remembered_values_stay() {
    let mut h = app();
    let rows = crate::menus::menu_rows(h.state());
    let row = rows.iter().find(|r| r.command.id == SMOOTH).expect("the menu entry");
    assert_eq!((row.path.join(" > ").as_str(), row.label.as_str()), ("Select > Modify", "Smooth…"));
    open(&mut h);
    let id = top(h.state());
    assert_eq!(command_params(SMOOTH, fields(h.state(), id)), json!({"radius": 1.0, "applyAtCanvasBounds": false}));
    set(h.state_mut(), id, "radius", json!(7)).unwrap();
    set(h.state_mut(), id, "applyAtCanvasBounds", json!(true)).unwrap();
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);
    open(&mut h);
    let id = top(h.state());
    assert_eq!(command_params(SMOOTH, fields(h.state(), id)), json!({"radius": 7.0, "applyAtCanvasBounds": true}), "remembered after OK");
}
