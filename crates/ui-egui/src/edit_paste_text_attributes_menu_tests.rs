//! Edit › Paste Special › Paste Text Attributes acts on the running type edit as its right-click row does (#29697).
use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

use crate::canvas_tool_menu::PASTE_TEXT_ATTRIBUTES;
use crate::state::{StyledTextClipboard, Tool};
use crate::{PhotocraftApp, Services};

fn enabled(app: &PhotocraftApp) -> bool {
    crate::menus::row(&crate::menus::menu_rows(app), PASTE_TEXT_ATTRIBUTES).expect("the row is in the menu").enabled
}

#[test]
fn the_edit_menu_row_pastes_the_copied_style_onto_the_selection() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    let ctx = app.ctx().clone();
    app.run("file.new", json!({"width": 240, "height": 120})).unwrap();
    app.ui.tool = Tool::Type;
    let layer = app.run("type.create", json!({"text": "World one", "size": 20, "x": 10, "y": 50})).unwrap()["layer"].as_u64().unwrap();
    let text = |app: &PhotocraftApp| match &app.session.active().unwrap().doc.layer(LayerId(layer)).unwrap().content {
        LayerContent::Text(t) => t.clone(),
        _ => panic!("the layer stays type"),
    };
    let mut style = text(&app).char_runs()[0].style.clone();
    style.underline = true;
    let copied = StyledTextClipboard { text: "Hi".into(), runs: vec![(2, style)], character_styles: Vec::new(), paragraph: None };
    app.ui.styled_text_clipboard = Some(copied.clone());
    assert!(!enabled(&app), "a type layer is active and styled text copied, but no type is edited");

    crate::menus::invoke(&mut app, &ctx, "type.editText", json!({})).unwrap();
    let edit = app.ui.text_edit.as_mut().unwrap();
    (edit.anchor, edit.caret) = (0, 5);
    app.ui.styled_text_clipboard = None;
    assert!(!enabled(&app), "nothing is copied");
    let held = |app: &mut PhotocraftApp| crate::menus::row(crate::menus::model(app, &ctx).rows(), PASTE_TEXT_ATTRIBUTES).map(|row| row.enabled);
    assert_eq!(held(&mut app), Some(false), "the held menu model greys the row while nothing is copied");
    let kept_model = crate::menus::facts::key(&app);
    app.ui.styled_text_clipboard = Some(copied);
    assert!(enabled(&app));
    assert_ne!(crate::menus::facts::key(&app), kept_model, "the copy alone brings the kept menu up to date");
    assert_eq!(held(&mut app), Some(true), "the held menu model enables the row after the copy");
    crate::menus::invoke(&mut app, &ctx, PASTE_TEXT_ATTRIBUTES, json!({})).unwrap();

    let after = text(&app);
    assert_eq!(after.text, "World one");
    let underlined: Vec<(usize, bool)> = after.char_runs().iter().map(|run| (run.len, run.style.underline)).collect();
    assert_eq!(underlined, [(5, true), (4, false)], "only the selected characters take the style");
    assert_eq!(app.ui.text_edit.as_ref().map(|edit| (edit.anchor, edit.caret)), Some((0, 5)), "the edit and its selection stay");
}

#[test]
fn a_type_mask_edit_leaves_the_text_alone() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    let ctx = app.ctx().clone();
    app.run("file.new", json!({"width": 240, "height": 120})).unwrap();
    app.ui.tool = Tool::Type;
    let layer = app.run("type.create", json!({"text": "World one", "size": 20, "x": 10, "y": 50})).unwrap()["layer"].as_u64().unwrap();
    let mut style = match &app.session.active().unwrap().doc.layer(LayerId(layer)).unwrap().content {
        LayerContent::Text(t) => t.char_runs()[0].style.clone(),
        _ => panic!("the layer stays type"),
    };
    style.underline = true;
    app.ui.styled_text_clipboard = Some(StyledTextClipboard { text: "Hi".into(), runs: vec![(2, style)], character_styles: Vec::new(), paragraph: None });
    crate::menus::invoke(&mut app, &ctx, "type.editText", json!({})).unwrap();
    let edit = app.ui.text_edit.as_mut().unwrap();
    (edit.anchor, edit.caret, edit.mask) = (0, 5, true);
    app.ui.tool = Tool::HorizontalTypeMask;
    assert!(crate::type_tool::active_edit(&app).is_some_and(|ed| ed.mask), "the mask edit is the active edit");
    assert!(!enabled(&app), "a type mask edit greys the row");
    let _ = crate::menus::invoke(&mut app, &ctx, PASTE_TEXT_ATTRIBUTES, json!({}));
    let LayerContent::Text(after) = &app.session.active().unwrap().doc.layer(LayerId(layer)).unwrap().content else { panic!("the layer stays type") };
    assert!(after.char_runs().iter().all(|run| !run.style.underline), "no style reaches the text in a mask edit");
}
