//! #18341: Convert to Point Text asks before it drops text the box hides. Cancel changes nothing, OK converts
//! once, and a ticked "Don't show again" is brought back by Reset All Warning Dialogs.

use craft::ui::dialog::{StackDialog as _, StandardPrompt};
use egui_kittest::Harness;
use photocraft_doc::{LayerContent, text::TextShape};
use photocraft_engine::Session;
use photocraft_engine::prefs::RESET_WARNING_DIALOGS;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::alerts;
use crate::menus::invoke::POINT_OVERFLOW_PREF;

type H = Harness<'static, Box<PhotocraftApp>>;

const TEXT: &str = "Paragraph text that wraps over several lines in a box.";

/// A document with one paragraph layer whose box is too small for its text.
fn harness() -> H {
    harness_with(json!({"x": 100.0, "y": 280.0, "text": TEXT, "font": "Arial", "size": 24, "box": [100.0, 280.0, 300.0, 30.0]}))
}

/// A document with the one type layer `type.create` makes from `create`.
fn harness_with(create: Value) -> H {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 800, "height": 600, "resolution": 72})).unwrap();
    s.execute("type.create", create).unwrap();
    let mut h = Harness::builder().with_size(egui::vec2(1440.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        PhotocraftApp::with_context(cc.egui_ctx.clone(), s, crate::Services::default())
    });
    h.run_steps(4);
    h
}

fn text(h: &H) -> (String, bool) {
    let st = h.state().session.active().unwrap();
    let layer = st.active_layer.and_then(|id| st.doc.layer(id)).unwrap();
    let LayerContent::Text(t) = &layer.content else { panic!("expected a type layer") };
    (t.text.clone(), matches!(t.shape, TextShape::Point))
}

fn steps(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

fn convert(h: &mut H) -> Result<Value, String> {
    let ctx = h.ctx.clone();
    let r = crate::menus::invoke(h.state_mut(), &ctx, "type.convertToPointText", json!({}));
    h.run_steps(3);
    r
}

fn asking(h: &H) -> bool {
    h.state().framework.dialogs.get::<StandardPrompt>().is_some()
}

fn answer(h: &mut H, skip: bool, ok: bool) {
    let ctx = h.ctx.clone();
    let id = h.state().framework.dialogs.get::<StandardPrompt>().expect("the prompt").id();
    if skip {
        h.state_mut().framework.dialogs.set_json_field(&ctx, id, "skip", json!(true)).unwrap();
    }
    if ok {
        crate::dialogs::confirm(h.state_mut(), &ctx, id).unwrap();
    } else {
        crate::dialogs::cancel(h.state_mut(), &ctx, id).unwrap();
    }
    h.run_steps(3);
}

#[test]
fn an_overflowing_box_asks_first_and_cancel_changes_nothing() {
    let mut h = harness();
    let before = (text(&h), steps(&h));
    convert(&mut h).unwrap();
    assert!(asking(&h), "the overflow warning opens");
    assert_eq!((text(&h), steps(&h)), before, "nothing changes before the answer");
    answer(&mut h, true, false);
    assert_eq!((text(&h), steps(&h)), before, "Cancel leaves the document and history alone");
    assert!(!alerts::dismissed(h.state(), POINT_OVERFLOW_PREF), "a ticked box is not remembered on Cancel");
}

#[test]
fn ok_converts_once_and_drops_the_hidden_text() {
    let mut h = harness();
    let before = steps(&h);
    convert(&mut h).unwrap();
    answer(&mut h, false, true);
    let (kept, point) = text(&h);
    assert!(point && kept.chars().count() < TEXT.chars().count(), "kept {kept:?}");
    assert_eq!(steps(&h), before + 1, "one history step");
    assert!(!alerts::dismissed(h.state(), POINT_OVERFLOW_PREF), "unticked, so asked again next time");
}

#[test]
fn ticked_then_reset_all_warning_dialogs_brings_the_prompt_back() {
    let mut h = harness();
    convert(&mut h).unwrap();
    assert!(asking(&h), "shown");
    answer(&mut h, true, true);
    assert!(alerts::dismissed(h.state(), POINT_OVERFLOW_PREF), "ticked and confirmed is remembered");

    // Silenced: an overflowing box converts with no prompt.
    h.state_mut().run("edit.undo", json!({})).unwrap();
    convert(&mut h).unwrap();
    assert!(!asking(&h), "silenced while ticked");
    assert!(text(&h).1, "converted without asking");

    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(h.state_mut().run(RESET_WARNING_DIALOGS, json!({})).unwrap()["reset"], 1);
    assert!(!alerts::dismissed(h.state(), POINT_OVERFLOW_PREF));
    convert(&mut h).unwrap();
    assert!(asking(&h), "reset brings the warning back");
    assert!(!text(&h).1, "still a paragraph until answered");
}

/// The warning looks at the layer the command targets (`params.layer`), not only the active one.
#[test]
fn the_warning_follows_the_layer_param_not_the_active_layer() {
    let mut h = harness();
    let overflowing = h.state().session.active().unwrap().active_layer.unwrap();
    h.state_mut().run("type.create", json!({"x": 100.0, "y": 100.0, "text": "Hi", "font": "Arial", "size": 24, "box": [100.0, 100.0, 300.0, 200.0]})).unwrap();
    assert_ne!(h.state().session.active().unwrap().active_layer, Some(overflowing), "the fitting layer is now active");

    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "type.convertToPointText", json!({})).unwrap();
    h.run_steps(3);
    assert!(!asking(&h), "the active layer fits: nothing to warn about");
    h.state_mut().run("edit.undo", json!({})).unwrap();

    crate::menus::invoke(h.state_mut(), &ctx, "type.convertToPointText", json!({"layer": overflowing.0})).unwrap();
    h.run_steps(3);
    assert!(asking(&h), "the targeted layer overflows, so the warning opens");
}

/// #27881: every selected paragraph layer converts, so one that is not the active layer is warned about too.
#[test]
fn the_warning_covers_every_selected_layer() {
    let mut h = harness();
    let overflowing = h.state().session.active().unwrap().active_layer.unwrap();
    let fitting = h
        .state_mut()
        .run("type.create", json!({"x": 100.0, "y": 100.0, "text": "Hi", "font": "Arial", "size": 24, "box": [100.0, 100.0, 300.0, 200.0]}))
        .unwrap()["layer"]
        .clone();
    h.state_mut().run("layer.select", json!({"layers": [overflowing.0, fitting]})).unwrap();
    assert_ne!(h.state().session.active().unwrap().active_layer, Some(overflowing), "the fitting layer is active");
    let before = steps(&h);
    convert(&mut h).unwrap();
    assert!(asking(&h), "the other selected layer would lose text");
    assert_eq!(steps(&h), before, "nothing converts before the answer");
    answer(&mut h, false, true);
    assert_eq!(steps(&h), before + 1, "both convert in one step");
    let doc = &h.state().session.active().unwrap().doc;
    let point = |id| matches!(&doc.layer(id).unwrap().content, LayerContent::Text(t) if t.shape == TextShape::Point);
    assert!(point(overflowing) && text(&h).1);
}

/// The warning is about the document as it was when it opened: after an edit made while it is open, OK converts
/// nothing (the edit could have changed what the box hides, or which layer is meant).
#[test]
fn ok_after_the_document_changed_converts_nothing() {
    let mut h = harness();
    let layer = h.state().session.active().unwrap().active_layer.unwrap();
    convert(&mut h).unwrap();
    assert!(asking(&h), "the overflow warning opens");
    h.state_mut().run("layer.setProps", json!({"layer": layer.0, "name": "Renamed"})).unwrap();
    let before = (text(&h), steps(&h));
    answer(&mut h, false, true);
    assert_eq!((text(&h), steps(&h)), before, "OK on a stale warning leaves the layer a paragraph");
}

/// Reset All Warning Dialogs brings the warning back with its "Don't show again" box ticked, as the other warnings.
#[test]
fn after_reset_all_warning_dialogs_the_box_starts_ticked() {
    let mut h = harness();
    convert(&mut h).unwrap();
    answer(&mut h, true, true);
    h.state_mut().run("edit.undo", json!({})).unwrap();
    h.state_mut().run(RESET_WARNING_DIALOGS, json!({})).unwrap();
    convert(&mut h).unwrap();
    let ctx = h.ctx.clone();
    alerts::feed_restored_warning(h.state_mut(), &ctx);
    let fields = h.state().framework.dialogs.get::<StandardPrompt>().expect("the prompt").json_fields().unwrap();
    assert_eq!(fields["skip"], json!(true), "the box starts ticked");
}

/// Vertical type keeps its hidden text when converted (#18341 did not measure it), so there is nothing to warn about.
#[test]
fn an_overflowing_vertical_box_converts_without_asking() {
    let written = "Vertical text that runs over several columns in a narrow box.";
    let mut h = harness_with(
        json!({"x": 100.0, "y": 100.0, "text": written, "font": "Arial", "size": 24, "orientation": "vertical", "box": [100.0, 100.0, 30.0, 200.0]}),
    );
    convert(&mut h).unwrap();
    assert!(!asking(&h), "no warning");
    let (kept, point) = text(&h);
    assert!(point, "converted at once");
    assert_eq!(kept.chars().filter(|c| !c.is_whitespace()).count(), written.chars().filter(|c| !c.is_whitespace()).count(), "{kept:?}");
}

/// #23854: `ui.menu.invoke` reports the warning it opens as `{"dialog": id}`, the id an agent answers it with, as
/// other prompts reached through `menus::invoke` do.
#[test]
fn the_warning_is_reported_with_its_dialog_id() {
    let mut h = harness();
    let reply = convert(&mut h).unwrap();
    let id = h.state().framework.dialogs.get::<StandardPrompt>().expect("the prompt").id();
    assert_eq!(reply, json!({"dialog": id.value().to_string()}));
}

/// #23854: with another question already open the warning can't open and nothing converts, so the call fails
/// instead of reporting success.
#[test]
fn another_open_question_fails_the_call() {
    let mut h = harness();
    let before = (text(&h), steps(&h));
    let other = alerts::open_prompt(h.state_mut(), StandardPrompt::custom("Another question".to_owned())).unwrap();
    h.run_steps(2);
    let error = convert(&mut h).unwrap_err();
    assert!(error.contains("another question"), "{error}");
    assert_eq!(h.state().framework.dialogs.get::<StandardPrompt>().map(|p| p.id()), Some(other), "the other question stays");
    assert_eq!((text(&h), steps(&h)), before);
}

/// The toggle's paragraph branch drops the same hidden text, so it asks the same question first (#11645).
#[test]
fn the_toggle_on_an_overflowing_box_asks_first_and_cancel_changes_nothing() {
    let mut h = harness();
    let before = (text(&h), steps(&h));
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "type.togglePointParagraph", json!({})).unwrap();
    h.run_steps(3);
    assert!(asking(&h), "the overflow warning opens");
    assert_eq!((text(&h), steps(&h)), before, "nothing changes before the answer");
    answer(&mut h, false, true);
    let (kept, point) = text(&h);
    assert!(point && kept.chars().count() < TEXT.chars().count(), "OK converts: {kept:?}");
    assert_eq!(steps(&h), before.1 + 1, "one history step");
}

#[test]
fn the_toggle_on_a_fitting_box_converts_without_asking() {
    let mut h = harness_with(json!({"x": 100.0, "y": 280.0, "text": "Hi", "font": "Arial", "size": 24, "box": [100.0, 280.0, 300.0, 200.0]}));
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "type.togglePointParagraph", json!({})).unwrap();
    h.run_steps(3);
    assert!(!asking(&h) && text(&h).1, "a fitting box converts at once");
}
