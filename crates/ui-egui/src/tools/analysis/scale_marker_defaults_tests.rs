use super::*;
use crate::dialogs;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width":400, "height":300})).unwrap();
    app
}

fn fields(app: &PhotocraftApp) -> &DialogFields {
    app.framework.dialogs.get::<HostedParamDialog>().unwrap().fields()
}

fn set(app: &mut PhotocraftApp, id: DialogId, key: &str, value: Value) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, key, value).unwrap();
}

#[test]
fn remember_the_successful_marker_across_documents_but_reset_size_and_bound_length() {
    let mut app = app();
    let ctx = app.ctx().clone();
    let id = open(&mut app, Kind::ScaleMarker).unwrap();
    let f = fields(&app);
    assert_eq!(f.number("length"), Some(1.0));
    assert_eq!(f.text("fontSize"), Some("4"));
    assert_eq!(f.bool("displayText"), Some(true));
    assert_eq!(f.text("textPosition"), Some("bottom"));
    assert_eq!(f.text("color"), Some("black"));
    for (key, value) in [
        ("length", json!(50)),
        ("font", json!("Courier")),
        ("fontSize", json!("24")),
        ("textPosition", json!("top")),
        ("color", json!("white")),
        ("displayText", json!(false)),
    ] {
        set(&mut app, id, key, value);
    }
    dialogs::confirm(&mut app, &ctx, id).unwrap();
    for (width, pixel_length, logical_length, expected) in [(400, 50.0, 2.0, 8.0), (400, 50.0, 0.1, 8.0), (7, 0.28, 2.0, 25.0)] {
        app.run("file.new", json!({"width": width, "height": 300})).unwrap();
        app.run("image.analysis.setMeasurementScale", json!({"pixelLength": pixel_length, "logicalLength": logical_length, "units": "mm"})).unwrap();
        let id = open(&mut app, Kind::ScaleMarker).unwrap();
        let f = fields(&app);
        assert_eq!(f.number("length"), Some(expected));
        assert_eq!(f.text("font"), Some("Courier"));
        assert_eq!(f.text("fontSize"), Some("4"));
        assert_eq!(f.bool("displayText"), Some(false));
        assert_eq!(f.text("textPosition"), Some("top"));
        assert_eq!(f.text("color"), Some("white"));
        dialogs::cancel(&mut app, &ctx, id).unwrap();
    }
    app.run("file.new", json!({"width":400, "height":300})).unwrap();
    open(&mut app, Kind::ScaleMarker).unwrap();
    assert_eq!(fields(&app).number("length"), Some(50.0));
}

#[test]
fn only_successful_placement_remembers_even_when_a_question_intervenes() {
    let mut app = app();
    let ctx = app.ctx().clone();
    for length in [7, 19, 23] {
        let id = open(&mut app, Kind::ScaleMarker).unwrap();
        if length != 7 {
            assert_eq!(fields(&app).number("length"), Some(7.0));
        }
        set(&mut app, id, "length", json!(length));
        dialogs::confirm(&mut app, &ctx, id).unwrap();
        if length != 7 {
            let question = dialogs::alerts::prompt_tagged::<ExistingScaleMarker>(&app).unwrap();
            if length == 19 {
                dialogs::cancel(&mut app, &ctx, question).unwrap();
            } else {
                set(&mut app, question, "choice", json!("alternate"));
                dialogs::confirm(&mut app, &ctx, question).unwrap();
            }
        }
    }
    app.run("file.new", json!({"width":400, "height":4})).unwrap();
    let id = open(&mut app, Kind::ScaleMarker).unwrap();
    assert_eq!(fields(&app).number("length"), Some(23.0));
    set(&mut app, id, "length", json!(11));
    dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert!(app.ui.status_error);
    open(&mut app, Kind::ScaleMarker).unwrap();
    assert_eq!(fields(&app).number("length"), Some(23.0));
}
