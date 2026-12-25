//! Closing one of two rows below the documents gives its height to the documents, not to the other row (#28303).

use super::*;
use egui::vec2;
use egui_kittest::Harness;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

fn invoke(h: &mut AppHarness, id: &str, params: Value) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, id, params).expect("the command runs");
    h.run_steps(6);
}

/// The rects of Paths and Channels as drawn, and the bottom of the documents.
fn drawn(h: &AppHarness) -> ([Option<egui::Rect>; 2], f32) {
    (["paths", "channels"].map(|panel| probe::group_rect(h, panel)), h.state().last_canvas_rect.bottom())
}

#[test]
fn closing_a_bottom_row_gives_its_height_to_the_documents() {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 400, "height": 300})).expect("open a test document");
        app
    });
    h.run_steps(8);
    invoke(&mut h, "window.panel.move", json!({"panel": "channels", "anchor": CANVAS, "placement": DockPlacement::<String>::Edge(DockSide::Bottom)}));
    // Paths splits the room of Channels, so the two rows nest apart from the documents.
    invoke(&mut h, "window.panel.move", json!({"panel": "paths", "anchor": "channels", "zone": "top"}));
    let ([Some(paths), Some(channels)], documents) = drawn(&h) else { panic!("both rows are drawn") };
    assert!(paths.bottom() <= channels.top(), "Paths is the upper row");

    invoke(&mut h, "window.panel.close", json!({"panel": "paths"}));
    let ([None, Some(left)], taller) = drawn(&h) else { panic!("only Channels is left") };
    assert!((left.height() - channels.height()).abs() < 1.0 && (left.bottom() - channels.bottom()).abs() < 1.0, "{channels:?} to {left:?}");
    assert!(taller > documents + paths.height() - 1.0, "the documents take the room: {documents} to {taller}");

    invoke(&mut h, "window.panel.paths", json!({"show": true}));
    let ([Some(back), Some(kept)], shorter) = drawn(&h) else { panic!("both rows are back") };
    for (was, is) in [(paths, back), (channels, kept)] {
        assert!((was.top() - is.top()).abs() < 1.0 && (was.height() - is.height()).abs() < 1.0, "{was:?} to {is:?}");
    }
    assert!((shorter - documents).abs() < 1.0);
}
