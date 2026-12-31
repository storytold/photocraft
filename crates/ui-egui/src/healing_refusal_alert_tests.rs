//! #12111: a Healing Brush press on a hidden target layer, a layer with Lock All or several
//! selected layers (#33978) opens the reference application's alert with OK and paints nothing;
//! an Alt-click still only sets the source, a group is refused as the source (#13090) and the other tools keep theirs.

use egui::Modifiers;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;
use crate::tools::brush_refusal::brush_refusal_alert_tests::{active, alerts, app, refused, steps, stroke};

/// An Alt-click: the clone source.
fn set_source(app: &mut PhotocraftApp, x: f64, y: f64) {
    tool_event(app, ToolEvent::Down { x, y, pressure: 1.0 }, Modifiers::ALT);
    tool_event(app, ToolEvent::Up { x, y }, Modifiers::ALT);
}

/// #33978: the press healed the active one of the selected layers without a word.
#[test]
fn several_selected_layers() {
    let mut app = app(Tool::Healing);
    let painted = active(&app);
    app.run("layer.new.layer", json!({})).unwrap();
    let empty = active(&app);
    app.run("layer.select", json!({"layers": [empty, painted]})).unwrap();
    app.sync_views();
    set_source(&mut app, 50.0, 32.0);
    assert!(alerts(&app).is_empty(), "the Alt-click is not refused: {:?}", alerts(&app));
    assert_eq!(app.ui.clone_source, Some([50.0, 32.0]), "the source is set");
    let doc = std::sync::Arc::clone(&app.session.active().unwrap().doc);
    refused(&mut app, "Could not use the healing brush because more than one layer is selected.");
    assert!(std::sync::Arc::ptr_eq(&doc, &app.session.active().unwrap().doc), "nothing healed");
}

/// Pattern mode reads no source, and the stroke reads the active Clone Source slot: neither an earlier Alt-click nor
/// another slot's source makes the alert name one. A hidden group keeps the status bar.
#[test]
fn a_group_is_named_as_the_source_only_when_the_stroke_reads_one() {
    const NO_SOURCE: &str = "Could not use the Healing Brush Tool because the target layer is a group.";
    let mut app = app(Tool::Healing);
    set_source(&mut app, 50.0, 32.0);
    app.run("layer.new.group", json!({})).unwrap();
    app.ui.tool_options.healing_source = "pattern".into();
    refused(&mut app, NO_SOURCE);
    app.ui.tool_options.healing_source = "sampled".into();
    refused(&mut app, "Could not use the healing brush because the source is a group.");
    app.run("cloneSource.select", json!({"index": 1})).unwrap();
    refused(&mut app, NO_SOURCE);

    app.run("cloneSource.select", json!({"index": 0})).unwrap();
    refused(&mut app, "Could not use the healing brush because the source is a group.");
    let group = active(&app);
    app.run("layer.setProps", json!({"layer": group, "visible": false})).unwrap();
    let before = steps(&app);
    stroke(&mut app);
    assert_eq!(steps(&app), before, "no History step");
    assert!(alerts(&app).is_empty(), "{:?}", alerts(&app));
    assert_eq!(app.ui.status, photocraft_engine::hidden_target::HIDDEN);
}

/// Through the real canvas: a press reaches the tool through the host's preflight, which is where
/// the refusals run, so the Alt-click that sets the source must get past it.
mod canvas {
    use egui::Modifiers;
    use photocraft_engine::presets::PresetsExt;
    use serde_json::json;

    use crate::alt_click_tests::{click, harness, two_colours};
    use crate::state::Tool;
    use crate::tools::brush_refusal::brush_refusal_alert_tests::{alerts, steps};

    #[test]
    fn an_alt_click_on_a_refused_target_sets_the_source_and_a_click_is_refused() {
        for case in ["hidden", "locked", "several layers"] {
            let mut h = harness(two_colours());
            h.state_mut().ui.tool = Tool::Healing;
            let id = h.state().session.active().unwrap().active_layer.unwrap().0;
            match case {
                "hidden" => {
                    h.state_mut().run("layer.setProps", json!({"layer": id, "visible": false})).unwrap();
                }
                "locked" => {
                    h.state_mut().run("layer.setProps", json!({"locks": {"all": true}})).unwrap();
                }
                _ => {
                    h.state_mut().run("layer.new.layer", json!({})).unwrap();
                    let empty = h.state().session.active().unwrap().active_layer.unwrap().0;
                    h.state_mut().run("layer.select", json!({"layers": [empty, id]})).unwrap();
                }
            }
            let before = steps(h.state());
            click(&mut h, 150.0, 50.0, Modifiers::ALT);
            assert_eq!(steps(h.state()), before, "{case}: no History step");
            assert!(h.state().session.presets().clone.active().source.is_some(), "{case}: the source is set");
            assert!(alerts(h.state()).is_empty(), "{case}: no alert: {:?}", alerts(h.state()));
            // A plain click is still refused.
            click(&mut h, 50.0, 50.0, Modifiers::NONE);
            assert_eq!(alerts(h.state()).len(), 1, "{case}: {:?}", alerts(h.state()));
        }
    }
}
