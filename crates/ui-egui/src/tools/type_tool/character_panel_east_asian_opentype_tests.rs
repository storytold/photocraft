//! The Character panel's East Asian OpenType buttons (#21404): Proportional Metrics, Kana and Roman Italics follow the
//! eight OpenType buttons in the Type › OpenType menu's order and are enabled and pressed as their menu rows are: Kana
//! and Roman Italics need Japanese text in a font that has the feature (`hkna` / `ital`), Proportional Metrics is
//! greyed and pressed. A pixel layer selected beside the type layer greys only the menu's rows (#32344). A click writes the feature through the row's command.

use egui::accesskit::Toggled;
use egui::{Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp;

type H = Harness<'static, Box<PhotocraftApp>>;

const PROPORTIONAL: &str = "Proportional Metrics";
const KANA: &str = "Kana";
const ITALICS: &str = "Roman Italics";
/// The buttons with their Type › OpenType commands.
const ROWS: [(&str, &str); 3] = [(PROPORTIONAL, "type.openType.proportionalMetrics"), (KANA, "type.openType.kana"), (ITALICS, "type.openType.romanItalics")];

/// A face with `hkna` and `ital`, registered once in the shared font library: the bundled Inter with `ss01` and `ss02`
/// renamed.
fn kana_font() -> &'static str {
    const FAMILY: &str = "Kana Italics Panel Test";
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let face = photocraft_testkit::fonts::face_with_features(&photocraft_text::fonts::INTER_REGULAR, FAMILY, &[(b"ss01", b"hkna"), (b"ss02", b"ital")])
            .expect("Inter has ss01 and ss02");
        let families = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner()).fonts.register_font_data(face);
        assert!(families.iter().any(|f| f == FAMILY), "{FAMILY} is registered: {families:?}");
    });
    FAMILY
}

/// One selected type layer: "kana abc" in `font`, its text language `language`.
fn one_layer(font: &str, language: &str) -> (Box<PhotocraftApp>, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
    app.sync_views();
    app.ui.tool = crate::state::Tool::Type;
    let made = app.run("type.create", json!({"text": "kana abc", "font": font, "size": 24, "x": 40, "y": 80, "language": language})).unwrap();
    let id = LayerId(made["layer"].as_u64().unwrap());
    app.run("layer.select", json!({"layer": id.0, "mode": "replace"})).unwrap();
    (app, id)
}

fn harness(app: Box<PhotocraftApp>) -> H {
    // Wait for the font scan: while it runs the panels repaint every 100 ms and `Harness::run` gives up.
    let _ = photocraft_text::shared();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(760.0, 1400.0)).with_max_steps(16).build_app(
        move |ui, app: &mut PhotocraftApp| {
            ui.set_width(340.0);
            super::character_panel(app, ui, false);
        },
        app,
    );
    h.run_steps(4);
    h
}

fn pressed(h: &H, label: &str) -> Option<Toggled> {
    h.get_by_label(label).accesskit_node().toggled()
}

fn greyed(h: &H, label: &str) -> bool {
    h.get_by_label(label).accesskit_node().is_disabled()
}

/// Whether the feature `tag` is on at character `ci` of the layer `id`.
fn feature_on(app: &PhotocraftApp, id: LayerId, ci: usize, tag: &str) -> bool {
    let text = super::super::text_layer(&app.session.active().unwrap().doc, id).unwrap();
    photocraft_engine::type_extra_cmds::feature_on_at(text, ci, tag)
}

fn history(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.entries().len()
}

/// Whether `first` comes before `second` in reading order: on an earlier line of the wrapped row, or to its left on
/// the same line.
fn reads_before(first: Rect, second: Rect) -> bool {
    let same_line = (first.center().y - second.center().y).abs() < first.height().min(second.height()) / 2.0;
    if same_line { first.center().x < second.center().x } else { first.center().y < second.center().y }
}

#[test]
fn the_three_buttons_follow_the_eight_in_the_menu_order() {
    let h = harness(one_layer(kana_font(), "ja").0);
    let order = ["Fractions", PROPORTIONAL, KANA, ITALICS];
    let rects: Vec<Rect> = order.iter().map(|label| h.get_by_label(label).rect()).collect();
    for (pair, labels) in rects.windows(2).zip(order.windows(2)) {
        assert!(reads_before(pair[0], pair[1]), "{} comes before {}: {pair:?}", labels[0], labels[1]);
    }
    assert!(greyed(&h, PROPORTIONAL), "Proportional Metrics is greyed");
    assert_eq!(pressed(&h, PROPORTIONAL), Some(Toggled::True), "and pressed, as its menu row is checked");
}

/// #32338: the eight buttons before them read and switch their features as the menu rows do. Contextual Alternates is on
/// without an entry, as the text is drawn, and where the runs differ a button follows the first, as its row does.
#[test]
fn the_eight_buttons_show_and_switch_their_features() {
    let (app, id) = one_layer("Inter", "en-US");
    let mut h = harness(app);
    for (tag, command, label) in super::OPENTYPE_BUTTONS {
        let starts_on = matches!(tag, "liga" | "calt");
        for on in [starts_on, !starts_on, starts_on] {
            assert_eq!(feature_on(h.state(), id, 0, tag), on, "{label}");
            assert_eq!(pressed(&h, label), Some(Toggled::from(on)), "{label} shows its feature");
            h.get_by_label(label).click();
            h.run();
        }
        h.state_mut().run(command, json!({"on": true})).unwrap();
        h.state_mut().run(command, json!({"range": [4, 8], "on": false})).unwrap();
        h.run();
        assert_eq!(crate::view_cmds::checked(h.state(), command), Some(true), "{label}: the row follows the first run");
        assert_eq!(pressed(&h, label), Some(Toggled::True), "{label} shows what its row shows");
        // At a caret the button reads the caret's style: here the second run's, after character 5.
        h.state_mut().ui.text_edit = Some(crate::state::TextEdit {
            layer: id.0,
            document: None,
            caret: 6,
            anchor: 6,
            session: "opentype-caret".into(),
            created: false,
            mask: false,
            mask_start_mode: None,
            vertical_mask: false,
        });
        h.run_steps(4);
        assert_eq!(pressed(&h, label), Some(Toggled::False), "{label} at a caret");
        h.state_mut().ui.text_edit = None;
        h.run();
        h.get_by_label(label).click();
        h.run();
        assert!(!feature_on(h.state(), id, 0, tag) && !feature_on(h.state(), id, 4, tag), "{label} switches both runs off");
    }
}

#[test]
fn kana_and_roman_italics_are_enabled_as_their_menu_rows_are() {
    let cases = [
        ("Inter", "ja", false, "Japanese text in a font with neither feature"),
        (kana_font(), "ja", true, "Japanese text in a font with both"),
        (kana_font(), "en-US", false, "English text in a font with both"),
    ];
    for (font, language, enabled, case) in cases {
        let h = harness(one_layer(font, language).0);
        for (label, command) in ROWS {
            assert_eq!(greyed(&h, label), !crate::menus::is_enabled(h.state(), command), "{label} is greyed as its menu row is: {case}");
        }
        for label in [KANA, ITALICS] {
            assert_eq!(!greyed(&h, label), enabled, "{label} on {case}");
        }
    }
}

/// A pixel layer selected beside the type layer greys the menu's rows, not the panel's buttons (#32344).
#[test]
fn a_pixel_layer_in_the_selection_leaves_the_buttons_enabled() {
    let (mut app, id) = one_layer(kana_font(), "ja");
    let pixel = app.run("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    app.run("layer.select", json!({"layer": pixel, "mode": "replace"})).unwrap();
    app.run("layer.select", json!({"layer": id.0, "mode": "add"})).unwrap();
    let h = harness(app);
    assert!(!crate::menus::is_enabled(h.state(), "type.openType.kana"), "the menu row is greyed");
    assert!(!greyed(&h, KANA) && !greyed(&h, ITALICS), "the panel's buttons stay");
}

#[test]
fn a_greyed_kana_takes_no_click() {
    let (app, id) = one_layer("Inter", "ja");
    let steps = history(&app);
    let mut h = harness(app);
    h.get_by_label(KANA).click();
    h.run();
    assert!(!feature_on(h.state(), id, 0, "hkna"), "the font has no hkna: nothing is written");
    assert_eq!(history(h.state()), steps, "no history step");
}

#[test]
fn a_click_writes_the_feature_and_the_button_shows_it() {
    let (app, id) = one_layer(kana_font(), "ja");
    let steps = history(&app);
    let mut h = harness(app);
    assert_eq!(pressed(&h, KANA), Some(Toggled::False), "Kana starts off");

    h.get_by_label(KANA).click();
    h.run();
    assert!(feature_on(h.state(), id, 0, "hkna") && feature_on(h.state(), id, 7, "hkna"), "Kana is on for the whole Japanese run");
    assert!(!feature_on(h.state(), id, 0, "ital"), "Roman Italics is untouched");
    assert_eq!(history(h.state()), steps + 1, "one history step");
    assert_eq!(pressed(&h, KANA), Some(Toggled::True), "the button shows the run's Kana");

    h.get_by_label(ITALICS).click();
    h.run();
    assert!(feature_on(h.state(), id, 0, "ital"), "Roman Italics is on");
    assert_eq!(pressed(&h, ITALICS), Some(Toggled::True));

    h.get_by_label(KANA).click();
    h.run();
    assert!(!feature_on(h.state(), id, 0, "hkna"), "a second click turns Kana off");
    assert_eq!(pressed(&h, KANA), Some(Toggled::False));
}
