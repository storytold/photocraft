//! A double click on a colour stop of the canvas's gradient widget opens the Color Picker under its plain title,
//! "Color Picker", as in Photoshop (#17505). The Properties panel's stop picker keeps "Color Picker (Stop Color)"
//! (not measured, so unchanged). Both titles are translated.

use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing::{double_click, frame};
use crate::i18n::{fixture_lang, with_language};
use crate::state::Tool;
use photocraft_doc::LayerId;
use photocraft_engine::gradient_fill_cmds as cmds;

const CATALOG: &str = "\tColor Picker\tSélecteur de couleurs\n\
                       \tColor Picker ({name})\tSélecteur de couleurs ({name})\n\
                       \tStop Color\tCouleur du point\n";

#[test]
fn the_canvas_stop_picker_has_the_plain_title_and_the_properties_one_names_the_stop_colour() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 120})).unwrap();
    let made = app.run(cmds::CREATE, json!({"from": [20, 60], "to": [180, 60]})).unwrap();
    let layer = LayerId(made["layer"].as_u64().unwrap());
    app.ui.tool = Tool::Gradient;
    app.ctx().enable_accesskit();
    let fr = fixture_lang("fr", CATALOG);

    with_language(fr, || double_click(&mut app, [20.0, 60.0], Modifiers::NONE));
    titled(&mut app, "Sélecteur de couleurs");
    let dialog = crate::color_picker_ui::top(&app).unwrap();
    crate::dialogs::testing::confirm(&mut app, dialog).unwrap();
    assert!(crate::color_picker_ui::top(&app).is_none(), "OK closes the picker");

    with_language(fr, || crate::gradient_ui::edit_stop_color(&mut app, layer, 0));
    titled(&mut app, "Sélecteur de couleurs (Couleur du point)");
}

/// The open Color Picker shows `title`, and is a dialog of that name to assistive technology.
fn titled(app: &mut PhotocraftApp, title: &str) {
    assert!(crate::color_picker_ui::top(app).is_some(), "the stop opens the Color Picker");
    frame(app);
    let frames = app.canvas_tools.frames.as_mut().expect("the frames ran");
    let texts: Vec<String> = frames.texts().iter().map(|t| t.text.clone()).collect();
    assert!(texts.iter().any(|t| t == title), "the picker is titled {title:?}: {texts:?}");
    let tree = frames.tree();
    assert!(
        tree.update().nodes.iter().any(|(_, node)| node.role() == egui::accesskit::Role::Dialog && node.label() == Some(title)),
        "the dialog's accessible name is {title:?}"
    );
}
