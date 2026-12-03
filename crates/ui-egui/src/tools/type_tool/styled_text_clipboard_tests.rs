//! Styled Copy/Cut while editing type keeps character runs for a later paste (#18251).
use craft::text::ui::editor::{EditKind, TextEditorHost};
use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

use crate::state::{clear_styled_clipboard, styled_clipboard};
use crate::{PhotocraftApp, Services};

use super::super::host::LayerHost;

fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 400, "height": 200})).unwrap();
    app
}

fn text_of(app: &PhotocraftApp, id: LayerId) -> &photocraft_doc::TextLayer {
    match &app.session.active().unwrap().doc.layer(id).unwrap().content {
        LayerContent::Text(t) => t,
        _ => panic!("expected a type layer"),
    }
}

fn begin_edit(app: &mut PhotocraftApp, id: LayerId) {
    app.ui.tool = crate::state::Tool::Type;
    app.ui.text_edit = Some(crate::state::TextEdit {
        layer: id.0,
        document: None,
        caret: 0,
        anchor: 0,
        session: "styled-clip-test".into(),
        created: false,
        mask: false,
    });
}

fn undo_label(app: &PhotocraftApp) -> Option<String> {
    app.session.active().unwrap().history.undo_label().map(str::to_owned)
}

/// Copy "Hello" (bold, large, red, tracked, underlined) and paste after "World" (blue, smaller).
#[test]
fn paste_keeps_copied_character_runs_when_clipboard_text_matches() {
    clear_styled_clipboard();
    let mut app = app();
    let hello = app
        .run(
            "type.create",
            json!({
                "text": "Hello",
                "font": "Inter",
                "fontStyle": "Bold",
                "size": 48,
                "color": "#ff0000",
                "tracking": 200,
                "underline": true,
                "x": 20,
                "y": 80,
            }),
        )
        .unwrap()["layer"]
        .as_u64()
        .unwrap();
    let world = app
        .run(
            "type.create",
            json!({
                "text": "World",
                "font": "Inter",
                "fontStyle": "Regular",
                "size": 24,
                "color": "#0000ff",
                "tracking": 0,
                "x": 20,
                "y": 140,
            }),
        )
        .unwrap()["layer"]
        .as_u64()
        .unwrap();

    begin_edit(&mut app, LayerId(hello));
    if let Some(ed) = app.ui.text_edit.as_mut() {
        (ed.anchor, ed.caret) = (0, 5);
    }
    super::remember_current_selection(&mut app);
    let clip = styled_clipboard().expect("styled copy stored");
    assert_eq!(clip.text, "Hello");
    assert_eq!(clip.runs.len(), 1);
    assert_eq!(clip.runs[0].0, 5);
    assert_eq!(clip.runs[0].1.size_pt, 48.0);
    assert!(clip.runs[0].1.underline);
    assert!((clip.runs[0].1.tracking - 200.0).abs() < f32::EPSILON);

    begin_edit(&mut app, LayerId(world));
    if let Some(ed) = app.ui.text_edit.as_mut() {
        (ed.anchor, ed.caret) = (5, 5);
    }
    assert!(LayerHost::new(&mut app, LayerId(world)).replace(5..5, "Hello", EditKind::Pasted).is_some());

    let t = text_of(&app, LayerId(world));
    assert_eq!(t.text, "WorldHello");
    let runs: Vec<_> = t.char_runs().into_iter().map(|r| r.style).collect();
    assert!(runs.len() >= 2, "pasted text keeps its own run: {runs:?}");
    let world_style = &runs[0];
    let hello_style = runs.iter().find(|s| s.size_pt == 48.0).expect("Hello's size");
    assert_eq!(world_style.size_pt, 24.0);
    assert_eq!(world_style.color.to_rgba8()[..3], [0, 0, 255]);
    assert!(!world_style.underline);
    assert_eq!(hello_style.color.to_rgba8()[..3], [255, 0, 0]);
    assert!(hello_style.underline);
    assert!((hello_style.tracking - 200.0).abs() < f32::EPSILON);
    assert_eq!(hello_style.weight, 700);
    assert_eq!(undo_label(&app).as_deref(), Some("Paste Text"));
}

/// After a type-edit step exists, Copy renames that step "Copy Text" for Edit › Undo.
#[test]
fn copy_renames_the_open_type_edit_history_step() {
    clear_styled_clipboard();
    let mut app = app();
    let id = app
        .run("type.create", json!({"text": "Ab", "font": "Inter", "size": 18, "x": 10, "y": 40}))
        .unwrap()["layer"]
        .as_u64()
        .unwrap();
    begin_edit(&mut app, LayerId(id));
    assert!(LayerHost::new(&mut app, LayerId(id)).replace(2..2, "c", EditKind::Typed).is_some());
    assert_eq!(undo_label(&app).as_deref(), Some("Edit Type"));
    if let Some(ed) = app.ui.text_edit.as_mut() {
        (ed.anchor, ed.caret) = (0, 2);
    }
    super::remember_current_selection(&mut app);
    assert_eq!(undo_label(&app).as_deref(), Some("Copy Text"));
    assert_eq!(styled_clipboard().expect("stored").text, "Ab");
}

/// Plain text that does not match the stored copy takes the caret's style, as today.
#[test]
fn paste_of_other_text_uses_caret_style() {
    clear_styled_clipboard();
    let mut app = app();
    let id = app
        .run(
            "type.create",
            json!({
                "text": "World",
                "font": "Inter",
                "size": 24,
                "color": "#0000ff",
                "x": 20,
                "y": 80,
            }),
        )
        .unwrap()["layer"]
        .as_u64()
        .unwrap();
    begin_edit(&mut app, LayerId(id));
    if let Some(ed) = app.ui.text_edit.as_mut() {
        (ed.anchor, ed.caret) = (0, 5);
    }
    super::remember_current_selection(&mut app);
    if let Some(ed) = app.ui.text_edit.as_mut() {
        (ed.anchor, ed.caret) = (5, 5);
    }
    assert!(LayerHost::new(&mut app, LayerId(id)).replace(5..5, "Other", EditKind::Pasted).is_some());
    let t = text_of(&app, LayerId(id));
    assert_eq!(t.text, "WorldOther");
    let styles: Vec<_> = t.char_runs().into_iter().map(|r| (r.len, r.style.size_pt, r.style.color.to_rgba8())).collect();
    assert!(styles.iter().all(|(_, size, color)| *size == 24.0 && color[..3] == [0, 0, 255]), "one caret style: {styles:?}");
    assert_eq!(undo_label(&app).as_deref(), Some("Paste Text"));
}

/// Cut stores the same styled runs as Copy.
#[test]
fn cut_stores_character_runs_for_paste() {
    clear_styled_clipboard();
    let mut app = app();
    let id = app
        .run(
            "type.create",
            json!({
                "text": "Hi",
                "font": "Inter",
                "size": 36,
                "color": "#00ff00",
                "underline": true,
                "x": 20,
                "y": 80,
            }),
        )
        .unwrap()["layer"]
        .as_u64()
        .unwrap();
    begin_edit(&mut app, LayerId(id));
    if let Some(ed) = app.ui.text_edit.as_mut() {
        (ed.anchor, ed.caret) = (0, 2);
    }
    super::remember_current_selection(&mut app);
    let clip = styled_clipboard().expect("styled cut stored");
    assert_eq!(clip.text, "Hi");
    assert_eq!(clip.runs[0].1.size_pt, 36.0);
    assert!(clip.runs[0].1.underline);
    assert_eq!(clip.runs[0].1.color.to_rgba8()[..3], [0, 255, 0]);
}
