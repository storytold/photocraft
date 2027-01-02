//! #26737: the fields of Image › Adjustments › Vibrance show plain signed numbers: no unit, and a "+" before a
//! positive value.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::{PhotocraftApp, adjust_dialog, dialogs};

type H = Harness<'static, Box<PhotocraftApp>>;

/// The dialog's rows, in the order they are shown.
const ROWS: [&str; 4] = ["Temperature", "Tint", "Vibrance", "Saturation"];

/// The Vibrance dialog, opened on these parameters. Building the app and running the dialog host for five passes
/// takes about 0.2 s.
fn open(params: Value) -> H {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 24, "height": 24, "background": "#904535"})).unwrap();
    let mut app = PhotocraftApp::new(session, Default::default());
    app.use_en_us_number_region_in_raw_ui();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(920.0, 720.0)).build_ui_state(|ui, app| dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    adjust_dialog::open_with_params(h.state_mut(), "image.adjustments.vibrance", &params).expect("the Vibrance dialog opens");
    h.run_steps(5);
    h
}

/// The text the number field of `row` shows.
fn shown(h: &H, row: &str) -> String {
    h.get_by_role_and_label(Role::SpinButton, row).accesskit_node().value().unwrap_or_default()
}

#[test]
fn the_fields_show_signed_numbers_without_a_unit() {
    let h = open(json!({"temperature": 25.0, "tint": -13.0, "vibrance": 12.0, "saturation": 0.0}));
    assert_eq!(ROWS.map(|row| shown(&h, row)), ["+25", "-13", "+12", "0"]);
}
