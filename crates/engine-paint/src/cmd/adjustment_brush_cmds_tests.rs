//! Tests of `paint.adjustmentBrush`, the Adjustment Brush Tool's stroke (#12519). Reference
//! values measured in the reference application: a 100 px soft dab centred at (600, 450) on an
//! 1200 x 900 document.

use photocraft_doc::{Adjustment, ColorMode, LayerContent, SampleType};
use serde_json::{Value, json};

use super::adjustment_brush_cmds::{ADD_LAYER, ENTRIES, INDEXED_ALERT, NEW_LAYER_LABEL, NO_MASK_ERROR, STROKE_LABEL, enabled_in, starting_adjustment};
use crate::Session;

const CMD: &str = "paint.adjustmentBrush";

fn doc() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 1200, "height": 900, "background": "white"})).unwrap();
    s
}

fn dab(kind: &str) -> Value {
    json!({"kind": kind, "points": [[600, 450, 1.0]], "size": 100, "hardness": 0.0, "opacity": 1.0, "flow": 1.0})
}

fn active(s: &Session) -> &photocraft_doc::Layer {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap()
}

fn mask_at(s: &Session, x: i32, y: i32) -> f32 {
    active(s).mask.as_ref().expect("a layer mask").surface.sample_channel(x, y, 0) * 255.0
}

fn layer_count(s: &Session) -> usize {
    s.active().unwrap().doc.walk().len()
}

fn past(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

#[test]
fn first_stroke_makes_a_masked_adjustment_layer_in_one_history_state() {
    let mut s = doc();
    let before = (layer_count(&s), past(&s));
    let bg = s.active().unwrap().active_layer.unwrap();
    let r = s.execute(CMD, dab("levels")).unwrap();
    assert_eq!(r["created"], json!(true));
    assert_eq!(layer_count(&s), before.0 + 1);
    assert_eq!(past(&s), before.1 + 1, "one history state");
    let st = s.active().unwrap();
    assert_eq!(st.history.undo_label(), Some(NEW_LAYER_LABEL));
    let l = active(&s);
    assert_eq!(l.name, "Levels 1");
    assert!(matches!(l.content, LayerContent::Adjustment(Adjustment::Levels { .. })));
    assert_eq!((l.blend, l.opacity, l.clipped), (photocraft_doc::BlendMode::Normal, 1.0, false));
    // Directly above the Background.
    let order: Vec<_> = st.doc.layers.iter().map(|l| l.id).collect();
    assert_eq!(order, vec![bg, l.id]);
    // Black outside the dab, white at its centre.
    assert_eq!(mask_at(&s, 10, 10), 0.0);
    // (The soft tip's faint tail reaches ~85 px; the 8-bit dither is salted by the stroke's seed,
    // so a pixel inside the tail may round to 1 level.)
    assert_eq!(mask_at(&s, 700, 450), 0.0);
    assert!(mask_at(&s, 600, 450) >= 250.0, "centre {}", mask_at(&s, 600, 450));
    // The mask is the target, white over black.
    assert!(st.channel_view.target == crate::channel_cmds::ChannelTarget::LayerMask);
    assert_eq!((s.tools.foreground, s.tools.background), ([1.0, 1.0, 1.0, 1.0], [0.0, 0.0, 0.0, 1.0]));
}

#[test]
fn a_soft_dab_falls_off_like_the_reference() {
    let mut s = doc();
    s.execute(CMD, dab("levels")).unwrap();
    // The reference row: 550: 22, 570: 119, 590: 237, 600: 254, 620: 172, 640: 52, 660: 2, 670: 0.
    let row: Vec<f32> = [550, 570, 590, 600, 620, 640, 660, 670].iter().map(|&x| mask_at(&s, x, 450)).collect();
    for w in row[..4].windows(2) {
        assert!(w[0] <= w[1], "rises to the centre: {row:?}");
    }
    for w in row[3..].windows(2) {
        assert!(w[0] >= w[1], "falls off past it: {row:?}");
    }
    assert!(row[7] <= 3.0 && row[0] < 128.0 && row[3] > 240.0, "{row:?}");
}

/// A layer of the chosen kind without a mask takes no stroke, rather than a second adjustment above it (#31669);
/// another kind still makes its layer.
#[test]
fn a_maskless_layer_of_the_kind_gets_no_second_adjustment() {
    let mut s = doc();
    s.execute("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    s.execute("layer.layerMask.delete", json!({})).unwrap();
    let before = (layer_count(&s), past(&s), active(&s).id, s.tools.foreground, s.tools.background);
    for subtract in [false, true] {
        let mut p = dab("invert");
        p["subtract"] = json!(subtract);
        let e = s.execute(CMD, p).unwrap_err().to_string();
        assert!(e.contains(NO_MASK_ERROR), "{e}");
        assert_eq!((layer_count(&s), past(&s), active(&s).id, s.tools.foreground, s.tools.background), before);
        assert!(active(&s).mask.is_none());
    }
    let r = s.execute(CMD, dab("levels")).unwrap();
    assert_eq!((r["created"].clone(), layer_count(&s)), (json!(true), before.0 + 1));
}

#[test]
fn layer_names_count_per_label() {
    let mut s = doc();
    s.execute(CMD, dab("levels")).unwrap();
    s.execute(CMD, dab("blackWhite")).unwrap();
    assert_eq!(active(&s).name, "Black & White 1");
    s.execute("layer.select", json!({"layer": {"background": true}})).unwrap();
    s.execute(CMD, dab("levels")).unwrap();
    assert_eq!(active(&s).name, "Levels 2");
}

/// #31672: a stroke or an object never changes the mask of a hidden adjustment layer. Another kind still makes its own layer.
#[test]
fn a_hidden_adjustment_layers_mask_is_not_painted() {
    let mut s = doc();
    s.execute(CMD, dab("levels")).unwrap();
    s.execute("layer.setProps", json!({"visible": false})).unwrap();
    let before = (layer_count(&s), past(&s));
    for target in [json!({"points": [[200, 200]]}), json!({"point": [200, 200]}), json!({"rect": [100, 100, 300, 300]})] {
        let mut p = target.clone();
        p["kind"] = json!("levels");
        let e = s.execute(CMD, p).unwrap_err().to_string();
        assert!(e.contains("the target layer is hidden"), "{target}: {e}");
        assert_eq!((layer_count(&s), past(&s)), before, "{target}");
        assert_eq!(mask_at(&s, 200, 200), 0.0, "{target}");
    }
    assert_eq!(s.execute(CMD, dab("curves")).unwrap()["created"], json!(true));

    s.execute("edit.undo", json!({})).unwrap();
    s.execute("layer.setProps", json!({"visible": true})).unwrap();
    assert_eq!(s.execute(CMD, dab("levels")).unwrap()["created"], json!(false), "shown again, it paints");
}

#[test]
fn the_selection_becomes_the_mask_and_the_dab_is_not_clipped_to_it() {
    let mut s = doc();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 400, "height": 900})).unwrap();
    let before = past(&s);
    s.execute(CMD, json!({"kind": "curves", "points": [[400, 450, 1.0]], "size": 100, "hardness": 0.0})).unwrap();
    assert_eq!(past(&s), before + 1, "still one history state");
    assert!(s.active().unwrap().doc.selection.is_none(), "the selection is gone");
    assert_eq!(mask_at(&s, 100, 100), 255.0, "inside the selection");
    assert_eq!(mask_at(&s, 900, 100), 0.0, "outside it");
    // The dab reaches past the selection edge at x 400.
    assert!(mask_at(&s, 420, 450) > 100.0, "{}", mask_at(&s, 420, 450));
}

#[test]
fn inside_an_active_group_the_layer_goes_into_the_group() {
    let mut s = doc();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("layer.groupLayers", json!({})).unwrap();
    let group = s.active().unwrap().active_layer.unwrap();
    // An open group takes new layers, as Layer › New Adjustment Layer puts them.
    s.execute("layer.setExpanded", json!({"expanded": true})).unwrap();
    s.execute(CMD, dab("invert")).unwrap();
    let id = active(&s).id;
    let st = s.active().unwrap();
    let children = st.doc.layer(group).and_then(|g| g.children()).unwrap();
    assert!(children.iter().any(|l| l.id == id), "the new layer is inside the group");
}

#[test]
fn starting_values_are_read_back_from_the_new_layer() {
    let _seeds = super::adjustment_brush_clarity_grain_entries_tests::hold_seeds();
    for e in ENTRIES.iter().filter(|e| enabled_in(e.kind, ColorMode::Rgb, SampleType::U8)) {
        let mut s = doc();
        s.execute(CMD, dab(e.kind)).unwrap();
        let LayerContent::Adjustment(adj) = &active(&s).content else { panic!("{}: an adjustment layer", e.kind) };
        // The entry id and the layer's own label differ for "colorVibrance" (the Vibrance layer),
        // so that one entry pins the measured starting values instead of the two labels.
        let mut start = starting_adjustment(e.kind, ColorMode::Rgb, SampleType::U8).unwrap();
        // The seed is each layer's own (#25442).
        if let (Adjustment::Grain { seed: start, .. }, Adjustment::Grain { seed, .. }) = (&mut start, adj) {
            *start = *seed;
        }
        assert_eq!(*adj, start, "{}", e.kind);
        if e.kind != "colorVibrance" {
            assert_eq!(adj.label(), e.label, "{}", e.kind);
        } else {
            assert_eq!(*adj, Adjustment::Vibrance { vibrance: 100.0, saturation: 0.0, temperature: 0.0, tint: 0.0, use_legacy: false }, "{}", e.kind);
        }
    }
}

#[test]
fn starting_values_match_the_reference() {
    let close = |a: f32, b: f32| (a - b).abs() < 1e-3;
    let adj = |kind: &str| starting_adjustment(kind, ColorMode::Rgb, SampleType::U8).unwrap();
    let light = Adjustment::Light { exposure: 0.0, contrast: 25.0, highlights: 15.0, shadows: 15.0, whites: 10.0, blacks: -10.0 };
    assert_eq!(adj("light"), light);
    let Adjustment::Levels { master, .. } = adj("levels") else { panic!() };
    assert!(close(master.in_black * 255.0, 20.0) && close(master.in_white * 255.0, 220.0) && close(master.gamma, 1.0));
    assert!(close(master.out_black, 0.0) && close(master.out_white, 1.0));
    let Adjustment::Curves { master, .. } = adj("curves") else { panic!() };
    let pts: Vec<(f32, f32)> = master.iter().map(|p| (p.input * 255.0, p.output * 255.0)).collect();
    assert_eq!(pts.len(), 3);
    assert!(close(pts[1].0, 127.0) && close(pts[1].1, 191.0), "{pts:?}");
    assert_eq!(adj("exposure"), Adjustment::Exposure { exposure: 1.0, offset: 0.0, gamma: 1.0 });
    let Adjustment::HueSaturation { hue, saturation, lightness, colorize, .. } = adj("hueSaturation") else { panic!() };
    assert_eq!((hue, saturation, lightness, colorize), (0.0, 30.0, 0.0, false));
    let Adjustment::ColorBalance { shadows, midtones, highlights, preserve_luminosity } = adj("colorBalance") else { panic!() };
    assert_eq!((shadows, midtones, highlights, preserve_luminosity), ([0.0; 3], [20.0, -15.0, 15.0], [0.0; 3], true));
    assert_eq!(adj("blackWhite"), Adjustment::BlackWhite { weights: [40.0, 60.0, 40.0, 60.0, 20.0, 80.0], tint: None });
    let Adjustment::PhotoFilter { density, preserve_luminosity, .. } = adj("photoFilter") else { panic!() };
    assert!(close(density, 0.25) && preserve_luminosity);
    let Adjustment::ChannelMixer { matrix, monochrome, .. } = adj("channelMixer") else { panic!() };
    assert!(!monochrome);
    let want = [[0.8, 0.1, 0.1, 0.05], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]];
    assert!(matrix.iter().flatten().zip(want.iter().flatten()).all(|(a, b)| close(*a, *b)), "{matrix:?}");
    assert!(matches!(adj("colorLookup"), Adjustment::ColorLookup { lut: Some(_), .. }));
    let Adjustment::SelectiveColor { relative, adjustments } = adj("selectiveColor") else { panic!() };
    assert!(relative);
    assert_eq!(adjustments[0], [-20.0, 100.0, -60.0, 40.0]);
    assert_eq!(adj("invert"), Adjustment::Invert);
    assert_eq!(adj("posterize"), Adjustment::Posterize { levels: 4 });
    assert!(matches!(adj("threshold"), Adjustment::Threshold { level } if close(level * 255.0, 128.0)));
    let Adjustment::GradientMap { source: Some(source), reverse, dither, .. } = adj("gradientMap") else { panic!() };
    assert_eq!((source.stops, source.method.as_str(), reverse, dither), (vec![(0.0, [0.0; 3]), (1.0, [1.0; 3])], "smooth", false, false));
}

#[test]
fn a_later_stroke_paints_the_active_layers_mask() {
    let mut s = doc();
    s.execute(CMD, dab("levels")).unwrap();
    let (id, n, depth) = (active(&s).id, layer_count(&s), past(&s));
    assert_eq!(mask_at(&s, 900, 450), 0.0);
    let r = s.execute(CMD, json!({"kind": "levels", "points": [[900, 450, 1.0]], "size": 100, "hardness": 0.0})).unwrap();
    assert_eq!(r["created"], json!(false));
    assert_eq!((active(&s).id, layer_count(&s), past(&s)), (id, n, depth + 1), "no new layer, one more state");
    assert_eq!(s.active().unwrap().history.undo_label(), Some(STROKE_LABEL));
    assert!(mask_at(&s, 900, 450) >= 250.0);
}

#[test]
fn a_layer_made_by_new_adjustment_layer_takes_the_stroke_too() {
    let mut s = doc();
    s.execute("layer.newAdjustmentLayer.curves", json!({})).unwrap();
    let (id, n) = (active(&s).id, layer_count(&s));
    s.execute(CMD, dab("curves")).unwrap();
    assert_eq!((active(&s).id, layer_count(&s)), (id, n));
}

#[test]
fn another_kind_makes_a_new_layer_above_the_active_one() {
    let mut s = doc();
    s.execute(CMD, dab("levels")).unwrap();
    let first = active(&s).id;
    s.execute(CMD, dab("exposure")).unwrap();
    let st = s.active().unwrap();
    let order: Vec<_> = st.doc.layers.iter().map(|l| l.id).collect();
    assert_eq!(order.len(), 3);
    assert_eq!(order[1], first);
    assert_eq!(active(&s).name, "Exposure 1");
}

#[test]
fn subtract_paints_black_and_swaps_the_colours() {
    let mut s = doc();
    s.execute(CMD, json!({"kind": "levels", "points": [[600, 450], [800, 450]], "size": 100, "hardness": 1.0})).unwrap();
    assert!(mask_at(&s, 700, 450) >= 250.0);
    s.execute(CMD, json!({"kind": "levels", "subtract": true, "points": [[700, 450]], "size": 40, "hardness": 1.0})).unwrap();
    assert_eq!(mask_at(&s, 700, 450), 0.0);
    assert!(mask_at(&s, 610, 450) >= 250.0, "the rest stays");
    assert_eq!((s.tools.foreground, s.tools.background), ([0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0, 1.0]));
    s.execute(CMD, json!({"kind": "levels", "points": [[700, 450]], "size": 40, "hardness": 1.0})).unwrap();
    assert!(mask_at(&s, 700, 450) >= 250.0, "Add paints white again");
    assert_eq!(s.tools.foreground, [1.0, 1.0, 1.0, 1.0]);
}

/// `subtract` acts on an existing layer's mask only: a new layer, by a stroke or by an object, is painted white.
#[test]
fn subtract_does_not_empty_a_new_layers_mask() {
    for target in [json!({"points": [[600, 450]], "size": 100, "hardness": 1.0}), json!({"point": [600, 450]})] {
        let mut s = doc();
        let mut p = target.clone();
        p["kind"] = json!("levels");
        p["subtract"] = json!(true);
        let r = s.execute(CMD, p).unwrap();
        assert_eq!(r["created"], json!(true), "{target}");
        assert!(mask_at(&s, 600, 450) >= 250.0, "{target}");
        assert_eq!((s.tools.foreground, s.tools.background), ([1.0, 1.0, 1.0, 1.0], [0.0, 0.0, 0.0, 1.0]), "{target}");
    }
}

#[test]
fn entries_grey_out_per_mode_and_depth() {
    let off = |mode, depth| -> Vec<&str> { ENTRIES.iter().map(|e| e.kind).filter(|k| !enabled_in(k, mode, depth)).collect() };
    let with = |kinds: &[&'static str]| -> Vec<&'static str> { ENTRIES.iter().map(|e| e.kind).filter(|k| kinds.contains(k)).collect() };
    assert_eq!(off(ColorMode::Rgb, SampleType::U8), with(&[]));
    assert_eq!(off(ColorMode::Rgb, SampleType::U16), with(&[]));
    assert_eq!(off(ColorMode::Rgb, SampleType::F32), with(&["colorVibrance", "clarityDehaze", "grain", "invert", "posterize", "threshold", "gradientMap"]));
    assert_eq!(
        off(ColorMode::Grayscale, SampleType::U8),
        with(&[
            "colorVibrance",
            "clarityDehaze",
            "grain",
            "hueSaturation",
            "colorBalance",
            "blackWhite",
            "photoFilter",
            "channelMixer",
            "colorLookup",
            "selectiveColor"
        ])
    );
    assert_eq!(off(ColorMode::Cmyk, SampleType::U8), with(&["colorVibrance", "clarityDehaze", "grain", "exposure", "blackWhite"]));
    assert_eq!(
        off(ColorMode::Lab, SampleType::U8),
        with(&["colorVibrance", "clarityDehaze", "grain", "exposure", "blackWhite", "channelMixer", "selectiveColor"])
    );
}

#[test]
fn a_greyed_entry_is_refused_and_an_offered_one_works_in_other_modes() {
    for (mode, refused, works) in [
        ("image.mode.grayscale", "hueSaturation", "levels"),
        ("image.mode.cmyk", "exposure", "curves"),
        ("image.mode.lab", "channelMixer", "invert"),
        ("image.mode.bits32", "posterize", "exposure"),
        ("image.mode.bits16", "", "gradientMap"),
    ] {
        let mut s = doc();
        s.execute(mode, json!({})).unwrap();
        if !refused.is_empty() {
            let before = layer_count(&s);
            assert!(s.execute(CMD, dab(refused)).is_err(), "{mode}: {refused}");
            assert_eq!(layer_count(&s), before);
        }
        s.execute(CMD, dab(works)).unwrap_or_else(|e| panic!("{mode}: {works}: {e}"));
        assert!(matches!(active(&s).content, LayerContent::Adjustment(_)));
    }
}

#[test]
fn indexed_color_refuses_the_stroke_with_the_alert() {
    let mut s = doc();
    s.execute("image.mode.indexedColor", json!({})).unwrap();
    let (n, depth) = (layer_count(&s), past(&s));
    let e = s.execute(CMD, dab("levels")).unwrap_err().to_string();
    assert!(e.contains(INDEXED_ALERT), "{e}");
    assert_eq!((layer_count(&s), past(&s)), (n, depth), "nothing changes");
}

#[test]
fn bad_params_are_errors_not_panics() {
    let mut s = crate::session();
    assert!(s.execute(CMD, dab("levels")).is_err(), "no document");
    let mut s = doc();
    for p in [
        json!(null),
        json!([]),
        json!("levels"),
        json!({}),
        json!({"kind": "levels"}),
        json!({"kind": "levels", "points": []}),
        json!({"kind": "levels", "points": "x"}),
        json!({"kind": "levels", "points": [[f64::MAX, 1.0]]}),
        json!({"kind": "levels", "points": [[1e30, -1e30]]}),
        json!({"kind": "light", "points": [[10, 10]]}),
        json!({"kind": "grain", "points": "x"}),
        json!({"kind": "nope", "points": [[10, 10]]}),
        json!({"kind": 7, "points": [[10, 10]]}),
        json!({"kind": "levels", "subtract": "yes", "points": [[10, 10]]}),
        json!({"kind": "levels", "points": [[10, 10]], "size": -5}),
        json!({"kind": "levels", "points": [[10, 10]], "size": 1e12}),
        json!({"kind": "levels", "points": [[10, 10]], "zoom": -1}),
        json!({"kind": "levels", "points": [[10, 10]], "preset": "no such preset"}),
        json!({"kind": "levels", "points": [[10, 10]], "brush": {"size": "big"}}),
    ] {
        let _ = s.execute(CMD, p.clone());
    }
    for p in [json!({"kind": "grain", "points": "x"}), json!({"kind": "nope", "points": [[10, 10]]}), json!({"kind": "levels", "subtract": 1})] {
        let n = layer_count(&s);
        assert!(s.execute(CMD, p).is_err());
        assert_eq!(layer_count(&s), n, "a refused stroke leaves no layer behind");
    }
    // Painting off the canvas still makes the layer, with nothing painted.
    let mut s = doc();
    s.execute(CMD, json!({"kind": "levels", "points": [[-5000, -5000]]})).unwrap();
    assert_eq!(mask_at(&s, 0, 0), 0.0);
}

#[test]
fn add_new_adjustment_makes_an_unpainted_layer_even_of_the_active_kind() {
    let mut s = doc();
    s.execute(CMD, dab("posterize")).unwrap();
    let (layers, steps) = (layer_count(&s), past(&s));
    // As the tool's Subtract leaves them.
    s.execute("tools.setColors", json!({"foreground": "#000000", "background": "#ffffff"})).unwrap();
    s.execute(ADD_LAYER, json!({"kind": "posterize"})).unwrap();
    assert_eq!((layer_count(&s), past(&s)), (layers + 1, steps + 1), "one layer in one history state");
    assert_eq!(s.active().unwrap().history.undo_label(), Some("New Posterize Layer"));
    assert_eq!(active(&s).name, "Posterize 2");
    assert_eq!(mask_at(&s, 600, 450), 0.0, "nothing painted yet");
    assert_eq!(s.tools.foreground, [0.0, 0.0, 0.0, 1.0], "Subtract's colours stay");

    let first = active(&s).id;
    s.execute(CMD, dab("posterize")).unwrap();
    assert_eq!(active(&s).id, first, "the next stroke paints the new layer's mask");
    assert!(mask_at(&s, 600, 450) > 200.0);
}

/// With the composite targeted, Subtract's colours sit on the pixel pair; targeting the new mask must not swap them out.
#[test]
fn add_new_adjustment_keeps_subtracts_colours_when_the_composite_was_targeted() {
    let mut s = doc();
    s.execute(CMD, dab("posterize")).unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    assert!(!s.tools.mask_targeted, "the composite is the target");
    s.execute("tools.setColors", json!({"foreground": "#000000", "background": "#ffffff"})).unwrap();
    s.execute(ADD_LAYER, json!({"kind": "levels"})).unwrap();
    assert!(s.tools.mask_targeted, "the new mask is the target");
    assert_eq!((s.tools.foreground, s.tools.background), ([0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0, 1.0]), "Subtract stays");
}

/// A kind the document can't take is refused as the command is admitted, so a moved selection is not dropped.
#[test]
fn a_refused_add_new_adjustment_leaves_a_floating_selection_floating() {
    let mut s = doc();
    s.execute("select.rect", json!({"x": 4, "y": 4, "width": 8, "height": 8})).unwrap();
    s.execute("select.float", json!({"dx": 4, "dy": 0})).unwrap();
    let steps = past(&s);
    // Unknown, missing and not-a-string kinds.
    for p in [json!({"kind": "nope"}), json!({}), json!({"kind": 3})] {
        assert!(s.execute(ADD_LAYER, p).is_err());
        assert!(s.active().unwrap().floating.is_some(), "the piece still floats");
        assert_eq!(past(&s), steps, "no Move step");
    }
}

#[test]
fn add_new_adjustment_reveals_the_selection() {
    let mut s = doc();
    s.execute("select.rect", json!({"x": 100, "y": 100, "width": 300, "height": 300})).unwrap();
    s.execute(ADD_LAYER, json!({"kind": "threshold"})).unwrap();
    assert_eq!((mask_at(&s, 200, 200), mask_at(&s, 600, 450)), (255.0, 0.0));
}

#[test]
fn add_new_adjustment_refuses_what_the_document_cannot_take() {
    let mut s = doc();
    let before = (layer_count(&s), past(&s));
    for p in [json!({}), json!({"kind": 3}), json!({"kind": "nope"}), json!(null)] {
        assert!(s.execute(ADD_LAYER, p.clone()).is_err(), "{p}");
    }
    assert_eq!((layer_count(&s), past(&s)), before);
    s.execute("image.mode.grayscale", json!({})).unwrap();
    assert!(s.execute(ADD_LAYER, json!({"kind": "hueSaturation"})).is_err(), "greyed in Grayscale");
    let mut none = crate::session();
    assert!(none.execute(ADD_LAYER, json!({"kind": "levels"})).is_err(), "no document");
}

/// `color` paints an existing layer's mask in its grey and leaves the swatches alone; a new layer's stroke stays white
/// (#31172).
#[test]
fn a_named_colour_paints_only_an_existing_layers_mask() {
    let mut s = doc();
    let dab = |color: Value| json!({"kind": "levels", "color": color, "points": [[600, 450]], "size": 100, "hardness": 1.0});
    s.execute(CMD, dab(json!("#000000"))).unwrap();
    assert!(mask_at(&s, 600, 450) >= 250.0, "the stroke that makes the layer adds");
    let swatches = (s.tools.foreground, s.tools.background);
    // Red is a dark grey on a mask, not its red component's white.
    s.execute(CMD, dab(json!("#ff0000"))).unwrap();
    let red = mask_at(&s, 600, 450);
    assert!(red > 0.0 && red < 128.0, "{red}");
    assert_eq!((s.tools.foreground, s.tools.background), swatches);

    let grey_with = |key: &str, value: Value| {
        let mut p = dab(json!("#808080"));
        p[key] = value;
        p
    };
    let both = grey_with("subtract", json!(true));
    let (point, rect) = (grey_with("point", json!([600, 450])), grey_with("rect", json!([500, 350, 200, 200])));
    // A refused call leaves a moved floating selection floating: its drop would add a history state.
    s.execute("select.rect", json!({"x": 500, "y": 350, "width": 200, "height": 200})).unwrap();
    s.execute("select.float", json!({"target": "mask", "dx": 5})).unwrap();
    for refused in [both, point, rect, dab(json!("grey")), dab(json!(7)), dab(json!([0.5, 0.5]))] {
        let before = past(&s);
        assert!(s.execute(CMD, refused.clone()).is_err(), "{refused}");
        assert_eq!(past(&s), before);
    }
}
