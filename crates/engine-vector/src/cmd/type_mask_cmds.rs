//! `type.createSelection`: the Horizontal and Vertical Type Mask tools' result. Typed text
//! becomes a selection in the shape of its glyphs (their anti-aliased coverage) instead of a
//! type layer, as Photoshop's Type Mask tools do.
//!
//! The tools edit a temporary type layer in one coalesced history step and commit with
//! `{"layer": id, "removeLayer": true}`, so the whole session is one undo step that leaves no
//! layer behind. Scripts can skip the layer and pass `type.create`'s keys directly, except the keys of a fit
//! (`fitWidth`, `fitBox`, `maxSize`, `minSize`), which are refused: the selection takes the size it is given.
//!
//! The Type tool's commit of horizontal point text in Indexed Color and Bitmap documents runs it
//! too, with `fillGlyphs` (#17918): the hard-edged glyphs are also painted into the document's
//! image layer with the text colour (the nearest palette entry in Indexed Color), clipped by the
//! earlier selection, in the same "New Type Layer" step.

use photocraft_algo::selection::{self as sel, SelectionMode};
use photocraft_color::{BlendMode, ColorMode};
use photocraft_doc::text::{AntiAlias, Orientation, TextShape};
use photocraft_doc::{Document, LayerContent, LayerId, TextLayer};
use photocraft_engine_core::pixel_fill::{Blend, Source, blend_into, keep_in_color_table};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

const CMD: &str = "type.createSelection";
/// What an allocation failure names: the buffers are no longer bounded by the canvas.
const PURPOSE: &str = "the Type Mask selection";
/// The history state of a committed Type Mask, named after its tool as the reference application
/// names it (#12071, #13097). The tools' working layer is relabelled to it as soon as it is made, so
/// typing never lists New Type Layer.
pub const TYPE_MASK_LABEL: &str = "Type Mask Tool";

fn bad(msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: CMD.into(), msg: msg.into() }
}

fn has_doc(s: &Session) -> std::result::Result<(), String> {
    s.active().map(|_| ()).ok_or_else(|| "no document open".into())
}

fn antialias(p: &Value) -> Result<Option<AntiAlias>> {
    Ok(match p.get("antialias") {
        None => None,
        Some(v) => Some(match v.as_str() {
            Some("none") => AntiAlias::None,
            Some("sharp") => AntiAlias::Sharp,
            Some("crisp") => AntiAlias::Crisp,
            Some("strong") => AntiAlias::Strong,
            Some("smooth") => AntiAlias::Smooth,
            _ => return Err(bad("antialias must be none, sharp, crisp, strong or smooth")),
        }),
    })
}

/// The glyphs over their rendered bounds, including their off-canvas coverage (#12074).
/// The text colour's alpha does not thin the outline: every run renders opaque.
fn glyph_pixels(doc: &Document, t: &TextLayer) -> Result<(Vec<[f32; 4]>, Rect)> {
    let mut t = t.clone();
    for r in &mut t.runs {
        r.style.color.alpha = 1.0;
    }
    let mut eng = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
    let surface = eng.render(&t, doc.resolution_dpi, doc.pixel_format()).1.surface;
    let area = surface.content_bounds();
    if area.is_empty() {
        return Ok((Vec::new(), Rect::EMPTY));
    }
    // No longer bounded by the canvas: a very large text must fail as an error, not abort.
    let len = (area.width() as usize).checked_mul(area.height() as usize).ok_or_else(|| crate::allocation::error(PURPOSE, "requested size overflowed"))?;
    let mut px = crate::allocation::filled(len, [0.0f32; 4], PURPOSE)?;
    surface.read_rgba_into(area, &mut px);
    Ok((px, area))
}

/// Make the selection and the paint agree on hard edges, including translucent COLR glyphs.
fn glyph_coverage(pixels: &mut [[f32; 4]], hard_edges: bool) -> impl Iterator<Item = f32> + '_ {
    pixels.iter_mut().map(move |[_, _, _, alpha]| {
        if hard_edges {
            *alpha = if *alpha >= 0.5 { 1.0 } else { 0.0 };
        }
        *alpha
    })
}

/// Fill the existing image only where both the glyphs and the previous selection allow it.
fn fill_glyphs(doc: &mut Document, target: LayerId, text_area: Rect, mut pixels: Vec<[f32; 4]>) -> Result<()> {
    let selection = doc.selection.clone();
    let mut area = text_area.intersect(&doc.bounds());
    if let Some(mask) = &selection {
        area = area.intersect(&mask.content_bounds());
    }
    if area.is_empty() {
        return Ok(());
    }
    // Bitmap glyphs were rendered in the document's grey format. Snap their colour before
    // blending so neither the source nor the thresholded coverage can write intermediate values.
    if doc.mode == ColorMode::Bitmap {
        for [r, g, b, _] in &mut pixels {
            let gray = if *r >= 0.5 { 1.0 } else { 0.0 };
            *r = gray;
            *g = gray;
            *b = gray;
        }
    }
    let mut palette = doc.color_table.clone().filter(|table| doc.mode == ColorMode::Indexed && !table.colors.is_empty());
    // A transparent entry cannot represent opaque glyph pixels when the Indexed PSD is saved.
    if let Some(table) = &mut palette
        && let Some(index) = table.transparent.take().map(usize::from)
        && index < table.colors.len()
    {
        table.colors.remove(index);
        if table.colors.is_empty() {
            return Ok(());
        }
    }
    let (surface, keep_alpha) = crate::channel_cmds::target_surface(doc, Some(target), &Value::Null)?;
    let before = palette.as_ref().map(|_| surface.clone());
    let source = Source::Pixels(text_area, pixels);
    let blend = Blend { mode: BlendMode::Normal, opacity: 1.0, keep_alpha, restore: false, threshold: true, mask_target: false, opacity_steps: false };
    blend_into(surface, area, &source, selection.as_ref(), blend)?;
    if let (Some(table), Some(before)) = (palette, before) {
        keep_in_color_table(&table, &before, surface, area, keep_alpha);
    }
    Ok(())
}

/// A failed combine: an unreadable scratch tile is not a shortage of memory.
fn selection_error(e: photocraft_raster::AllocationError) -> EngineError {
    match e {
        photocraft_raster::AllocationError::ScratchRead(detail) => {
            EngineError::Other(format!("the earlier selection could not be read from the scratch file ({detail}); the document was not changed"))
        }
        e => crate::allocation::error(PURPOSE, &e.to_string()),
    }
}

fn create_selection(s: &mut Session, p: &Value) -> Result<Value> {
    crate::type_cmds::refuse_fit(p).map_err(bad)?;
    let mode = match p.get("operation").map(|v| v.as_str()) {
        None | Some(Some("new" | "replace")) => SelectionMode::Replace,
        Some(Some("add")) => SelectionMode::Add,
        Some(Some("subtract")) => SelectionMode::Subtract,
        Some(Some("intersect")) => SelectionMode::Intersect,
        _ => return Err(bad("operation must be new, add, subtract or intersect")),
    };
    let aa = antialias(p)?;
    let remove = match p.get("removeLayer") {
        None => false,
        Some(v) => v.as_bool().ok_or_else(|| bad("removeLayer must be true or false"))?,
    };
    let fill = match p.get("fillGlyphs") {
        None => false,
        Some(v) => v.as_bool().ok_or_else(|| bad("fillGlyphs must be true or false"))?,
    };
    let fill_inks = match p.get("fillInks") {
        None => false,
        Some(v) => v.as_bool().ok_or_else(|| bad("fillInks must be true or false"))?,
    };
    let doc = s.active().ok_or(EngineError::NoDocument)?.doc.clone();
    let layer = crate::commands::explicit_layer(s, p)?;
    if remove && layer.is_none() {
        return Err(bad("removeLayer needs a layer"));
    }
    // The Type tool's commit in a Multichannel document (#17919): the same glyphs are also printed
    // into the active inks. The channels are named before anything changes.
    let inks = if fill_inks {
        let st = s.active().ok_or(EngineError::NoDocument)?;
        Some(
            photocraft_engine_core::multichannel_cmds::active_inks(st, layer)
                .ok_or_else(|| bad("fillInks needs an 8-bit Multichannel document whose targeted channel is the composite or one ink"))?,
        )
    } else {
        None
    };
    let mut t = match layer {
        Some(id) => match &doc.layer(id).ok_or(EngineError::NoLayer(id))?.content {
            LayerContent::Text(t) => t.clone(),
            _ => return Err(bad(format!("layer {} is not a type layer", id.0))),
        },
        None => crate::type_cmds::new_text_layer(s, p, CMD)?,
    };
    // Only horizontal point text prints into the inks (the Type tool checks `commits_as_ink_fill`); paragraph and
    // vertical text keep today's behaviour, so a direct call is refused before anything changes.
    if fill_inks && !(matches!(t.shape, TextShape::Point) && t.orientation == Orientation::Horizontal) {
        return Err(bad("fillInks needs horizontal point text"));
    }
    if let Some(aa) = aa {
        t.antialias = aa;
    }
    if fill && !(remove && mode == SelectionMode::Replace && crate::type_cmds::commits_as_selection(doc.mode, &t)) {
        return Err(bad("fillGlyphs requires replacing the selection from a horizontal point Type layer in Indexed Color or Bitmap and removing that layer"));
    }
    // Count every raster before checking whether the sole image can be painted. When it
    // cannot, keep the existing selection-only commit and remove the working layer as usual.
    let target = if fill {
        let layers = doc.walk();
        let mut images = layers.iter().filter(|(_, _, layer)| matches!(layer.content, LayerContent::Raster(_)));
        match (images.next(), images.next()) {
            (Some((path, _, image)), None) if doc.shown_at(path) && crate::commands::check_pixels_unlocked(&doc, image.id).is_ok() => Some(image.id),
            _ => None,
        }
    } else {
        None
    };
    if target.is_some() {
        t.antialias = AntiAlias::None;
    }
    let (mut pixels, text_area) = glyph_pixels(&doc, &t)?;
    let mut mask = crate::allocation::capacity(pixels.len(), PURPOSE)?;
    mask.extend(glyph_coverage(&mut pixels, target.is_some()));
    let filled = target.is_some();
    let paint = target.map(|id| (id, pixels));
    // The band is no longer bounded by the canvas. `try_combine_band` reserves every tile and
    // buffer it builds fallibly, so a text too big for it is an error that changes nothing; this
    // estimate refuses an obviously oversized one first, before any of that work. Per pixel that
    // is the new 8-bit grey tiles.
    // With an unusual earlier selection (not 8-bit grey) that the mode reads, it keeps its format
    // through more: the combined grey tiles and their float copy (1 + 4), the copy widened to every
    // channel and its growth while collected (8 per channel), and its own new tiles.
    let unusual = doc.selection.as_ref().filter(|o| mode != SelectionMode::Replace && o.format() != photocraft_color::PixelFormat::GRAY8);
    let per_pixel = unusual.map_or(1, |old| 5 + 8 * old.channels() + old.format().bytes_per_pixel());
    let bytes = (text_area.width() as usize).checked_mul(text_area.height() as usize).and_then(|n| n.checked_mul(per_pixel));
    let bytes = bytes.ok_or_else(|| crate::allocation::error(PURPOSE, "requested size overflowed"))?;
    drop(crate::allocation::capacity::<u8>(bytes, PURPOSE)?);
    let label = if fill { crate::type_cmds::NEW_TYPE_LAYER_LABEL } else { TYPE_MASK_LABEL };
    let selected = s.edit(label, |doc, active| {
        if let Some((id, pixels)) = paint {
            fill_glyphs(doc, id, text_area, pixels)?;
        }
        // Replace and Intersect leave nothing outside the text; Add and Subtract keep the rest of
        // the selection as it is, its part past the canvas too, without a buffer spanning both.
        // The ink is printed through the selection that was there before: it clips the fill.
        if let Some(inks) = &inks {
            let clip = doc.selection.clone();
            photocraft_engine_core::multichannel_cmds::fill_inks_with_coverage(doc, inks, &mask, text_area, clip.as_ref());
        }
        doc.selection = sel::try_combine_band(doc.selection.as_ref(), &mask, text_area, mode).map_err(selection_error)?;
        if let (true, Some(id)) = (remove, layer) {
            let neighbours = crate::layer_multi_cmds::deletion_neighbours(doc, id);
            doc.remove(id).ok_or(EngineError::NoLayer(id))?;
            // A Multichannel image may have no layer at all: its pixels are the inks.
            if doc.layers.is_empty() && inks.is_none() {
                return Err(EngineError::Other("a document must keep at least one layer".into()));
            }
            if active.is_some_and(|current| doc.layer(current).is_none()) {
                *active = neighbours.into_iter().find(|candidate| doc.layer(*candidate).is_some());
            }
        }
        Ok(doc.selection.as_ref().map(|m| m.content_bounds()))
    })?;
    // Coalescing may reuse the label of a prior step in the Type session.
    if fill {
        crate::type_cmds::name_selection_commit(s);
    } else if let Some(st) = s.active_mut() {
        st.history.set_current_label(label);
    }
    let mut result = json!({ "selected": selected.is_some(), "bounds": selected.map(|r| [r.x0, r.y0, r.x1, r.y1]) });
    // A fillGlyphs commit that could only select says so, for the Type tool and for scripts.
    if fill {
        result["filled"] = json!(filled);
    }
    Ok(result)
}

pub fn specs() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: CMD,
        label: "Type Mask",
        menu: &[],
        shortcut: None,
        params: r##"{"layer":id|name? (a type layer whose glyphs become the selection),"removeLayer":bool=false (delete that layer in the same step: the Type Mask tools' temporary text),"operation":"new|add|subtract|intersect"="new","antialias":"none|sharp|crisp|strong|smooth"?,"fillGlyphs":bool=false (Indexed/Bitmap horizontal point Type commit: fill the existing image inside its prior selection, hard-edged (antialias is then none), then select the glyphs; requires removeLayer and operation new; with no single shown, unlocked image layer only the selection is made and the result's "filled" is false),"fillInks":bool=false (an 8-bit Multichannel document: also print the glyphs as 100 % ink into the active channels, through the earlier selection; horizontal point text only, else an error),…without "layer", type.create's keys: "text","x","y" or "box","orientation","font","size","align",… (not its fitWidth, fitBox, maxSize or minSize, which are refused)}"##,
        enabled: has_doc,
        journal: true,
        run: create_selection,
    }]
}

#[cfg(test)]
#[path = "type_mask_history_name_tests.rs"]
mod history_name_tests;

#[cfg(test)]
#[path = "type_mask_off_canvas_tests.rs"]
mod off_canvas_tests;

#[cfg(test)]
#[path = "type_indexed_bitmap_fill_tests.rs"]
mod indexed_bitmap_fill_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_doc::LayerId;

    fn session() -> Session {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 300, "height": 300})).unwrap();
        s
    }

    fn bounds(s: &Session) -> Option<Rect> {
        s.active().unwrap().doc.selection.as_ref().map(|m| m.content_bounds())
    }

    /// A selection takes the size it is given: the keys of a fit are refused, not ignored, and nothing changes.
    #[test]
    fn the_keys_of_a_fit_are_refused() {
        let mut s = session();
        let id = s.execute("type.create", json!({"text": "I", "x": 40, "y": 120, "size": 48})).unwrap()["layer"].clone();
        let steps = s.active().unwrap().history.past_len();
        for (key, value) in [("fitWidth", json!(200)), ("fitBox", json!(true)), ("maxSize", json!(40)), ("minSize", json!(4))] {
            for mut params in [json!({"text": "Ada", "x": 20, "y": 100}), json!({"layer": id, "removeLayer": true})] {
                params[key] = value.clone();
                let error = s.execute(CMD, params.clone()).unwrap_err().to_string();
                assert!(error.contains(key) && error.contains("type.create and type.setStyle"), "{params}: {error}");
            }
        }
        assert!(bounds(&s).is_none());
        assert_eq!(s.active().unwrap().history.past_len(), steps);
    }

    #[test]
    fn a_named_type_layer_can_make_a_selection_for_action_replay() {
        let mut s = session();
        let id = s.execute("type.create", json!({"text": "I", "x": 40, "y": 120, "size": 48})).unwrap()["layer"].as_u64().unwrap();
        let name = s.active().unwrap().doc.layer(LayerId(id)).unwrap().name.clone();
        s.execute("layer.new.layer", json!({})).unwrap();
        s.execute(CMD, json!({"layer": name})).unwrap();
        assert!(bounds(&s).is_some());
    }

    #[test]
    fn typed_text_selects_its_glyphs_without_a_layer() {
        let mut s = session();
        let layers = s.active().unwrap().doc.layers.len();
        let text = json!({"text": "I", "x": 40, "y": 120, "size": 48});
        s.execute(CMD, text.clone()).unwrap();
        let sel = bounds(&s).expect("the glyph is selected");
        assert_eq!(s.active().unwrap().doc.layers.len(), layers, "no layer added");
        // The same text as a type layer covers the same pixels.
        s.execute("edit.undo", json!({})).unwrap();
        assert!(bounds(&s).is_none(), "one undo step");
        let r = s.execute("type.create", text).unwrap();
        let b: Vec<i32> = r["bounds"].as_array().unwrap().iter().map(|v| v.as_i64().unwrap() as i32).collect();
        assert_eq!([sel.x0, sel.y0, sel.x1, sel.y1], [b[0], b[1], b[2], b[3]]);

        // Vertical: the word runs down the column, so its selection is taller than wide.
        let mut s = session();
        s.execute(CMD, json!({"text": "HELLO", "x": 150, "y": 40, "size": 48, "orientation": "vertical"})).unwrap();
        let v = bounds(&s).unwrap();
        assert!(v.height() > 2 * v.width(), "{v:?}");
    }

    #[test]
    fn bad_params_are_errors() {
        let mut s = session();
        for p in [json!({"layer": "x"}), json!({"removeLayer": true}), json!({"operation": 3}), json!({"antialias": "blurry"}), json!({"layer": 999})] {
            assert!(s.execute(CMD, p.clone()).is_err(), "{p}");
        }
        assert!(crate::session().execute(CMD, json!({"text": "I"})).is_err());
    }
}
