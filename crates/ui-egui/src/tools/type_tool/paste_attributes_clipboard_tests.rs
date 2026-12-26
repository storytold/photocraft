//! Paste Text Attributes follows what is on the clipboard now, not the style of an earlier copy (#28245).
use std::{cell::RefCell, rc::Rc};

use craft::text::ui::editor::TextSelection;
use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

use crate::canvas_tool_menu::{self, MenuKind, PASTE_TEXT_ATTRIBUTES};
use crate::state::Tool;
use crate::{PhotocraftApp, Services};

/// The system clipboard: its text, and whether the Type editor's own copy put it there.
struct Os {
    text: Option<&'static str>,
    owned: bool,
}

struct Clipboard(Rc<RefCell<Os>>);

impl crate::TypeClipboard for Clipboard {
    fn copy(&mut self, _: &str) -> bool {
        true
    }
    fn owns_paste(&mut self) -> bool {
        self.0.borrow().owned
    }
}

fn runs(app: &PhotocraftApp, layer: u64) -> Vec<photocraft_doc::text::TextRun> {
    match &app.session.active().unwrap().doc.layer(LayerId(layer)).unwrap().content {
        LayerContent::Text(t) => t.char_runs(),
        _ => panic!("expected a type layer"),
    }
}

#[test]
fn paste_text_attributes_follows_the_current_clipboard() {
    let os = Rc::new(RefCell::new(Os { text: Some("Hi"), owned: true }));
    let (probe, read) = (os.clone(), os.clone());
    let services = Services {
        type_clipboard: Some(Box::new(Clipboard(os.clone()))),
        clipboard_has_text: Some(Box::new(move || probe.borrow().text.is_some())),
        clipboard_get_text: Some(Box::new(move || Ok(read.borrow().text.map(str::to_owned)))),
        ..Services::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 240, "height": 120})).unwrap();
    app.ui.tool = Tool::Type;
    let layer = app.run("type.create", json!({"text": "Hi there", "size": 20, "x": 10, "y": 50})).unwrap()["layer"].as_u64().unwrap();
    app.run("type.setStyle", json!({"layer": layer, "range": [0, 2], "underline": true})).unwrap();
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "type.editText", json!({})).unwrap();

    // Each round copies the underlined "Hi", then the clipboard changes to the given state before the pick on "there".
    // Text from elsewhere counts as such even when its characters are the copy's.
    for (text, owned, enabled, applies) in
        [(Some("other"), false, true, false), (Some("Hi"), false, true, false), (None, false, false, false), (Some("Hi"), true, true, true)]
    {
        let case = format!("clipboard {text:?}, owned {owned}");
        super::remember_selection(&mut app, TextSelection::new(0, 2));
        *os.borrow_mut() = Os { text, owned };
        crate::menus::forget_clipboard_kinds(&ctx);
        let before = runs(&app, layer);
        let ed = app.ui.text_edit.as_mut().unwrap();
        (ed.anchor, ed.caret) = (3, 8);
        assert!(canvas_tool_menu::open(&mut app, Tool::Type, MenuKind::TypeEdit { spelling: None }, egui::pos2(300.0, 300.0), [150.0, 100.0], None));
        let menu = app.ui.canvas_tool_menu.clone().unwrap();
        assert_eq!(canvas_tool_menu::available(&app, &menu, PASTE_TEXT_ATTRIBUTES), enabled, "{case}: enabled");
        if enabled {
            canvas_tool_menu::choose(&mut app, &ctx, PASTE_TEXT_ATTRIBUTES);
        }
        let after = runs(&app, layer);
        if applies {
            assert!(after.last().unwrap().style.underline, "{case}: the copied style applies");
        } else {
            assert_eq!(format!("{after:?}"), format!("{before:?}"), "{case}: no attribute changes");
        }
    }
}
