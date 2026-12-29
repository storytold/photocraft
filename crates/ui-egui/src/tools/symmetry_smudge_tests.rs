//! #35006: Smudge tool options bar symmetry menu, canvas guides, and Transform Symmetry eligibility.

use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_paint::symmetry::SymmetryMode;
use serde_json::json;

use super::{can_transform, in_box, preset, shown_guides};
use crate::PhotocraftApp;
use crate::state::Tool;

const BUTTON: &str = "Set painting symmetry options";

fn smudge_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 100, "height": 80})).unwrap();
    app.ui.tool = Tool::Smudge;
    app.sync_views();
    app
}

#[test]
fn smudge_options_bar_exposes_symmetry_menu_and_places_vertical_symmetry() {
    let app = smudge_app();
    crate::theme::install_fonts(app.ctx());
    crate::theme::apply(app.ctx(), &crate::theme::AppTheme::pro());
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1800.0, 600.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            crate::panels::options_bar(app, ui);
        },
        app,
    );
    h.run_steps(4);
    h.get_by_label(BUTTON).click();
    h.run_steps(4);
    h.get_by_label("Vertical").click();
    h.run_steps(4);
    assert_eq!(preset(h.state()).map(|p| p.mode), Some(SymmetryMode::Vertical), "Smudge options bar sets vertical symmetry");
    assert!(in_box(h.state()), "choosing a symmetry type from the Smudge bar opens Transform Symmetry");
}

#[test]
fn smudge_shows_guides_allows_transform_and_respects_hide_symmetry() {
    let mut app = smudge_app();
    app.run("paint.setSymmetry", json!({"mode": "vertical"})).unwrap();
    assert!(can_transform(&app), "Smudge allows Transform Symmetry");
    assert!(shown_guides(&app).is_some(), "Smudge shows painting symmetry guides on the canvas");

    app.run("paint.symmetryHide", json!({})).unwrap();
    assert!(shown_guides(&app).is_none(), "Hide Symmetry hides the canvas guides for Smudge");
    assert!(app.session.active().unwrap().symmetry.is_some(), "Hide Symmetry keeps the symmetry active");

    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "ui.symmetryTransform", json!({})).unwrap();
    assert!(in_box(&app), "ui.symmetryTransform opens the transform box while Smudge is active");
}
