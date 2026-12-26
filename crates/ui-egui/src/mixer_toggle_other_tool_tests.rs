//! #13056: a key for the Mixer Brush's Auto-Load, Auto-Clean or Sample All Layers works while the Mixer Brush is
//! selected. With another tool it changes neither that tool's brush nor the Mixer Brush, as measured on the
//! reference application.

use craft::automation::actions::ActionStep;
use egui::{Event, Key, Modifiers, vec2};
use egui_kittest::Harness;
use photocraft_engine::BrushSettings;
use photocraft_engine::actions_cmds::{Action, ActionsExt};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

const REFUSAL: &str = "Select the Mixer Brush to change its settings.";

type H = Harness<'static, Box<PhotocraftApp>>;

const KEYS: [(&str, &str, Key); 3] =
    [("brush.mixer.autoLoad", "F7", Key::F7), ("brush.mixer.autoClean", "F8", Key::F8), ("brush.mixer.sampleAllLayers", "F9", Key::F9)];

/// The whole app with a document and a key on each of the three commands.
fn harness() -> H {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 80, "height": 80})).unwrap();
        for (id, key, _) in KEYS {
            app.run("edit.keyboardShortcuts", json!({"set": {id: key}})).unwrap();
        }
        app
    });
    h.run_steps(8);
    h
}

fn pick(h: &mut H, tool: Tool) {
    crate::tool_memory::select(h.state_mut(), tool);
    h.run_steps(2);
    assert_eq!(h.state().ui.tool, tool);
}

fn tap(h: &mut H, key: Key) {
    for pressed in [true, false] {
        h.event(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE });
        h.run_steps(2);
    }
}

fn brush(h: &H) -> BrushSettings {
    (*h.state().session.tools.brush).clone()
}

fn switches(b: &BrushSettings) -> [bool; 3] {
    [b.mixer.load_after_stroke, b.mixer.clean_after_stroke, b.mixer.sample_all_layers]
}

#[test]
fn a_key_flips_its_setting_only_while_the_mixer_brush_is_selected() {
    let mut h = harness();
    pick(&mut h, Tool::MixerBrush);
    let mixer = brush(&h);
    for tool in [Tool::Eraser, Tool::Brush, Tool::Move] {
        pick(&mut h, tool);
        let selected = brush(&h);
        for (id, _, key) in KEYS {
            // So the reason read below is this key's, not the one before.
            h.state_mut().ui.status.clear();
            h.state_mut().ui.status_error = false;
            tap(&mut h, key);
            assert_eq!(brush(&h), selected, "{id} with {tool:?}: its brush stays");
            assert!(h.state().ui.status_error && h.state().ui.status.contains(REFUSAL), "{id} with {tool:?} says why: {}", h.state().ui.status);
        }
        pick(&mut h, Tool::MixerBrush);
        assert_eq!(switches(&brush(&h)), switches(&mixer), "the keys pressed with {tool:?} left the Mixer Brush alone");
    }
    for (i, (id, _, key)) in KEYS.into_iter().enumerate() {
        let mut want = switches(&brush(&h));
        want[i] = !want[i];
        tap(&mut h, key);
        assert_eq!(switches(&brush(&h)), want, "{id} flips its own setting");
    }
}

/// An action picks the tool and runs the switch with no frame in between.
#[test]
fn a_switch_right_after_picking_the_mixer_brush_changes_that_brush() {
    let mut h = harness();
    pick(&mut h, Tool::MixerBrush);
    let mixer = brush(&h);
    pick(&mut h, Tool::Eraser);
    let eraser = brush(&h);
    crate::tool_memory::select(h.state_mut(), Tool::MixerBrush);
    h.state_mut().run("brush.mixer.autoLoad", json!({})).unwrap();
    assert_eq!(brush(&h).mixer.load_after_stroke, !mixer.mixer.load_after_stroke);
    pick(&mut h, Tool::Eraser);
    assert_eq!(brush(&h), eraser);
}

/// Action steps run on the engine past the shell's command path, so they need the same check.
#[test]
fn a_played_action_step_needs_the_mixer_brush_too() {
    let mut h = harness();
    pick(&mut h, Tool::MixerBrush);
    let mixer = brush(&h);
    pick(&mut h, Tool::Eraser);
    let eraser = brush(&h);
    for (id, ..) in KEYS {
        h.state_mut().session.actions_mut().list.push(Action::new(id, vec![ActionStep::new(id, json!({}))])).unwrap();
        let played = h.state_mut().run("actions.play", json!({"action": id})).unwrap();
        assert!(played["failed"]["error"].as_str().is_some_and(|e| e.contains(REFUSAL)), "{id} with the Eraser: {played}");
        assert_eq!(brush(&h), eraser, "{id} leaves the Eraser's brush");
    }
    pick(&mut h, Tool::MixerBrush);
    assert_eq!(switches(&brush(&h)), switches(&mixer));
    for (i, (id, ..)) in KEYS.into_iter().enumerate() {
        let mut want = switches(&brush(&h));
        want[i] = !want[i];
        let played = h.state_mut().run("actions.play", json!({"action": id})).unwrap();
        assert!(played.get("failed").is_none(), "{id} with the Mixer Brush: {played}");
        assert_eq!(switches(&brush(&h)), want, "{id}");
    }
}
