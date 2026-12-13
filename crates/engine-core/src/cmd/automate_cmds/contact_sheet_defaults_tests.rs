//! #13685: default flattening changes; the physical page and explicit layered mode do not.

use super::tests::{images, tmp};
use serde_json::{Value, json};

#[test]
fn flatten_defaults_on_but_explicit_false_keeps_the_image_layers() {
    let dir = tmp("contact-default-flatten");
    images(&dir, 2, 20, 12);
    for (value, flattened) in [(None, true), (Some(json!(true)), true), (Some(json!(false)), false), (Some(Value::Null), false), (Some(json!("false")), false)]
    {
        let mut params = json!({"input": dir, "units": "pixels", "width": 200, "height": 200, "caption": false});
        if let Some(value) = value {
            params["flatten"] = value;
        }
        let mut session = crate::session();
        session.execute("file.automate.contactSheetII", params.clone()).unwrap();
        let doc = &session.active().unwrap().doc;
        if flattened {
            assert_eq!(doc.layers.len(), 1, "{params}");
            assert!(doc.background().is_none(), "the flattened sheet is a normal layer");
        } else {
            let names: Vec<_> = doc.layers.iter().map(|layer| layer.name.as_str()).collect();
            assert_eq!(names, ["Background", "img0", "img1"]);
        }
    }
}

#[test]
fn centimetre_dialog_defaults_and_legacy_omitted_dimensions_make_the_same_sheet() {
    let dir = tmp("contact-default-size");
    images(&dir, 1, 20, 12);
    for extra in [json!({}), json!({"units": "cm", "width": 20.32, "height": 25.4, "resolution": 300})] {
        let mut params = json!({"input": dir});
        params.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let mut session = crate::session();
        session.execute("file.automate.contactSheetII", params).unwrap();
        let doc = &session.active().unwrap().doc;
        assert_eq!((doc.size.width, doc.size.height, doc.resolution_dpi), (2400, 3000, 300.0));
        assert_eq!(doc.layers.len(), 1);
        assert!(doc.background().is_none());
    }
}
