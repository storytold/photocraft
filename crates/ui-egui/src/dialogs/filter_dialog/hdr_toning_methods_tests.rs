//! #14725: the HDR Toning dialog's Method menu lists Exposure and Gamma, Highlight Compression,
//! Equalize Histogram and Local Adaptation (the default) in that order; Exposure and Gamma shows
//! only Exposure and Gamma, and the other two show only a note that they have no options.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{HostedParamDialog, ParamKind};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::control::{ControlRequest, Reply, handle};

const CMD: &str = "image.adjustments.hdrToning";
const NOTE: &str = "There are no options for this HDR Toning method";

type H = Harness<'static, Box<PhotocraftApp>>;

fn open() -> (H, DialogId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    let id = super::open(&mut app, CMD).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    (h, id)
}

fn field(h: &H, id: DialogId, key: &str) -> Value {
    let fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog").fields().clone();
    serde_json::to_value(&fields).unwrap().get(key).cloned().unwrap_or(Value::Null)
}

/// Chooses `method` as an agent would.
fn choose(h: &mut H, id: DialogId, method: &str) {
    let ctx = h.ctx.clone();
    let (request, _reply) = ControlRequest::new("ui.dialog.set", json!({"dialog": id, "field": "method", "value": method}));
    let Reply::Done(reply) = handle(h.state_mut(), &ctx, &request) else { panic!("ui.dialog.set answers at once") };
    assert_eq!(reply["ok"], true, "{reply}");
    h.run_steps(4);
}

/// The labels of the number fields the dialog shows.
fn fields_shown(h: &H) -> Vec<String> {
    h.query_all_by_role(Role::SpinButton).filter_map(|n| n.accesskit_node().label()).map(|l| l.trim_end_matches(':').to_string()).collect()
}

fn note_shown(h: &H) -> bool {
    h.query_by_label(NOTE).is_some()
}

#[test]
fn the_method_menu_lists_the_four_methods_in_the_reference_order() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    let spec = photocraft_engine::commands::find(CMD).unwrap();
    let rows = super::params(&mut app, CMD, spec.params);
    assert_eq!(rows.first().map(|p| p.key.as_str()), Some("method"), "Method is the first row");
    let row = rows.into_iter().find(|p| p.key == "method").expect("a Method row");
    let ParamKind::Choice { options, .. } = row.kind else { panic!("Method is a menu") };
    let shown: Vec<(String, String)> = options.into_iter().map(|(id, label)| (id, label.as_str().to_string())).collect();
    let want = [
        ("exposureGamma", "Exposure and Gamma"),
        ("highlightCompression", "Highlight Compression"),
        ("equalizeHistogram", "Equalize Histogram"),
        ("localAdaptation", "Local Adaptation"),
    ];
    assert_eq!(shown, want.map(|(id, label)| (id.to_string(), label.to_string())).to_vec());
}

#[test]
fn local_adaptation_is_chosen_and_shows_every_control() {
    let (h, id) = open();
    assert_eq!(field(&h, id, "method"), json!("localAdaptation"));
    let shown = fields_shown(&h);
    for label in ["Radius", "Strength", "Gamma", "Exposure", "Detail", "Shadow", "Highlight", "Vibrance", "Saturation"] {
        assert!(shown.iter().any(|s| s == label), "{label} in {shown:?}");
    }
    assert!(!note_shown(&h));
}

#[test]
fn exposure_and_gamma_shows_only_exposure_and_gamma() {
    let (mut h, id) = open();
    choose(&mut h, id, "exposureGamma");
    let mut shown = fields_shown(&h);
    shown.sort();
    assert_eq!(shown, ["Exposure", "Gamma"]);
    assert!(!note_shown(&h));
}

#[test]
fn highlight_compression_and_equalize_histogram_show_only_the_note() {
    let (mut h, id) = open();
    for method in ["highlightCompression", "equalizeHistogram"] {
        choose(&mut h, id, method);
        assert_eq!(fields_shown(&h), Vec::<String>::new(), "{method}");
        assert!(note_shown(&h), "{method} shows the note");
    }
    // Back to Local Adaptation: the controls return, the note goes.
    choose(&mut h, id, "localAdaptation");
    assert!(fields_shown(&h).iter().any(|s| s == "Radius"));
    assert!(!note_shown(&h));
}
