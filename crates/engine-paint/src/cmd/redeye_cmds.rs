//! Red Eye tool: click a pupil to neutralize the flash reflection.
//!
//! Toolbar-only (`paint.redEye`, empty menu path). The kernel in `photocraft-algo::redeye`
//! runs on a window around each click plus the mask-filter halo. A `rect` (#12569) is a box
//! drag: the kernel runs once per separate red region inside the rectangle, every change
//! clipped to it, one History state; a box over more regions than [`MAX_POINTS`] is a
//! parameter error rather than a partial fix.

use photocraft_algo::redeye::{self, MAX_POINTS, MAX_WINDOW};
use photocraft_color::ColorMode;
use photocraft_doc::{Document, LayerId};
use photocraft_geom::Rect;
use photocraft_raster::{Surface, from_rgba_into};
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

const CMD: &str = "paint.redEye";
const MISS: &str = "no red-eye pixels near the click";
/// Internal: a box whose first click is outside the selection ends the edit without a state.
const OUTSIDE_SELECTION: &str = "red-eye box outside the selection";

/// The reference's alert for a Red Eye click in a CMYK, Grayscale or Indexed Color document (#12575).
pub const MODE_REFUSAL: &str = "Could not use the red eye removal tool because it only works in full color modes.";

/// The targeted layer mask or an adjustment layer (#12574).
pub const NOT_PIXEL_REFUSAL: &str = "Could not use the red eye removal tool because the target is not a pixel-based layer.";

/// Several layers selected, no `layer` given (#12574).
pub const MANY_LAYERS_REFUSAL: &str = "Could not use the red eye removal tool because more than one layer is selected.";

fn bad(msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: CMD.into(), msg: msg.into() }
}

fn num(p: &Value, key: &str, default: f32) -> Result<f32> {
    match p.get(key) {
        None => Ok(default),
        Some(v) => v.as_f64().filter(|x| x.is_finite()).map(|x| x as f32).ok_or_else(|| bad(format!("`{key}` must be a finite number (got {v})"))),
    }
}

fn coord(v: &Value) -> Option<f64> {
    v.as_f64().filter(|x| x.is_finite())
}

fn pixel(x: f64, y: f64) -> Result<(i32, i32)> {
    if !x.is_finite() || !y.is_finite() {
        return Err(bad("click coordinates must be finite"));
    }
    let clamp = |v: f64| v.clamp(i32::MIN as f64, i32::MAX as f64).floor() as i32;
    Ok((clamp(x), clamp(y)))
}

/// One click, or a batch of clicks, as document pixels.
fn clicks(p: &Value) -> Result<Vec<(i32, i32)>> {
    if let Some(arr) = p.get("points").and_then(Value::as_array) {
        if arr.is_empty() {
            return Err(bad("`points` is empty"));
        }
        if arr.len() > MAX_POINTS {
            return Err(bad(format!("at most {MAX_POINTS} points")));
        }
        return arr
            .iter()
            .map(|q| match q.as_array().map(Vec::as_slice) {
                Some([x, y]) => match (coord(x), coord(y)) {
                    (Some(x), Some(y)) => pixel(x, y),
                    _ => Err(bad(format!("bad point {q} (want [x, y])"))),
                },
                _ => Err(bad(format!("bad point {q} (want [x, y])"))),
            })
            .collect();
    }
    match (p.get("x").and_then(coord), p.get("y").and_then(coord)) {
        (Some(x), Some(y)) => Ok(vec![pixel(x, y)?]),
        (None, None) if p.get("x").is_none() && p.get("y").is_none() => Err(bad("missing `x`,`y` or `points`")),
        _ => Err(bad("`x` and `y` must be finite numbers")),
    }
}

/// The box form (#12569): `rect: [x, y, w, h]` in document pixels corrects only inside the
/// rectangle. Bad values (wrong type or length, empty or negative size, off the document, out of
/// the pixel range) are errors, never a panic.
fn rect_click(s: &Session, p: &Value) -> Result<Option<Rect>> {
    let Some(v) = p.get("rect") else { return Ok(None) };
    if p.get("points").is_some() || p.get("x").is_some() || p.get("y").is_some() {
        return Err(bad("`rect` is its own form: give `rect` or `x`,`y` or `points`"));
    }
    let q = v.as_array().filter(|a| a.len() == 4).ok_or_else(|| bad(format!("`rect` must be [x, y, w, h] (got {v})")))?;
    let mut n = [0.0f64; 4];
    for (slot, item) in n.iter_mut().zip(q) {
        *slot = item
            .as_f64()
            .filter(|x| x.is_finite() && x.abs() <= f64::from(i32::MAX))
            .ok_or_else(|| bad(format!("`rect` must be four finite numbers in the pixel range (got {item})")))?;
    }
    let (x, y, w, h) = (n[0], n[1], n[2], n[3]);
    let (w, h) = (w.floor(), h.floor());
    if w < 1.0 || h < 1.0 {
        return Err(bad("`rect` needs a width and a height of at least 1 px"));
    }
    let (x0, y0, w32, h32) = (x.floor() as i32, y.floor() as i32, w as i32, h as i32);
    let (x1, y1) = match (x0.checked_add(w32), y0.checked_add(h32)) {
        (Some(x1), Some(y1)) => (x1, y1),
        _ => return Err(bad("`rect` is too large")),
    };
    let rect = Rect::new(x0, y0, x1, y1);
    let Some(d) = s.active() else { return Err(EngineError::Other("no document open".into())) };
    if rect.intersect(&d.doc.bounds()).is_empty() {
        return Err(bad("`rect` is outside the document"));
    }
    Ok(Some(rect))
}

fn read_rect(cx: i32, cy: i32, radius: f32) -> Result<Rect> {
    let r = if radius.is_finite() { radius.ceil().clamp(0.0, 256.0) as i32 } else { 64 };
    let halo = redeye::halo_radius();
    let ext = r.saturating_add(halo);
    let area = Rect::new(cx.saturating_sub(ext), cy.saturating_sub(ext), cx.saturating_add(ext).saturating_add(1), cy.saturating_add(ext).saturating_add(1));
    let w = area.width() as u64;
    let h = area.height() as u64;
    let cap = MAX_WINDOW as u64;
    if area.is_empty() || w.saturating_mul(h) > cap.saturating_mul(cap) {
        return Err(bad(format!("pupil window is larger than {MAX_WINDOW}² px")));
    }
    Ok(area)
}

fn rgba_region(surf: &Surface, area: Rect) -> Vec<[f32; 4]> {
    let n = (area.width() as usize).saturating_mul(area.height() as usize);
    let mut v = vec![[0.0f32; 4]; n];
    if !area.is_empty() && v.len() == n {
        surf.read_rgba_into(area, &mut v);
    }
    v
}

/// Write back only the pixels whose RGBA changed. Untouched pixels keep their original channel
/// data, so CMYK (K) and Lab values outside the corrected pupil are never re-encoded.
fn write_rgba(surf: &mut Surface, area: Rect, before: &[[f32; 4]], px: &[[f32; 4]]) {
    if area.is_empty() {
        return;
    }
    let fmt = surf.format();
    let n = fmt.channels();
    let w = area.width() as usize;
    let h = area.height() as usize;
    let need = w.saturating_mul(h);
    let expect = need.saturating_mul(n);
    if px.len() < need || before.len() < need || n == 0 || expect / n != need {
        return;
    }
    let mut data = surf.read_region(area);
    if data.len() != expect {
        return;
    }
    for i in 0..need {
        let (Some(q), Some(o)) = (px.get(i), before.get(i)) else { continue };
        if !rgb_changed(o, q) {
            continue;
        }
        let Some(out) = data.get_mut(i.saturating_mul(n)..i.saturating_mul(n).saturating_add(n)) else { continue };
        let alpha = out.last().copied();
        from_rgba_into(&fmt, *q, out);
        if fmt.alpha
            && let (Some(dst), Some(src)) = (out.last_mut(), alpha)
        {
            *dst = src;
        }
    }
    surf.write_region(area, &data);
}

fn rgb_changed(a: &[f32; 4], b: &[f32; 4]) -> bool {
    (a[0] - b[0]).abs() > 1e-5 || (a[1] - b[1]).abs() > 1e-5 || (a[2] - b[2]).abs() > 1e-5
}

fn mix_selection(orig: &[[f32; 4]], px: &mut [[f32; 4]], area: Rect, sel: &Surface) {
    let w = area.width() as usize;
    if w == 0 {
        return;
    }
    let n = px.len().min(orig.len());
    for i in 0..n {
        let y = i / w;
        let x = i % w;
        let k = sel.sample_channel(area.x0.saturating_add(x as i32), area.y0.saturating_add(y as i32), 0).clamp(0.0, 1.0);
        if k >= 1.0 {
            continue;
        }
        let Some(o) = orig.get(i) else { continue };
        let Some(p) = px.get_mut(i) else { continue };
        if k <= 0.0 {
            *p = *o;
            continue;
        }
        p[0] = o[0] + (p[0] - o[0]) * k;
        p[1] = o[1] + (p[1] - o[1]) * k;
        p[2] = o[2] + (p[2] - o[2]) * k;
        p[3] = o[3];
    }
}

fn restore_locked(orig: &[[f32; 4]], px: &mut [[f32; 4]]) {
    let n = px.len().min(orig.len());
    for i in 0..n {
        let Some(o) = orig.get(i) else { continue };
        if o[3] > 1.0e-5 {
            continue;
        }
        if let Some(p) = px.get_mut(i) {
            *p = *o;
        }
    }
}

fn count_changed(orig: &[[f32; 4]], px: &[[f32; 4]]) -> u32 {
    let n = orig.iter().zip(px.iter()).filter(|(a, b)| rgb_changed(a, b)).count();
    u32::try_from(n).unwrap_or(u32::MAX)
}

fn apply_click(surf: &mut Surface, sel: Option<&Surface>, lock: bool, click: (i32, i32), pupil: f32, darken: f32, clip: Rect) -> Result<(Rect, u32)> {
    let radius = redeye::search_radius(clip.width(), clip.height());
    let area = read_rect(click.0, click.1, radius.max(redeye::SEARCH_RADIUS))?.intersect(&clip);
    if area.is_empty() {
        return Ok((Rect::EMPTY, 0));
    }
    let w = area.width() as usize;
    let h = area.height() as usize;
    let mut px = rgba_region(surf, area);
    let orig = px.clone();
    let n = redeye::apply_in_window(&mut px, (w, h), click, (area.x0, area.y0), radius, pupil, darken);
    if n == 0 {
        return Ok((area, 0));
    }
    if let Some(sel) = sel {
        mix_selection(&orig, &mut px, area, sel);
    }
    if lock {
        restore_locked(&orig, &mut px);
    }
    let changed = count_changed(&orig, &px);
    if changed == 0 {
        return Ok((area, 0));
    }
    write_rgba(surf, area, &orig, &px);
    Ok((area, changed))
}

/// What a box click reads and writes: the canvas it measures on, and the box its change is clipped
/// to (the box already intersected with the canvas).
struct BoxSpan {
    canvas: Rect,
    clip: Rect,
}

/// A box click (#12569). The region is measured like a single click's - the window is the search
/// square around the seed inside the canvas, not clipped to the box - so a region the box cuts is
/// measured whole and passes the kernel's pupil-shape check, which refuses regions that touch the
/// measurement window's edge (#25049). The kernel searches its full reach from the seed. The box
/// decides what changes: pixels outside it go back to the original, and only the pixels that
/// changed inside it are counted; the damage is their bounding box.
fn apply_box_click(surf: &mut Surface, sel: Option<&Surface>, lock: bool, click: (i32, i32), pupil: f32, darken: f32, span: BoxSpan) -> Result<(Rect, u32)> {
    let area = read_rect(click.0, click.1, redeye::SEARCH_RADIUS)?.intersect(&span.canvas);
    if area.is_empty() {
        return Ok((Rect::EMPTY, 0));
    }
    let w = area.width() as usize;
    let h = area.height() as usize;
    let mut px = rgba_region(surf, area);
    let orig = px.clone();
    let n = redeye::apply_in_window(&mut px, (w, h), click, (area.x0, area.y0), redeye::SEARCH_RADIUS, pupil, darken);
    if n == 0 {
        return Ok((Rect::EMPTY, 0));
    }
    if let Some(sel) = sel {
        mix_selection(&orig, &mut px, area, sel);
    }
    if lock {
        restore_locked(&orig, &mut px);
    }
    let mut changed = 0u32;
    let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let (Some(o), Some(p)) = (orig.get(i), px.get_mut(i)) else { continue };
            let dx = area.x0.saturating_add(x as i32);
            let dy = area.y0.saturating_add(y as i32);
            if !span.clip.contains(dx, dy) {
                *p = *o;
                continue;
            }
            if rgb_changed(o, p) {
                changed = changed.saturating_add(1);
                (x0, y0, x1, y1) = (x0.min(dx), y0.min(dy), x1.max(dx), y1.max(dy));
            }
        }
    }
    if changed == 0 {
        return Ok((Rect::EMPTY, 0));
    }
    write_rgba(surf, area, &orig, &px);
    Ok((Rect::new(x0, y0, x1.saturating_add(1), y1.saturating_add(1)), changed))
}

/// Whether a click that changed no pixel still ran the tool, leaving one unchanged history state
/// as in Photoshop. Photoshop refuses non-RGB/Lab images, hidden layers and a click that starts
/// outside the selection; alpha-channel, Quick Mask and layer/filter-mask targets, off-canvas
/// clicks and clicks on locked transparency were not measured and keep the miss.
fn runs_unchanged(doc: &Document, id: Option<LayerId>, p: &Value, first: (i32, i32)) -> bool {
    let pixels = crate::channel_cmds::target_of(p) == crate::channel_cmds::Target::Pixels;
    let shown = id.and_then(|id| doc.path_of(id)).is_some_and(|path| doc.shown_at(&path));
    let selected = doc.selection.as_ref().is_none_or(|m| m.sample_channel(first.0, first.1, 0) > 0.0);
    matches!(doc.mode, ColorMode::Rgb | ColorMode::Lab) && pixels && shown && selected && doc.bounds().contains(first.0, first.1)
}

fn enabled(s: &Session) -> std::result::Result<(), String> {
    crate::cmd::has_paintable(s)?;
    if crate::channel_cmds::edits_channel(s) {
        return Ok(());
    }
    let d = s.active().ok_or("no document open")?;
    let id = d.active_layer.ok_or("no active layer")?;
    let locks = d.doc.effective_locks(id);
    if locks.pixels || locks.all {
        let name = d.doc.layer(id).map(|l| l.name.as_str()).unwrap_or("layer");
        return Err(format!("the layer \"{name}\" is locked"));
    }
    Ok(())
}

/// By the document's mode, not its pixel format: Indexed Color pixels are stored as RGB. Bitmap,
/// Duotone and Multichannel were not measured and keep running.
fn mode_refusal(s: &Session) -> Result<()> {
    match s.active().map(|d| d.doc.mode) {
        Some(ColorMode::Cmyk | ColorMode::Grayscale | ColorMode::Indexed) => Err(EngineError::Other(MODE_REFUSAL.into())),
        _ => Ok(()),
    }
}

/// The targets and selections the tool refuses (#12574): a layer or filter mask, an alpha channel
/// or the Quick Mask ("a mask or channel target"), an adjustment layer, and several selected layers
/// when the call names no layer. A set of colour channels edits the layer's pixels and still works.
pub(crate) fn target_refusal(s: &Session, p: &Value) -> Result<()> {
    let Some(d) = s.active() else { return Ok(()) };
    let named = p.get("layer").is_some_and(|v| !v.is_null());
    let p = crate::channel_cmds::inject_target(s, "paint.redEye", p.clone());
    let id = if named { crate::commands::layer_param(s, &p).ok() } else { d.active_layer };
    let adjustment = id.and_then(|id| d.doc.layer(id)).is_some_and(|l| matches!(l.content, photocraft_doc::LayerContent::Adjustment(_)));
    if adjustment || !matches!(crate::channel_cmds::target_of(&p), crate::channel_cmds::Target::Pixels) {
        return Err(EngineError::Other(NOT_PIXEL_REFUSAL.into()));
    }
    if !named && d.selected_layers().len() > 1 {
        return Err(EngineError::Other(MANY_LAYERS_REFUSAL.into()));
    }
    Ok(())
}

fn red_eye(s: &mut Session, p: &Value) -> Result<Value> {
    mode_refusal(s)?;
    target_refusal(s, p)?;
    let box_ = rect_click(s, p)?;
    let pts = match box_ {
        // The box's clicks are found in the pixels themselves, inside the edit (below).
        Some(_) => Vec::new(),
        None => clicks(p)?,
    };
    let pupil_raw = num(p, "pupilSize", 50.0)?;
    let darken = num(p, "darken", 50.0)?;
    if redeye::unclamped_window_side(pupil_raw).is_none() {
        return Err(bad(format!("pupil window is larger than {MAX_WINDOW}² px")));
    }
    let pupil = pupil_raw.clamp(1.0, 100.0);
    let darken = darken.clamp(0.0, 100.0);
    let id = if p.get("layer").is_some() { Some(crate::commands::layer_param(s, p)?) } else { s.active().and_then(|d| d.active_layer) };
    // The press point decides (#12576): a press outside the selection does nothing, not clipped, and
    // like Photoshop it is silent (#13096): no pixels, no state, no message. Feathered (partly
    // selected) and off-canvas presses were not measured and keep today's behaviour: any value above
    // 0 counts as inside, and off-canvas presses are not checked.
    if let (Some(&first), Some(d)) = (pts.first(), s.active())
        && d.doc.bounds().contains(first.0, first.1)
        && d.doc.selection.as_ref().is_some_and(|m| m.sample_channel(first.0, first.1, 0) <= 0.0)
    {
        return Ok(json!({ "damage": [0, 0, 0, 0], "pixels": 0, "outsideSelection": true }));
    }
    let edited = s.edit("Red Eye Removal Tool", |doc, active| {
        let canvas = doc.bounds();
        // A box drag (#12569) changes nothing outside its rectangle; the kernel window is clipped to it.
        let clip = box_.map_or(canvas, |r| r.intersect(&canvas));
        let sel = doc.selection.clone();
        let layer = id.or(*active);
        let (surf, lock) = crate::channel_cmds::target_surface(doc, layer, p)?;
        // The box (#12569 review): the kernel runs once per separate red region inside the clip -
        // a box over two pupils corrects both - each region clicked at its own seed and windowed,
        // clipped to the box as a single click was. Regions inside the selection are clicked first,
        // so the press-point rule below judges a region the box can actually reach. A box with no
        // red keeps one click at the clip's centre, which makes a rectangle centred off the canvas
        // behave like the same rectangle inside it.
        let pts: Vec<(i32, i32)> = match box_ {
            None => pts,
            Some(_) => {
                if clip.is_empty() {
                    return Err(bad("`rect` is outside the document"));
                }
                let area = (clip.width() as u64).saturating_mul(clip.height() as u64);
                if area > (MAX_WINDOW as u64).saturating_mul(MAX_WINDOW as u64) {
                    return Err(bad(format!("`rect` covers more than the {MAX_WINDOW}² px the kernel reads at once")));
                }
                let (w, h) = (clip.width() as usize, clip.height() as usize);
                let window = rgba_region(surf, clip);
                // One past the cap: a box over more regions than one run clicks is refused below,
                // not silently truncated like a longer `points` list already is.
                // A region crossing the selection edge is clicked at a selected pixel, so the
                // part the selection lets through is corrected (CodeRabbit on #17125).
                let selected = |x: i32, y: i32| sel.as_ref().is_none_or(|m| m.sample_channel(clip.x0.saturating_add(x), clip.y0.saturating_add(y), 0) > 0.0);
                let mut seeds: Vec<(i32, i32)> = redeye::region_seeds(&window, w, h, MAX_POINTS + 1, selected)
                    .into_iter()
                    .map(|(x, y)| (clip.x0.saturating_add(x), clip.y0.saturating_add(y)))
                    .collect();
                if seeds.len() > MAX_POINTS {
                    return Err(bad(format!("`rect` covers more than {MAX_POINTS} separate red regions; correct a smaller box")));
                }
                if let Some(s) = sel.as_ref() {
                    seeds.sort_by_key(|(x, y)| if s.sample_channel(*x, *y, 0) > 0.0 { 0 } else { 1 });
                }
                if seeds.is_empty() {
                    let (half_w, half_h) = ((clip.width() / 2) as i32, (clip.height() / 2) as i32);
                    seeds.push((clip.x0.saturating_add(half_w), clip.y0.saturating_add(half_h)));
                }
                // The box's first click is its press point for #12576/#13096: outside the selection
                // it does nothing and says nothing, like a click there. Nothing is written yet.
                if let (Some(m), Some(&(x, y))) = (sel.as_ref(), seeds.first())
                    && m.sample_channel(x, y, 0) <= 0.0
                {
                    return Err(EngineError::Other(OUTSIDE_SELECTION.into()));
                }
                seeds
            }
        };
        let Some(&first) = pts.first() else { return Err(EngineError::Other(MISS.into())) };
        // The Background always locks transparency, so only a click on a clear pixel counts.
        let on_locked_clear = lock && surf.rgba(first.0, first.1)[3] <= 1.0e-5;
        let mut total = 0u32;
        let mut damage = Rect::EMPTY;
        for click in &pts {
            // A box click measures the region on a canvas window and clips the change to the box;
            // a click measures and changes within its clip itself.
            let (area, n) = if box_.is_some() {
                apply_box_click(surf, sel.as_ref(), lock, *click, pupil, darken, BoxSpan { canvas, clip })?
            } else {
                apply_click(surf, sel.as_ref(), lock, *click, pupil, darken, clip)?
            };
            total = total.saturating_add(n);
            damage = if damage.is_empty() { area } else { damage.union(&area) };
        }
        if total == 0 {
            return if !on_locked_clear && runs_unchanged(doc, layer, p, first) { Ok((Rect::EMPTY, 0)) } else { Err(EngineError::Other(MISS.into())) };
        }
        Ok((damage, total))
    });
    let (damage, total) = match edited {
        Err(EngineError::Other(m)) if m == OUTSIDE_SELECTION => return Ok(json!({ "damage": [0, 0, 0, 0], "pixels": 0, "outsideSelection": true })),
        edited => edited?,
    };
    s.hint_damage(damage);
    Ok(json!({ "damage": [damage.x0, damage.y0, damage.width(), damage.height()], "pixels": total }))
}

/// Red Eye command specs.
pub fn specs() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: CMD,
        label: "Red Eye",
        menu: &[],
        shortcut: None,
        params: r#"{"x":px, "y":px} | {"rect":[x,y,w,h] (at most 64 red regions)} | {"points":[[x,y],…] (at most 64)},"pupilSize":1..100=50,"darken":0..100=50,"layer":id?=active,"target":"pixels"|"mask"|"filterMask"|"quickMask"|{"channel":i} → {"damage":[x,y,w,h], "pixels":n, "outsideSelection":true?}"#,
        enabled,
        run: red_eye,
        journal: true,
    }]
}

#[cfg(test)]
mod tests {
    use super::*;
    use photocraft_color::ColorMode;
    use serde_json::json;

    const DEPTHS: [u64; 3] = [8, 16, 32];

    fn session(w: u32, h: u32, depth: u64, mode: &str) -> Session {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": w, "height": h, "depth": depth, "mode": mode})).unwrap();
        s
    }

    fn rgba(s: &Session, x: i32, y: i32) -> [f32; 4] {
        let d = s.active().unwrap();
        d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, y)
    }

    fn paint_layer(s: &mut Session, f: impl Fn(i32, i32) -> [f32; 4]) {
        s.edit("setup", |doc, active| {
            let b = doc.bounds();
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            let fmt = surf.format();
            let mut data = Vec::new();
            for y in b.y0..b.y1 {
                for x in b.x0..b.x1 {
                    data.extend(photocraft_raster::from_rgba(&fmt, f(x, y)));
                }
            }
            surf.write_region(b, &data);
            Ok(())
        })
        .unwrap();
    }

    fn red_disc(cx: i32, cy: i32, r: i32) -> impl Fn(i32, i32) -> [f32; 4] {
        move |x, y| {
            let dx = (x - cx) as f32;
            let dy = (y - cy) as f32;
            if dx.hypot(dy) <= 1.2 {
                [1.0, 1.0, 1.0, 1.0]
            } else if dx.hypot(dy) <= r as f32 {
                [0.95, 0.10, 0.10, 1.0]
            } else {
                [0.38, 0.28, 0.16, 1.0]
            }
        }
    }

    #[test]
    fn red_eye_corrects_a_disc_at_every_depth_and_undoes() {
        for depth in DEPTHS {
            let mut s = session(64, 64, depth, "rgb");
            paint_layer(&mut s, red_disc(32, 32, 8));
            let before = rgba(&s, 32, 26);
            assert!(before[0] > 0.8, "setup {before:?}");
            let r = s.execute("paint.redEye", json!({"x": 32, "y": 32})).unwrap();
            assert!(r["pixels"].as_u64().unwrap() > 0, "{r}");
            let after = rgba(&s, 32, 26);
            assert!(after[0] < before[0] - 0.2, "depth {depth}: {after:?} vs {before:?}");
            let catch = rgba(&s, 32, 32);
            assert!(catch[0] >= 0.9 && catch[1] >= 0.9, "catchlight {catch:?}");
            assert!(s.undo());
            let restored = rgba(&s, 32, 26);
            for c in 0..3 {
                assert!((restored[c] - before[c]).abs() < 0.02, "undo depth {depth}");
            }
            assert!(s.redo());
            let redone = rgba(&s, 32, 26);
            for c in 0..3 {
                assert!((redone[c] - after[c]).abs() < 0.02, "redo depth {depth}");
            }
        }
    }

    #[test]
    fn miss_and_bad_params_are_errors() {
        let mut s = session(32, 32, 8, "rgb");
        paint_layer(&mut s, |_, _| [0.1, 0.2, 0.8, 1.0]);
        let r = s.execute("paint.redEye", json!({"x": 16, "y": 16})).unwrap();
        assert_eq!(r["pixels"], 0, "a miss runs without changing a pixel: {r}");
        assert!(s.execute("paint.redEye", json!({})).is_err());
        assert!(s.execute("paint.redEye", json!({"x": null, "y": 1})).is_err());
        let pts: Vec<[i32; 2]> = (0..65).map(|i| [i, 0]).collect();
        assert!(s.execute("paint.redEye", json!({"points": pts})).is_err());
        assert!(s.execute("paint.redEye", json!({"x": "nope", "y": 1})).is_err());
        assert!(s.execute("paint.redEye", json!({"points": []})).is_err());
        let huge = s.execute("paint.redEye", json!({"x": 8, "y": 8, "pupilSize": 10_000.0}));
        assert!(huge.unwrap_err().to_string().contains("512"), "window cap");
        s.execute("paint.redEye", json!({"x": 8, "y": 8, "pupilSize": 0})).ok();
        s.execute("paint.redEye", json!({"x": 8, "y": 8, "pupilSize": 101})).ok();
        let mut s = session(64, 64, 8, "rgb");
        paint_layer(&mut s, red_disc(32, 32, 8));
        assert!(s.execute("paint.redEye", json!({"x": 32, "y": 32, "pupilSize": 0})).is_ok(), "pupilSize 0 clamps");
        assert!(s.undo());
        assert!(s.execute("paint.redEye", json!({"x": 32, "y": 32, "pupilSize": 101})).is_ok(), "pupilSize 101 clamps");
    }

    #[test]
    fn disabled_without_a_paintable_target() {
        let s = crate::session();
        assert!(!s.is_enabled("paint.redEye"));
        let mut s = session(32, 32, 8, "rgb");
        assert!(s.is_enabled("paint.redEye"));
        s.execute("layer.setProps", json!({"locks": {"pixels": true}})).unwrap();
        assert!(!s.is_enabled("paint.redEye"), "locked pixels disable the tool");
        let err = s.execute("paint.redEye", json!({"x": 8, "y": 8})).unwrap_err().to_string();
        assert!(err.to_ascii_lowercase().contains("locked"), "{err}");
        let mut s = session(64, 64, 8, "rgb");
        s.execute("type.create", json!({"x": 8, "y": 24, "text": "Hi", "size": 12})).unwrap();
        assert!(!s.is_enabled("paint.redEye"));
        assert!(s.execute("paint.redEye", json!({"x": 8, "y": 8})).is_err());
    }

    #[test]
    fn several_points_are_one_history_step() {
        let mut s = session(80, 40, 8, "rgb");
        paint_layer(&mut s, |x, y| {
            if ((x - 20).abs() <= 6 && (y - 20).abs() <= 6) || ((x - 60).abs() <= 6 && (y - 20).abs() <= 6) {
                [0.95, 0.1, 0.1, 1.0]
            } else {
                [0.2, 0.2, 0.2, 1.0]
            }
        });
        let past = s.active().unwrap().history.past_len();
        s.execute("paint.redEye", json!({"points": [[20, 20], [60, 20]]})).unwrap();
        assert_eq!(s.active().unwrap().history.past_len(), past + 1);
        assert!(rgba(&s, 20, 20)[0] < 0.7);
        assert!(rgba(&s, 60, 20)[0] < 0.7);
    }

    /// A box covering more separate red regions than the 64 clicks one command applies (#12569
    /// review): the `points` form refuses an over-long list, and the box must refuse too rather than
    /// silently leave the regions past the 64th uncorrected.
    #[test]
    fn a_box_with_more_than_64_red_regions_is_refused() {
        let mut s = session(120, 100, 8, "rgb");
        // 80 separate red 3x3 blocks on a grey ground: 10 columns x 8 rows at a 12 px pitch.
        paint_layer(&mut s, |x, y| {
            let in_grid = x / 12 < 10 && y / 12 < 8;
            let on_block = (x % 12 - 3).abs().max((y % 12 - 3).abs()) <= 1;
            if in_grid && on_block { [0.95, 0.10, 0.10, 1.0] } else { [0.9, 0.9, 0.9, 1.0] }
        });
        let past = s.active().unwrap().history.past_len();
        let err = s.execute("paint.redEye", json!({"rect": [0, 0, 120, 96]})).unwrap_err().to_string();
        assert!(err.to_lowercase().contains("rect"), "{err}");
        assert!(err.contains("64"), "{err}");
        assert_eq!(s.active().unwrap().history.past_len(), past, "the refusal leaves no History state");
    }

    #[test]
    fn cmyk_document_is_refused_and_keeps_its_pixels_bit_exact() {
        let mut s = session(64, 64, 8, "cmyk");
        assert_eq!(s.active().unwrap().doc.pixel_format().mode, ColorMode::Cmyk);
        // Rich black (all four inks) around the eye: a naive RGBA round trip regenerates K.
        let disc = red_disc(32, 32, 8);
        s.edit("setup", |doc, active| {
            let b = doc.bounds();
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            let fmt = surf.format();
            let n = fmt.channels();
            let mut data = Vec::new();
            for y in b.y0..b.y1 {
                for x in b.x0..b.x1 {
                    if (x - 32).abs() <= 10 && (y - 32).abs() <= 10 {
                        data.extend(photocraft_raster::from_rgba(&fmt, disc(x, y)));
                    } else {
                        let mut px = vec![0.6f32, 0.5, 0.5, 0.7];
                        px.resize(n, 1.0);
                        data.extend(px);
                    }
                }
            }
            surf.write_region(b, &data);
            Ok(())
        })
        .unwrap();
        let raw = |s: &Session, x: i32, y: i32| {
            let d = s.active().unwrap();
            let surf = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap();
            surf.read_region(Rect::new(x, y, x + 1, y + 1))
        };
        let probes = [(32, 26), (32, 18), (2, 2), (50, 40)];
        let before: Vec<Vec<f32>> = probes.iter().map(|&(x, y)| raw(&s, x, y)).collect();
        let past = s.active().unwrap().history.past_len();
        let err = s.execute("paint.redEye", json!({"x": 32, "y": 32})).unwrap_err().to_string();
        assert_eq!(err, MODE_REFUSAL);
        for (&(x, y), b) in probes.iter().zip(&before) {
            assert_eq!(&raw(&s, x, y), b, "CMYK pixel ({x},{y}) changed");
        }
        assert_eq!(s.active().unwrap().history.past_len(), past, "no history state");
    }

    #[test]
    fn gray_document_is_refused() {
        let mut s = session(24, 24, 16, "gray");
        paint_layer(&mut s, |_, _| [0.5, 0.5, 0.5, 1.0]);
        assert_eq!(s.active().unwrap().doc.pixel_format().mode, ColorMode::Grayscale);
        let err = s.execute("paint.redEye", json!({"x": 12, "y": 12})).unwrap_err().to_string();
        assert_eq!(err, MODE_REFUSAL);
    }
}

#[cfg(test)]
#[path = "redeye_history_state_tests.rs"]
mod redeye_history_state_tests;

#[cfg(test)]
#[path = "redeye_color_mode_tests.rs"]
mod redeye_color_mode_tests;

#[cfg(test)]
#[path = "redeye_outside_selection_tests.rs"]
mod redeye_outside_selection_tests;

#[cfg(test)]
#[path = "redeye_neutral_result_tests.rs"]
mod redeye_neutral_result_tests;

#[cfg(test)]
#[path = "redeye_target_refusal_tests.rs"]
mod redeye_target_refusal_tests;
