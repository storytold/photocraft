//! #30422: Image › Mode › CMYK Color and Lab Color from RGB, and RGB Color from CMYK or Duotone, ask whether to flatten
//! a layered document, as Grayscale does (Flatten, Cancel, Don't Flatten). A flat document, a run with params and the
//! other conversions are not asked, and the question about a discarded adjustment layer comes instead.

use craft::ui::dialog::DialogId;
use photocraft_doc::{ColorMode, LayerContent};
use serde_json::{Value, json};

use super::grayscale_mode_prompt::open_question;
use super::mode_change_vibrance;
use crate::PhotocraftApp;

/// The conversions that ask: the document's mode, the command, the mode it leads to and the name of its history state.
const ASKING: [(ColorMode, &str, ColorMode, &str); 4] = [
    (ColorMode::Rgb, "image.mode.cmyk", ColorMode::Cmyk, "CMYK Color"),
    (ColorMode::Rgb, "image.mode.lab", ColorMode::Lab, "Lab Color"),
    (ColorMode::Cmyk, "image.mode.rgb", ColorMode::Rgb, "RGB Color"),
    (ColorMode::Duotone, "image.mode.rgb", ColorMode::Rgb, "RGB Color"),
];

/// A document in `mode`; with `layered`, an opaque Normal layer above the Background.
fn app(mode: ColorMode, layered: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    app.run("edit.fill", json!({"color": "#e03020"})).unwrap();
    match mode {
        ColorMode::Rgb => {}
        ColorMode::Cmyk => drop(app.run("image.mode.cmyk", json!({})).unwrap()),
        ColorMode::Lab => drop(app.run("image.mode.lab", json!({})).unwrap()),
        ColorMode::Grayscale => drop(app.run("image.mode.grayscale", json!({})).unwrap()),
        ColorMode::Duotone => {
            app.run("image.mode.grayscale", json!({})).unwrap();
            app.run("image.mode.duotone", json!({"type": "monotone", "inks": [{"name": "Red", "color": "#ff0000"}]})).unwrap();
        }
        other => panic!("no {other:?} document here"),
    }
    if layered {
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("edit.fill", json!({"color": "#808080"})).unwrap();
    }
    assert_eq!(self::mode(&app), mode);
    app
}

fn menu(app: &mut PhotocraftApp, command: &str, params: Value) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, command, params).unwrap();
}

fn answer(app: &mut PhotocraftApp, id: DialogId, choice: &str) {
    let ctx = app.ctx().clone();
    app.framework.dialogs.set_json_field(&ctx, id, "choice", json!(choice)).unwrap();
    crate::dialogs::confirm(app, &ctx, id).unwrap();
}

/// Runs the menu's `command`, which must ask to flatten before it changes anything.
fn ask(app: &mut PhotocraftApp, command: &str) -> DialogId {
    let (from, before) = (mode(app), steps(app));
    menu(app, command, json!({}));
    let (id, flatten) = open_question(app).unwrap_or_else(|| panic!("{command} from {from:?} asks nothing"));
    assert!(flatten, "{command} from {from:?}");
    assert_eq!((mode(app), steps(app)), (from, before), "{command} from {from:?}: nothing converts before the answer");
    id
}

fn mode(app: &PhotocraftApp) -> ColorMode {
    app.session.active().unwrap().doc.mode
}

fn names(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().doc.layers.iter().map(|layer| layer.name.to_string()).collect()
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

#[test]
fn cancel_leaves_the_document_and_the_history_as_they_were() {
    for (from, command, ..) in ASKING {
        let mut app = app(from, true);
        let before = app.session.active().unwrap().doc.clone();
        let count = steps(&app);
        let id = ask(&mut app, command);
        answer(&mut app, id, "cancel");
        assert!(open_question(&app).is_none());
        assert_eq!(app.session.active().unwrap().doc, before, "{command} from {from:?}");
        assert_eq!(steps(&app), count, "{command} from {from:?}");
    }
}

#[test]
fn flatten_leaves_one_background_in_one_step_named_after_the_entry() {
    for (from, command, to, label) in ASKING {
        let mut app = app(from, true);
        let count = steps(&app);
        let id = ask(&mut app, command);
        answer(&mut app, id, "proceed");
        assert!(open_question(&app).is_none(), "no other question follows");
        assert_eq!(mode(&app), to);
        assert_eq!(names(&app), ["Background"], "{command} from {from:?}");
        let history = &app.session.active().unwrap().history;
        assert_eq!((history.past_len(), history.undo_label()), (count + 1, Some(label)), "{command} from {from:?}");
    }
}

#[test]
fn dont_flatten_converts_and_keeps_the_layers() {
    for (from, command, to, label) in ASKING {
        let mut app = app(from, true);
        let (count, layers) = (steps(&app), names(&app));
        let id = ask(&mut app, command);
        answer(&mut app, id, "alternate");
        assert!(open_question(&app).is_none(), "no other question follows");
        assert_eq!(mode(&app), to);
        assert_eq!(names(&app), layers, "{command} from {from:?}");
        let history = &app.session.active().unwrap().history;
        assert_eq!((history.past_len(), history.undo_label()), (count + 1, Some(label)), "{command} from {from:?}");
    }
}

#[test]
fn dont_flatten_keeps_a_type_layer_as_type() {
    let mut app = app(ColorMode::Rgb, false);
    app.run("type.create", json!({"text": "Hi", "x": 5, "y": 20, "size": 12})).unwrap();
    let id = ask(&mut app, "image.mode.cmyk");
    answer(&mut app, id, "alternate");
    let doc = &app.session.active().unwrap().doc;
    assert_eq!(doc.mode, ColorMode::Cmyk);
    assert!(matches!(doc.layers.last().unwrap().content, LayerContent::Text(_)));
}

#[test]
fn a_lone_background_is_converted_without_a_question() {
    for (from, command, to, _) in ASKING {
        let mut app = app(from, false);
        menu(&mut app, command, json!({}));
        assert!(mode_change_vibrance::open_question(&app).is_none(), "{command} from {from:?}");
        assert_eq!(mode(&app), to);
    }
}

#[test]
fn a_run_with_params_never_asks_and_takes_flatten() {
    for (from, command, to, _) in ASKING {
        for flatten in [true, false] {
            let mut app = app(from, true);
            let layers = names(&app).len();
            menu(&mut app, command, json!({"flatten": flatten}));
            assert!(mode_change_vibrance::open_question(&app).is_none(), "{command} from {from:?}");
            assert_eq!(mode(&app), to);
            assert_eq!(names(&app).len(), if flatten { 1 } else { layers }, "{command} from {from:?}, flatten {flatten}");
        }
        let mut app = app(from, true);
        assert!(app.run(command, json!({"flatten": "yes"})).is_err(), "{command}");
        assert_eq!(mode(&app), from);
    }
}

/// An Indexed document keeps its pixels on the way to RGB, by a route of its own.
#[test]
fn rgb_from_indexed_color_takes_flatten_too() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 30, "background": "transparent"})).unwrap();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 10, "height": 10})).unwrap();
    app.run("edit.fill", json!({"color": "#e03020"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("image.mode.indexedColor", json!({"palette": "adaptive", "forced": "none", "dither": "none", "transparency": true})).unwrap();
    assert_eq!(names(&app), ["Index"], "the clear pixels keep an entry of their own");
    app.run("image.mode.rgb", json!({"flatten": true})).unwrap();
    assert_eq!(mode(&app), ColorMode::Rgb);
    assert_eq!(names(&app), ["Background"]);
    let doc = &app.session.active().unwrap().doc;
    assert_eq!(doc.layers[0].surface().unwrap().rgba(0, 0), [1.0; 4], "the clear pixels are white");
}

/// What these conversions ask in the reference application is not known, so they run as before.
#[test]
fn the_other_conversions_of_a_layered_document_do_not_ask() {
    for (from, command, to) in [
        (ColorMode::Cmyk, "image.mode.lab", ColorMode::Lab),
        (ColorMode::Lab, "image.mode.cmyk", ColorMode::Cmyk),
        (ColorMode::Lab, "image.mode.rgb", ColorMode::Rgb),
        (ColorMode::Grayscale, "image.mode.rgb", ColorMode::Rgb),
        (ColorMode::Rgb, "image.mode.rgb", ColorMode::Rgb),
    ] {
        let mut app = app(from, true);
        let layers = names(&app);
        menu(&mut app, command, json!({}));
        assert!(mode_change_vibrance::open_question(&app).is_none(), "{command} from {from:?}");
        assert_eq!(mode(&app), to);
        assert_eq!(names(&app), layers);
    }
}

#[test]
fn a_discarded_adjustment_layer_is_asked_about_instead() {
    for command in ["image.mode.cmyk", "image.mode.lab"] {
        let mut app = app(ColorMode::Rgb, true);
        app.run("layer.newAdjustmentLayer.vibrance", json!({})).unwrap();
        menu(&mut app, command, json!({}));
        assert!(open_question(&app).is_none(), "{command}: not the flatten question");
        let id = mode_change_vibrance::open_question(&app).expect("the adjustment layer's question");
        answer(&mut app, id, "proceed");
        assert!(mode_change_vibrance::open_question(&app).is_none(), "{command}: the flatten question does not follow");
        assert_ne!(mode(&app), ColorMode::Rgb);
    }
}

#[test]
fn an_answer_for_a_changed_document_converts_nothing() {
    let mut app = app(ColorMode::Rgb, true);
    let id = ask(&mut app, "image.mode.lab");
    app.run("edit.fill", json!({"color": "#20a040"})).unwrap();
    answer(&mut app, id, "proceed");
    assert_eq!(mode(&app), ColorMode::Rgb);
    assert!(app.ui.status_error);
}

#[test]
fn a_control_answer_converts_with_the_command_that_asked() {
    for (choice, count) in [("proceed", 1), ("alternate", 2)] {
        let mut app = app(ColorMode::Cmyk, true);
        let id = ask(&mut app, "image.mode.rgb");
        let result = mode_change_vibrance::control_answer(&mut app, id, &json!({"choice": choice})).expect("an answer to this question");
        assert!(result.unwrap().is_some(), "{choice}: converted, and no other question follows");
        assert_eq!(mode(&app), ColorMode::Rgb);
        assert_eq!(names(&app).len(), count, "{choice}");
    }
}
