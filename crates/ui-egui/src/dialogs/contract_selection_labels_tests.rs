//! #26974: Select > Modify > Contract opens a dialog titled "Contract Selection" with "Contract By" and "Apply effect at canvas
//! bounds". It used to be titled "Contract", with names made from the parameter keys.

use egui::accesskit::Role;
use egui::{Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::{command_params, dialog_title, params};
use crate::PhotocraftApp;
use crate::new_layer_ui::testing::{fields, top};

const CONTRACT: &str = "select.modify.contract";

type H = Harness<'static, Box<PhotocraftApp>>;

/// The whole app with a rectangular selection and the Contract dialog open.
fn dialog() -> H {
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
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, CONTRACT, json!({})).unwrap();
    h.run_steps(4);
    h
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

/// The title and the row labels of `command`'s dialog, in the language in use.
fn texts(command: &str) -> (String, Vec<(String, String)>) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let spec = photocraft_engine::commands::find(command).unwrap();
    let rows = params(&mut app, command, spec.params).iter().map(|p| (p.key.clone(), p.label.as_str().to_owned())).collect();
    (dialog_title(command, spec.label).as_str().to_owned(), rows)
}

fn pair(key: &str, label: &str) -> (String, String) {
    (key.to_owned(), label.to_owned())
}

#[test]
fn the_contract_dialog_names_itself_and_its_fields() {
    let h = dialog();
    assert!(h.query_all_by_label("Contract Selection").next().is_some(), "the window shows the title");
    assert_eq!(names(&h, Role::SpinButton), ["Contract By"]);
    assert_eq!(names(&h, Role::CheckBox), ["Apply effect at canvas bounds"]);
}

#[test]
fn the_contract_dialog_s_texts_are_translated() {
    let catalog =
        "\tContract Selection\tContracter la sélection\n\tContract By\tContracter de\n\tApply effect at canvas bounds\tAppliquer l'effet aux limites\n";
    let (title, rows) = crate::i18n::with_language(crate::i18n::fixture_lang("fr", catalog), || texts(CONTRACT));
    assert_eq!(title, "Contracter la sélection");
    assert_eq!(rows, [pair("radius", "Contracter de"), pair("applyAtCanvasBounds", "Appliquer l'effet aux limites")]);
}

/// Only the dialog's texts are new: the menu entry and the parameters scripts and recorded steps use stay.
#[test]
fn the_menu_entry_and_the_parameter_names_stay() {
    let h = dialog();
    let rows = crate::menus::menu_rows(h.state());
    let row = rows.iter().find(|r| r.command.id == CONTRACT).expect("the menu entry");
    assert_eq!((row.path.join(" > ").as_str(), row.label.as_str()), ("Select > Modify", "Contract…"));
    let sent = command_params(CONTRACT, fields(h.state(), top(h.state())));
    assert_eq!(sent, json!({"radius": 1.0, "applyAtCanvasBounds": false}));
}
