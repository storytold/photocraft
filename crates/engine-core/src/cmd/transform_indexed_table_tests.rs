//! #27070: Free Transform and Warp of a selection in an Indexed Color document leave only colours of its table.

use super::*;

/// A 100 x 80 Indexed Color Background, black on its left half and white on its right, with x 25..75, y 20..60 selected.
/// The table also has a grey, the first colour a black and white blend would take if it were mapped back.
fn session(feather: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 80, "background": "white"})).unwrap();
    s.edit("paint", |doc, _| {
        let surf = doc.background_mut().unwrap().surface_mut().unwrap();
        for (rect, v) in [(Rect::new(0, 0, 50, 80), 0.0), (Rect::new(0, 0, 4, 4), 128.0 / 255.0)] {
            let px = photocraft_raster::from_rgba(&surf.format(), [v, v, v, 1.0]);
            surf.fill_rect(rect, &px);
        }
        Ok(())
    })
    .unwrap();
    s.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": false})).unwrap();
    assert_eq!(s.active().unwrap().doc.color_table.as_ref().unwrap().colors.len(), 3);
    s.execute("select.rect", json!({"x": 25, "y": 20, "width": 50, "height": 40})).unwrap();
    if feather > 0 {
        s.execute("select.modify.feather", json!({"radius": feather})).unwrap();
    }
    s.tools.background = [1.0; 4];
    s
}

fn pixels(s: &Session) -> Vec<[u8; 4]> {
    let surf = s.active().unwrap().doc.layers[0].surface().unwrap();
    let fmt = surf.format();
    surf.read_region(Rect::new(0, 0, 100, 80))
        .chunks_exact(fmt.channels())
        .map(|p| photocraft_raster::to_rgba(&fmt, p).map(|v| (v * 255.0).round() as u8))
        .collect()
}

/// Every pixel is black or white, but for the 16 grey ones in the corner, which no edit here reaches.
fn assert_no_blends(s: &Session, what: &str) {
    let px = pixels(s);
    let other = px.iter().filter(|p| !matches!(p, [0, 0, 0, 255] | [255, 255, 255, 255])).count();
    assert_eq!(other, 16, "{what}: pixels neither black nor white");
}

fn edits() -> Vec<(&'static str, &'static str, Value)> {
    let warp = {
        let rect = [25.0, 20.0, 75.0, 60.0];
        let mut mesh = photocraft_geom::warp::BezierMesh::identity(rect, 1, 1);
        mesh.points[0] = [30.0, 28.0];
        mesh.points[5] = [50.0, 38.0];
        json!({"rect": rect, "warp": photocraft_geom::warp::Warp::custom(mesh, rect)})
    };
    vec![
        ("scale", "edit.transform", json!({"scaleX": 130, "scaleY": 70})),
        ("rotate", "edit.transform", json!({"rotate": 10})),
        ("distort", "edit.transform", json!({"rect": [25, 20, 75, 60], "quad": [[30, 22], [72, 15], [80, 62], [21, 55]]})),
        ("warp", "edit.transform.warp", warp),
    ]
}

#[test]
fn smooth_transforms_of_a_selection_keep_to_the_table() {
    for feather in [0, 4] {
        for (name, cmd, p) in edits() {
            for interp in ["bicubic", "bilinear"] {
                let what = format!("{name} {interp} feather {feather}");
                let mut s = session(feather);
                let before = pixels(&s);
                let mut p = p.clone();
                p["interpolation"] = json!(interp);
                s.execute(cmd, p).unwrap();
                let after = pixels(&s);
                assert_ne!(after, before, "{what}: nothing moved");
                // The area left behind is white, so this black is the moved part.
                assert_eq!(after[40 * 100 + 40], [0, 0, 0, 255], "{what}: the moved black part");
                assert_no_blends(&s, &what);
                assert!(s.active().unwrap().doc.background().is_some(), "{what}: no Background left");
            }
        }
    }
}

#[test]
fn transform_again_keeps_to_the_table() {
    let mut s = session(0);
    s.execute("edit.transform", edits().remove(2).2).unwrap();
    let once = pixels(&s);
    s.execute("edit.transform.again", json!({})).unwrap();
    assert_ne!(pixels(&s), once);
    assert_no_blends(&s, "again");
}

/// Measured: a feathered selection moves the pixels it covers at least half, as the same selection without feather.
#[test]
fn a_feathered_selection_moves_whole_pixels() {
    let shift = json!({"matrix": [1, 0, 0, 1, 20, 0]});
    let (mut soft, mut hard) = (session(4), session(0));
    soft.execute("edit.transform", shift.clone()).unwrap();
    hard.execute("edit.transform", shift).unwrap();
    let row = |s: &Session| pixels(s)[40 * 100..41 * 100].to_vec();
    assert_eq!(row(&soft), row(&hard));
}

/// A selection that is selected outside its tiles (a default of 1, with a hole) stays so, and so does a hole's edge.
#[test]
fn a_selection_selected_outside_its_tiles_keeps_its_coverage() {
    let s = session(0);
    let doc = &s.active().unwrap().doc;
    let mut sel = Surface::with_default(PixelFormat::GRAY8, &[1.0]);
    sel.fill_rect(Rect::new(40, 30, 60, 50), &[0.0]);
    sel.fill_rect(Rect::new(10, 10, 12, 12), &[0.3]);
    let hard = lifting_selection(doc, Some(sel)).unwrap().unwrap();
    assert_eq!(hard.default_pixel(), vec![1.0]);
    assert_eq!(hard.read_region(Rect::new(0, 0, 100, 80)).iter().filter(|v| **v == 0.0).count(), 20 * 20 + 2 * 2);
    assert!(hard.read_region(Rect::new(0, 0, 100, 80)).iter().all(|v| *v == 0.0 || *v == 1.0));
    // A default below half is unselected outside the tiles.
    let mut sel = Surface::with_default(PixelFormat::GRAY8, &[0.3]);
    sel.fill_rect(Rect::new(40, 30, 60, 50), &[1.0]);
    let hard = lifting_selection(doc, Some(sel)).unwrap().unwrap();
    assert_eq!(hard.default_pixel(), vec![0.0]);
    assert_eq!(hard.read_region(Rect::new(0, 0, 100, 80)).iter().filter(|v| **v == 1.0).count(), 20 * 20);
}

#[test]
fn the_area_left_behind_takes_the_nearest_table_colour() {
    for (cmd, p) in [("edit.transform", json!({"rotate": 45})), ("edit.transform.warp", edits().remove(3).2)] {
        let mut s = session(0);
        s.tools.background = [0.6, 0.55, 0.47, 1.0];
        s.execute(cmd, p).unwrap();
        assert_eq!(pixels(&s)[20 * 100 + 25], [128, 128, 128, 255], "{cmd}");
    }
}

/// The alpha channels of an Indexed Color document hold any grey, so they are still smoothed.
#[test]
fn an_alpha_channel_and_an_rgb_document_stay_smooth() {
    let mut s = session(0);
    s.execute("image.mode.rgb", json!({})).unwrap();
    s.execute("edit.transform", json!({"rotate": 10, "interpolation": "bicubic"})).unwrap();
    let greys = pixels(&s).iter().filter(|p| !matches!(p[0], 0 | 255)).count();
    assert!(greys > 16, "RGB blends: {greys}");

    let mut s = session(0);
    s.edit("channel", |doc, _| {
        let mut m = Surface::new(PixelFormat::new(ColorMode::Grayscale, SampleType::U8, false));
        m.fill_rect(Rect::new(40, 30, 60, 50), &[1.0]);
        doc.channels.push(photocraft_doc::AlphaChannel::new("Alpha 1", m));
        Ok(())
    })
    .unwrap();
    s.execute("edit.transform", json!({"rotate": 10, "interpolation": "bicubic", "target": {"channel": 0}})).unwrap();
    let m = &s.active().unwrap().doc.channels[0].surface;
    let soft = m.read_region(Rect::new(0, 0, 100, 80)).iter().filter(|v| **v > 0.0 && **v < 1.0).count();
    assert!(soft > 0, "the channel lost its smooth edges");
}
