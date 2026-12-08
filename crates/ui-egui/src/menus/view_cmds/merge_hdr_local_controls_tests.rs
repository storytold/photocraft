//! #14016: Merge to HDR Pro. Shadow, Highlight and Vibrance only shape the Local Adaptation method
//! in a 16 or 8 bit result; the other methods and the 32 bit result ignore them, so the rows are
//! disabled there instead of taking values that do nothing.

use super::{params_for, rows_for_fields};
use crate::PhotocraftApp;
use craft::ui::patterns::form_dialogs::set_param_field;
use serde_json::json;

#[test]
fn local_adaptation_rows_take_input_only_where_the_engine_uses_them() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 12})).unwrap();
    let (params, mut fields) = params_for(&mut app, "file.automate.mergeToHdrPro").expect("the dialog has rows");
    let enabled = |fields: &craft::ui::patterns::form_dialogs::DialogFields, key: &str| params.iter().find(|p| p.key == key).unwrap().enabled(fields);
    for (mode, method, expect) in [
        ("16", "localAdaptation", true),
        ("8", "localAdaptation", true),
        ("16", "exposureGamma", false),
        ("16", "highlightCompression", false),
        ("16", "equalizeHistogram", false),
        ("32", "localAdaptation", false),
    ] {
        fields.set("mode", mode);
        fields.set("method", method);
        for key in ["shadow", "highlight", "vibrance"] {
            assert_eq!(enabled(&fields, key), expect, "{key} with {mode} bit {method}");
        }
    }
}

/// Gamma goes up to 9.99 in Local Adaptation but only to 9 in Exposure and Gamma, which clamps it there.
#[test]
fn gamma_stops_at_the_limit_of_the_method_that_is_chosen() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 12})).unwrap();
    let (params, mut fields) = params_for(&mut app, "file.automate.mergeToHdrPro").expect("the dialog has rows");
    let shown_max = |fields: &craft::ui::patterns::form_dialogs::DialogFields| {
        let rows = rows_for_fields("file.automate.mergeToHdrPro", &params, fields);
        let gamma: Vec<_> = rows.iter().filter(|p| p.key == "gamma" && p.visible(fields)).collect();
        assert_eq!(gamma.len(), 1, "one canonical Gamma row is shown");
        match gamma[0].kind {
            craft::ui::patterns::form_dialogs::ParamKind::Number { max, .. } => max.expect("Gamma has a top"),
            _ => panic!("Gamma is a number"),
        }
    };
    fields.set("method", "localAdaptation");
    let local = shown_max(&fields);
    for method in ["localAdaptation", "equalizeHistogram", "highlightCompression"] {
        fields.set("method", method);
        assert_eq!(shown_max(&fields), local, "{method}");
        let rows = rows_for_fields("file.automate.mergeToHdrPro", &params, &fields);
        set_param_field(&rows, &mut fields, "gamma", json!(9.5)).expect("Gamma up to 9.99 is editable");
        assert!(set_param_field(&rows, &mut fields, "gamma", json!(10.0)).is_err());
    }
    fields.set("method", "exposureGamma");
    let exposure = shown_max(&fields);
    assert!(exposure < local, "Exposure and Gamma tops out below Local Adaptation: {exposure} vs {local}");
    let rows = rows_for_fields("file.automate.mergeToHdrPro", &params, &fields);
    set_param_field(&rows, &mut fields, "gamma", json!(2.0)).expect("Gamma stays editable in Exposure and Gamma");
    set_param_field(&rows, &mut fields, "gamma", json!(9.0)).expect("Gamma reaches 9 in Exposure and Gamma");
    assert!(set_param_field(&rows, &mut fields, "gamma", json!(9.5)).is_err(), "Gamma above 9 is rejected in Exposure and Gamma");

    // Hosted dialog automation (`ui.dialog.set` / `set_json_field`) also keeps Gamma editable across methods.
    let ctx = app.ctx().clone();
    let reply = crate::menus::invoke(&mut app, &ctx, "file.automate.mergeToHdrPro", json!({})).unwrap();
    let want = reply["dialog"].as_str().unwrap();
    let dialog = app.framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|id| id.value().to_string() == want).unwrap();
    crate::dialogs::testing::show(&mut app);
    app.framework.dialogs.set_json_field(&ctx, dialog, "gamma", json!(9.5)).unwrap();
    app.framework.dialogs.set_json_field(&ctx, dialog, "method", json!("exposureGamma")).unwrap();
    app.framework.dialogs.set_json_field(&ctx, dialog, "gamma", json!(2.0)).unwrap();
    assert!(app.framework.dialogs.set_json_field(&ctx, dialog, "gamma", json!(9.5)).is_err());
}
