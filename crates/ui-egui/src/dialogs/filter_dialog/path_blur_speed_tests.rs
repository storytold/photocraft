//! #31516: Path Blur's dialog shows Speed in percent, an older record keeps its pixels, and a reduced preview draws the
//! streak in proportion.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{FieldValue, HostedParamDialog};
use serde_json::{Map, Value, json};

use super::rows::PATH_BLUR;
use crate::PhotocraftApp;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app
}

/// What OK in the dialog sends.
fn sent(app: &mut PhotocraftApp, id: DialogId) -> Value {
    super::command_params(PATH_BLUR, app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id).unwrap().fields())
}

fn object(value: Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap()
}

#[test]
fn the_row_is_a_whole_percentage() {
    let mut app = app();
    let spec = photocraft_engine::commands::find(PATH_BLUR).unwrap();
    let rows = super::params(&mut app, PATH_BLUR, spec.params);
    let speed: Vec<_> = rows.iter().filter(|p| p.key.starts_with("speed")).collect();
    assert_eq!(speed.len(), 1, "one Speed row");
    assert_eq!(speed[0].unit, Some(super::UnitKind::Percent));

    let id = super::open(&mut app, PATH_BLUR).unwrap();
    let values = sent(&mut app, id);
    assert_eq!((values["speedPercent"].as_f64(), values.get("speed")), (Some(50.0), None));
}

#[test]
fn an_older_record_opens_with_its_speed_in_pixels() {
    let recorded = json!({"speed": 120.5, "taper": 10, "startX": 0.2, "startY": 0.5, "endX": 0.8, "endY": 0.5});
    let opened: [fn(&mut PhotocraftApp, &Value) -> DialogId; 2] = [
        |app, recorded| super::open_smart_edit(app, PATH_BLUR, &object(recorded.clone()), Value::Null).unwrap(),
        |app, recorded| crate::panels::actions::runner::open_recorded_editor(app, PATH_BLUR, recorded).unwrap(),
    ];
    for open in opened {
        let mut app = app();
        let id = open(&mut app, &recorded);
        let values = sent(&mut app, id);
        assert_eq!((values["speed"].as_f64(), values.get("speedPercent")), (Some(120.5), None));
        // The speed is still there to edit.
        app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id).unwrap().set_field("speed", FieldValue::Number(80.0));
        assert_eq!(sent(&mut app, id)["speed"].as_f64(), Some(80.0));
    }
    // A step recorded without a speed plays with 50 px, so its editor holds that.
    let mut app = app();
    let id = crate::panels::actions::runner::open_recorded_editor(&mut app, PATH_BLUR, &json!({})).unwrap();
    let values = sent(&mut app, id);
    assert_eq!((values["speed"].as_f64(), values.get("speedPercent")), (Some(50.0), None));

    let mut app = self::app();
    let newer = super::open_smart_edit(&mut app, PATH_BLUR, &object(json!({"speedPercent": 200})), Value::Null).unwrap();
    let values = sent(&mut app, newer);
    assert_eq!((values["speedPercent"].as_f64(), values.get("speed")), (Some(200.0), None));
}

#[test]
fn a_reduced_preview_shortens_every_streak() {
    let points = json!([[0.2, 0.5], [0.8, 0.5]]);
    let lengths = |mut params: Value, k: u32| -> Vec<f32> {
        super::scale_preview_params(PATH_BLUR, &mut params, k);
        match photocraft_engine::filters::params_for(PATH_BLUR, &params) {
            Some(photocraft_algo::FilterParams::PathBlur { paths, .. }) => paths.iter().map(|path| path.speed).collect(),
            other => panic!("{other:?}"),
        }
    };
    for params in [
        json!({"speedPercent": 200}),
        json!({"speed": 80}),
        json!({"taper": 0}),
        json!({"speedPercent": 200, "paths": [{"points": points, "speed": 60}, {"points": points}]}),
        json!({"paths": [{"points": points, "speed": 60}, {"points": points}]}),
    ] {
        let full = lengths(params.clone(), 1);
        let reduced: Vec<f32> = lengths(params.clone(), 4).iter().map(|length| length * 4.0).collect();
        assert!(full.iter().all(|length| *length > 1.0));
        assert_eq!(reduced, full, "{params}");
    }
}

/// Speed moved in the dialog of a smart filter whose paths name no speed: the reduced preview follows it.
#[test]
fn a_reduced_preview_follows_the_speed_of_paths_without_their_own() {
    let mut app = app();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 180, "y": 100, "width": 20, "height": 100})).unwrap();
    app.run("edit.fill", json!({"color": "#cc2020"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app.run(PATH_BLUR, json!({"speedPercent": 50, "paths": [{"points": [[0.2, 0.5], [0.8, 0.5]]}]})).unwrap();
    let st = app.session.active().unwrap();
    let id = st.active_layer.unwrap();
    let picture = |percent: f64| {
        let params = json!({"layer": id.0, "index": 0, "params": {"speedPercent": percent}});
        let preview = super::preview_document(&st.doc, Some(id), "layer.smartFilter.setParams", &params, 4).expect("a preview");
        preview.layer(id).unwrap().surface().unwrap().to_interleaved(preview.bounds())
    };
    assert!(picture(50.0) != picture(300.0));
}

/// A new call that names no Speed runs with 50 %: its reduced preview is the one of an explicit 50 %, not of 50 px.
#[test]
fn a_reduced_preview_of_a_new_call_without_speed_uses_fifty_percent() {
    let mut app = app();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 180, "y": 100, "width": 20, "height": 100})).unwrap();
    app.run("edit.fill", json!({"color": "#cc2020"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    let st = app.session.active().unwrap();
    let id = st.active_layer.unwrap();
    let picture = |params: Value, k: u32| {
        let preview = super::preview_document(&st.doc, Some(id), PATH_BLUR, &params, k).expect("a preview");
        preview.layer(id).unwrap().surface().unwrap().to_interleaved(preview.bounds())
    };
    let points = json!([[0.2, 0.5], [0.8, 0.5]]);
    assert!(picture(json!({}), 2) == picture(json!({"speedPercent": 50}), 2));
    assert!(picture(json!({}), 2) != picture(json!({"speed": 50}), 2));
    let listed = |extra: Value| {
        json!({"paths": [{"points": points}]}).as_object().cloned().unwrap().into_iter().chain(extra.as_object().cloned().unwrap()).collect::<Value>()
    };
    assert!(picture(listed(json!({})), 2) == picture(listed(json!({"speedPercent": 50})), 2));
}

/// A recorded step opens as the ordinary dialog does, without `pinSpace`: the engine stamps the Smart Object's space when
/// the step lands on one, so confirming the editor does not pin the paths to the canvas. A stored filter and a record
/// that names a space keep theirs.
#[test]
fn a_recorded_step_opens_without_a_pin_space() {
    for step in [json!({}), json!({"speed": 120}), json!({"speedPercent": 200, "taper": 10})] {
        let mut app = app();
        let id = crate::panels::actions::runner::open_recorded_editor(&mut app, PATH_BLUR, &step).unwrap();
        assert!(sent(&mut app, id).get("pinSpace").is_none(), "{step}");
    }
    let mut app = app();
    let id = super::open_smart_edit(&mut app, PATH_BLUR, &object(json!({"pinSpace": "object"})), Value::Null).unwrap();
    assert_eq!(sent(&mut app, id)["pinSpace"], "object");
}
