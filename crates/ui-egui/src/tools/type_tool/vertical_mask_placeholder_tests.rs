//! #29459: the Vertical Type Mask tool starts with selected placeholder text, as the other type
//! tools do (#12072, #12046): a click starts "Lorem Ipsum", a drag and an Alt+drag confirmed in
//! the Paragraph Text Size dialog start the whole Lorem ipsum paragraph, all selected, so typing
//! replaces it. Committing the untouched placeholder selects its outline, the same as a Vertical
//! Type layer made with the same click. With "Fill new type layers with placeholder text" off, the
//! mask starts empty.

use craft::ui::dialog::DialogId;
use egui::Modifiers;
use photocraft_doc::LayerId;
use serde_json::{Value, json};

use super::super::commit;
use super::super::commit_tests::type_keys;
use super::super::host::type_text;
use super::super::mask_replace_selection_tests::{bounds, click, new_app, selection};
use super::super::{PARAGRAPH_PLACEHOLDER, PLACEHOLDER, current_text};
use crate::PhotocraftApp;
use crate::canvas::testing::{ToolEvent, frame, tool_event};
use crate::state::Tool;

const AT: (f64, f64) = (100.0, 200.0);

fn app_with(tool: Tool, placeholder: bool) -> Box<PhotocraftApp> {
    let mut app = new_app();
    app.run("prefs.set", json!({"path": "type.fillNewTypeLayersWithPlaceholder", "value": placeholder})).unwrap();
    app.ui.tool = tool;
    let size = app.ui.tool_options.type_size;
    super::super::defaults::apply_defaults(&mut app, &json!({"size": size}));
    app
}

fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], mods: Modifiers) {
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, mods);
    if from != to {
        tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, mods);
    }
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, mods);
}

/// The new text, and the selected range as (anchor, caret).
fn started(app: &PhotocraftApp) -> (String, (usize, usize)) {
    let ed = app.ui.text_edit.as_ref().expect("editing new text");
    (current_text(app, LayerId(ed.layer)).unwrap_or_default(), (ed.anchor, ed.caret))
}

fn only_dialog(app: &PhotocraftApp) -> (DialogId, Value) {
    let open = app.framework.dialogs.open_dialogs();
    assert_eq!(open.len(), 1, "the Alt+drag opens one dialog");
    let d = &open[0];
    assert!(d.key.as_deref().is_some_and(crate::paragraph_text_size::owns), "it is the Paragraph Text Size dialog, got key {:?}", d.key);
    (d.id, d.fields.clone().unwrap_or_default())
}

#[test]
fn a_click_starts_with_lorem_ipsum_selected_and_typing_replaces_it() {
    let mut app = app_with(Tool::VerticalTypeMask, true);
    click(&mut app, AT.0, AT.1, Modifiers::NONE);
    assert!(app.ui.text_edit.as_ref().is_some_and(|ed| ed.mask), "typing a mask");
    assert_eq!(started(&app), (PLACEHOLDER.to_owned(), (0, PLACEHOLDER.chars().count())));
    // The editor takes keyboard focus in the next frame.
    frame(&mut app);
    type_keys(&mut app, "W");
    assert_eq!(started(&app), ("W".to_owned(), (1, 1)), "typing replaces the placeholder");
}

#[test]
fn a_drag_starts_with_the_paragraph_placeholder_selected() {
    let mut app = app_with(Tool::VerticalTypeMask, true);
    drag(&mut app, [450.0, 100.0], [750.0, 300.0], Modifiers::NONE);
    assert!(app.ui.text_edit.as_ref().is_some_and(|ed| ed.mask), "typing a paragraph mask");
    assert_eq!(started(&app), (PARAGRAPH_PLACEHOLDER.to_owned(), (0, PARAGRAPH_PLACEHOLDER.chars().count())));
    let id = app.ui.text_edit.as_ref().unwrap().layer;
    assert!(super::box_shape(&app, LayerId(id)).is_some(), "paragraph text, not point text");
    type_text(&mut app, "W");
    assert_eq!(started(&app), ("W".to_owned(), (1, 1)), "typing replaces the paragraph placeholder");
}

#[test]
fn an_alt_drag_confirmed_starts_with_the_paragraph_placeholder_selected() {
    let mut app = app_with(Tool::VerticalTypeMask, true);
    drag(&mut app, [200.0, 100.0], [250.0, 125.0], Modifiers::ALT);
    let (d, _) = only_dialog(&app);
    let ctx = app.ctx().clone();
    crate::dialogs::confirm(&mut app, &ctx, d).unwrap();
    assert!(app.ui.text_edit.as_ref().is_some_and(|ed| ed.mask), "OK starts the mask session");
    assert_eq!(started(&app), (PARAGRAPH_PLACEHOLDER.to_owned(), (0, PARAGRAPH_PLACEHOLDER.chars().count())));
    let id = app.ui.text_edit.as_ref().unwrap().layer;
    assert!(super::box_shape(&app, LayerId(id)).is_some(), "the dialog made a paragraph mask");
}

#[test]
fn committing_the_untouched_placeholder_selects_its_outline_like_a_vertical_type_layer() {
    let start = || {
        let mut app = app_with(Tool::VerticalTypeMask, true);
        assert!(bounds(&selection(&app)).is_some_and(|r| r.x0 == 600), "{:?}", bounds(&selection(&app)));
        click(&mut app, AT.0, AT.1, Modifiers::NONE);
        frame(&mut app);
        app
    };
    let mut app = start();
    commit(&mut app);
    assert!(app.ui.text_edit.is_none(), "the mask committed");
    let got = selection(&app);
    assert!(bounds(&got).is_some_and(|r| r.x1 > r.x0 && r.y1 > r.y0 && r.x1 < 600), "the placeholder alone: {:?}", bounds(&got));
    // The outline of a vertical type layer made with the same click and the method a Type Mask
    // starts with (#28616).
    let mut text = app_with(Tool::VerticalType, true);
    text.ui.tool_options.type_aa = "smooth".into();
    click(&mut text, AT.0, AT.1, Modifiers::NONE);
    let id = text.ui.text_edit.as_ref().unwrap().layer;
    commit(&mut text);
    text.run("type.createSelection", json!({"layer": id, "operation": "new"})).unwrap();
    assert!(got == selection(&text), "{:?}, not the type layer's {:?}", bounds(&got), bounds(&selection(&text)));
}

#[test]
fn with_the_placeholder_preference_off_the_mask_starts_empty() {
    let mut app = app_with(Tool::VerticalTypeMask, false);
    click(&mut app, AT.0, AT.1, Modifiers::NONE);
    assert!(app.ui.text_edit.as_ref().is_some_and(|ed| ed.mask), "typing a mask");
    assert_eq!(started(&app), (String::new(), (0, 0)), "a click");
    let mut app = app_with(Tool::VerticalTypeMask, false);
    drag(&mut app, [450.0, 100.0], [750.0, 300.0], Modifiers::NONE);
    assert_eq!(started(&app), (String::new(), (0, 0)), "a drag");
}
