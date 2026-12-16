use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::TestResult;
use crate::desktop::{Desktop, Pixel, Point};
use crate::document::{Marker, named_layer};
use crate::harness::{Case, Report, ensure, run};

const DOCUMENTS: [&str; 4] = ["record.png", "replay.png", "disabled.png", "text.png"];

#[test]
fn desktop_actions_type_and_windows() -> TestResult<()> {
    run(|case, report| {
        let marker = Marker::load(case)?;
        let documents = case.prepare_documents("")?;
        for name in DOCUMENTS {
            marker.write(&documents.join(name))?;
        }
        let mut desktop = Desktop::start(case, &documents, "workspace.log")?;
        let [[x, y], _] = marker.centers();
        let points = [[x - 8, y], [x + 8, y]];
        let changed = recorded_actions(case, report, &marker, &mut desktop, points)?;
        window_routing(case, report, &marker, &mut desktop, points, changed)?;
        editable_text(case, report, &mut desktop)?;
        desktop.finish()
    })
}

fn recorded_actions(case: &Case, report: &mut Report, marker: &Marker, desktop: &mut Desktop, points: [Point; 2]) -> TestResult<[Pixel; 2]> {
    let [left, top, right, bottom] = marker.marker;
    let action = "Fill selected half";
    desktop.open(DOCUMENTS[0])?;
    let base = marker.capture(case, desktop, DOCUMENTS[0], points, "action-before.json")?;

    let changed = report.check("recording-keeps-selection-and-fill", || {
        desktop.engine("actions.record", json!({"name": action}))?;
        desktop.engine("select.rect", json!({"x": left, "y": top, "width": (right - left) / 2, "height": bottom - top}))?;
        desktop.engine("edit.fill", json!({"contents": "color", "color": "#2040e0"}))?;
        desktop.engine("actions.stop", json!({}))?;
        let saved = desktop.engine("actions.get", json!({"action": action}))?;
        case.save_json("action.json", &saved)?;
        let steps = saved["steps"].as_array().ok_or("recording did not return its steps")?;
        ensure(
            steps.iter().map(|step| step[0].as_str()).eq([Some("select.rect"), Some("edit.fill")]),
            "the recording lost or reordered the selection and fill",
        )?;
        let changed = desktop.sample(points)?;
        ensure(changed[0] != base[0] && changed[1] == base[1], "recorded edit affected the wrong pixels")?;
        Ok(changed)
    })?;

    report.check("action-replays-on-a-fresh-document", || {
        desktop.open(DOCUMENTS[1])?;
        let playback = desktop.engine("actions.play", json!({"action": action}))?;
        let output = desktop.sample(points)?;
        case.save_json("action-replay.json", &json!({"result": playback, "pixels": output}))?;
        ensure(matches!(playback["failed"], Value::Null | Value::Bool(false)) && output == changed, "replay did not reproduce the recorded edit")
    })?;

    report.check("disabled-action-step-leaves-pixels-intact", || {
        desktop.open(DOCUMENTS[2])?;
        desktop.engine("actions.toggle", json!({"action": action, "step": 1, "enabled": false}))?;
        let playback = desktop.engine("actions.play", json!({"action": action}))?;
        let output = desktop.sample(points)?;
        ensure(
            matches!(playback["failed"], Value::Null | Value::Bool(false))
                && output == base
                && desktop.engine("document.inspect", json!({}))?["hasSelection"] == true,
            "disabled fill ran or selection was lost",
        )
    })?;
    Ok(changed)
}

fn window_routing(case: &Case, report: &mut Report, marker: &Marker, desktop: &mut Desktop, points: [Point; 2], changed: [Pixel; 2]) -> TestResult<()> {
    report.check("window-menu-activates-the-named-document", || {
        desktop.menu("window.document.0")?;
        let state = desktop.call("ui.inspect", json!({}))?;
        ensure(state["session"]["active"] == 0 && state["session"]["documents"][0]["name"] == DOCUMENTS[0], "Window menu activated the wrong document")?;
        ensure(desktop.sample(points)? == changed, "the newly active window shows a different document")
    })?;

    report.check("floating-and-redocking-keep-the-active-document", || {
        ensure(!cascade_enabled(desktop)?, "a document was already floating before Float in Window")?;
        let floated = desktop.call("ui.menu.invoke", json!({"id": "window.arrange.floatInWindow", "params": {"position": [140, 120]}}))?;
        let window = floated["window"].as_u64().ok_or("Float in Window did not return a window ID")?;
        let floating = desktop.call("ui.inspect", json!({}))?;
        let floating_menu = cascade_enabled(desktop)?;
        ensure(floating_menu, "Float in Window left all documents docked")?;
        ensure(floating["session"]["active"] == 0 && desktop.sample(points)? == changed, "the floating window did not host the selected document")?;
        desktop.menu("window.arrange.consolidateAllToTabs")?;
        let redocked_menu = cascade_enabled(desktop)?;
        case.save_json(
            "redock-layout.json",
            &json!({"window": window, "cascade_while_floating": floating_menu, "cascade_after_consolidation": redocked_menu}),
        )?;
        ensure(!redocked_menu, "a floating window remained after consolidation")?;
        let state = desktop.call("ui.inspect", json!({}))?;
        let session = &state["session"];
        case.save_json("redocked-documents.json", session)?;
        let rows = session["documents"].as_array().ok_or("redocking did not report open documents")?;
        let mut names: Vec<_> = rows.iter().map(|row| row["name"].as_str()).collect();
        let mut expected = DOCUMENTS[..3].iter().copied().map(Some).collect::<Vec<_>>();
        names.sort_unstable();
        expected.sort_unstable();
        ensure(names == expected, "redocking changed which documents are open")?;

        let active = session["active"].as_u64().and_then(|index| usize::try_from(index).ok());
        ensure(active.and_then(|index| rows.get(index)).is_some_and(|row| row["name"] == DOCUMENTS[0]), "redocking changed the active document")?;
        let pixels = marker.capture(case, desktop, DOCUMENTS[0], points, "redocked-pixels.json")?;
        ensure(pixels == changed, "redocking changed the active document's pixels")
    })
}

fn cascade_enabled(desktop: &mut Desktop) -> TestResult<bool> {
    // Cascade needs a floating document window. In the tabbed layout the menu item is disabled.
    let menu = desktop.call("ui.menu.list", json!({}))?;
    menu.as_array()
        .and_then(|rows| rows.iter().find(|row| row["id"] == "window.arrange.cascade"))
        .and_then(|row| row["enabled"].as_bool())
        .ok_or_else(|| "the Window menu did not report whether Cascade is enabled".into())
}

fn editable_text(case: &Case, report: &mut Report, desktop: &mut Desktop) -> TestResult<()> {
    desktop.open(DOCUMENTS[3])?;
    let (initial, edited) = ("Point sample", "New point text");
    let layer = desktop.engine("type.create", json!({"text": initial, "x": 10, "y": 24, "size": 14}))?["layer"].clone();

    report.check("inline-point-type-commits-entered-text", || {
        desktop.engine("type.editText", json!({"layer": layer}))?;
        desktop.call("ui.type", json!({"text": edited}))?;
        // Input is queued for the next UI frame. Wait for typing before sending the commit key.
        wait_for_inline_text(case, desktop, &layer, edited, true)?;
        desktop.call("ui.key", json!({"key": "Enter", "command": true}))?;
        wait_for_inline_text(case, desktop, &layer, edited, false)
    })?;

    report.check("undo-redo-keeps-the-point-type-edit", || {
        desktop.engine("edit.undo", json!({}))?;
        ensure(desktop.engine("type.info", json!({"layer": layer}))?["text"] == initial, "undo did not restore the original text")?;
        desktop.engine("edit.redo", json!({}))?;
        ensure(desktop.engine("type.info", json!({"layer": layer}))?["text"] == edited, "redo did not restore the edited text")
    })?;

    report.check("paragraph-text-survives-psd-reopen", || {
        let name = "Paragraph fixture";
        let text = "First line\nSecond line";
        let paragraph = desktop.engine("type.create", json!({"name": name, "text": text, "box": [12, 35, 96, 55], "size": 12}))?;
        let expected = desktop.engine("type.info", json!({"layer": paragraph["layer"]}))?;
        ensure(expected["lines"].as_array().is_some_and(|lines| lines.len() >= 2), "paragraph fixture did not lay out multiple lines")?;
        let psd = "editable-paragraph.psd";
        desktop.save(psd)?;
        desktop.menu("file.close")?;
        desktop.open(psd)?;
        let opened = desktop.engine("document.inspect", json!({}))?;
        let layer = named_layer(&opened, name)?;
        let reopened = desktop.engine("type.info", json!({"layer": layer["id"]}))?;
        case.save_json("paragraph-reopened.json", &reopened)?;
        ensure(reopened["text"] == text && reopened["shape"] == expected["shape"], "PSD changed paragraph text or its editable text box")
    })
}

fn wait_for_inline_text(case: &Case, desktop: &mut Desktop, layer: &Value, expected: &str, editing: bool) -> TestResult<()> {
    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        let state = desktop.call("ui.inspect", json!({}))?;
        let text_edit = state.get("textEdit").ok_or("desktop did not report inline Type state")?;
        let text = desktop.engine("type.info", json!({"layer": layer}))?;
        let editor_ready = if editing { text_edit["layer"] == *layer } else { text_edit.is_null() };
        let ready = editor_ready && text["text"] == expected;
        if ready || Instant::now() >= deadline {
            let evidence = if editing { "inline-type-entered.json" } else { "inline-type-committed.json" };
            case.save_json(evidence, &json!({"text": text["text"], "text_edit": text_edit}))?;
            return ensure(ready, format!("inline Type did not {} the expected text: {}", if editing { "show" } else { "commit" }, text["text"]));
        }
        thread::sleep(Duration::from_millis(40));
    }
}
