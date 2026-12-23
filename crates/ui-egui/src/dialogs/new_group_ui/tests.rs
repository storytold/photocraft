use photocraft_color::BlendMode;
use photocraft_doc::{LabelColor, Layer, LayerContent, LayerId};
use serde_json::json;

use super::*;
use crate::new_layer_ui::testing::set;

/// Background, then `A` and `B` (`B` active).
fn app() -> (Box<PhotocraftApp>, LayerId, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 40, "height": 30})).unwrap();
    let a = LayerId(app.run("layer.new.layer", json!({"name": "A"})).unwrap()["layer"].as_u64().unwrap());
    let b = LayerId(app.run("layer.new.layer", json!({"name": "B"})).unwrap()["layer"].as_u64().unwrap());
    (app, a, b)
}

fn groups(app: &PhotocraftApp) -> Vec<Layer> {
    app.session.active().unwrap().doc.walk().into_iter().map(|(_, _, l)| l).filter(|l| l.is_group()).cloned().collect()
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

#[test]
fn ok_creates_the_group_with_the_options_in_one_step_and_cancel_changes_nothing() {
    let (mut app, _, b) = app();
    let ctx = app.ctx().clone();
    let initial = steps(&app);
    let cancelled = open(&mut app, NEW_GROUP);
    set(&mut app, cancelled, "name", json!("Nope")).unwrap();
    crate::dialogs::cancel(&mut app, &ctx, cancelled).unwrap();
    assert_eq!(steps(&app), initial);
    assert!(groups(&app).is_empty());

    let id = open(&mut app, NEW_GROUP);
    set(&mut app, id, "name", json!("Sky")).unwrap();
    set(&mut app, id, "color", json!("blue")).unwrap();
    set(&mut app, id, "mode", json!(BlendMode::Multiply.key().to_string())).unwrap();
    set(&mut app, id, "opacity", json!(60.0)).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    assert_eq!(steps(&app), initial + 1, "one history step");
    let g = &groups(&app)[0];
    assert_eq!((g.name.as_str(), g.label, g.blend), ("Sky", LabelColor::Blue, BlendMode::Multiply));
    assert!((g.opacity - 0.6).abs() < 1e-6);
    let top: Vec<LayerId> = app.session.active().unwrap().doc.layers.iter().map(|l| l.id).collect();
    assert_eq!(top.last(), Some(&g.id), "an empty group above the active layer B");
    assert_eq!(top[top.len() - 2], b);
}

#[test]
fn group_dialogs_trim_outer_spaces_but_direct_commands_keep_them() {
    let padded = "  Sky  blue  ";
    for command in [NEW_GROUP, FROM_LAYERS] {
        for (typed, expected) in [(padded, "Sky  blue"), ("   ", "Group 1"), ("", "Group 1")] {
            let (mut app, _, _) = app();
            let ctx = app.ctx().clone();
            let id = open(&mut app, command);
            set(&mut app, id, "name", json!(typed)).unwrap();
            crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
            assert_eq!(groups(&app)[0].name, expected, "{command} with {typed:?}");
        }

        let (mut app, _, _) = app();
        app.run(command, json!({"name": padded})).unwrap();
        assert_eq!(groups(&app)[0].name, padded, "{command} without a dialog");
    }
}

#[test]
fn ok_from_layers_groups_the_selection_collapsed() {
    let (mut app, a, b) = app();
    let ctx = app.ctx().clone();
    app.run("layer.select", json!({"layer": a.0})).unwrap();
    app.run("layer.select", json!({"layer": b.0, "mode": "add"})).unwrap();
    let id = open(&mut app, FROM_LAYERS);
    set(&mut app, id, "name", json!("Pair")).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
    let g = &groups(&app)[0];
    assert_eq!(g.name, "Pair");
    assert_eq!(g.children().unwrap().iter().map(|l| l.id).collect::<Vec<_>>(), vec![a, b]);
    assert!(matches!(&g.content, LayerContent::Group(g) if !g.expanded), "collapsed, as in Photoshop");
}

fn gray_or_lab_app(mode: &str, depth: u32) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 16, "height": 12, "mode": mode, "depth": depth})).unwrap();
    app
}

/// The Mode row lists every mode and disables exactly the ones the document's mode and depth grey.
#[test]
fn the_mode_row_greys_what_the_document_cannot_use() {
    for (mode, depth) in [("gray", 8), ("gray", 32), ("lab", 16), ("rgb", 8), ("rgb", 32), ("lab", 8)] {
        let app = gray_or_lab_app(mode, depth);
        let row = mode_param(&greyed_keys(&app));
        let doc = &app.session.active().unwrap().doc;
        let want = photocraft_engine::pixel_fill::group_greyed_modes(doc.mode, doc.depth);
        for m in BlendMode::LAYER_MODES {
            assert_eq!(row.option_enabled(m.key()), !want.contains(&m), "{mode} {depth}: {}", m.label());
        }
        assert!(row.option_enabled(BlendMode::PassThrough.key()), "{mode} {depth}: Pass Through stays choosable");
    }
    let gray8 = gray_or_lab_app("gray", 8);
    assert!(!mode_param(&greyed_keys(&gray8)).option_enabled(BlendMode::Luminosity.key()), "Luminosity is greyed in Grayscale 8");
}

/// The open dialog refuses a greyed mode and takes an allowed one.
#[test]
fn the_open_dialog_refuses_a_greyed_mode() {
    let mut app = gray_or_lab_app("gray", 8);
    let id = open(&mut app, NEW_GROUP);
    assert!(set(&mut app, id, "mode", json!(BlendMode::Luminosity.key().to_string())).is_err(), "a greyed mode was accepted");
    set(&mut app, id, "mode", json!(BlendMode::Multiply.key().to_string())).unwrap();
}

/// #25801: both New Group dialogs suggest one above the highest "Group N", and an emptied or
/// spaces-only Name gets that same name from the command.
#[test]
fn the_suggested_name_counts_up_from_the_highest_group_n() {
    for command in [NEW_GROUP, FROM_LAYERS] {
        for typed in ["", "   "] {
            let (mut app, _, _) = app();
            app.run("layer.new.group", json!({"name": "Group 3"})).unwrap();
            app.run("layer.new.layer", json!({"name": "C"})).unwrap();
            let ctx = app.ctx().clone();
            let id = open(&mut app, command);
            let suggested = crate::new_layer_ui::testing::fields(&app, id).text("name").map(str::to_string);
            assert_eq!(suggested.as_deref(), Some("Group 4"), "{command}");
            set(&mut app, id, "name", json!(typed)).unwrap();
            crate::dialogs::confirm(&mut app, &ctx, id).unwrap();
            let names: Vec<String> = groups(&app).into_iter().map(|g| g.name).collect();
            assert!(names.contains(&"Group 4".to_string()), "{command} with {typed:?}: {names:?}");
        }
    }
}
