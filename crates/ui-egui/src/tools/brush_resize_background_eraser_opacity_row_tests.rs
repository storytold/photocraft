//! #18053: the Background Eraser's Ctrl+Alt+drag (Alt+right-drag) readout has a third row,
//! "Opacity : 50 %", after Diameter and Hardness, as the reference application does. The tool has
//! no opacity: the row reads its Tolerance, at every value, and the drag never changes it. The
//! gesture still changes only the diameter and the hardness, erases nothing and adds no history
//! state.

use serde_json::json;

use super::*;

use crate::canvas::{ToolEvent, testing};

/// A 200 x 100 white document at 100 % zoom with the Background Eraser active and a 40 px, 50 % hard, 100 % opaque
/// brush. The window is made a Mac's: off macOS the host reports Ctrl as the command key, and the
/// Ctrl+Alt chord needs Ctrl its own key.
fn app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.run("file.new", json!({"width": 200, "height": 100, "background": "white"})).unwrap();
    app.run("tools.setBrush", json!({"brush": {"size": 40, "hardness": 0.5, "opacity": 1.0}})).unwrap();
    app.ui.tool = Tool::BackgroundEraser;
    app.sync_views();
    testing::on_a_mac(&app);
    app
}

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

fn values(rows: &[(String, String)]) -> Vec<&str> {
    rows.iter().map(|(_, value)| value.as_str()).collect()
}

/// Three rows in the order Diameter, Hardness, Opacity; the Opacity row reads the Tolerance, 0 and 100 % included, and
/// stays on it through the drag, which changes only the diameter and the hardness, erases nothing and adds no history
/// state. With "Vary Round Brush Hardness on HUD" off the second row is already Opacity, and no third one repeats it.
#[test]
fn the_background_eraser_readout_has_a_third_row_with_the_tolerance() {
    let mut a = app();
    let history = a.session.active().unwrap().history.entries().len();
    for (tolerance, shown) in [(0.0, "0%"), (100.0, "100%"), (37.0, "37%")] {
        a.ui.tool_options.bg_tolerance = tolerance;
        let got = readout(&mut a, ToolEvent::Down { x: 100.0, y: 50.0, pressure: 1.0 });
        assert_eq!(values(&got), ["40 px", "50%", shown], "Tolerance {tolerance} %: the row reads it");
        assert_eq!(got.iter().map(|(label, _)| label.as_str()).collect::<Vec<_>>(), ["Diameter:", "Hardness:", "Opacity:"]);
        readout(&mut a, ToolEvent::Up { x: 100.0, y: 50.0 });
    }

    readout(&mut a, ToolEvent::Down { x: 100.0, y: 50.0, pressure: 1.0 });
    let right = readout(&mut a, ToolEvent::Move { x: 130.0, y: 50.0, pressure: 1.0 });
    assert_eq!(values(&right), ["100 px", "50%", "37%"], "rightward: a wider tip, the same rows");
    // 400 screen points take the hardness from 0 % to 100 %, so 20 points down add 5 %.
    let down = readout(&mut a, ToolEvent::Move { x: 130.0, y: 70.0, pressure: 1.0 });
    assert_eq!(values(&down), ["100 px", "55%", "37%"], "downward: the opacity row unchanged");
    readout(&mut a, ToolEvent::Up { x: 130.0, y: 70.0 });
    assert_eq!(a.session.tools.brush.opacity, 1.0, "the brush's own opacity did not change");
    let st = a.session.active().unwrap();
    assert_eq!(st.history.entries().len(), history, "no history state");
    let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    assert_eq!(surface.pixel(100, 50)[3], 1.0, "the canvas was not erased");

    a.run("prefs.set", json!({"path": "tools.varyRoundBrushHardnessOnHud", "value": false})).unwrap();
    let got = readout(&mut a, ToolEvent::Down { x: 100.0, y: 50.0, pressure: 1.0 });
    assert_eq!(values(&got), ["100 px", "100%"], "the level row is Opacity, and there is no second one");
    readout(&mut a, ToolEvent::Up { x: 100.0, y: 50.0 });
}
