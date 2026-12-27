//! Alt+Ctrl+V while type is being edited is Paste Text Attributes, not the filter that shares the key (#28244).
use std::{cell::Cell, rc::Rc};

use egui::{Key, Modifiers};
use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

use crate::shortcuts::TEXT_ATTRIBUTES_KEY_OWNER as FILTER;
use crate::state::{StyledTextClipboard, Tool};
use crate::{PhotocraftApp, Services};

#[test]
fn the_shared_key_pastes_text_attributes_only_while_type_is_edited() {
    let has_text = Rc::new(Cell::new(false));
    let probe = has_text.clone();
    let services = Services { clipboard_has_text: Some(Box::new(move || probe.get())), ..Services::default() };
    let (mut h, _transport) = crate::lifecycle_tests::app_harness(services, 1);
    let app = h.state_mut();
    app.ui.tool = Tool::Type;
    let layer = app.run("type.create", json!({"text": "Base", "size": 12, "x": 4, "y": 20})).unwrap()["layer"].as_u64().unwrap();
    let text = |app: &PhotocraftApp| match &app.session.active().unwrap().doc.layer(LayerId(layer)).unwrap().content {
        LayerContent::Text(t) => t.clone(),
        _ => panic!("the layer stays type"),
    };
    let underlined = |app: &PhotocraftApp| -> Vec<bool> { text(app).char_runs().iter().flat_map(|r| vec![r.style.underline; r.len]).collect() };
    let mut style = text(app).char_runs()[0].style.clone();
    style.underline = true;
    app.ui.styled_text_clipboard =
        Some(StyledTextClipboard { text: "Hi".into(), runs: vec![(2, style)], character_styles: Vec::new(), paragraph: None, resolution_dpi: 72.0 });
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "type.editText", json!({})).unwrap();
    h.run_steps(8);
    let ed = h.state_mut().ui.text_edit.as_mut().unwrap();
    (ed.anchor, ed.caret) = (0, 2);
    h.run_steps(2);
    let press = |h: &mut egui_kittest::Harness<'static, Box<PhotocraftApp>>| {
        crate::shortcut_dispatch::tests::tap(h, Key::V, Modifiers { command: true, alt: true, ..Modifiers::NONE });
    };
    // On macOS the menu bar would take the key first, so the filter's row has none while type is edited.
    let menu_has_key = |h: &mut egui_kittest::Harness<'static, Box<PhotocraftApp>>| {
        let ctx = h.ctx.clone();
        let bar = crate::menus::native_menu::laid_out(h.state_mut(), &ctx).bar;
        bar.items().into_iter().find(|item| item.command.id == FILTER).expect("the filter's row").shortcut.is_some()
    };
    let selection = |app: &PhotocraftApp| app.ui.text_edit.as_ref().map(|ed| (ed.anchor, ed.caret));

    assert!(!menu_has_key(&mut h));

    // An image is on the clipboard now: the text copied before is not pasted from, and no question opens.
    press(&mut h);
    assert_eq!(underlined(h.state()), [false; 4]);
    assert!(!h.state().dialog_open());
    assert_eq!(selection(h.state()), Some((0, 2)));

    has_text.set(true);
    press(&mut h);
    assert_eq!(text(h.state()).text, "Base");
    assert_eq!(underlined(h.state()), [true, true, false, false]);
    assert!(!h.state().dialog_open());
    assert_eq!(selection(h.state()), Some((0, 2)));

    // The document's mode greys the filter; the key still pastes and does not report the filter.
    std::sync::Arc::make_mut(h.state_mut().session.active_mut().unwrap().doc_mut()).mode = photocraft_doc::ColorMode::Indexed;
    h.run_steps(2);
    assert!(!crate::menus::is_enabled(h.state(), FILTER));
    let ed = h.state_mut().ui.text_edit.as_mut().unwrap();
    (ed.anchor, ed.caret) = (2, 4);
    press(&mut h);
    assert_eq!(underlined(h.state()), [true; 4]);
    assert!(!h.state().ui.status_error, "{}", h.state().ui.status);
    std::sync::Arc::make_mut(h.state_mut().session.active_mut().unwrap().doc_mut()).mode = photocraft_doc::ColorMode::Rgb;

    // Without an edit the key is the filter's, which asks to rasterize the type layer.
    crate::type_tool::commit(h.state_mut());
    h.run_steps(2);
    assert!(menu_has_key(&mut h));
    press(&mut h);
    assert!(h.state().dialog_open());
}
