//! Exporting one layer suggests a file name with every character a file name can't hold
//! (`< > : " / \ | ? *`) turned into `_`, one for one (#14810). Other characters, spaces
//! included (also at either end), stay, and names without such characters suggest what they did
//! before. Unmeasured cases (control characters, very long names) follow the multi-layer
//! export's `export_name`.

use super::*;
use craft::host::{PickKind, ScriptedFiles};

/// The file name Layer › Quick Export as PNG suggests for a layer named `name` (the Save dialog
/// stays open), and the whole save request as text.
fn suggested_for(name: &str) -> (String, String) {
    suggested_for_selection(name, false)
}

fn suggested_for_selection(name: &str, include_empty: bool) -> (String, String) {
    let files = Arc::new(ScriptedFiles::held());
    let services = crate::Services { files: Some(files.clone()), ..Default::default() };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 20, "height": 20})).unwrap();
    app.run("layer.new.layer", json!({"name": "Empty"})).unwrap();
    let empty = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.new.layer", json!({"name": name})).unwrap();
    app.run("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
    app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    let layer = app.session.active().unwrap().active_layer.unwrap();
    if include_empty {
        app.session.restore_layer_selection(Some(layer), &[empty, layer], None).unwrap();
    }
    crate::menus::invoke(&mut app, &egui::Context::default(), "layer.quickExportAsPng", Value::Null).unwrap();
    let asked = files.requests();
    let [request] = asked.as_slice() else { panic!("one Save dialog: {asked:?}") };
    assert_eq!(request.kind, PickKind::Save);
    (request.file_name.clone().unwrap_or_default(), format!("{request:?}"))
}

#[test]
fn quick_export_suggests_the_same_name_when_an_empty_layer_is_selected() {
    for name in ["Hero.v2", &"界".repeat(100)] {
        let (single, _) = suggested_for(name);
        let (with_empty, _) = suggested_for_selection(name, true);
        assert_eq!(with_empty, single, "{name:?}");
        assert!(single.len() <= MAX_GENERATED_EXPORT_NAME_BYTES);
    }
}

#[test]
fn a_layer_named_with_illegal_characters_suggests_underscores() {
    let (file, path) = suggested_for("a/b:c*?");
    assert_eq!(file, "a_b_c__.png", "{path}");
    assert!(!path.contains("a/b"), "the name is not read as a folder: {path}");
}

#[test]
fn each_illegal_character_becomes_one_underscore() {
    for c in ['<', '>', ':', '"', '/', '\\', '|', '?', '*'] {
        assert_eq!(layer_export_suggestion(&format!("x{c}y"), "png"), "x_y.png", "{c:?}");
    }
}

/// Spaces at either end are part of the name and stay, as they did before #14810, and so do other letters,
/// hyphens, underscores and parentheses.
#[test]
fn boundary_spaces_stay() {
    assert_eq!(layer_export_suggestion(" Artboard 1 ", "png"), " Artboard 1 .png");
    assert_eq!(layer_export_suggestion("ünï-cødé_(2)", "png"), "ünï-cødé_(2).png");
}

#[test]
fn names_of_only_dots_and_whitespace_fall_back_to_layer() {
    for name in ["...", "   ", "\u{3000}", ". \u{a0}."] {
        assert_eq!(layer_export_suggestion(name, "png"), "layer.png", "{name:?}");
    }
    assert_eq!(layer_export_name(""), "layer");
}
