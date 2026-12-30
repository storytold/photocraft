//! #30837: View › Gamut Warning is greyed and unchecked on Grayscale and Bitmap documents, and flags nothing there.

use photocraft_engine::color_cmds::ColorExt as _;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::control::{ControlRequest, Reply};

const ID: &str = "view.gamutWarning";

/// An RGB document with pure blue, which no CMYK proof prints.
fn blue_document() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 32, "height": 32, "background": "white"})).unwrap();
    app.run("edit.fill", json!({"color": "#0000ff"})).unwrap();
    app
}

/// Whether the menu item is enabled and checked, as `ui.menu.list` reports it.
fn menu_state(app: &mut PhotocraftApp) -> (bool, bool) {
    let ctx = app.ctx().clone();
    let (req, _rx) = ControlRequest::new("ui.menu.list", json!({}));
    let Reply::Done(listed) = crate::control::handle(app, &ctx, &req) else { panic!("ui.menu.list: expected an immediate reply") };
    let item = listed["result"].as_array().unwrap().iter().find(|it| it["id"] == ID).expect("Gamut Warning is in the menus").clone();
    (item["enabled"] == Value::Bool(true), item["checked"] == Value::Bool(true))
}

/// The canvas table's signature and how many of its entries are flagged.
fn canvas_table(app: &PhotocraftApp) -> (u64, usize) {
    let (doc, color) = (&app.session.active().unwrap().doc, app.session.color());
    let table = color.canvas_lut(doc, 17).unwrap().unwrap_or_default();
    (color.display_signature(doc), table.as_chunks::<4>().0.iter().filter(|px| px[3] == 255).count())
}

#[test]
fn grayscale_and_bitmap_have_no_gamut_warning() {
    let mut app = blue_document();
    app.run(ID, json!({"on": true})).unwrap();
    let rgb = canvas_table(&app);
    assert!(rgb.1 > 0, "RGB is flagged");
    for mode in ["image.mode.grayscale", "image.mode.bitmap"] {
        app.run(mode, json!({})).unwrap();
        assert_eq!(menu_state(&mut app), (false, false), "{mode}: greyed and unchecked, though the warning was on before");
        let table = canvas_table(&app);
        assert_eq!(table.1, 0, "{mode}: nothing is flagged");
        assert_ne!(table.0, rgb.0, "{mode}: the canvas does not keep the RGB table");
        let refused = app.session.execute(ID, json!({"on": true})).unwrap_err().to_string();
        // The status line puts "Gamut Warning is not available: " before it.
        assert!(refused.contains("not available in ") && !refused.contains("Gamut Warning is"), "{mode}: {refused}");
    }
}

#[test]
fn the_other_modes_keep_the_gamut_warning() {
    for mode in ["rgb", "lab", "cmyk", "indexedColor"] {
        let mut app = blue_document();
        if mode != "rgb" {
            app.run(&format!("image.mode.{mode}"), json!({})).unwrap();
        }
        assert_eq!(menu_state(&mut app), (true, false), "{mode}");
        app.run(ID, json!({"on": true})).unwrap();
        assert_eq!(menu_state(&mut app), (true, true), "{mode}");
        // This CMYK document proofs its own inks, so nothing is out of gamut (#30836).
        assert_eq!(canvas_table(&app).1 > 0, mode != "cmyk", "{mode}: what is flagged");
    }
}
