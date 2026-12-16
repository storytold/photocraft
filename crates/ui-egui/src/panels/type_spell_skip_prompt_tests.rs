//! #14175: Check Spelling asks before it passes a hidden or Lock All type layer (Skip, Cancel, Skip All), never checks
//! or changes one, and headless `list` reports them as skipped.

use craft::ui::dialog::{StackDialog as _, StandardPrompt};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use super::*;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A document with these type layers, bottom to top: (name, text, hidden, locked). The bottom one is active.
fn harness(layers: &[(&str, &str, bool, bool)]) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 400, "background": "white"})).unwrap();
    for (i, (name, text, hidden, locked)) in layers.iter().enumerate() {
        let id = app.run("type.create", json!({"x": 10, "y": 30 + 40 * i, "text": text, "name": name})).unwrap()["layer"].clone();
        if *hidden {
            app.run("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
        }
        if *locked {
            app.run("layer.setProps", json!({"layer": id, "locked": true})).unwrap();
        }
    }
    app.run("layer.select", json!({"layer": layers[0].0})).unwrap();
    app.sync_views();
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_context(ctx).with_size(egui::vec2(1000.0, 700.0)).build_ui_state(|ui, app| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    h
}

/// Edit › Check Spelling… as the menu runs it, Check All Layers on.
fn open(h: &mut H) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.checkSpelling", json!({"allLayers": true})).unwrap();
    h.run_steps(3);
}

fn click(h: &mut H, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(3);
}

/// The word the Check Spelling dialog shows, `None` while it is not open.
fn word(h: &H) -> Option<String> {
    h.state().framework.dialogs.get::<CheckSpellingDialog>().map(|d| d.current().map_or_else(String::new, |item| item.word.clone()))
}

/// The run's skip question that is open: the asked layer's name and why.
fn asked(h: &H) -> Option<(String, Pass)> {
    let app = h.state();
    match crate::dialogs::alerts::prompt_tag::<SpellAsk>(app)? {
        SpellAsk::Skip { layer, why } => Some((app.session.active()?.doc.layer(*layer)?.name.clone(), *why)),
        SpellAsk::Complete => None,
    }
}

fn text(h: &H, name: &str) -> String {
    let doc = &h.state().session.active().unwrap().doc;
    let layer = doc.walk().into_iter().find(|(_, _, l)| l.name == name).unwrap().2;
    let photocraft_doc::LayerContent::Text(t) = &layer.content else { panic!("not a type layer") };
    t.text.clone()
}

#[test]
fn a_hidden_layer_is_asked_about_when_reached_and_skip_goes_on_with_the_next() {
    let mut h = harness(&[("Low", "Teh cat", false, false), ("Ghost", "Frist secret", true, false), ("High", "Secnd dog", false, false)]);
    open(&mut h);
    assert_eq!(word(&h).as_deref(), Some("Teh"));
    assert!(asked(&h).is_none(), "not asked before the run gets there");
    click(&mut h, "Ignore");
    assert_eq!(asked(&h), Some(("Ghost".into(), Pass::Hidden)));
    assert!(h.query_by_label_contains("\u{201c}Ghost\u{201d} is hidden").is_some(), "the name in curly quotes");
    click(&mut h, "Skip");
    assert!(asked(&h).is_none());
    assert_eq!(word(&h).as_deref(), Some("Secnd"), "the hidden layer's word is never shown");
    click(&mut h, "Change");
    assert_eq!(text(&h, "Ghost"), "Frist secret", "the hidden layer is never changed");
    assert_ne!(text(&h, "High"), "Secnd dog");
}

#[test]
fn skip_all_passes_later_layers_of_its_kind_and_still_asks_for_the_other_kind() {
    let mut h = harness(&[
        ("Low", "Teh cat", false, false),
        ("Ghost 1", "Frist", true, false),
        ("Lock 1", "Lockd", false, true),
        ("Ghost 2", "Secnd", true, false),
        ("Lock 2", "Thrid", false, true),
        ("High", "Fourht dog", false, false),
    ]);
    open(&mut h);
    click(&mut h, "Ignore");
    assert_eq!(asked(&h), Some(("Ghost 1".into(), Pass::Hidden)));
    click(&mut h, "Skip All");
    assert_eq!(asked(&h), Some(("Lock 1".into(), Pass::Locked)), "Skip All on a hidden layer still asks for a locked one");
    assert!(h.query_by_label_contains("\u{201c}Lock 1\u{201d} is locked").is_some());
    click(&mut h, "Skip All");
    assert!(asked(&h).is_none(), "the second hidden and locked layers are passed without asking");
    assert_eq!(word(&h).as_deref(), Some("Fourht"));
}

#[test]
fn cancel_ends_the_check_at_once_and_keeps_the_changes() {
    let mut h = harness(&[("Low", "Teh cat", false, false), ("Lock", "Lockd", false, true), ("High", "Secnd dog", false, false)]);
    open(&mut h);
    click(&mut h, "Change");
    assert_eq!(asked(&h), Some(("Lock".into(), Pass::Locked)));
    click(&mut h, "Cancel");
    assert!(word(&h).is_none(), "the dialog closed");
    assert!(h.state().ui.type_panels.spell.is_none());
    assert!(crate::dialogs::alerts::prompt_tagged::<SpellAsk>(h.state()).is_none(), "no \"Spell check complete.\" after Cancel");
    assert!(h.state().framework.dialogs.get::<StandardPrompt>().is_none());
    assert_eq!(text(&h, "Low"), "The cat", "the change made before stays");
    assert_eq!(text(&h, "High"), "Secnd dog");
}

#[test]
fn a_hidden_first_layer_is_asked_about_before_the_dialog_opens() {
    let mut h = harness(&[("Ghost", "Frist secret", true, false), ("High", "Secnd dog", false, false)]);
    open(&mut h);
    assert_eq!(asked(&h), Some(("Ghost".into(), Pass::Hidden)));
    assert!(word(&h).is_none(), "the dialog waits for the answer");
    // The question has "Don't show again", unticked, and Skip is the default answer.
    let fields = h.state().framework.dialogs.get::<StandardPrompt>().unwrap().json_fields().unwrap();
    assert_eq!((&fields["skip"], &fields["choice"]), (&json!(false), &json!("proceed")));
    click(&mut h, "Skip");
    assert_eq!(word(&h).as_deref(), Some("Secnd"));
}

#[test]
fn headless_list_leaves_hidden_and_locked_layers_out_and_reports_them() {
    let mut h = harness(&[("Low", "Teh cat", false, false), ("Ghost", "Teh ghost", true, false), ("Lock", "Teh lock", false, true)]);
    let app = h.state_mut();
    let ids: Vec<u64> =
        ["Ghost", "Lock"].iter().map(|n| app.session.active().unwrap().doc.walk().into_iter().find(|(_, _, l)| l.name == *n).unwrap().2.id.0).collect();
    let r = app.run("edit.checkSpelling", json!({"action": "list"})).unwrap();
    let layers: Vec<u64> = r["misspellings"].as_array().unwrap().iter().map(|m| m["layer"].as_u64().unwrap()).collect();
    assert!(layers.iter().all(|l| !ids.contains(l)), "{r}");
    let skipped: Vec<(u64, &str)> = r["skipped"].as_array().unwrap().iter().map(|s| (s["layer"].as_u64().unwrap(), s["reason"].as_str().unwrap())).collect();
    assert_eq!(skipped, [(ids[0], "hidden"), (ids[1], "locked")]);
    // Change All over every layer passes the hidden one too.
    app.run("edit.checkSpelling", json!({"action": "changeAll", "word": "Teh", "replace": "The"})).unwrap();
    assert_eq!(text(&h, "Low"), "The cat");
    assert_eq!(text(&h, "Ghost"), "Teh ghost");
}
