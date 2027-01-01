//! #13671: confirming a recorded Batch step's editor during action playback leaves the Output Folder the interactive
//! Batch form remembered as it was. Both forms save under the one `file.automate.batch` memory key.

use super::*;
use craft::automation::actions::ActionStep;
use craft::ui::dialog::DialogId;

use crate::menus::invoke as menu;

const BATCH: &str = "file.automate.batch";

fn frame(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let mut output = ctx.run_ui(Default::default(), |ui| {
        let mut f = eframe::Frame::_new_kittest();
        app.logic_frame(ui.ctx(), &mut f);
        app.ui_frame(ui, &mut f);
    });
    output.textures_delta.clear();
}

fn dialog_named(app: &PhotocraftApp, reply: &Value) -> DialogId {
    let want = reply["dialog"].as_str().expect("the reply names a dialog");
    app.framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|id| id.value().to_string() == want).expect("the named dialog is open")
}

fn output_of(app: &PhotocraftApp, id: DialogId) -> Value {
    app.framework.dialogs.open_dialogs().into_iter().find(|open| open.id == id).and_then(|open| open.fields).expect("an open dialog that lists its fields")["output"].clone()
}

#[test]
fn confirming_a_recorded_batch_step_dialog_keeps_the_interactive_output_folder() {
    let temp = tempfile::tempdir().unwrap();
    let input = temp.path().join("in");
    let interactive_output = temp.path().join("interactive");
    let recorded_output = temp.path().join("recorded");
    std::fs::create_dir(&input).unwrap();

    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 4, "height": 4})).unwrap();
    app.run("file.saveACopy", json!({"path": input.join("source.png").to_string_lossy()})).unwrap();
    app.session.actions_mut().list.push(Action::new("Invert", vec![ActionStep::new("image.adjustments.invert", json!({}))])).unwrap();
    app.sync_views();
    app.background_jobs = false;
    let ctx = app.ctx().clone();

    // The interactive run remembers its Output Folder.
    let reply = menu(&mut app, &ctx, BATCH, json!({})).unwrap();
    let id = dialog_named(&app, &reply);
    frame(&mut app, &ctx);
    app.framework.dialogs.set_json_field(&ctx, id, "input", json!(input.to_string_lossy())).unwrap();
    app.framework.dialogs.set_json_field(&ctx, id, "output", json!(interactive_output.to_string_lossy())).unwrap();
    crate::dialogs::confirm(&mut app, &ctx, id).unwrap();

    // A playing action stops at a Batch step's dialog, which the user confirms with another folder.
    let stored = json!({
        "source": "folder", "input": input.to_string_lossy(), "output": recorded_output.to_string_lossy(),
        "action": "Invert", "format": "png",
    });
    app.session.actions_mut().list.push(Action::new("Batch owner", vec![ActionStep::new(BATCH, stored.clone())])).unwrap();
    let editor = open_recorded_editor(&mut app, BATCH, &stored).unwrap();
    let token = app.paused_playbacks.pause("Batch owner".into(), 1, app.session.authorize);
    app.paused_playbacks.paused.get_mut(&token).expect("the paused playback").dialog = Some(editor);
    frame(&mut app, &ctx);
    assert_eq!(output_of(&app, editor), stored["output"], "the editor shows the recorded folder");
    crate::dialogs::confirm(&mut app, &ctx, editor).unwrap();
    assert!(recorded_output.join("source.png").is_file(), "the confirmed step ran into its own folder");

    // The next interactive form still opens on the folder of the last interactive run.
    let reply = menu(&mut app, &ctx, BATCH, json!({})).unwrap();
    let id = dialog_named(&app, &reply);
    frame(&mut app, &ctx);
    assert_eq!(output_of(&app, id), json!(interactive_output.to_string_lossy()), "the step dialog did not replace the remembered folder");
}
