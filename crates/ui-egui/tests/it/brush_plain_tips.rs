//! #18757: choosing a plain tip keeps the Brush tool's current options.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_ui_egui::{PhotocraftApp, Tool};
use serde_json::json;

#[test]
fn plain_round_picker_switches_tips_without_resetting_tool_options() {
    // Full app frames exercise the hosted picker and its memoized rows between selections.
    let mut h = Harness::builder().with_size(egui::vec2(1200.0, 900.0)).with_step_dt(1.0 / 60.0).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut session = photocraft_engine::Session::new();
        session.prefs.edit(|p| {
            p.interface.language = "en".into();
            p.brush_picker = json!({"recent_row": false});
        });
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), session, Default::default());
        app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.ui.tool = Tool::Brush;
        app
    });
    h.run_steps(4);
    h.state_mut()
        .run("tools.setBrush", json!({"size": 40, "opacity": 0.6, "flow": 0.3, "mode": "Multiply", "pressureSize": true, "pressureOpacity": true}))
        .unwrap();
    let options = |app: &PhotocraftApp| {
        let b = &app.session.tools.brush;
        (b.size, b.opacity, b.flow, b.mode, b.pressure_size, b.pressure_opacity)
    };
    let expected = options(h.state());
    // The canvas context menu opens this same picker at the pointer.
    let r = h.state().last_canvas_rect;
    h.state_mut().ui.brush_picker = Some([r.left() + 20.0, r.top() + 10.0]);
    h.run_steps(3);
    for name in ["Hard Round", "Soft Round", "Hard Round"] {
        h.get_by_label_contains(&format!("{name},")).click();
        h.run_steps(3);
        assert_eq!(h.state().session.tools.current_preset.as_deref(), Some(name), "the real picker applied the selected tip");
        assert_eq!(options(h.state()), expected, "{name} keeps the current tool options");
        let preset = h.state().session.tools.presets.iter().find(|p| p.name == name).unwrap();
        assert_eq!(h.state().session.tools.brush.hardness, preset.brush.hardness);
    }
    // A named size variant still restores the options it deliberately captures.
    h.get_by_label_contains("Hard Round Fine,").click();
    h.run_steps(3);
    let fine = h.state().session.tools.presets.iter().find(|p| p.name == "Hard Round Fine").unwrap();
    let b = &fine.brush;
    let captured = (b.size, b.opacity, b.flow, b.mode, b.pressure_size, b.pressure_opacity);
    assert_ne!(captured, expected, "the named brush has its own tool settings");
    assert_eq!(options(h.state()), captured);
    h.get_by_label_contains("Soft Round,").click();
    h.run_steps(3);
    assert_eq!(options(h.state()), captured, "a plain tip keeps the newly chosen options too");
}
