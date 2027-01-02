//! #18431: Keyboard Shortcuts › Tools lists Toggle Preview Mode on N. With the Object Selection tool
//! and a document, key down turns Show all objects on (the bar's button reads pressed) and key up
//! turns it off, also when it was on before; a tap leaves it off and no history state; repeats of the
//! held key change nothing; other tools, no document and a focused text field keep today's behaviour.
//! A rebound key acts the same and a cleared one does nothing. Keys go in as window events, so they
//! reach the runtime and come back as fired commands: on the canvas alone, and once in the whole window,
//! which has the options bar and the text fields.

use egui::accesskit::{Role, Toggled};
use egui::{Event, Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;
use crate::tool_shortcuts::PREVIEW_MODE;

/// The app with the Object Selection tool and an open document.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 60, "height": 40})).unwrap();
    app.ui.tool = Tool::ObjectSelection;
    app
}

fn event(key: Key, pressed: bool, repeat: bool) -> Event {
    Event::Key { key, physical_key: None, pressed, repeat, modifiers: Modifiers::NONE }
}

/// `events` in one frame, then the frame that runs the commands they fired.
fn send(app: &mut PhotocraftApp, events: Vec<Event>) {
    testing::raw_frame(app, events);
    testing::frame(app);
}

/// `k` going down or up.
fn key(app: &mut PhotocraftApp, k: Key, pressed: bool) {
    send(app, vec![event(k, pressed, false)]);
}

fn show_all(app: &PhotocraftApp) -> bool {
    app.ui.tool_options.object_show_all_objects
}

fn history_len(app: &PhotocraftApp) -> usize {
    app.session.active().map_or(0, |st| st.history.past_len())
}

#[test]
fn keyboard_shortcuts_lists_toggle_preview_mode_on_n_in_the_tools_set() {
    let rows = crate::shortcut_dispatch::command_rows(&app());
    let row = rows.iter().find(|r| r.command.id == PREVIEW_MODE).expect("a Toggle Preview Mode row");
    assert_eq!(row.label, "Toggle Preview Mode");
    assert_eq!(row.paths.first().and_then(|p| p.first()).map(String::as_str), Some("Tools"), "in the Tools set");
    assert!(row.defaults.iter().any(|b| b.to_string() == "N"), "N by default: {:?}", row.defaults);
}

#[test]
fn n_shows_all_objects_only_while_it_is_held() {
    let mut a = app();
    let before = history_len(&a);
    assert!(!show_all(&a), "off to start with");
    key(&mut a, Key::N, true);
    assert!(show_all(&a), "key down: Show all objects on");
    for _ in 0..2 {
        send(&mut a, vec![event(Key::N, true, true)]);
        assert!(show_all(&a), "a repeat keeps the preview on");
    }
    key(&mut a, Key::N, false);
    assert!(!show_all(&a), "key up: off again");
    // Already on: holding keeps it on and the release turns it off.
    a.ui.tool_options.object_show_all_objects = true;
    key(&mut a, Key::N, true);
    assert!(show_all(&a), "held over an on toggle: still on");
    key(&mut a, Key::N, false);
    assert!(!show_all(&a), "release turns it off whatever it was before");
    // A press and release in one frame: on again first, so a tap that did nothing would show.
    a.ui.tool_options.object_show_all_objects = true;
    send(&mut a, vec![event(Key::N, true, false), event(Key::N, false, false)]);
    testing::frame(&mut a);
    assert!(!show_all(&a), "a tap leaves nothing behind");
    assert_eq!(history_len(&a), before, "the preview adds no history state");
}

#[test]
fn n_does_nothing_with_another_tool_or_without_a_document() {
    use craft::ui::runtime::commands::FirePhase;
    let mut a = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    a.ui.tool = Tool::ObjectSelection;
    key(&mut a, Key::N, true);
    assert!(!show_all(&a), "no document: N down changes nothing");
    // Without a frame, which could turn the preview off again.
    crate::tool_shortcuts::preview_mode_key(&mut a, FirePhase::Press);
    assert!(!show_all(&a), "no document: the key changes no toggle");
    key(&mut a, Key::N, false);
    assert_eq!(a.ui.tool, Tool::ObjectSelection);
    a.run("file.new", json!({"width": 60, "height": 40})).unwrap();
    a.ui.tool = Tool::QuickSelection;
    let before = history_len(&a);
    key(&mut a, Key::N, true);
    assert!(!show_all(&a), "Quick Selection: no preview while N is down");
    key(&mut a, Key::N, false);
    assert_eq!(a.ui.tool, Tool::QuickSelection, "N picks no tool");
    assert_eq!(history_len(&a), before, "no history state");
    // Without a frame: the frame after turns the preview off with any other tool.
    crate::tool_shortcuts::preview_mode_key(&mut a, FirePhase::Press);
    assert!(!show_all(&a), "Quick Selection: N down changes no toggle");
}

#[test]
fn a_rebound_key_acts_the_same_and_a_cleared_one_does_nothing() {
    let mut a = app();
    // As the Keyboard Shortcuts dialog commits a row's edit.
    a.run("edit.keyboardShortcuts", json!({"set": {PREVIEW_MODE: "F7"}, "allowUnknown": true, "removeConflicts": false})).unwrap();
    testing::frame(&mut a);
    key(&mut a, Key::N, true);
    assert!(!show_all(&a), "N no longer drives the preview");
    key(&mut a, Key::N, false);
    key(&mut a, Key::F7, true);
    assert!(show_all(&a), "the new key does");
    key(&mut a, Key::F7, false);
    assert!(!show_all(&a), "and its release turns it off");
    a.run("edit.keyboardShortcuts", json!({"set": {PREVIEW_MODE: ""}, "allowUnknown": true, "removeConflicts": false})).unwrap();
    testing::frame(&mut a);
    for k in [Key::N, Key::F7] {
        key(&mut a, k, true);
        assert!(!show_all(&a), "cleared: {k:?} does nothing");
        key(&mut a, k, false);
    }
}

/// In the whole window: the options bar follows the held key, and a focused text field takes it.
#[test]
fn the_button_reads_pressed_while_n_is_held_and_a_focused_field_takes_n() {
    type H = Harness<'static, Box<PhotocraftApp>>;
    /// The runtime takes the key in the first frame and the app runs the command it fired in the next.
    fn key(h: &mut H, pressed: bool) {
        h.event(event(Key::N, pressed, false));
        h.run_steps(2);
    }
    fn button_pressed(h: &H) -> bool {
        let button = h.query_all_by_label("Show all objects").find(|n| n.accesskit_node().role() == Role::Button).expect("the Show all objects button");
        button.accesskit_node().toggled() == Some(Toggled::True)
    }
    let app = app();
    let ctx = app.ctx().clone();
    let mut h: H = Harness::builder().with_size(vec2(1440.0, 900.0)).with_context(ctx).with_max_steps(64).build_eframe(move |_| app);
    h.run_steps(4);
    assert!(!button_pressed(&h), "off to start with");
    key(&mut h, true);
    assert!(show_all(h.state()) && button_pressed(&h), "the button reads pressed");
    key(&mut h, false);
    assert!(!show_all(h.state()) && !button_pressed(&h), "and off again");
    // A tap over an on toggle: the button does not keep its pressed look.
    h.state_mut().ui.tool_options.object_show_all_objects = true;
    h.run_steps(2);
    assert!(button_pressed(&h));
    h.input_mut().events.extend([event(Key::N, true, false), event(Key::N, false, false)]);
    h.run_steps(3);
    assert!(!show_all(h.state()) && !button_pressed(&h), "a tap leaves the button off");

    let field = h.query_all_by_role(Role::TextInput).next().expect("a text field in the app");
    field.focus();
    h.run_steps(2);
    assert!(h.ctx.memory(|m| m.focused()).is_some(), "the field has the keyboard");
    key(&mut h, true);
    assert!(!show_all(h.state()), "a focused field takes N: no preview");
    key(&mut h, false);
    assert!(!show_all(h.state()));
}
