use super::*;
use crate::actions_cmds::ActionsExt;

#[test]
/// The last native color sample remains editable on opaque layers, while selected alpha still requires transparency edits.
fn channel_filter_transparency_follows_native_alpha_format() {
    use photocraft_color::{ColorMode, PixelFormat, SampleType};
    for mode in [ColorMode::Grayscale, ColorMode::Rgb, ColorMode::Cmyk] {
        for depth in SampleType::ALL {
            for alpha in [false, true] {
                let format = PixelFormat::new(mode, depth, alpha);
                let layer = Layer::new("Native channels", LayerContent::Raster(photocraft_raster::Surface::new(format)));
                for selected in [false, true] {
                    let mut amounts = vec![0.; format.channels()];
                    *amounts.last_mut().unwrap() = if selected { 1. } else { 0. };
                    let noise = FilterParams::ChannelNoise(algo::channel_noise::Params {
                        amounts,
                        distribution: algo::Distribution::Uniform,
                        monochromatic: false,
                        relative: false,
                        seed: 1,
                    });
                    let mut channels = vec![false; format.channels()];
                    *channels.last_mut().unwrap() = selected;
                    let convolution = FilterParams::Convolution(algo::convolution::Params {
                        kernel: vec![0.; 25],
                        scale: 1.,
                        offset: 0.,
                        channels: channels.clone(),
                        alpha_weighted: false,
                        edge: algo::convolution::Edge::Repeat,
                    });
                    for filter in [noise, convolution] {
                        assert_eq!(edits_transparency(&filter, &layer), alpha && selected, "{mode:?}/{depth:?}/{alpha}/{selected}");
                    }
                    for channels in [None, Some(channels)] {
                        let all_channels = channels.is_none();
                        let percentile = FilterParams::Percentile(algo::rank::Params {
                            radius: 2,
                            color_percentile: 50.,
                            alpha_percentile: 50.,
                            shape: algo::rank::Neighborhood::Disc,
                            channels,
                        });
                        assert_eq!(edits_transparency(&percentile, &layer), alpha && (all_channels || selected), "{mode:?}/{depth:?}/{alpha}/{selected}");
                    }
                }
                assert!(edits_transparency(&FilterParams::ColorToAlpha { color: [1.; 4], transparency_threshold: 0., opacity_threshold: 1. }, &layer));
                assert_eq!(edits_transparency(&FilterParams::FillHoles { connectivity: 4, alpha_only: false }, &layer), alpha);
            }
        }
    }
}

fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 48, "height": 32})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    // A blue wash written directly: `edit.fill` belongs to another engine crate.
    s.edit("wash", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for y in 0..32 {
            for x in 0..48 {
                surf.write_pixel(x, y, &[0.2, 0.4, 0.8, 1.0]);
            }
        }
        Ok(())
    })
    .unwrap();
    s
}

fn active_pixels(s: &Session) -> Vec<f32> {
    let d = s.active().unwrap();
    let l = d.doc.layer(d.active_layer.unwrap()).unwrap();
    l.surface().unwrap().read_region(photocraft_geom::Rect::new(0, 0, 48, 32))
}

fn mask_session(reveal_selection: bool) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 16, "height": 16, "background": "#ff0000"})).unwrap();
    if reveal_selection {
        s.execute("select.all", json!({})).unwrap();
        s.execute("layer.layerMask.revealSelection", json!({})).unwrap();
    } else {
        s.execute("layer.layerMask.revealAll", json!({})).unwrap();
    }
    s
}

fn mask_pixels(s: &Session) -> Vec<f32> {
    let d = s.active().unwrap();
    let mask = d.doc.layer(d.active_layer.unwrap()).unwrap().mask.as_ref().unwrap();
    mask.surface.read_region(d.doc.bounds())
}

fn canvas_pixels(s: &Session) -> Vec<f32> {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().read_region(d.doc.bounds())
}

#[test]
fn average_uses_the_colours_of_a_small_pixel_layer() {
    for depth in [8, 16, 32] {
        for smart in [false, true] {
            let mut s = crate::session();
            s.execute("file.new", json!({"width": 48, "height": 32, "depth": depth, "background": "transparent"})).unwrap();
            s.edit("two pixels", |doc, active| {
                let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
                surface.write_pixel(12, 8, &[1.0, 0.0, 0.0, 1.0]);
                surface.write_pixel(13, 8, &[0.0, 0.0, 1.0, 0.5]);
                Ok(())
            })
            .unwrap();
            if smart {
                s.execute("filter.convertForSmartFilters", json!({})).unwrap();
            }

            let before = canvas_pixels(&s);
            s.execute("filter.blur.average", json!({})).unwrap();
            let after = canvas_pixels(&s);
            let tolerance = match depth {
                8 => 1.0 / 255.0,
                16 => 1.0 / 65535.0,
                _ => 1e-6,
            };
            for x in [12, 13] {
                let index = (8 * 48 + x) * 4;
                let p = &after[index..index + 4];
                assert!((p[0] - 0.5).abs() <= tolerance && (p[2] - 0.5).abs() <= tolerance, "{depth}-bit, smart={smart}: {p:?}");
                assert_eq!(p[1], 0.0);
                assert_eq!(p[3], before[index + 3]);
            }
            assert_eq!(&after[..(8 * 48 + 12) * 4], &before[..(8 * 48 + 12) * 4]);
            assert_eq!(&after[(8 * 48 + 14) * 4..], &before[(8 * 48 + 14) * 4..]);
        }
    }
}

#[test]
fn average_intersects_the_selection_with_the_layer_and_keeps_hidden_colour() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 48, "height": 32, "background": "transparent"})).unwrap();
    s.edit("three pixels", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.write_pixel(12, 8, &[1.0, 0.0, 0.0, 1.0]);
        surface.write_pixel(13, 8, &[0.0, 0.0, 1.0, 0.0]);
        surface.write_pixel(14, 8, &[0.0, 1.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": 6, "y": 6, "width": 8, "height": 5})).unwrap();

    let before = canvas_pixels(&s);
    s.execute("filter.blur.average", json!({})).unwrap();
    let after = canvas_pixels(&s);
    let start = (8 * 48 + 12) * 4;
    let end = start + 8;
    for (pixel, original) in after[start..end].as_chunks::<4>().0.iter().zip(before[start..end].as_chunks::<4>().0) {
        assert!((pixel[0] - 0.5).abs() <= 1.0 / 255.0 && (pixel[2] - 0.5).abs() <= 1.0 / 255.0, "{pixel:?}");
        assert_eq!(pixel[1], 0.0);
        assert_eq!(pixel[3], original[3]);
    }
    assert_eq!(&after[..start], &before[..start]);
    assert_eq!(&after[end..], &before[end..]);

    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 3, "height": 3})).unwrap();
    s.execute("filter.blur.average", json!({})).unwrap();
    assert_eq!(canvas_pixels(&s), after, "a disjoint selection leaves the layer alone");
}

#[test]
fn average_includes_implicit_opaque_pixels() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 2, "height": 1, "background": "transparent"})).unwrap();
    s.edit("one white pixel", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        *surface = photocraft_raster::Surface::with_default(surface.format(), &[0.0, 0.0, 0.0, 1.0]);
        surface.write_pixel(0, 0, &[1.0, 1.0, 1.0, 1.0]);
        Ok(())
    })
    .unwrap();

    s.execute("filter.blur.average", json!({})).unwrap();
    let d = s.active().unwrap();
    let surface = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap();
    let pixels = surface.read_region(d.doc.bounds());
    let (left, right) = pixels.split_at(surface.channels());
    assert_eq!(left, right);
    assert!(left[..3].iter().all(|sample| (sample - 0.5).abs() <= 1.0 / 255.0), "{left:?}");
}

fn paint_pattern(s: &mut Session) {
    s.edit("pattern", |doc, active| {
        let l = doc.layer_mut(active.unwrap()).unwrap();
        let surf = l.surface_mut().unwrap();
        for y in 0..32 {
            for x in 0..48 {
                let v = ((x * 5 + y * 3) % 17) as f32 / 16.0;
                surf.write_pixel(x, y, &[v, 1.0 - v, (x % 3) as f32 / 2.0, 1.0]);
            }
        }
        Ok(())
    })
    .unwrap();
}

const ALL: [&str; 24] = [
    "filter.blur.gaussianBlur",
    "filter.blur.boxBlur",
    "filter.blur.motionBlur",
    "filter.blur.radialBlur",
    "filter.blur.surfaceBlur",
    "filter.sharpen.unsharpMask",
    "filter.sharpen.smartSharpen",
    "filter.noise.addNoise",
    "filter.noise.median",
    "filter.noise.dustAndScratches",
    "filter.pixelate.mosaic",
    "filter.stylize.emboss",
    "filter.stylize.findEdges",
    "filter.stylize.solarize",
    "filter.distort.twirl",
    "filter.distort.pinch",
    "filter.distort.spherize",
    "filter.distort.wave",
    "filter.distort.ripple",
    "filter.distort.polarCoordinates",
    "filter.other.highPass",
    "filter.other.minimum",
    "filter.other.maximum",
    "filter.other.offset",
];

#[test]
fn enormous_global_filter_is_refused_before_allocating_and_preserves_document() {
    let mut s = crate::session();
    // A sparse document exercises admission without allocating a giant background first.
    s.add_document(
        photocraft_doc::Document::new("large", photocraft_doc::Size::new(300000, 300000), photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8),
        None,
    );
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("one pixel", |doc, active| {
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().write_pixel(0, 0, &[0.2, 0.4, 0.6, 1.0]);
        Ok(())
    })
    .unwrap();
    let before = s.active().unwrap().doc.clone();
    let revision = s.active().unwrap().revision;
    let err = s.execute("filter.distort.twirl", json!({})).unwrap_err().to_string();
    assert!(err.contains("working memory"), "{err}");
    assert_eq!(s.active().unwrap().revision, revision);
    assert_eq!(s.active().unwrap().doc, before);
}

#[test]
fn every_filter_command_runs_changes_pixels_and_undoes() {
    for id in ALL {
        let mut s = session();
        paint_pattern(&mut s);
        let before = active_pixels(&s);
        let params = match id {
            "filter.other.offset" => json!({"horizontal": 5, "vertical": 2}),
            "filter.noise.dustAndScratches" => json!({"radius": 2, "threshold": 0}),
            "filter.noise.median" => json!({"radius": 2}),
            _ => json!({}),
        };
        let r = s.execute(id, params).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert!(r.get("filter").is_some(), "{id}");
        assert_ne!(active_pixels(&s), before, "{id} changed nothing");
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(active_pixels(&s), before, "{id} undo");
    }
}

#[test]
fn preset_filters_record_their_own_name() {
    // #528: one-step presets run a generic algorithm but name the step after themselves;
    // the generic commands keep the algorithm's name.
    let specs = specs();
    for (id, name) in [
        ("filter.blur.blur", "Blur"),
        ("filter.blur.blurMore", "Blur More"),
        ("filter.sharpen.sharpen", "Sharpen"),
        ("filter.sharpen.sharpenMore", "Sharpen More"),
        ("filter.sharpen.sharpenEdges", "Sharpen Edges"),
        ("filter.noise.despeckle", "Despeckle"),
        ("filter.blur.gaussianBlur", "Gaussian Blur"),
        ("filter.sharpen.unsharpMask", "Unsharp Mask"),
        ("filter.blur.surfaceBlur", "Surface Blur"),
    ] {
        let mut s = session();
        let steps = s.active().unwrap().history.past_len();
        s.execute(id, json!({})).unwrap();
        let h = &s.active().unwrap().history;
        assert_eq!((h.past_len(), h.undo_label()), (steps + 1, Some(name)), "{id}");
        let label = specs.iter().find(|c| c.id == id).unwrap().label;
        assert_eq!(label.trim_end_matches('…'), name, "{id}: the step is named like the command");
    }
}

#[test]
fn sharpen_presets_report_unsharp_mask() {
    for id in ["filter.sharpen.sharpen", "filter.sharpen.sharpenMore", "filter.sharpen.sharpenEdges"] {
        for smart in [false, true] {
            let mut s = session();
            paint_pattern(&mut s);
            if smart {
                s.execute("filter.convertForSmartFilters", json!({})).unwrap();
            }
            let reply = s.execute(id, json!({})).unwrap();
            assert_eq!(reply["filter"]["filter"], "unsharpMask", "{id}, smart = {smart}");
        }
    }
}

#[test]
fn specs_are_complete_and_documented() {
    let specs = specs();
    for id in ALL {
        let spec = specs.iter().find(|c| c.id == id).unwrap_or_else(|| panic!("missing {id}"));
        assert!(spec.params.starts_with('{'), "{id}");
        assert!(!spec.menu.is_empty(), "{id}");
    }
}

#[test]
fn disabled_without_pixel_layer() {
    let mut s = crate::session();
    assert!(!s.is_enabled("filter.blur.gaussianBlur"));
    s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
    s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    assert!(matches!(s.execute("filter.blur.gaussianBlur", json!({})), Err(EngineError::Disabled(..))));
}

#[test]
fn selection_limits_the_filter() {
    let mut s = session();
    paint_pattern(&mut s);
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    let has_sel = s.active().unwrap().doc.selection.is_some();
    assert!(has_sel);
    let before = active_pixels(&s);
    s.execute("filter.blur.gaussianBlur", json!({"radius": 3})).unwrap();
    let after = active_pixels(&s);
    if has_sel {
        // A pixel far from the selection is unchanged.
        let i = (30 * 48 + 40) * 4;
        assert_eq!(after[i..i + 4], before[i..i + 4]);
        let j = (5 * 48 + 5) * 4;
        assert_ne!(after[j..j + 4], before[j..j + 4]);
    }
}

#[test]
fn solarize_and_add_noise_process_untouched_reveal_all_masks() {
    for (id, params) in [
        ("filter.stylize.solarize", json!({"target": "mask"})),
        ("filter.noise.addNoise", json!({"amount": 100, "seed": 1, "monochromatic": true, "target": "mask"})),
    ] {
        let mut reveal_all = mask_session(false);
        let mut reveal_selection = mask_session(true);
        let all_mask = reveal_all.active().unwrap().doc.layer(reveal_all.active().unwrap().active_layer.unwrap()).unwrap().mask.as_ref().unwrap();
        assert!(all_mask.surface.content_bounds().is_empty(), "{id}: Reveal All stores its white canvas in the default pixel");
        let initial_all = mask_pixels(&reveal_all);
        let initial_selection = mask_pixels(&reveal_selection);
        assert_eq!(initial_all, initial_selection, "{id}: masks start with equal white values");
        assert_eq!(initial_all, vec![1.0; 16 * 16], "{id}: the full canvas starts revealed");
        let pixels_before = canvas_pixels(&reveal_all);

        reveal_all.execute(id, params.clone()).unwrap();
        reveal_selection.execute(id, params).unwrap();

        let actual = mask_pixels(&reveal_all);
        let expected = mask_pixels(&reveal_selection);
        assert!(
            actual == expected,
            "{id}: Reveal All differs from Reveal Selection: first={:?}/{:?}, changed pixels={}/{}",
            actual[0],
            expected[0],
            actual.iter().filter(|&&v| v != 1.0).count(),
            expected.iter().filter(|&&v| v != 1.0).count()
        );
        assert_eq!(canvas_pixels(&reveal_all), pixels_before, "{id}: the mask target must leave layer pixels unchanged");
        if id == "filter.stylize.solarize" {
            assert!(actual.iter().all(|&v| v == 0.0), "Solarize maps the white mask to black");
        } else {
            assert!(actual.iter().any(|&v| v != 1.0), "seeded Add Noise changes the Reveal All mask");
        }
    }
}

#[test]
fn minimum_signed_offset_matches_its_wrapped_distance() {
    for depth in [8, 16, 32] {
        let make_session = || {
            let mut s = crate::session();
            s.execute("file.new", json!({"width": 48, "height": 32, "depth": depth})).unwrap();
            s.execute("layer.new.layer", json!({})).unwrap();
            paint_pattern(&mut s);
            s
        };
        let mut actual = make_session();
        let before = active_pixels(&actual);
        actual.execute("filter.other.offset", json!({"horizontal": i32::MIN, "vertical": i32::MIN})).unwrap();
        let mut expected = make_session();
        expected.execute("filter.other.offset", json!({"horizontal": i32::MIN.rem_euclid(48), "vertical": i32::MIN.rem_euclid(32)})).unwrap();
        let after = active_pixels(&actual);
        assert_eq!(after, active_pixels(&expected), "depth {depth}");
        assert_ne!(after, before);
        actual.execute("edit.undo", json!({})).unwrap();
        assert_eq!(active_pixels(&actual), before);
        actual.execute("edit.redo", json!({})).unwrap();
        assert_eq!(active_pixels(&actual), after);
    }
}
#[test]
fn huge_offsets_clamp_instead_of_wrapping() {
    // 3e9 wrapped to a negative offset through `as i32`; it saturates now, so it
    // equals the maximal in-range offset instead of shifting the other way.
    let mut a = session();
    a.execute("filter.other.offset", json!({"horizontal": 3_000_000_000_i64, "vertical": 0})).unwrap();
    let mut b = session();
    b.execute("filter.other.offset", json!({"horizontal": 2_147_483_647_i64, "vertical": 0})).unwrap();
    assert_eq!(active_pixels(&a), active_pixels(&b));
}

#[test]
fn last_filter_repeats_with_same_params() {
    let mut s = session();
    paint_pattern(&mut s);
    assert!(!s.is_enabled("filter.lastFilter"));
    s.execute("filter.other.offset", json!({"horizontal": 3})).unwrap();
    let once = active_pixels(&s);
    s.execute("filter.lastFilter", json!({})).unwrap();
    let twice = active_pixels(&s);
    assert_ne!(once, twice);
    // Offsetting 3 twice equals offsetting 6 once.
    let mut s2 = session();
    paint_pattern(&mut s2);
    s2.execute("filter.other.offset", json!({"horizontal": 6})).unwrap();
    assert_eq!(active_pixels(&s2), twice);
}

#[test]
fn recorded_last_filter_replays_the_filter_it_repeated() {
    // #3089: the action holds the filter with its settings, not a "repeat whatever ran
    // last" step that fails in a new session.
    let mut s = session();
    paint_pattern(&mut s);
    s.execute("filter.other.offset", json!({"horizontal": 3})).unwrap();
    s.execute("actions.record", json!({"name": "Again"})).unwrap();
    s.execute("filter.lastFilter", json!({})).unwrap();
    s.execute("actions.stop", json!({})).unwrap();
    let steps = s.execute("actions.get", json!({"action": "Again"})).unwrap()["steps"].clone();
    assert_eq!(steps, json!([["filter.other.offset", {"horizontal": 3}]]));
    let action = s.actions().list.actions()[0].clone();

    let mut fresh = session();
    paint_pattern(&mut fresh);
    fresh.actions_mut().list.push(action).unwrap();
    let played = fresh.execute("actions.play", json!({"action": "Again"})).unwrap();
    assert!(played.get("failed").is_none(), "{played}");
    let mut direct = session();
    paint_pattern(&mut direct);
    direct.execute("filter.other.offset", json!({"horizontal": 3})).unwrap();
    assert_eq!(active_pixels(&fresh), active_pixels(&direct));
}

#[test]
fn last_filter_applies_to_the_active_layer() {
    let mut s = session();
    paint_pattern(&mut s);
    let first = s.active().unwrap().active_layer.unwrap();
    // Dialogs (Filter Gallery, Camera Raw…) record the layer they ran on.
    s.execute("filter.other.offset", json!({"horizontal": 3, "layer": first.0})).unwrap();
    let first_once = active_pixels(&s);
    s.execute("layer.new.layer", json!({})).unwrap();
    paint_pattern(&mut s);
    let before = active_pixels(&s);
    s.execute("filter.lastFilter", json!({})).unwrap();
    assert_ne!(active_pixels(&s), before, "the active layer is filtered");
    let d = s.active().unwrap();
    let l = d.doc.layer(first).unwrap();
    assert_eq!(l.surface().unwrap().read_region(photocraft_geom::Rect::new(0, 0, 48, 32)), first_once, "the first layer is left alone");
}

#[test]
fn last_filter_repeats_liquify_on_active_layer() {
    let mut s = session();
    paint_pattern(&mut s);
    let first = s.active().unwrap().active_layer.unwrap();
    assert!(!s.is_enabled("filter.lastFilter"));
    s.execute("filter.liquify", json!({"strokes": [], "layer": first.0})).unwrap();
    assert!(!s.is_enabled("filter.lastFilter"), "an empty Liquify commit does not enable Last Filter");

    let stroke = json!({"tool": "forwardWarp", "size": 24, "points": [[12, 16], [28, 16]]});
    s.execute("filter.liquify", json!({"strokes": [stroke], "layer": first.0})).unwrap();
    assert!(s.is_enabled("filter.lastFilter"), "Last Filter is enabled after applying Liquify");
    let once = active_pixels(&s);

    s.execute("filter.lastFilter", json!({})).unwrap();
    let twice = active_pixels(&s);
    assert_ne!(twice, once, "Last Filter reapplies Liquify to the active layer");

    s.execute("layer.new.layer", json!({})).unwrap();
    paint_pattern(&mut s);
    s.execute("filter.lastFilter", json!({})).unwrap();
    assert_eq!(active_pixels(&s), once, "Last Filter retargets Liquify to the new active layer");
    let d = s.active().unwrap();
    let l = d.doc.layer(first).unwrap();
    assert_eq!(l.surface().unwrap().read_region(photocraft_geom::Rect::new(0, 0, 48, 32)), twice, "the first layer is left alone");
}

#[test]
fn params_map_to_algorithm_units() {
    assert_eq!(params_for("filter.blur.gaussianBlur", &json!({"radius": 4.5})), Some(FilterParams::GaussianBlur { radius: 4.5 }));
    assert_eq!(
        params_for("filter.blur.radialBlur", &json!({"quality": "best"})),
        Some(FilterParams::RadialBlur { amount: 10.0, method: RadialMethod::Spin, quality: RadialQuality::Best, center_x: 0.5, center_y: 0.5 })
    );
    assert_eq!(
        params_for("filter.noise.addNoise", &json!({"amount": 10, "distribution": "gaussian", "monochromatic": true})),
        Some(FilterParams::AddNoise { amount: 10.0, distribution: Distribution::Gaussian, monochromatic: true, seed: 0 })
    );
    assert_eq!(params_for("filter.blur.gaussianBlur", &json!({"radius": -3})), Some(FilterParams::GaussianBlur { radius: 0.1 }));
    assert!(params_for("filter.nope", &json!({})).is_none());
}

#[test]
fn minimum_maximum_preserve_roundness() {
    for depth in [8, 16, 32] {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 48, "height": 32, "depth": depth})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        // A white dot on black.
        s.edit("dot", |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            surf.fill_rect(photocraft_geom::Rect::new(0, 0, 48, 32), &[0.0, 0.0, 0.0, 1.0]);
            surf.write_pixel(24, 16, &[1.0, 1.0, 1.0, 1.0]);
            Ok(())
        })
        .unwrap();
        let before = active_pixels(&s);
        let lit = |s: &Session, x: usize, y: usize| active_pixels(s)[(y * 48 + x) * 4] > 0.5;
        s.execute("filter.other.maximum", json!({"radius": 4, "preserve": "roundness"})).unwrap();
        // Grown into a disc of radius 4.5: (4, 0) and (3, 3) are in, (4, 3) and the square's corner
        // aren't.
        assert!(lit(&s, 28, 16) && lit(&s, 27, 19), "depth {depth}");
        assert!(!lit(&s, 28, 20) && !lit(&s, 28, 19), "depth {depth}");
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(active_pixels(&s), before);
        // The default is Squareness: the corner is taken.
        s.execute("filter.other.maximum", json!({"radius": 4})).unwrap();
        assert!(lit(&s, 28, 20), "depth {depth}");
        // Minimum with roundness: only the centre of that 9×9 square holds a whole disc.
        s.execute("filter.other.minimum", json!({"radius": 4, "preserve": "roundness"})).unwrap();
        assert!(!lit(&s, 20, 12) && lit(&s, 24, 16), "depth {depth}");
    }
    assert_eq!(
        params_for("filter.other.minimum", &json!({"radius": 2, "preserve": "roundness"})),
        Some(FilterParams::Minimum { radius: 2.0, preserve: Preserve::Roundness })
    );
    assert_eq!(params_for("filter.other.maximum", &json!({})), Some(FilterParams::Maximum { radius: 1.0, preserve: Preserve::Squareness }));
}

#[test]
fn smart_object_records_smart_filter() {
    use photocraft_doc::{Layer, SmartObject, SmartSource};
    let mut s = session();
    s.edit("smart", |doc, active| {
        let mut cache = photocraft_raster::Surface::new(doc.pixel_format());
        cache.fill_rect(photocraft_geom::Rect::new(0, 0, 10, 10), &[1.0, 0.0, 0.0, 1.0]);
        let l = Layer::new(
            "so",
            LayerContent::Smart(SmartObject {
                contents_id: photocraft_doc::SmartContentsId::fresh(),
                source: SmartSource::Linked { path: String::new() },
                source_size: None,
                transform: photocraft_geom::Affine::IDENTITY,
                smart_filters: vec![],
                cache: Some(cache),
                psd_raw: None,
                vector_preview: None,
                svgz_as_vector: false,
                filters_enabled: true,
                filter_mask: None,
                filter_mask_deleted: false,
                warp: None,
                stack_mode: None,
                interpolation: Default::default(),
                drawn_interpolation: None,
                perspective: None,
            }),
        );
        *active = Some(doc.insert_above(*active, l));
        Ok(())
    })
    .unwrap();
    s.execute("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
    let d = s.active().unwrap();
    let LayerContent::Smart(sm) = &d.doc.layer(d.active_layer.unwrap()).unwrap().content else { panic!() };
    assert_eq!(sm.smart_filters.len(), 1);
    assert_eq!(sm.smart_filters[0].command, "filter.blur.gaussianBlur");
    assert_eq!(sm.smart_filters[0].params["radius"], json!(2));
    assert!(sm.cache.as_ref().unwrap().pixel(10, 5)[3] > 0.0, "cache was blurred");
}

/// The serial `keep_alpha` before #6205, kept as the oracle for the parallel one.
fn keep_alpha_serial(old: &photocraft_raster::Surface, new: &mut photocraft_raster::Surface) {
    if old.format() != new.format() || !new.format().alpha {
        return;
    }
    let mut coords: Vec<_> = new.tiles().filter(|(c, t)| old.tile(**c).is_none_or(|o| !std::sync::Arc::ptr_eq(o, t))).map(|(c, _)| *c).collect();
    coords.extend(old.tiles().filter(|(c, _)| new.tile(**c).is_none()).map(|(c, _)| *c));
    let n = new.channels();
    for c in coords {
        let r = c.rect();
        let o = old.read_region(r);
        let mut v = new.read_region(r);
        for (pn, po) in v.chunks_exact_mut(n).zip(o.chunks_exact(n)) {
            if let (Some(a), Some(b)) = (pn.last_mut(), po.last()) {
                *a = *b;
            }
        }
        new.write_region(r, &v);
    }
    new.prune();
}

/// A layer before and after a filter: tiles the filter changed, one it left shared, one it
/// emptied (only in `old`) and one it added (only in `new`).
fn alpha_pair(sample: photocraft_color::SampleType) -> (photocraft_raster::Surface, photocraft_raster::Surface) {
    use photocraft_geom::Rect;
    use photocraft_raster::Surface;
    let fmt = photocraft_color::PixelFormat { mode: photocraft_color::ColorMode::Rgb, sample, alpha: true };
    let pattern = |r: Rect, k: f32| -> Vec<f32> {
        (0..r.width() as usize * r.height() as usize * 4).map(|i| ((i as f32 * 0.37 + k).sin() * 0.5 + 0.5).clamp(0.0, 1.0)).collect()
    };
    let mut old = Surface::new(fmt);
    let r = Rect::new(-40, -20, 700, 300);
    old.write_region(r, &pattern(r, 0.0));
    let mut new = old.clone();
    let changed = Rect::new(-40, -20, 400, 300);
    new.write_region(changed, &pattern(changed, 1.3));
    let emptied = photocraft_geom::TileCoord::containing(600, 100).rect();
    drop(new.take_tiles(emptied));
    let added = Rect::new(800, 0, 900, 50);
    new.write_region(added, &pattern(added, 2.1));
    (old, new)
}

#[test]
fn keep_alpha_matches_the_serial_pass_at_every_depth() {
    use photocraft_color::SampleType;
    for sample in [SampleType::U8, SampleType::U16, SampleType::F32] {
        let (old, new) = alpha_pair(sample);
        let mut want = new.clone();
        keep_alpha_serial(&old, &mut want);
        let mut got = new.clone();
        keep_alpha(&old, &mut got, &|| false).unwrap();
        assert!(got == want, "{sample:?}: parallel keep_alpha differs from the serial pass");
        assert_ne!(got, new, "{sample:?}: alpha was put back");
    }
}

#[test]
fn keep_alpha_stops_when_cancelled_and_keeps_the_tiles() {
    let (old, new) = alpha_pair(photocraft_color::SampleType::U8);
    let mut got = new.clone();
    let calls = std::sync::atomic::AtomicUsize::new(0);
    let cancel = || calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) >= 2;
    assert!(matches!(keep_alpha(&old, &mut got, &cancel), Err(EngineError::Cancelled)));
    // The cancel was seen inside the pass (after some tiles), and no tile went missing.
    assert!(calls.load(std::sync::atomic::Ordering::SeqCst) > 2);
    assert!(new.tiles().all(|(c, _)| got.tile(*c).is_some()));
}

/// #7423: Displace on a Smart Object keeps its map (read from an open document) in the smart
/// filter, as Photoshop embeds it, so the filter displaces and keeps displacing when the
/// object re-renders. A map chosen again replaces it.
#[test]
fn displace_on_a_smart_object_embeds_its_map() {
    let mut s = crate::session();
    // Documents 0 and 1: a white and a black displacement map.
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "white"})).unwrap();
    s.execute("file.new", json!({"width": 8, "height": 8, "background": "black"})).unwrap();
    s.execute("file.new", json!({"width": 48, "height": 32, "background": "transparent"})).unwrap();
    s.edit("square", |doc, active| {
        let fmt = doc.pixel_format();
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surf.fill_rect(photocraft_geom::Rect::new(10, 10, 20, 12), &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
        Ok(())
    })
    .unwrap();
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let original = {
        let d = s.active().unwrap();
        let LayerContent::Smart(sm) = &d.doc.layer(d.active_layer.unwrap()).unwrap().content else { panic!("not a smart object") };
        sm.cache.as_ref().unwrap().read_region(d.doc.bounds())
    };
    let smart = |s: &Session| {
        let d = s.active().unwrap();
        let LayerContent::Smart(sm) = &d.doc.layer(d.active_layer.unwrap()).unwrap().content else { panic!("not a smart object") };
        (sm.smart_filters[0].params.clone(), sm.cache.as_ref().unwrap().read_region(d.doc.bounds()))
    };
    let first_value = |params: &Value| photocraft_io::smart_map::displace_embedded_map(params).expect("an embedded map").data[0];

    s.execute("filter.distort.displace", json!({"horizontal": 10, "vertical": 0, "mapDocument": 0})).unwrap();
    let (params, displaced) = smart(&s);
    assert!(params.get("mapDocument").is_none(), "{params}");
    assert_eq!(first_value(&params), 1.0, "the white map");
    assert_ne!(displaced, original, "the smart object is displaced");
    // Re-rendered from its params alone (the filter hidden and shown again): still displaced.
    s.execute("layer.smartFilter.setVisible", json!({"index": 0, "visible": false})).unwrap();
    assert_eq!(smart(&s).1, original);
    s.execute("layer.smartFilter.setVisible", json!({"index": 0, "visible": true})).unwrap();
    assert_eq!(smart(&s).1, displaced);

    // Another map chosen for the filter replaces the embedded one.
    s.execute("layer.smartFilter.setParams", json!({"index": 0, "params": {"mapDocument": 1}})).unwrap();
    let (params, again) = smart(&s);
    assert!(params.get("mapDocument").is_none(), "{params}");
    assert_eq!(first_value(&params), 0.0, "the black map");
    assert_ne!(again, displaced, "displaced the other way");

    // The stored params passed back whole (the old embedded map included) with another map
    // named: the named map wins, for the filter's own edit and for a new Displace alike.
    let mut back = params.as_object().unwrap().clone();
    back.insert("mapDocument".into(), json!(0));
    s.execute("layer.smartFilter.setParams", json!({"index": 0, "params": back.clone()})).unwrap();
    assert_eq!(first_value(&smart(&s).0), 1.0, "the white map, not the embedded black one");
    back.insert("mapDocument".into(), json!(1));
    s.execute("filter.distort.displace", Value::Object(back)).unwrap();
    let d = s.active().unwrap();
    let LayerContent::Smart(sm) = &d.doc.layer(d.active_layer.unwrap()).unwrap().content else { panic!("not a smart object") };
    assert_eq!(first_value(&sm.smart_filters[1].params), 0.0, "the black map, not the passed-back white one");
}

/// Registered legacy filters still report rejected geometry as failure rather than cancellation.
#[test]
fn filter_diagnostics_legacy_geometry_failure() {
    let mut surface = photocraft_raster::Surface::new(photocraft_color::PixelFormat::RGBA32F);
    surface.write_pixel(0, 0, &[0.5, 0.5, 0.5, 1.]);
    let oversized = photocraft_geom::Rect::new(0, 0, 1_000_001, 1);
    let error = apply_filter_to_surface("filter.sharpen.unsharpMask", &json!({}), &surface, oversized, None, oversized).unwrap_err();
    assert!(!matches!(error, EngineError::Cancelled));
    assert!(error.to_string().contains("could not prepare"), "{error}");
}

/// Checked library filters retain their specific sample error through the engine's shared conversion.
#[test]
fn filter_diagnostics_native_nonfinite_samples() {
    let area = photocraft_geom::Rect::new(0, 0, 1, 1);
    let mut surface = photocraft_raster::Surface::new(photocraft_color::PixelFormat::RGBA32F);
    surface.write_pixel(0, 0, &[f32::NAN, 0., 0., 1.]);
    let error = algo::try_apply_in_with(&surface, &FilterParams::Average, area, area, None, area, &photocraft_raster::Interrupt::NONE)
        .map_err(filter_error)
        .unwrap_err();
    assert!(error.to_string().contains("finite"), "{error}");
    assert!(!error.to_string().contains("could not prepare"));
    let checks = std::sync::atomic::AtomicUsize::new(0);
    let cancelled = || checks.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= 1;
    let result = algo::try_apply_in_with(&surface, &FilterParams::Average, area, area, None, area, &photocraft_raster::Interrupt::cancel_only(&cancelled))
        .map_err(filter_error);
    assert!(matches!(result, Err(EngineError::Cancelled)));
}

/// #10444: without a selection, Displace frames the canvas and the layer's pixels past it.
/// Photoshop 2025, a 256×256 layer whose red is x and green is y, the canvas cropped to its
/// top-left 128×128: Displace (10 %, stretched horizontal ramp map) moves these pixels of row 64
/// by (dx, 0). The canvas alone was the frame: the map stretched over half the layer, twice as
/// strong, and edge pixels repeated at the canvas edge.
#[test]
fn displace_frames_the_layers_pixels_past_the_canvas() {
    let ramp = |s: &mut Session, w: i32, layer: bool| {
        s.edit("ramp", |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            for y in 0..w {
                for x in 0..w {
                    let (r, g) = (x as f32 / 255.0, if layer { y as f32 / 255.0 } else { 128.0 / 255.0 });
                    surf.write_pixel(x, y, &[r, g, 0.0, 1.0]);
                }
            }
            Ok(())
        })
        .unwrap();
    };
    let shifted = |s: &Session, x: i32| {
        let d = s.active().unwrap();
        let l = d.doc.layer(d.active_layer.unwrap()).unwrap();
        let px = match &l.content {
            LayerContent::Smart(sm) => sm.cache.as_ref().unwrap().read_region(photocraft_geom::Rect::new(x, 64, x + 1, 65)),
            _ => l.surface().unwrap().read_region(photocraft_geom::Rect::new(x, 64, x + 1, 65)),
        };
        ((px[0] * 255.0).round() as i32 - x, (px[1] * 255.0).round() as i32 - 64)
    };
    let distorted = |smart: bool, id: &str, params: Value| {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 256, "height": 256})).unwrap();
        ramp(&mut s, 256, false);
        s.execute("file.new", json!({"width": 256, "height": 256, "background": "transparent"})).unwrap();
        ramp(&mut s, 256, true);
        s.execute("image.canvasSize", json!({"width": 128, "height": 128, "anchor": "topLeft"})).unwrap();
        if smart {
            s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        }
        s.execute(id, params).unwrap();
        s
    };
    for smart in [false, true] {
        let s = distorted(smart, "filter.distort.displace", json!({"horizontal": 10, "vertical": 0, "fit": "stretch", "mapDocument": 0}));
        for (x, dx) in [(12, -12), (60, -7), (120, -1)] {
            let (gx, gy) = shifted(&s, x);
            assert!((gx - dx).abs() <= 1 && gy == 0, "Displace (smart object: {smart}) at x {x}: ({gx}, {gy}), Photoshop ({dx}, 0)");
        }
    }
}

/// A layer with one pixel a million pixels past the canvas: Displace frames the canvas and that
/// pixel, but reads only the pixels its map can reach around the canvas, not the gap, and the
/// canvas comes out as with a near pixel.
#[test]
fn displace_reads_no_gap_to_a_far_off_canvas_pixel() {
    let canvas = photocraft_geom::Rect::new(0, 0, 48, 32);
    let displaced = |far_x: i32| {
        let mut s = session();
        s.edit("pattern and far pixel", |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            for y in 0..32 {
                for x in 0..48 {
                    surf.write_pixel(x, y, &[x as f32 / 47.0, y as f32 / 31.0, ((x + y) % 5) as f32 / 4.0, 1.0]);
                }
            }
            surf.write_pixel(far_x, 5, &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
        let before = active_pixels(&s);
        // The map: a white document, the full shift right and down (4 % of 128 px).
        s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        s.set_active(0);
        s.execute("filter.distort.displace", json!({"horizontal": 4, "vertical": 4, "fit": "tile", "undefinedAreas": "repeat", "mapDocument": 1})).unwrap();
        let d = s.active().unwrap();
        let surf = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap();
        assert_eq!(surf.content_bounds().x1, far_x + 1, "the far pixel stays");
        let after = surf.read_region(canvas);
        assert_ne!(after, before, "displaced");
        after
    };
    assert_eq!(displaced(1_000_000), displaced(48 + 100));
}

/// CodeRabbit on #10462: a layer pixel a million pixels past the canvas on both axes frames
/// about 10¹² pixels, but Displace reads only the canvas grown by its map's reach, and admission
/// prices that: the filter runs, and the canvas comes out as with a near pixel.
#[test]
fn displace_admits_a_layer_pixel_far_past_the_canvas_on_both_axes() {
    let canvas = photocraft_geom::Rect::new(0, 0, 48, 32);
    let displaced = |far: i32| {
        let mut s = session();
        s.edit("pattern and far pixel", |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            for y in 0..32 {
                for x in 0..48 {
                    surf.write_pixel(x, y, &[x as f32 / 47.0, y as f32 / 31.0, ((x + y) % 5) as f32 / 4.0, 1.0]);
                }
            }
            surf.write_pixel(far, far, &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
        s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        s.set_active(0);
        s.execute("filter.distort.displace", json!({"horizontal": 4, "vertical": 4, "fit": "tile", "undefinedAreas": "repeat", "mapDocument": 1}))
            .unwrap_or_else(|e| panic!("far pixel at ({far}, {far}): {e}"));
        let d = s.active().unwrap();
        let surf = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap();
        assert_eq!((surf.content_bounds().x1, surf.content_bounds().y1), (far + 1, far + 1), "the far pixel stays");
        surf.read_region(canvas)
    };
    assert_eq!(displaced(1_000_000), displaced(48 + 100));
}

/// CodeRabbit on #10462: Displace restricted to some colour channels frames the canvas and the
/// layer's pixels past it, as on all of them: its red is the red of an all-channel run, wrapping
/// around the layer's far side and stretching the map over the layer, and its green is untouched.
#[test]
fn displace_in_a_colour_channel_frames_the_layers_pixels_past_the_canvas() {
    let run = |target: Option<Value>, fit: &str, undefined: &str| {
        let mut s = crate::session();
        displace_map_document(&mut s, (8, 8), 4, 96.0, 160.0);
        coded_layer_document(&mut s, (256, 256), 8, photocraft_geom::Rect::new(0, 0, 256, 256));
        s.execute("image.canvasSize", json!({"width": 128, "height": 128, "anchor": "topLeft"})).unwrap();
        let mut p = json!({"horizontal": 50, "vertical": 0, "fit": fit, "undefinedAreas": undefined, "mapDocument": 0});
        if let Some(t) = target {
            p["target"] = t;
        }
        s.execute("filter.distort.displace", p).unwrap();
        (0..128).map(|x| sampled_from(&s, x, 64)).collect::<Vec<_>>()
    };
    for (fit, undefined) in [("stretch", "wrap"), ("stretch", "repeat"), ("tile", "wrap")] {
        let all = run(None, fit, undefined);
        let red = run(Some(json!({"colors": [0]})), fit, undefined);
        for (x, (a, r)) in all.iter().zip(&red).enumerate() {
            assert_eq!((r.0, r.1), (a.0, 64), "{fit}, {undefined}: x {x}, red from {} on all channels", a.0);
        }
    }
}

/// Adds a document whose Background is `level` (8-bit) in red and green, split at `split` in x: the
/// map's left part is `left`, the rest `level`.
fn displace_map_document(s: &mut Session, (w, h): (i32, i32), split: i32, left: f32, level: f32) {
    s.execute("file.new", json!({"width": w, "height": h})).unwrap();
    s.edit("map", |doc, _| {
        let bg = doc.layers[0].id;
        let surf = doc.layer_mut(bg).unwrap().surface_mut().unwrap();
        surf.fill_rect(photocraft_geom::Rect::new(0, 0, split, h), &[left / 255.0, left / 255.0, 0.5, 1.0]);
        surf.fill_rect(photocraft_geom::Rect::new(split, 0, w, h), &[level / 255.0, level / 255.0, 0.5, 1.0]);
        Ok(())
    })
    .unwrap();
}

/// Adds a transparent `w`×`h` document of `depth` whose layer's pixels in `area` are coded with
/// their position: red is x and green is y, in 8-bit levels.
fn coded_layer_document(s: &mut Session, (w, h): (i32, i32), depth: u32, area: photocraft_geom::Rect) {
    s.execute("file.new", json!({"width": w, "height": h, "depth": depth, "background": "transparent"})).unwrap();
    s.edit("coded", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for y in area.y0..area.y1 {
            for x in area.x0..area.x1 {
                surf.write_pixel(x, y, &[x as f32 / 255.0, y as f32 / 255.0, 0.0, 1.0]);
            }
        }
        Ok(())
    })
    .unwrap();
}

/// Where the active layer's (or smart object's) pixel at (x, y) was sampled from, read back from
/// its coded red and green.
fn sampled_from(s: &Session, x: i32, y: i32) -> (i32, i32) {
    let d = s.active().unwrap();
    let l = d.doc.layer(d.active_layer.unwrap()).unwrap();
    let r = photocraft_geom::Rect::new(x, y, x + 1, y + 1);
    let px = match &l.content {
        LayerContent::Smart(sm) => sm.cache.as_ref().unwrap().read_region(r),
        _ => l.surface().unwrap().read_region(r),
    };
    ((px[0] * 255.0).round() as i32, (px[1] * 255.0).round() as i32)
}

/// FredApps on #10462: on a layer inside the canvas, Displace's frame is still the canvas, as
/// before #10462 and as Photoshop measured in #10444. The map's left half is level 128 and its
/// right half 160: stretched over the 256 px canvas at 25 % it leaves x 110 and moves x 140 by
/// 8 px; stretched over the layer's pixels (x 32 to 160) it would move x 110 too.
#[test]
fn displace_frames_the_canvas_on_a_layer_inside_it() {
    let mut s = crate::session();
    displace_map_document(&mut s, (256, 64), 128, 128.0, 160.0);
    coded_layer_document(&mut s, (256, 64), 8, photocraft_geom::Rect::new(32, 0, 160, 64));
    s.execute("filter.distort.displace", json!({"horizontal": 25, "vertical": 0, "fit": "stretch", "undefinedAreas": "repeat", "mapDocument": 0})).unwrap();
    for (x, dx) in [(110, 0), (140, 8)] {
        assert_eq!(sampled_from(&s, x, 10), (x + dx, 10), "x {x} moves {dx} px");
    }
}

/// FredApps on #10462: Wrap Around on a layer past the canvas wraps around the far side of the
/// frame, the layer's: at 100 % a level-96 map samples x 12 from 32 px left, x 236 of the 256 px
/// layer, not x 108 as wrapping around the 128 px canvas would.
#[test]
fn displace_wraps_around_the_far_side_of_a_layer_past_the_canvas() {
    for smart in [false, true] {
        let mut s = crate::session();
        displace_map_document(&mut s, (8, 8), 0, 96.0, 96.0);
        coded_layer_document(&mut s, (256, 256), 8, photocraft_geom::Rect::new(0, 0, 256, 256));
        s.execute("image.canvasSize", json!({"width": 128, "height": 128, "anchor": "topLeft"})).unwrap();
        if smart {
            s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        }
        s.execute("filter.distort.displace", json!({"horizontal": 100, "vertical": 0, "fit": "stretch", "undefinedAreas": "wrap", "mapDocument": 0})).unwrap();
        assert_eq!(sampled_from(&s, 12, 64), (236, 64), "smart object: {smart}");
        assert_eq!(sampled_from(&s, 60, 64), (28, 64), "smart object: {smart}");
    }
}

/// Rows 400 px wide of `runs` (length, RGBA) on a 200 px canvas, which shows their middle.
fn wide_rows(runs: &[(i32, [f32; 4])]) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 8, "background": "transparent"})).unwrap();
    s.edit("rows", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let mut x = 0;
        for (len, color) in runs {
            surface.fill_rect(photocraft_geom::Rect::new(x, 0, x + len, 8), color);
            x += len;
        }
        Ok(())
    })
    .unwrap();
    s.execute("image.canvasSize", json!({"width": 200, "height": 8, "anchor": "center"})).unwrap();
    s
}

/// Staggers rightward and gives one row of the whole layer, or of its mask (one sample a pixel).
fn staggered(s: &mut Session, target: Value) -> Vec<Vec<f32>> {
    let mask = target == "mask";
    s.execute("filter.stylize.wind", json!({"method": "stagger", "direction": "fromLeft", "seed": 1, "target": target})).unwrap();
    let d = s.active().unwrap();
    let layer = d.doc.layer(d.active_layer.unwrap()).unwrap();
    let surface = if mask { &layer.mask.as_ref().unwrap().surface } else { layer.surface().unwrap() };
    surface.read_region(photocraft_geom::Rect::new(-100, 4, 300, 5)).chunks_exact(surface.channels()).map(<[f32]>::to_vec).collect()
}

const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
const WHITE: [f32; 4] = [1.0; 4];

/// #32458: Stagger turns the rows of the whole layer or mask, their pixels past the canvas too. The
/// dark run after the white bar is 190 px long, 90 px of it on the canvas. A selection keeps the turn
/// inside its bounds on a pixel layer; a smart filter turns the whole layer and shows it through.
#[test]
fn stagger_turns_the_layers_pixels_past_the_canvas() {
    let bar = [(190, BLACK), (20, WHITE), (190, BLACK)];
    let places = |row: &[Vec<f32>]| -> Vec<usize> { row.iter().enumerate().filter(|(_, px)| px[0] > 0.5).map(|(x, _)| x).collect() };
    for case in ["pixels", "smart object", "mask"] {
        let mut s = wide_rows(&bar);
        let mut target = json!("pixels");
        if case == "smart object" {
            s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        } else if case == "mask" {
            s.execute("layer.layerMask.hideAll", json!({})).unwrap();
            s.edit("mask", |doc, active| {
                let surface = &mut doc.layer_mut(active.unwrap()).unwrap().mask.as_mut().unwrap().surface;
                surface.fill_rect(photocraft_geom::Rect::new(90, 0, 110, 8), &[1.0]);
                Ok(())
            })
            .unwrap();
            target = json!("mask");
        }
        let white = places(&staggered(&mut s, target));
        assert_eq!(white.len(), 20, "{case}: {white:?}");
        assert!(white[0] > 190 + 100, "{case} moved by the whole layer's dark run: {white:?}");
    }
    for smart in [false, true] {
        let mut s = wide_rows(&bar);
        if smart {
            s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        }
        s.execute("select.rect", json!({"x": 40, "y": 0, "width": 120, "height": 8})).unwrap();
        let row = staggered(&mut s, json!("pixels"));
        assert!(row.iter().all(|px| px[3] > 0.5), "smart: {smart}, nothing turns clear");
        let white = places(&row);
        if smart {
            assert!(white.is_empty(), "the bar left the selection: {white:?}");
        } else {
            assert_eq!(white.len(), 20, "{white:?}");
            assert!(white[0] > 190 && white[19] < 260, "inside the selection: {white:?}");
        }
    }
}

/// #32458: a colour-only edit goes by the stored values of the channels it changes: with red
/// targeted by red alone, with transparency locked by every colour, a clear pixel's too.
#[test]
fn stagger_judges_a_colour_only_edit_by_the_stored_colours_it_changes() {
    let (red, green) = ([0.8, 0.2, 0.0, 1.0], [0.4, 0.8, 0.0, 1.0]);
    let row = staggered(&mut wide_rows(&[(200, red), (200, green)]), json!({"color": 0}));
    assert!(row[0][0] < 0.5 && row[250][0] > 0.7, "red falls, so it turns though the sum rises");
    assert!(row[0][1] < 0.3 && row[250][1] > 0.7, "green stays");
    let row = staggered(&mut wide_rows(&[(200, green), (200, red)]), json!({"color": 0}));
    assert!(row[..200].iter().all(|px| px[0] < 0.5) && row[200..].iter().all(|px| px[0] > 0.7), "red rises, so it stays though the sum falls");

    let mut s = wide_rows(&[(110, [0.0; 4]), (40, [1.0, 0.0, 0.0, 1.0]), (250, [0.0; 4])]);
    s.execute("layer.lockLayers", json!({"transparency": true})).unwrap();
    let row = staggered(&mut s, json!("pixels"));
    let shape: Vec<_> = row.iter().enumerate().filter(|(_, px)| px[3] > 0.5).collect();
    assert_eq!((shape.len(), shape[0].0), (40, 110), "the locked transparency stays");
    assert!(shape.iter().all(|(_, px)| px[0] < 0.1), "clear pixels' stored black turned in");
}

/// FredApps on #10462: at 0 % both ways Displace leaves the layer exactly as it was, bit for bit,
/// with a map far from its zero, at every depth and on a layer past the canvas too.
#[test]
fn displace_at_zero_scale_leaves_the_pixels_bit_for_bit() {
    for depth in [8, 16, 32] {
        for past_canvas in [false, true] {
            let mut s = crate::session();
            displace_map_document(&mut s, (8, 8), 4, 0.0, 255.0);
            coded_layer_document(&mut s, (256, 256), depth, photocraft_geom::Rect::new(16, 8, 240, 200));
            if past_canvas {
                s.execute("image.canvasSize", json!({"width": 128, "height": 128, "anchor": "topLeft"})).unwrap();
            }
            let layer = |s: &Session| {
                let d = s.active().unwrap();
                let surf = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap();
                let b = surf.content_bounds();
                (b, surf.read_region(b.union(&d.doc.bounds())))
            };
            let before = layer(&s);
            for fit in ["stretch", "tile"] {
                s.execute("filter.distort.displace", json!({"horizontal": 0, "vertical": 0, "fit": fit, "undefinedAreas": "wrap", "mapDocument": 0})).unwrap();
                assert!(layer(&s) == before, "{depth}-bit, past the canvas: {past_canvas}, {fit}: changed");
            }
        }
    }
}

/// Blur More shares Custom's convolution but not its measured whole-number division (#27886): a
/// corner sample of 7 still counts for half a level, which rounds up.
#[test]
fn blur_more_keeps_the_exact_division_of_its_matrix() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 5, "height": 5, "background": "black"})).unwrap();
    s.edit("dot", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surface.fill_rect(photocraft_geom::Rect::new(2, 2, 3, 3), &[7.0 / 255.0, 7.0 / 255.0, 7.0 / 255.0, 1.0]);
        Ok(())
    })
    .unwrap();
    s.execute("filter.blur.blurMore", json!({})).unwrap();
    let state = s.active().unwrap();
    let surface = state.doc.layer(state.active_layer.unwrap()).unwrap().surface().unwrap();
    let level = |x: i32, y: i32| (surface.pixel(x, y)[0] * 255.0).round();
    assert_eq!([level(1, 1), level(2, 1), level(2, 2)], [1.0; 3], "7, 14 and 14 fourteenths of a level");
}
