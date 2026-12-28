//! #30621: the Contour Editor's Save… writes one contour, the curve being edited (named "Custom", corners kept), with
//! the suggested name "Untitled", whether or not the user's library holds contours; the curve, the library and the
//! dialog's contour stay as they were.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use craft::host::{Picked, ScriptedFiles};
use craft::imaging::layer_style::{Contour, ContourPoint};
use craft::imaging::ui::layer_style::{ContourEditorDialog, ContourRequest};
use egui::vec2;
use egui_kittest::{Harness, kittest::Queryable};
use photocraft_engine::presets::PresetsExt;
use serde_json::{Value, json};

use super::*;

type Written = Rc<RefCell<Vec<(String, Vec<u8>)>>>;

/// The curve under edit: three points, the middle one a corner.
fn curve() -> Contour {
    let point = |input, output, corner| ContourPoint { input, output, corner };
    Contour { name: "Edited".into(), points: vec![point(0.0, 0.0, false), point(0.4, 0.7, true), point(1.0, 1.0, false)] }
}

/// The app with a Layer Style dialog open and the Contour Editor open on `curve()` as its child, drawn in a harness.
fn editor() -> (Harness<'static, Box<PhotocraftApp>>, Arc<ScriptedFiles>, Written, DialogId) {
    let files = Arc::new(ScriptedFiles::held());
    let written: Written = Default::default();
    let sink = written.clone();
    let services = crate::Services {
        files: Some(files.clone()),
        write: Some(Box::new(move |path: &str, bytes: &[u8]| {
            sink.borrow_mut().push((path.to_string(), bytes.to_vec()));
            Ok(())
        })),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 32, "height": 32})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("layer.layerStyle.dropShadow", json!({})).unwrap();
    let parent = open(&mut app, None).unwrap();
    contour::open_editor(&mut app, parent, ContourRequest::new("fx/contour", curve()));
    let mut h = Harness::builder()
        .with_size(vec2(1440.0, 900.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    (h, files, written, parent)
}

/// Presses the editor's Save… and answers the picker it opens with `path`; the contours the written file holds.
fn save(h: &mut Harness<'_, Box<PhotocraftApp>>, files: &ScriptedFiles, written: &Written) -> (String, Vec<Value>) {
    h.get_by_label("Save…").click();
    h.run_steps(4);
    let request = files.requests().pop().expect("Save… asks for a file");
    let suggested = request.file_name.clone().unwrap_or_default();
    files.answer(Picked::Paths(vec!["/tmp/out.shc".into()])).expect("a picker is open");
    h.state_mut().poll_file_dialog();
    h.run_steps(2);
    let written = written.borrow();
    let (_, bytes) = written.last().expect("the file was written");
    (suggested, photocraft_engine::layer_style::contours_from_shc(bytes).unwrap())
}

/// The saved contour is `curve()`: each point to within one of the file's `0..=255` levels, and the corners.
fn assert_holds_curve(saved: &Value) {
    let expected = curve().points;
    let points = saved["points"].as_array().unwrap();
    assert_eq!(points.len(), expected.len(), "{saved}");
    for (got, want) in points.iter().zip(&expected) {
        for (axis, want) in [want.input, want.output].into_iter().enumerate() {
            let got = got[axis].as_f64().unwrap();
            assert!((got - f64::from(want)).abs() < 1.0 / 255.0, "{got} is not {want}: {saved}");
        }
    }
    assert_eq!(saved["corners"], json!(expected.iter().map(|p| p.corner).collect::<Vec<_>>()));
}

fn library_len(h: &Harness<'_, Box<PhotocraftApp>>) -> usize {
    h.state().session.presets().contours.len()
}

fn editor_curve(h: &Harness<'_, Box<PhotocraftApp>>, parent: DialogId) -> Contour {
    let Some(Child::Editor { id, .. }) = child_of(h.state(), parent).cloned() else { panic!("the editor is open") };
    h.state().framework.dialogs.get_by_id::<ContourEditorDialog>(id).unwrap().current().clone()
}

#[test]
fn save_writes_the_curve_being_edited_with_no_user_contours() {
    let (mut h, files, written, parent) = editor();
    assert_eq!(library_len(&h), 0, "the library is empty");
    let (suggested, contours) = save(&mut h, &files, &written);
    assert_eq!(suggested, "Untitled.shc");
    assert_eq!(contours.len(), 1, "one contour: {contours:?}");
    assert_eq!(contours[0]["name"], "Custom");
    assert_holds_curve(&contours[0]);
    assert_eq!(library_len(&h), 0, "the library stays empty");
    assert_eq!(editor_curve(&h, parent), curve(), "the curve under edit is unchanged");
}

#[test]
fn save_writes_only_the_curve_when_the_library_has_contours() {
    let (mut h, files, written, _) = editor();
    h.state_mut().run("layer.layerStyle.contours.new", json!({"contour": "Cone", "name": "Mine"})).unwrap();
    assert_eq!(library_len(&h), 1);
    let (_, contours) = save(&mut h, &files, &written);
    assert_eq!(contours.len(), 1, "not the library: {contours:?}");
    assert_eq!(contours[0]["name"], "Custom");
    assert_holds_curve(&contours[0]);
    assert_eq!(library_len(&h), 1);
}
