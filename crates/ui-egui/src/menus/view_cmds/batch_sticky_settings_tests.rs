//! #13671: the real Batch form remembers the Output Folder of its last successful run.

use crate::PhotocraftApp;
use craft::automation::actions::{Action, ActionStep};
use craft::automation::ui::actions::ActionSelection;
use craft::ui::dialog::DialogId;
use egui_kittest::Harness;
use photocraft_engine::actions_cmds::ActionsExt;
use serde_json::{Value, json};

const BATCH: &str = "file.automate.batch";
type BatchHarness = Harness<'static, Box<PhotocraftApp>>;

fn open(h: &mut BatchHarness) -> DialogId {
    let ctx = h.ctx.clone();
    let reply = crate::menus::invoke(h.state_mut(), &ctx, BATCH, json!({})).expect("Batch opens from its menu");
    let want = reply["dialog"].as_str().expect("the reply names the dialog");
    let id = h.state().framework.dialogs.open_dialogs().into_iter().find(|dialog| dialog.id.value().to_string() == want).expect("the hosted form is open").id;
    h.run_steps(4);
    id
}

fn field(h: &BatchHarness, id: DialogId, key: &str) -> Value {
    h.state().framework.dialogs.open_dialogs().into_iter().find(|dialog| dialog.id == id).and_then(|dialog| dialog.fields).expect("the form has fields")[key]
        .clone()
}

fn set(h: &mut BatchHarness, id: DialogId, key: &str, value: Value) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).expect("the form accepts the field");
}

#[test]
fn successful_batch_remembers_its_output_folder_but_cancel_does_not() {
    let temp = tempfile::tempdir().expect("isolated batch fixture");
    let input = temp.path().join("in");
    let output = temp.path().join("last-success");
    let unconfirmed = temp.path().join("cancelled");
    let original = input.join("sample.png");
    let written = output.join("sample.png");
    std::fs::create_dir(&input).expect("make source directory");

    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 4, "height": 4})).expect("make source image");
    app.run("file.saveACopy", json!({"path": original.to_string_lossy()})).expect("write source fixture");
    app.session.actions_mut().list.push(Action::new("Invert", vec![ActionStep::new("image.adjustments.invert", json!({}))])).expect("register batch action");
    app.ui.actions.panel.selected = Some(ActionSelection::Action(0));
    app.sync_views();

    let mut h = Harness::builder()
        .with_size(egui::vec2(1440.0, 1400.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    let ctx = h.ctx.clone();

    let id = open(&mut h);
    let accepted = json!(output.to_string_lossy());
    assert_ne!(field(&h, id, "output"), accepted, "the first dialog has no remembered output");
    set(&mut h, id, "input", json!(input.to_string_lossy()));
    set(&mut h, id, "output", accepted.clone());
    crate::dialogs::confirm(h.state_mut(), &ctx, id).expect("run Batch");
    h.run_steps(4);
    let source_before_cancel = std::fs::read(&original).expect("read source after Batch");
    let output_before_cancel = std::fs::read(&written).expect("a successful Batch wrote the output");
    assert!(!h.state().ui.status_error, "Batch did not report an error");

    let id = open(&mut h);
    assert_eq!(field(&h, id, "output"), accepted, "reopen shows the last successful output");
    set(&mut h, id, "input", json!(input.to_string_lossy()));
    set(&mut h, id, "output", json!(unconfirmed.to_string_lossy()));
    crate::dialogs::cancel(h.state_mut(), &ctx, id).expect("cancel the edited form");
    h.run_steps(4);
    assert!(!unconfirmed.exists(), "Cancel does not create or write the edited output folder");
    assert_eq!(std::fs::read(original).expect("source still exists"), source_before_cancel);
    assert_eq!(std::fs::read(written).expect("output still exists"), output_before_cancel);

    let id = open(&mut h);
    assert_eq!(field(&h, id, "output"), accepted, "Cancel never replaces the successful output");

    crate::dialogs::cancel(h.state_mut(), &ctx, id).expect("close the interactive form");

    // Use the same real Record Again action the panel uses, with an ordinary stored destination
    // that differs from the remembered result of the interactive run above.
    use craft::automation::ui::actions::ActionsPanelCommands;
    use craft::ui::runtime::commands::CommandRef;
    let recorded_folder = temp.path().join("recorded-destination");
    let stored = json!({
        "source": "folder", "input": input.to_string_lossy(), "output": recorded_folder.to_string_lossy(),
        "action": "Invert", "format": "png",
    });
    h.state_mut().background_jobs = false;
    h.state_mut().session.actions_mut().list.push(Action::new("Batch owner", vec![ActionStep::new(BATCH, stored.clone())])).unwrap();
    h.state_mut().ui.actions.panel.selected = Some(ActionSelection::Step(1, 0));
    assert!(crate::actions::menu::run_fired(h.state_mut(), &ctx, &CommandRef::from(ActionsPanelCommands::RecordAgain)));
    h.run_steps(4);
    let editor = h.state().framework.dialogs.stack().top().expect("the Record Again editor");
    assert_eq!(field(&h, editor, "output"), stored["output"], "interactive memory must not replace the recorded destination");
    crate::dialogs::confirm(h.state_mut(), &ctx, editor).expect("confirm the unchanged recorded Batch");
    h.run_steps(4);
    assert!(recorded_folder.join("sample.png").is_file());
    let saved = &h.state().session.actions().list.action(1).unwrap().steps[0].params;
    assert_eq!(saved["output"], stored["output"]);
    let reopen_editor = |h: &mut BatchHarness| {
        h.state_mut().ui.actions.panel.selected = Some(ActionSelection::Step(1, 0));
        assert!(crate::actions::menu::run_fired(h.state_mut(), &ctx, &CommandRef::from(ActionsPanelCommands::RecordAgain)));
        h.run_steps(4);
        h.state().framework.dialogs.stack().top().expect("the reopened Record Again editor")
    };
    let editor = reopen_editor(&mut h);
    assert_eq!(field(&h, editor, "output"), stored["output"]);
    let changed_folder = temp.path().join("revised-recorded-destination");
    let changed = json!(changed_folder.to_string_lossy());
    set(&mut h, editor, "output", changed.clone());
    crate::dialogs::confirm(h.state_mut(), &ctx, editor).expect("confirm a different recorded destination");
    h.run_steps(4);
    assert!(changed_folder.join("sample.png").is_file());
    let saved = &h.state().session.actions().list.action(1).unwrap().steps[0].params;
    assert_eq!(saved["output"], changed);
    let editor = reopen_editor(&mut h);
    assert_eq!(field(&h, editor, "output"), changed, "a later editor uses the saved step, not interactive memory");
    crate::dialogs::cancel(h.state_mut(), &ctx, editor).expect("close the reopened Record Again editor");
    let id = open(&mut h);
    assert_eq!(field(&h, id, "output"), accepted, "Record Again does not replace the interactive folder memory");
}
