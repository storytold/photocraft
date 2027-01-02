//! #16792, #18512, #17736: the Ctrl+Alt+drag (Alt+right-drag) readout of the Brush, the Art History Brush and the Mixer
//! Brush with a round tip has a third row, Opacity, after Diameter and Hardness, as the reference application does. The
//! row reads the brush's current opacity in whole percents and the drag never changes it. With "Vary Round Brush Hardness
//! on HUD" off the level row is already Opacity, so the readout keeps its two rows. The Pencil
//! stands for the tools with two rows either way; the two tools whose third row is a Tolerance have files of their own.

use serde_json::json;

use super::*;

use crate::canvas::{ToolEvent, testing};

fn chord() -> egui::Modifiers {
    egui::Modifiers { alt: true, ctrl: true, ..Default::default() }
}

/// The rows the readout asked for at `ev`, as (label, value) pairs.
fn readout(app: &mut PhotocraftApp, ev: ToolEvent) -> Vec<(String, String)> {
    crate::canvas::tool_event_response(app, ev, chord())
        .readout
        .map(|r| r.rows.into_iter().map(|(label, value)| (label.as_str().to_owned(), value)).collect())
        .unwrap_or_default()
}

fn labels(rows: &[(String, String)]) -> Vec<&str> {
    rows.iter().map(|(label, _)| label.as_str()).collect()
}

#[test]
fn the_brush_art_history_and_mixer_readouts_have_a_third_row_with_the_current_opacity() {
    let mut a = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    a.run("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
    a.sync_views();
    // The Ctrl+Alt chord is a Mac gesture: off macOS the window host reports Ctrl as the command key.
    testing::on_a_mac(&a);
    for (tool, third) in [(Tool::Brush, true), (Tool::ArtHistoryBrush, true), (Tool::MixerBrush, true), (Tool::Pencil, false)] {
        a.ui.tool = tool;
        crate::paint_mouse::sync_tool_brush(&mut a);
        a.run("tools.setBrush", json!({"brush": {"size": 40, "hardness": 0.5, "opacity": 0.426}})).unwrap();
        a.run("prefs.set", json!({"path": "tools.varyRoundBrushHardnessOnHud", "value": true})).unwrap();
        let (doc, steps) = {
            let state = a.session.active().unwrap();
            (state.doc.clone(), state.history.past_len())
        };
        let rows: &[&str] = if third { &["Diameter:", "Hardness:", "Opacity:"] } else { &["Diameter:", "Hardness:"] };

        let first = readout(&mut a, ToolEvent::Down { x: 100.0, y: 50.0, pressure: 1.0 });
        assert_eq!(labels(&first), rows, "{tool:?}: the rows, in the reference's order");
        // A movement right, then one down: the Brush judges each movement on its own (#17614).
        readout(&mut a, ToolEvent::Move { x: 130.0, y: 50.0, pressure: 1.0 });
        let dragged = readout(&mut a, ToolEvent::Move { x: 130.0, y: 70.0, pressure: 1.0 });
        assert_eq!(labels(&dragged), rows, "{tool:?}: the same rows through the drag");
        assert_ne!(dragged[0].1, first[0].1, "{tool:?}: the diameter followed the drag");
        assert_ne!(dragged[1].1, first[1].1, "{tool:?}: the hardness followed the drag");
        if third {
            assert_eq!((first[2].1.as_str(), dragged[2].1.as_str()), ("43%", "43%"), "{tool:?}: the third row is the brush's opacity");
        }
        readout(&mut a, ToolEvent::Up { x: 130.0, y: 70.0 });
        assert_eq!(a.session.tools.brush.opacity, 0.426, "{tool:?}: the brush's opacity stayed");

        a.run("prefs.set", json!({"path": "tools.varyRoundBrushHardnessOnHud", "value": false})).unwrap();
        let got = readout(&mut a, ToolEvent::Down { x: 100.0, y: 50.0, pressure: 1.0 });
        assert_eq!(labels(&got), ["Diameter:", "Opacity:"], "{tool:?}: two rows, the level row Opacity");
        let hardness = a.session.tools.brush.hardness;
        let down = readout(&mut a, ToolEvent::Move { x: 100.0, y: 90.0, pressure: 1.0 });
        assert_eq!(labels(&down), ["Diameter:", "Opacity:"], "{tool:?}: still two rows in the drag");
        readout(&mut a, ToolEvent::Up { x: 100.0, y: 90.0 });
        assert_eq!((a.session.tools.brush.opacity * 100.0).round(), 53.0, "{tool:?}: 40 points down raise the opacity by 10 %");
        assert_eq!(a.session.tools.brush.hardness, hardness, "{tool:?}: and left the hardness");
        let state = a.session.active().unwrap();
        assert!(std::sync::Arc::ptr_eq(&doc, &state.doc), "{tool:?}: the gesture paints nothing");
        assert_eq!(state.history.past_len(), steps, "{tool:?}: no history step");
    }
}
