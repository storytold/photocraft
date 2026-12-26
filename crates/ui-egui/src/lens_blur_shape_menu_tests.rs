//! #30692: Filter > Blur > Lens Blur. The Iris Shape menu lists the shapes by side count, each name
//! with its count in brackets, from Triangle (3) to Octagon (8), and still opens at Hexagon (6).
//! The values the command takes stay the shape names.

use craft::ui::patterns::form_dialogs::{Param, ParamKind};
use serde_json::json;

use crate::PhotocraftApp;
use crate::dialogs::filter_dialog;

const LENS_BLUR: &str = "filter.blur.lensBlur";

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    app
}

fn rows(app: &mut PhotocraftApp) -> Vec<Param> {
    let spec = photocraft_engine::commands::find(LENS_BLUR).expect("Lens Blur is a command");
    crate::i18n::with_language(crate::i18n::Lang::EN, || filter_dialog::params(app, LENS_BLUR, spec.params))
}

/// The Shape row's `(id, label)` entries and the id it opens on.
fn shape(rows: &[Param]) -> (Vec<(String, String)>, Option<String>) {
    match &rows.iter().find(|p| p.key == "shape").expect("a Shape row").kind {
        ParamKind::Choice { options, default, .. } => (options.iter().map(|(id, label)| (id.clone(), label.as_str().to_owned())).collect(), default.clone()),
        other => panic!("Shape is a menu, not {other:?}"),
    }
}

#[test]
fn the_shape_menu_lists_the_shapes_by_side_count() {
    let mut app = app();
    let (options, _) = shape(&rows(&mut app));
    let want = [
        ("triangle", "Triangle (3)"),
        ("square", "Square (4)"),
        ("pentagon", "Pentagon (5)"),
        ("hexagon", "Hexagon (6)"),
        ("heptagon", "Heptagon (7)"),
        ("octagon", "Octagon (8)"),
    ]
    .map(|(id, label)| (id.to_owned(), label.to_owned()));
    assert_eq!(options, want.to_vec());
}

#[test]
fn the_shape_menu_still_opens_at_hexagon() {
    let mut app = app();
    assert_eq!(shape(&rows(&mut app)).1.as_deref(), Some("hexagon"));
    let id = filter_dialog::open(&mut app, LENS_BLUR).expect("Lens Blur has a dialog");
    let fields = app.framework.dialogs.get_by_id::<craft::ui::patterns::form_dialogs::HostedParamDialog>(id).expect("open dialog").fields().clone();
    assert_eq!(fields.text("shape"), Some("hexagon"), "the dialog opens on Hexagon");
    let params = filter_dialog::command_params(LENS_BLUR, &fields);
    assert_eq!(params["shape"], json!("hexagon"), "OK sends the shape name: {params}");
}

#[test]
fn a_command_without_a_shape_still_runs() {
    let mut app = app();
    app.run(LENS_BLUR, json!({"radius": 2})).expect("Lens Blur runs without a shape");
    app.run(LENS_BLUR, json!({"radius": 2, "shape": "triangle"})).expect("a shape name is still taken");
}
