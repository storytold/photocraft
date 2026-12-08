//! #14016: Merge to HDR Pro. Shadow, Highlight and Vibrance only shape the Local Adaptation method
//! in a 16 or 8 bit result; the other methods and the 32 bit result ignore them, so the rows are
//! disabled there instead of taking values that do nothing.

use super::params_for;
use crate::PhotocraftApp;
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
        let rows: Vec<_> = params.iter().filter(|p| p.key == "gamma" && p.visible(fields)).collect();
        assert_eq!(rows.len(), 1, "one Gamma row is shown");
        match rows[0].kind {
            craft::ui::patterns::form_dialogs::ParamKind::Number { max, .. } => max.expect("Gamma has a top"),
            _ => panic!("Gamma is a number"),
        }
    };
    fields.set("method", "localAdaptation");
    let local = shown_max(&fields);
    for method in ["equalizeHistogram", "highlightCompression"] {
        fields.set("method", method);
        assert_eq!(shown_max(&fields), local, "{method}");
    }
    fields.set("method", "exposureGamma");
    let exposure = shown_max(&fields);
    assert!(exposure < local, "Exposure and Gamma tops out below Local Adaptation: {exposure} vs {local}");
}
