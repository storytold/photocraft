//! #27423: the Adjustments panel menu's Add Mask by Default (on by default) and Clip to Layer (off by default) decide
//! whether the layer a click on the panel makes gets the white mask and whether it is clipped to the layer below.
//!
//! The tests reach the settings by command ids and the control channel only, so that they also build without the
//! change and fail there.

use craft::imaging::ui::adjust::AdjustmentKind;
use craft::ui::menu::PanelRow;
use craft::ui::runtime::commands::CommandRef;
use egui::accesskit::{Role, Toggled};
use egui::{Event, Key, Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::input::shortcut_dispatch::tests::app_harness;
use crate::panels::registry;

type H = Harness<'static, Box<PhotocraftApp>>;

const ADD_MASK: &str = "adjustmentsPanel.add_mask_by_default";
const CLIP: &str = "adjustmentsPanel.clip_to_layer";

fn app(with_document: bool) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.prefs.edit(|prefs| prefs.interface.language = "en".into());
    if with_document {
        app.run("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    }
    app.run("window.panel.adjustments", json!({"show": true})).unwrap();
    app
}

fn control(app: &mut PhotocraftApp, method: &str, params: Value) -> Value {
    let ctx = app.ctx().clone();
    let (req, _) = crate::control::ControlRequest::new(method, params);
    match crate::control::handle(app, &ctx, &req) {
        crate::control::Reply::Done(value) => value,
        _ => panic!("expected an immediate reply"),
    }
}

/// The two settings as `ui.inspect` reports them: (Add Mask by Default, Clip to Layer).
fn settings(app: &mut PhotocraftApp) -> (Option<bool>, Option<bool>) {
    let seen = control(app, "ui.inspect", json!({}))["result"]["adjustmentsPanel"].clone();
    (seen["addMaskByDefault"].as_bool(), seen["clipToLayer"].as_bool())
}

/// Sets both settings through `ui.set`.
fn set(app: &mut PhotocraftApp, add_mask: bool, clip: bool) {
    let reply = control(app, "ui.set", json!({"adjustmentsPanel": {"addMaskByDefault": add_mask, "clipToLayer": clip}}));
    assert_eq!(reply["ok"], true, "{reply}");
}

/// Flips a check entry as a click on it does; whether the panel took it.
fn flip(app: &mut PhotocraftApp, id: &str) -> bool {
    let ctx = app.ctx().clone();
    registry::run_fired(app, &ctx, &CommandRef::new(id))
}

/// The panel menu's Levels entry, as a click on it fires it.
fn menu_levels(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    let fired = CommandRef::with_params("layer.newAdjustmentLayer.levels", json!({"from": "adjustmentsPanel"}));
    assert!(registry::run_fired(app, &ctx, &fired));
}

fn layers(app: &PhotocraftApp) -> &[photocraft_doc::Layer] {
    &app.session.active().unwrap().doc.layers
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn undo_label(app: &PhotocraftApp) -> Option<String> {
    app.session.active().unwrap().history.undo_label().map(str::to_owned)
}

// ---- the menu: entries, order, defaults, checks ----

#[test]
fn the_menu_ends_with_both_checks_in_their_own_group_with_their_defaults() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    for with_document in [false, true] {
        let app = app(with_document);
        let entry = registry::entry("adjustments").unwrap();
        let rows = (entry.rows)(&app);
        let ids: Vec<Option<String>> = rows
            .iter()
            .map(|row| match row {
                PanelRow::Separator => None,
                PanelRow::Command(c) | PanelRow::Labelled(_, c) => Some(c.id.clone()),
                other => panic!("unexpected row {other:?}"),
            })
            .collect();
        let tail = &ids[ids.len() - 3..];
        assert_eq!(tail, [None, Some(ADD_MASK.to_owned()), Some(CLIP.to_owned())], "a separator, Add Mask by Default, Clip to Layer");
        assert!(ids[..ids.len() - 3].iter().flatten().all(|id| id.starts_with("layer.newAdjustmentLayer.")), "after the adjustments");
        // The states as `ui.inspect` lists the panel menu.
        let mut app = app;
        let menu = control(&mut app, "ui.inspect", json!({}))["result"]["panelMenus"]["adjustments"].clone();
        let row =
            |id: &str| menu.as_array().and_then(|rows| rows.iter().find(|row| row["id"] == id)).cloned().unwrap_or_else(|| panic!("{id} is listed: {menu}"));
        let (mask, clip) = (row(ADD_MASK), row(CLIP));
        assert_eq!((&mask["label"], &clip["label"]), (&json!("Add Mask by Default"), &json!("Clip to Layer")));
        assert_eq!((&mask["enabled"], &clip["enabled"]), (&json!(true), &json!(true)), "enabled (document: {with_document})");
        assert_eq!((&mask["checked"], &clip["checked"]), (&json!(true), &json!(false)), "the defaults (document: {with_document})");
    }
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

fn open_menu(h: &mut H) {
    let button = h.get_by_role_and_label(Role::TabPanel, "Adjustments").get_by_role_and_label(Role::Button, "Panel Menu").rect().center();
    click(h, button);
}

/// The shown rows from Gradient Map on: `✓` for a checked row.
fn shown_tail(h: &H) -> Vec<String> {
    let popup = h
        .query_all_by_role(Role::Menu)
        .find(|menu| menu.children_recursive().any(|n| n.accesskit_node().label().as_deref() == Some("Gradient Map")))
        .expect("the Adjustments panel menu is open");
    let rows: Vec<String> = popup
        .children_recursive()
        .filter(|n| matches!(n.accesskit_node().role(), Role::MenuItem | Role::MenuItemCheckBox | Role::MenuItemRadio))
        .map(|node| {
            let n = node.accesskit_node();
            let check = if n.toggled() == Some(Toggled::True) { "✓" } else { "" };
            let text = format!("{check}{}", n.label().unwrap_or_default());
            if n.is_disabled() { format!("({text})") } else { text }
        })
        .collect();
    let from = rows.iter().position(|row| row == "Gradient Map").expect("Gradient Map is listed");
    rows[from..].to_vec()
}

#[test]
fn the_shown_menu_checks_add_mask_by_default_and_a_click_flips_clip_to_layer() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = app_harness(app(true));
    h.run_steps(8);
    open_menu(&mut h);
    let tail = shown_tail(&h);
    assert_eq!(tail[..3], ["Gradient Map", "✓Add Mask by Default", "Clip to Layer"], "{tail:?}");
    assert!(tail[3..].contains(&"Close".to_owned()), "the dock's rows follow: {tail:?}");
    let row = h.get_by_label("Clip to Layer").rect().center();
    click(&mut h, row);
    assert_eq!(settings(h.state_mut()), (Some(true), Some(true)));
    open_menu(&mut h);
    assert_eq!(shown_tail(&h)[..3], ["Gradient Map", "✓Add Mask by Default", "✓Clip to Layer"]);
}

#[test]
fn the_keyboard_flips_add_mask_by_default() {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = app_harness(app(true));
    h.run_steps(8);
    h.get_by_role_and_label(Role::TabPanel, "Adjustments").get_by_role_and_label(Role::Button, "Panel Menu").focus();
    h.run_steps(4);
    h.key_press(Key::Enter);
    h.run_steps(12);
    let focused = |h: &H| h.query_all_by(|n| n.is_focused()).find_map(|n| n.accesskit_node().label());
    for _ in 0..40 {
        if focused(&h).as_deref() == Some("Add Mask by Default") {
            break;
        }
        h.key_press(Key::ArrowDown);
        h.run_steps(2);
    }
    assert_eq!(focused(&h).as_deref(), Some("Add Mask by Default"), "the arrow keys reach the entry");
    h.key_press(Key::Enter);
    h.run_steps(8);
    assert_eq!(settings(h.state_mut()), (Some(false), Some(false)));
}

#[test]
fn the_checks_work_with_no_document_open() {
    let mut app = app(false);
    assert_eq!(settings(&mut app), (Some(true), Some(false)));
    assert!(flip(&mut app, ADD_MASK), "Add Mask by Default is the panel's");
    assert!(flip(&mut app, CLIP), "Clip to Layer is the panel's");
    assert_eq!(settings(&mut app), (Some(false), Some(true)));
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, CLIP, json!({})).unwrap();
    assert_eq!(settings(&mut app), (Some(false), Some(false)), "a menu invoke flips it back");
}

// ---- what a click makes ----

/// The app with its Adjustments panel shown.
fn panel(app: Box<PhotocraftApp>) -> H {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    let mut h = app_harness(app);
    h.run_steps(8);
    h
}

/// Clicks the Adjustments panel's Levels button.
fn click_levels(h: &mut H) {
    let _language = crate::i18n::language_scope(crate::i18n::Lang::EN);
    // The layer a click makes brings Properties, in the same group, to the front: bring the panel back first.
    h.state_mut().run("window.panel.adjustments", json!({"show": true})).unwrap();
    h.run_steps(8);
    let tab = h.get_by_role_and_label(Role::TabPanel, "Adjustments");
    let buttons: Vec<_> = tab.query_all_by_role(Role::Button).filter(|b| b.accesskit_node().label().as_deref() != Some("Panel Menu")).collect();
    let levels = buttons.iter().find(|b| b.accesskit_node().label().as_deref() == Some("Levels"));
    let at = levels
        .map(|b| b.rect().center())
        .or_else(|| {
            // Unlabelled buttons: the panel's grid in the kinds' order.
            let index = AdjustmentKind::ALL.iter().position(|k| *k == AdjustmentKind::Levels)?;
            buttons.get(index).map(|b| b.rect().center())
        })
        .expect("the panel shows its Levels button");
    click(h, at);
}

#[test]
fn with_add_mask_by_default_off_a_click_makes_a_layer_without_a_mask_in_one_state() {
    let mut app = app(true);
    let before = steps(&app);
    set(&mut app, false, false);
    assert_eq!(steps(&app), before, "changing a setting adds no history state");
    assert!(flip(&mut app, CLIP) && flip(&mut app, CLIP));
    assert_eq!(steps(&app), before, "flipping a check entry adds none either");
    let mut h = panel(app);
    click_levels(&mut h);
    let app = h.state();
    let made = layers(app).last().unwrap();
    assert!(matches!(made.content, photocraft_doc::LayerContent::Adjustment(photocraft_doc::Adjustment::Levels { .. })), "a Levels layer");
    assert!(made.mask.is_none(), "no mask");
    assert!(!made.clipped);
    assert_eq!(steps(app), before + 1, "one history state");
    assert_eq!(undo_label(app).as_deref(), Some("New Levels Layer"));
}

#[test]
fn with_add_mask_by_default_on_a_click_still_makes_the_white_mask() {
    let app = app(true);
    let before = steps(&app);
    let mut h = panel(app);
    click_levels(&mut h);
    let app = h.state();
    let made = layers(app).last().unwrap();
    assert!(made.mask.is_some(), "the white mask, as before");
    assert!(!made.clipped, "not clipped by default");
    assert_eq!(steps(app), before + 1);
}

#[test]
fn with_add_mask_by_default_off_a_selection_still_masks_the_layer() {
    let mut app = app(true);
    app.run("select.rect", json!({"x": 4, "y": 4, "width": 10, "height": 10})).unwrap();
    set(&mut app, false, false);
    menu_levels(&mut app);
    let st = app.session.active().unwrap();
    let made = st.doc.layers.last().unwrap();
    assert!(made.mask.is_some(), "the selection is the mask");
    assert!(st.doc.selection.is_none(), "the selection went into the mask");
}

#[test]
fn with_clip_to_layer_on_two_clicks_make_two_layers_clipped_to_the_same_base() {
    let mut app = app(true);
    app.run("layer.new.layer", json!({"name": "Top"})).unwrap();
    set(&mut app, true, true);
    let before = steps(&app);
    let mut h = panel(app);
    click_levels(&mut h);
    click_levels(&mut h);
    let app = h.state();
    let names: Vec<(&str, bool)> = layers(app).iter().map(|l| (l.name.as_str(), l.clipped)).collect();
    assert_eq!(names, [("Background", false), ("Top", false), ("Levels 1", true), ("Levels 2", true)]);
    assert!(layers(app)[2].mask.is_some() && layers(app)[3].mask.is_some(), "with their masks");
    assert_eq!(steps(app), before + 2, "one state per click");
}

#[test]
fn the_menu_entries_follow_the_settings_too() {
    let mut app = app(true);
    app.run("layer.new.layer", json!({"name": "Top"})).unwrap();
    set(&mut app, false, true);
    menu_levels(&mut app);
    let made = layers(&app).last().unwrap();
    assert!(made.mask.is_none() && made.clipped, "no mask, clipped");
    assert_eq!(undo_label(&app).as_deref(), Some("New Levels Layer"));
}

// ---- the command and the automation interface ----

#[test]
fn the_command_takes_default_mask_and_without_it_keeps_the_white_mask() {
    let mut app = app(true);
    set(&mut app, false, true);
    // A call without the parameter: the white mask, not clipped, whatever the panel says.
    app.run("layer.newAdjustmentLayer.levels", json!({})).unwrap();
    let made = layers(&app).last().unwrap();
    assert!(made.mask.is_some() && !made.clipped);
    app.run("layer.newAdjustmentLayer.curves", json!({"defaultMask": false})).unwrap();
    assert!(layers(&app).last().unwrap().mask.is_none(), "defaultMask: false asks for none");
    app.run("layer.newAdjustmentLayer.invert", json!({"defaultMask": true})).unwrap();
    assert!(layers(&app).last().unwrap().mask.is_some());
    let doc = photocraft_engine::commands::find("layer.newAdjustmentLayer.levels").unwrap().params;
    assert!(doc.contains("\"defaultMask\":bool=true"), "documented: {doc}");
}

#[test]
fn a_bad_default_mask_is_an_error_and_makes_no_layer() {
    let mut app = app(true);
    let count = layers(&app).len();
    let before = steps(&app);
    for bad in [json!("no"), json!(0), json!([false]), json!({})] {
        let result = app.session.execute("layer.newAdjustmentLayer.levels", json!({"defaultMask": bad}));
        assert!(result.is_err(), "{bad} is refused");
    }
    assert_eq!((layers(&app).len(), steps(&app)), (count, before));
}

#[test]
fn ui_set_and_ui_inspect_reach_both_settings_and_a_bad_patch_changes_nothing() {
    let mut app = app(false);
    assert_eq!(settings(&mut app), (Some(true), Some(false)));
    set(&mut app, false, true);
    assert_eq!(settings(&mut app), (Some(false), Some(true)));
    let one = control(&mut app, "ui.set", json!({"adjustmentsPanel": {"clipToLayer": false}}));
    assert_eq!(one["ok"], true, "{one}");
    assert_eq!(settings(&mut app), (Some(false), Some(false)), "a field left out stays");
    for bad in [
        json!({"adjustmentsPanel": {"addMaskByDefault": "yes"}}),
        json!({"adjustmentsPanel": {"addMask": true}}),
        json!({"adjustmentsPanel": true}),
        json!({"adjustmentsPanel": {"addMaskByDefault": true}, "theme": "nope"}),
    ] {
        let reply = control(&mut app, "ui.set", bad.clone());
        assert_eq!(reply["ok"], false, "{bad}: {reply}");
        assert_eq!(settings(&mut app), (Some(false), Some(false)), "{bad} changes nothing");
    }
}
