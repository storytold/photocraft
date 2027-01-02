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
    // Drop the Yellow plate: two inks can't be RGB channels.
    s.edit("drop", |doc, _| {
        doc.channels.truncate(2);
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

/// A document with a saved mask and a painted spot channel. The first of them is the target: at 8 bits it is shown alone, at
/// 16 bits with all colours (as New Spot Channel leaves it), and at 32 bits with one colour.
fn session_with_mask_and_spot(mode: &str, depth: u64) -> Session {
    let mut s = session(mode, depth);
    s.execute("channel.new", json!({"name":"Saved mask", "fill":"white"})).unwrap();
    s.execute("select.rect", json!({"x":0, "y":0, "width":4, "height":4})).unwrap();
    if depth == 32 {
        // New Spot Channel is unavailable at this depth. Supply an existing spot plate.
        s.edit("setup", |doc, _| {
            let mut surface = Surface::new(PixelFormat::new(ColorMode::Grayscale, doc.depth, false));
            surface.fill_rect(photocraft_geom::Rect::new(0, 0, 4, 4), &[1.0]);
            let mut plate = AlphaChannel::new("Separate ink".to_string(), surface);
            plate.spot = Some((Color::rgb(0.13, 0.27, 0.4), 0.62));
            doc.channels.push(plate);
            Ok(())
        })
        .unwrap();
    } else {
        s.execute("channel.newSpot", json!({"name":"Separate ink", "color":"#224466", "solidity":62})).unwrap();
    }
    // New Spot Channel drops the selection that becomes the channel (#32125).
    if doc(&s).selection.is_some() {
        s.execute("select.deselect", json!({})).unwrap();
    }
    if depth == 8 {
        s.execute("channel.target", json!({"channel":0})).unwrap();
    }
    s.execute("channel.setVisible", json!({"channel":1, "visible":false})).unwrap();
    if depth == 32 {
        s.execute("channel.setVisible", json!({"channel":{"color":2}, "visible":true})).unwrap();
    }
    s
}

#[test]
fn deleting_one_process_channel_keeps_other_planes_and_is_one_edit() {
    let cases = [
        ("rgb", 8, &["Cyan", "Yellow"][..]),
        ("rgb", 16, &["Cyan", "Yellow"]),
        ("rgb", 32, &["Cyan", "Yellow"]),
        ("cmyk", 8, &["Cyan", "Yellow", "Black"]),
        ("cmyk", 16, &["Cyan", "Yellow", "Black"]),
        ("lab", 8, &["Alpha 1", "Alpha 3"]),
        ("lab", 16, &["Alpha 1", "Alpha 3"]),
    ];
    for (mode, depth, names) in cases {
        let mut s = session_with_mask_and_spot(mode, depth);
        let solo = depth == 8;
        let before = doc(&s).clone();
        let spot = before.channels.iter().find(|channel| channel.spot.is_some()).unwrap();
        assert_eq!(spot.surface.sample_channel(1, 1, 0), 1.0, "the preserved spot has a painted plate");
        let before_pixels = pixels(&s);
        let active = s.active().unwrap().active_layer;
        let history = s.active().unwrap().history.past_len();
        let before_view = s.active().unwrap().channel_view.clone();

        assert_eq!(s.execute("channel.delete", json!({"channel":{"color":1}})).unwrap(), Value::Null);
        let after = doc(&s);
        assert_eq!(after.mode, ColorMode::Multichannel);
        assert_eq!(after.depth, before.depth);
        assert_eq!(after.layers.len(), 1);
        assert!(after.background().unwrap().surface().unwrap().tiles().next().is_none());
        assert_eq!(after.channels.iter().take(names.len()).map(|ink| ink.name.as_str()).collect::<Vec<_>>(), names);
        assert!(after.channels[..names.len()].iter().all(|ink| ink.spot.is_some()));
        assert_eq!(&after.channels[names.len()..], &before.channels);
        assert_retained_ink_samples(&before, after, &before_pixels, tol(depth));
        assert_eq!(s.active().unwrap().channel_view.target, ChannelTarget::Alpha(names.len()));
        assert_eq!(s.active().unwrap().channel_view.alpha_visible, [vec![!solo; names.len()], before_view.alpha_visible.clone()].concat());
        let color_hidden = if solo { vec![true; 3] } else { Vec::new() };
        assert_eq!(s.active().unwrap().channel_view.color_hidden, color_hidden, "keep solo alpha and discard partial native choices");
        assert_eq!(s.active().unwrap().history.past_len(), history + 1);
        if mode == "rgb" && depth == 16 {
            let bytes = photocraft_format::save_to_bytes(after, &Default::default()).unwrap();
            let reopened = photocraft_format::load_from_bytes(&bytes).unwrap();
            assert_eq!(reopened.mode, ColorMode::Multichannel);
            assert_eq!(reopened.channels, after.channels);
        }

        let after_view = s.active().unwrap().channel_view.clone();
        assert!(s.undo());
        // Undo starts a new record of eyes hidden by hand.
        let mut restored = before_view;
        restored.alpha_hidden_by_user.clear();
        assert_eq!(s.active().unwrap().channel_view, restored);
        assert_eq!(doc(&s).mode, before.mode);
        assert_eq!(doc(&s).layers.iter().map(|layer| layer.id).collect::<Vec<_>>(), before.layers.iter().map(|layer| layer.id).collect::<Vec<_>>());
        assert_eq!(s.active().unwrap().active_layer, active);
        assert_eq!(pixels(&s), before_pixels);
        assert_eq!(doc(&s).channels, before.channels);
        assert_eq!(s.active().unwrap().history.past_len(), history);
        assert!(s.redo());
        assert_eq!(s.active().unwrap().channel_view, after_view);
    }
}

fn assert_retained_ink_samples(before: &Document, after: &Document, before_pixels: &[f32], tolerance: f32) {
    let retained = (0..before.mode.color_channels()).filter(|&component| component != 1);
    let stride = before.pixel_format().channels();
    for (ink, component) in after.channels.iter().zip(retained) {
        let samples = ink.surface.read_region(after.bounds());
        assert_eq!(samples.len(), before_pixels.len() / stride);
        for (&actual, px) in samples.iter().zip(before_pixels.chunks_exact(stride)) {
            let expected = if before.mode == ColorMode::Cmyk { px[component] } else { 1.0 - px[component] };
            assert!((actual - expected).abs() <= tolerance, "{:?}/{:?}, component {component}: {actual} vs {expected}", before.mode, before.depth);
        }
    }
}

#[test]
fn deleting_a_process_channel_requires_an_explicit_in_range_index() {
    let mut s = session("rgb", 8);
    let before = s.active().unwrap().doc.clone();
    let history = s.active().unwrap().history.past_len();
    for channel in [json!(0), json!("composite"), json!("red"), json!({"color":3}), json!({"color":-1}), json!({"color":u64::MAX})] {
        assert!(s.execute("channel.delete", json!({"channel":channel})).is_err(), "{channel}");
        assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &before));
        assert_eq!(s.active().unwrap().history.past_len(), history);
    }
    assert!(s.is_enabled("channel.delete"), "the RGB document needs no saved alpha channels");
    s.execute("channel.target", json!({"channel":{"color":0}})).unwrap();
    assert_eq!(s.active().unwrap().channel_view.target, ChannelTarget::Color(0));
    s.execute("channel.delete", json!({"channel":{"color":0}})).unwrap();
    assert_eq!(ink_names(doc(&s)), ["Magenta", "Yellow"]);
    assert_eq!(s.active().unwrap().channel_view.target, ChannelTarget::Alpha(0));
    assert!(s.active().unwrap().channel_view.all_inks, "the deleted target becomes the Multichannel image");
    assert!(s.active().unwrap().channel_view.color_hidden.is_empty());

    let mut surviving = session("cmyk", 8);
    surviving.execute("channel.target", json!({"channel":{"color":3}})).unwrap();
    surviving.execute("channel.delete", json!({"channel":{"color":1}})).unwrap();
    let view = &surviving.active().unwrap().channel_view;
    assert_eq!(view.target, ChannelTarget::Alpha(2));
    assert!(!view.all_inks);

    let mut gray = session("grayscale", 8);
    gray.execute("channel.new", json!({"name":"Gray mask"})).unwrap();
    assert!(gray.execute("channel.delete", json!({"channel":{"color":0}})).is_err());
    assert_eq!(doc(&gray).mode, ColorMode::Grayscale);
    assert_eq!(doc(&gray).channels[0].name, "Gray mask");
}

#[test]
fn deleting_a_process_channel_refuses_an_over_budget_canvas_atomically() {
    let mut s = crate::session();
    let area = photocraft_geom::Size::new(100_000, 100_000);
    s.add_document(Document::new("Sparse canvas", area, ColorMode::Rgb, SampleType::U8), None);
    let st = s.active().unwrap();
    let before = st.doc.clone();
    let revision = st.revision;
    let history = st.history.past_len();
    let error = s.execute("channel.delete", json!({"channel":{"color":1}})).unwrap_err().to_string();
    assert!(error.contains("working memory"), "{error}");
    let after = s.active().unwrap();
    assert!(std::sync::Arc::ptr_eq(&after.doc, &before));
    assert_eq!(after.revision, revision);
    assert_eq!(after.history.past_len(), history);
}

#[test]
fn a_refused_channel_deletion_leaves_a_floating_selection_floating() {
    for (saved, refused) in [
        (false, vec![json!({"channel":{"color":3}}), json!({"channel":{"color":-1}}), json!({"channel":0}), json!({"channel":"composite"}), json!({})]),
        (true, vec![json!({"channel":{"color":3}}), json!({"channel":{"color":-1}})]),
    ] {
        let mut s = session("rgb", 8);
        if saved {
            s.execute("channel.new", json!({"name":"Saved mask"})).unwrap();
            s.execute("channel.target", json!({"channel":"composite"})).unwrap();
        }
        s.execute("select.rect", json!({"x":0, "y":0, "width":4, "height":4})).unwrap();
        s.execute("select.float", json!({"dx":2, "dy":0})).unwrap();
        let before = s.active().unwrap().doc.clone();
        let history = s.active().unwrap().history.past_len();
        for params in refused {
            assert!(s.execute("channel.delete", params.clone()).is_err(), "{params}");
            let st = s.active().unwrap();
            assert!(st.floating.is_some(), "{params}: the piece still floats");
            assert!(std::sync::Arc::ptr_eq(&st.doc, &before), "{params}: the document stays");
            assert_eq!(st.history.past_len(), history, "{params}: no History state");
        }
        s.execute("channel.delete", json!({"channel":{"color":0}})).unwrap();
        assert!(s.active().unwrap().floating.is_none(), "a deletion drops the piece first");
        assert_eq!(doc(&s).mode, ColorMode::Multichannel);
    }
}

#[test]
fn an_over_budget_deletion_leaves_a_floating_selection_floating() {
    let mut s = crate::session();
    let mut sparse = Document::new("Sparse canvas", photocraft_geom::Size::new(100_000, 100_000), ColorMode::Rgb, SampleType::U8);
    let mut layer = Layer::raster("Pixels", sparse.pixel_format());
    layer.surface_mut().unwrap().fill_rect(photocraft_geom::Rect::new(0, 0, 8, 8), &[1.0, 0.0, 0.0, 1.0]);
    sparse.layers.push(layer);
    s.add_document(sparse, None);
    s.execute("select.rect", json!({"x":0, "y":0, "width":4, "height":4})).unwrap();
    s.execute("select.float", json!({"dx":2, "dy":0})).unwrap();
    let before = s.active().unwrap().doc.clone();
    let history = s.active().unwrap().history.past_len();

    let error = s.execute("channel.delete", json!({"channel":{"color":1}})).unwrap_err().to_string();
    assert!(error.contains("working memory"), "{error}");
    let st = s.active().unwrap();
    assert_eq!(crate::float_cmds::floating(st).map(|piece| piece.offset), Some((2, 0)), "the piece still floats");
    assert!(std::sync::Arc::ptr_eq(&st.doc, &before), "the document stays");
    assert_eq!(st.history.past_len(), history, "no History state");
}

#[test]
fn an_open_liquify_refuses_to_delete_a_process_channel_only() {
    let mut s = session_with_mask_and_spot("rgb", 8);
    let before = s.active().unwrap().doc.clone();
    let history = s.active().unwrap().history.past_len();
    let lease = s.hold_profile_conversion(before.id);
    let error = s.execute("channel.delete", json!({"channel":{"color":1}})).unwrap_err().to_string();
    assert!(error.contains("Close Liquify"), "{error}");
    let error = s.execute("channel.delete", json!({"channel":{"color":3}})).unwrap_err().to_string();
    assert!(error.contains("channel.color"), "a bad index keeps its own error: {error}");
    assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &before));
    assert_eq!(s.active().unwrap().history.past_len(), history);

    s.execute("channel.delete", json!({"channel":"Saved mask"})).unwrap();
    assert_eq!(doc(&s).mode, ColorMode::Rgb);
    assert_eq!(doc(&s).channels.len(), 1);
    drop(lease);
    s.execute("channel.delete", json!({"channel":{"color":1}})).unwrap();
    assert_eq!(doc(&s).mode, ColorMode::Multichannel);
}
