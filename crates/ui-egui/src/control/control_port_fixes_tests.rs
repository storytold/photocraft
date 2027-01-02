//! Control port fixes from the agent test run of 18 Dec 2026: `app.save` with a Free Transform box open (#26171),
//! `engine.commands {filter}` (#26174), `ui.menu.invoke` on a greyed item (#26187) and the `AltLeft` tap (#26189).

use std::cell::RefCell;
use std::rc::Rc;

use super::*;

fn call(app: &mut PhotocraftApp, ctx: &egui::Context, method: &str, params: Value) -> Value {
    let (req, _rx) = ControlRequest::new(method, params);
    match handle(app, ctx, &req) {
        Reply::Done(v) => v,
        _ => panic!("{method}: expected an immediate reply"),
    }
}

/// A 64 × 64 document with a red square on its own layer, whose automation saves are recorded in the returned list.
fn app_writing_to(written: &Rc<RefCell<Vec<String>>>) -> Box<PhotocraftApp> {
    let w = written.clone();
    let services = crate::Services {
        export: Some(Box::new(|_: &photocraft_doc::Document, _: &str, _: &crate::ExportSettings| Ok((b"out".to_vec(), Vec::new())))),
        automation_write: Some(Box::new(move |path: &str, _: &[u8]| {
            w.borrow_mut().push(path.to_string());
            Ok(())
        })),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 64, "height": 64, "background": "white"})).unwrap();
    app.sync_views();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("select.rect", json!({"x": 8, "y": 8, "width": 16, "height": 16})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#ff0000"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app
}

/// #26171: with a scale or a flip pending in the box, `app.save` (which MCP `doc_save` and `doc_export` use in the window)
/// is refused as the menu's Save is over automation (#24995), writes nothing and leaves the box and the document as they
/// were. Once the box is applied the same save writes the file.
#[test]
fn app_save_refuses_a_pending_free_transform() {
    for change in ["scale", "flip"] {
        let written: Rc<RefCell<Vec<String>>> = Rc::default();
        let mut app = app_writing_to(&written);
        let ctx = app.ctx().clone();
        assert_eq!(call(&mut app, &ctx, "ui.menu.invoke", json!({"id": "edit.freeTransform"}))["ok"], true, "{change}");
        if change == "scale" {
            app.ui.transform.as_mut().unwrap().edit_box(|b| *b = b.scaled_about_pivot(2.0, 2.0));
        } else {
            assert_eq!(call(&mut app, &ctx, "ui.menu.invoke", json!({"id": "edit.transform.flipHorizontal"}))["ok"], true, "{change}");
        }
        let (doc, revision) = {
            let st = app.session.active().unwrap();
            (st.doc.clone(), st.revision)
        };
        for path in ["ft.psd", "ft.png"] {
            let r = call(&mut app, &ctx, "app.save", json!({"path": path}));
            assert_eq!(r["ok"], false, "{change} {path}: {r}");
            assert!(r["error"].as_str().unwrap().contains("Commit or cancel the transform first"), "{change} {path}: {r}");
        }
        assert!(written.borrow().is_empty(), "{change}: nothing was written");
        assert!(app.ui.transform.is_some(), "{change}: the box stays open");
        let st = app.session.active().unwrap();
        assert!(std::sync::Arc::ptr_eq(&st.doc, &doc) && st.revision == revision, "{change}: the document is unchanged");
        assert!(st.path.is_none(), "{change}: the document is not marked saved anywhere");

        crate::transform_tool::commit(&mut app);
        assert!(app.ui.transform.is_none(), "{change}: the box was applied");
        let r = call(&mut app, &ctx, "app.save", json!({"path": "ft.psd"}));
        assert_eq!(r["ok"], true, "{change}: {r}");
        assert_eq!(*written.borrow(), ["ft.psd"], "{change}");
    }
}

/// #31009: `app.save` of a protected PDF is refused over the document's own file, as the dialog, a script's Save As and
/// the headless save refuse it (PhotoCraft can't read the result back, so Revert would fail). To another path it writes a
/// copy: the document keeps its file, and the reply says the passwords are not recorded.
#[test]
fn app_save_refuses_a_protected_pdf_over_the_documents_own_file() {
    let written: Rc<RefCell<Vec<String>>> = Rc::default();
    let mut app = app_writing_to(&written);
    let ctx = app.ctx().clone();
    app.session.active_mut().unwrap().path = Some("own.pdf".into());
    let r = call(&mut app, &ctx, "app.save", json!({"path": "own.pdf", "pdfOpenPassword": "hunter2"}));
    assert_eq!(r["ok"], false, "{r}");
    assert!(r["error"].as_str().unwrap().contains("own file") && !r.to_string().contains("hunter2"), "{r}");
    assert!(written.borrow().is_empty(), "nothing was written");
    let r = call(&mut app, &ctx, "app.save", json!({"path": "copy.pdf", "pdfOpenPassword": "hunter2"}));
    assert_eq!(r["ok"], true, "{r}");
    assert!(r["result"]["warnings"].as_array().unwrap().iter().any(|w| w == photocraft_engine::file_cmds::pdf_security::NOT_RECORDED), "{r}");
    assert_eq!(*written.borrow(), ["copy.pdf"]);
    assert_eq!(app.session.active().unwrap().path.as_deref(), Some("own.pdf"), "the copy did not become the document's file");
}

/// #31009: under a write root the document's file is the resolved location, so a request path spelled relative to the
/// root is refused when it lands on the document's own file.
#[test]
fn app_save_refuses_a_protected_pdf_that_lands_on_the_documents_own_file_under_a_write_root() {
    let written: Rc<RefCell<Vec<String>>> = Rc::default();
    let w = written.clone();
    let services = crate::Services {
        export: Some(Box::new(|_: &photocraft_doc::Document, _: &str, _: &crate::ExportSettings| Ok((b"out".to_vec(), Vec::new())))),
        automation_write: Some(Box::new(move |path: &str, _: &[u8]| {
            w.borrow_mut().push(path.to_string());
            Ok(())
        })),
        automation_write_location: Some(Box::new(|path: &str| Some(format!("/write-root/{path}")))),
        ..Default::default()
    };
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), services);
    app.run("file.new", json!({"width": 8, "height": 8})).unwrap();
    let ctx = app.ctx().clone();
    app.session.active_mut().unwrap().path = Some("/write-root/own.pdf".into());
    let r = call(&mut app, &ctx, "app.save", json!({"path": "own.pdf", "pdfOpenPassword": "hunter2"}));
    assert_eq!(r["ok"], false, "{r}");
    assert!(r["error"].as_str().unwrap().contains("own file") && !r.to_string().contains("hunter2"), "{r}");
    assert!(written.borrow().is_empty(), "nothing was written");
    let r = call(&mut app, &ctx, "app.save", json!({"path": "copy.pdf", "pdfOpenPassword": "hunter2"}));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(app.session.active().unwrap().path.as_deref(), Some("/write-root/own.pdf"));
}

/// #26174: the desktop port's `engine.commands` takes `filter` as headless `serve` does: only matching rows, by id,
/// label or keywords and ignoring case; no filter lists them all.
#[test]
fn engine_commands_takes_the_filter() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    let rows = |reply: Value| reply["result"].as_array().cloned().unwrap_or_else(|| panic!("a list: {reply}"));
    let all = rows(call(&mut app, &ctx, "engine.commands", json!({})));
    for filter in ["paint.gradient", "BLUR"] {
        let some = rows(call(&mut app, &ctx, "engine.commands", json!({"filter": filter})));
        assert!(!some.is_empty() && some.len() < all.len(), "{filter}: {} of {}", some.len(), all.len());
        assert!(some.iter().all(|row| photocraft_engine::commands::list_entry_matches(row, filter)), "{filter}");
    }
    assert!(rows(call(&mut app, &ctx, "engine.commands", json!({"filter": "no-such-command-anywhere"}))).is_empty());
}

/// #26187: a bare `ui.menu.invoke` on an item `ui.menu.list` reports greyed is refused with the reason and opens no
/// dialog (Exposure in Indexed Color and CMYK, Channel Mixer in Indexed Color); an item the menu leaves on still opens
/// its dialog (both in RGB, Levels in CMYK).
#[test]
fn menu_invoke_refuses_an_item_the_menu_greys() {
    let cases = [
        ("image.mode.indexedColor", "image.adjustments.exposure", false),
        ("image.mode.cmyk", "image.adjustments.exposure", false),
        ("image.mode.indexedColor", "image.adjustments.channelMixer", false),
        ("image.mode.cmyk", "image.adjustments.levels", true),
        ("", "image.adjustments.exposure", true),
        ("", "image.adjustments.channelMixer", true),
    ];
    for (mode, id, enabled) in cases {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let ctx = app.ctx().clone();
        app.run("file.new", json!({"width": 100, "height": 100})).unwrap();
        if !mode.is_empty() {
            app.run(mode, json!({})).unwrap();
        }
        let list = call(&mut app, &ctx, "ui.menu.list", json!({}));
        let row = list["result"].as_array().unwrap().iter().find(|row| row["id"] == id).cloned().unwrap_or_else(|| panic!("{id} is listed"));
        assert_eq!(row["enabled"], enabled, "{mode} {id}: {row}");
        let r = call(&mut app, &ctx, "ui.menu.invoke", json!({"id": id}));
        if enabled {
            assert_eq!(r["ok"], true, "{mode} {id}: {r}");
            assert!(app.dialog_open(), "{mode} {id}: an enabled item opens its dialog");
        } else {
            assert_eq!(r["ok"], false, "{mode} {id}: {r}");
            assert_eq!(r["errorCode"], "command_disabled", "{mode} {id}: {r}");
            assert!(r["error"].as_str().is_some_and(|e| !e.is_empty()), "{mode} {id}: the reason is given: {r}");
            assert!(!app.dialog_open(), "{mode} {id}: no dialog that can only fail");
        }
    }
}

/// #26189: `ui.key {key: "AltLeft"}` is the documented lone Alt tap that puts the keyboard on the menu bar, as F10 does;
/// with another field it is refused, since a held Alt is the `alt` flag of another key.
#[test]
fn alt_left_taps_alt_onto_the_menu_bar() {
    for key in ["AltLeft", "AltRight"] {
        let (mut h, transport) = crate::lifecycle_tests::app_harness(crate::Services::default(), 1);
        crate::canvas::testing::not_a_mac(&h.ctx);
        assert!(!craft::ui::menu::bar::is_focused(&h.ctx), "{key}: the bar starts without the keyboard");
        let reply = crate::lifecycle_tests::answered(&mut h, &transport, "ui.key", json!({"key": key}));
        assert_eq!(reply["ok"], true, "{key}: {reply}");
        h.run_steps(2);
        assert!(craft::ui::menu::bar::is_focused(&h.ctx), "{key}: the keyboard is on the menu bar");
        let held = crate::lifecycle_tests::answered(&mut h, &transport, "ui.key", json!({"key": key, "hold": true}));
        assert_eq!(held["ok"], false, "{key}: {held}");
    }
}

/// `agents.settings` answers with the agent folders the window applies now, a Preferences change
/// included before any save: `mcp` checks them against its roots (#26173), not the saved file.
#[test]
fn agents_settings_answer_the_folders_the_window_applies() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    app.run("prefs.set", json!({"values": {"integrations.readRoot": "/work", "integrations.writeRoot": "/out"}})).unwrap();
    let reply = call(&mut app, &ctx, "agents.settings", json!({}));
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!((reply["result"]["readRoot"].as_str(), reply["result"]["writeRoot"].as_str()), (Some("/work"), Some("/out")), "{reply}");
}
