//! Character Style Options is a dialog with three pages (#28050): it edits a copy of the style, OK is one history
//! step and Cancel leaves everything as it was.

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use photocraft_doc::{LayerContent, LayerId};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::control::{ControlRequest, Reply, handle};
use crate::panels::type_panels_ui::color_picker::{self, Kind};
use crate::panels::type_panels_ui::{options_dialog, styles};

type Window = Harness<'static, Box<PhotocraftApp>>;

/// Passes at 60 per second: enough for a dialog to open or close, and more than a double click may take.
const SETTLE: usize = 20;

const PAGES: [&str; 3] = ["Basic Character Formats", "Advanced Character Formats", "OpenType Features"];

/// The Character Styles panel (or the Paragraph Styles panel) and the dialogs over a document with a type layer that
/// uses the style "Strong" (20 pt, red), 1. The ids of the layer and the style.
fn window(paragraph: bool) -> (Window, u64, u32) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("prefs.set", json!({"path": "interface.language", "value": "en"})).unwrap();
    app.run("file.new", json!({"width": 300, "height": 160, "background": "transparent"})).unwrap();
    let layer = app.run("type.create", json!({"x": 10, "y": 60, "text": "Styled", "size": 30})).unwrap()["layer"].as_u64().unwrap();
    let prefix = if paragraph { "type.paragraphStyle" } else { "type.characterStyle" };
    let new = json!({"name": "Strong", "fromSelection": false, "attrs": {"size": 20, "color": "#ff0000"}});
    let style = app.run(&format!("{prefix}.new"), new).unwrap()["id"].as_u64().unwrap();
    app.run(&format!("{prefix}.apply"), json!({"id": style, "layer": layer, "clearOverrides": true})).unwrap();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(1000.0, 700.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        move |ui, app: &mut Box<PhotocraftApp>| {
            styles::panel(app, ui, paragraph);
            crate::dialogs::run(app, ui);
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::studio());
    h.run_steps(SETTLE);
    (h, layer, u32::try_from(style).unwrap())
}

/// [`window`] with the options of its character style open.
fn opened() -> (Window, u64, u32) {
    let (mut h, layer, style) = window(false);
    options_dialog::open(h.state_mut(), style).unwrap();
    h.run_steps(SETTLE);
    (h, layer, style)
}

/// One control request and its reply.
fn call(h: &mut Window, method: &str, params: Value) -> Value {
    let ctx = h.ctx.clone();
    let (request, _answer) = ControlRequest::new(method, params);
    let Reply::Done(reply) = handle(h.state_mut(), &ctx, &request) else { panic!("{method} replies at once") };
    reply
}

fn is_open(h: &Window) -> bool {
    options_dialog::current(h.state()).is_some()
}

/// What Cancel must leave alone and one Undo must bring back: the styles, the text's runs and the number of states.
fn state(h: &Window, layer: u64) -> (Value, Value, usize) {
    let st = h.state().session.active().unwrap();
    let LayerContent::Text(text) = &st.doc.layer(LayerId(layer)).unwrap().content else { panic!("a type layer") };
    (serde_json::to_value(&st.doc.text_styles).unwrap(), serde_json::to_value(&text.runs).unwrap(), st.history.past_len())
}

fn set(h: &mut Window, field: &str, value: Value) -> Result<(), String> {
    let id = h.state().framework.dialogs.stack().top().expect("the dialog is open");
    let ctx = h.ctx.clone();
    let set = h.state_mut().framework.dialogs.set_json_field(&ctx, id, field, value);
    h.run_steps(SETTLE);
    set
}

fn fields(h: &Window) -> Value {
    h.state().framework.dialogs.open_dialogs().into_iter().find_map(|open| open.fields.filter(|_| open.key.as_deref() == Some(options_dialog::KEY))).unwrap()
}

fn has(h: &Window, label: &str) -> bool {
    h.query_all_by_label(label).next().is_some()
}

fn click(h: &mut Window, label: &str) {
    h.get_all_by_label(label).last().unwrap_or_else(|| panic!("{label} is shown")).click();
    h.run_steps(SETTLE);
}

fn key(h: &mut Window, key: Key) {
    h.key_press(key);
    h.run_steps(SETTLE);
}

/// Types `text` over what the field `label` of `role` holds, without leaving it.
fn type_over(h: &mut Window, role: Role, label: &str, text: &str) {
    let named = |n: &egui_kittest::Node<'_>| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label);
    let at = h.query_all_by_role(role).find(named).unwrap_or_else(|| panic!("the {label} field")).rect().center();
    pointer(h, at, Modifiers::NONE, 1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(2);
    h.event(Event::Text(text.to_owned()));
    h.run_steps(SETTLE);
}

/// `count` clicks at `at`.
fn pointer(h: &mut Window, at: egui::Pos2, modifiers: Modifiers, count: usize) {
    h.event(Event::PointerMoved(at));
    h.run_steps(1);
    for _ in 0..count {
        for pressed in [true, false] {
            h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers });
            h.run_steps(1);
        }
    }
    h.run_steps(SETTLE);
}

fn row(h: &Window, name: &str) -> egui::Pos2 {
    h.get_all_by_label(name).next().expect("the style's row").rect().center()
}

#[test]
fn every_way_to_the_options_opens_the_dialog() {
    type Way = (&'static str, fn(&mut Window, u32));
    // The panel's menus open it too: `both_menus_still_open_style_options_and_duplicate_a_style`.
    let ways: [Way; 2] = [
        ("a double click on the row", |h, _| {
            let at = row(h, "Strong");
            pointer(h, at, Modifiers::NONE, 2);
        }),
        ("the `options` parameter", |h, style| {
            let ctx = h.ctx.clone();
            crate::menus::invoke(h.state_mut(), &ctx, "window.panel.characterStyles", json!({"options": style})).unwrap();
            h.run_steps(SETTLE);
        }),
    ];
    for (way, open) in ways {
        let (mut h, _, style) = window(false);
        assert!(!is_open(&h));
        open(&mut h, style);
        assert!(is_open(&h), "{way} opens the dialog");
        assert!(has(&h, "Character Style Options"), "{way}: its title");
    }
}

#[test]
fn a_hide_with_options_hides_the_panel_and_opens_nothing() {
    for paragraph in [false, true] {
        let (mut h, _, style) = window(paragraph);
        let panel = if paragraph { "paragraphStyles" } else { "characterStyles" };
        let ctx = h.ctx.clone();
        for id in [format!("window.panel.{panel}"), format!("type.panels.{panel}")] {
            for key in ["show", "on"] {
                crate::panel_docking::show_panel(h.state_mut(), panel, Some(true)).unwrap();
                crate::menus::invoke(h.state_mut(), &ctx, &id, json!({"options": style, key: false})).unwrap();
                assert!(!crate::panel_docking::is_front(h.state(), panel), "{id} {key}: the panel is hidden");
                let refused = crate::menus::invoke(h.state_mut(), &ctx, &id, json!({"options": style, key: "no"}));
                assert!(refused.is_err(), "{id} {key}: not a boolean: {refused:?}");
                assert!(!is_open(&h) && h.state().ui.type_panels.options.is_none(), "{id} {key}: no options open");
            }
            crate::panel_docking::show_panel(h.state_mut(), panel, Some(true)).unwrap();
            for options in [json!("1"), json!(-1), json!(1.5)] {
                assert!(crate::menus::invoke(h.state_mut(), &ctx, &id, json!({"options": options})).is_err(), "{id}: {options} is no style's id");
                assert!(crate::panel_docking::is_front(h.state(), panel), "{id}: a refused {options} leaves the panel");
            }
        }
    }
}

/// A newer file's style can hold an attribute this build cannot read: `attrs` sent back as it was read keeps it.
#[test]
fn attributes_sent_back_as_read_keep_one_this_build_does_not_know() {
    let (mut h, _, style) = window(false);
    let add = |doc: &mut photocraft_doc::Document| doc.text_styles.char_style_mut(style).unwrap().attrs.insert("fromTheFuture".into(), json!(7));
    h.state_mut()
        .session
        .edit("Newer file", |doc, _| {
            add(doc);
            Ok(())
        })
        .unwrap();
    options_dialog::open(h.state_mut(), style).unwrap();
    h.run_steps(SETTLE);
    let mut attrs = fields(&h)["attrs"].clone();
    attrs["size_pt"] = json!(44.0);
    set(&mut h, "attrs", attrs.clone()).unwrap();
    assert_eq!(fields(&h)["attrs"], attrs);
    attrs["fromTheFuture"] = json!(8);
    assert!(set(&mut h, "attrs", attrs.clone()).is_err(), "a new value of it is refused");
    // The command's own key beside the stored one read before: the new value counts.
    attrs["fromTheFuture"] = json!(7);
    attrs["size"] = json!(50);
    set(&mut h, "attrs", attrs).unwrap();
    click(&mut h, "OK");
    h.run_steps(SETTLE);
    let styles = h.state().session.active().unwrap().doc.text_styles.clone();
    let attrs = &styles.char_style(style).unwrap().attrs;
    assert_eq!((&attrs["size_pt"], &attrs["fromTheFuture"]), (&json!(50.0), &json!(7)), "OK applies the one and keeps the other");
}

/// A set by the command's own key beside the stored one as it was read gives the new value.
#[test]
fn a_new_size_counts_beside_the_size_read_before() {
    let (mut h, _, _) = opened();
    let mut attrs = fields(&h)["attrs"].clone();
    attrs["size"] = json!(44);
    set(&mut h, "attrs", attrs).unwrap();
    assert_eq!(fields(&h)["attrs"]["size_pt"], json!(44.0));
}

/// A style panel's reveal that follows the dialog's opening can be refused: the dialog opened for that call then closes
/// again with its preview and applies nothing.
#[test]
fn abandoning_closes_the_dialog_and_its_preview() {
    let (mut h, layer, style) = window(false);
    let before = state(&h, layer);
    options_dialog::open(h.state_mut(), style).unwrap();
    h.run_steps(SETTLE);
    set(&mut h, "attrs", json!({"size_pt": 44.0})).unwrap();
    let active = h.state().session.active_index().unwrap();
    assert!(color_picker::display_doc(h.state_mut(), active).is_some(), "the canvas shows the pending size");
    options_dialog::abandon(h.state_mut());
    assert!(h.state().text_style_preview.is_none(), "its preview ends");
    h.run_steps(SETTLE);
    assert!(!is_open(&h) && !h.state().dialog_open(), "the dialog is closed");
    assert_eq!(state(&h, layer), before, "nothing was applied");
}

#[test]
fn new_and_none_open_no_options() {
    let (mut h, ..) = window(false);
    let styles = |h: &Window| h.state().session.active().unwrap().doc.text_styles.character.len();
    let before = styles(&h);
    click(&mut h, "Create a character style");
    assert_eq!(styles(&h), before + 1, "New adds a style");
    assert!(!is_open(&h) && h.state().ui.type_panels.options.is_none(), "and opens no options");
    assert!(options_dialog::open(h.state_mut(), 0).is_err(), "None has no options");
    let ctx = h.ctx.clone();
    for (panel, id) in [("character", 99_u64), ("character", (1 << 32) + 1), ("paragraph", 99), ("paragraph", 1 << 32)] {
        let opened = crate::menus::invoke(h.state_mut(), &ctx, &format!("window.panel.{panel}Styles"), json!({"options": id}));
        assert!(opened.is_err(), "there is no {panel} style {id}: {opened:?}");
    }
}

#[test]
fn an_ok_whose_command_fails_keeps_the_dialog_and_its_edits() {
    let (mut h, layer, _) = opened();
    let before = state(&h, layer);
    set(&mut h, "name", json!("Loud")).unwrap();
    h.state_mut().services.automation_authorize =
        Some(|id, _| if id == "type.characterStyle.set" { Err(photocraft_engine::EngineError::Other("engine denied".into())) } else { Ok(()) });
    let reply = call(&mut h, "ui.dialog.confirm", json!({"dialog": "top"}));
    assert_eq!(reply["error"], "engine denied", "{reply}");
    h.run_steps(SETTLE);
    assert!(is_open(&h) && has(&h, "engine denied"), "the dialog stays and says why");
    assert_eq!((fields(&h)["name"].clone(), state(&h, layer)), (json!("Loud"), before.clone()));
    h.state_mut().services.automation_authorize = None;
    click(&mut h, "OK");
    assert!(!is_open(&h), "OK works again");
    assert_eq!(state(&h, layer).2, before.2 + 1);
}

#[test]
fn the_dialog_has_three_pages_and_always_opens_on_the_first() {
    let (mut h, _, style) = opened();
    let tops: Vec<f32> = PAGES
        .map(|page| {
            h.query_all_by_role(Role::ListItem)
                .chain(h.query_all_by_role(Role::ListBoxOption))
                .find(|n| n.accesskit_node().label().as_deref() == Some(page))
                .unwrap_or_else(|| panic!("{page} is listed"))
                .rect()
                .top()
        })
        .to_vec();
    assert!(tops.windows(2).all(|pair| pair[0] < pair[1]), "the pages in their order: {tops:?}");
    let shown = |h: &Window| [has(h, "Include Font size"), has(h, "Include Baseline shift"), has(h, "There are no OpenType settings here yet.")];
    let ok = h.get_by_label("OK").rect();
    for (at, page) in ["basic", "advanced", "openType"].into_iter().enumerate() {
        set(&mut h, "page", json!(page)).unwrap();
        assert_eq!(shown(&h), [at == 0, at == 1, at == 2], "{page} shows its own rows only");
        assert_eq!(h.get_by_label("OK").rect(), ok, "{page}: the dialog keeps its size");
        assert!(h.query_all_by_role(Role::TextInput).any(|n| n.accesskit_node().value().as_deref() == Some("Strong")), "{page} shows the name");
    }
    let id = h.state().framework.dialogs.stack().top().unwrap();
    crate::dialogs::testing::confirm(h.state_mut(), id).unwrap();
    options_dialog::open(h.state_mut(), style).unwrap();
    h.run_steps(SETTLE);
    assert_eq!(fields(&h)["page"], "basic");
}

#[test]
fn ok_is_one_history_step_and_one_undo_takes_it_back() {
    let (mut h, layer, _) = opened();
    let before = state(&h, layer);
    set(&mut h, "name", json!("Loud")).unwrap();
    set(&mut h, "attrs", json!({"size_pt": 44.0, "underline": true})).unwrap();
    assert_eq!(state(&h, layer), before, "nothing reaches the document before OK");
    click(&mut h, "OK");
    assert!(!is_open(&h));
    let after = state(&h, layer);
    assert_eq!(after.2, before.2 + 1, "name and attributes are one step");
    let style = &after.0["character"][0];
    assert_eq!((&style["name"], &style["attrs"]), (&json!("Loud"), &json!({"size_pt": 44.0, "underline": true})), "a left out colour is unset");
    assert_ne!(after.1, before.1, "the text follows");
    h.state_mut().run("edit.undo", json!({})).unwrap();
    assert_eq!(state(&h, layer), before, "one Undo restores the style and the layer");
}

#[test]
fn ok_with_nothing_changed_is_a_step_too() {
    let (mut h, layer, _) = opened();
    let before = state(&h, layer);
    key(&mut h, Key::Enter);
    assert!(!is_open(&h), "Enter right after opening is OK");
    let after = state(&h, layer);
    assert_eq!((&after.0, &after.1, after.2), (&before.0, &before.1, before.2 + 1));
}

#[test]
fn ok_adds_no_step_while_no_layer_uses_the_style() {
    let (mut h, layer, _) = window(false);
    let new = json!({"name": "Unused", "fromSelection": false, "attrs": {"size": 12}});
    let unused = h.state_mut().run("type.characterStyle.new", new).unwrap()["id"].as_u64().unwrap();
    let before = state(&h, layer);
    options_dialog::open(h.state_mut(), u32::try_from(unused).unwrap()).unwrap();
    h.run_steps(SETTLE);
    set(&mut h, "name", json!("Loud")).unwrap();
    set(&mut h, "attrs", json!({"size_pt": 44.0})).unwrap();
    click(&mut h, "OK");
    let after = state(&h, layer);
    assert_ne!(after.0, before.0, "the style changes");
    assert_eq!((&after.1, after.2), (&before.1, before.2), "the text and the history do not");
}

#[test]
fn cancel_escape_and_close_leave_everything_as_it_was() {
    for way in ["Cancel", "Escape", "Close"] {
        let (mut h, layer, _) = opened();
        let before = state(&h, layer);
        set(&mut h, "name", json!("Loud")).unwrap();
        set(&mut h, "attrs", json!({"size_pt": 44.0})).unwrap();
        let (shown, _) = crate::canvas::display_doc(h.state_mut(), 0);
        assert_eq!(shown.text_styles.character[0].attrs["size_pt"], 44.0, "the canvas shows the pending style");
        match way {
            "Escape" => key(&mut h, Key::Escape),
            button => click(&mut h, button),
        }
        assert!(!is_open(&h), "{way} closes the dialog");
        assert_eq!(state(&h, layer), before, "{way}");
        let (shown, _) = crate::canvas::display_doc(h.state_mut(), 0);
        assert!(std::sync::Arc::ptr_eq(&shown, &h.state().session.active().unwrap().doc), "{way}: the canvas shows the document again");
    }
}

#[test]
fn alt_turns_cancel_into_reset_which_brings_the_opening_values_back() {
    let (mut h, layer, _) = opened();
    let (before, opening) = (state(&h, layer), fields(&h));
    set(&mut h, "name", json!("Loud")).unwrap();
    set(&mut h, "attrs", json!({"tracking": 100.0})).unwrap();
    assert_ne!(fields(&h), opening);
    h.event(Event::ModifiersChanged(Modifiers::ALT));
    h.run_steps(2);
    assert!(!has(&h, "Cancel"), "Cancel reads Reset");
    let at = h.get_by_label("Reset").rect().center();
    h.event(Event::PointerMoved(at));
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::ALT });
    }
    h.run_steps(SETTLE);
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(SETTLE);
    assert!(is_open(&h), "Reset keeps the dialog open");
    assert_eq!(fields(&h), opening);
    assert_eq!(state(&h, layer), before);
}

#[test]
fn enter_in_an_edited_field_commits_it_and_the_next_enter_is_ok() {
    for (role, label, typed) in [(Role::SpinButton, "Font size", "33"), (Role::TextInput, "Style name", "Loud")] {
        let (mut h, layer, _) = opened();
        let before = state(&h, layer);
        type_over(&mut h, role, label, typed);
        key(&mut h, Key::Enter);
        assert!(is_open(&h), "{label}: the first Enter stays in the dialog");
        let now = fields(&h);
        assert!(now["name"] == typed || now["attrs"]["size_pt"] == 33.0, "{label}: it commits the field: {now}");
        assert_eq!(state(&h, layer), before, "{label}: and changes no document");
        key(&mut h, Key::Enter);
        assert!(!is_open(&h), "{label}: the second Enter is OK");
        assert_eq!(state(&h, layer).2, before.2 + 1, "{label}");
    }
}

#[test]
fn an_attribute_is_set_and_unset_by_its_check() {
    let (mut h, ..) = opened();
    click(&mut h, "Include Tracking");
    assert!(fields(&h)["attrs"].get("tracking").is_some(), "the check sets the attribute");
    click(&mut h, "Include Font size");
    assert!(fields(&h)["attrs"].get("size_pt").is_none(), "and unsets it");
}

#[test]
fn the_colour_picker_changes_the_pending_colour_which_cancel_takes_back() {
    let (mut h, layer, style) = opened();
    let (before, opening) = (state(&h, layer), fields(&h));
    let options = h.state().framework.dialogs.stack().top().unwrap();
    click(&mut h, "Text color");
    assert!(has(&h, "Color Picker (Text Color)"), "the Color row opens the picker");
    let picker = h.state().framework.dialogs.stack().top().unwrap();
    assert!(picker != options && h.state().framework.dialogs.stack().contains(options), "on top of the dialog");
    assert!(color_picker::open(h.state_mut(), Kind::Character, style).is_err(), "one picker at a time");
    set(&mut h, "color", json!("#00ff00")).unwrap();
    crate::dialogs::testing::confirm(h.state_mut(), picker).unwrap();
    h.run_steps(SETTLE);
    assert!(is_open(&h), "OK in the picker keeps the options open");
    assert_ne!(fields(&h)["attrs"]["color"], opening["attrs"]["color"], "the pending colour changed");
    assert_eq!(state(&h, layer), before, "the document did not");
    click(&mut h, "Cancel");
    assert_eq!(state(&h, layer), before);
}

#[test]
fn automation_reads_sets_confirms_and_cancels_the_dialog() {
    let (mut h, layer, _) = opened();
    let before = state(&h, layer);
    let listed = call(&mut h, "ui.inspect", json!({}))["result"]["dialogs"].clone();
    assert!(listed.to_string().contains("Strong"), "the dialog and its values are listed: {listed}");
    let bad = [("name", json!("  ")), ("page", json!("none")), ("attrs", json!({"size_pt": -1.0})), ("attrs", json!({"nothing": 1})), ("other", json!(1))];
    let opening = fields(&h);
    for (field, value) in bad {
        let reply = call(&mut h, "ui.dialog.set", json!({"dialog": "top", "field": field, "value": value}));
        assert!(reply.get("error").is_some(), "{field} {value}: {reply}");
        assert_eq!(fields(&h), opening, "{field} {value}: a refused value changes nothing");
    }
    let reply = call(&mut h, "ui.dialog.set", json!({"dialog": "top", "field": "name", "value": "Loud"}));
    assert!(reply.get("error").is_none(), "{reply}");
    let reply = call(&mut h, "ui.dialog.confirm", json!({"dialog": "top"}));
    assert!(reply.get("error").is_none(), "{reply}");
    assert!(!is_open(&h));
    let after = state(&h, layer);
    assert_eq!((&after.0["character"][0]["name"], after.2), (&json!("Loud"), before.2 + 1));
}

#[test]
fn a_refused_options_request_opens_neither_the_panel_nor_the_dialog() {
    let (mut h, _, style) = window(false);
    let app = h.state_mut();
    crate::panel_docking::show_panel(app, "characterStyles", Some(false)).unwrap();
    let mut ask = |id: u32| {
        let ctx = app.ctx().clone();
        let reply = crate::menus::invoke(app, &ctx, "window.panel.characterStyles", json!({"options": id}));
        (reply.is_ok(), crate::panel_docking::is_shown(app, "characterStyles"), options_dialog::current(app).is_some())
    };
    assert_eq!(ask(99), (false, false, false), "an unknown style");
    assert_eq!(ask(style), (true, true, true));
    assert_eq!(ask(99), (false, true, true), "the open dialog stays");
}

#[test]
fn the_dialog_works_while_a_pixel_layer_is_active() {
    let (mut h, layer, style) = window(false);
    h.state_mut().run("layer.new.layer", json!({})).unwrap();
    let before = state(&h, layer);
    options_dialog::open(h.state_mut(), style).unwrap();
    h.run_steps(SETTLE);
    set(&mut h, "attrs", json!({"size_pt": 44.0})).unwrap();
    click(&mut h, "OK");
    let after = state(&h, layer);
    assert_ne!(after.1, before.1, "the text that uses the style follows");
    assert_eq!(after.2, before.2 + 1);
}

#[test]
fn paragraph_styles_keep_their_form_and_a_step_per_edit() {
    let (mut h, layer, style) = window(true);
    let at = row(&h, "Strong");
    pointer(&mut h, at, Modifiers::NONE, 2);
    assert_eq!(h.state().ui.type_panels.options, Some((true, style)));
    assert!(has(&h, "Include Font size") && h.state().framework.dialogs.stack().is_empty(), "the form is in the panel");
    let before = state(&h, layer).2;
    for row in ["Include Tracking", "Include Leading"] {
        // The long form ends below the window, out of a pointer's reach.
        h.get_by_label(row).click_accesskit();
        h.run_steps(SETTLE);
    }
    assert_eq!(state(&h, layer).2, before + 2);
}

mod name_alert;

/// #34351: with the opened style deleted and a new style given its id, OK changes nothing and
/// closes the dialog; an outside edit of the same style still leaves the options open.
#[test]
fn ok_after_the_style_is_replaced_by_one_with_the_same_id_changes_nothing() {
    let (mut h, layer, style) = opened();
    set(&mut h, "name", json!("Replaced")).unwrap();
    set(&mut h, "attrs", json!({"size_pt": 44.0})).unwrap();
    // Delete and recreate with the same id without a frame in between: the held OK runs first.
    h.state_mut().run("type.characterStyle.delete", json!({"id": style})).unwrap();
    let new = h.state_mut().run("type.characterStyle.new", json!({"name": "Replacer", "fromSelection": false, "attrs": {"size": 12}})).unwrap();
    assert_eq!(new["id"], json!(style), "the new style takes the deleted style's id");
    let reply = call(&mut h, "ui.dialog.confirm", json!({"dialog": "top"}));
    assert!(reply.get("error").is_none(), "{reply}");
    h.run_steps(SETTLE);
    assert!(!is_open(&h), "OK closes the dialog");
    let st = h.state().session.active().unwrap();
    let replaced = st.doc.text_styles.char_style(style).expect("the replacement stays");
    assert_eq!(replaced.name, "Replacer", "the replacement is not renamed");
    assert_eq!(replaced.attrs, json!({"size_pt": 12.0}).as_object().unwrap().clone(), "and not restyled");
    let LayerContent::Text(text) = &st.doc.layer(LayerId(layer)).unwrap().content else { panic!("a type layer") };
    assert_eq!(text.runs[0].style.size_pt, 20.0, "the text keeps its size");
}

/// An outside edit of the style keeps the options open, so the identity is not the content.
#[test]
fn an_outside_edit_of_the_open_style_keeps_the_dialog() {
    let (mut h, layer, style) = opened();
    h.state_mut().run("type.characterStyle.set", json!({"id": style, "attrs": {"size": 33}})).unwrap();
    h.run_steps(SETTLE);
    assert!(is_open(&h), "an outside edit leaves the options open");
    let before = state(&h, layer);
    set(&mut h, "name", json!("Loud")).unwrap();
    click(&mut h, "OK");
    h.run_steps(SETTLE);
    assert!(!is_open(&h), "OK closes it");
    assert_eq!(h.state().session.active().unwrap().doc.text_styles.char_style(style).unwrap().name, "Loud");
    assert_ne!(state(&h, layer).0, before.0);
}
