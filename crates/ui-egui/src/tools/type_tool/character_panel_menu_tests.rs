//! The Character panel's own panel menu (#17956): the reference entries in the measured order, with separators and
//! the checked and greyed states for a horizontal type layer, then only the dock's Close and Close Tab Group (#20414).
//! Entries with a command run it on the selected type layers and show its state as a check mark; entries without one
//! are greyed, Character Alignment and Middle Eastern Features with their submenu arrow (#20414).

use egui::accesskit::{Role, Toggled};
use egui::{Event, Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerId;
use photocraft_doc::text::{Caps, FontBaseline, Orientation};
use serde_json::json;

use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandSet as _, CommandState};

use super::super::panel::OPENTYPE_BUTTONS;
use super::CharacterMenuCommand as C;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::{panel_docking, registry};
use crate::{PhotocraftApp, Services};

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

/// A row of the open menu as it is drawn: a separator, or a label with its greyed and checked marks.
#[derive(Clone, Debug, PartialEq)]
enum Shown {
    Separator,
    Row { label: String, greyed: bool, checked: bool, submenu: bool },
}

fn row(label: &str) -> Shown {
    Shown::Row { label: label.into(), greyed: false, checked: false, submenu: false }
}

fn greyed(label: &str) -> Shown {
    Shown::Row { label: label.into(), greyed: true, checked: false, submenu: false }
}

fn greyed_checked(label: &str) -> Shown {
    Shown::Row { label: label.into(), greyed: true, checked: true, submenu: false }
}

fn submenu(label: &str) -> Shown {
    Shown::Row { label: label.into(), greyed: false, checked: false, submenu: true }
}

fn greyed_submenu(label: &str) -> Shown {
    Shown::Row { label: label.into(), greyed: true, checked: false, submenu: true }
}

/// A document with two horizontal Arial-like type layers, both selected.
fn app() -> (Box<PhotocraftApp>, [LayerId; 2]) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    let ids = std::array::from_fn(|i| {
        let made = app.run("type.create", json!({"text": "Abc", "font": "Inter", "size": 24, "x": 40, "y": 60 + i * 80})).unwrap();
        LayerId(made["layer"].as_u64().unwrap())
    });
    app.run("layer.select", json!({"layer": ids[0].0, "mode": "replace"})).unwrap();
    app.run("layer.select", json!({"layer": ids[1].0, "mode": "add"})).unwrap();
    (app, ids)
}

fn style(app: &PhotocraftApp, id: LayerId) -> photocraft_doc::text::CharStyle {
    let st = app.session.active().unwrap();
    let photocraft_doc::LayerContent::Text(t) = &st.doc.layer(id).unwrap().content else { panic!("a type layer") };
    t.char_runs()[0].style.clone()
}

/// The Character panel's menu rows (before the dock's own rows).
fn rows(app: &PhotocraftApp) -> Vec<PanelRow> {
    (registry::entry("character").unwrap().rows)(app)
}

/// Whether the menu's rows, its OpenType submenu's included, hold `command`.
fn listed(rows: &[PanelRow], command: &CommandRef) -> bool {
    rows.iter().any(|row| match row {
        PanelRow::Command(c) => c == command,
        PanelRow::Submenu(_, rows) | PanelRow::SubmenuEnabled(_, _, rows) => listed(rows, command),
        _ => false,
    })
}

/// The command row of `command`, which the menu lists.
fn command(app: &PhotocraftApp, command: C) -> CommandRef {
    let command = CommandRef::from(command);
    assert!(listed(&rows(app), &command), "the menu lists {command:?}");
    command
}

fn state(app: &PhotocraftApp, label: C) -> CommandState {
    let entry = registry::entry("character").unwrap();
    let command = command(app, label);
    (entry.states)(app, entry.id).iter().find(|(c, _)| *c == command).map(|(_, s)| s.clone()).unwrap_or_else(|| panic!("{label:?} has a state"))
}

fn checked(app: &PhotocraftApp, label: C) -> bool {
    state(app, label) == state(app, label).checked(true)
}

fn fire(app: &mut PhotocraftApp, label: C) {
    let ctx = app.ctx().clone();
    let command = command(app, label);
    assert!(registry::run_fired(app, &ctx, &command), "{label:?} is the Character menu's");
    assert!(!app.ui.status_error, "{label:?}: {}", app.ui.status);
}

fn click(h: &mut AppHarness, at: Pos2) {
    h.event(Event::PointerMoved(at));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(4);
}

fn open_menu(h: &mut AppHarness) {
    let panel = h.get_by_role_and_label(Role::TabPanel, "Character");
    let at = panel.get_by_role_and_label(Role::Button, "Panel Menu").rect().center();
    click(h, at);
}

/// The app of [`app`] with the Character panel shown expanded and its panel menu open, in English.
fn open_character_menu() -> AppHarness {
    let (mut app, _) = app();
    panel_docking::show_panel(&mut app, "character", Some(true)).unwrap();
    app.run("window.panel.iconic", json!({"panel": "character", "iconic": false})).unwrap();
    panel_docking::show_panel(&mut app, "character", Some(true)).unwrap();
    let mut h = app_harness(app);
    open_menu(&mut h);
    h
}

/// The open menu's rows top to bottom, without its separators. Only the panel menu's popup counts, so the main menu
/// bar's entries stay out, and its rows come in the popup's own order: a row scrolled out of the popup's view has no
/// height on the view's edge, so its place on screen says nothing about its order.
fn shown_rows(h: &AppHarness) -> Vec<Shown> {
    let is_row = |role: Role| matches!(role, Role::MenuItem | Role::MenuItemCheckBox | Role::MenuItemRadio);
    let popup = h
        .query_all_by_role(Role::Menu)
        .find(|menu| menu.children_recursive().any(|n| n.accesskit_node().label().as_deref() == Some("Change Text Orientation")))
        .expect("the Character panel menu is open");
    popup
        .children_recursive()
        .filter(|node| is_row(node.accesskit_node().role()))
        .map(|node| {
            let n = node.accesskit_node();
            let label = n.label().unwrap_or_default().to_string();
            Shown::Row { label, greyed: n.is_disabled(), checked: n.toggled() == Some(Toggled::True), submenu: n.has_popup().is_some() }
        })
        .collect()
}

/// The menu's own rows as [`Shown`] values, its separators included; the marks are left out.
fn row_kinds(rows: &[PanelRow]) -> Vec<Option<bool>> {
    fn kind(row: &PanelRow) -> Option<bool> {
        match row {
            PanelRow::Separator => None,
            PanelRow::Submenu(..) | PanelRow::SubmenuEnabled(..) => Some(true),
            PanelRow::Keyed(_, row) => kind(row),
            _ => Some(false),
        }
    }
    rows.iter().map(kind).collect()
}

#[test]
fn the_menu_lists_the_reference_entries_in_order() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let h = open_character_menu();
    let shown = shown_rows(&h);
    // Every panel menu starts with the dock's Tab Group ▸ (#19814, measured, later than this test); the Character
    // panel's own rows follow it.
    assert!(matches!(shown.first(), Some(Shown::Row { label, submenu: true, .. }) if label == "Tab Group"), "Tab Group first: {shown:?}");
    let shown = shown[1..].to_vec();
    let want = vec![
        row("Change Text Orientation"),
        greyed_checked("Standard Vertical Roman Alignment"),
        greyed("Tate-chu-yoko"),
        Shown::Separator,
        greyed_submenu("Character Alignment"),
        Shown::Separator,
        submenu("OpenType"),
        row("Faux Bold"),
        row("Faux Italic"),
        row("All Caps"),
        row("Small Caps"),
        row("Superscript"),
        row("Subscript"),
        Shown::Separator,
        row("Underline"),
        row("Strikethrough"),
        Shown::Separator,
        greyed_checked("Fractional Widths"),
        greyed("System Layout"),
        Shown::Separator,
        greyed("No Break"),
        Shown::Separator,
        greyed_submenu("Middle Eastern Features"),
        Shown::Separator,
        row("Reset Character"),
    ];
    let labels = |rows: &[Shown]| rows.iter().map(|r| if let Shown::Row { label, .. } = r { label.clone() } else { "―".into() }).collect::<Vec<_>>();
    let own: Vec<Shown> = want.iter().filter(|r| **r != Shown::Separator).cloned().collect();
    let mine = &shown[..own.len().min(shown.len())];
    assert_eq!(labels(mine), labels(&own), "the entries in the measured order");
    assert_eq!(mine, own.as_slice(), "with their greyed, checked and submenu marks");
    // Then only the dock's Close and Close Tab Group: its other rows (Float, Move Panel To, Float Tab Group, Maximize
    // Frame …) stay out of the Character panel's menu.
    assert_eq!(&shown[mine.len()..], [row("Close"), row("Close Tab Group")], "only the live closing rows follow Reset Character");
    // The separators where the reference has them.
    let kinds: Vec<Option<bool>> = want
        .iter()
        .map(|r| match r {
            Shown::Separator => None,
            Shown::Row { submenu, .. } => Some(*submenu),
        })
        .collect();
    assert_eq!(row_kinds(&rows(h.state())), kinds, "the separators and the submenu in the measured places");
}

#[test]
fn the_opentype_submenu_mirrors_the_panel_buttons() {
    let (app, _) = app();
    let submenus: Vec<Vec<PanelRow>> = rows(&app)
        .into_iter()
        .filter_map(|row| match row {
            PanelRow::Submenu(_, rows) => Some(rows),
            _ => None,
        })
        .collect();
    let [opentype] = submenus.as_slice() else { panic!("one submenu, OpenType") };
    let ids: Vec<&str> = opentype
        .iter()
        .map(|row| {
            let PanelRow::Command(c) = row else { panic!("only command rows") };
            super::opentype_id(C::from_ref(c).expect("a Character menu command")).expect("an OpenType command")
        })
        .collect();
    // The panel's eight buttons, then the Japanese rows of Type › OpenType in its order (#18312).
    let japanese = ["type.openType.proportionalMetrics", "type.openType.kana", "type.openType.romanItalics"];
    let want: Vec<&str> = OPENTYPE_BUTTONS.iter().map(|(_, id, _)| *id).chain(japanese).collect();
    assert_eq!(ids, want);
}

/// A face with the Kana and Roman Italics features (`hkna`, `ital`), registered once in the shared font library:
/// Inter with `ss01` and `ss02` renamed.
fn kana_italics_font() -> &'static str {
    const FAMILY: &str = "Kana Italics Flyout Test";
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let face =
            photocraft_testkit::fonts::face_with_features(&photocraft_text::fonts::INTER_REGULAR, FAMILY, &[(b"ss01", b"hkna"), (b"ss02", b"ital")]).unwrap();
        photocraft_text::shared().lock().unwrap().fonts.register_font_data(face);
    });
    FAMILY
}

/// #18312: the flyout's OpenType submenu ends with Proportional Metrics (greyed and checked), Kana and Roman Italics,
/// which follow Type › OpenType: greyed for English text, enabled for Japanese text in a font with the feature, where
/// they toggle `hkna` / `ital` and show their check.
#[test]
fn the_japanese_opentype_rows_follow_the_type_menu() {
    let (mut app, _) = app();
    let greyed = |app: &PhotocraftApp, label: C| state(app, label) == state(app, label).enabled(false);
    assert!(greyed(&app, C::ProportionalMetrics) && checked(&app, C::ProportionalMetrics), "Proportional Metrics: greyed and checked");
    assert!(greyed(&app, C::Kana) && greyed(&app, C::RomanItalics), "English text: greyed");
    let made = app.run("type.create", json!({"text": "かな abc", "font": kana_italics_font(), "language": "ja", "size": 24, "x": 40, "y": 240})).unwrap();
    let ja = LayerId(made["layer"].as_u64().unwrap());
    app.run("layer.select", json!({"layer": ja.0, "mode": "replace"})).unwrap();
    assert!(!greyed(&app, C::Kana) && !greyed(&app, C::RomanItalics), "Japanese text in a font with both features");
    // A pixel layer selected beside it greys the Type menu's rows, not these (#32344).
    let pixel = app.run("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    app.run("layer.select", json!({"layer": ja.0, "mode": "add"})).unwrap();
    assert!(!crate::menus::is_enabled(&app, "type.openType.kana"), "the Type menu's row is greyed");
    assert!(!greyed(&app, C::Kana) && !greyed(&app, C::RomanItalics), "beside a pixel layer");
    fire(&mut app, C::Kana);
    assert!(photocraft_engine::type_extra_cmds::feature_on(&style(&app, ja), "hkna"), "Kana runs beside a pixel layer");
    fire(&mut app, C::Kana);
    assert!(!photocraft_engine::type_extra_cmds::feature_on(&style(&app, ja), "hkna"), "Kana off again beside a pixel layer");
    app.run("layer.delete", json!({"layer": pixel})).unwrap();
    app.run("layer.select", json!({"layer": ja.0, "mode": "replace"})).unwrap();
    assert!(greyed(&app, C::ProportionalMetrics) && checked(&app, C::ProportionalMetrics), "Proportional Metrics stays greyed and checked");
    assert!(!checked(&app, C::Kana));
    fire(&mut app, C::Kana);
    assert!(photocraft_engine::type_extra_cmds::feature_on(&style(&app, ja), "hkna"), "Kana wrote hkna");
    assert!(checked(&app, C::Kana) && !checked(&app, C::RomanItalics));
    fire(&mut app, C::RomanItalics);
    let st = style(&app, ja);
    assert!(photocraft_engine::type_extra_cmds::feature_on(&st, "ital") && !st.faux_italic, "Roman Italics wrote ital, not faux italic");
    fire(&mut app, C::Kana);
    assert!(!photocraft_engine::type_extra_cmds::feature_on(&style(&app, ja), "hkna") && !checked(&app, C::Kana), "Kana off again");
}

#[test]
fn faux_bold_and_the_other_toggles_set_every_selected_type_layer_and_show_their_check() {
    let (mut app, ids) = app();
    for (label, on) in [
        (C::FauxBold, (|s: &photocraft_doc::text::CharStyle| s.faux_bold) as fn(&photocraft_doc::text::CharStyle) -> bool),
        (C::FauxItalic, |s| s.faux_italic),
        (C::Underline, |s| s.underline),
        (C::Strikethrough, |s| s.strikethrough),
        (C::AllCaps, |s| s.caps == Caps::AllCaps),
        (C::SmallCaps, |s| s.caps == Caps::SmallCaps),
        (C::Superscript, |s| s.baseline == FontBaseline::Superscript),
        (C::Subscript, |s| s.baseline == FontBaseline::Subscript),
    ] {
        assert!(!checked(&app, label), "{label:?} starts off");
        let steps = app.session.active().unwrap().history.past_len();
        fire(&mut app, label);
        assert!(ids.iter().all(|&id| on(&style(&app, id))), "{label:?} is on in both selected layers");
        assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1, "{label:?} is one history state");
        assert!(checked(&app, label), "{label:?} shows its check");
        fire(&mut app, label);
        assert!(ids.iter().all(|&id| !on(&style(&app, id))), "{label:?} is off again");
        assert!(!checked(&app, label), "{label:?} is unchecked again");
    }
}

#[test]
fn all_caps_and_small_caps_and_super_and_subscript_exclude_each_other() {
    let (mut app, ids) = app();
    fire(&mut app, C::AllCaps);
    fire(&mut app, C::SmallCaps);
    assert_eq!(style(&app, ids[0]).caps, Caps::SmallCaps);
    assert!(!checked(&app, C::AllCaps) && checked(&app, C::SmallCaps));
    fire(&mut app, C::Superscript);
    fire(&mut app, C::Subscript);
    assert_eq!(style(&app, ids[1]).baseline, FontBaseline::Subscript);
    assert!(!checked(&app, C::Superscript) && checked(&app, C::Subscript));
}

#[test]
fn an_opentype_row_toggles_its_feature_and_shows_its_check() {
    let (mut app, ids) = app();
    let label = C::DiscretionaryLigatures;
    let before = style(&app, ids[0]).discretionary_ligatures;
    assert_eq!(checked(&app, label), before);
    fire(&mut app, label);
    assert!(ids.iter().all(|&id| style(&app, id).discretionary_ligatures != before), "both selected layers toggled");
    assert_eq!(checked(&app, label), !before);
    fire(&mut app, C::Swash);
    assert!(checked(&app, C::Swash));
}

#[test]
fn change_text_orientation_turns_the_selected_layers_and_back() {
    let (mut app, ids) = app();
    let orientation = |app: &PhotocraftApp, id: LayerId| {
        let st = app.session.active().unwrap();
        let photocraft_doc::LayerContent::Text(t) = &st.doc.layer(id).unwrap().content else { panic!("a type layer") };
        t.orientation
    };
    fire(&mut app, C::ChangeTextOrientation);
    assert!(ids.iter().all(|&id| orientation(&app, id) == Orientation::Vertical));
    fire(&mut app, C::ChangeTextOrientation);
    assert!(ids.iter().all(|&id| orientation(&app, id) == Orientation::Horizontal));
}

#[test]
fn entries_without_a_command_are_greyed_and_change_nothing() {
    let (mut app, _) = app();
    for label in [C::TateChuYoko, C::FractionalWidths, C::SystemLayout, C::NoBreak] {
        assert_eq!(state(&app, label), state(&app, label).enabled(false), "{label:?} is greyed");
        let revision = app.session.active().unwrap().revision;
        fire(&mut app, label);
        assert_eq!(app.session.active().unwrap().revision, revision, "{label:?} changes nothing");
    }
}

fn set_fractional_widths(app: &mut PhotocraftApp, id: LayerId, on: bool) {
    let doc = std::sync::Arc::make_mut(app.session.active_mut().unwrap().doc_mut());
    let photocraft_doc::LayerContent::Text(t) = &mut doc.layer_mut(id).unwrap().content else { panic!("a type layer") };
    t.fractional_widths = on;
}

/// #29630: the greyed Fractional Widths row is checked while a selected type layer has the setting on, also when the
/// others have it off, as Faux Bold and Underline show a mixed selection; without a type layer it shows new type's.
#[test]
fn fractional_widths_shows_the_selected_layers_setting() {
    let (mut app, ids) = app();
    let label = C::FractionalWidths;
    for (first, second) in [(true, true), (false, true), (true, false), (false, false)] {
        set_fractional_widths(&mut app, ids[0], first);
        set_fractional_widths(&mut app, ids[1], second);
        assert_eq!(state(&app, label), state(&app, label).enabled(false).checked(first || second), "layers set to {first} and {second}");
    }
    set_fractional_widths(&mut app, ids[0], true);
    app.run("layer.select", json!({"layer": ids[1].0, "mode": "replace"})).unwrap();
    assert!(!checked(&app, label), "a layer that is not selected does not count");

    let mut empty = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    empty.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    assert_eq!(state(&empty, label), state(&empty, label).enabled(false).checked(true), "new type has the setting on");
}

/// #16375: with vertical type selected, Standard Vertical Roman Alignment is live and checked while the roman text
/// stands upright (#26783); unchecking it turns the roman text of both selected layers along the column in one history state,
/// and checking it sets them upright again.
#[test]
fn standard_vertical_roman_alignment_turns_the_roman_text_of_vertical_layers() {
    let (mut app, ids) = app();
    let label = C::StandardVerticalRomanAlignment;
    fire(&mut app, C::ChangeTextOrientation);
    assert_eq!(state(&app, label), state(&app, label).enabled(true).checked(true), "live and checked over upright vertical type");
    let steps = app.session.active().unwrap().history.past_len();
    fire(&mut app, label);
    assert!(ids.iter().all(|&id| style(&app, id).rotate_roman), "both selected layers turn their roman text");
    assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1, "one history state");
    assert!(!checked(&app, label), "unchecked while the roman text is turned");
    fire(&mut app, label);
    assert!(ids.iter().all(|&id| !style(&app, id).rotate_roman), "upright again");
    assert!(checked(&app, label), "checked again");
}

/// Over horizontal type the row stays greyed with its check, as the reference shows it, and changes nothing.
#[test]
fn standard_vertical_roman_alignment_is_greyed_for_horizontal_type() {
    let (mut app, ids) = app();
    let label = C::StandardVerticalRomanAlignment;
    assert_eq!(state(&app, label), state(&app, label).enabled(false).checked(true));
    let revision = app.session.active().unwrap().revision;
    fire(&mut app, label);
    assert_eq!(app.session.active().unwrap().revision, revision, "nothing changes");
    assert!(ids.iter().all(|&id| !style(&app, id).rotate_roman));
}

/// With horizontal and vertical type selected together, the row is live, reads its check from the vertical layer and
/// changes only that layer, whichever of the two is active.
#[test]
fn standard_vertical_roman_alignment_acts_on_the_vertical_layers_of_a_mixed_selection() {
    let label = C::StandardVerticalRomanAlignment;
    for vertical_active in [true, false] {
        let (mut app, [vertical, horizontal]) = app();
        app.run("layer.select", json!({"layer": vertical.0, "mode": "replace"})).unwrap();
        fire(&mut app, C::ChangeTextOrientation);
        let (first, active) = if vertical_active { (horizontal, vertical) } else { (vertical, horizontal) };
        app.run("layer.select", json!({"layer": first.0, "mode": "replace"})).unwrap();
        app.run("layer.select", json!({"layer": active.0, "mode": "add"})).unwrap();
        assert_eq!(app.session.active().unwrap().active_layer, Some(active));
        assert_eq!(state(&app, label), state(&app, label).enabled(true).checked(true), "live and checked, vertical active: {vertical_active}");
        fire(&mut app, label);
        assert!(style(&app, vertical).rotate_roman, "the vertical layer turns, vertical active: {vertical_active}");
        assert!(!style(&app, horizontal).rotate_roman, "the horizontal layer is left alone, vertical active: {vertical_active}");
        assert!(!checked(&app, label), "the horizontal layer's runs don't count, vertical active: {vertical_active}");
        fire(&mut app, label);
        assert!(!style(&app, vertical).rotate_roman, "upright again, vertical active: {vertical_active}");
    }
}

/// Without a type layer the row sets the next type's style, which the Type tool hands to `type.create`.
#[test]
fn without_a_type_layer_standard_vertical_roman_alignment_sets_the_next_types_style() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
    let label = C::StandardVerticalRomanAlignment;
    assert_eq!(state(&app, label), state(&app, label).enabled(true).checked(true), "new type stands upright");
    fire(&mut app, label);
    assert!(!checked(&app, label), "the row follows the default it set");
    let mut params = super::super::defaults::default_style_params(&app, &app.ui.tool_options);
    assert_eq!(params["rotateRoman"], json!(true), "the next type turns its roman text: {params}");
    params["text"] = json!("ab");
    params["x"] = json!(100);
    params["y"] = json!(20);
    params["orientation"] = json!("vertical");
    let made = LayerId(app.run("type.create", params).unwrap()["layer"].as_u64().unwrap());
    assert!(style(&app, made).rotate_roman, "and the new vertical layer turns its roman text");
}

#[test]
fn reset_character_uses_the_type_tool_size_for_both_selected_layers() {
    let (mut app, ids) = app();
    app.ui.tool_options.type_size = 50.0;
    fire(&mut app, C::FauxBold);
    assert!(ids.iter().all(|&id| style(&app, id).faux_bold));

    fire(&mut app, C::ResetCharacter);

    for id in ids {
        let reset = style(&app, id);
        assert_eq!(reset.size_pt, 50.0);
        assert!(!reset.faux_bold);
    }
}

#[test]
fn reset_character_is_greyed_during_an_inline_type_edit() {
    let (mut app, ids) = app();
    let ctx = app.ctx().clone();
    super::super::edit_active(&mut app, &ctx).unwrap();
    assert!(app.ui.text_edit.is_some());
    assert_eq!(state(&app, C::ResetCharacter), state(&app, C::ResetCharacter).enabled(false));
    fire(&mut app, C::ResetCharacter);
    assert!(ids.iter().all(|&id| style(&app, id).size_pt == 24.0));
}

#[test]
fn without_a_type_layer_change_text_orientation_is_greyed() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    let command = C::ChangeTextOrientation;
    assert_eq!(state(&app, command), state(&app, command).enabled(false));
    assert_eq!(state(&app, C::FauxBold), state(&app, C::FauxBold).enabled(true), "the toggles set the next type's style, as the panel's buttons do");
}

/// #32336
#[test]
fn without_a_type_layer_reset_character_resets_the_next_types_character_settings() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    assert_eq!(state(&app, C::ResetCharacter), state(&app, C::ResetCharacter).enabled(false), "greyed without a document");
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    let new_type = |app: &PhotocraftApp| super::super::defaults::default_style_params(app, &app.ui.tool_options);
    let kept = json!({"size": 33, "align": "center", "firstLineIndent": 7, "language": "de-DE"});
    super::super::apply(&mut app, kept, None);
    super::super::set_new_type_color(&mut app, [1.0, 0.0, 0.0, 1.0]);
    let fresh = new_type(&app);
    let changed = json!({"font": "Other", "fontStyle": "Bold", "digits": "persian", "tracking": 90, "fauxBold": true, "features": {"swsh": true}});
    super::super::apply(&mut app, changed.clone(), None);
    let set = new_type(&app);
    assert!(changed.as_object().unwrap().iter().all(|(key, value)| set[key] == *value), "new type takes the changes: {set}");
    app.ui.tool_options.type_aa = "none".into();
    let states = app.session.active().unwrap().history.past_len();

    assert_eq!(state(&app, C::ResetCharacter), state(&app, C::ResetCharacter).enabled(true));
    fire(&mut app, C::ResetCharacter);

    assert_eq!(new_type(&app), fresh, "the size, language, colour and paragraph settings stay, the rest is reset");
    assert_eq!(app.ui.tool_options.type_aa, "sharp");
    assert_eq!(app.session.active().unwrap().history.past_len(), states);
}

#[test]
fn without_a_type_layer_an_opentype_row_shows_the_next_types_feature() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    let on = checked(&app, C::Swash);
    fire(&mut app, C::Swash);
    assert_eq!(checked(&app, C::Swash), !on, "the row follows the default it set");
    fire(&mut app, C::Swash);
    assert_eq!(checked(&app, C::Swash), on, "and a second pick sets it back");
}
