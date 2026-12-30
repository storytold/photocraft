//! #26942: Border calls the band's width "Width" while keeping the command key "radius".

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::{command_params, dialog_title, params};
use crate::PhotocraftApp;
use crate::new_layer_ui::testing::{fields, set, top};

const BORDER: &str = "select.modify.border";

fn open(h: &mut Harness<'static, Box<PhotocraftApp>>) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, BORDER, json!({})).unwrap();
    h.run_steps(4);
}

#[test]
fn border_names_the_width_and_remembers_it_as_radius() {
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
    let rows = crate::menus::menu_rows(h.state());
    let row = rows.iter().find(|r| r.command.id == BORDER).unwrap();
    assert_eq!(row.label.as_str(), "Border…");
    open(&mut h);
    assert!(h.query_all_by_label("Border Selection").next().is_some());
    let ok = h.get_by_role_and_label(Role::Button, "OK").rect();
    let window = h.ctx.layer_id_at(ok.center()).and_then(|layer| h.ctx.memory(|m| m.area_rect(layer.id))).unwrap();
    let field = h.query_all_by_role(Role::SpinButton).find(|n| window.contains(n.rect().center())).unwrap();
    assert_eq!(field.accesskit_node().label().unwrap().trim_end_matches(':'), "Width");

    let id = top(h.state());
    set(h.state_mut(), id, "radius", json!(7)).unwrap();
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);
    open(&mut h);
    assert_eq!(command_params(BORDER, fields(h.state(), top(h.state()))), json!({"radius": 7.0}));
}

#[test]
fn border_translates_the_title_and_width() {
    let catalog = "\tBorder Selection\tBordure de la sélection\n\tWidth\tLargeur\n";
    crate::i18n::with_language(crate::i18n::fixture_lang("fr", catalog), || {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let spec = photocraft_engine::commands::find(BORDER).unwrap();
        assert_eq!(dialog_title(BORDER, spec.label).as_str(), "Bordure de la sélection");
        let rows = params(&mut app, BORDER, spec.params);
        assert_eq!(rows[0].label.as_str(), "Largeur");
    });
}
