//! #18133: a letter no unit holds, typed into the marquee Feather field, is the tool key it stands for; unit letters
//! stay text. Driven through the whole app: its options bar, the frame hooks and the shortcut runtime.
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use serde_json::json;

use crate::PhotocraftApp;
use crate::shortcut_dispatch::tests::app_harness;
use crate::state::Tool;

fn harness(tool: Tool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    app.ui.tool = tool;
    for tool in Tool::ALL {
        app.ui.tool_options.set_feather(tool, 7.0);
    }
    app_harness(app)
}

/// Every tool with a Feather still has the harness's.
fn feather_unchanged(h: &Harness<'_, Box<PhotocraftApp>>) -> bool {
    let options = &h.state().ui.tool_options;
    Tool::ALL.into_iter().filter(|tool| crate::state::ToolOptions::has_feather(*tool)).all(|tool| options.feather(tool) == 7.0)
}

/// Clicks a spin button whose name starts with `label` in the options bar, and selects its text.
fn focus_field(h: &mut Harness<'_, Box<PhotocraftApp>>, label: &str) {
    let at = h
        .query_all_by_role(egui::accesskit::Role::SpinButton)
        .find(|n| n.accesskit_node().label().is_some_and(|name| name.starts_with(label)))
        .unwrap_or_else(|| panic!("the {label} field"))
        .rect()
        .center();
    h.event(Event::PointerMoved(at));
    h.event(Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.event(Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(3);
    key(h, Key::A, Modifiers::COMMAND);
}

fn key(h: &mut Harness<'_, Box<PhotocraftApp>>, key: Key, modifiers: Modifiers) {
    h.event(Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers });
    h.event(Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers });
    h.run_steps(3);
}

/// Types `text` one character a frame, each with its key's press and release as a keyboard sends them.
fn type_text(h: &mut Harness<'_, Box<PhotocraftApp>>, text: &str) {
    for c in text.chars() {
        let key = Key::from_name(&c.to_ascii_uppercase().to_string());
        if let Some(key) = key {
            h.event(Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
        }
        h.event(Event::Text(c.to_string()));
        if let Some(key) = key {
            h.event(Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE });
        }
        h.run_steps(3);
    }
}

/// A letter no unit holds drops the field's draft and is its tool's key; one no tool has only drops the draft. Nothing
/// is left behind on the old tool's field: back on it, the first scrub of its label counts. Unit letters stay text and
/// commit, and an arrow steps the value, through the whole window.
#[test]
fn a_letter_no_unit_holds_drops_the_draft_and_picks_its_tool() {
    let mut h = harness(Tool::RectMarquee);
    h.state_mut().run("select.all", json!({})).unwrap();
    for (tool, typed, want) in
        [(Tool::RectMarquee, "12q", Tool::RectMarquee), (Tool::Lasso, "a", Tool::PathSelection), (Tool::RectMarquee, "12a", Tool::PathSelection)]
    {
        h.state_mut().ui.tool = tool;
        h.run_steps(4);
        focus_field(&mut h, "Feather");
        type_text(&mut h, typed);
        assert_eq!(h.state().ui.tool, want, "{tool:?}, typed {typed}");
        assert!(feather_unchanged(&h), "{tool:?}, typed {typed}: Feather unchanged");
        assert!(h.state().session.active().unwrap().doc.selection.is_some(), "the abandoned draft's Escape deselects nothing");
    }

    h.state_mut().ui.tool = Tool::RectMarquee;
    h.run_steps(4);
    assert!(feather_unchanged(&h), "the abandoned draft does not come back");
    let from = h
        .query_all(egui_kittest::kittest::by().include_labels())
        .find(|n| n.accesskit_node().role() == egui::accesskit::Role::Label && n.accesskit_node().label().is_some_and(|label| label.starts_with("Feather")))
        .expect("the Feather label")
        .rect()
        .center();
    let to = from + egui::vec2(20.0, 0.0);
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    h.event(Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
    h.run_steps(1);
    // One move, checked before the release: the release commits the whole drag, which would hide a lost step.
    h.event(Event::PointerMoved(to));
    h.run_steps(1);
    assert!(h.state().ui.tool_options.feather(Tool::RectMarquee) > 7.0, "the first scrub step raised Feather");
    h.event(Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
    h.run_steps(3);

    focus_field(&mut h, "Feather");
    type_text(&mut h, "12px");
    key(&mut h, Key::Enter, Modifiers::NONE);
    assert_eq!(h.state().ui.tool, Tool::RectMarquee, "unit letters pick no tool");
    assert_eq!(h.state().ui.tool_options.feather(Tool::RectMarquee), 12.0);
    let mark = craft::i18n::Region::system().decimal.filter(|mark| *mark == ',').unwrap_or('.');
    focus_field(&mut h, "Feather");
    type_text(&mut h, &format!("12{mark}3"));
    key(&mut h, Key::Enter, Modifiers::NONE);
    assert_eq!(h.state().ui.tool_options.feather(Tool::RectMarquee), 12.3, "a typed tenth is kept");
    let selection = h.state().session.active().unwrap().doc.selection.clone();
    focus_field(&mut h, "Feather");
    key(&mut h, Key::ArrowUp, Modifiers::NONE);
    assert!((h.state().ui.tool_options.feather(Tool::RectMarquee) - 12.4).abs() < 1e-4, "Up adds a tenth");
    assert!(h.state().session.active().unwrap().doc.selection == selection, "the arrow moves no selection");
}

#[test]
fn other_options_bar_fields_keep_their_letters() {
    // The Magic Wand's Tolerance field: the letter stays the field's, and no tool key fires.
    let mut h = harness(Tool::MagicWand);
    focus_field(&mut h, "Tolerance");
    type_text(&mut h, "a");
    h.run_steps(4);
    assert_eq!(h.state().ui.tool, Tool::MagicWand);
}

/// Gives Q to the three lassos, which Quick Mask gave up (what OK in Edit › Keyboard Shortcuts leaves).
fn lassos_on_q(h: &mut Harness<'_, Box<PhotocraftApp>>) {
    let app = h.state_mut();
    app.run("prefs.set", json!({"path": "shortcuts.select.editInQuickMaskMode", "value": ""})).unwrap();
    for tool in [Tool::Lasso, Tool::PolygonLasso, Tool::MagneticLasso] {
        app.run("prefs.set", json!({"path": format!("shortcuts.{}", crate::tool_shortcuts::id(tool)), "value": "Q"})).unwrap();
    }
}

/// Types `c` with Shift held, as a keyboard sends it: Shift down, the key with its text, then Shift up a pass later.
fn type_shifted(h: &mut Harness<'_, Box<PhotocraftApp>>, c: char) {
    let key = Key::from_name(&c.to_ascii_uppercase().to_string()).expect("a letter key");
    h.event(Event::ModifiersChanged(Modifiers::SHIFT));
    h.event(Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::SHIFT });
    h.event(Event::Text(c.to_ascii_uppercase().to_string()));
    h.event(Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::SHIFT });
    h.run_steps(3);
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_steps(3);
}

/// #23820: a letter the user gave several tools is their group in the field too, and the field's draft is dropped.
/// Shift+letter enters the group and then steps it in toolbar order, as outside the field; with Use Shift Key for Tool
/// Switch off the plain letter does, past the last tool to the first.
#[test]
fn a_shared_letter_steps_its_tools_from_the_field() {
    let mut h = harness(Tool::RectMarquee);
    lassos_on_q(&mut h);
    for (shift, enter, want) in [
        (true, true, Tool::Lasso),
        (true, false, Tool::PolygonLasso),
        (true, false, Tool::MagneticLasso),
        (true, false, Tool::Lasso),
        (false, true, Tool::Lasso),
        (false, false, Tool::PolygonLasso),
        (false, false, Tool::MagneticLasso),
        (false, false, Tool::Lasso),
    ] {
        if enter {
            h.state_mut().ui.remember_group_tool(Tool::Lasso);
            h.state_mut().ui.tool = Tool::RectMarquee;
        }
        h.state_mut().session.edit_prefs(|prefs| prefs.tools.use_shift_key_for_tool_switch = shift);
        h.run_steps(2);
        focus_field(&mut h, "Feather");
        if shift {
            type_shifted(&mut h, 'q');
        } else {
            type_text(&mut h, "q");
        }
        h.run_steps(4);
        assert_eq!(h.state().ui.tool, want, "Shift: {shift}");
        assert!(feather_unchanged(&h), "Feather unchanged");
    }
}

/// K is Move's further key and Frame's main key: K typed in the field picks within the two, as outside it (#21295). The
/// letter of a tool whose keys are off picks nothing (#12594).
#[test]
fn a_further_key_picks_within_its_group_and_a_hidden_tools_letter_picks_nothing() {
    let mut h = harness(Tool::RectMarquee);
    let typed = |h: &mut Harness<'_, Box<PhotocraftApp>>, letter: &str| {
        h.state_mut().ui.tool = Tool::RectMarquee;
        h.run_steps(2);
        focus_field(h, "Feather");
        type_text(h, letter);
        h.run_steps(4);
        h.state().ui.tool
    };
    let id = crate::tool_shortcuts::id(Tool::Move);
    h.state_mut().run("edit.keyboardShortcuts", json!({"alternates": {id: ["K"]}})).unwrap();
    h.state_mut().ui.remember_group_tool(Tool::Frame);
    assert_eq!(typed(&mut h, "k"), Tool::Frame, "K's last tool, not one of V's");

    let id = crate::tool_shortcuts::id(Tool::Blur);
    h.state_mut().run("edit.keyboardShortcuts", json!({"set": {id: "Q"}})).unwrap();
    for (off, want) in [(false, Tool::Blur), (true, Tool::RectMarquee)] {
        h.state_mut().run("edit.toolbar", json!({"reset": true, "extras": [["Blur"]], "disableHiddenShortcuts": off})).unwrap();
        assert_eq!(typed(&mut h, "q"), want, "keys off: {off}");
    }
}
