use super::{CMD, Rect, Session};
use serde_json::json;

fn fill(s: &mut Session, command: &str, opacity: u32) {
    let params = if command == CMD {
        json!({"contents": "foreground", "mode": "normal", "opacity": opacity})
    } else {
        json!({"x": 3, "y": 3, "mode": "normal", "opacity": opacity})
    };
    s.execute(command, params).unwrap();
}

fn fixture(depth: u32, opaque: bool) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 8, "height": 8, "mode": "rgb", "depth": depth, "background": "transparent"})).unwrap();
    s.tools.foreground = [0.0, 1.0, 0.0, 1.0];
    if opaque {
        s.edit("red square", |doc, _| {
            doc.layers[0].surface_mut().unwrap().fill_rect(Rect::new(2, 2, 6, 6), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
    }
    s
}

fn assert_pixel(s: &Session, depth: u32, command: &str, expected: [f32; 4]) {
    let doc = &s.active().unwrap().doc;
    let pixel = doc.layers[0].surface().unwrap().rgba(3, 3);
    let tolerance = 1.0 / if depth == 8 { 255.0 } else { 65535.0 };
    assert!(
        pixel.into_iter().zip(expected).all(|(actual, want)| (actual - want).abs() <= tolerance),
        "{command}, {depth}-bit: {pixel:?}, expected {expected:?}"
    );
}

#[test]
fn paint_bucket_and_fill_apply_normal_opacity_to_the_source_color() {
    for depth in [8, 16] {
        for command in ["paint.bucket", CMD] {
            let mut s = fixture(depth, true);
            fill(&mut s, command, 50);
            assert_pixel(&s, depth, command, [0.5, 0.5, 0.0, 1.0]);
            fill(&mut s, command, 50);
            assert_pixel(&s, depth, command, [0.25, 0.75, 0.0, 1.0]);
            fill(&mut s, command, 100);
            assert_pixel(&s, depth, command, [0.0, 1.0, 0.0, 1.0]);

            let mut transparent = fixture(depth, false);
            fill(&mut transparent, command, 50);
            assert_pixel(&transparent, depth, command, [0.0, 1.0, 0.0, 0.5]);
        }
    }
}
