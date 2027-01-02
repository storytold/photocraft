//! #14175: Check Spelling asks before it passes a hidden or Lock All type layer (Skip, Cancel, Skip All), never checks
//! or changes one, and headless `list` reports them as skipped.

use craft::ui::dialog::{StackDialog as _, StandardPrompt};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use super::*;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A new document with these type layers, bottom to top: (name, text, hidden, locked). The bottom one is active.
fn document(session: &mut photocraft_engine::Session, layers: &[(&str, &str, bool, bool)]) {
    session.execute("file.new", json!({"width": 200, "height": 240, "background": "white"})).unwrap();
    for (i, (name, text, hidden, locked)) in layers.iter().enumerate() {
        let id = session.execute("type.create", json!({"x": 10, "y": 30 + 40 * i, "text": text, "name": name})).unwrap()["layer"].clone();
        if *hidden {
            session.execute("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
        }
        if *locked {
            session.execute("layer.setProps", json!({"layer": id, "locked": true})).unwrap();
        }
    }
    session.execute("layer.select", json!({"layer": layers[0].0})).unwrap();
}

/// The dialog host.
fn harness() -> H {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let ctx = app.ctx().clone();
    let h = Harness::builder().with_context(ctx).with_size(egui::vec2(1000.0, 700.0)).build_ui_state(|ui, app| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h
}

/// Edit › Check Spelling… as the menu runs it, Check All Layers on, in a new document with these type layers.
fn open(h: &mut H, layers: &[(&str, &str, bool, bool)]) {
    document(&mut h.state_mut().session, layers);
    h.state_mut().sync_views();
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

fn text(session: &photocraft_engine::Session, name: &str) -> String {
    let doc = &session.active().unwrap().doc;
    let layer = doc.walk().into_iter().find(|(_, _, l)| l.name == name).unwrap().2;
    let photocraft_doc::LayerContent::Text(t) = &layer.content else { panic!("not a type layer") };
    t.text.clone()
}

#[test]
fn a_hidden_layer_is_asked_about_when_the_run_reaches_it_and_skip_goes_on_with_the_next() {
    let mut h = harness();
    open(&mut h, &[("Low", "Teh cat", false, false), ("Ghost", "Frist secret", true, false), ("High", "Secnd dog", false, false)]);
    assert_eq!(word(&h).as_deref(), Some("Teh"));
    assert!(asked(&h).is_none(), "not asked before the run gets there");
    click(&mut h, "Ignore");
    assert_eq!(asked(&h), Some(("Ghost".into(), Pass::Hidden)));
    assert!(h.query_by_label_contains("\u{201c}Ghost\u{201d} is hidden").is_some(), "the name in curly quotes");
    click(&mut h, "Skip");
    assert!(asked(&h).is_none());
    assert_eq!(word(&h).as_deref(), Some("Secnd"), "the hidden layer's word is never shown");
    click(&mut h, "Change");
    assert_eq!(text(&h.state().session, "Ghost"), "Frist secret", "the hidden layer is never changed");
    assert_ne!(text(&h.state().session, "High"), "Secnd dog");
    // The last word is handled: "Spell check complete." ends the run.
    click(&mut h, "OK");

    // A hidden layer before the first word is asked about before the dialog opens.
    open(&mut h, &[("Ghost", "Frist secret", true, false), ("High", "Secnd dog", false, false)]);
    assert_eq!(asked(&h), Some(("Ghost".into(), Pass::Hidden)));
    assert!(word(&h).is_none(), "the dialog waits for the answer");
    // The question has "Don't show again", unticked, and Skip is the default answer.
    let fields = h.state().framework.dialogs.get::<StandardPrompt>().unwrap().json_fields().unwrap();
    assert_eq!((&fields["skip"], &fields["choice"]), (&json!(false), &json!("proceed")));
    click(&mut h, "Skip");
    assert_eq!(word(&h).as_deref(), Some("Secnd"));
}

#[test]
fn skip_all_passes_later_layers_of_its_kind_in_this_run_and_cancel_ends_a_run() {
    let mut h = harness();
    open(
        &mut h,
        &[
            ("Low", "Teh cat", false, false),
            ("Ghost 1", "Frist", true, false),
            ("Lock 1", "Lockd", false, true),
            ("Ghost 2", "Secnd", true, false),
            ("Lock 2", "Thrid", false, true),
            ("High", "Fourht dog", false, false),
        ],
    );
    click(&mut h, "Ignore");
    assert_eq!(asked(&h), Some(("Ghost 1".into(), Pass::Hidden)));
    click(&mut h, "Skip All");
    assert_eq!(asked(&h), Some(("Lock 1".into(), Pass::Locked)), "Skip All on a hidden layer still asks for a locked one");
    assert!(h.query_by_label_contains("\u{201c}Lock 1\u{201d} is locked").is_some());
    click(&mut h, "Skip All");
    assert!(asked(&h).is_none(), "the second hidden and locked layers are passed without asking");
    assert_eq!(word(&h).as_deref(), Some("Fourht"));
    click(&mut h, "Done");

    // The next run asks again, and Cancel ends the check at once and keeps the changes.
    open(&mut h, &[("Low", "Teh cat", false, false), ("Lock", "Lockd", false, true), ("High", "Secnd dog", false, false)]);
    click(&mut h, "Change");
    assert_eq!(asked(&h), Some(("Lock".into(), Pass::Locked)));
    click(&mut h, "Cancel");
    assert!(word(&h).is_none(), "the dialog closed");
    assert!(h.state().ui.type_panels.spell.is_none());
    assert!(crate::dialogs::alerts::prompt_tagged::<SpellAsk>(h.state()).is_none(), "no \"Spell check complete.\" after Cancel");
    assert!(h.state().framework.dialogs.get::<StandardPrompt>().is_none());
    assert_eq!(text(&h.state().session, "Low"), "The cat", "the change made before stays");
    assert_eq!(text(&h.state().session, "High"), "Secnd dog");
}

#[test]
fn headless_list_leaves_hidden_and_locked_layers_out_and_reports_them() {
    let mut s = photocraft_engine::Session::new();
    document(&mut s, &[("Low", "Teh cat", false, false), ("Ghost", "Teh ghost", true, false), ("Lock", "Teh lock", false, true)]);
    let ids: Vec<u64> = ["Ghost", "Lock"].iter().map(|n| s.active().unwrap().doc.walk().into_iter().find(|(_, _, l)| l.name == *n).unwrap().2.id.0).collect();
    let r = s.execute("edit.checkSpelling", json!({"action": "list"})).unwrap();
    let layers: Vec<u64> = r["misspellings"].as_array().unwrap().iter().map(|m| m["layer"].as_u64().unwrap()).collect();
    assert!(layers.iter().all(|l| !ids.contains(l)), "{r}");
    let skipped: Vec<(u64, &str)> = r["skipped"].as_array().unwrap().iter().map(|p| (p["layer"].as_u64().unwrap(), p["reason"].as_str().unwrap())).collect();
    assert_eq!(skipped, [(ids[0], "hidden"), (ids[1], "locked")]);
    // Change All over every layer passes the hidden one too.
    s.execute("edit.checkSpelling", json!({"action": "changeAll", "word": "Teh", "replace": "The"})).unwrap();
    assert_eq!(text(&s, "Low"), "The cat");
    assert_eq!(text(&s, "Ghost"), "Teh ghost");
}
