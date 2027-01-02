//! #27613: the Clone Source panel has a panel menu: the five sources (a check on the current one), Reset Transform
//! (greyed at the default transform), Show Overlay, Clip to Brush Tip, Auto Hide Overlay and Invert Overlay (checks
//! follow the panel), then the dock's Close and Close Tab Group. It works with no document and adds no history state.

use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::{CommandRef, CommandState};
use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::presets::PresetsExt;
use serde_json::json;

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::registry;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The entries in the reference order, with `None` for a separator.
const ENTRIES: [Option<&str>; 12] = [
    Some("Source 1"),
    Some("Source 2"),
    Some("Source 3"),
    Some("Source 4"),
    Some("Source 5"),
    None,
    Some("Reset Transform"),
    None,
    Some("Show Overlay"),
    Some("Clip to Brush Tip"),
    Some("Auto Hide Overlay"),
    Some("Invert Overlay"),
];

fn app(with_document: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.prefs.edit(|prefs| prefs.interface.language = "en".into());
    if with_document {
        app.run("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
        app.run("window.panel.cloneSource", json!({"show": true})).unwrap();
    }
    app
}

/// The rows the registry gives the panel: label and command, `None` for a separator.
fn rows(app: &PhotocraftApp) -> Vec<Option<(String, CommandRef)>> {
    let entry = registry::entry("cloneSource").expect("the panel is registered");
    (entry.rows)(app)
        .into_iter()
        .map(|row| match row {
            PanelRow::Separator => None,
            PanelRow::Labelled(label, command) => Some((label.as_str().to_owned(), command)),
            other => panic!("unexpected row {other:?}"),
        })
        .collect()
}

fn command(app: &PhotocraftApp, label: &str) -> CommandRef {
    rows(app).into_iter().flatten().find(|(l, _)| l == label).unwrap_or_else(|| panic!("a row {label}")).1
}

/// The state of the row `label`.
fn state(app: &PhotocraftApp, label: &str) -> CommandState {
    let entry = registry::entry("cloneSource").unwrap();
    let command = command(app, label);
    (entry.states)(app, "cloneSource").iter().find(|(c, _)| *c == command).unwrap_or_else(|| panic!("a state for {label}")).1.clone()
}

/// Fires the row `label`, as a click in the menu runs it: an engine command with its own params runs in the engine, an
/// overlay row's command through the panel.
fn fire(app: &mut PhotocraftApp, label: &str) {
    let ctx = app.ctx().clone();
    let command = command(app, label);
    crate::menus::invoke(app, &ctx, command.id.as_str(), command.params.clone()).unwrap_or_else(|error| panic!("{label} runs: {error}"));
}

fn on(checked: bool) -> CommandState {
    CommandState::new().enabled(true).checked(checked)
}

#[test]
fn the_registry_lists_the_entries_in_order_with_separators() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let app = app(false);
    let shown: Vec<Option<String>> = rows(&app).into_iter().map(|row| row.map(|(label, _)| label)).collect();
    let expected: Vec<Option<String>> = ENTRIES.iter().map(|e| e.map(str::to_owned)).collect();
    assert_eq!(shown, expected);
    assert!(registry::entry("cloneSource").unwrap().closing_rows_only, "the dock adds only Close and Close Tab Group");
}

#[test]
fn exactly_the_current_source_is_checked_and_a_pick_selects_it() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = app(false);
    for index in [0, 2, 4, 1] {
        fire(&mut app, &format!("Source {}", index + 1));
        assert_eq!(app.session.presets().clone.active, index);
        for i in 0..5 {
            assert_eq!(state(&app, &format!("Source {}", i + 1)), on(i == index), "Source {} after picking {}", i + 1, index + 1);
        }
    }
    // The other way round: the panel's own select moves the check.
    app.run("cloneSource.select", json!({"index": 3})).unwrap();
    assert_eq!(state(&app, "Source 4"), on(true));
    assert_eq!(state(&app, "Source 2"), on(false));
}

#[test]
fn the_overlay_entries_show_and_switch_their_settings_and_keep_the_others() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = app(false);
    app.run("cloneSource.overlay", json!({"opacity": 40, "blend": "darken"})).unwrap();
    for (label, key) in [("Show Overlay", "show"), ("Clip to Brush Tip", "clipped"), ("Auto Hide Overlay", "autoHide"), ("Invert Overlay", "invert")] {
        let read = |app: &PhotocraftApp| {
            let o = &app.session.presets().clone.overlay;
            match key {
                "show" => o.show,
                "clipped" => o.clipped,
                "autoHide" => o.auto_hide,
                _ => o.invert,
            }
        };
        let before = read(&app);
        assert_eq!(state(&app, label), on(before), "{label} shows its setting");
        fire(&mut app, label);
        assert_eq!(read(&app), !before, "{label} switches it");
        assert_eq!(state(&app, label), on(!before), "{label} follows");
        let o = &app.session.presets().clone.overlay;
        assert_eq!((o.opacity, o.blend.as_str()), (40.0, "darken"), "Opacity and Blend Mode stay after {label}");
    }
    // Clip to Brush Tip is the panel's Clipped.
    app.run("cloneSource.overlay", json!({"clipped": false})).unwrap();
    assert_eq!(state(&app, "Clip to Brush Tip"), on(false));
}

#[test]
fn reset_transform_is_greyed_at_the_default_transform_and_enabled_when_anything_differs() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = app(false);
    let enabled = |app: &PhotocraftApp| state(app, "Reset Transform") == CommandState::new().enabled(true);
    assert!(!enabled(&app), "greyed at 100 %, 0 degrees and no flips");
    for change in [
        json!({"flipH": true}),
        json!({"flipV": true}),
        json!({"linked": false, "width": 50}),
        json!({"linked": false, "height": 150}),
        json!({"rotation": 30}),
    ] {
        app.run("cloneSource.set", change.clone()).unwrap();
        assert!(enabled(&app), "enabled after {change}");
        fire(&mut app, "Reset Transform");
        assert!(!enabled(&app), "greyed again after a reset ({change})");
        let slot = app.session.presets().clone.active().clone();
        assert_eq!((slot.scale, slot.rotation, slot.flip_h, slot.flip_v), ([100.0, 100.0], 0.0, false, false));
    }
    // Only the current source counts.
    app.run("cloneSource.set", json!({"index": 1, "flipH": true, "select": false})).unwrap();
    assert!(!enabled(&app), "source 1 is at the default while source 2 is not");
    // 360 degrees reads as an angle the command still changes.
    app.run("cloneSource.set", json!({"rotation": 360})).unwrap();
    assert!(enabled(&app));
    // So does a W or H a hair off 100 %: the command would still rewrite it.
    fire(&mut app, "Reset Transform");
    app.run("cloneSource.set", json!({"linked": false, "width": 100.000000000001})).unwrap();
    assert!(app.session.presets().clone.active().scale[0] > 100.0, "the setting keeps the small difference");
    assert!(enabled(&app), "enabled for a W a hair off 100 %");
    fire(&mut app, "Reset Transform");
    assert!(!enabled(&app));
}

#[test]
fn reset_transform_keeps_the_offset_the_frame_and_the_overlay() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = app(false);
    app.run("cloneSource.set", json!({"source": [30, 20], "offset": [5, 7], "flipH": true, "rotation": 20, "linked": false, "width": 60})).unwrap();
    app.run("cloneSource.overlay", json!({"opacity": 55, "invert": true})).unwrap();
    let before = app.session.presets().clone.clone();
    fire(&mut app, "Reset Transform");
    let after = app.session.presets().clone.clone();
    let slot = after.active();
    assert_eq!((slot.scale, slot.rotation, slot.flip_h), ([100.0, 100.0], 0.0, false));
    assert_eq!((slot.source, slot.anchor, slot.last_anchor, slot.linked), (before.active().source, before.active().anchor, before.active().last_anchor, false));
    assert_eq!(after.overlay, before.overlay);
}

#[test]
fn the_entries_work_with_no_document_and_add_no_history_state() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = app(false);
    assert!(app.session.active().is_none());
    for label in ["Source 2", "Show Overlay", "Clip to Brush Tip", "Auto Hide Overlay", "Invert Overlay"] {
        assert_ne!(state(&app, label), CommandState::new().enabled(false), "{label} is enabled with no document");
        fire(&mut app, label);
    }
    assert_eq!(app.session.presets().clone.active, 1);

    let mut app = self::app(true);
    app.run("cloneSource.set", json!({"flipH": true})).unwrap();
    let past = app.session.active().unwrap().history.past_len();
    for label in ["Reset Transform", "Source 3", "Show Overlay", "Clip to Brush Tip", "Auto Hide Overlay", "Invert Overlay"] {
        fire(&mut app, label);
        if label == "Reset Transform" {
            assert!(!app.session.presets().clone.slots[0].flip_h, "Reset Transform ran on slot 0");
        }
    }
    assert_eq!(app.session.active().unwrap().history.past_len(), past, "no history state");
}

#[test]
fn a_command_of_another_origin_is_not_the_menus() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = app(false);
    let ctx = app.ctx().clone();
    let entry = registry::entry("cloneSource").unwrap();
    // The panel claims only its overlay rows' own commands; the other rows are the engine's commands, run as they are,
    // and the same engine command fired elsewhere (the control channel, a script) is not the menu's.
    for (label, command) in rows(&app).into_iter().flatten() {
        let overlay = ["Show Overlay", "Clip to Brush Tip", "Auto Hide Overlay", "Invert Overlay"].contains(&label.as_str());
        assert_eq!((entry.run)(&mut app, &ctx, &command), overlay, "{label} {} {}", command.id, command.params);
    }
    for id in ["cloneSource.select", "cloneSource.resetTransform", "cloneSource.overlay", "history.stepBackward"] {
        assert!(!(entry.run)(&mut app, &ctx, &CommandRef::new(id)), "{id} is not the panel's");
    }
}

#[test]
fn an_overlay_row_keeps_its_command_whatever_the_setting_is() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut app = app(false);
    let labels = ["Show Overlay", "Clip to Brush Tip", "Auto Hide Overlay", "Invert Overlay"];
    let before = labels.map(|label| command(&app, label));
    let shown = |app: &PhotocraftApp| {
        let o = &app.session.presets().clone.overlay;
        [o.show, o.clipped, o.auto_hide, o.invert]
    };
    let was = shown(&app);
    for label in labels {
        fire(&mut app, label);
    }
    assert_eq!(shown(&app), was.map(|on| !on), "every switch flipped");
    // The row's identity (its key in Edit › Menus, a shortcut's binding) does not follow the setting, and its state is
    // still found under it.
    assert_eq!(labels.map(|label| command(&app, label)), before);
    for (label, on) in labels.iter().zip(shown(&app)) {
        assert_eq!(state(&app, label), self::on(on), "{label} follows its setting");
    }
    // Fired again, the same command switches back.
    for label in labels {
        fire(&mut app, label);
    }
    assert_eq!(shown(&app), was);
}

fn click(h: &mut H, at: Pos2) {
    h.event(Event::PointerMoved(at));
    h.run_steps(4);
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(12);
}

fn menu_button(h: &H) -> Pos2 {
    h.get_by_role_and_label(Role::TabPanel, "Clone Source").get_by_role_and_label(Role::Button, "Panel Menu").rect().center()
}

/// The menu's row `label`, whatever kind of item the dock gives it (a plain or a checkable one).
fn entry(h: &H, label: &str) -> Option<Pos2> {
    [Role::MenuItem, Role::MenuItemCheckBox, Role::MenuItemRadio]
        .into_iter()
        .find_map(|role| h.query_by_role_and_label(role, label))
        .map(|row| row.rect().center())
}

#[test]
fn the_group_shows_the_menu_button_and_the_menu_lists_the_entries_then_only_the_closing_rows() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = app_harness(app(true));
    h.run_steps(8);
    let button = menu_button(&h);
    click(&mut h, button);
    let mut last = f32::MIN;
    for label in ENTRIES.iter().flatten() {
        let at = entry(&h, label).unwrap_or_else(|| panic!("the menu lists {label}"));
        assert!(at.y > last, "{label} follows the one before");
        last = at.y;
    }
    // The dock passes the rows' states on: the current source is checked, the others are not, and Reset Transform is
    // greyed at the default transform.
    let node = |label: &'static str| {
        [Role::MenuItem, Role::MenuItemCheckBox, Role::MenuItemRadio]
            .into_iter()
            .find_map(|role| h.query_by_role_and_label(role, label))
            .unwrap_or_else(|| panic!("{label}"))
    };
    assert_eq!(node("Source 1").accesskit_node().toggled(), Some(egui::accesskit::Toggled::True), "the current source is checked");
    assert_eq!(node("Source 2").accesskit_node().toggled(), Some(egui::accesskit::Toggled::False), "another source is not");
    assert!(node("Reset Transform").accesskit_node().is_disabled(), "Reset Transform is greyed at the default transform");
    let close = entry(&h, "Close").expect("Close");
    let group = entry(&h, "Close Tab Group").expect("Close Tab Group");
    assert!(close.y > last && group.y > close.y, "Close and Close Tab Group end the menu");
    assert!(entry(&h, "Lock Frame").is_none());
    // A click on a source selects it, as the panel's button does.
    let third = entry(&h, "Source 3").unwrap();
    click(&mut h, third);
    assert_eq!(h.state().session.presets().clone.active, 2);
}

#[test]
fn the_menu_opens_by_keyboard() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = app_harness(app(true));
    h.run_steps(8);
    h.get_by_role_and_label(Role::TabPanel, "Clone Source").get_by_role_and_label(Role::Button, "Panel Menu").focus();
    h.run_steps(4);
    h.key_press(egui::Key::Enter);
    h.run_steps(12);
    assert!(entry(&h, "Source 2").is_some(), "Enter on the focused button opens the menu");
    h.key_press(egui::Key::Escape);
    h.run_steps(12);
    assert!(entry(&h, "Source 2").is_none(), "Escape closes it");
}

/// A `ui.menu.invoke` request handled by `control::handle`.
fn invoke(app: &mut PhotocraftApp, id: &str, params: serde_json::Value) -> serde_json::Value {
    let ctx = app.ctx().clone();
    let (request, _reply) = crate::control::ControlRequest::new("ui.menu.invoke", json!({"id": id, "params": params}));
    let crate::control::Reply::Done(result) = crate::control::handle(app, &ctx, &request) else { panic!("{id} did not finish") };
    result
}

#[test]
fn a_row_runs_through_ui_menu_invoke_with_the_params_of_its_command() {
    let mut app = app(false);
    for label in ["Source 3", "Show Overlay", "Reset Transform"] {
        let command = command(&app, label);
        let shown = app.session.presets().clone.overlay.show;
        app.run("cloneSource.set", json!({"flipH": true})).unwrap();
        let result = invoke(&mut app, command.id.as_str(), command.params.clone());
        assert_eq!(result["ok"], true, "{label} with {}: {result}", command.params);
        match label {
            "Source 3" => assert_eq!(app.session.presets().clone.active, 2, "Source 3 was selected"),
            "Show Overlay" => assert_eq!(app.session.presets().clone.overlay.show, !shown, "the overlay switch flipped"),
            _ => assert!(!app.session.presets().clone.active().flip_h, "Reset Transform cleared the flip"),
        }
    }
}

#[test]
fn a_malformed_marked_row_is_refused_with_a_reason() {
    let mut app = app(false);
    // A changed source, so that a reset or a select that ran anyway would show.
    app.run("cloneSource.select", json!({"index": 1})).unwrap();
    app.run("cloneSource.set", json!({"flipH": true})).unwrap();
    let before = app.session.presets().clone.clone();
    // The `from` marker the menu's rows once carried is no parameter of any command: the engine refuses it, and a row's
    // command without its `index` is refused too.
    for (id, params, names) in [
        ("cloneSource.overlay", json!({"from": "cloneSourcePanel", "show": true}), "from"),
        ("cloneSource.select", json!({"from": "cloneSourcePanel", "index": 2}), "from"),
        ("cloneSource.select", json!({}), "index"),
        ("cloneSource.select", json!({"index": null}), "index"),
    ] {
        let result = invoke(&mut app, id, params.clone());
        assert_ne!(result["ok"], true, "{id} {params} is refused: {result}");
        assert!(result.to_string().contains(names), "the refusal of {id} {params} names `{names}`: {result}");
        assert_eq!(app.session.presets().clone, before, "nothing ran for {id} {params}");
    }
}
