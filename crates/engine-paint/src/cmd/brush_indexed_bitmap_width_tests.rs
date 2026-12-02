use super::*;
use serde_json::json;

fn session(mode: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 80, "background": "white"})).unwrap();
    if mode == "indexed" {
        s.execute("select.rect", json!({"x": 0, "y": 0, "width": 10, "height": 10, "antiAlias": false})).unwrap();
        s.execute("edit.fill", json!({"color": "#000000"})).unwrap();
        s.execute("image.mode.indexedColor", json!({"palette": "exact", "dither": "none", "transparency": false})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
    } else {
        s.execute("image.mode.grayscale", json!({})).unwrap();
        s.execute("image.mode.bitmap", json!({"method": "threshold"})).unwrap();
    }
    s
}

fn painted_width(s: &Session, y: i32) -> usize {
    let surface = s.active().unwrap().doc.layer(s.active().unwrap().active_layer.unwrap()).unwrap().surface().unwrap();
    (0..100).filter(|&x| surface.rgba(x, y)[0] < 0.5).count()
}

#[test]
fn indexed_and_bitmap_brush_dabs_match_the_requested_diameter() {
    for mode in ["indexed", "bitmap"] {
        for size in [21, 61] {
            for hardness in [0.0, 1.0] {
                let mut s = session(mode);
                s.execute(
                    "paint.stroke",
                    json!({"points": [[50, 40]], "size": size, "color": "#000000", "opacity": 1.0, "brush": {"hardness": hardness}, "seed": 19259}),
                )
                .unwrap();
                assert_eq!(painted_width(&s, 40), size as usize, "{mode}, size {size}, hardness {hardness}");
            }
        }
    }
}
