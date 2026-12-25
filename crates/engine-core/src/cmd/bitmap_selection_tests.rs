//! Image > Mode > Bitmap converts the whole image and ends with no selection (#29000).

use super::*;

/// A grayscale document with a black band outside the selected square.
fn session(select: bool) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 30, "mode": "grayscale", "depth": 8, "background": "white"})).unwrap();
    s.edit("Fixture", |doc, _| {
        let background = doc.background_mut().unwrap().surface_mut().unwrap();
        let black = photocraft_raster::from_rgba(&background.format(), [0.0, 0.0, 0.0, 1.0]);
        background.fill_rect(Rect::new(0, 20, 40, 30), &black);
        Ok(())
    })
    .unwrap();
    if select {
        s.execute("select.rect", json!({"x": 5, "y": 5, "width": 10, "height": 10})).unwrap();
    }
    s
}

fn selection_bounds(s: &Session) -> Option<Rect> {
    s.active().unwrap().doc.selection.as_ref().map(|m| m.content_bounds())
}

fn pixels(s: &Session) -> Vec<f32> {
    let d = &s.active().unwrap().doc;
    d.layers[0].surface().unwrap().read_region(d.bounds())
}

#[test]
fn bitmap_converts_everything_and_drops_the_selection_in_one_step() {
    for scale in [1.0_f32, 2.0] {
        let mut s = session(true);
        let before = selection_bounds(&s);
        assert!(before.is_some());
        let past = s.active().unwrap().history.past_len();
        let resolution = s.active().unwrap().doc.resolution_dpi * scale;
        let params = json!({"method": "threshold", "resolution": resolution});

        s.execute("image.mode.bitmap", params.clone()).unwrap();
        assert_eq!(selection_bounds(&s), None, "scale {scale}");
        assert_eq!(s.active().unwrap().history.past_len(), past + 1, "scale {scale}");
        let mut unselected = session(false);
        unselected.execute("image.mode.bitmap", params).unwrap();
        assert_eq!(pixels(&s), pixels(&unselected), "scale {scale}");

        assert!(s.undo());
        assert_eq!(selection_bounds(&s), before, "scale {scale}: undo");
    }
}
