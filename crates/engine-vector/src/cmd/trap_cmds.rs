//! Image › Trap. Trapping is a CMYK prepress step (see `photocraft_algo::trap`). Photoshop traps
//! the flattened image, so a CMYK document of plain pixel layers is flattened first, in the same
//! history step ([`Layers`] names the stacks that are trapped in place instead);
//! a Multichannel document's ink channels are trapped as they are. One history step.

use photocraft_color::{ColorMode, SampleType};
use photocraft_doc::{BlendMode, Document, Layer, LayerContent, LayerId};
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::error::AutomationErrorCode;
use crate::{EngineError, Result, Session};

/// What Trap does with a CMYK document's layers before it traps (#26677).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layers {
    /// Traps the active pixel layer where it is: a lone Background, and the layer stacks that were
    /// not measured.
    InPlace,
    /// One layer shows: flattens to a Background without asking, whatever the layer's locks.
    Flatten,
    /// Several layers show: flattens only when the caller agreed (`flatten`), since that merges them.
    AskFlatten,
}

/// A layer that flattens as measured: pixels, blended normally, with no mask.
fn plain(layer: &Layer) -> bool {
    matches!(layer.content, LayerContent::Raster(_)) && layer.blend == BlendMode::Normal && layer.mask.is_none() && layer.vector_mask.is_none()
}

/// How `image.trap` treats the layers of `doc`. Not measured, so trapped in place as before: a
/// shown layer that is not a plain pixel layer (adjustment, type, shape or smart object layers,
/// masks, other blend modes, also on a group around it), and a hidden layer with content next to
/// a single shown one (a mask of a hidden layer or group counts as content: flattening would
/// delete it).
pub fn layers(doc: &Document) -> Layers {
    let walk = doc.walk();
    let (mut shown, mut hidden_content) = (0usize, false);
    for (path, _, layer) in &walk {
        let is_shown = doc.shown_at(path);
        if let Some(children) = layer.children() {
            let merges = layer.mask.is_some() || layer.vector_mask.is_some() || !matches!(layer.blend, BlendMode::PassThrough | BlendMode::Normal);
            if is_shown && merges && !children.is_empty() {
                return Layers::InPlace;
            }
            // A mask on a hidden group, or on an empty one, is not painted but is kept by Trap in place.
            hidden_content |= layer.mask.is_some() || layer.vector_mask.is_some();
        } else if is_shown {
            if !plain(layer) {
                return Layers::InPlace;
            }
            shown += 1;
        } else {
            hidden_content |= layer.mask.is_some() || layer.vector_mask.is_some() || layer.surface().is_none_or(|surface| surface.has_content());
        }
    }
    match shown {
        0 => Layers::InPlace,
        1 if hidden_content || (doc.layers.len() == 1 && doc.background().is_some()) => Layers::InPlace,
        1 => Layers::Flatten,
        _ => Layers::AskFlatten,
    }
}

/// Whether `image.trap` on the active document needs `flatten: true`, which the menu asks for
/// with "Flatten layers?" before it opens the Trap dialog.
pub fn asks_to_flatten(s: &Session) -> bool {
    s.active().is_some_and(|st| st.doc.mode == ColorMode::Cmyk && layers(&st.doc) == Layers::AskFlatten)
}

/// The refusal of a Trap that would flatten several visible layers without the caller's consent.
fn cancelled() -> EngineError {
    // A script has nobody to ask: as in Photoshop the question is answered with Cancel.
    EngineError::Automation {
        code: AutomationErrorCode::Cancelled,
        message: "Trap was cancelled: it flattens the layers first; pass `flatten: true` to allow that".into(),
    }
}

/// Whether `image.trap` with params `p` would be cancelled for want of `flatten: true`.
pub fn cancels(s: &Session, p: &Value) -> bool {
    s.active().is_some_and(|st| {
        trappable(st).is_ok()
            && st.doc.mode == ColorMode::Cmyk
            && layers(&st.doc) == Layers::AskFlatten
            && p.get("flatten").and_then(Value::as_bool) != Some(true)
    })
}

/// The spread in pixels that `p` asks for (default 1), rounded as Trap applies it.
fn width_of(p: &Value) -> usize {
    p.get("width").and_then(Value::as_f64).unwrap_or(1.0).round().max(0.0) as usize
}

/// The refusal of a width that rounds to zero: nothing would spread, and a flatten would still
/// replace transparency with paper.
fn zero_width() -> EngineError {
    EngineError::BadParams { cmd: "image.trap".into(), msg: "Trap needs a width of at least 1 px".into() }
}

/// The `admit` hook: a Trap with a width that rounds to zero, or one that needs `flatten: true`
/// and lacks it, is refused before a floating selection drops (which would commit the moved
/// pixels in a history step), so the refused call changes nothing.
pub(crate) fn admit(s: &Session, id: &str, p: &Value) -> Result<()> {
    if id != "image.trap" {
        return Ok(());
    }
    if s.active().is_some_and(|st| trappable(st).is_ok()) && width_of(p) == 0 {
        return Err(zero_width());
    }
    if cancels(s, p) { Err(cancelled()) } else { Ok(()) }
}

/// Whether Trap flattens the active document first, so the active layer and its locks don't matter.
pub fn flattens(s: &Session) -> bool {
    s.active().is_some_and(|st| st.doc.mode == ColorMode::Cmyk && layers(&st.doc) != Layers::InPlace)
}

/// Layer › Flatten Image inside Trap's own history step: one Background over white, hidden layers
/// and empty groups gone.
fn flatten(doc: &mut Document, active: &mut Option<LayerId>) -> Result<()> {
    let fmt = doc.pixel_format();
    crate::allocation::check_layer(doc.bounds(), fmt.bytes_per_pixel() as u64, "Trap")?;
    let mut background = Layer::raster("Background", fmt);
    background.locks.transparency = true;
    background.locks.position = true;
    if let Some(old) = doc.background().filter(|layer| layer.visible) {
        background.id = old.id;
    }
    *photocraft_engine_core::pixels_mut(&mut background)? = photocraft_compose::flatten_to_surface(doc, fmt, Some([1.0, 1.0, 1.0]));
    *active = Some(background.id);
    photocraft_engine_core::slice_cmds::keep_layer_slices(doc);
    doc.layers = vec![background].into();
    Ok(())
}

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
    let width = width_of(p);
    let st = s.active().ok_or(EngineError::NoDocument)?;
    trappable(st).map_err(|msg| EngineError::BadParams { cmd: cmd.into(), msg })?;
    // The `admit` hook refuses it before a floating selection drops; this covers a caller that skips it.
    if width == 0 {
        return Err(zero_width());
    }
    if st.doc.mode == ColorMode::Multichannel {
        trap_inks(s, width)?;
        return Ok(json!({"trapped": true, "width": width, "flattened": false}));
    }
    let flattening = match layers(&st.doc) {
        Layers::InPlace => false,
        Layers::Flatten => true,
        // The `admit` hook refuses it before a floating selection drops; this covers a caller that skips it.
        Layers::AskFlatten if cancels(s, p) => return Err(cancelled()),
        Layers::AskFlatten => true,
    };
    s.edit("Trap", |doc, active| {
        if flattening {
            flatten(doc, active)?;
        }
        let id = active.ok_or(EngineError::NoDocument)?;
        // Flattening made a new Background: the locks of the layers it replaced went with them.
        if !flattening {
            crate::commands::check_pixels_unlocked(doc, id)?;
        }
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
    Ok(json!({"trapped": true, "width": width, "flattened": flattening}))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: "image.trap",
        label: "Trap…",
        menu: &["Image"],
        shortcut: None,
        params: r#"{width:px>=1=1,flatten:bool=false} → {trapped,width,flattened}: spread inks at colour edges (8-bit CMYK, or Multichannel made from CMYK). A CMYK document of plain pixel layers is flattened first (flattened:true); with several visible layers that needs flatten:true, else the command fails as cancelled, before anything changes. A width under 0.5 is refused. Other layer stacks and Multichannel are trapped as they are"#,
        enabled,
        journal: true,
        run: |s, p| trap(s, p),
    }]
}

#[cfg(test)]
#[path = "trap_flatten_tests.rs"]
mod flatten_tests;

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
                // A blend mode keeps the stack trapped in place (#26677): the lock is what refuses.
                s.execute("layer.setProps", json!({"blend": "multiply"})).unwrap();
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
                // Not the cancelled "Flatten layers?" of a stack that flattens: the lock refuses it.
                let refused = matches!(&r, Err(e) if !matches!(e, EngineError::Automation { .. }));
                assert!(refused, "the lock refuses the layer locked with {lock} (group: {on_group}): {r:?}");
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
