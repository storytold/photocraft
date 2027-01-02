//! View › Compare with Original (#28254): a document converted to another colour mode or bit depth since it was opened,
//! and one in Indexed Color or Bitmap, shows the opened image alone, and the kept view stays for the next document.

use egui::accesskit::Role;
use egui::{Key, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::prefs::SavedPrefsExt as _;
use serde_json::{Value, json};

use crate::canvas::compare_split::{COMMAND, CONVERTED_PREF, on, report};
use crate::{PhotocraftApp, Tool};

type H = Harness<'static, Box<PhotocraftApp>>;

/// An app with the preferences `prefs` and no document.
fn harness(prefs: Option<String>) -> H {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_step_dt(1.0 / 60.0).with_max_steps(64).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut session = photocraft_engine::Session::new();
        if let Some(prefs) = &prefs {
            session.load_prefs_json(prefs).unwrap();
        }
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), session, crate::Services::default());
        app.ui.tool = Tool::Brush;
        app
    });
    h.run_steps(4);
    h
}

fn new_document(h: &mut H, mode: &str, depth: u32) {
    h.state_mut().run("file.new", json!({"width": 64, "height": 48, "mode": mode, "depth": depth, "background": "white"})).unwrap();
    h.run_steps(4);
}

fn run(h: &mut H, id: &str, params: Value) {
    h.state_mut().run(id, params).unwrap_or_else(|error| panic!("{id}: {error}"));
    h.run_steps(4);
}

fn to_indexed(h: &mut H) {
    run(h, "image.mode.indexedColor", json!({"palette": "exact", "dither": "none", "forced": "none"}));
}

/// The active document's current image as a document of its own, opened in the mode and depth it now has.
fn reopened(h: &mut H) {
    let doc = (*h.state().session.active().unwrap().doc).clone();
    h.state_mut().session.add_document(doc, None);
    h.run_steps(4);
}

fn compare(h: &mut H, params: Value) -> Result<Value, String> {
    let ctx = h.ctx.clone();
    let answer = crate::menus::invoke(h.state_mut(), &ctx, COMMAND, params);
    h.run_steps(4);
    answer
}

fn stop(h: &mut H) {
    compare(h, json!({"on": false})).unwrap();
}

/// Whether the message about a converted document is open.
fn told(h: &H) -> bool {
    !crate::dialogs::alerts::alerts(h.state()).is_empty()
}

fn has_line(h: &H) -> bool {
    h.query_all_by_role(Role::Splitter).any(|node| node.accesskit_node().label().as_deref() == Some("Comparison Line"))
}

/// The View dropdown's entries that can be picked.
fn live_entries(h: &mut H) -> Vec<&'static str> {
    h.get_by_role_and_label(Role::ComboBox, "View").click();
    h.run_steps(4);
    let live = |label: &&str| !h.get_by_role_and_label(Role::ListBoxOption, label).accesskit_node().is_disabled();
    let live = ["Split Left/Right", "Split Top/Bottom", "Original Only"].into_iter().filter(live).collect();
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(on(h.state()), "Escape closes the list only");
    live
}

#[test]
fn a_converted_document_shows_only_the_opened_image_and_the_next_one_the_kept_view() {
    type Convert = fn(&mut H);
    let cases: [(&str, Convert, &str); 4] = [
        ("Grayscale", |h| run(h, "image.mode.grayscale", json!({})), "colorModeChanged"),
        ("Lab", |h| run(h, "image.mode.lab", json!({})), "colorModeChanged"),
        ("Indexed Color", to_indexed, "colorModeChanged"),
        ("16 bits", |h| run(h, "image.mode.bits16", json!({})), "bitDepthChanged"),
    ];
    let mut h = harness(None);
    new_document(&mut h, "rgb", 8);
    compare(&mut h, json!({"view": "topBottom"})).unwrap();
    stop(&mut h);
    // The message has its own test.
    h.state_mut().ui.compare_converted_told = true;
    for (case, convert, why) in cases {
        new_document(&mut h, "rgb", 8);
        convert(&mut h);
        let answer = compare(&mut h, json!({})).unwrap();
        assert_eq!(answer, json!({"on": true, "position": null, "view": "single", "singleOnly": why}), "{case}");
        assert_eq!((report(h.state()), has_line(&h)), (answer.clone(), false), "{case}");
        assert_eq!(live_entries(&mut h), ["Original Only"], "{case}");
        for refused in [json!({"view": "leftRight"}), json!({"view": "topBottom", "position": 0.5}), json!({"position": 0.5})] {
            assert!(compare(&mut h, refused.clone()).is_err(), "{case}: {refused}");
            assert_eq!(report(h.state()), answer, "{case}: {refused} changes nothing");
        }
        // The only view there is, asked for or not, is no choice to keep, also while the comparison ends or is off.
        compare(&mut h, json!({"view": "single"})).unwrap();
        assert!(compare(&mut h, json!({"on": false, "view": "leftRight"})).is_err() && on(h.state()), "{case}: a refusal ends nothing");
        stop(&mut h);
        assert!(compare(&mut h, json!({"view": "leftRight"})).is_err() && !on(h.state()), "{case}: a refusal starts nothing");
        compare(&mut h, json!({"on": false, "view": "single"})).unwrap();

        new_document(&mut h, "rgb", 8);
        assert_eq!(compare(&mut h, json!({})).unwrap()["view"], "topBottom", "{case}: the next document");
        assert!(has_line(&h), "{case}");
        stop(&mut h);
    }
}

#[test]
fn undoing_the_conversion_brings_the_split_back() {
    let mut h = harness(None);
    new_document(&mut h, "rgb", 8);
    run(&mut h, "image.mode.bits16", json!({}));
    assert_eq!(report(h.state())["view"], "single");
    run(&mut h, "edit.undo", json!({}));
    let answer = compare(&mut h, json!({})).unwrap();
    assert_eq!((&answer["view"], answer.get("singleOnly")), (&json!("leftRight"), None));
}

#[test]
fn unconverted_documents_keep_the_split_except_indexed_color_and_bitmap() {
    let mut h = harness(None);
    for (mode, depth) in [("cmyk", 8), ("cmyk", 16), ("grayscale", 8), ("lab", 8), ("rgb", 16), ("rgb", 32)] {
        new_document(&mut h, mode, depth);
        let answer = compare(&mut h, json!({})).unwrap();
        assert_eq!((&answer["view"], answer.get("singleOnly")), (&json!("leftRight"), None), "{mode} {depth}");
        assert_eq!(live_entries(&mut h).len(), 3, "{mode} {depth}");
        assert!(has_line(&h) && !told(&h), "{mode} {depth}");
        stop(&mut h);
    }
    type Convert = fn(&mut H);
    let bitmap: Convert = |h| {
        run(h, "image.mode.grayscale", json!({}));
        run(h, "image.mode.bitmap", json!({"method": "threshold"}));
    };
    for (case, convert) in [("Indexed Color", to_indexed as Convert), ("Bitmap", bitmap)] {
        new_document(&mut h, "rgb", 8);
        convert(&mut h);
        reopened(&mut h);
        let answer = compare(&mut h, json!({})).unwrap();
        assert_eq!((&answer["view"], &answer["singleOnly"]), (&json!("single"), &json!("colorMode")), "{case}");
        assert_eq!(live_entries(&mut h), ["Original Only"], "{case}");
        assert!(!has_line(&h) && !told(&h), "{case}: nothing was converted since it was opened");
        stop(&mut h);
    }
}

/// A new document, converted to 16 bits, with the comparison on.
fn compare_converted(h: &mut H) {
    new_document(h, "rgb", 8);
    run(h, "image.mode.bits16", json!({}));
    compare(h, json!({})).unwrap();
}

#[test]
fn the_message_comes_once_per_session_until_it_is_switched_off() {
    let mut h = harness(None);
    // With the single view chosen there is no split to miss.
    new_document(&mut h, "rgb", 8);
    compare(&mut h, json!({"view": "single"})).unwrap();
    stop(&mut h);
    compare_converted(&mut h);
    assert!(!told(&h));
    stop(&mut h);
    new_document(&mut h, "rgb", 8);
    compare(&mut h, json!({"view": "leftRight"})).unwrap();
    stop(&mut h);

    // Asked for by name, the single view is no loss either, and the message is still to come.
    new_document(&mut h, "rgb", 8);
    run(&mut h, "image.mode.bits16", json!({}));
    compare(&mut h, json!({"view": "single"})).unwrap();
    assert!(!told(&h));
    stop(&mut h);

    compare_converted(&mut h);
    assert!(told(&h) && on(h.state()));
    h.get_by_role(Role::Dialog).get_by_label_contains("color mode or bit depth has changed");
    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(!told(&h) && on(h.state()), "Escape closes the message and leaves the comparison on");
    stop(&mut h);
    new_document(&mut h, "rgb", 8);
    run(&mut h, "image.mode.grayscale", json!({}));
    assert_eq!(compare(&mut h, json!({})).unwrap()["view"], "single");
    assert!(!told(&h), "the other change is silent in the same session");
    stop(&mut h);

    // The next session says it again; the ticked box then switches it off for good.
    let mut h = harness(Some(h.state().session.prefs_to_json()));
    compare_converted(&mut h);
    assert!(told(&h));
    h.get_by_role(Role::Dialog).get_by_role_and_label(Role::CheckBox, "Don't show again").click();
    h.run_steps(4);
    h.get_by_role(Role::Dialog).get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);
    assert!(!told(&h));
    let mut h = harness(Some(h.state().session.prefs_to_json()));
    compare_converted(&mut h);
    assert!(!told(&h) && report(h.state())["view"] == "single");
    stop(&mut h);

    // Reset All Warning Dialogs brings it back.
    run(&mut h, photocraft_engine::prefs::RESET_WARNING_DIALOGS, json!({}));
    assert!(!crate::dialogs::alerts::dismissed(h.state(), CONVERTED_PREF));
    compare_converted(&mut h);
    assert!(told(&h));
}
