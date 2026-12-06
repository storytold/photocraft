//! #17641: ordinary Brush foreground follows Selected Areas alpha polarity, without changing
//! the channel's selection-strength storage or the other tools' colour rules.

use crate::Session;
use serde_json::{Value, json};

fn session(indicates: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 32, "background": "white"})).unwrap();
    s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
    s.execute("channel.options", json!({"channel": "Alpha 1", "indicates": indicates})).unwrap();
    s
}

fn params(x: f64, extra: &Value) -> Value {
    let mut p = json!({"points": [[x, 12.5]], "size": 7, "hardness": 1, "opacity": 1, "flow": 1});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    p
}

fn paint_and_load(indicates: &str, command: &str, extra: &Value) -> [f32; 3] {
    let mut s = session(indicates);
    for (gray, x) in [(0.0, 12.5), (1.0, 32.5)] {
        s.tools.foreground = [gray, gray, gray, 1.0];
        s.tools.background = [gray, gray, gray, 1.0];
        let p = params(x, extra);
        let live = crate::brush_cmds::LiveStroke::begin_with(&s, command, &p).unwrap();
        s.execute(command, p).unwrap();
        let doc = &s.active().unwrap().doc;
        assert_eq!(
            live.doc.channels[0].surface.read_region(doc.bounds()),
            doc.channels[0].surface.read_region(doc.bounds()),
            "live {command} matches committed paint"
        );
    }
    s.execute("select.loadSelection", json!({"channel": "Alpha 1"})).unwrap();
    let selection = s.active().unwrap().doc.selection.as_ref().unwrap();
    [selection.sample_channel(12, 12, 0), selection.sample_channel(32, 12, 0), selection.sample_channel(52, 12, 0)]
}

#[test]
fn ordinary_brush_and_live_preview_follow_the_alpha_display_polarity() {
    assert_eq!(paint_and_load("selected", "paint.stroke", &json!({})), [1.0, 0.0, 0.0], "black selects; white clears selection strength");
    assert_eq!(paint_and_load("masked", "paint.stroke", &json!({})), [0.0, 1.0, 0.0], "Masked Areas retains white selection strength");
}

/// Drive the real per-dab renderer, not just the transformed BrushSettings endpoints.
fn dynamics_stroke(depth: u32, fg: [f32; 4], bg: [f32; 4], pressure: f32, enabled: bool, per_tip: bool) -> f32 {
    dynamics_stroke_with_purity(depth, fg, bg, pressure, enabled, per_tip, 0.0)
}

fn dynamics_stroke_with_purity(depth: u32, fg: [f32; 4], bg: [f32; 4], pressure: f32, enabled: bool, per_tip: bool, purity: f32) -> f32 {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 64, "height": 32, "mode": "rgb", "depth": depth})).unwrap();
    s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
    s.execute("channel.options", json!({"channel": "Alpha 1", "indicates": "selected"})).unwrap();
    s.tools.foreground = fg;
    s.tools.background = bg;
    let p = params(
        12.5,
        &json!({
            "points": [[12.5, 12.5, pressure]], "size": 21, "seed": 5,
            "brush": {"shapeDynamics": {"enabled": false}, "pressureSize": false, "pressureOpacity": false,
                "transfer": {"enabled": false}, "colorDynamics": {"enabled": enabled, "perTip": per_tip, "purity": purity, "fgBg": {"control": "penPressure"}}}
        }),
    );
    let live = crate::brush_cmds::LiveStroke::begin(&s, &p).unwrap();
    s.execute("paint.stroke", p).unwrap();
    let doc = &s.active().unwrap().doc;
    assert_eq!(live.doc.channels[0].surface.read_region(doc.bounds()), doc.channels[0].surface.read_region(doc.bounds()));
    let raw = doc.channels[0].surface.sample_channel(12, 12, 0);
    s.execute("select.loadSelection", json!({"channel": "Alpha 1"})).unwrap();
    let loaded = s.active().unwrap().doc.selection.as_ref().map_or(0.0, |selection| selection.sample_channel(12, 12, 0));
    assert!((loaded - raw).abs() <= 0.5 / 255.0 + 8.0 * f32::EPSILON, "Load Selection preserves the painted strength");
    raw
}

#[test]
fn selected_alpha_inverts_after_nonlinear_purity_resolves_the_dab() {
    for depth in [8, 16, 32] {
        for per_tip in [false, true] {
            let black = [0.0, 0.0, 0.0, 1.0];
            assert_eq!(
                dynamics_stroke_with_purity(depth, black, black, 0.5, true, per_tip, 1.0),
                1.0,
                "saturating black still paints full selection: {depth}, {per_tip}"
            );
            for pressure in [0.25, 0.5, 0.75] {
                let actual = dynamics_stroke_with_purity(depth, [0.2, 0.2, 0.2, 1.0], [0.8, 0.8, 0.8, 1.0], pressure, true, per_tip, 1.0);
                // Purity saturates the resolved gray to red; invert its luma, not the inputs.
                let display = 0.2 * pressure + 0.8 * (1.0 - pressure);
                let expected = 1.0 - photocraft_color::convert::rgb_to_gray([display, 0.0, 0.0]);
                let tolerance = match depth {
                    8 => 2.0 / 255.0,
                    16 => 2.0 / 65535.0,
                    _ => 16.0 * f32::EPSILON,
                };
                assert!((actual - expected).abs() <= tolerance, "nonlinear mixed endpoints: {depth}, {per_tip}, {actual}, {expected}");
            }
        }
    }
}

#[test]
fn nonlinear_polarity_keeps_texture_dual_symmetry_and_live_smoothing_coverage() {
    for depth in [8, 16, 32] {
        for variant in [
            json!({"texture": {"enabled": true, "depth": 0.5}}),
            json!({"dualBrush": {"enabled": true, "size": 9}}),
            json!({"smoothing": {"enabled": true, "amount": 0.4, "catchUp": true, "catchUpOnEnd": true}}),
        ] {
            let mut planes = Vec::new();
            for purity in [0.0, 1.0] {
                let mut s = crate::session();
                s.execute("file.new", json!({"width": 64, "height": 32, "depth": depth})).unwrap();
                s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
                s.execute("channel.options", json!({"channel": "Alpha 1", "indicates": "selected"})).unwrap();
                s.execute("paint.setSymmetry", json!({"mode": "vertical", "center": [32, 16]})).unwrap();
                s.tools.foreground = [0.0, 0.0, 0.0, 1.0];
                s.tools.background = s.tools.foreground;
                let mut p = params(
                    12.5,
                    &json!({"points": [[12.5, 12.5, 0.5]], "size": 13, "seed": 5,
                    "brush": {"shapeDynamics": {"enabled": false}, "pressureSize": false, "pressureOpacity": false,
                        "colorDynamics": {"enabled": true, "purity": purity, "fgBg": {"control": "penPressure"}}}}),
                );
                p["brush"].as_object_mut().unwrap().extend(variant.as_object().unwrap().clone());
                let mut live = crate::brush_cmds::LiveStroke::begin(&s, &p).unwrap();
                live.push(&[photocraft_paint::StrokePoint::new(25.5, 16.5, 0.5)]).unwrap();
                p["points"] = json!([[12.5, 12.5, 0.5], [25.5, 16.5, 0.5]]);
                s.execute("paint.stroke", p).unwrap();
                let doc = &s.active().unwrap().doc;
                let plane = doc.channels[0].surface.read_region(doc.bounds());
                assert_eq!(live.doc.channels[0].surface.read_region(doc.bounds()), plane, "incremental live and one-shot: {variant}, {depth}");
                assert!(plane.iter().any(|&v| v > 0.0), "the stroke draws");
                planes.push(plane);
            }
            assert_eq!(planes[0], planes[1], "purity cannot change black's coverage: {variant}, {depth}");
        }
    }
}

#[test]
fn selected_alpha_polygon_fill_keeps_its_existing_static_color_path() {
    for enabled in [false, true] {
        let mut s = session("selected");
        s.tools.foreground = [0.0, 0.0, 0.0, 1.0];
        s.execute(
            "paint.stroke",
            json!({"points": [[8,8],[24,8],[24,24],[8,24]], "fill": true, "hardness": 1,
            "brush": {"colorDynamics": {"enabled": enabled, "purity": 1}}}),
        )
        .unwrap();
        assert_eq!(s.active().unwrap().doc.channels[0].surface.sample_channel(16, 16, 0), 1.0);
    }
}

#[test]
fn nonlinear_dynamic_polarity_excludes_other_tools_and_gray_targets() {
    for case in ["masked", "spot", "quickMask", "mask", "eraser", "clear", "pencil"] {
        let mut s = session(if case == "masked" { "masked" } else { "selected" });
        let mut p = params(
            12.5,
            &json!({"points": [[12.5,12.5,0.5]], "size": 21, "seed": 5,
            "brush": {"shapeDynamics": {"enabled": false}, "pressureSize": false, "pressureOpacity": false,
                "colorDynamics": {"enabled": true, "purity": 1, "fgBg": {"control": "penPressure"}}}}),
        );
        if case == "spot" {
            s.execute("channel.options", json!({"channel": "Alpha 1", "indicates": "spot"})).unwrap();
        }
        if case == "quickMask" {
            s.execute("channel.target", json!({"channel": "composite"})).unwrap();
            s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
            s.execute("channel.options", json!({"channel": "quickMask", "indicates": "selected"})).unwrap();
            p["target"] = json!("quickMask");
        }
        if case == "mask" {
            s.execute("channel.target", json!({"channel": "composite"})).unwrap();
            s.execute("layer.new.layer", json!({"name": "Paint"})).unwrap();
            s.execute("layer.layerMask.revealAll", json!({})).unwrap();
            p["target"] = json!("mask");
        }
        if case == "eraser" {
            p["erase"] = json!(true);
        }
        if case == "clear" {
            p["mode"] = json!("clear");
        }
        s.tools.foreground = [1.0; 4];
        s.tools.background = [1.0; 4];
        s.execute(if case == "pencil" { "paint.pencil" } else { "paint.stroke" }, p).unwrap();
        let st = s.active().unwrap();
        let surface = match case {
            "quickMask" => &st.doc.quick_mask.as_ref().unwrap().surface,
            "mask" => &st.doc.layer(st.active_layer.unwrap()).unwrap().mask.as_ref().unwrap().surface,
            _ => &st.doc.channels[0].surface,
        };
        // Existing Eraser projects its BG before mixing; all other excluded paths mix whites.
        let red = if case == "eraser" { 0.5 } else { 1.0 };
        let expected = photocraft_color::convert::rgb_to_gray([red, 0.0, 0.0]);
        assert!((surface.sample_channel(12, 12, 0) - expected).abs() <= 1.0 / 255.0, "unchanged {case}");
    }
}

#[test]
fn selected_alpha_color_dynamics_preserves_equal_black_and_white_endpoints() {
    for depth in [8, 16, 32] {
        for per_tip in [false, true] {
            for gray in [0.0, 1.0] {
                let color = [gray, gray, gray, 1.0];
                let actual = dynamics_stroke(depth, color, color, 0.5, true, per_tip);
                assert_eq!(actual, 1.0 - gray, "equal swatches stay equal: {depth}, {per_tip}, {gray}");
            }
        }
    }
}

#[test]
fn selected_alpha_color_dynamics_mixes_consistently_converted_endpoints() {
    for depth in [8, 16, 32] {
        for (fg, bg) in [([0.2, 0.2, 0.2, 1.0], [0.8, 0.8, 0.8, 1.0]), ([0.2, 0.7, 0.4, 1.0], [0.8, 0.15, 0.65, 1.0])] {
            // Disabled dynamics is the upstream measured RGB gray input oracle for each swatch.
            let foreground = dynamics_stroke(depth, fg, bg, 0.5, false, true);
            let background = dynamics_stroke(depth, bg, fg, 0.5, false, true);
            let tolerance = match depth {
                8 => 2.0 / 255.0,
                16 => 2.0 / 65535.0,
                _ => 16.0 * f32::EPSILON,
            };
            for per_tip in [false, true] {
                for pressure in [0.25, 0.5, 0.75] {
                    let actual = dynamics_stroke(depth, fg, bg, pressure, true, per_tip);
                    let expected = foreground * pressure + background * (1.0 - pressure);
                    assert!((actual - expected).abs() <= tolerance, "mix endpoint strengths once: {depth}, {per_tip}, {pressure}, {actual}, {expected}");
                }
            }
        }
    }
}

#[test]
fn selected_colour_paint_complements_masked_gray_after_input_conversion() {
    for depth in [8, 16, 32] {
        for color in [[0.2, 0.7, 0.4, 1.0], [0.8, 0.15, 0.65, 1.0], [0.33, 0.33, 0.33, 1.0]] {
            let mut levels = Vec::new();
            for indicates in ["masked", "selected"] {
                let mut s = crate::session();
                s.execute("file.new", json!({"width": 64, "height": 32, "mode": "rgb", "depth": depth, "background": "white"})).unwrap();
                s.execute("channel.new", json!({"name": "Alpha 1"})).unwrap();
                s.execute("channel.options", json!({"channel": "Alpha 1", "indicates": indicates})).unwrap();
                s.tools.foreground = color;
                let p = params(12.5, &json!({"seed": 5, "size": 21}));
                let live = crate::brush_cmds::LiveStroke::begin(&s, &p).unwrap();
                s.execute("paint.stroke", p).unwrap();
                let doc = &s.active().unwrap().doc;
                assert_eq!(live.doc.channels[0].surface.read_region(doc.bounds()), doc.channels[0].surface.read_region(doc.bounds()));
                let surface = &doc.channels[0].surface;
                let centre: Vec<_> = (10..=14).flat_map(|y| (10..=14).map(move |x| surface.sample_channel(x, y, 0))).collect();
                s.execute("select.loadSelection", json!({"channel": "Alpha 1"})).unwrap();
                let selection = s.active().unwrap().doc.selection.as_ref().unwrap();
                // Load Selection stores GRAY8 even for higher-depth channel planes.
                let loaded = (10..=14).flat_map(|y| (10..=14).map(move |x| selection.sample_channel(x, y, 0)));
                assert!(loaded.zip(&centre).all(|(loaded, raw)| (loaded - raw).abs() <= 0.5 / 255.0 + 8.0 * f32::EPSILON));
                if depth != 32 {
                    assert!(
                        centre.iter().all(|v| *v == centre[0]),
                        "flat upstream gray stays flat after polarity projection: {depth}, {indicates}, {color:?}, {centre:?}"
                    );
                }
                levels.push(centre);
            }
            let tolerance = match depth {
                8 => 1.0 / 255.0,
                16 => 1.0 / 65535.0,
                _ => 8.0 * f32::EPSILON,
            };
            for (&masked, &selected) in levels[0].iter().zip(&levels[1]) {
                assert!((masked + selected - 1.0).abs() <= tolerance, "one inversion of the converted gray: {depth}, {color:?}, {masked}, {selected}");
                if depth == 32 {
                    let raw_gray = photocraft_color::convert::rgb_to_gray([color[0], color[1], color[2]]);
                    assert!((masked - raw_gray).abs() <= tolerance, "F32 retains its earlier unquantized input path");
                }
            }
        }
    }
}

#[test]
fn alpha_display_options_preserve_stored_and_loaded_selection_strength() {
    let mut s = session("masked");
    s.execute("select.rect", json!({"x": 2, "y": 2, "width": 8, "height": 8})).unwrap();
    s.execute("select.saveSelection", json!({"channel": "Alpha 1", "operation": "replace"})).unwrap();
    let area = s.active().unwrap().doc.bounds();
    let before = s.active().unwrap().doc.channels[0].surface.read_region(area);
    let selected = s.active().unwrap().doc.selection.as_ref().unwrap().read_region(area);
    for indicates in ["selected", "selected", "masked"] {
        s.execute("channel.options", json!({"channel": "Alpha 1", "indicates": indicates})).unwrap();
        assert_eq!(s.active().unwrap().doc.channels[0].surface.read_region(area), before);
        assert_eq!(s.active().unwrap().doc.selection.as_ref().unwrap().read_region(area), selected);
        s.execute("select.loadSelection", json!({"channel": "Alpha 1"})).unwrap();
        assert_eq!(s.active().unwrap().doc.selection.as_ref().unwrap().read_region(area), selected);
    }
}

#[test]
fn other_brush_tool_paths_keep_their_existing_alpha_rules() {
    assert_eq!(paint_and_load("selected", "paint.stroke", &json!({"erase": true})), [1.0, 0.0, 0.0], "Eraser remains inverted once");
    for extra in [json!({"mode": "clear"}), json!({"mode": "clear", "erase": true})] {
        assert_eq!(paint_and_load("selected", "paint.stroke", &extra), [0.0, 1.0, 0.0], "Clear retains the background colour");
    }
    assert_eq!(paint_and_load("selected", "paint.pencil", &json!({})), [0.0, 1.0, 0.0], "Pencil retains its colour rule");

    let mut s = session("selected");
    s.execute("channel.options", json!({"channel": "Alpha 1", "indicates": "spot"})).unwrap();
    s.tools.foreground = [1.0; 4];
    s.execute("paint.stroke", params(12.5, &json!({}))).unwrap();
    assert_eq!(s.active().unwrap().doc.channels[0].surface.sample_channel(12, 12, 0), 1.0, "spot ink is unchanged");

    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    s.execute("select.editInQuickMaskMode", json!({"on": true})).unwrap();
    s.execute("channel.options", json!({"channel": "quickMask", "indicates": "selected"})).unwrap();
    s.execute("paint.stroke", params(12.5, &json!({}))).unwrap();
    assert_eq!(s.active().unwrap().doc.quick_mask.as_ref().unwrap().surface.sample_channel(12, 12, 0), 1.0, "Quick Mask retains its stored foreground rule");
}
