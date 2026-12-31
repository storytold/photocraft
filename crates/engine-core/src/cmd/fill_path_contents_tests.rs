//! #29204: Fill Path's Contents. Each entry's pixels inside the path are the measured ones, on opaque, half
//! transparent and empty areas alike; pixels outside the path stay.

use photocraft_color::ColorMode;
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

/// Inside the path: on the opaque red, on the blue at 50 % and on the empty half. The last one is outside the path.
const POINTS: [(i32, i32); 4] = [(60, 150), (150, 150), (300, 150), (60, 20)];

/// 400 × 300, transparent: opaque red left of x = 100, blue at 50 % up to 200, empty after. The Work Path is
/// 40,100 to 360,200. Foreground 200,30,30 and Background 30,30,200.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300, "background": "transparent"})).unwrap();
    s.tools.foreground = [200.0, 30.0, 30.0, 255.0].map(|v| v / 255.0);
    s.tools.background = [30.0, 30.0, 200.0, 255.0].map(|v| v / 255.0);
    s.edit("pixels", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let format = surface.format();
        surface.fill_rect(Rect::new(0, 0, 100, 300), &photocraft_raster::from_rgba(&format, [1.0, 0.0, 0.0, 1.0]));
        surface.fill_rect(Rect::new(100, 0, 200, 300), &photocraft_raster::from_rgba(&format, [0.0, 0.0, 1.0, 0.5]));
        Ok(())
    })
    .unwrap();
    let knots = json!([[40, 100], [360, 100], [360, 200], [40, 200]]);
    s.execute("path.set", json!({"name": "work", "path": {"subpaths": [{"closed": true, "knots": knots}]}})).unwrap();
    s
}

fn pixels(s: &Session) -> [[u8; 4]; 4] {
    let st = s.active().unwrap();
    let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    POINTS.map(|(x, y)| surface.rgba(x, y).map(|v| (v * 255.0).round() as u8))
}

fn fill(s: &mut Session, params: Value) {
    s.execute("path.fill", params).unwrap();
}

#[test]
fn each_colour_fills_the_path_and_nothing_else() {
    let cases = [
        (json!({"contents": "foreground"}), [200, 30, 30]),
        (json!({"contents": "background"}), [30, 30, 200]),
        (json!({"contents": "color", "color": "#33cc66"}), [51, 204, 102]),
        (json!({"contents": "black"}), [0, 0, 0]),
        (json!({"contents": "gray"}), [128, 128, 128]),
        (json!({"contents": "white"}), [255, 255, 255]),
        // Capitals do not matter, as in Edit › Fill.
        (json!({"contents": "Black"}), [0, 0, 0]),
        // Without `contents` as before: the colour, the foreground by default.
        (json!({"color": "#33cc66"}), [51, 204, 102]),
        (json!({"contents": null}), [200, 30, 30]),
        // A colour is only for Color….
        (json!({"contents": "black", "color": "#33cc66"}), [0, 0, 0]),
    ];
    for (params, [r, g, b]) in cases {
        let mut s = session();
        fill(&mut s, params.clone());
        let filled = [r, g, b, 255];
        assert_eq!(pixels(&s), [filled, filled, filled, [255, 0, 0, 255]], "{params}");
        assert_eq!(s.active().unwrap().history.entries().last().map(String::as_str), Some("Fill Path"), "{params}");
    }
}

/// The source is the empty opening state, then the state before the fill, given as `state`.
#[test]
fn history_brings_back_the_source_inside_the_path() {
    let mut s = session();
    let before = pixels(&s);
    fill(&mut s, json!({"contents": "history"}));
    assert_eq!(pixels(&s).map(|p| p[3]), [0, 0, 0, 255], "transparent inside the path");

    fill(&mut s, json!({"contents": "white"}));
    let painted = s.active().unwrap().history.entries().iter().position(|name| name == "pixels").unwrap();
    fill(&mut s, json!({"contents": "history", "state": painted + 1}));
    assert_eq!(pixels(&s), before);
}

/// Half the opacity goes half the way, transparency included.
#[test]
fn history_follows_opacity_and_locked_transparency() {
    let mut s = session();
    fill(&mut s, json!({"contents": "history", "opacity": 50}));
    assert_eq!(pixels(&s).map(|p| p[3]), [128, 64, 0, 255]);

    let mut s = session();
    let id = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.setProps", json!({"layer": id.0, "locks": {"transparency": true}})).unwrap();
    fill(&mut s, json!({"contents": "history"}));
    assert_eq!(pixels(&s).map(|p| p[3]), [255, 128, 0, 255], "a locked transparency stays");
}

/// A layer the source state lacks was empty there; the Background was white.
#[test]
fn a_layer_newer_than_the_source_counts_as_empty() {
    let mut s = session();
    s.execute("layer.new.layer", json!({})).unwrap();
    fill(&mut s, json!({"contents": "white"}));
    fill(&mut s, json!({"contents": "history"}));
    assert_eq!(pixels(&s).map(|p| p[3]), [0; 4]);
    s.execute("layer.flattenImage", json!({})).unwrap();
    fill(&mut s, json!({"contents": "black"}));
    fill(&mut s, json!({"contents": "history"}));
    assert_eq!(pixels(&s)[2], [255; 4]);
}

/// A refused fill changes nothing.
#[test]
fn what_the_dialog_greys_or_does_not_list_is_refused() {
    let refused = |s: &mut Session, params: Value, why: &str| {
        let (before, steps) = (pixels(s), s.active().unwrap().history.past_len());
        let error = s.execute("path.fill", params.clone()).unwrap_err().to_string();
        assert!(error.contains(why), "{params}: {error}");
        assert_eq!((pixels(s), s.active().unwrap().history.past_len()), (before, steps), "{params}");
    };
    let mut s = session();
    // Pattern (#29287) and Content-Aware (#29213) are contents now; their own tests cover what they refuse.
    for contents in [json!("blue"), json!("")] {
        refused(&mut s, json!({"contents": contents}), "unknown contents");
    }
    refused(&mut s, json!({"contents": 3}), "`contents` must be a string");
    refused(&mut s, json!({"contents": "history", "state": 99}), "");

    s.execute("image.mode.bits16", json!({})).unwrap();
    refused(&mut s, json!({"contents": "history"}), "colour mode and bit depth");
    s.execute("image.mode.bits8", json!({})).unwrap();
    fill(&mut s, json!({"contents": "history"}));

    s.edit("grayscale", |doc, _| {
        doc.mode = ColorMode::Grayscale;
        Ok(())
    })
    .unwrap();
    refused(&mut s, json!({"contents": "history", "mode": "hue"}), "Hue is not available");

    s.edit("bitmap", |doc, _| {
        doc.mode = ColorMode::Bitmap;
        Ok(())
    })
    .unwrap();
    refused(&mut s, json!({"contents": "gray"}), "50% Gray is not available");
    refused(&mut s, json!({"contents": "history"}), "History is not available");
}
