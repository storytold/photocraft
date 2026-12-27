//! Kerning, case, position and the vertical Roman alignment on the first page of Character Style Options (#28052).

use egui::accesskit::{Role, Toggled};
use egui::{Event, Key, Modifiers, PointerButton, Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use photocraft_doc::text::{Caps, CharStyle, FontBaseline, Kerning};
use photocraft_doc::{LayerContent, LayerId};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::panels::type_panels_ui::{options_dialog, styles};

pub(crate) type Window = Harness<'static, Box<PhotocraftApp>>;

const ROMAN: &str = "Standard vertical Roman alignment";

/// The style panel and the dialogs over a document with two type layers in the style "Strong", which sets `attrs`.
fn window(paragraph: bool, attrs: Value) -> (Window, [u64; 2], u32) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("prefs.set", json!({"path": "interface.language", "value": "en"})).unwrap();
    app.run("file.new", json!({"width": 300, "height": 160, "background": "transparent"})).unwrap();
    let prefix = if paragraph { "type.paragraphStyle" } else { "type.characterStyle" };
    let new = json!({"name": "Strong", "fromSelection": false, "attrs": attrs});
    let style = app.run(&format!("{prefix}.new"), new).unwrap()["id"].as_u64().unwrap();
    let layers = ["One", "Two"].map(|text| {
        let layer = app.run("type.create", json!({"x": 10, "y": 60, "text": text, "size": 30})).unwrap()["layer"].as_u64().unwrap();
        app.run(&format!("{prefix}.apply"), json!({"id": style, "layer": layer, "clearOverrides": true})).unwrap();
        layer
    });
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1000.0, 700.0)).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            styles::panel(app, ui, paragraph);
            crate::dialogs::run(app, ui);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::studio());
    h.run_steps(4);
    (h, layers, u32::try_from(style).unwrap())
}

/// [`window`] with the options of its character style open.
pub(crate) fn opened(attrs: Value) -> (Window, [u64; 2]) {
    let (mut h, layers, style) = window(false, attrs);
    options_dialog::open(h.state_mut(), style).unwrap();
    h.run_steps(4);
    (h, layers)
}

/// The attributes the pending style sets.
pub(crate) fn pending(h: &Window) -> Value {
    let open = h.state().framework.dialogs.open_dialogs();
    let fields = open.into_iter().find(|open| open.key.as_deref() == Some(options_dialog::KEY)).and_then(|open| open.fields);
    fields.expect("the options are open")["attrs"].clone()
}

/// The attributes the document's style sets.
fn stored(h: &Window) -> Value {
    json!(h.state().session.active().unwrap().doc.text_styles.character[0].attrs)
}

fn text_style(h: &Window, layer: u64) -> CharStyle {
    let doc = &h.state().session.active().unwrap().doc;
    let LayerContent::Text(text) = &doc.layer(LayerId(layer)).unwrap().content else { panic!("a type layer") };
    text.char_runs()[0].style.clone()
}

/// The control of `role` named `label`: its bounds, value and check.
fn control(h: &Window, role: Role, label: &str) -> (Rect, Option<String>, Option<Toggled>) {
    let named = |n: &egui_kittest::Node<'_>| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label);
    let node = h.query_all_by_role(role).find(named).unwrap_or_else(|| panic!("{role:?} {label}"));
    (node.rect(), node.accesskit_node().value(), node.accesskit_node().toggled())
}

fn press(h: &mut Window, at: egui::Pos2) {
    h.event(Event::PointerMoved(at));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(5);
}

pub(crate) fn click(h: &mut Window, role: Role, label: &str) {
    let at = control(h, role, label).0.center();
    press(h, at);
}

fn include(h: &mut Window, row: &str) {
    click(h, Role::CheckBox, &format!("Include {row}"));
}

fn type_kerning(h: &mut Window, text: &str) {
    type_number(h, "Kerning", text);
}

/// Types `text` over what the number field `field` holds and commits it.
pub(crate) fn type_number(h: &mut Window, field: &str, text: &str) {
    click(h, Role::SpinButton, field);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(2);
    h.event(Event::Text(text.to_owned()));
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(4);
}

/// Closes the alert over the options, when one is open.
pub(crate) fn close_alert(h: &mut Window) {
    if let Some(alert) = h.query_by_role(Role::AlertDialog) {
        alert.get_by_label("OK").click();
        h.run_steps(4);
    }
}

/// Opens the list of the Kerning field.
fn open_kerning_list(h: &mut Window) {
    h.get_by_role_and_label(Role::SpinButton, "Kerning").get_by_role_and_label(Role::Button, "Presets").click();
    h.run_steps(5);
}

/// The names in the open list, from top to bottom.
fn listed(h: &Window) -> Vec<String> {
    let mut rows: Vec<(f32, String)> =
        h.query_all_by_role(Role::ListBoxOption).map(|n| (n.rect().top(), n.accesskit_node().label().unwrap_or_default())).collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    rows.into_iter().map(|(_, name)| name).collect()
}

/// Picks `choice` in the list `label`.
fn choose(h: &mut Window, label: &str, choice: &str) {
    click(h, Role::ComboBox, label);
    pick(h, choice);
}

/// Picks `choice` in the open list.
fn pick(h: &mut Window, choice: &str) {
    let at = h.query_all_by_role(Role::ListBoxOption).find(|n| n.accesskit_node().label().as_deref() == Some(choice)).expect("the choice").rect().center();
    press(h, at);
}

#[test]
fn the_first_page_places_the_four_controls_and_shows_them_whole() {
    let (h, _) = opened(json!({"kerning": 0, "caps": "normal", "baseline": "normal", "rotateRoman": false}));
    let rect = |role: Role, label: &str| control(&h, role, label).0;
    let (size, kerning, tracking) = (rect(Role::SpinButton, "Font size"), rect(Role::SpinButton, "Kerning"), rect(Role::SpinButton, "Tracking"));
    assert!(kerning.top() >= size.bottom() && kerning.right() <= tracking.left(), "{size} {kerning} {tracking}");
    assert!(kerning.y_range().contains(tracking.center().y), "{kerning} {tracking}");
    let include = |row: &str| rect(Role::CheckBox, &format!("Include {row}"));
    let below = ["Tracking", "Case", "Position", "Text color", "Faux Italic", ROMAN].map(include);
    assert!(below.windows(2).all(|pair| pair[1].top() >= pair[0].bottom()), "{below:?}");
    let others = h.query_all_by_role(Role::CheckBox).filter(|n| !n.accesskit_node().label().is_some_and(|l| l.contains(ROMAN) || l == "Preview"));
    assert!(others.into_iter().all(|n| n.rect().bottom() <= include(ROMAN).top()), "Roman alignment is the last row");
    let dialog = h.query_all_by_role(Role::Dialog).next().expect("the dialog").rect();
    assert!(dialog.contains_rect(rect(Role::CheckBox, ROMAN)), "the page fits its dialog: {dialog}");
    assert!(rect(Role::CheckBox, ROMAN).bottom() <= rect(Role::CheckBox, "Preview").top(), "the page fits above Preview");
}

#[test]
fn the_lists_have_only_the_entries_of_the_reference() {
    let (mut h, _) = opened(json!({"kerning": 0, "caps": "normal", "baseline": "normal"}));
    open_kerning_list(&mut h);
    assert_eq!(listed(&h), ["Metrics", "Optical"]);
    h.key_press(Key::Escape);
    h.run_steps(5);
    for (list, entries) in [("Case", ["Normal", "All Caps", "Small Caps"]), ("Position", ["Normal", "Superscript", "Subscript"])] {
        click(&mut h, Role::ComboBox, list);
        assert_eq!(listed(&h), entries, "{list}");
        h.key_press(Key::Escape);
        h.run_steps(5);
    }
}

#[test]
fn what_is_set_reaches_every_layer_of_the_style_in_one_step() {
    let (mut h, layers) = opened(json!({"size": 20}));
    let steps = |h: &Window| h.state().session.active().unwrap().history.past_len();
    let before = steps(&h);
    for row in ["Kerning", "Case", "Position", ROMAN] {
        include(&mut h, row);
    }
    type_kerning(&mut h, "Optical");
    choose(&mut h, "Case", "All Caps");
    choose(&mut h, "Position", "Superscript");
    click(&mut h, Role::CheckBox, ROMAN);
    click(&mut h, Role::Button, "OK");
    let attrs = json!({"size_pt": 20.0, "kerning": "Optical", "kern": 0.0, "caps": "AllCaps", "baseline": "Superscript", "rotate_roman": true});
    assert_eq!(stored(&h), attrs);
    for layer in layers {
        let style = text_style(&h, layer);
        assert_eq!(
            (style.kerning, style.caps, style.baseline, style.rotate_roman),
            (Kerning::Optical, Caps::AllCaps, FontBaseline::Superscript, true),
            "layer {layer}"
        );
    }
    assert_eq!(steps(&h), before + 1);
}

#[test]
fn an_untouched_control_stays_unset_and_a_default_chosen_by_hand_is_stored() {
    let (mut h, _) = opened(json!({"size": 20}));
    let roman = |h: &Window| control(h, Role::CheckBox, ROMAN).2;
    assert_eq!(roman(&h), Some(Toggled::False), "an unset alignment shows no tick");
    for (row, attr, value) in [("Case", "caps", json!("Normal")), ("Position", "baseline", json!("Normal")), (ROMAN, "rotate_roman", json!(false))] {
        include(&mut h, row);
        assert_eq!(pending(&h)[attr], value, "{row}");
    }
    assert_eq!(roman(&h), Some(Toggled::True), "upright");
    click(&mut h, Role::CheckBox, ROMAN);
    assert_eq!((roman(&h), &pending(&h)["rotate_roman"]), (Some(Toggled::False), &json!(true)), "unticked by hand is sideways");
    include(&mut h, ROMAN);
    include(&mut h, "Case");
    click(&mut h, Role::Button, "OK");
    assert_eq!(stored(&h), json!({"size_pt": 20.0, "baseline": "Normal"}), "only what was chosen is stored");
}

#[test]
fn kerning_ends_at_its_limits_and_leaves_no_old_number() {
    let (mut h, layers) = opened(json!({"kerning": 35}));
    assert_eq!(control(&h, Role::SpinButton, "Kerning").1.as_deref(), Some("35"), "a stored number shows");
    for (typed, number) in [("20000", 10000.0), ("-2000", -1000.0), ("-120", -120.0)] {
        type_kerning(&mut h, typed);
        assert_eq!(pending(&h), json!({"kerning": "Off", "kern": number}), "{typed}");
        close_alert(&mut h);
    }
    for name in ["Optical", "Metrics"] {
        type_kerning(&mut h, "50");
        assert_eq!(pending(&h)["kern"], 50.0);
        type_kerning(&mut h, name);
        assert_eq!(pending(&h), json!({"kerning": name, "kern": 0.0}), "{name} leaves no number");
    }
    click(&mut h, Role::Button, "OK");
    let style = text_style(&h, layers[0]);
    assert_eq!((style.kerning, style.kern), (Kerning::Metrics, 0.0), "the text loses the number too");
}

#[test]
fn kerning_covers_the_number_of_the_paragraph_style_below() {
    let (mut h, layers, style) = window(false, json!({"size": 20}));
    h.state_mut().run("type.paragraphStyle.set", json!({"id": 0, "attrs": {"kerning": 35}})).unwrap();
    assert_eq!(text_style(&h, layers[0]).kern, 35.0, "the number is inherited");
    options_dialog::open(h.state_mut(), style).unwrap();
    h.run_steps(4);
    include(&mut h, "Kerning");
    assert_eq!(pending(&h), json!({"size_pt": 20.0, "kerning": "Off", "kern": 35.0}), "the shown number is stored");
    open_kerning_list(&mut h);
    pick(&mut h, "Metrics");
    click(&mut h, Role::Button, "OK");
    let style = text_style(&h, layers[0]);
    assert_eq!((style.kerning, style.kern), (Kerning::Metrics, 0.0));
}

#[test]
fn setting_the_roman_alignment_is_upright_over_a_sideways_paragraph_style() {
    let (mut h, layers, style) = window(false, json!({"size": 20}));
    h.state_mut().run("type.paragraphStyle.set", json!({"id": 0, "attrs": {"rotateRoman": true}})).unwrap();
    assert!(text_style(&h, layers[0]).rotate_roman, "sideways is inherited");
    options_dialog::open(h.state_mut(), style).unwrap();
    h.run_steps(4);
    include(&mut h, ROMAN);
    assert_eq!(control(&h, Role::CheckBox, ROMAN).2, Some(Toggled::True), "the tick shows");
    click(&mut h, Role::Button, "OK");
    assert!(!text_style(&h, layers[0]).rotate_roman, "the text stands upright");
}

#[test]
fn unsetting_kerning_removes_both_stored_parts() {
    for attrs in [json!({"kerning": 35}), json!({"kern": 35.0})] {
        let (mut h, _) = opened(attrs.clone());
        assert_eq!(control(&h, Role::CheckBox, "Include Kerning").2, Some(Toggled::True), "{attrs}");
        include(&mut h, "Kerning");
        assert_eq!(pending(&h), json!({}), "{attrs}");
    }
}

#[test]
fn a_style_that_holds_the_values_shows_them() {
    let (h, _) = opened(json!({"kerning": "optical", "caps": "smallCaps", "baseline": "subscript", "rotateRoman": false}));
    assert_eq!(control(&h, Role::SpinButton, "Kerning").1.as_deref(), Some("Optical"));
    assert_eq!(control(&h, Role::ComboBox, "Case").1.as_deref(), Some("Small Caps"));
    assert_eq!(control(&h, Role::ComboBox, "Position").1.as_deref(), Some("Subscript"));
    assert_eq!(control(&h, Role::CheckBox, ROMAN).2, Some(Toggled::True));
}

#[test]
fn paragraph_style_options_keep_their_rows() {
    let (mut h, _, style) = window(true, json!({"size": 20}));
    h.state_mut().ui.type_panels.options = Some((true, style));
    h.run_steps(4);
    let has = |row: &str| h.query_all_by_label(&format!("Include {row}")).next().is_some();
    assert!(has("Tracking"), "the form is open");
    assert!(!["Kerning", "Case", "Position", ROMAN].into_iter().any(has));
}
