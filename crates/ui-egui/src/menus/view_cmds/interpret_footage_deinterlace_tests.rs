//! #27144: Interpret Footage De-Interlace dialog controls, entries, order, defaults, greyed states,
//! and reopening with the layer's stored settings.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, ParamKind};
use photocraft_doc::video::{DeinterlaceField, DeinterlaceMethod, VideoDeinterlace};
use serde_json::{Value, json};

use super::params_for;
use crate::PhotocraftApp;

const INTERPRET: &str = "layer.videoLayers.interpretFootage";

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 24})).unwrap();
    app.run("layer.videoLayers.newBlankVideoLayer", json!({})).unwrap();
    app
}

fn open(app: &mut PhotocraftApp) -> DialogId {
    let ctx = app.ctx().clone();
    let reply = crate::menus::invoke(app, &ctx, INTERPRET, json!({})).unwrap();
    let want = reply["dialog"].as_str().expect("the reply names a dialog").to_owned();
    let id = app.framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|id| id.value().to_string() == want).expect("the dialog is open");
    ctx.run_ui(Default::default(), |ui| crate::dialogs::run(app, ui)).textures_delta.clear();
    id
}

fn shown_fields(app: &PhotocraftApp, id: DialogId) -> Value {
    app.framework.dialogs.open_dialogs().into_iter().find(|d| d.id == id).and_then(|d| d.fields).unwrap()
}

#[test]
fn deinterlace_rows_have_required_entries_order_defaults_and_greyed_states() {
    let mut app = app();
    let (params, mut fields) = params_for(&mut app, INTERPRET).expect("the dialog has rows");

    let deinterlace = params.iter().find(|p| p.key == "deinterlace").expect("De-Interlace checkbox");
    assert!(matches!(deinterlace.kind, ParamKind::Bool { default: false, .. }));

    let field = params.iter().find(|p| p.key == "field").expect("Use list");
    let ParamKind::Choice { options: field_opts, default: field_default, .. } = &field.kind else {
        panic!("Use must be a choice list");
    };
    let field_keys: Vec<&str> = field_opts.iter().map(|(k, _)| k.as_str()).collect();
    let field_labels: Vec<&str> = field_opts.iter().map(|(_, l)| l.as_str()).collect();
    assert_eq!(field_keys, vec!["upper", "lower"]);
    assert_eq!(field_labels, vec!["Upper Field", "Lower Field"]);
    assert_eq!(field_default.as_deref(), Some("upper"));

    let method = params.iter().find(|p| p.key == "method").expect("Method list");
    let ParamKind::Choice { options: method_opts, default: method_default, .. } = &method.kind else {
        panic!("Method must be a choice list");
    };
    let method_keys: Vec<&str> = method_opts.iter().map(|(k, _)| k.as_str()).collect();
    let method_labels: Vec<&str> = method_opts.iter().map(|(_, l)| l.as_str()).collect();
    assert_eq!(method_keys, vec!["duplication", "interpolation"]);
    assert_eq!(method_labels, vec!["Duplication", "Interpolation"]);
    assert_eq!(method_default.as_deref(), Some("interpolation"));

    // Off by default: both lists are greyed until the checkbox is on.
    let mut off = DialogFields::new();
    off.set("deinterlace", false);
    assert!(!field.enabled(&off), "Use is greyed while De-Interlace is off");
    assert!(!method.enabled(&off), "Method is greyed while De-Interlace is off");

    fields.set("deinterlace", true);
    assert!(field.enabled(&fields), "Use is enabled when De-Interlace is on");
    assert!(method.enabled(&fields), "Method is enabled when De-Interlace is on");
}

#[test]
fn dialog_ok_cancel_undo_and_reopen_reflect_stored_settings() {
    let mut app = app();
    let ctx = app.ctx().clone();
    let layer_setting = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        st.doc.layer(st.active_layer.unwrap()).unwrap().video.as_ref().unwrap().deinterlace
    };

    // Cancel changes nothing.
    let id = open(&mut app);
    assert_eq!(shown_fields(&app, id)["deinterlace"], json!(false));
    app.framework.dialogs.set_json_field(&ctx, id, "deinterlace", json!(true)).unwrap();
    app.framework.dialogs.set_json_field(&ctx, id, "field", json!("lower")).unwrap();
    app.framework.dialogs.set_json_field(&ctx, id, "method", json!("duplication")).unwrap();
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
    assert_eq!(layer_setting(&app), None);

    // OK stores field and method on the layer, and reopening shows them.
    let id = open(&mut app);
    app.framework.dialogs.set_json_field(&ctx, id, "deinterlace", json!(true)).unwrap();
    app.framework.dialogs.set_json_field(&ctx, id, "field", json!("lower")).unwrap();
    app.framework.dialogs.set_json_field(&ctx, id, "method", json!("duplication")).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert_eq!(layer_setting(&app), Some(VideoDeinterlace { field: DeinterlaceField::Lower, method: DeinterlaceMethod::Duplication }));

    let id = open(&mut app);
    let shown = shown_fields(&app, id);
    assert_eq!(shown["deinterlace"], json!(true));
    assert_eq!(shown["field"], json!("lower"));
    assert_eq!(shown["method"], json!("duplication"));
    // Unchecking and confirming stores neither field nor method.
    app.framework.dialogs.set_json_field(&ctx, id, "deinterlace", json!(false)).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert_eq!(layer_setting(&app), None);

    // Undo restores the previous stored setting in the dialog too.
    app.run("edit.undo", json!({})).unwrap();
    let id = open(&mut app);
    let shown = shown_fields(&app, id);
    assert_eq!(shown["deinterlace"], json!(true));
    assert_eq!(shown["field"], json!("lower"));
    assert_eq!(shown["method"], json!("duplication"));
    crate::dialogs::cancel(&mut app, &ctx, id).unwrap();
}
