//! #18338: the Type menu has one convert slot below Rasterize Type Layer whose label follows the
//! active type layer; both engine convert ids stay for automation.

use serde_json::json;

use super::*;

fn app(doc: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    if doc {
        app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
        app.sync_views();
    }
    app
}

/// The Type menu rows around Rasterize / convert / Warp as (id, label, enabled).
fn type_rows(app: &PhotocraftApp) -> Vec<(String, String, bool)> {
    menu_rows(app).into_iter().filter(|r| r.path == ["Type"]).map(|r| (r.command.id, r.label, r.enabled)).collect()
}

fn convert_slot(app: &PhotocraftApp) -> (String, String, bool) {
    type_rows(app).into_iter().find(|(id, _, _)| id == "type.convertTextShape").expect("Type convert slot")
}

#[test]
fn one_slot_sits_directly_below_rasterize_with_no_separator() {
    let a = app(true);
    let rows = type_rows(&a);
    let raster = rows.iter().position(|(id, _, _)| id == "type.rasterizeTypeLayer").expect("Rasterize");
    let convert = rows.iter().position(|(id, _, _)| id == "type.convertTextShape").expect("convert slot");
    assert_eq!(convert, raster + 1, "no separator between Rasterize and convert: {rows:?}");
    assert!(!rows.iter().any(|(id, _, _)| id == "type.convertToParagraphText" || id == "type.convertToPointText"), "{rows:?}");
}

#[test]
fn point_type_reads_convert_to_paragraph_and_runs_it() {
    let mut a = app(true);
    a.run("type.create", json!({"x": 10, "y": 30, "text": "Hi", "size": 20})).unwrap();
    let (id, label, enabled) = convert_slot(&a);
    assert_eq!((id.as_str(), label.as_str(), enabled), ("type.convertTextShape", "Convert to Paragraph Text", true));
    let ctx = a.ctx().clone();
    invoke(&mut a, &ctx, "type.convertTextShape", json!({})).unwrap();
    let st = a.session.active().unwrap();
    let layer = st.active_layer.and_then(|id| st.doc.layer(id)).unwrap();
    assert!(matches!(layer.content, photocraft_doc::LayerContent::Text(ref t) if matches!(t.shape, photocraft_doc::text::TextShape::Box { .. })));
}

#[test]
fn paragraph_type_reads_convert_to_point_and_runs_it() {
    let mut a = app(true);
    a.run("type.create", json!({"x": 10, "y": 30, "text": "Hi", "size": 20})).unwrap();
    a.run("type.convertToParagraphText", json!({})).unwrap();
    let (id, label, enabled) = convert_slot(&a);
    assert_eq!((id.as_str(), label.as_str(), enabled), ("type.convertTextShape", "Convert to Point Text", true));
    let ctx = a.ctx().clone();
    invoke(&mut a, &ctx, "type.convertTextShape", json!({})).unwrap();
    let st = a.session.active().unwrap();
    let layer = st.active_layer.and_then(|id| st.doc.layer(id)).unwrap();
    assert!(matches!(layer.content, photocraft_doc::LayerContent::Text(ref t) if matches!(t.shape, photocraft_doc::text::TextShape::Point)));
}

/// #27881: the slot is judged on the selection, so an active pixel layer does not grey it, and it converts every
/// selected type layer.
#[test]
fn the_slot_converts_every_selected_type_layer_beside_an_active_pixel_layer() {
    let mut a = app(true);
    let mut ids = vec![];
    for y in [20, 40] {
        ids.push(a.run("type.create", json!({"x": 10, "y": y, "text": "Hi", "size": 12})).unwrap()["layer"].clone());
    }
    let pixels = a.run("layer.new.layer", json!({})).unwrap()["layer"].clone();
    a.run("layer.select", json!({"layers": [ids[0], ids[1], pixels]})).unwrap();
    let st = a.session.active().unwrap();
    assert_eq!(st.active_layer.map(|id| json!(id.0)), Some(pixels), "the pixel layer is the active one");
    for id in ["type.convertToShape", "type.rasterizeTypeLayer"] {
        assert!(is_enabled(&a, id), "{id}");
    }
    assert!(!is_enabled(&a, "type.createWorkPath"), "two type layers have no single outline source");
    assert_eq!((convert_slot(&a).1.as_str(), convert_slot(&a).2), ("Convert to Paragraph Text", true));
    let ctx = a.ctx().clone();
    invoke(&mut a, &ctx, "type.convertTextShape", json!({})).unwrap();
    let doc = &a.session.active().unwrap().doc;
    for id in &ids {
        let layer = doc.layer(photocraft_doc::LayerId(id.as_u64().unwrap())).unwrap();
        assert!(matches!(&layer.content, photocraft_doc::LayerContent::Text(t) if matches!(t.shape, photocraft_doc::text::TextShape::Box { .. })));
    }
    assert_eq!(convert_slot(&a).1, "Convert to Point Text", "the label follows the converted layers");
}

#[test]
fn non_text_keeps_the_last_type_layers_label_greyed() {
    let mut a = app(true);
    a.run("type.create", json!({"x": 10, "y": 30, "text": "Hi", "size": 20})).unwrap();
    a.run("type.convertToParagraphText", json!({})).unwrap();
    assert_eq!(convert_slot(&a).1, "Convert to Point Text");
    a.run("layer.new.layer", json!({})).unwrap();
    let (id, label, enabled) = convert_slot(&a);
    assert_eq!((id.as_str(), label.as_str(), enabled), ("type.convertTextShape", "Convert to Point Text", false));
}

#[test]
fn the_greyed_label_follows_its_own_documents_type_layer() {
    let mut a = app(true);
    a.run("type.create", json!({"x": 10, "y": 30, "text": "Hi", "size": 20})).unwrap();
    a.run("type.convertToParagraphText", json!({})).unwrap();
    a.run("layer.new.layer", json!({})).unwrap();
    a.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    assert_eq!(convert_slot(&a).1, "Convert to Paragraph Text", "another document's type layer named the row");
    let ctx = a.ctx().clone();
    invoke(&mut a, &ctx, "window.document.0", json!({})).unwrap();
    assert_eq!(convert_slot(&a).1, "Convert to Point Text");
}

/// #27912: Lock All greys the rows that would change the type layer, and leaves Create Work Path live.
#[test]
fn lock_all_greys_the_convert_and_rasterize_rows() {
    let mut a = app(true);
    a.run("type.create", json!({"x": 10, "y": 30, "text": "Hi", "size": 20})).unwrap();
    let enabled = |a: &PhotocraftApp, id: &str| type_rows(a).into_iter().find(|r| r.0 == id).unwrap_or_else(|| panic!("no row {id}")).2;
    for paragraph in [false, true] {
        if paragraph {
            a.run("type.convertToParagraphText", json!({})).unwrap();
        }
        let label = convert_slot(&a).1;
        for locked in [true, false] {
            a.run("layer.setProps", json!({"locks": {"all": locked}})).unwrap();
            for id in ["type.convertToShape", "type.rasterizeTypeLayer", "type.convertTextShape"] {
                assert_eq!(enabled(&a, id), !locked, "{id}, Lock All {locked}, paragraph {paragraph}");
            }
            assert!(enabled(&a, "type.createWorkPath"));
            assert_eq!(convert_slot(&a).1, label, "the lock keeps the row's label");
        }
    }
}

#[test]
fn a_running_job_greys_the_slot() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let mut a = app(true);
    a.run("type.create", json!({"x": 10, "y": 30, "text": "Hi", "size": 20})).unwrap();
    let open = Arc::new(AtomicBool::new(false));
    let gate = Arc::clone(&open);
    a.session
        .start_job(
            "test.slow",
            json!({}),
            "Slow",
            true,
            move |ctx| {
                while !gate.load(Ordering::Relaxed) {
                    ctx.check()?;
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                Ok(())
            },
            |_, ()| Ok(json!({})),
        )
        .unwrap();
    let enabled = convert_slot(&a).2;
    open.store(true, Ordering::Relaxed);
    assert!(!enabled, "the slot looks live but its command is refused while the job runs");
}

#[test]
fn no_document_reads_convert_to_paragraph_greyed() {
    let a = app(false);
    let (id, label, enabled) = convert_slot(&a);
    assert_eq!((id.as_str(), label.as_str(), enabled), ("type.convertTextShape", "Convert to Paragraph Text", false));
}

const CONVERT_IDS: [&str; 3] = ["type.convertTextShape", "type.convertToParagraphText", "type.convertToPointText"];

fn listed_convert_ids(a: &PhotocraftApp) -> Vec<String> {
    crate::prefs_ui::shortcuts::dialog_keymap(a)
        .catalog()
        .iter()
        .filter(|def| crate::prefs_ui::shortcuts::listed_in_dialog(def))
        .map(|def| def.command.id.clone())
        .filter(|id| CONVERT_IDS.contains(&id.as_str()))
        .collect()
}

/// The Keyboard Shortcuts dialog lists one convert entry, the toggle, while no key is saved on the engine commands; the
/// runtime catalog still holds both, so a saved key keeps working.
#[test]
fn the_keyboard_shortcuts_dialog_lists_one_convert_entry() {
    let a = app(true);
    assert_eq!(listed_convert_ids(&a), ["type.convertTextShape"]);
    let runtime: Vec<String> =
        crate::shortcut_dispatch::command_rows(&a).into_iter().map(|def| def.command.id).filter(|id| CONVERT_IDS.contains(&id.as_str())).collect();
    assert!(runtime.contains(&"type.convertToParagraphText".to_owned()) && runtime.contains(&"type.convertToPointText".to_owned()), "{runtime:?}");
    // The startup offer's import plans over the draft keymap, which keeps both.
    let draft: Vec<String> = crate::prefs_ui::shortcuts::draft_keymap(&a)
        .catalog()
        .iter()
        .map(|def| def.command.id.clone())
        .filter(|id| CONVERT_IDS.contains(&id.as_str()))
        .collect();
    assert!(draft.contains(&"type.convertToParagraphText".to_owned()) && draft.contains(&"type.convertToPointText".to_owned()), "{draft:?}");
}

/// A `.kys` set reviewed in the open dialog binds its keys for the engine convert commands the list hides (#25224).
#[test]
fn the_dialogs_import_binds_the_hidden_engine_convert_commands() {
    use craft::keymap::import::kys;
    let mut a = app(true);
    crate::prefs_ui::open_shortcuts(&mut a, 0);
    let set = "<photoshop-keyboard-shortcuts version=\"4\">\
        <command kind=\"static\" name=\"Convert to Paragraph Text\"><shortcut>Ctrl+Shift+F9</shortcut></command>\
        <command kind=\"static\" name=\"Convert to Point Text\"><shortcut>Ctrl+Shift+F10</shortcut></command>\
        </photoshop-keyboard-shortcuts>";
    // The keymap the dialog's Import reviews the set over.
    let keymap = &a.prefs_rt.shortcuts.as_ref().expect("the dialog is open").keymap;
    let plan = craft::keymap::plan(&kys::read(set).unwrap(), keymap, &crate::prefs_ui::shortcuts::import_options(&Default::default()));
    let bound: Vec<&str> = plan.commands.iter().filter(|p| !p.bindings.is_empty()).map(|p| p.command.id.as_str()).collect();
    assert!(bound.contains(&"type.convertToParagraphText") && bound.contains(&"type.convertToPointText"), "{bound:?} / {:?}", plan.report.unmatched);
}

/// An empty saved entry (a key another command took over) is no key: the engine convert command stays out of the list.
#[test]
fn an_empty_saved_entry_does_not_list_an_engine_convert_command() {
    let mut a = app(true);
    a.session.edit_prefs(|p| {
        p.shortcuts.insert("type.convertToPointText".into(), String::new());
    });
    assert_eq!(listed_convert_ids(&a), ["type.convertTextShape"]);
}

/// A key saved on an engine convert command shows its row in the dialog, so the key can be seen and cleared.
#[test]
fn a_saved_key_on_an_engine_convert_command_keeps_its_row_in_the_dialog() {
    let mut a = app(true);
    a.session.edit_prefs(|p| {
        p.shortcuts.insert("type.convertToPointText".into(), "Cmd+Shift+F10".into());
    });
    let ids = listed_convert_ids(&a);
    assert!(ids.contains(&"type.convertToPointText".to_owned()), "{ids:?}");
    assert!(!ids.contains(&"type.convertToParagraphText".to_owned()), "{ids:?}");
}

/// Keys saved before the two commands left the dialog's list still run them.
#[test]
fn keys_saved_for_the_engine_convert_commands_still_convert() {
    use egui::{Key, Modifiers};
    let shape = |h: &egui_kittest::Harness<'_, Box<PhotocraftApp>>| {
        let st = h.state().session.active().unwrap();
        match &st.active_layer.and_then(|id| st.doc.layer(id)).unwrap().content {
            photocraft_doc::LayerContent::Text(t) => matches!(t.shape, photocraft_doc::text::TextShape::Box { .. }),
            other => panic!("not a type layer: {other:?}"),
        }
    };
    let mut a = app(true);
    a.run("type.create", json!({"x": 10, "y": 30, "text": "Hi", "size": 20})).unwrap();
    a.session.edit_prefs(|p| {
        p.shortcuts.insert("type.convertToParagraphText".into(), "Cmd+Shift+F9".into());
        p.shortcuts.insert("type.convertToPointText".into(), "Cmd+Shift+F10".into());
    });
    let mut h = crate::input::shortcut_dispatch::tests::app_harness(a);
    h.hover_at(h.state().last_canvas_rect.center());
    h.run_steps(2);
    assert!(!shape(&h), "starts as point text");
    crate::input::shortcut_dispatch::tests::tap(&mut h, Key::F9, Modifiers::COMMAND | Modifiers::SHIFT);
    assert!(shape(&h), "the key saved for Convert to Paragraph Text ran it");
    crate::input::shortcut_dispatch::tests::tap(&mut h, Key::F10, Modifiers::COMMAND | Modifiers::SHIFT);
    assert!(!shape(&h), "the key saved for Convert to Point Text ran it");
}

/// A pending Crop greys the slot, as it greys the Type menu; cancelling frees it again.
#[test]
fn a_pending_crop_greys_the_convert_slot() {
    use crate::canvas::{ToolEvent, tool_event};
    let mut a = app(true);
    a.run("type.create", json!({"x": 10, "y": 30, "text": "Hi", "size": 20})).unwrap();
    assert!(convert_slot(&a).2 && is_enabled(&a, "type.convertTextShape"));
    a.ui.tool = crate::state::Tool::Crop;
    a.ui.extras.snap = false;
    crate::canvas::testing::frame(&mut a);
    // Draws a frame from inside the default one. A handle drag moves the view with the frame, so its release at the same
    // document point would be back at the press on screen.
    for e in [
        ToolEvent::Move { x: 20.0, y: 15.0, pressure: 1.0 },
        ToolEvent::Down { x: 20.0, y: 15.0, pressure: 1.0 },
        ToolEvent::Move { x: 40.0, y: 30.0, pressure: 1.0 },
        ToolEvent::Up { x: 40.0, y: 30.0 },
    ] {
        tool_event(&mut a, e, egui::Modifiers::NONE);
    }
    assert!(crate::crop_ui::pending(&a), "the drag left a pending crop");
    assert!(!convert_slot(&a).2, "the menu row is greyed");
    assert!(!is_enabled(&a, "type.convertTextShape"), "and so is its shortcut");
    assert!(!is_enabled(&a, "type.convertToParagraphText"), "as the engine command it runs is");
}

#[test]
fn the_keyboard_shortcuts_catalog_has_one_toggle_entry() {
    let catalog: Vec<_> = crate::menu_catalog::CATALOG
        .iter()
        .filter(|c| matches!(c.3, "type.convertTextShape" | "type.convertToParagraphText" | "type.convertToPointText"))
        .collect();
    assert_eq!(catalog.len(), 1, "{catalog:?}");
    assert_eq!(catalog[0].1, "Convert Point and Paragraph Text");
    assert_eq!(catalog[0].3, "type.convertTextShape");
    assert!(catalog[0].2.is_none());
}

/// The slot must re-enter the shared dispatch with the engine id, so a guard on that id (such as the Point Text
/// overflow warning) applies to the menu row too; a direct `app.run` would skip it.
#[test]
fn the_slot_dispatches_the_engine_id_through_the_shared_path() {
    for (setup_paragraph, engine) in [(false, "type.convertToParagraphText"), (true, "type.convertToPointText")] {
        let mut a = app(true);
        a.run("type.create", json!({"x": 10, "y": 30, "text": "Hi", "size": 20})).unwrap();
        if setup_paragraph {
            a.run("type.convertToParagraphText", json!({})).unwrap();
        }
        let ctx = a.ctx().clone();
        super::invoke::DISPATCHED.with(|log| log.borrow_mut().clear());
        invoke(&mut a, &ctx, "type.convertTextShape", json!({})).unwrap();
        let log = super::invoke::DISPATCHED.with(|log| log.borrow().clone());
        assert_eq!(log, ["type.convertTextShape", engine], "the slot did not re-enter the shared dispatch: {log:?}");
    }
}
