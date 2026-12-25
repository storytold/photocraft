//! #30887: with transparent pixels locked Minimum keeps the opacity, and transparent neighbours do not turn edges black.

use photocraft_geom::Rect;
use serde_json::json;

use crate::Session;

/// A layer with locked transparent pixels: an opaque red square, a single opaque green pixel, and a half transparent
/// blue square with an opaque yellow pixel at (45, 15).
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 60, "height": 30})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("picture", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(Rect::new(4, 4, 20, 20), &[1.0, 0.0, 0.0, 1.0]);
        surface.write_pixel(26, 8, &[0.0, 1.0, 0.0, 1.0]);
        surface.fill_rect(Rect::new(35, 5, 55, 25), &[0.0, 0.0, 1.0, 128.0 / 255.0]);
        surface.write_pixel(45, 15, &[1.0, 1.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("layer.setProps", json!({"locks": {"transparency": true}})).unwrap();
    s
}

/// Every pixel of the layer in levels.
fn pixels(s: &Session) -> Vec<[i32; 4]> {
    let st = s.active().unwrap();
    let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    (0..30).flat_map(|y| (0..60).map(move |x| (x, y))).map(|(x, y)| surface.rgba(x, y).map(|v| (v * 255.0).round() as i32)).collect()
}

#[test]
fn the_edges_keep_their_colour_and_the_opacity_stays() {
    // What the yellow pixel and its neighbours become.
    for (id, spread) in [("filter.other.minimum", 0), ("filter.other.maximum", 255)] {
        for preserve in ["squareness", "roundness"] {
            let mut s = session();
            let before = pixels(&s);
            s.execute(id, json!({"radius": 1, "preserve": preserve})).unwrap();
            for (i, (now, old)) in pixels(&s).into_iter().zip(before).enumerate() {
                let (x, y) = (i as i32 % 60, i as i32 / 60);
                let near_yellow = (44..=46).contains(&x) && (14..=16).contains(&y);
                assert_eq!(now[3], old[3], "{id} {preserve}: the opacity at ({x}, {y})");
                let fits = |c: usize| match (near_yellow, preserve) {
                    (false, _) => now[c] == old[c],
                    // The disc of Roundness may cover a neighbour only in part.
                    (true, "roundness") if (x, y) != (45, 15) => (now[c] - old[c]).signum() == (spread - old[c]).signum(),
                    (true, _) => now[c] == spread,
                };
                assert!(old[3] == 0 || (0..3).all(fits), "{id} {preserve}: ({x}, {y}) is {now:?} and was {old:?}");
            }
        }
    }
}
