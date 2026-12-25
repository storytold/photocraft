//! #26054: Image › Adjustments › Replace Color is unavailable on RGB 32-bit documents, hidden
//! pixel layers and multi-layer selections, stops with the empty-layer alert on an empty pixel
//! layer, and keeps working everywhere else it worked (including unmeasured cases).

use photocraft_color::ColorMode;
use serde_json::{Value, json};

use crate::Session;
use crate::adjust_cmds::{
    CHANNEL_MIXER_EMPTY, CHANNEL_MIXER_ID, COLOR_LOOKUP_EMPTY, COLOR_LOOKUP_ID, HUE_SATURATION_EMPTY, HUE_SATURATION_ID, REPLACE_COLOR_EMPTY, REPLACE_COLOR_ID,
    REPLACE_COLOR_UNAVAILABLE,
};

/// A 32 x 24 document with a white Background and a red pixel layer above it, active.
fn doc_at(depth: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24, "depth": depth, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    paint(&mut s, [1.0, 0.0, 0.0, 1.0]);
    s
}

/// Fills the whole active layer with `rgba` directly (with alpha 0, mimics an erased layer).
fn paint(s: &mut Session, rgba: [f32; 4]) {
    s.edit("paint", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let px = photocraft_raster::from_rgba(&surf.format(), rgba);
        surf.fill_rect(photocraft_geom::Rect::new(0, 0, 32, 24), &px);
        Ok(())
    })
    .unwrap();
}

fn steps(s: &Session) -> usize {
    s.active().unwrap().history.past_len()
}

fn params() -> Value {
    json!({"color": "#ff0000", "fuzziness": 80, "hue": 120})
}

fn pixel(s: &Session, x: i32, y: i32) -> [f32; 4] {
    let d = s.active().unwrap();
    d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y)
}

fn assert_refused(s: &mut Session, case: &str) {
    assert!(!s.is_enabled(REPLACE_COLOR_ID), "{case}: Replace Color is greyed");
    let before = steps(s);
    let err = s.execute(REPLACE_COLOR_ID, params()).unwrap_err().to_string();
    assert!(err.contains(REPLACE_COLOR_UNAVAILABLE), "{case}: {err}");
    assert_eq!(steps(s), before, "{case}: no history state");
}

fn assert_works(s: &mut Session, case: &str) {
    assert!(s.is_enabled(REPLACE_COLOR_ID), "{case}: Replace Color is available");
    let before = steps(s);
    s.execute(REPLACE_COLOR_ID, params()).unwrap_or_else(|e| panic!("{case}: {e}"));
    assert_eq!(steps(s), before + 1, "{case}: one history state");
}

#[test]
fn rgb_32_bit_document_refuses_replace_color() {
    let mut s = doc_at(32);
    assert_refused(&mut s, "RGB 32-bit");
}

#[test]
fn hidden_pixel_layer_refuses_replace_color() {
    let mut s = doc_at(8);
    let hidden_id = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.setProps", json!({"visible": false})).unwrap();
    assert_refused(&mut s, "hidden active pixel layer");

    // An explicit alpha-channel target while the active pixel layer is hidden stays available.
    s.execute("channel.new", json!({"name": "Alpha", "fill": "white"})).unwrap();
    s.execute("channel.target", json!({"channel": "composite"})).unwrap();
    assert!(s.disabled_reason_with(REPLACE_COLOR_ID, &json!({"target": {"channel": 0}})).is_none(), "explicit alpha target while active layer is hidden");

    // Naming the hidden layer while a visible pixel layer is active is also refused.
    s.execute("layer.new.layer", json!({})).unwrap();
    let visible_id = s.active().unwrap().active_layer.unwrap();
    paint(&mut s, [1.0, 0.0, 0.0, 1.0]);
    let reason = s.disabled_reason_with(REPLACE_COLOR_ID, &json!({"layer": hidden_id.0})).expect("named hidden layer is disabled");
    assert!(reason.contains(REPLACE_COLOR_UNAVAILABLE), "named hidden layer reason: {reason}");
    let mut named_hidden = params();
    named_hidden["layer"] = json!(hidden_id.0);
    let before = steps(&s);
    let err = s.execute(REPLACE_COLOR_ID, named_hidden).unwrap_err().to_string();
    assert!(err.contains(REPLACE_COLOR_UNAVAILABLE), "named hidden layer execute: {err}");
    assert_eq!(steps(&s), before, "named hidden layer: no history state");

    // Naming a visible pixel layer while a group is active stays enabled and succeeds.
    s.execute("layer.new.group", json!({})).unwrap();
    assert!(!s.is_enabled(REPLACE_COLOR_ID), "active group alone is disabled");
    assert!(s.disabled_reason_with(REPLACE_COLOR_ID, &json!({"layer": visible_id.0})).is_none(), "named visible pixel layer while group is active");
    let mut named_visible = params();
    named_visible["layer"] = json!(visible_id.0);
    let before = steps(&s);
    s.execute(REPLACE_COLOR_ID, named_visible).expect("named visible pixel layer executes");
    assert_eq!(steps(&s), before + 1, "named visible pixel layer adds one history state");
}

#[test]
fn multiple_selected_layers_refuse_replace_color() {
    let mut s = doc_at(8);
    s.execute("layer.new.layer", json!({})).unwrap();
    paint(&mut s, [0.0, 0.0, 1.0, 1.0]);
    s.execute("select.allLayers", json!({})).unwrap();
    assert!(s.active().unwrap().selected_layers().len() >= 2, "several layers selected");
    assert_refused(&mut s, "several layers selected");
}

#[test]
fn empty_and_erased_pixel_layers_stop_with_empty_layer_alert() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    assert!(s.is_enabled(REPLACE_COLOR_ID), "menu item stays enabled on an empty pixel layer");
    let before = steps(&s);
    let err = s.execute(REPLACE_COLOR_ID, params()).unwrap_err().to_string();
    assert!(err.contains(REPLACE_COLOR_EMPTY), "empty layer: {err}");
    assert_eq!(steps(&s), before, "empty layer adds no history state");

    // Erased pixels keep nonzero RGB bytes with alpha 0 and must still count as empty.
    paint(&mut s, [1.0, 0.0, 0.0, 0.0]);
    let before = steps(&s);
    let err = s.execute(REPLACE_COLOR_ID, params()).unwrap_err().to_string();
    assert!(err.contains(REPLACE_COLOR_EMPTY), "erased layer: {err}");
    assert_eq!(steps(&s), before, "erased layer adds no history state");

    // Painting visible pixels again lets Replace Color run.
    paint(&mut s, [1.0, 0.0, 0.0, 1.0]);
    assert_works(&mut s, "painted again");
}

#[test]
fn supported_modes_depths_locks_and_selections_keep_working() {
    for depth in [8, 16] {
        assert_works(&mut doc_at(depth), &format!("RGB {depth}-bit"));
    }
    for (mode_cmd, want_mode) in [("cmyk", ColorMode::Cmyk), ("lab", ColorMode::Lab), ("grayscale", ColorMode::Grayscale), ("indexedColor", ColorMode::Indexed)]
    {
        let mut s = doc_at(8);
        s.execute(&format!("image.mode.{mode_cmd}"), json!({})).unwrap();
        assert_works(&mut s, mode_cmd);
        assert_eq!(s.active().unwrap().doc.mode, want_mode, "{mode_cmd}: mode kept");
    }

    // Transparency-locked layer keeps working.
    let mut s = doc_at(8);
    s.execute("layer.setProps", json!({"locks": {"transparency": true}})).unwrap();
    assert_works(&mut s, "Lock transparent pixels");

    // Semi-transparent pixels: colour changes, alpha stays.
    let mut s = doc_at(8);
    paint(&mut s, [1.0, 0.0, 0.0, 0.5]);
    let before = pixel(&s, 8, 8);
    assert_works(&mut s, "semi-transparent pixels");
    let after = pixel(&s, 8, 8);
    assert!(after[1] > before[1] + 0.5, "semi-transparent colour shifted: {before:?} -> {after:?}");
    assert!((after[3] - before[3]).abs() < 1e-2, "semi-transparent alpha kept: {before:?} -> {after:?}");

    // Active selection: only pixels inside change.
    let mut s = doc_at(8);
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 16, "height": 24})).unwrap();
    let (in0, out0) = (pixel(&s, 4, 8), pixel(&s, 24, 8));
    assert_works(&mut s, "active selection");
    assert!(pixel(&s, 4, 8)[1] > in0[1] + 0.5, "inside selection changed");
    assert_eq!(pixel(&s, 24, 8), out0, "outside selection untouched");
}

#[test]
fn unmeasured_cases_keep_todays_behaviour() {
    // 32-bit Grayscale and Lab were not measured and keep working.
    for mode_cmd in ["grayscale", "lab"] {
        let mut s = doc_at(32);
        s.execute(&format!("image.mode.{mode_cmd}"), json!({})).unwrap();
        assert_works(&mut s, &format!("{mode_cmd} 32-bit"));
    }

    // Visible pixel layer inside a hidden group keeps working.
    let mut s = doc_at(8);
    let layer_id = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.new.groupFromLayers", json!({})).unwrap();
    s.execute("layer.setProps", json!({"visible": false})).unwrap();
    s.execute("layer.select", json!({"layer": layer_id.0})).unwrap();
    assert_works(&mut s, "visible pixel layer inside hidden group");

    // Hidden smart object keeps working.
    let mut s = doc_at(8);
    s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    s.execute("layer.setProps", json!({"visible": false})).unwrap();
    assert_works(&mut s, "hidden smart object");
}

#[test]
fn single_color_channel_targets_keep_todays_behaviour() {
    let mut s = doc_at(32);
    // Composite RGB 32-bit stays refused.
    assert_refused(&mut s, "RGB 32-bit composite");

    // Explicit single colour channel target bypasses the new composite refusals.
    let mut explicit = params();
    explicit["target"] = json!({"color": 0});
    assert!(s.disabled_reason_with(REPLACE_COLOR_ID, &explicit).is_none(), "explicit single color channel on RGB 32-bit is enabled");
    let before = steps(&s);
    let orig = pixel(&s, 8, 8);
    s.execute(REPLACE_COLOR_ID, explicit).expect("explicit single color channel succeeds on RGB 32-bit");
    assert_eq!(steps(&s), before + 1, "explicit single color channel adds one history state");
    let after = pixel(&s, 8, 8);
    assert!(after[0] < orig[0] - 0.5, "red channel shifted: {orig:?} -> {after:?}");
    assert_eq!(after[1], orig[1], "untargeted green channel kept");

    // Implicit Channels panel single colour channel selection also keeps prior behaviour.
    let mut panel = doc_at(32);
    panel.execute("channel.target", json!({"channel": "red"})).unwrap();
    assert_works(&mut panel, "Channels panel single color channel on RGB 32-bit");

    // Multi-color-channel target on RGB 32-bit still gets the composite refusal.
    let mut multi = params();
    multi["target"] = json!({"colors": [0, 1]});
    let reason = s.disabled_reason_with(REPLACE_COLOR_ID, &multi).expect("multi color channel on RGB 32-bit is disabled");
    assert!(reason.contains(REPLACE_COLOR_UNAVAILABLE), "multi color channel reason: {reason}");
    let before = steps(&s);
    let err = s.execute(REPLACE_COLOR_ID, multi).unwrap_err().to_string();
    assert!(err.contains(REPLACE_COLOR_UNAVAILABLE), "multi color channel execute: {err}");
    assert_eq!(steps(&s), before, "multi color channel refusal adds no history state");

    // Single colour channel on an empty layer also keeps prior behaviour (no empty-layer refusal).
    let mut empty = crate::session();
    empty.execute("file.new", json!({"width": 32, "height": 24, "background": "white"})).unwrap();
    empty.execute("layer.new.layer", json!({})).unwrap();
    empty.execute("channel.target", json!({"channel": "red"})).unwrap();
    assert_works(&mut empty, "single color channel on empty layer");
}

#[test]
fn alpha_less_tile_free_surface_agrees_between_visibility_check_and_edit() {
    // Non-empty canvas with an alpha-less tile-free opaque default: Replace Color edits the canvas rather than no-oping.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 32, "height": 24, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("alpha-less tile-free red layer", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = photocraft_color::PixelFormat { alpha: false, ..surf.format() };
        *surf = photocraft_raster::Surface::with_default(fmt, &[1.0, 0.0, 0.0]);
        assert!(surf.content_bounds().is_empty(), "fixture starts tile-free");
        Ok(())
    })
    .unwrap();
    let before_px = pixel(&s, 4, 4);
    assert_works(&mut s, "alpha-less tile-free layer on non-empty canvas");
    let after_px = pixel(&s, 4, 4);
    assert!(after_px[1] > before_px[1] + 0.5, "alpha-less tile-free canvas was actually edited: {before_px:?} -> {after_px:?}");

    // Tile-free opaque default with alpha (as large `file.new` white Backgrounds use) is also edited, not a no-op.
    let mut bg = crate::session();
    bg.execute("file.new", json!({"width": 32, "height": 24, "background": "white"})).unwrap();
    bg.edit("tile-free white default", |doc, _| {
        let surf = doc.layers[0].surface_mut().unwrap();
        let fmt = surf.format();
        *surf = photocraft_raster::Surface::with_default(fmt, &[1.0, 1.0, 1.0, 1.0]);
        assert!(surf.content_bounds().is_empty(), "fixture starts tile-free");
        Ok(())
    })
    .unwrap();
    let before_bg = pixel(&bg, 4, 4);
    let before_steps = steps(&bg);
    bg.execute(REPLACE_COLOR_ID, json!({"color": "#ffffff", "fuzziness": 80, "lightness": -50})).unwrap();
    assert_eq!(steps(&bg), before_steps + 1);
    let after_bg = pixel(&bg, 4, 4);
    assert!(after_bg[0] < before_bg[0] - 0.3, "tile-free opaque-default layer darkened: {before_bg:?} -> {after_bg:?}");

    // Alpha-less tile-free layer on an empty canvas stops with REPLACE_COLOR_EMPTY and records no history step.
    let mut empty_canvas = crate::session();
    empty_canvas.execute("file.new", json!({"width": 32, "height": 24, "background": "white"})).unwrap();
    empty_canvas.execute("layer.new.layer", json!({})).unwrap();
    empty_canvas
        .edit("empty canvas alpha-less tile-free", |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            let fmt = photocraft_color::PixelFormat { alpha: false, ..surf.format() };
            *surf = photocraft_raster::Surface::with_default(fmt, &[1.0, 0.0, 0.0]);
            doc.size.width = 0;
            doc.size.height = 0;
            Ok(())
        })
        .unwrap();
    let before = steps(&empty_canvas);
    let err = empty_canvas.execute(REPLACE_COLOR_ID, params()).unwrap_err().to_string();
    assert!(err.contains(REPLACE_COLOR_EMPTY), "alpha-less empty canvas: {err}");
    assert_eq!(steps(&empty_canvas), before, "alpha-less empty canvas adds no history step");

    // Other adjustments keep their unchanged behaviour on an opaque alpha-less tile-free layer:
    // shared `rgba_edit` callers (e.g. Shadows/Highlights) do not expand tile-free surfaces over
    // the canvas, and Invert / Levels keep their existing output.
    for (cmd, args) in [
        ("image.adjustments.shadowsHighlights", json!({"shadowAmount": 50})),
        ("image.adjustments.invert", json!({})),
        ("image.adjustments.levels", json!({"inBlack": 0, "inWhite": 255, "gamma": 2.0})),
    ] {
        let mut other = crate::session();
        other.execute("file.new", json!({"width": 32, "height": 24, "background": "white"})).unwrap();
        other.execute("layer.new.layer", json!({})).unwrap();
        other
            .edit("alpha-less tile-free red layer", |doc, active| {
                let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
                let fmt = photocraft_color::PixelFormat { alpha: false, ..surf.format() };
                *surf = photocraft_raster::Surface::with_default(fmt, &[1.0, 0.0, 0.0]);
                Ok(())
            })
            .unwrap();
        let before_px = pixel(&other, 4, 4);
        other.execute(cmd, args).unwrap();
        let active_id = other.active().unwrap().active_layer.unwrap();
        let surf = other.active().unwrap().doc.layer(active_id).unwrap().surface().unwrap();
        assert!(surf.content_bounds().is_empty(), "{cmd} must not expand a tile-free opaque-default surface over the canvas");
        assert_eq!(pixel(&other, 4, 4), before_px, "{cmd} keeps its prior output on a tile-free alpha-less layer");
    }

    // Single-colour-channel Replace Color targets (explicit and Channels-panel) also keep the
    // unchanged `rgba_edit` path without expanding tile-free opaque-default surfaces over canvas.
    for via_panel in [false, true] {
        let mut single = crate::session();
        single.execute("file.new", json!({"width": 32, "height": 24, "background": "white"})).unwrap();
        single.execute("layer.new.layer", json!({})).unwrap();
        single
            .edit("alpha-less tile-free red layer", |doc, active| {
                let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
                let fmt = photocraft_color::PixelFormat { alpha: false, ..surf.format() };
                *surf = photocraft_raster::Surface::with_default(fmt, &[1.0, 0.0, 0.0]);
                Ok(())
            })
            .unwrap();
        let before_px = pixel(&single, 4, 4);
        let mut p = params();
        if via_panel {
            single.execute("channel.target", json!({"channel": "red"})).unwrap();
        } else {
            p["target"] = json!({"color": 0});
        }
        single.execute(REPLACE_COLOR_ID, p).unwrap();
        let active_id = single.active().unwrap().active_layer.unwrap();
        let surf = single.active().unwrap().doc.layer(active_id).unwrap().surface().unwrap();
        assert!(surf.content_bounds().is_empty(), "via_panel={via_panel}: single-channel Replace Color must not expand tile-free surface over canvas");
        assert_eq!(pixel(&single, 4, 4), before_px, "via_panel={via_panel}: single-channel Replace Color keeps prior tile-free output");
    }

    // Sibling empty-layer guards (Hue/Saturation, Channel Mixer, Color Lookup) do not expand
    // tile-free alpha-less layers over the canvas and continue to stop with their empty-layer
    // alert without recording a history step.
    for (cmd, expected_alert) in [(HUE_SATURATION_ID, HUE_SATURATION_EMPTY), (CHANNEL_MIXER_ID, CHANNEL_MIXER_EMPTY), (COLOR_LOOKUP_ID, COLOR_LOOKUP_EMPTY)] {
        let mut sibling = crate::session();
        sibling.execute("file.new", json!({"width": 32, "height": 24, "background": "white"})).unwrap();
        sibling.execute("layer.new.layer", json!({})).unwrap();
        sibling
            .edit("alpha-less tile-free red layer", |doc, active| {
                let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
                let fmt = photocraft_color::PixelFormat { alpha: false, ..surf.format() };
                *surf = photocraft_raster::Surface::with_default(fmt, &[1.0, 0.0, 0.0]);
                Ok(())
            })
            .unwrap();
        let before = steps(&sibling);
        let err = sibling.execute(cmd, json!({})).unwrap_err().to_string();
        assert!(err.contains(expected_alert), "{cmd} on alpha-less tile-free layer: {err}");
        assert_eq!(steps(&sibling), before, "{cmd} refusal must add no history step");
    }
}

#[test]
fn empty_layer_refusal_preserves_pending_float_while_valid_drop_succeeds() {
    // Float active on Layer A; Replace Color naming empty Layer B refuses and restores the pending float.
    let mut s = doc_at(8);
    let layer_a = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    let empty_b = s.active().unwrap().active_layer.unwrap();
    s.execute("layer.select", json!({"layer": layer_a.0})).unwrap();
    s.execute("select.rect", json!({"x": 4, "y": 4, "width": 8, "height": 8})).unwrap();
    s.execute("select.float", json!({"dx": 2, "dy": 0})).unwrap();
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "selection is floating on layer A");
    let before = steps(&s);
    let before_px = pixel(&s, 6, 6);
    let mut on_b = params();
    on_b["layer"] = json!(empty_b.0);
    let err = s.execute(REPLACE_COLOR_ID, on_b).unwrap_err().to_string();
    assert!(err.contains(REPLACE_COLOR_EMPTY), "refused empty named layer: {err}");
    assert!(crate::float_cmds::floating(s.active().unwrap()).is_some(), "refused Replace Color must leave the pending float intact");
    assert_eq!(steps(&s), before, "refused Replace Color must not record a Move or Replace Color history step");
    assert_eq!(pixel(&s, 6, 6), before_px, "layer A stays unchanged");

    // Valid drop: all pixels of Layer A are in the float; Replace Color on Layer A drops them first and succeeds.
    let mut drop_ok = crate::session();
    drop_ok.execute("file.new", json!({"width": 32, "height": 24, "background": "white"})).unwrap();
    drop_ok.execute("layer.new.layer", json!({})).unwrap();
    drop_ok
        .edit("paint patch", |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            let px = photocraft_raster::from_rgba(&surf.format(), [1.0, 0.0, 0.0, 1.0]);
            surf.fill_rect(photocraft_geom::Rect::new(4, 4, 12, 12), &px);
            Ok(())
        })
        .unwrap();
    drop_ok.execute("select.rect", json!({"x": 4, "y": 4, "width": 8, "height": 8})).unwrap();
    drop_ok.execute("select.float", json!({"dx": 4, "dy": 0})).unwrap();
    assert!(crate::float_cmds::floating(drop_ok.active().unwrap()).is_some(), "all pixels lifted into float");
    drop_ok.execute(REPLACE_COLOR_ID, params()).expect("dropping the float makes the active layer non-empty so Replace Color succeeds");
    assert!(crate::float_cmds::floating(drop_ok.active().unwrap()).is_none(), "float committed before Replace Color");
    let shifted = pixel(&drop_ok, 10, 8);
    assert!(shifted[1] > 0.5, "dropped float pixels were shifted by Replace Color: {shifted:?}");
}
