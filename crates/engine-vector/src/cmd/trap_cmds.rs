//! Image › Trap. Trapping is a CMYK prepress step (see `photocraft_algo::trap`). Photoshop requires
//! a flattened CMYK image; we trap the active pixel layer's inks over the canvas, or a Multichannel
//! document's ink channels. One history step.

use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{Document, LayerContent};
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

// Only a single layer was measured (#26678). Leave multiple layers and hidden groups alone.
fn check_visibility(st: &photocraft_engine_core::DocState) -> std::result::Result<(), String> {
    if let [layer] = st.doc.layers.as_slice()
        && st.active_layer == Some(layer.id)
        && !layer.is_group()
        && !layer.visible
    {
        return Err("The active layer is hidden".into());
    }
    Ok(())
}

/// The four process inks a Multichannel document converted from CMYK holds.
const PROCESS_INKS: [&str; 4] = ["Cyan", "Magenta", "Yellow", "Black"];

fn has_process_inks(doc: &Document) -> bool {
    doc.channels.iter().filter(|c| c.spot.is_some()).map(|c| c.name.as_str()).eq(PROCESS_INKS)
}

/// Trap runs on 8-bit CMYK and on 8-bit Multichannel made from CMYK (#26679); other
/// Multichannel documents were not measured and stay refused.
fn trappable(st: &photocraft_engine_core::DocState) -> std::result::Result<(), String> {
    let doc = &st.doc;
    match doc.mode {
        ColorMode::Cmyk | ColorMode::Multichannel if doc.depth != SampleType::U8 => Err("Trap needs an 8-bit image".into()),
        ColorMode::Cmyk => check_visibility(st),
        ColorMode::Multichannel if has_process_inks(doc) => Ok(()),
        _ => Err("Trap needs an 8-bit CMYK document (Image › Mode › CMYK Color)".into()),
    }
}

fn enabled(s: &Session) -> std::result::Result<(), String> {
    s.active().map_or(Err("no document".into()), trappable)
}

fn trap_inks(s: &mut Session, width: usize) -> Result<()> {
    s.edit("Trap", |doc, _| {
        let bounds = doc.bounds();
        if bounds.is_empty() {
            return Ok(());
        }
        // Canvas Size can grow the document after its conversion was checked. Per pixel: the
        // interleaved inks and their spread copies (4 B per ink each) and one scratch plane. Each
        // ink plane read below is dropped before the next one and before the spread copies.
        crate::allocation::check_dense(bounds, 8 * PROCESS_INKS.len() as u64 + 4, "Trap")?;
        let (w, h) = (bounds.width() as usize, bounds.height() as usize);
        let mut inks: Vec<_> = doc.channels.iter_mut().filter(|c| c.spot.is_some()).collect();
        let n = inks.len();
        // Exact sizes: a buffer that grows would hold more than the budget counts.
        let mut data = crate::allocation::filled(w * h * n, 0.0f32, "Trap")?;
        for (c, ink) in inks.iter().enumerate() {
            let plane = crate::allocation::read_region(&ink.surface, bounds, "Trap")?;
            for (v, &ink_value) in data.iter_mut().skip(c).step_by(n).zip(&plane) {
                *v = ink_value;
            }
        }
        photocraft_algo::trap::trap(&mut data, w, h, n, width);
        let mut plane = crate::allocation::filled(w * h, 0.0f32, "Trap")?;
        for (c, ink) in inks.iter_mut().enumerate() {
            for (ink_value, &v) in plane.iter_mut().zip(data.iter().skip(c).step_by(n)) {
                *ink_value = v;
            }
            ink.surface.write_region(bounds, &plane);
            // The write made tiles for the whole canvas; keep only those holding ink.
            ink.surface.prune();
        }
        Ok(())
    })
}

fn trap(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "image.trap";
    let width = p.get("width").and_then(Value::as_f64).unwrap_or(1.0).round().max(0.0) as usize;
    let st = s.active().ok_or(EngineError::NoDocument)?;
    trappable(st).map_err(|msg| EngineError::BadParams { cmd: cmd.into(), msg })?;
    if st.doc.mode == ColorMode::Multichannel {
        trap_inks(s, width)?;
        return Ok(json!({"trapped": true, "width": width}));
    }
    s.edit("Trap", |doc, active| {
        let id = active.ok_or(EngineError::NoDocument)?;
        crate::commands::check_pixels_unlocked(doc, id)?;
        let bounds = doc.bounds();
        let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
        let LayerContent::Raster(surf) = &mut l.content else {
            return Err(EngineError::BadParams {
                cmd: cmd.into(),
                msg: format!("Trap needs a pixel layer (active layer is {} {})", l.content.article(), l.content.kind_name()),
            });
        };
        if bounds.is_empty() {
            return Ok(());
        }
        let ch = surf.channels();
        let (w, h) = (bounds.width() as usize, bounds.height() as usize);
        let mut data = surf.read_region(bounds);
        photocraft_algo::trap::trap(&mut data, w, h, ch, width);
        surf.write_region(bounds, &data);
        Ok(())
    })?;
    Ok(json!({"trapped": true, "width": width}))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: "image.trap",
        label: "Trap…",
        menu: &["Image"],
        shortcut: None,
        params: r#"{width:px>=1=1} → {trapped,width}: spread inks at colour edges (8-bit CMYK, or Multichannel made from CMYK)"#,
        enabled,
        journal: true,
        run: |s, p| trap(s, p),
    }]
}

#[cfg(test)]
#[path = "trap_hidden_layer_tests.rs"]
mod hidden_layer_tests;

#[cfg(test)]
#[path = "trap_modes_tests.rs"]
mod modes_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_geom::Rect;

    /// Paints cyan | magenta halves on the active layer.
    pub(super) fn paint_halves(s: &mut Session) {
        s.edit("paint", |doc, active| {
            let id = active.unwrap();
            let fmt = doc.pixel_format();
            let l = doc.layer_mut(id).unwrap();
            if let LayerContent::Raster(surf) = &mut l.content {
                let ch = fmt.channels();
                let mut data = vec![0.0f32; 8 * 4 * ch];
                for y in 0..4 {
                    for x in 0..8 {
                        let px = &mut data[(y * 8 + x) * ch..][..ch];
                        if x < 4 {
                            px[0] = 1.0;
                        } else {
                            px[1] = 1.0;
                        }
                        if fmt.alpha {
                            px[ch - 1] = 1.0;
                        }
                    }
                }
                surf.write_region(Rect::new(0, 0, 8, 4), &data);
            }
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn traps_a_cmyk_document() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 4, "mode": "cmyk"})).unwrap();
        paint_halves(&mut s);

        let r = s.execute("image.trap", json!({"width": 2})).unwrap();
        assert_eq!(r["trapped"], true);
        // The seam now has overlapping inks.
        let st = s.active().unwrap();
        let id = st.active_layer.unwrap();
        if let LayerContent::Raster(surf) = &st.doc.layer(id).unwrap().content {
            let ch = surf.channels();
            let d = surf.read_region(Rect::new(0, 0, 8, 4));
            assert!(d[3 * ch + 1] > 0.5, "magenta trapped into the cyan edge");
            assert!(d[4 * ch] > 0.5, "cyan trapped into the magenta edge");
        }
        // One history step.
        assert_eq!(st.history.entries().last().map(|e| e.as_str()), Some("Trap"));
    }

    #[test]
    fn refuses_locked_layers() {
        // Lock All or the pixel lock, on the layer itself or on its group: Trap refuses, leaving the
        // pixels and the history as they were.
        for lock in [json!({"all": true}), json!({"pixels": true})] {
            for on_group in [false, true] {
                let mut s = crate::session();
                s.execute("file.new", json!({"width": 8, "height": 4, "mode": "cmyk"})).unwrap();
                s.execute("layer.new.layer", json!({})).unwrap();
                paint_halves(&mut s);
                let layer = s.active().unwrap().active_layer.unwrap();
                if on_group {
                    s.execute("layer.new.groupFromLayers", json!({})).unwrap();
                }
                s.execute("layer.lockLayers", lock.clone()).unwrap();
                s.execute("layer.select", json!({"layer": layer.0})).unwrap();
                let locks = s.active().unwrap().doc.effective_locks(layer);
                assert!(locks.all || locks.pixels, "the lock reaches the layer ({lock}, group: {on_group})");
                let steps = s.active().unwrap().history.past_len();
                let before = s.active().unwrap().doc.layer(layer).unwrap().surface().cloned();
                let r = s.execute("image.trap", json!({"width": 1}));
                assert!(r.is_err(), "trapped a layer locked with {lock} (group: {on_group}): {r:?}");
                let st = s.active().unwrap();
                assert_eq!(st.doc.layer(layer).unwrap().surface().cloned(), before, "{lock} group: {on_group}");
                assert_eq!(st.history.past_len(), steps, "{lock} group: {on_group}: no history step");
            }
        }
    }

    #[test]
    fn rejects_non_cmyk() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 4, "mode": "rgb"})).unwrap();
        assert!(s.execute("image.trap", json!({"width": 1})).is_err());
    }
}
