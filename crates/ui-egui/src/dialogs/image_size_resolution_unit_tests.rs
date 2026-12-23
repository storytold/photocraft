use craft::ui::dialog::{DialogId, StackDialog as _};
use craft::ui::patterns::form_dialogs::{HostedImageSize, Resample};
use craft::ui::runtime::env::UnitKind;
use photocraft_doc::Size;
use serde_json::{Value, json};

use crate::PhotocraftApp;

fn set(app: &mut PhotocraftApp, id: DialogId, field: &str, value: Value) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, field, value).unwrap_or_else(|e| panic!("{field}: {e}"));
}

fn resolution(app: &PhotocraftApp, id: DialogId) -> f64 {
    let dialog = app.framework.dialogs.get_by_id::<HostedImageSize>(id).expect("Image Size is open");
    dialog.json_fields().expect("Image Size has fields")["resolution"].as_f64().expect("a numeric resolution")
}

#[test]
fn image_size_resolution_units_preserve_untouched_ppi_and_apply_centimetres() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 144, "height": 72, "resolution": 72})).unwrap();

    let centimetres = UnitKind::PixelsPerCentimetre;
    let inches = UnitKind::PixelsPerInch;
    let id = super::sizing::open(&mut app, "image.imageSize").unwrap();
    assert_eq!(resolution(&app, id), 72.0);
    set(&mut app, id, "resolutionUnit", json!(centimetres));
    assert!((resolution(&app, id) - 28.346).abs() < 0.001);
    set(&mut app, id, "resolutionUnit", json!(inches));
    assert_eq!(resolution(&app, id), 72.0);
    set(&mut app, id, "resolutionUnit", json!(centimetres));
    super::testing::confirm(&mut app, id).unwrap();
    let doc = &app.session.active().unwrap().doc;
    assert_eq!((doc.size, doc.resolution_dpi), (Size::new(144, 72), 72.0));

    let id = super::sizing::open(&mut app, "image.imageSize").unwrap();
    set(&mut app, id, "unit", json!(UnitKind::Inches));
    set(&mut app, id, "resample", json!(Resample::NearestNeighbor));
    set(&mut app, id, "resolutionUnit", json!(centimetres));
    set(&mut app, id, "resolution", json!(10.0));
    super::testing::confirm(&mut app, id).unwrap();
    let doc = &app.session.active().unwrap().doc;
    assert!((doc.resolution_dpi - 25.4).abs() < 1e-4, "{}", doc.resolution_dpi);
    // Two by one inches at 25.4 ppi, rounded to whole pixels.
    assert_eq!(doc.size, Size::new(51, 25));
}
