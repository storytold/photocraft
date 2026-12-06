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
