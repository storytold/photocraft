//! #13056: a key for the Mixer Brush's Auto-Load, Auto-Clean or Sample All Layers changes the Mixer Brush's own
//! setting also while another painting tool is selected, and leaves that tool's brush as it was.

use egui::{Event, Key, Modifiers, vec2};
use egui_kittest::Harness;
use photocraft_engine::BrushSettings;
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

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
fn a_key_flips_the_mixer_brush_and_not_the_selected_tools_brush() {
    let mut h = harness();
    pick(&mut h, Tool::MixerBrush);
    h.state_mut().run("tools.setBrush", json!({"size": 61})).unwrap();
    let mixer = brush(&h);
    pick(&mut h, Tool::Eraser);
    let eraser = brush(&h);
    for (i, (id, _, key)) in KEYS.into_iter().enumerate() {
        tap(&mut h, key);
        assert_eq!(brush(&h), eraser, "{id}: the Eraser's brush stays");
        pick(&mut h, Tool::MixerBrush);
        let mut want = switches(&mixer);
        want[i] = !want[i];
        assert_eq!(switches(&brush(&h)), want, "{id} flips its own setting of the Mixer Brush");
        assert_eq!(brush(&h).size, mixer.size, "{id} keeps the rest of the Mixer Brush");
        // With the Mixer Brush selected the same key flips it back.
        tap(&mut h, key);
        assert_eq!(switches(&brush(&h)), switches(&mixer), "{id} on the Mixer Brush itself");
        pick(&mut h, Tool::Eraser);
    }
}

#[test]
fn a_key_before_the_mixer_brush_was_ever_used_counts_on_its_first_use() {
    let mut plain = harness();
    pick(&mut plain, Tool::Brush);
    let untouched = brush(&plain);

    let mut h = harness();
    // The Move tool has no brush, so the untouched Brush still owns the session brush.
    crate::tool_memory::select(h.state_mut(), Tool::Move);
    h.run_steps(2);
    tap(&mut h, Key::F7);
    tap(&mut h, Key::F9);
    pick(&mut h, Tool::Brush);
    assert_eq!(brush(&h), untouched, "the Brush still starts with its own preset");
    pick(&mut h, Tool::MixerBrush);
    assert_eq!(switches(&brush(&h)), [false, true, true]);
}

#[test]
fn a_refused_toggle_changes_neither_brush() {
    let mut h = harness();
    pick(&mut h, Tool::MixerBrush);
    let mixer = brush(&h);
    pick(&mut h, Tool::Brush);
    let selected = brush(&h);
    for (id, ..) in KEYS {
        assert!(h.state_mut().run(id, json!({"on": "yes"})).is_err(), "{id}");
        assert_eq!(brush(&h), selected, "{id}");
    }
    pick(&mut h, Tool::MixerBrush);
    assert_eq!(switches(&brush(&h)), switches(&mixer));
}
