//! #31600: Picture Frame fields follow what the selected design actually draws.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_algo::render2::FRAME_STYLES;
use photocraft_engine::render_cmds::PICTURE_FRAME;
use serde_json::{Value, json};

use super::filter_dialog;
use crate::PhotocraftApp;

fn open() -> (Box<PhotocraftApp>, DialogId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 144, "height": 112})).unwrap();
    let id = filter_dialog::open(&mut app, PICTURE_FRAME).unwrap();
    (app, id)
}

fn set(app: &mut PhotocraftApp, id: DialogId, key: &str, value: Value) -> Result<(), String> {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, key, value)
}

fn render(values: Value) -> Vec<[f32; 4]> {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 144, "height": 112})).unwrap();
    session.execute(PICTURE_FRAME, values).unwrap();
    photocraft_compose::flatten(&session.active().unwrap().doc).px.clone()
}

#[test]
fn every_design_enables_the_fields_that_change_its_pixels() {
    let (mut app, id) = open();
    let spec = photocraft_engine::commands::find(PICTURE_FRAME).unwrap().params;
    let rows = filter_dialog::params(&mut app, PICTURE_FRAME, spec);
    let edits = [
        ("margin", json!(15)),
        ("arrangement", json!(90)),
        ("lines", json!(4)),
        ("thickness", json!(95)),
        ("vineColor", json!("#f01050")),
        ("flowerColor", json!("#f01050")),
        ("leafColor", json!("#f01050")),
        ("seed", json!(123)),
    ];
    for design in FRAME_STYLES {
        set(&mut app, id, "frame", json!(design)).unwrap();
        let fields = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields();
        // The spacing between Rope strands only shows the thickness with several lines.
        let base = json!({"frame": design, "lines": 2});
        let pixels = render(base.clone());
        for (key, edit) in &edits {
            let mut changed = base.clone();
            changed[*key] = edit.clone();
            let row = rows.iter().find(|row| row.key == *key).unwrap();
            assert_eq!(row.enabled(fields), render(changed) != pixels, "{design}, {key}");
        }
    }
}

#[test]
fn switching_designs_keeps_the_disabled_value_and_refuses_edits() {
    let (mut app, id) = open();
    set(&mut app, id, "frame", json!("waves")).unwrap();
    set(&mut app, id, "lines", json!(4)).unwrap();
    set(&mut app, id, "frame", json!("dots")).unwrap();
    assert!(set(&mut app, id, "lines", json!(2)).is_err());
    set(&mut app, id, "frame", json!("waves")).unwrap();
    let fields = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields();
    assert_eq!(filter_dialog::command_params(PICTURE_FRAME, fields)["lines"].as_f64(), Some(4.0));
}

#[test]
fn the_drawn_lines_control_follows_the_design() {
    let (app, id) = open();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1100.0, 1200.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    for (design, disabled) in [("dots", true), ("waves", false)] {
        set(h.state_mut(), id, "frame", json!(design)).unwrap();
        h.run_steps(3);
        let field = h
            .query_all_by_role(egui::accesskit::Role::SpinButton)
            .find(|n| n.accesskit_node().label().as_deref().is_some_and(|s| s.trim_end_matches(':') == "Lines"))
            .expect("Lines field");
        assert_eq!(field.accesskit_node().is_disabled(), disabled, "{design}");
    }
}
