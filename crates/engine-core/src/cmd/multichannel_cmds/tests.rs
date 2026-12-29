use super::*;
use photocraft_color::SampleType;

fn session(mode: &str, depth: u64) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 12, "height": 8, "depth": depth, "mode": mode})).unwrap();
    s.edit("setup", |doc, active| {
        let b = doc.bounds();
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let ch = surf.channels();
        let mut data = Vec::new();
        for y in b.y0..b.y1 {
            for x in b.x0..b.x1 {
                for c in 0..ch - 1 {
                    data.push(((x * 3 + y * 5 + c as i32 * 7) % 16) as f32 / 15.0);
                }
                data.push(1.0);
            }
        }
        surf.write_region(b, &data);
        Ok(())
    })
    .unwrap();
    s
}

fn doc(s: &Session) -> &Document {
    &s.active().unwrap().doc
}

fn pixels(s: &Session) -> Vec<f32> {
    let d = doc(s);
    d.layers[0].surface().unwrap().read_region(d.bounds())
}

fn tol(depth: u64) -> f32 {
    if depth == 8 { 0.5 / 255.0 + 1e-6 } else { 1e-4 }
}

#[test]
fn rgb_becomes_cmy_inks_and_back_exactly() {
    for depth in [8, 16, 32] {
        let mut s = session("rgb", depth);
        let before = pixels(&s);
        assert!(s.is_enabled("image.mode.multichannel"));
        let r = s.execute("image.mode.multichannel", json!({})).unwrap();
        assert_eq!(r["channels"], json!(["Cyan", "Magenta", "Yellow"]));
        let d = doc(&s);
        assert_eq!(d.mode, ColorMode::Multichannel);
        assert_eq!(d.layers.len(), 1);
        assert!(d.background().is_some());
        assert_eq!(ink_names(d), ["Cyan", "Magenta", "Yellow"]);
        // Cyan ink = the red data read as ink.
        let cyan = d.channels[0].surface.pixel(4, 3)[0];
        let red = before[(3 * 12 + 4) * 4];
        assert!((cyan - (1.0 - red)).abs() <= tol(depth), "{depth}: {cyan} vs {red}");
        assert!(!s.is_enabled("image.mode.multichannel"), "already multichannel");
        // The display prints the inks: a white RGB pixel shows paper.
        let shown = photocraft_compose::flatten(doc(&s));
        assert!(shown.px.iter().all(|p| p[3] == 1.0));
        let r = s.execute("image.mode.rgb", json!({})).unwrap();
        assert_eq!(r["converted"], "channels");
        assert_eq!(doc(&s).mode, ColorMode::Rgb);
        assert!(doc(&s).channels.is_empty());
        let after = pixels(&s);
        assert_eq!(after.len(), before.len());
        for (a, b) in after.iter().zip(&before) {
            assert!((a - b).abs() <= 2.0 * tol(depth), "{depth}: {a} vs {b}");
        }
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(doc(&s).mode, ColorMode::Multichannel);
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(doc(&s).mode, ColorMode::Rgb);
        assert_eq!(pixels(&s), before);
    }
}

#[test]
fn cmyk_lab_and_gray_channel_sets() {
    for (mode, back, names) in [
        ("cmyk", "image.mode.cmyk", vec!["Cyan", "Magenta", "Yellow", "Black"]),
        ("lab", "image.mode.lab", vec!["Alpha 1", "Alpha 2", "Alpha 3"]),
        ("grayscale", "image.mode.grayscale", vec!["Black"]),
    ] {
        for depth in [8, 16] {
            let mut s = session(mode, depth);
            let before = pixels(&s);
            let r = s.execute("image.mode.multichannel", json!({})).unwrap();
            assert_eq!(r["channels"], json!(names), "{mode}");
            assert_eq!(doc(&s).depth, if depth == 8 { SampleType::U8 } else { SampleType::U16 });
            s.execute(back, json!({})).unwrap();
            for (a, b) in pixels(&s).iter().zip(&before) {
                assert!((a - b).abs() <= 2.0 * tol(depth), "{mode}/{depth}: {a} vs {b}");
            }
        }
    }
}

#[test]
fn mismatched_channel_count_converts_the_printed_look() {
    let mut s = session("rgb", 8);
    s.execute("image.mode.multichannel", json!({})).unwrap();
    // A fourth ink: four inks can't be RGB channels. Fewer than three greys RGB Color (#30417).
    s.edit("add", |doc, _| {
        let extra = doc.channels[0].clone();
        doc.channels.push(extra);
        Ok(())
    })
    .unwrap();
    let shown = photocraft_compose::flatten(doc(&s));
    let r = s.execute("image.mode.rgb", json!({})).unwrap();
    assert_eq!(r["converted"], "appearance");
    let px = doc(&s).layers[0].surface().unwrap().pixel(5, 2);
    let want = shown.get(5, 2);
    for c in 0..3 {
        assert!((px[c] - want[c]).abs() < 1.0 / 255.0 + 1e-4);
    }
}

#[test]
fn flatten_converts_the_printed_look_where_the_inks_would_be_reused() {
    for (mode, command) in [("cmyk", "image.mode.cmyk"), ("lab", "image.mode.lab")] {
        let mut s = session(mode, 8);
        s.execute("image.mode.multichannel", json!({})).unwrap();
        // A coloured placed layer over part of the inks, with no stored pixels once `shown` was rendered with them.
        let mut square = Layer::raster("Square", doc(&s).pixel_format());
        square.surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(2, 1, 8, 6), &[0.8, 0.3, 0.1, 1.0]);
        let rgb = Document::new("Source", doc(&s).size, ColorMode::Rgb, SampleType::U8);
        let mut placed = crate::smart_cmds::layers_to_smart(&rgb, "Placed", vec![square]).unwrap();
        let id = placed.id;
        s.edit("place", |doc, _| {
            doc.layers.push(placed.clone());
            Ok(())
        })
        .unwrap();
        let shown = photocraft_compose::flatten(doc(&s));
        let LayerContent::Smart(smart) = &mut placed.content else { panic!("a placed layer") };
        smart.cache = None;
        s.edit("drop cache", |doc, _| {
            *doc.layer_mut(id).unwrap() = placed;
            Ok(())
        })
        .unwrap();
        let before = s.active().unwrap().history.past_len();
        // The inks fit the target, so the plain command reuses them as the channels.
        let plain = s.execute(command, json!({"flatten": false})).unwrap();
        assert_eq!(plain["converted"], "channels", "{command}");
        s.execute("edit.undo", json!({})).unwrap();
        // Flatten renders the document, layers and inks, into the new Background instead.
        let r = s.execute(command, json!({"flatten": true})).unwrap();
        assert_eq!(r["converted"], "appearance", "{command}");
        assert_eq!(doc(&s).layers.len(), 1);
        assert!(doc(&s).background().is_some());
        let d = doc(&s);
        let fmt = d.pixel_format();
        for (x, y) in [(4, 3), (10, 7)] {
            let p = shown.get(x, y);
            let want = photocraft_raster::from_rgba(&fmt, [p[0], p[1], p[2], 1.0]);
            let got = d.layers[0].surface().unwrap().pixel(x, y);
            for c in 0..fmt.mode.color_channels() {
                assert!((got[c] - want[c]).abs() <= 2.0 * tol(8), "{command} at {x},{y}: {got:?} vs {want:?}");
            }
        }
        assert_eq!(s.active().unwrap().history.past_len(), before + 1, "{command}");
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(doc(&s).mode, ColorMode::Multichannel, "{command}");
    }
}

#[test]
fn duotone_inks_become_channels() {
    let mut s = session("grayscale", 8);
    s.execute("image.mode.duotone", json!({"type": "duotone"})).unwrap();
    let inks = doc(&s).duotone.as_ref().unwrap().inks.len();
    let r = s.execute("image.mode.multichannel", json!({})).unwrap();
    assert_eq!(r["channels"].as_array().unwrap().len(), inks);
}

#[test]
fn psd_round_trip_keeps_names_inks_and_values() {
    for depth in [8, 16] {
        let mut s = session("cmyk", depth);
        s.execute("image.mode.multichannel", json!({})).unwrap();
        let d = doc(&s).clone();
        let out = photocraft_io::export(&d, "x.psd", &photocraft_io::ExportOptions::default()).unwrap();
        let file = photocraft_io::document_to_psd(&d).unwrap();
        assert_eq!(file.header.color_mode.as_u16(), 7);
        assert_eq!(file.header.channels, 4);
        // Photoshop stores ink as dark: a solid-ink sample is 0.
        let back = photocraft_io::import("x.psd", &out.bytes).unwrap().document;
        assert_eq!(back.mode, ColorMode::Multichannel);
        assert_eq!(back.depth, d.depth);
        assert!(back.layers.is_empty());
        assert_eq!(ink_names(&back), ink_names(&d));
        for (a, b) in back.channels.iter().zip(&d.channels) {
            assert_eq!(a.spot.map(|(c, _)| c.to_rgba8()), b.spot.map(|(c, _)| c.to_rgba8()));
            let (va, vb) = (a.surface.read_region(d.bounds()), b.surface.read_region(d.bounds()));
            for (x, y) in va.iter().zip(&vb) {
                assert!((x - y).abs() <= tol(depth), "{depth}");
            }
        }
    }
}

#[test]
fn pcraft_round_trip() {
    let mut s = session("rgb", 16);
    s.execute("image.mode.multichannel", json!({})).unwrap();
    let d = doc(&s).clone();
    let bytes = photocraft_format::save_to_bytes(&d, &Default::default()).unwrap();
    let back = photocraft_format::load_from_bytes(&bytes).unwrap();
    assert_eq!(back.mode, ColorMode::Multichannel);
    assert_eq!(back.channels, d.channels);
    assert_eq!(photocraft_compose::flatten(&back), photocraft_compose::flatten(&d));
}
