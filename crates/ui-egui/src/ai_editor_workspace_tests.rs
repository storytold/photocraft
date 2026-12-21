//! #16851: full-window local workspace input, document lifetime and close decisions.
use crate::PhotocraftApp;
use egui::{Event, Key, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;
use std::sync::Arc;

type H = Harness<'static, Box<PhotocraftApp>>;
fn harness(document: bool) -> H {
    harness_with_services(document, crate::Services::default())
}
fn harness_with_services(document: bool, services: crate::Services) -> H {
    let mut session = photocraft_engine::Session::new();
    if document {
        session.execute("file.new", json!({"name":"Synthetic source","width":400,"height":300,"background":"#b04060"})).unwrap();
    }
    let mut h = Harness::builder().with_size(egui::vec2(1400.0, 950.0)).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, crate::theme::AppTheme::pro());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), session, services)
    });
    h.run_steps(6);
    h
}
fn enter(h: &mut H) {
    h.get_by_label("Image workspace").click();
    h.run_steps(6);
    assert!(h.state().session.image_workspace_active());
}
fn corners(h: &H) -> [egui::Pos2; 4] {
    h.ctx.data(|data| data.get_temp(egui::Id::unique("image-workspace-painted-corners"))).expect("actual crop overlay corners")
}
fn pointer(h: &mut H, point: egui::Pos2, down: bool) {
    h.event(Event::PointerButton { pos: point, button: PointerButton::Primary, pressed: down, modifiers: Modifiers::NONE });
}

fn workspace_inspect(h: &mut H) -> serde_json::Value {
    let ctx = h.ctx.clone();
    let (request, _rx) = crate::control::ControlRequest::new("ui.inspect", serde_json::Value::Null);
    let crate::control::Reply::Done(reply) = crate::control::handle(h.state_mut(), &ctx, &request) else {
        panic!("read-only workspace inspection must complete synchronously");
    };
    assert_eq!(reply["ok"], true);
    reply["result"]["imageWorkspace"].clone()
}

#[test]
fn entry_and_unedited_return_restore_chrome_and_preserve_source() {
    let mut h = harness(true);
    let source = h.state().session.active().unwrap().doc.clone();
    let history = h.state().session.active().unwrap().history.past_len();
    let panels = h.state().ui.panels.clone();
    let before = workspace_inspect(&mut h);
    assert_eq!(before["active"], false);
    assert!(before["image"].is_null());
    enter(&mut h);
    let entered = workspace_inspect(&mut h);
    assert_eq!(entered["active"], true);
    assert_eq!(entered["dirty"], false);
    assert_eq!(entered["publishing"], false);
    assert_eq!(entered["image"]["width"], 400);
    assert_eq!(entered["image"]["height"], 300);
    assert_eq!(entered["versionCount"], 1);
    assert_eq!(entered["selectedVersion"], 0);
    assert_eq!(entered["crop"], json!([0.0, 0.0, 400.0, 300.0]));

    assert!(h.query_by_label("Return to document").is_some());
    assert!(h.query_all_by_label_contains("Move Tool").next().is_none());
    assert!(h.query_by_label("Create a new layer").is_none());
    assert_eq!(h.state().ui.panels, panels, "entry never rewrites saved layout");
    h.get_by_label("Return to document").click();
    h.run_steps(6);
    assert!(!h.state().session.image_workspace_active());
    let returned = workspace_inspect(&mut h);
    assert_eq!(returned["active"], false);
    assert_eq!(returned["dirty"], false);
    assert_eq!(returned["image"], entered["image"]);
    assert!(Arc::ptr_eq(&source, &h.state().session.active().unwrap().doc));
    assert_eq!(h.state().session.active().unwrap().history.past_len(), history);
    assert_eq!(h.state().ui.panels, panels);
    assert!(h.query_all_by_label_contains("Move Tool").next().is_some());
}

#[test]
fn a_real_width_field_then_apply_and_return_is_one_source_step() {
    let mut h = harness(true);
    let source = h.state().session.active().unwrap().doc.clone();
    let history = h.state().session.active().unwrap().history.past_len();
    enter(&mut h);
    h.get_all_by_label("Width").find(|node| node.accesskit_node().role() != egui::accesskit::Role::Button).expect("editable width").click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.get_all_by_label("Width").find(|node| node.accesskit_node().role() != egui::accesskit::Role::Button).expect("editable width").type_text("250");
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert!(Arc::ptr_eq(&source, &h.state().session.active().unwrap().doc));
    h.get_by_label("Apply crop").click();
    h.run_steps(5);
    assert_eq!(h.state().session.image_workspace_document().unwrap().size.width, 250);
    assert!(Arc::ptr_eq(&source, &h.state().session.active().unwrap().doc));
    h.get_by_label("Return to document").click();
    h.run_steps(6);
    let state = h.state().session.active().unwrap();
    assert_eq!(state.doc.id, source.id);
    assert_eq!(state.history.past_len(), history + 1);
    let layer = state.doc.layer(state.active_layer.unwrap()).unwrap();
    assert!(matches!(&layer.content, photocraft_doc::LayerContent::Smart(_)));
}

#[test]
fn a_first_move_beyond_slop_resizes_the_pressed_corner_in_multiple_frames() {
    let mut h = harness(true);
    enter(&mut h);
    let before = corners(&h);
    let from = before[2];
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    pointer(&mut h, from, true);
    h.run_steps(1);
    let first = from - egui::vec2(90.0, 60.0);
    h.event(Event::PointerMoved(first));
    h.run_steps(2);
    let middle = h.state().ui.image_workspace.crop;
    assert!(middle[2] < 400.0 && middle[3] < 300.0, "a corner press remains a resize beyond handle reach: {middle:?}");
    let last = from - egui::vec2(130.0, 90.0);
    h.event(Event::PointerMoved(last));
    h.run_steps(2);
    pointer(&mut h, last, false);
    h.run_steps(4);
    let after = corners(&h);
    assert!(after[0].distance(before[0]) < 0.5, "opposite corner stays fixed");
    let final_frame = h.state().ui.image_workspace.crop;
    assert!(final_frame[2] < middle[2] && final_frame[3] < middle[3], "travel is measured from press, not only last increment");
    assert_eq!(h.state().session.active().unwrap().doc.size.width, 400, "frame edits are local until Apply");
}

#[test]
fn a_coalesced_corner_press_move_release_keeps_the_resize_owner() {
    let mut h = harness(true);
    enter(&mut h);
    let before = corners(&h);
    let from = before[2];
    let to = from - egui::vec2(95.0, 70.0);
    h.event(Event::PointerMoved(from));
    pointer(&mut h, from, true);
    h.event(Event::PointerMoved(to));
    pointer(&mut h, to, false);
    // Genuine one-queue envelope. Empty frames drain the framework's deferred drag/release.
    h.run_steps(8);
    let frame = h.state().ui.image_workspace.crop;
    assert!(frame[2] < 400.0 && frame[3] < 300.0, "{frame:?}");
    assert!(corners(&h)[0].distance(before[0]) < 0.5, "opposite corner remains fixed");
}

#[test]
fn native_zoom_keys_only_change_the_workspace_view() {
    let mut h = harness(true);
    enter(&mut h);
    let source_views = h.state().ui.views.clone();
    h.key_press_modifiers(Modifiers::COMMAND, Key::Num1);
    h.run_steps(4);
    assert!((h.state().ui.image_workspace.view.device_zoom() - 1.0).abs() < 1e-6);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Num2);
    h.run_steps(4);
    assert!((h.state().ui.image_workspace.view.device_zoom() - 2.0).abs() < 1e-6);
    assert_eq!(h.state().ui.views, source_views);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Num0);
    h.run_steps(4);
    assert!((h.state().ui.image_workspace.view.device_zoom() - 2.0).abs() < 1e-6);
    assert_eq!(h.state().ui.views, source_views);
}

#[test]
fn close_all_then_cancel_keeps_local_result_and_source_untouched() {
    let mut h = harness(true);
    enter(&mut h);
    let source = h.state().session.active().unwrap().doc.clone();
    let history = h.state().session.active().unwrap().history.past_len();
    h.get_by_label("Turn right").click();
    h.run_steps(4);
    let local = h.state().session.image_workspace_document().unwrap().clone();
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "file.closeAll", json!({})).unwrap();
    h.run_steps(4);
    assert!(Arc::ptr_eq(&source, &h.state().session.active().unwrap().doc));
    h.key_press(Key::Escape);
    h.run_steps(5);
    assert!(h.state().session.image_workspace_active());
    assert!(Arc::ptr_eq(&local, h.state().session.image_workspace_document().unwrap()));
    assert!(Arc::ptr_eq(&source, &h.state().session.active().unwrap().doc));
    assert_eq!(h.state().session.active().unwrap().history.past_len(), history);
    assert!(h.state().has_unsaved_work());
}

#[test]
fn quit_then_cancel_keeps_the_workspace_and_source() {
    let mut h = harness(true);
    enter(&mut h);
    h.get_by_label("Turn right").click();
    h.run_steps(4);
    let source = h.state().session.active().unwrap().doc.clone();
    assert_eq!(crate::discard_ui::close_decision(h.state_mut()), craft::ui::shell::embed::CloseDecision::Hold);
    h.run_steps(4);
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(h.state().session.image_workspace_active());
    assert!(h.state().session.image_workspace_dirty());
    assert!(Arc::ptr_eq(&source, &h.state().session.active().unwrap().doc));
    assert!(!h.state().allow_close);
}

#[test]
fn no_document_entry_and_switch_visibility_do_not_create_a_document() {
    let mut h = harness(false);
    enter(&mut h);
    assert!(h.state().session.documents().is_empty());
    assert!(h.query_by_label("Choose an image from Home, then open this workspace.").is_some());
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "window.toggle.imageWorkspaceSwitch", json!({})).unwrap();
    assert!(h.state().ui.image_workspace.switch_visible, "toggle cannot remove the active workspace exit");
    h.get_by_label("Return to document").click();
    h.run_steps(4);
    assert!(h.state().session.documents().is_empty());
    crate::menus::invoke(h.state_mut(), &ctx, "window.toggle.imageWorkspaceSwitch", json!({})).unwrap();
    h.run_steps(4);
    assert!(h.query_by_label("Image workspace").is_none());
    assert!(!h.state().session.image_workspace_active());
}

fn answer_close(h: &mut H, choice: &str) {
    let id = h.state().framework.dialogs.open_dialogs().last().expect("real close question").id;
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "choice", json!(choice)).unwrap();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    h.run_steps(5);
}

#[test]
fn discard_on_close_all_drops_only_local_edits_before_normal_close() {
    let mut h = harness(true);
    enter(&mut h);
    h.get_by_label("Turn right").click();
    h.run_steps(4);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "file.closeAll", json!({})).unwrap();
    h.run_steps(3);
    answer_close(&mut h, "dontSave");
    assert!(h.state().session.documents().is_empty());
    assert!(!h.state().session.image_workspace_active());
    assert!(!h.state().session.image_workspace_dirty());
}

#[test]
fn explicit_apply_precedes_the_ordinary_document_save_question() {
    let mut h = harness(true);
    enter(&mut h);
    h.get_by_label("Turn right").click();
    h.run_steps(4);
    let before = h.state().session.active().unwrap().doc.clone();
    let history = h.state().session.active().unwrap().history.past_len();
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "file.closeAll", json!({})).unwrap();
    h.run_steps(3);
    assert!(Arc::ptr_eq(&before, &h.state().session.active().unwrap().doc));
    answer_close(&mut h, "save");
    assert!(!h.state().session.image_workspace_active());
    assert_eq!(h.state().session.documents().len(), 1, "ordinary unsaved source now asks independently");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), history + 1);
    assert!(h.state().discard.is_some());
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert_eq!(h.state().session.documents().len(), 1, "cancelling the subsequent file decision keeps the explicitly applied edit recoverable");
    assert!(h.state().session.active().unwrap().is_dirty());
}

#[test]
fn edit_history_steps_the_crop_frame_before_workspace_pixels() {
    let mut h = harness(true);
    enter(&mut h);
    let source = h.state().session.active().unwrap().doc.clone();
    let ctx = h.ctx.clone();
    assert!(!crate::menus::is_enabled(h.state(), "edit.undo"));
    h.state_mut().session.execute("workspace.image.rotate", json!({})).unwrap();
    h.run_steps(4);
    let full = h.state().ui.image_workspace.crop;
    h.get_by_label("1:1").click();
    h.run_steps(4);
    assert_ne!(h.state().ui.image_workspace.crop, full);
    assert!(crate::menus::is_enabled(h.state(), "edit.undo"));
    crate::menus::invoke(h.state_mut(), &ctx, "edit.undo", json!({})).unwrap();
    assert_eq!(h.state().ui.image_workspace.crop, full);
    assert!(h.state().session.image_workspace_dirty());
    crate::menus::invoke(h.state_mut(), &ctx, "edit.undo", json!({})).unwrap();
    h.run_steps(4);
    assert!(!h.state().session.image_workspace_dirty());
    assert!(crate::menus::is_enabled(h.state(), "edit.redo"));
    crate::menus::invoke(h.state_mut(), &ctx, "edit.redo", json!({})).unwrap();
    assert!(h.state().session.image_workspace_dirty());
    assert!(Arc::ptr_eq(&source, &h.state().session.active().unwrap().doc));
}

#[test]
fn disabled_document_dialogs_and_commands_do_not_open_or_change_the_source() {
    let mut h = harness(true);
    enter(&mut h);
    let source = h.state().session.active().unwrap().doc.clone();
    let ctx = h.ctx.clone();
    for id in ["layer.new.layer", "select.all", "image.adjustments.invert", "file.save"] {
        assert!(!crate::menus::is_enabled(h.state(), id), "{id} must be visibly disabled");
        assert!(crate::menus::invoke(h.state_mut(), &ctx, id, json!({})).is_err(), "{id}");
        assert!(h.state().framework.dialogs.open_dialogs().is_empty(), "{id} opened a forbidden dialog");
        assert!(Arc::ptr_eq(&source, &h.state().session.active().unwrap().doc));
    }
    crate::menus::invoke(h.state_mut(), &ctx, "file.new", json!({"width":10,"height":10,"background":"white"})).unwrap();
    assert_eq!(h.state().session.documents().len(), 2, "non-modal explicit New remains available");
    assert!(h.state().session.image_workspace_active());
}

#[test]
fn download_uses_only_png_and_the_snapshot_chosen_before_the_picker() {
    use craft::host::{Picked, ScriptedFiles};
    use std::sync::Mutex;
    let files = Arc::new(ScriptedFiles::held());
    let written = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
    let recorded = written.clone();
    let services = crate::Services {
        files: Some(files.clone()),
        export: Some(Box::new(|doc, path, _| {
            photocraft_io::export(doc, path, &Default::default()).map(|out| (out.bytes, out.warnings)).map_err(|error| error.to_string())
        })),
        write: Some(Box::new(move |_, bytes| {
            recorded.lock().unwrap().push(bytes.to_vec());
            Ok(())
        })),
        ..Default::default()
    };
    let mut h = harness_with_services(true, services);
    enter(&mut h);
    let source = h.state().session.active().unwrap().doc.clone();
    h.get_by_label("Turn right").click();
    h.run_steps(4);
    h.get_by_label("Download PNG").click();
    h.run_steps(3);
    let requests = files.requests();
    let request = requests.last().expect("actual save picker");
    assert_eq!(request.filters.len(), 1);
    assert_eq!(request.filters[0].extensions, vec!["png"]);
    assert!(request.file_name.as_deref().unwrap().ends_with(".png"));
    // A separately admitted command cannot change the image already chosen for this download.
    h.state_mut().session.execute("workspace.image.rotate", json!({})).unwrap();
    assert!(files.answer(Picked::Paths(vec!["captured.png".into()])).is_some());
    h.run_steps(6);
    let bytes = written.lock().unwrap().pop().expect("one PNG write");
    let result = photocraft_io::import("captured.png", &bytes).unwrap().document;
    assert_eq!((result.size.width, result.size.height), (300, 400));
    assert_eq!(h.state().session.image_workspace_document().unwrap().size.width, 400);
    assert!(Arc::ptr_eq(&source, &h.state().session.active().unwrap().doc));
}

#[test]
fn actual_background_return_waits_for_job_application_and_cancel_keeps_draft() {
    let mut h = harness(true);
    enter(&mut h);
    h.get_by_label("Turn right").click();
    h.run_steps(4);
    h.state_mut().background_jobs = true;
    h.state_mut().session.set_cooperative_jobs(true);
    let before = h.state().session.active().unwrap().doc.clone();
    let history = h.state().session.active().unwrap().history.past_len();
    let ctx = h.ctx.clone();
    let reply = crate::menus::invoke(h.state_mut(), &ctx, "workspace.image.leave", json!({})).unwrap();
    let job = photocraft_engine::jobs::JobId(reply["job"].as_u64().expect("actual queued job"));
    assert!(h.state().session.image_workspace_publishing());
    assert!(h.state().session.image_workspace_active() && h.state().session.image_workspace_dirty());
    assert!(Arc::ptr_eq(&before, &h.state().session.active().unwrap().doc));
    assert!(h.state_mut().session.cancel_job(job));
    h.run_steps(3);
    assert!(h.state().session.image_workspace_active() && h.state().session.image_workspace_dirty());
    crate::menus::invoke(h.state_mut(), &ctx, "workspace.image.leave", json!({})).unwrap();
    for _ in 0..100 {
        h.run_steps(1);
        if !h.state().session.image_workspace_publishing() {
            break;
        }
    }
    assert!(!h.state().session.image_workspace_active());
    assert_eq!(h.state().session.active().unwrap().history.past_len(), history + 1);
}

#[test]
fn actual_background_close_save_waits_for_apply_before_source_save_question() {
    let mut h = harness(true);
    enter(&mut h);
    h.get_by_label("Turn right").click();
    h.run_steps(4);
    h.state_mut().background_jobs = true;
    h.state_mut().session.set_cooperative_jobs(true);
    let before = h.state().session.active().unwrap().doc.clone();
    let history = h.state().session.active().unwrap().history.past_len();
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "file.closeAll", json!({})).unwrap();
    h.run_steps(3);
    let id = h.state().framework.dialogs.open_dialogs().last().unwrap().id;
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, "choice", json!("save")).unwrap();
    crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    assert!(Arc::ptr_eq(&before, &h.state().session.active().unwrap().doc));
    assert_eq!(h.state().session.documents().len(), 1);
    for _ in 0..100 {
        h.run_steps(1);
        if h.state().discard.is_some() {
            break;
        }
    }
    assert!(!h.state().session.image_workspace_active());
    assert_eq!(h.state().session.documents().len(), 1);
    assert_eq!(h.state().session.active().unwrap().history.past_len(), history + 1);
    assert!(h.state().discard.is_some(), "normal source-save decision follows successful placement");
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert_eq!(h.state().session.documents().len(), 1);
}

fn queued_edit_new(h: &mut H) -> photocraft_engine::ai_editor_cmds::PublicationReceipt {
    h.state_mut().background_jobs = true;
    h.state_mut().session.set_cooperative_jobs(true);
    h.state_mut().session.set_job_step_budget(std::time::Duration::ZERO);
    h.get_by_label("Edit new").click();
    h.run_steps(2);
    assert!(h.state().session.image_workspace_publishing(), "real button must have queued placement before Home");
    assert!(h.state().ui.chrome.home.is_none());
    h.state().session.image_workspace_publication_receipt().unwrap()
}

#[test]
fn actual_edit_new_reveals_home_only_after_its_queued_apply_succeeds() {
    let mut h = harness(true);
    enter(&mut h);
    h.get_by_label("Turn right").click();
    h.run_steps(4);
    let steps = h.state().session.active().unwrap().history.past_len();
    let receipt = queued_edit_new(&mut h);
    h.state_mut().session.set_job_step_budget(std::time::Duration::from_millis(50));
    for _ in 0..100 {
        h.run_steps(1);
        if !h.state().session.image_workspace_publishing() {
            break;
        }
    }
    assert!(h.state().session.image_workspace_publication_succeeded(&receipt));
    assert!(!h.state().session.image_workspace_active());
    assert!(h.state().ui.chrome.home.is_some());
    assert_eq!(h.state().session.active().unwrap().history.past_len(), steps + 1);
}

#[test]
fn actual_edit_new_discard_cannot_masquerade_as_its_successful_publication() {
    let mut h = harness(true);
    enter(&mut h);
    h.get_by_label("Turn right").click();
    h.run_steps(4);
    let before = h.state().session.active().unwrap().doc.clone();
    let receipt = queued_edit_new(&mut h);
    h.state_mut().session.execute("workspace.image.discard", json!({})).unwrap();
    h.run_steps(4);
    assert!(!h.state().session.image_workspace_publication_succeeded(&receipt));
    assert!(h.state().ui.chrome.home.is_none(), "discard is not the queued Edit new success");
    assert!(Arc::ptr_eq(&before, &h.state().session.active().unwrap().doc));
}

#[test]
fn cancelled_or_discarded_queued_close_apply_cannot_close_its_source() {
    for discard in [false, true] {
        let mut h = harness(true);
        enter(&mut h);
        h.get_by_label("Turn right").click();
        h.run_steps(4);
        h.state_mut().background_jobs = true;
        h.state_mut().session.set_cooperative_jobs(true);
        h.state_mut().session.set_job_step_budget(std::time::Duration::ZERO);
        let before = h.state().session.active().unwrap().doc.clone();
        let steps = h.state().session.active().unwrap().history.past_len();
        let ctx = h.ctx.clone();
        crate::menus::invoke(h.state_mut(), &ctx, "file.closeAll", json!({})).unwrap();
        h.run_steps(3);
        let dialog = h.state().framework.dialogs.open_dialogs().last().unwrap().id;
        h.state_mut().framework.dialogs.set_json_field(&ctx, dialog, "choice", json!("save")).unwrap();
        crate::dialogs::confirm(h.state_mut(), &ctx, dialog).unwrap();
        // Consume this actual dialog result once, without a frame that could apply the job.
        assert!(crate::image_workspace_ui::take_close(h.state_mut(), &ctx));
        assert!(h.state().session.image_workspace_publishing());
        let receipt = h.state().session.image_workspace_publication_receipt().unwrap();
        if discard {
            h.state_mut().session.execute("workspace.image.discard", json!({})).unwrap();
        } else {
            let id = h.state().session.jobs().iter().find(|job| job.command == "workspace.image.leave").unwrap().id;
            assert!(h.state_mut().session.cancel_job(id));
        }
        h.run_steps(4);
        assert!(!h.state().session.image_workspace_publication_succeeded(&receipt));
        assert_eq!(h.state().session.documents().len(), 1);
        assert!(Arc::ptr_eq(&before, &h.state().session.active().unwrap().doc));
        assert_eq!(h.state().session.active().unwrap().history.past_len(), steps);
        assert!(h.state().discard.is_none(), "no ordinary close/save may start after cancelled or discarded placement");
        assert!(!h.state().allow_close);
        assert_eq!(h.state().session.image_workspace_active(), !discard);
    }
}

#[test]
fn capped_fit_tracks_window_resizes_until_manual_zoom() {
    let mut h = harness(true);
    enter(&mut h);
    let initial = h.state().ui.image_workspace.view.device_zoom();
    h.set_size(egui::vec2(850.0, 620.0));
    h.run_steps(5);
    assert!(h.state().ui.image_workspace.view.device_zoom() < initial);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "view.actualPixels", json!({})).unwrap();
    h.set_size(egui::vec2(1400.0, 950.0));
    h.run_steps(5);
    assert!((h.state().ui.image_workspace.view.device_zoom() - 1.0).abs() < 1e-6);
}

#[test]
fn measured_entry_zoom_and_square_crop_refit_the_workspace() {
    for (width, height, expected) in [(800, 600, 1.0), (400, 300, 2.0), (500, 400, 1.5)] {
        let mut h = harness(false);
        h.state_mut().session.execute("file.new", json!({"width":width,"height":height,"background":"#204080"})).unwrap();
        h.run_steps(6);
        enter(&mut h);
        assert!((h.state().ui.image_workspace.view.device_zoom() - expected).abs() < 1e-6);
        if width == 500 {
            h.get_by_label("1:1").click();
            h.run_steps(4);
            assert_eq!(h.state().ui.image_workspace.crop, [50.0, 0.0, 400.0, 400.0]);
            h.get_by_label("Apply crop").click();
            h.run_steps(6);
            assert_eq!(h.state().ui.image_workspace.ratio, 0);
            assert_eq!(h.state().ui.image_workspace.crop, [0.0, 0.0, 400.0, 400.0]);
            assert!((h.state().ui.image_workspace.view.device_zoom() - 1.5).abs() < 1e-6);
        }
    }
}

#[test]
fn clean_workspace_releases_close_all_for_the_dirty_source() {
    let mut h = harness(true);
    h.state_mut().session.execute("image.imageRotation.flipCanvasHorizontal", json!({})).unwrap();
    enter(&mut h);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "file.closeAll", json!({})).unwrap();
    h.run_steps(4);
    assert!(!h.state().session.image_workspace_active());
    answer_close(&mut h, "dontSave");
    assert!(h.state().session.documents().is_empty());
}

#[test]
fn lost_window_does_not_wait_for_an_invisible_workspace_dialog() {
    let mut h = harness(true);
    enter(&mut h);
    h.state_mut().session.execute("workspace.image.rotate", json!({})).unwrap();
    h.state_mut().window_lost = true;
    assert!(!crate::image_workspace_ui::intercept_close(h.state_mut(), "file.exit", &json!({})));
}
