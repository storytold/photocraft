//! Layer › New › Background from Layer, and the rule that keeps the Background at the bottom.
//!
//! Photoshop's Background is the locked, opaque layer at the bottom of the stack. Background from
//! Layer turns the selected layer into it: transparent pixels take the background colour and the
//! layer drops to the bottom. While a document has a Background nothing reorders it and no layer
//! can go below it (Layer › Arrange, Reverse, dragging in the Layers panel); Layer from Background
//! (`layer.new.layerFromBackground`) turns it back into a normal layer that moves freely.
//!
//! Replace Background (`document.replaceBackground`) is the Fill control of Properties › Document: it fills a
//! Background nobody painted on with one colour, or replaces it with an empty layer.

use photocraft_doc::{BlendMode, Color, ColorMode, Document, Effect, Fill, Knockout, Layer, LayerContent, LayerId, SampleType};
use photocraft_geom::{Rect, TILE_SIZE};
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

pub(crate) const CMD: &str = "layer.new.backgroundFromLayer";

/// Why Background from Layer is greyed with two or more layers selected (#17306).
const SEVERAL_SELECTED: &str = "several layers selected; select one layer to make it the Background";

/// The document's Background layer, if it has one (always the bottom layer).
pub(crate) fn background_id(doc: &Document) -> Option<LayerId> {
    doc.background().map(|l| l.id)
}

/// Refuses an edit that moved the Background `bg` (taken before the edit) off the bottom of the
/// stack, or put another layer below it. Called at the end of a `Session::edit` closure, so an
/// `Err` leaves the document and history untouched.
pub(crate) fn keep_background_at_bottom(bg: Option<LayerId>, doc: &Document) -> Result<()> {
    match bg {
        Some(id) if doc.layers.first().map(|l| l.id) != Some(id) => Err(EngineError::Other(
            "the Background layer stays at the bottom of the stack (Layer › New › Layer from Background makes it a normal layer)".into(),
        )),
        _ => Ok(()),
    }
}

/// Can `l` become the Background? Groups, adjustment and filter layers have no pixels of their own.
fn convertible(l: &Layer) -> std::result::Result<(), String> {
    match l.content {
        LayerContent::Group(_) | LayerContent::Adjustment(_) | LayerContent::Filter(_) => {
            Err(format!("{} {} layer can't become the Background", l.content.article(), l.content.kind_name()))
        }
        _ => Ok(()),
    }
}

/// The menu's precondition: greyed, as in the reference, with two or more layers selected
/// (#17306); otherwise [`can_convert_active`].
fn can_convert(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    if d.selected_layers().len() > 1 {
        return Err(SEVERAL_SELECTED.into());
    }
    can_convert_active(s)
}

/// Can the active layer become the Background? A call that names its `"layer"` (scripts,
/// actions) is checked with this alone: it converts that layer whatever else is selected.
pub(crate) fn can_convert_active(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    if d.doc.mode == ColorMode::Indexed {
        return Err("Background from Layer is unavailable in Indexed Color mode".into());
    }
    if background_id(&d.doc).is_some() {
        return Err("the document already has a Background layer".into());
    }
    let l = d.active_layer.and_then(|id| d.doc.layer(id)).ok_or("no active layer")?;
    convertible(l)
}

/// Whether to put the background colour beneath the layer before its blend mode runs.
fn blends_with_background(layer: &Layer, mode: ColorMode) -> bool {
    let advanced = layer.advanced;
    if layer.blend == BlendMode::Normal
        || !advanced.blend_clipped
        || !advanced.transparency_shapes
        || advanced.layer_mask_hides_effects
        || advanced.vector_mask_hides_effects
        || advanced.knockout != Knockout::None
    {
        return false;
    }
    if !matches!(mode, ColorMode::Rgb | ColorMode::Grayscale | ColorMode::Cmyk | ColorMode::Lab) {
        return false;
    }
    let mut effects = layer.effects.items.iter().filter(|effect| layer.effects.enabled && effect.enabled());
    if mode != ColorMode::Rgb {
        return effects.next().is_none();
    }
    layer.fill_opacity >= 1.0
        || !effects.any(|effect| {
            matches!(effect, Effect::InnerShadow(_) | Effect::InnerGlow(_) | Effect::Satin(_) | Effect::GradientOverlay { .. } | Effect::PatternOverlay { .. })
        })
}

fn background_from_layer(s: &mut Session, p: &Value) -> Result<Value> {
    let id = match p.get("layer") {
        None | Some(Value::Null) => {
            // Without a named layer the selection is the target, and it must be one layer.
            if s.active().is_some_and(|d| d.selected_layers().len() > 1) {
                return Err(EngineError::Disabled(CMD.into(), SEVERAL_SELECTED.into()));
            }
            crate::commands::layer_param(s, p)?
        }
        Some(v) => LayerId(v.as_u64().ok_or_else(|| EngineError::BadParams { cmd: CMD.into(), msg: "`layer` must be a layer id".into() })?),
    };
    // Adding a layer mask targets it and swaps the toolbox to the mask's swatches.
    // The measured RGB/8 conversion paints the layer with the pixel background colour;
    // every other mode and depth keeps the pixel pair the same way (#20647). The
    // window targets a new fill layer's mask, so a fill layer takes the pixel pair too (#27149).
    let masked_pixels = s.tools.mask_targeted
        && !s.tools.quick_mask_on
        && s.active().is_some_and(|st| {
            st.active_layer == Some(id)
                && st.doc.layer(id).is_some_and(|layer| {
                    matches!(layer.content, LayerContent::Raster(_) | LayerContent::Fill(_)) && layer.mask.as_ref().is_some_and(|mask| mask.enabled)
                })
        });
    let swatch = if masked_pixels { s.tools.other_colors[1] } else { s.tools.background };
    // The background colour in the document's mode, as Edit › Fill uses it: a Grayscale
    // document converts it to its grey rather than taking the composite's luma (#17308).
    let [red, green, blue, _] = crate::color_cmds::swatch_in_doc(s, swatch);
    let background = [red, green, blue];
    // The new Background takes over the identity of the one Layer from Background turned into a layer, if
    // that id is free (#17804); a document that never had a Background keeps the layer's own id.
    // The remembered id stays set: while the new Background holds it, it isn't free, and an undo of
    // this step frees it again, so running the step again takes the same id.
    let former = s.active().and_then(|st| st.former_background).filter(|f| s.active().is_some_and(|st| st.doc.layer(*f).is_none()));
    let new_id = former.unwrap_or(id);
    // The reference names the state "Convert to Background" however the command runs (#17305).
    let solo_before = crate::extra_cmds::solo_before_step(s);
    s.edit("Convert to Background", |doc, active| {
        if background_id(doc).is_some() {
            return Err(EngineError::Other("the document already has a Background layer".into()));
        }
        let l = doc.layer(id).ok_or(EngineError::NoLayer(id))?;
        convertible(l).map_err(EngineError::Other)?;
        // Keep the one measured clipped sibling with its top-level base. Leave nested
        // targets and stacks with several clipped layers on the existing path.
        let mut above = doc.layers.iter().skip_while(|layer| layer.id != id).skip(1);
        let clipped = match (above.next(), above.next()) {
            (Some(layer), next) if !l.clipped && layer.clipped && !next.is_some_and(|layer| layer.clipped) => Some(layer.id),
            _ => None,
        };
        // Render the layer with its mask, opacity and effects. A non-Normal blend needs the
        // swatch under it during compositing, not just as a matte for the finished pixels.
        let mut only = l.clone();
        only.visible = true;
        only.clipped = false;
        let visible = l.visible;
        let fmt = doc.pixel_format();
        crate::allocation::check_layer(doc.bounds(), fmt.bytes_per_pixel() as u64, "Background From Layer")?;
        let blend_background = blends_with_background(&only, doc.mode);
        let rest = std::mem::replace(&mut doc.layers, vec![only].into());
        // In CMYK, keep the existing matte if the layer cannot blend directly on its inks.
        // A fill on the display compositor would separate the swatch and convert it back first.
        let matte = if blend_background && (doc.mode != ColorMode::Cmyk || photocraft_compose::cmyk::supports(doc)) {
            // As in the existing CMYK matte, white is paper with no ink.
            let color = if doc.mode == ColorMode::Cmyk && background == [1.0; 3] {
                Color { mode: ColorMode::Cmyk, c: [0.0; 4], alpha: 1.0 }
            } else {
                Color::rgb(red, green, blue)
            };
            let backdrop = Layer::new("", LayerContent::Fill(Fill::Solid(color)));
            doc.layers.insert(0, backdrop);
            None
        } else {
            Some(background)
        };
        let pixels = photocraft_compose::flatten_to_surface(doc, fmt, matte);
        doc.layers = rest;
        let mut out = Layer::raster("Background", fmt);
        out.id = new_id;
        out.visible = visible;
        out.locks.transparency = true;
        out.locks.position = true;
        *crate::pixels_mut(&mut out)? = pixels;
        doc.remove(id).ok_or(EngineError::NoLayer(id))?;
        doc.layers.insert(0, out);
        // Comps, variables and slices that named the converted layer follow it to the Background's id
        // (a no-op when the layer keeps its own id), in this edit so undo restores them with it.
        crate::extra_cmds::retarget_layer_refs(doc, id, new_id);
        // A reused id can be older or newer than the layer that takes it, and can have named another layer (#32202).
        if new_id != id {
            let first_id = doc.first_ids.get(&id).copied().unwrap_or(id);
            doc.first_ids.insert(new_id, first_id);
        }
        if let Some(clipped) = clipped {
            let layer = doc.remove(clipped).ok_or(EngineError::NoLayer(clipped))?;
            doc.layers.insert(1, layer);
        }
        *active = Some(new_id);
        Ok(())
    })?;
    crate::extra_cmds::retarget_show_only_in_step(s, solo_before, id, new_id);
    // The Background is the one targeted layer now.
    s.select_layer(new_id)?;
    Ok(json!({"layer": new_id.0}))
}

/// Properties › Document › Fill as a command: fills the Background with one colour, or replaces it with an empty layer.
pub const REPLACE: &str = "document.replaceBackground";

/// The history state's name, as the reference shows it for every choice.
const REPLACE_STEP: &str = "Replace Background";

/// Why Replace Background is refused outside the one measured kind of document (#30104).
const REPLACE_MODE: &str = "Replace Background works in 8-bit RGB Color documents only";

/// Why Replace Background is refused once the Background holds more than one colour.
/// Why Replace Background is refused while a tile of the Background cannot be read back.
const REPLACE_UNREADABLE: &str = "the Background could not be read back from the scratch disk; try again";

const REPLACE_PAINTED: &str = "the Background has been painted on, or is not a plain pixel layer; Replace Background needs a Background of one colour";

/// The colour of a Background nobody painted on: every canvas pixel of the document's Background holds this one opaque
/// colour, as display RGBA. `None` without a Background, and for one that holds a second colour, a pixel that is not
/// opaque, generative variations, or a tile that can't be read.
///
/// The answer is kept for the pixels it was read from ([`Surface::generation`]), so asking again while they are
/// unchanged (a panel does, every frame) reads no pixel. A first read after a change compares whole tiles that share
/// their storage by pointer, which is all of a new document's but the ones on its right and bottom edges, and stops
/// at the first pixel of another colour. A tile that fails to read back gives `None` for now only: the scratch read-error
/// generation is part of what the answer is kept for, so it is asked again once the tile reads.
pub fn background_fill(doc: &Document) -> Option<[f32; 4]> {
    background_scan(doc)?.fill
}

/// Whether [`background_fill`] is `None` because a tile failed to read back, not because the Background holds more than
/// one colour. Nothing is kept for such a Background: asking again reads the tile again.
pub fn background_unreadable(doc: &Document) -> bool {
    background_scan(doc).is_some_and(|kept| kept.unreadable)
}

/// An answer, with the pixels' generation and the canvas size it is for.
#[derive(Clone, Copy, PartialEq)]
struct Kept {
    pixels: u64,
    canvas: (u32, u32),
    read_errors: u64,
    fill: Option<[f32; 4]>,
    unreadable: bool,
}

/// [`background_fill`]'s kept answers, one for each of the last few Backgrounds asked about (a panel and an automation
/// session may ask about different documents), read again only when the pixels, the canvas or the scratch read-error
/// generation moved.
fn background_scan(doc: &Document) -> Option<Kept> {
    const KEPT: usize = 4;
    // Kept by thread: the panel asks on the interface thread every frame, and another thread's questions (a script, a test)
    // neither share nor replace its answers.
    thread_local! {
        static LAST: std::cell::RefCell<Vec<Kept>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    let bg = doc.background().filter(|bg| bg.generative.is_none())?;
    let LayerContent::Raster(surf) = &bg.content else { return None };
    // Taken before the read: a tile that fails or recovers while it runs moves it, so that answer is not reused.
    let read_errors = photocraft_raster::spill::read_error_generation();
    let (pixels, canvas) = (surf.generation(), (doc.size.width, doc.size.height));
    let known = |kept: &&Kept| (kept.pixels, kept.canvas, kept.read_errors) == (pixels, canvas, read_errors);
    if let Some(kept) = LAST.with(|all| all.borrow().iter().find(known).copied()) {
        return Some(kept);
    }
    let mut unreadable = false;
    let fill = one_opaque_colour(surf, doc.bounds(), &mut unreadable);
    let kept = Kept { pixels, canvas, read_errors, fill, unreadable };
    if unreadable {
        // A tile that could not be read is asked again every time: nothing is kept for it.
        return Some(kept);
    }
    LAST.with(|all| {
        let mut all = all.borrow_mut();
        if all.len() >= KEPT {
            all.remove(0);
        }
        all.push(kept);
    });
    #[cfg(test)]
    SCANS.with(|n| n.set(n.get() + 1));
    Some(kept)
}

// How many times this thread's `background_scan` read the pixels, for the test that the kept answer is reused.
#[cfg(test)]
thread_local! {
    static SCANS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The one opaque colour every pixel of `surf` inside `canvas` holds, as display RGBA.
///
/// `unreadable` is set when a tile failed to read back, which is also a `None`.
fn one_opaque_colour(surf: &Surface, canvas: Rect, unreadable: &mut bool) -> Option<[f32; 4]> {
    if canvas.is_empty() {
        return None;
    }
    let fmt = surf.format();
    let bpp = fmt.bytes_per_pixel();
    let side = usize::try_from(TILE_SIZE).ok()?;
    // One tile row of the colour, to compare whole rows with; made from the first pixel met.
    let mut row: Option<Vec<u8>> = None;
    // The storage full tiles of that colour share (`Surface::fill_rect`), once it was read.
    let mut shared: Option<*const photocraft_raster::Tile> = None;
    let mut stored: u64 = 0;
    for (coord, tile) in surf.tiles() {
        let whole = coord.rect();
        let inside = whole.intersect(&canvas);
        if inside.is_empty() {
            continue;
        }
        stored += 1;
        let full = inside == whole;
        if full && shared == Some(std::sync::Arc::as_ptr(tile)) {
            continue;
        }
        let Ok(bytes) = tile.try_bytes() else {
            *unreadable = true;
            return None;
        };
        let (x0, x1) = (usize::try_from(inside.x0.checked_sub(whole.x0)?).ok()?, usize::try_from(inside.x1.checked_sub(whole.x0)?).ok()?);
        let (y0, y1) = (usize::try_from(inside.y0.checked_sub(whole.y0)?).ok()?, usize::try_from(inside.y1.checked_sub(whole.y0)?).ok()?);
        for y in y0..y1 {
            let start = y.checked_mul(side)?.checked_add(x0)?.checked_mul(bpp)?;
            let end = y.checked_mul(side)?.checked_add(x1)?.checked_mul(bpp)?;
            let pixels = bytes.get(start..end)?;
            let colour = row.get_or_insert_with(|| pixels.get(..bpp).unwrap_or_default().repeat(side));
            if colour.get(..pixels.len()) != Some(pixels) {
                return None;
            }
        }
        if full {
            shared = Some(std::sync::Arc::as_ptr(tile));
        }
    }
    // Canvas tiles the surface does not store read as its default pixel.
    let first = match &row {
        Some(row) => row.get(..bpp)?,
        None => surf.default_bytes(),
    };
    if stored < canvas.tile_count() && first != surf.default_bytes() {
        return None;
    }
    let rgba = photocraft_raster::to_rgba(&fmt, &photocraft_raster::decode_pixel(&fmt, first));
    (rgba[3] >= 1.0 && rgba.iter().all(|v| v.is_finite())).then_some(rgba)
}

/// What Replace Background puts in place of the Background.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Replacement {
    /// One opaque colour, as display RGB; the layer stays the Background.
    Colour([f32; 3]),
    /// An empty normal layer.
    Transparent,
}

/// The `fill` (and, for `custom`, the `color`) of Replace Background's params.
fn replacement(s: &Session, p: &Value) -> Result<Replacement> {
    let bad = |msg: &str| EngineError::BadParams { cmd: REPLACE.into(), msg: msg.into() };
    let fill =
        p.get("fill").and_then(Value::as_str).ok_or_else(|| bad("`fill` must be \"white\", \"black\", \"backgroundColor\", \"transparent\" or \"custom\""))?;
    let color = p.get("color").filter(|v| !v.is_null());
    if fill != "custom" && color.is_some() {
        return Err(bad("`color` goes with \"fill\":\"custom\" only"));
    }
    Ok(match fill {
        "white" => Replacement::Colour([1.0; 3]),
        "black" => Replacement::Colour([0.0; 3]),
        "backgroundColor" => {
            let [r, g, b, _] = crate::color_cmds::swatch_in_doc(s, s.tools.background);
            Replacement::Colour([r, g, b].map(|v| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 }))
        }
        "transparent" => Replacement::Transparent,
        "custom" => {
            let not_a_colour = || bad("`color` must be \"#rrggbb\" or [r, g, b] numbers 0..1 for \"fill\":\"custom\"");
            match color.ok_or_else(not_a_colour)? {
                Value::String(hex) => {
                    let digits = hex.strip_prefix('#').unwrap_or(hex);
                    let [r, g, b, _] = crate::cmd::parse_hex(digits).filter(|_| digits.len() == 6).ok_or_else(not_a_colour)?;
                    Replacement::Colour([r, g, b])
                }
                Value::Array(parts) => {
                    let channel = |v: &Value| v.as_f64().filter(|x| x.is_finite() && (0.0..=1.0).contains(x)).map(|x| x as f32);
                    match parts.as_slice() {
                        [r, g, b] => Replacement::Colour([
                            channel(r).ok_or_else(not_a_colour)?,
                            channel(g).ok_or_else(not_a_colour)?,
                            channel(b).ok_or_else(not_a_colour)?,
                        ]),
                        _ => return Err(not_a_colour()),
                    }
                }
                _ => return Err(not_a_colour()),
            }
        }
        other => return Err(bad(&format!("unknown fill `{other}` (white|black|backgroundColor|transparent|custom)"))),
    })
}

/// Whether `doc`'s Background can be replaced: it has one, in the one measured kind of document (8-bit RGB, #30104),
/// and nobody painted on it ([`background_fill`]). The reason otherwise.
fn replaceable(doc: &Document) -> std::result::Result<(), String> {
    if background_id(doc).is_none() {
        return Err("the document has no Background layer".into());
    }
    if doc.mode != ColorMode::Rgb || doc.depth != SampleType::U8 {
        return Err(REPLACE_MODE.into());
    }
    match background_scan(doc) {
        Some(Kept { fill: Some(_), .. }) => Ok(()),
        Some(Kept { unreadable: true, .. }) => Err(REPLACE_UNREADABLE.into()),
        _ => Err(REPLACE_PAINTED.into()),
    }
}

/// Replace Background's precondition, which is also when Properties › Document enables its Fill control.
pub fn can_replace(s: &Session) -> std::result::Result<(), String> {
    replaceable(&s.active().ok_or("no document open")?.doc)
}

fn replace_background(s: &mut Session, p: &Value) -> Result<Value> {
    // The params are checked before anything changes.
    let with = replacement(s, p)?;
    let fill = p.get("fill").and_then(Value::as_str).unwrap_or_default().to_string();
    let selection_before = s.active().ok_or(EngineError::NoDocument)?.selection().to_vec();
    let solo_before = crate::extra_cmds::solo_before_step(s);
    let (old, new) = s.edit(REPLACE_STEP, |doc, active| {
        replaceable(doc).map_err(|reason| EngineError::Disabled(REPLACE.into(), reason))?;
        let old = background_id(doc).ok_or(EngineError::Other("the document has no Background layer".into()))?;
        let fmt = doc.pixel_format();
        let canvas = doc.bounds();
        match with {
            Replacement::Colour([r, g, b]) => {
                // As File › New fills a Background: whole tiles share one tile's storage, whatever the canvas size.
                let mut pixels = Surface::new(fmt);
                pixels.fill_rect(canvas, &photocraft_raster::from_rgba(&fmt, [r, g, b, 1.0]));
                let bg = doc.background_mut().ok_or(EngineError::NoLayer(old))?;
                *crate::pixels_mut(bg)? = pixels;
                Ok((old, old))
            }
            Replacement::Transparent => {
                // The name is the next free "Layer N" among the layers that stay.
                let was = doc.remove(old).ok_or(EngineError::NoLayer(old))?;
                let mut layer = Layer::raster(doc.next_layer_name("Layer"), fmt);
                layer.visible = was.visible;
                let new = layer.id;
                doc.layers.insert(0, layer);
                // Comps, variables and slices that named the Background follow it to the layer, in this edit so undo
                // restores them with it.
                crate::extra_cmds::retarget_layer_refs(doc, old, new);
                if *active == Some(old) {
                    *active = Some(new);
                }
                Ok((old, new))
            }
        }
    })?;
    if old != new {
        crate::extra_cmds::retarget_show_only_in_step(s, solo_before, old, new);
        // The selection and the history state's target move to the new layer in the same step.
        let ids = selection_before.iter().map(|&l| if l == old { new } else { l }).collect();
        let active = s.active().and_then(|st| st.active_layer).filter(|a| *a == new);
        crate::layer_multi_cmds::reselect(s, ids, active);
    }
    Ok(json!({"layer": new.0, "fill": fill}))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: CMD,
            label: "Background from Layer",
            menu: &["Layer", "New"],
            shortcut: None,
            params: r##"{"layer":id?} (the active layer by default; transparent pixels take the background colour and the layer drops to the bottom as the locked Background)"##,
            enabled: can_convert,
            journal: true,
            run: background_from_layer,
        },
        CommandSpec {
            id: REPLACE,
            label: REPLACE_STEP,
            menu: &[],
            shortcut: None,
            params: r##"{"fill":"white|black|backgroundColor|transparent|custom","color":"#rrggbb"|[r,g,b]? (0..1; with custom, which needs it)} → {layer, fill} (Properties › Document › Fill: a colour fills the Background, which stays the Background; transparent replaces it with an empty layer named Layer 1 or the next free number. Refused when the document has no Background, is not 8-bit RGB Color, or something was painted on its Background)"##,
            enabled: can_replace,
            journal: true,
            run: replace_background,
        },
    ]
}

#[cfg(test)]
#[path = "../background_from_layer_indexed_tests.rs"]
mod background_from_layer_indexed_tests;

#[cfg(test)]
#[path = "../background_from_fill_layer_swatch_tests.rs"]
mod background_from_fill_layer_swatch_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(s: &Session) -> &Document {
        &s.active().unwrap().doc
    }

    fn order(s: &Session) -> Vec<LayerId> {
        doc(s).layers.iter().map(|l| l.id).collect()
    }

    /// A Background (the white one `file.new` makes) with A and B above it.
    fn with_background() -> (Session, [LayerId; 3]) {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 16, "height": 12})).unwrap();
        let bg = doc(&s).layers[0].id;
        let a = LayerId(s.execute("layer.new.layer", json!({"name": "A"})).unwrap()["layer"].as_u64().unwrap());
        let b = LayerId(s.execute("layer.new.layer", json!({"name": "B"})).unwrap()["layer"].as_u64().unwrap());
        (s, [bg, a, b])
    }

    /// The panel asks every frame: while the pixels are unchanged the kept answer is used and no pixel is read, and a
    /// change reads them again.
    #[test]
    fn asking_again_reads_no_pixel_until_they_change() {
        let (mut s, _) = with_background();
        let scans = || SCANS.with(std::cell::Cell::get);
        let first = background_fill(doc(&s));
        assert_eq!(first, Some([1.0; 4]));
        let after_first = scans();
        assert!(after_first >= 1, "the first ask read the pixels");
        assert_eq!(background_fill(doc(&s)), first);
        assert_eq!(scans(), after_first, "asked again, nothing was read");
        // Another document asked about in between does not make this one be read again.
        let (other, _) = with_background();
        assert_eq!(background_fill(doc(&other)), Some([1.0; 4]));
        let after_other = scans();
        assert_eq!(background_fill(doc(&s)), first);
        assert_eq!(background_fill(doc(&other)), first);
        assert_eq!(scans(), after_other, "each document keeps its answer");
        s.execute("document.replaceBackground", json!({"fill": "black"})).unwrap();
        assert_eq!(background_fill(doc(&s)), Some([0.0, 0.0, 0.0, 1.0]));
        assert!(scans() > after_first, "changed pixels are read again");
    }

    #[test]
    fn opacity_fill_or_a_blend_mode_turn_the_background_into_a_layer() {
        // Like Photoshop: the Background takes none of them, so it becomes "Layer 0" first.
        for (key, value) in [("opacity", json!(0.5)), ("fill", json!(0.5)), ("blend", json!("Multiply"))] {
            let (mut s, [bg, ..]) = with_background();
            s.execute("layer.setProps", json!({"layer": bg.0, key: value})).unwrap();
            let l = doc(&s).layer(bg).unwrap();
            assert!(!doc(&s).is_background(bg) && l.name == "Layer 0", "{key}");
            assert!(l.opacity < 1.0 || l.fill_opacity < 1.0 || l.blend == photocraft_color::BlendMode::Multiply, "{key}: applied");
        }
        // Values that leave its look alone keep it the Background.
        let (mut s, [bg, ..]) = with_background();
        s.execute("layer.setProps", json!({"layer": bg.0, "opacity": 1.0, "fill": 1.0, "blend": "Normal", "visible": false})).unwrap();
        assert!(doc(&s).is_background(bg));
    }

    #[test]
    fn select_and_mask_output_to_a_layer_mask_turns_the_background_into_a_layer() {
        let (mut s, [bg, ..]) = with_background();
        s.execute("layer.select", json!({"layer": bg.0})).unwrap();
        s.execute("select.rect", json!({"x": 2, "y": 2, "width": 6, "height": 6})).unwrap();
        s.execute("select.refineEdge", json!({"output": "layerMask"})).unwrap();
        let l = doc(&s).layer(bg).unwrap();
        assert!(l.mask.is_some() && !doc(&s).is_background(bg) && l.name == "Layer 0");
    }

    #[test]
    fn the_background_stays_at_the_bottom() {
        let (mut s, [bg, a, b]) = with_background();
        // Arrange: the Background doesn't move, and nothing goes below it. (The menu greys these
        // for the Background in the shell's enable rules; here an agent asks anyway.)
        for cmd in ["layer.arrange.bringForward", "layer.arrange.bringToFront", "layer.arrange.sendBackward", "layer.arrange.sendToBack"] {
            assert!(s.execute(cmd, json!({"layer": bg.0})).is_err(), "{cmd}");
            assert_eq!(order(&s), [bg, a, b], "{cmd}");
        }
        assert!(s.execute("layer.arrange.sendBackward", json!({"layer": a.0})).is_err());
        s.execute("layer.arrange.sendToBack", json!({"layer": b.0})).unwrap();
        assert_eq!(order(&s), [bg, b, a], "Send to Back stops above the Background");
        // Dragging in the Layers panel (layer.moveTo).
        assert!(s.execute("layer.moveTo", json!({"layer": bg.0, "target": a.0, "position": "above"})).is_err());
        assert!(s.execute("layer.moveTo", json!({"layer": a.0, "target": bg.0, "position": "below"})).is_err());
        assert!(s.execute("layer.moveTo", json!({"layer": a.0, "target": bg.0, "position": "below", "copy": true})).is_err());
        assert!(s.execute("layer.moveTo", json!({"layers": [bg.0, a.0], "target": b.0, "position": "above"})).is_err());
        assert_eq!(order(&s), [bg, b, a]);
        s.execute("layer.moveTo", json!({"layer": a.0, "target": bg.0, "position": "above"})).unwrap();
        assert_eq!(order(&s), [bg, a, b], "above the Background is fine");
        // ⌥-dragging the Background copies it above; the copy is a normal layer.
        s.execute("layer.moveTo", json!({"layer": bg.0, "target": b.0, "position": "above", "copy": true})).unwrap();
        assert_eq!(doc(&s).layers.len(), 4);
        assert_eq!(doc(&s).layers[0].id, bg);
        assert!(s.undo());
        // Reverse with the Background among the selected layers.
        s.execute("layer.select", json!({"layer": bg.0})).unwrap();
        s.execute("layer.select", json!({"layer": b.0, "mode": "add"})).unwrap();
        assert!(s.execute("layer.arrange.reverse", json!({})).is_err());
        assert_eq!(order(&s), [bg, a, b]);
        // As a normal layer it moves freely again.
        // The converted layer has a new id (#12621).
        let bg = LayerId(s.execute("layer.new.layerFromBackground", json!({})).unwrap()["layer"].as_u64().unwrap());
        s.execute("layer.arrange.bringToFront", json!({"layer": bg.0})).unwrap();
        assert_eq!(order(&s), [a, b, bg]);
    }
}
