//! Editing a Solid Color Fill is an undoable content edit, independent of its masks.

use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::{Fill, Layer, LayerContent};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, check_all_unlocked, cmyk_param, layer_param};
use crate::{EngineError, Result, Session};

pub const SET: &str = "layer.fill.solidColor.set";
/// Fills the space behind a layer with a colour, as a Solid Color fill layer below it (#19674).
pub const FILL_BEHIND: &str = "layer.fillBehind";

fn bad(msg: &str) -> EngineError {
    EngineError::BadParams { cmd: SET.into(), msg: msg.into() }
}

/// Parse an RGB picker value or a full colour in its stored model. A three-component RGB
/// value preserves alpha; opening the picker must not make a translucent fill opaque.
pub fn color_param(value: &Value, original: Color, mode: ColorMode, depth: SampleType) -> Result<Color> {
    let color = match value {
        Value::String(s) => {
            let h = s.strip_prefix('#').unwrap_or(s);
            let channel = |i: usize| h.get(i..i + 2).and_then(|v| u8::from_str_radix(v, 16).ok()).map(|v| f32::from(v) / 255.0);
            if h.len() != 6 && h.len() != 8 {
                return Err(bad("color must be #rrggbb or #rrggbbaa"));
            }
            let (Some(r), Some(g), Some(b)) = (channel(0), channel(2), channel(4)) else { return Err(bad("invalid hexadecimal color")) };
            let alpha = if h.len() == 8 { channel(6).ok_or_else(|| bad("invalid alpha"))? } else { original.alpha };
            Color::rgba(r, g, b, alpha).in_mode(mode)
        }
        Value::Array(a) if (3..=4).contains(&a.len()) => {
            let unit = |i: usize| a.get(i).and_then(Value::as_f64).filter(|v| (0.0..=1.0).contains(v)).map(|v| v as f32);
            let hdr = depth == SampleType::F32;
            let rgb = |i: usize| {
                if hdr { a.get(i).and_then(Value::as_f64).map(|v| v as f32).filter(|v| v.is_finite()) } else { unit(i) }
            };
            let (Some(r), Some(g), Some(b)) = (rgb(0), rgb(1), rgb(2)) else {
                return Err(bad(if hdr { "RGB components must be finite f32 numbers" } else { "RGB components must be finite numbers within 0..1" }));
            };
            let alpha = if a.len() == 4 { unit(3).ok_or_else(|| bad("alpha must be a finite number within 0..1"))? } else { original.alpha };
            Color::rgba(r, g, b, alpha).in_mode(mode)
        }
        Value::Object(_) => serde_json::from_value::<Color>(value.clone()).map_err(|_| bad("invalid stored Color"))?,
        _ => return Err(bad("color must be hexadecimal RGB, [r,g,b,a?], or a stored Color")),
    };
    if !color.c.iter().all(|v| v.is_finite()) || !color.alpha.is_finite() || !(0.0..=1.0).contains(&color.alpha) {
        return Err(bad("color must be finite and alpha within 0..1"));
    }
    Ok(color)
}

fn set(s: &mut Session, p: &Value) -> Result<Value> {
    if !p.is_object() {
        return Err(bad("params must be an object"));
    }
    let st = s.active().ok_or(EngineError::NoDocument)?;
    if let Some(document) = p.get("document")
        && document.as_u64() != Some(st.doc.id.0)
    {
        return Err(bad("the target document is no longer active"));
    }
    let id = layer_param(s, p)?;
    let layer = st.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    let LayerContent::Fill(Fill::Solid(original)) = layer.content else { return Err(bad("the target must be a Solid Color Fill layer")) };
    let mut color = color_param(p.get("color").ok_or_else(|| bad("color is required"))?, original, st.doc.mode, st.doc.depth)?;
    // The inks the colour was picked as: a CMYK document keeps them exactly (#8568).
    if let Some(k) = cmyk_param(SET, p, "cmyk")?
        && st.doc.mode == ColorMode::Cmyk
    {
        color = Color { mode: ColorMode::Cmyk, c: k, alpha: color.alpha };
    }
    if color != original {
        // A fill layer has no pixels of its own for Lock Image Pixels to hold (#27159).
        check_all_unlocked(&st.doc, id)?;
        // It includes Lock Transparent Pixels, though, so either one keeps the fill's opacity.
        let locks = st.doc.effective_locks(id);
        if (locks.transparency || locks.pixels) && color.alpha != original.alpha {
            return Err(bad("the layer's transparency is locked"));
        }
        s.edit("Modify Color Fill Layer", |doc, _| {
            let layer = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
            layer.content = LayerContent::Fill(Fill::Solid(color));
            Ok(())
        })?;
    }
    Ok(json!({"layer": id.0, "color": color}))
}

/// Adds a Solid Color fill layer named "Background N" directly below `layer` (default the
/// active layer), in one history step, and makes it the active layer. A fill layer covers the
/// whole canvas, so the cut-out above it shows the colour behind it. The colour defaults to the
/// foreground; `layer` stays untouched. Never goes under the Background layer (it lands above
/// it, as every "new layer below" does).
fn fill_behind(s: &mut Session, p: &Value) -> Result<Value> {
    if !p.is_object() {
        return Err(EngineError::BadParams { cmd: FILL_BEHIND.into(), msg: "params must be an object".into() });
    }
    let anchor = layer_param(s, p)?;
    let c = crate::cmd::color_param(FILL_BEHIND, p, "color", s.tools.foreground)?;
    let inks = match cmyk_param(FILL_BEHIND, p, "cmyk")? {
        Some(k) => Some(k),
        None if p.get("color").is_none_or(Value::is_null) => s.tools.picked_role_cmyk(0),
        None => s.tools.matching_cmyk([c[0], c[1], c[2]]),
    };
    let id = s.edit(FILL_HISTORY_NAME, |doc, active| {
        let fill = match inks {
            Some(k) if doc.mode == ColorMode::Cmyk => Fill::Solid(Color { mode: ColorMode::Cmyk, c: k, alpha: c[3] }),
            _ => Fill::Solid(Color::rgba(c[0], c[1], c[2], c[3])).in_mode(doc.mode),
        };
        if doc.layer(anchor).is_none() {
            return Err(EngineError::NoLayer(anchor));
        }
        let layer = Layer::new(doc.next_layer_name("Background"), LayerContent::Fill(fill));
        // Under a clipped anchor the fill would join the clipping mask and show only inside its base: it goes below the
        // base instead, so it stays the background of the whole clip group.
        // A frame's image places beside its frame (`insertion_path`), so the frame's clipping decides.
        let placed = doc.insertion_path(anchor).and_then(|path| doc.layer_at(&path)).map_or(anchor, |l| l.id);
        let below = if doc.layer(placed).is_some_and(|l| l.clipped) { crate::clip_group::base_of(doc, placed).unwrap_or(placed) } else { placed };
        let id = crate::layer_place::insert_new(doc, Some(below), layer, crate::layer_place::Place::Below);
        *active = Some(id);
        Ok(id)
    })?;
    Ok(json!({ "layer": id.0 }))
}

/// The history state [`FILL_BEHIND`] records.
const FILL_HISTORY_NAME: &str = "Background Solid Fill";

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: FILL_BEHIND,
            label: "Fill Behind",
            menu: &[],
            shortcut: None,
            params: r##"{"layer":id|name? (default active: the fill goes directly below it; below a clipped layer, below its clipping base),"color":"#rrggbb"|[r,g,b,a?]=foreground,"cmyk":[c,m,y,k]? (inks, each clamped to 0..1, the colour was picked as: only a CMYK document uses them; other modes take `color`)} → {layer}"##,
            enabled: |s| s.active().map(|_| ()).ok_or_else(|| "no document open".into()),
            run: fill_behind,
            journal: true,
        },
        CommandSpec {
            id: SET,
            label: "Solid Color…",
            menu: &[],
            shortcut: None,
            params: r##"{"layer":id|name? (default active),"document":id? (reject a stale dialog),"color":"#rrggbb"|"#rrggbbaa"|[r,g,b,a?]|{mode,c:[f32;4],alpha:f32},"cmyk":[c,m,y,k]? (inks 0..1 the colour was picked as: a CMYK document keeps exactly these)}; 32-bit RGB arrays accept finite f32 channels outside 0..1; alpha is 0..1 and is preserved when omitted; stored Color preserves its model and precision"##,
            enabled: |s| s.active().map(|_| ()).ok_or_else(|| "no document open".into()),
            run: set,
            journal: true,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_nonactive_solid_fill_can_be_edited() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        let id = s.execute("layer.newFillLayer.solidColor", json!({"color": "#000000"})).unwrap()["layer"].as_u64().unwrap();
        let name = s.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap().name.clone();
        s.execute("layer.new.layer", json!({"name": "Top"})).unwrap();
        assert_eq!(s.execute(SET, json!({"layer": name, "color": "#ff0000"})).unwrap()["layer"], id);
    }

    /// #8568: CMYK 50/50/50/100 entered for a Solid Color fill in a CMYK document stays exactly
    /// those inks, on creation and on edit, instead of what its sRGB stand-in converts back to
    /// through the document profile. RGB documents ignore the inks.
    #[test]
    fn cmyk_inks_survive_solid_color_fills_in_a_cmyk_document() {
        let inks = [0.5, 0.5, 0.5, 1.0];
        let hex = |k: [f32; 4]| {
            let [r, g, b] = photocraft_color::convert::cmyk_to_rgb(k).map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8);
            format!("#{r:02x}{g:02x}{b:02x}")
        };
        let stored = |s: &Session, id: u64| match s.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap().content {
            LayerContent::Fill(Fill::Solid(c)) => c,
            _ => panic!("not a solid fill"),
        };
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        s.execute("image.mode.cmyk", json!({})).unwrap();
        let id = s.execute("layer.newFillLayer.solidColor", json!({"color": hex(inks), "cmyk": inks})).unwrap()["layer"].as_u64().unwrap();
        assert_eq!(stored(&s, id), Color { mode: ColorMode::Cmyk, c: inks, alpha: 1.0 });
        // The sRGB stand-in alone does drift: that is what the inks prevent.
        let drifted = s.execute("layer.newFillLayer.solidColor", json!({"color": hex(inks)})).unwrap()["layer"].as_u64().unwrap();
        assert_ne!(stored(&s, drifted).c, inks);
        // Editing keeps the new inks too.
        let edit = [0.2, 0.3, 0.4, 0.5];
        s.execute(SET, json!({"layer": id, "color": hex(edit), "cmyk": edit})).unwrap();
        assert_eq!(stored(&s, id), Color { mode: ColorMode::Cmyk, c: edit, alpha: 1.0 });
        // A foreground picked as CMYK seeds a new fill with its inks, as fills do (#4196).
        s.execute("tools.setColors", json!({"foreground": hex(edit), "foregroundCmyk": edit})).unwrap();
        let seeded = s.execute("layer.newFillLayer.solidColor", json!({})).unwrap()["layer"].as_u64().unwrap();
        assert_eq!(stored(&s, seeded).c, edit);
        for bad in [json!([0.1, 0.2, 0.3]), json!("50,50,50,100"), json!([0.1, 0.2, 0.3, f64::NAN])] {
            assert!(s.execute("layer.newFillLayer.solidColor", json!({"cmyk": bad})).is_err(), "{bad}");
            assert!(s.execute(SET, json!({"layer": id, "color": "#000000", "cmyk": bad})).is_err(), "{bad}");
        }
        // An RGB document takes the colour, not the inks.
        let mut rgb = crate::session();
        rgb.execute("file.new", json!({"width": 8, "height": 8})).unwrap();
        let id = rgb.execute("layer.newFillLayer.solidColor", json!({"color": "#336699", "cmyk": inks})).unwrap()["layer"].as_u64().unwrap();
        assert_eq!(stored(&rgb, id).mode, ColorMode::Rgb);
    }

    #[test]
    fn edit_preserves_layer_and_masks_at_all_depths_and_undo_redo() {
        for depth in [8, 16, 32] {
            let mut s = crate::session();
            s.execute("file.new", json!({"width": 32, "height": 24, "depth": depth})).unwrap();
            let id = s.execute("layer.newFillLayer.solidColor", json!({"color": "#12345680"})).unwrap()["layer"].as_u64().unwrap();
            s.execute("layer.layerMask.revealAll", json!({})).unwrap();
            s.execute("layer.vectorMask.revealAll", json!({})).unwrap();
            let before = s.active().unwrap().doc.clone();
            let count = s.active().unwrap().history.entries().len();
            let color = Color { mode: ColorMode::Lab, c: [0.512345, 0.48, 0.6, 0.0], alpha: 0.345678 };
            s.execute(SET, json!({"layer": id, "color": color})).unwrap();
            let mut expected = (*before).clone();
            expected.layer_mut(photocraft_doc::LayerId(id)).unwrap().content = LayerContent::Fill(Fill::Solid(color));
            assert_eq!(*s.active().unwrap().doc, expected);
            assert_eq!(s.active().unwrap().history.entries().len(), count + 1);
            s.execute("edit.undo", json!({})).unwrap();
            assert_eq!(*s.active().unwrap().doc, *before);
            s.execute("edit.redo", json!({})).unwrap();
            assert_eq!(s.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap().content, LayerContent::Fill(Fill::Solid(color)));
            let count = s.active().unwrap().history.entries().len();
            s.execute(SET, json!({"color": color})).unwrap();
            assert_eq!(s.active().unwrap().history.entries().len(), count, "unchanged colour is not a history step");
            s.execute(SET, json!({"color": "#abcdef"})).unwrap();
            let LayerContent::Fill(Fill::Solid(changed)) = s.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap().content else { panic!() };
            assert_eq!(changed.alpha, color.alpha);
        }
    }

    #[test]
    fn bad_params_wrong_layer_and_stale_document_leave_history_untouched() {
        let mut s = crate::session();
        assert!(s.execute(SET, json!({"color": "#ffffff"})).is_err());
        s.execute("file.new", json!({"width": 2, "height": 2})).unwrap();
        let pixels = s.execute("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
        s.execute("layer.newFillLayer.solidColor", json!({})).unwrap();
        let before = s.active().unwrap().doc.clone();
        let count = s.active().unwrap().history.entries().len();
        for p in [
            json!({}),
            json!(null),
            json!({"color": true}),
            json!({"color": [1, "bad", 0]}),
            json!({"color": [1, 0, 0, 2]}),
            json!({"color": "#💥💥"}),
            json!({"layer": "bad", "color": "#ffffff"}),
            json!({"layer": pixels, "color": "#ffffff"}),
            json!({"layer": u64::MAX, "color": "#ffffff"}),
            json!({"document": u64::MAX, "color": "#ffffff"}),
        ] {
            assert!(s.execute(SET, p.clone()).is_err(), "{p}");
            assert!(std::sync::Arc::ptr_eq(&before, &s.active().unwrap().doc));
            assert_eq!(s.active().unwrap().history.entries().len(), count);
        }
    }

    #[test]
    fn edits_respect_layer_and_transparency_locks() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 2, "height": 2})).unwrap();
        s.execute("layer.newFillLayer.solidColor", json!({"color": "#12345680"})).unwrap();
        for locks in [json!({"all": true}), json!({"all": false, "pixels": true}), json!({"pixels": false, "transparency": true})] {
            s.execute("layer.setProps", json!({"locks": locks})).unwrap();
            let before = s.active().unwrap().doc.clone();
            assert!(s.execute(SET, json!({"color": "#abcdef00"})).is_err());
            assert!(std::sync::Arc::ptr_eq(&before, &s.active().unwrap().doc));
        }
        s.execute(SET, json!({"color": "#abcdef"})).unwrap();
        // Lock Image Pixels alone doesn't refuse another colour (#27159).
        s.execute("layer.setProps", json!({"locks": {"transparency": false, "pixels": true}})).unwrap();
        s.execute(SET, json!({"color": "#fedcba"})).unwrap();
    }

    #[test]
    fn rgb_picker_inputs_follow_document_mode_and_preserve_alpha() {
        for (mode_command, mode) in [(None, ColorMode::Rgb), (Some("image.mode.cmyk"), ColorMode::Cmyk), (Some("image.mode.lab"), ColorMode::Lab)] {
            let mut s = crate::session();
            s.execute("file.new", json!({"width": 8, "height": 8, "depth": 16})).unwrap();
            if let Some(cmd) = mode_command {
                s.execute(cmd, json!({})).unwrap();
            }
            let id = s.execute("layer.newFillLayer.solidColor", json!({"color": "#12345680"})).unwrap()["layer"].as_u64().unwrap();
            let original = match s.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap().content {
                LayerContent::Fill(Fill::Solid(c)) => c,
                _ => panic!(),
            };
            assert_eq!(s.active().unwrap().doc.mode, mode);
            let count = s.active().unwrap().history.entries().len();
            for (value, rgb) in [
                (json!("#336699"), Color::rgba(51.0 / 255.0, 102.0 / 255.0, 153.0 / 255.0, original.alpha)),
                (json!([0.25, 0.5, 0.75]), Color::rgba(0.25, 0.5, 0.75, original.alpha)),
            ] {
                let expected = rgb.in_mode(mode);
                let result = s.execute(SET, json!({"layer": id, "color": value})).unwrap();
                assert_eq!(serde_json::from_value::<Color>(result["color"].clone()).unwrap(), expected);
                let LayerContent::Fill(Fill::Solid(stored)) = s.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap().content else { panic!() };
                assert_eq!(stored, expected);
                assert_eq!(stored.alpha, original.alpha);
            }
            assert_eq!(s.active().unwrap().history.entries().len(), count + 2);
            // Reapplying the same RGB array is a no-op, including after mode conversion.
            let before_noop = s.active().unwrap().doc.clone();
            s.execute(SET, json!({"layer": id, "color": [0.25, 0.5, 0.75]})).unwrap();
            assert!(std::sync::Arc::ptr_eq(&before_noop, &s.active().unwrap().doc));
            assert_eq!(s.active().unwrap().history.entries().len(), count + 2);
            let expected = Color::rgba(0.25, 0.5, 0.75, 0.25).in_mode(mode);
            s.execute(SET, json!({"layer": id, "color": [0.25, 0.5, 0.75, 0.25]})).unwrap();
            let LayerContent::Fill(Fill::Solid(stored)) = s.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap().content else { panic!() };
            assert_eq!(stored, expected);
            s.execute("edit.undo", json!({})).unwrap();
            let LayerContent::Fill(Fill::Solid(stored)) = s.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap().content else { panic!() };
            assert_eq!(stored, Color::rgba(0.25, 0.5, 0.75, original.alpha).in_mode(mode));
            s.execute("edit.redo", json!({})).unwrap();
            let LayerContent::Fill(Fill::Solid(stored)) = s.active().unwrap().doc.layer(photocraft_doc::LayerId(id)).unwrap().content else { panic!() };
            assert_eq!(stored, expected);
        }
    }

    #[test]
    fn stored_colour_remains_exact_without_rgb_conversion_or_extra_history() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
        s.execute("image.mode.cmyk", json!({})).unwrap();
        s.execute("layer.newFillLayer.solidColor", json!({})).unwrap();
        let imported = Color { mode: ColorMode::Lab, c: [0.5123457, 0.4987654, 0.5678912, 0.0], alpha: 0.3456789 };
        s.execute(SET, json!({"color": imported})).unwrap();
        let before = s.active().unwrap().doc.clone();
        let count = s.active().unwrap().history.entries().len();
        let result = s.execute(SET, json!({"color": imported})).unwrap();
        assert_eq!(serde_json::from_value::<Color>(result["color"].clone()).unwrap(), imported);
        assert!(std::sync::Arc::ptr_eq(&before, &s.active().unwrap().doc));
        assert_eq!(s.active().unwrap().history.entries().len(), count);
    }

    #[test]
    fn invalid_rgb_components_leave_document_and_history_unchanged() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 4, "height": 4})).unwrap();
        s.execute("layer.newFillLayer.solidColor", json!({})).unwrap();
        let before = s.active().unwrap().doc.clone();
        let count = s.active().unwrap().history.entries().len();
        for color in [
            json!([5.0, 0.0, 0.0]),
            json!([-0.01, 0.0, 0.0]),
            json!([1.00000000000001_f64, 0.0, 0.0]),
            json!([0.0, 0.0, 0.0, -0.1]),
            json!([0.0, 0.0, 0.0, 1.1]),
            json!([1e300, 0.0, 0.0]),
            json!(["NaN", 0.0, 0.0]),
            json!(["Infinity", 0.0, 0.0]),
            json!([null, 0.0, 0.0]),
            json!([0.0, 0.0]),
            json!([0.0, 0.0, 0.0, 0.0, 0.0]),
        ] {
            let err = s.execute(SET, json!({"color": color})).unwrap_err();
            assert!(matches!(err, EngineError::BadParams { .. }), "{err}");
            assert!(std::sync::Arc::ptr_eq(&before, &s.active().unwrap().doc));
            assert_eq!(s.active().unwrap().history.entries().len(), count);
        }
        // Stored non-RGB colours are not subject to the RGB picker component limits.
        let wide = Color { mode: ColorMode::Lab, c: [1.1, -0.1, 0.6, 0.0], alpha: 0.75 };
        s.execute(SET, json!({"color": wide})).unwrap();
        let active = s.active().unwrap().active_layer.unwrap();
        let LayerContent::Fill(Fill::Solid(stored)) = s.active().unwrap().doc.layer(active).unwrap().content else { panic!() };
        assert_eq!(stored, wide);
    }
}
