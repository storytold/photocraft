//! #28337: a preset saved from the A4 card keeps the exact page (210 x 297 mm) next to its pixels, so its card and
//! Preset Details read it again when File › New is reopened and after a restart.

use craft::ui::runtime::env::UnitKind;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::Session;
use photocraft_engine::prefs::SavedPrefsExt;
use photocraft_engine::presets::PresetsExt;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::new_doc_remember_tests::{AppHarness, app, harness, open, options, press_create, set_options};

const PIXELS: (u32, u32) = (2480, 3508);
const MM_PER_INCH: f64 = 25.4;

fn pick_tab(h: &mut AppHarness, title: &str) {
    h.query_all_by_label(title).next().unwrap_or_else(|| panic!("the {title} tab is shown")).click();
    h.run_steps(3);
}

/// The text of the card named `card`, which is clicked.
fn pick_card(h: &mut AppHarness, card: &str) -> String {
    let node = h.query_all_by_label_contains(card).find(|n| n.accesskit_node().label().is_some_and(|l| l.contains("ppi"))).expect("the card is shown");
    let text = node.accesskit_node().label().unwrap_or_default();
    node.click();
    h.run_steps(3);
    text
}

/// Picks the A4 card in millimetres, and saves it as the preset `name` when one is given.
fn choose_a4(h: &mut AppHarness, save_as: Option<&str>) -> craft::ui::dialog::DialogId {
    let id = open(h);
    pick_tab(h, "Print");
    pick_card(h, "A4");
    let mut shown = options(h.state(), id);
    assert_eq!((shown.size.width, shown.size.height), PIXELS);
    shown.unit = UnitKind::Millimetres;
    set_options(h, id, &shown);
    if let Some(name) = save_as {
        save_preset(h, name);
    }
    id
}

/// Saves the settings shown as the preset `name` with the dialog's own controls.
fn save_preset(h: &mut AppHarness, name: &str) {
    h.get_by_label("Save Document Preset").click();
    h.run_steps(3);
    h.event(egui::Event::Text(name.into()));
    h.run_steps(1);
    h.get_by_label("Save Preset").click();
    h.run_steps(3);
}

/// Types `value` in the number field `label`.
fn type_size(h: &mut AppHarness, label: &str, value: &str) {
    let field = |h: &AppHarness| h.query_all_by_label(label).find(|n| n.accesskit_node().value().is_some()).map(|n| n.rect().center());
    let at = field(h).unwrap_or_else(|| panic!("the {label} field is shown"));
    h.query_all_by_label(label).find(|n| n.rect().center() == at).unwrap().click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(2);
    h.event(egui::Event::Text(value.into()));
    h.run_steps(2);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
}

/// The page the settings show, in millimetres.
fn page_mm(options: &craft::ui::patterns::form_dialogs::DocumentOptions) -> Option<[f64; 2]> {
    options.paper.map(|sides| sides.map(|side| (side * MM_PER_INCH * 1000.0).round() / 1000.0))
}

fn restarted(h: &AppHarness) -> Box<PhotocraftApp> {
    let mut app = app();
    app.session.load_prefs_json(&h.state().session.prefs_to_json()).unwrap();
    app
}

/// Opens File › New, clicks the preset and creates its document.
fn reopen_and_create(h: &mut AppHarness, when: &str) {
    let id = open(h);
    pick_tab(h, "Saved");
    let card = pick_card(h, "My page");
    assert!(card.contains("210 × 297 mm @ 300 ppi"), "{when}: the card reads {card:?}");
    let shown = options(h.state(), id);
    assert_eq!((shown.unit, page_mm(&shown)), (UnitKind::Millimetres, Some([210.0, 297.0])), "{when}: Preset Details");
    assert!(press_create(h, id), "{when}: Create is enabled");
    let doc = &h.state().session.active().expect("a document was created").doc;
    assert_eq!(((doc.size.width, doc.size.height), doc.resolution_dpi), (PIXELS, 300.0), "{when}");
}

#[test]
fn a_preset_saved_from_a4_reads_the_exact_page_after_reopening_and_a_restart() {
    let mut h = harness(app());
    let id = choose_a4(&mut h, Some("My page"));
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.cancel_by_id(&ctx, id);
    h.run_steps(3);
    reopen_and_create(&mut h, "reopened");
    let mut again = harness(restarted(&h));
    reopen_and_create(&mut again, "after a restart");
}

/// Recent is stored with the same settings, so its card keeps the page too.
#[test]
fn a_recent_document_keeps_the_exact_page() {
    let mut h = harness(app());
    let id = choose_a4(&mut h, None);
    assert!(press_create(&mut h, id));
    let app = restarted(&h);
    let recent = super::to_options(&app.session.presets().recent_documents[0]);
    assert_eq!((page_mm(&recent), recent.size.width, recent.size.height), (Some([210.0, 297.0]), PIXELS.0, PIXELS.1));
}

/// A side typed in the dialog replaces that side of the page: the preset must not go on reading 210 x 297 mm.
#[test]
fn another_size_does_not_keep_the_old_page() {
    for (sides, size, card_text) in [
        (&[("Width", "254")][..], (3000, 3508), "254 × 297 mm @ 300 ppi"),
        (&[("Width", "254"), ("Height", "127")][..], (3000, 1500), "254 × 127 mm @ 300 ppi"),
    ] {
        let mut h = harness(app());
        let id = choose_a4(&mut h, None);
        for (label, millimetres) in sides {
            type_size(&mut h, label, millimetres);
        }
        save_preset(&mut h, "My page");
        let ctx = h.ctx.clone();
        h.state_mut().framework.dialogs.cancel_by_id(&ctx, id);
        h.run_steps(3);
        let id = open(&mut h);
        pick_tab(&mut h, "Saved");
        let card = pick_card(&mut h, "My page");
        assert!(card.contains(card_text), "{sides:?}: the card reads {card:?}");
        assert!(press_create(&mut h, id));
        let created = h.state().session.active().expect("a document was created").doc.size;
        assert_eq!((created.width, created.height), size, "{sides:?}");
    }
}

fn save(s: &mut Session, name: &str, settings: Value) -> Result<Value, String> {
    s.execute("document.presets.save", json!({"name": name, "settings": settings})).map_err(|e| e.to_string())
}

#[test]
fn the_params_of_a_preset_with_a_page_still_work_in_file_new() {
    let mut s = Session::new();
    let a4 = json!({"width": 2480, "height": 3508, "resolution": 300, "unit": "mm", "paper": [210.0 / MM_PER_INCH, 297.0 / MM_PER_INCH]});
    save(&mut s, "My page", a4).unwrap();
    let got = s.execute("document.presets.get", json!({"name": "My page"})).unwrap();
    let params = got["params"].clone();
    assert!(params.is_object() && params.get("paper").is_none(), "{got}");
    s.execute("file.new", params).unwrap();
    let doc = &s.active().unwrap().doc;
    assert_eq!((doc.size.width, doc.size.height), PIXELS);
}

#[test]
fn presets_with_pixels_only_load_and_store_as_before_and_a_wrong_page_is_refused() {
    let mut s = Session::new();
    save(&mut s, "Pixels", json!({"width": 2480, "height": 3508, "resolution": 300, "unit": "mm"})).unwrap();
    assert!(!s.prefs_to_json().contains("\"paper\""), "a preset without a page is stored as before");
    let mut next = Session::new();
    next.load_prefs_json(&s.prefs_to_json()).unwrap();
    let options = super::to_options(&next.presets().documents[0].settings);
    assert_eq!((options.paper, options.size.width, options.size.height), (None, PIXELS.0, PIXELS.1));
    for paper in [json!([0, 11]), json!([-8.5, 11]), json!([8.5]), json!("a4")] {
        let settings = json!({"width": 2480, "height": 3508, "paper": paper});
        assert!(save(&mut s, "Wrong", settings.clone()).is_err(), "{paper}");
        assert!(s.execute("file.new", settings).is_err(), "{paper}");
    }
    assert!(s.active().is_none() && s.presets().recent_documents.is_empty());
    assert_eq!(s.presets().documents.len(), 1);
}
