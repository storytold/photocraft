//! Window › Patterns: folders over the pattern library (`pattern.*` owns the patterns
//! themselves), the selected pattern, and Pattern Fill layers made from it.
//!
//! Groups hold pattern **ids**. Library patterns that are in no group (newly defined or imported)
//! are shown in a trailing "Patterns" group; ids whose pattern was deleted are dropped.

use std::collections::HashSet;
use std::sync::OnceLock;

use crate::presets::PresetsExt;
use crate::presets::presets_changed;
use photocraft_color::{BlendMode, ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Document, Effect, Fill, FxCommon, LayerContent, LayerId, Pattern};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::{Value, json};

use super::{Group, always, bad, edit_groups, group_index, req_str, str_param};
use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

const UNGROUPED: &str = "Patterns";

/// Name of the top-level group appended by `pattern.presets.appendLegacy`.
pub const LEGACY_GROUP: &str = "Legacy Patterns";

/// Built-in folders for the built-in procedural patterns.
pub fn builtin_groups() -> Vec<Group<String>> {
    let lib = crate::pattern_cmds::builtin();
    let ids = |names: &[&str]| -> Vec<String> { names.iter().filter_map(|n| lib.iter().find(|p| p.name == *n).map(|p| p.id.clone())).collect() };
    vec![Group::new("Geometric", ids(&["Checkerboard", "Diagonal Lines", "Dots", "Grid"])), Group::new("Textures", ids(&["Bricks", "Weave", "Paper Noise"]))]
}

fn group_contains(g: &Group<String>, id: &String) -> bool {
    g.items.contains(id) || g.subgroups.iter().any(|sg| group_contains(sg, id))
}

fn group_all_in(g: &Group<String>, pred: &impl Fn(&String) -> bool) -> bool {
    g.items.iter().all(pred) && g.subgroups.iter().all(|sg| group_all_in(sg, pred))
}

fn retain_group(g: &mut Group<String>, ids: &[String]) {
    g.items.retain(|id| ids.contains(id));
    for sg in &mut g.subgroups {
        retain_group(sg, ids);
    }
}

/// Bring the groups in line with the library (see the module docs). Groups already in line are left unwritten: a
/// write moves the presets' revision, which the menus and the preset views rebuild on, and the Patterns panel syncs
/// in every pass it shows.
pub fn sync(s: &mut Session) {
    let lib = &s.patterns.items;
    let in_lib = |id: &String| lib.iter().any(|p| &p.id == id);
    let groups = &s.presets().pattern_groups;
    let stale = groups.iter().any(|g| !group_all_in(g, &in_lib));
    let loose: Vec<String> = lib.iter().map(|p| &p.id).filter(|id| !groups.iter().any(|g| group_contains(g, id))).cloned().collect();
    if !stale && loose.is_empty() {
        return;
    }
    // The library's ids apart from the session, which the presets borrow while they change.
    let ids: Vec<String> = lib.iter().map(|p| p.id.clone()).collect();
    let groups = &mut s.presets_mut().pattern_groups;
    for g in groups.iter_mut() {
        retain_group(g, &ids);
    }
    if !loose.is_empty() {
        let gi = group_index(groups, Some(UNGROUPED));
        if let Some(group) = groups.get_mut(gi) {
            group.items.extend(loose);
        }
    }
}

/// The selected pattern, if it is still in the library.
pub fn current(s: &Session) -> Option<&photocraft_doc::Pattern> {
    let id = s.presets().pattern.as_deref()?;
    s.patterns.items.iter().find(|p| p.id == id)
}

fn list(s: &mut Session, _: &Value) -> Result<Value> {
    sync(s);
    let items = &s.patterns.items;
    let pat_json = |ids: &[String]| -> Vec<Value> {
        ids.iter()
            .filter_map(|id| items.iter().find(|p| &p.id == id))
            .map(|p| json!({"id": p.id, "name": p.display_name(), "width": p.width, "height": p.height}))
            .collect()
    };
    let groups: Vec<Value> = s
        .presets()
        .pattern_groups
        .iter()
        .map(|g| {
            let subgroups: Vec<Value> = g.subgroups.iter().map(|sg| json!({"name": sg.name, "patterns": pat_json(&sg.items)})).collect();
            json!({"name": g.name, "patterns": pat_json(&g.items), "subgroups": subgroups})
        })
        .collect();
    Ok(json!({"groups": groups, "current": current(s).map(|p| p.id.clone())}))
}

fn pattern_key(s: &Session, p: &Value, cmd: &str) -> Result<photocraft_doc::Pattern> {
    let key = str_param(p, "pattern").unwrap_or("");
    crate::pattern_cmds::resolve(s, key).ok_or_else(|| bad(cmd, format!("no pattern \"{key}\" (see pattern.presets.list)")))
}

fn active_pattern_fill(s: &Session) -> Option<photocraft_doc::LayerId> {
    let d = s.active()?;
    let id = d.active_layer?;
    matches!(d.doc.layer(id)?.content, LayerContent::Fill(Fill::Pattern { .. })).then_some(id)
}

fn select(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "pattern.presets.select";
    let pat = pattern_key(s, p, CMD)?;
    s.presets_mut().pattern = Some(pat.id.clone());
    let mut out = json!({"pattern": pat.id, "name": pat.display_name()});
    if p.get("applyToLayer").and_then(Value::as_bool).unwrap_or(true)
        && let Some(id) = active_pattern_fill(s)
    {
        s.edit("Change Pattern Fill", |doc, _| replace_pattern(doc, id, &pat))?;
        out["layer"] = json!(id.0);
    }
    Ok(out)
}

/// Gives the Pattern Fill layer `id` the pattern `pat`, placed as the old one.
fn replace_pattern(doc: &mut Document, id: LayerId, pat: &Pattern) -> Result<()> {
    crate::pattern_cmds::ensure_in_doc(doc, pat);
    if let Some(l) = doc.layer_mut(id)
        && let LayerContent::Fill(Fill::Pattern { name, id: pid, .. }) = &mut l.content
    {
        *name = pat.name.clone();
        *pid = pat.id.clone();
    }
    Ok(())
}

const APPLY: &str = "pattern.presets.apply";

/// What a pattern dropped on the canvas does to the layer under the pointer (#31572, measured).
enum Drop {
    /// A new Pattern Fill layer directly above it, clipped to it or, above the Background and a fully locked layer, not.
    NewFill { clipped: bool },
    /// The Pattern Fill layer takes the pattern.
    Replace,
    /// The shape is filled with the pattern.
    ShapeFill,
    /// The type layer gets a Pattern Overlay.
    Overlay,
}

impl Drop {
    /// The command that makes the same edit on its own.
    fn command(&self) -> &'static str {
        match self {
            Self::NewFill { .. } => crate::pattern_fill_cmds::CREATE,
            Self::Replace => crate::pattern_fill_cmds::SET,
            Self::ShapeFill => "shape.edit",
            Self::Overlay => "layer.layerStyle.patternOverlay",
        }
    }
}

/// What a drop on layer `id` does, `None` where that was not measured: any other kind of layer, and a locked shape, type
/// or fill layer. The command then works on the active layer, as without a drop point.
fn drop_effect(doc: &Document, id: LayerId) -> Option<Drop> {
    let locks = doc.effective_locks(id);
    let locked = locks.all || locks.pixels;
    match &doc.layer(id)?.content {
        LayerContent::Raster(_) => Some(Drop::NewFill { clipped: !doc.is_background(id) && !locks.all }),
        LayerContent::Fill(Fill::Pattern { .. }) if !locked => Some(Drop::Replace),
        LayerContent::Shape(_) if !locked => Some(Drop::ShapeFill),
        LayerContent::Text(_) if !locked => Some(Drop::Overlay),
        _ => None,
    }
}

/// The document pixel `at` names.
fn drop_point(at: &Value) -> Result<(i32, i32)> {
    let pixel = |coord: &Value| coord.as_i64().and_then(|n| i32::try_from(n).ok());
    match at.as_array().map(Vec::as_slice) {
        Some([x, y]) => pixel(x).zip(pixel(y)),
        _ => None,
    }
    .ok_or_else(|| bad(APPLY, "`at` must be [x, y] in whole document pixels"))
}

/// Whether `pattern.presets.apply` with `p` leaves the document alone: a drop outside the canvas, or a point it refuses.
/// A floating selection then stays floating.
pub(crate) fn drop_does_nothing(s: &Session, id: &str, p: &Value) -> bool {
    let Some(at) = p.get("at").filter(|at| id == APPLY && !at.is_null()) else { return false };
    s.active().is_some_and(|st| drop_point(at).map_or(true, |(x, y)| !st.doc.bounds().contains(x, y)))
}

/// The layer a drop at the canvas pixel `(x, y)` goes to and what it does there, `None` where the command works on the
/// active layer.
fn drop_at(doc: &Document, x: i32, y: i32) -> Option<(LayerId, Drop)> {
    let id = super::gradients::drop_target(doc, x, y)?;
    Some((id, drop_effect(doc, id)?))
}

/// Asks the session's authorization hook for the command that makes the edit `pattern.presets.apply` with `p` would make
/// on a drop inside the canvas, before a floating selection is placed: a refused drop then leaves the piece floating and
/// adds no History step. The layer is the one the drop finds with the piece placed, as `apply` finds it, not the one in the
/// document under the piece. `apply` asks again once the piece is placed.
pub(crate) fn authorize_drop(s: &Session, id: &str, p: &Value) -> Result<()> {
    let Some(gate) = s.authorize.filter(|_| id == APPLY) else { return Ok(()) };
    let Some(at) = p.get("at").filter(|at| !at.is_null()) else { return Ok(()) };
    let (Some(st), Ok((x, y)), Ok(pat)) = (s.active(), drop_point(at), pattern_key(s, p, APPLY)) else { return Ok(()) };
    if !st.doc.bounds().contains(x, y) {
        return Ok(());
    }
    let mut q = p.clone();
    q["pattern"] = json!(pat.id);
    let placed = crate::float_cmds::displayed(st, (0, 0));
    match drop_at(placed.as_ref().unwrap_or(&st.doc), x, y) {
        Some((layer, effect)) => {
            q["layer"] = json!(layer.0);
            gate(effect.command(), &q)
        }
        None => gate(crate::pattern_fill_cmds::CREATE, &q),
    }
}

/// Applies `pat` to layer `id` as `effect` says, in one History step with the measured name.
fn drop_on(s: &mut Session, id: LayerId, effect: &Drop, pat: &Pattern, p: &Value) -> Result<LayerId> {
    let (scale, angle, link, phase) = crate::pattern_cmds::placement(APPLY, p)?;
    match *effect {
        Drop::NewFill { clipped } => {
            let default_mask = crate::commands::layer_panel_option(s, "useDefaultMasksOnFillLayers", true);
            s.edit("New Pattern Fill Layer", |doc, active| {
                let mut layer = crate::pattern_cmds::build_fill_layer(doc, pat, p, default_mask)?;
                layer.clipped = clipped;
                let anchor = if clipped { id } else { super::gradients::unclipped_drop_anchor(doc, id, &layer) };
                let new = crate::layer_place::insert_new(doc, Some(anchor), layer, crate::layer_place::Place::Above);
                if let Some(layer) = doc.layer_mut(new) {
                    layer.clipped = clipped;
                }
                *active = Some(new);
                Ok(new)
            })
        }
        Drop::Replace => s.edit("Modify Pattern Fill Layer", |doc, _| replace_pattern(doc, id, pat)).map(|()| id),
        Drop::ShapeFill => s.edit("Set Shape Layer Fill", |doc, _| {
            crate::pattern_cmds::ensure_in_doc(doc, pat);
            let Some(LayerContent::Shape(mut shape)) = doc.layer(id).map(|l| l.content.clone()) else { return Err(EngineError::NoLayer(id)) };
            let mut fill = Fill::Pattern { name: pat.name.clone(), id: pat.id.clone(), scale, angle, link, phase };
            // A shape filled with a pattern keeps how that one is placed.
            if let (Some(Fill::Pattern { scale, angle, link, phase, .. }), Fill::Pattern { scale: s, angle: a, link: l, phase: p, .. }) =
                (&shape.fill, &mut fill)
            {
                (*s, *a, *l, *p) = (*scale, *angle, *link, *phase);
            }
            shape.fill = Some(fill);
            crate::vector_cmds::refresh_shape(doc, &mut shape);
            doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?.content = LayerContent::Shape(shape);
            Ok(id)
        }),
        Drop::Overlay => s.edit("Pattern Overlay", |doc, _| {
            crate::pattern_cmds::ensure_in_doc(doc, pat);
            let layer = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
            let (name, pattern) = (pat.name.clone(), pat.id.clone());
            let overlay = Effect::PatternOverlay { common: FxCommon::new(BlendMode::Normal, 1.0), name, id: pattern, scale, angle, link, phase };
            layer.effects.enabled = true;
            layer.effects.psd_raw = None;
            let items = &mut layer.effects.items;
            match items.iter_mut().find(|effect| matches!(effect, Effect::PatternOverlay { .. })) {
                Some(existing) => *existing = overlay,
                None => items.push(overlay),
            }
            photocraft_doc::sort_effects_canonical(items);
            Ok(id)
        }),
    }
}

fn apply(s: &mut Session, p: &Value) -> Result<Value> {
    let pat = pattern_key(s, p, APPLY)?;
    let mut q = p.clone();
    q["pattern"] = json!(pat.id);
    if let Some(at) = p.get("at").filter(|at| !at.is_null()) {
        let (x, y) = drop_point(at)?;
        let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
        if !doc.bounds().contains(x, y) {
            return Ok(json!({"layer": null}));
        }
        if let Some((id, effect)) = drop_at(doc, x, y) {
            let pat = crate::pattern_cmds::resolve_param(s, APPLY, &q)?;
            // The drop answers to the session's authorization hook like the command that makes the same edit.
            if let Some(gate) = s.authorize {
                q["layer"] = json!(id.0);
                gate(effect.command(), &q)?;
            }
            return Ok(json!({"layer": drop_on(s, id, &effect, &pat, &q)?.0, "pattern": pat.id}));
        }
    }
    super::call(s, "layer.newFillLayer.pattern", q)
}

/// Put `id` right after `after` in `after`'s group or subgroup (the Patterns panel's New with a pattern selected,
/// #31578). False, changing nothing, when `id` is `after` or no group holds `after`.
fn insert_after(groups: &mut [Group<String>], id: &str, after: &str) -> bool {
    let after_key = after.to_string();
    if id.is_empty() || id == after || !groups.iter().any(|g| group_contains(g, &after_key)) {
        return false;
    }
    fn strip(g: &mut Group<String>, id: &str) {
        g.items.retain(|x| x != id);
        for sg in &mut g.subgroups {
            strip(sg, id);
        }
    }
    fn place(g: &mut Group<String>, id: &str, after: &str) -> bool {
        if let Some(i) = g.items.iter().position(|x| x == after) {
            g.items.insert(i + 1, id.to_string());
            return true;
        }
        g.subgroups.iter_mut().any(|sg| place(sg, id, after))
    }
    for g in groups.iter_mut() {
        strip(g, id);
    }
    groups.iter_mut().any(|g| place(g, id, after))
}

fn new_preset(s: &mut Session, p: &Value) -> Result<Value> {
    // `after` is a row of the library (a document's own pattern is none), looked up before Define Pattern adds a
    // pattern that could take its name.
    let after = str_param(p, "after").and_then(|key| photocraft_doc::pattern::find(&s.patterns.items, key, key).map(|q| q.id.clone()));
    // With the ids the library has now: Define Pattern gives back one of them for a capture it already holds.
    let after = after.map(|after| {
        // A library pattern not yet in a group shows in the trailing one: put it there, so it can be followed.
        sync(s);
        (after, s.patterns.items.iter().map(|q| q.id.clone()).collect::<Vec<_>>())
    });
    let r = super::call(s, "edit.definePattern", p.clone())?;
    let id = r.get("pattern").and_then(Value::as_str).unwrap_or_default().to_string();
    // Placed before the sync, which would otherwise make a trailing group for it. An `after` that names no library
    // pattern places it as if it were left out. One that does wins over `group`: a new pattern goes after it, and one
    // the library already had keeps its place.
    let placed = after.is_some_and(|(after, had)| had.contains(&id) || insert_after(&mut s.presets_mut().pattern_groups, &id, &after));
    sync(s);
    if !placed && let Some(g) = str_param(p, "group") {
        fn remove_id(gr: &mut Group<String>, id: &str) {
            gr.items.retain(|x| x != id);
            for sg in &mut gr.subgroups {
                remove_id(sg, id);
            }
        }
        for gr in &mut s.presets_mut().pattern_groups {
            remove_id(gr, &id);
        }
        let gi = group_index(&mut s.presets_mut().pattern_groups, Some(g));
        s.presets_mut().pattern_groups[gi].items.push(id.clone());
    }
    presets_changed(s);
    Ok(json!({"pattern": id}))
}

fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "pattern.presets.edit";
    sync(s);
    let action = req_str(p, "action", CMD)?.to_string();
    // Rename/delete act on the library pattern (by id or name).
    let r = match action.as_str() {
        "rename" => super::call(s, "pattern.rename", json!({"pattern": req_str(p, "preset", CMD)?, "name": req_str(p, "name", CMD)?}))?,
        "delete" => {
            let keys: Vec<String> = match p.get("preset") {
                Some(Value::Array(a)) => a
                    .iter()
                    .map(|v| v.as_str().map(str::to_string).ok_or_else(|| bad(CMD, "`preset` must contain only pattern ids or names")))
                    .collect::<Result<_>>()?,
                _ => vec![req_str(p, "preset", CMD)?.to_string()],
            };
            if keys.is_empty() {
                return Err(bad(CMD, "missing `preset`"));
            }
            // Resolve every reference first. Deleting as we go left the library partly
            // removed when a later name was missing, and Undo cannot put a preset back (#4103).
            let mut ids = Vec::new();
            for k in &keys {
                // Only library patterns can be deleted here; a document-only pattern must
                // fail the whole batch up front rather than midway through it.
                let id = photocraft_doc::pattern::find(&s.patterns.items, k, k)
                    .map(|q| q.id.clone())
                    .ok_or_else(|| bad(CMD, format!("no library pattern \"{k}\"")))?;
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
            for id in &ids {
                super::call(s, "pattern.delete", json!({"pattern": id}))?;
            }
            json!({"deleted": ids.len()})
        }
        "deleteGroup" => {
            // Deleting a folder (or subgroup) deletes its patterns too, unless another remaining group holds them.
            let g = req_str(p, "group", CMD)?;
            let gone = if let Some(parent_name) = str_param(p, "parent") {
                let gi =
                    s.presets().pattern_groups.iter().position(|x| x.name == parent_name).ok_or_else(|| bad(CMD, format!("no group \"{parent_name}\"")))?;
                let si = s.presets().pattern_groups[gi]
                    .subgroups
                    .iter()
                    .position(|x| x.name == g)
                    .ok_or_else(|| bad(CMD, format!("no subgroup \"{g}\" in \"{parent_name}\"")))?;
                s.presets_mut().pattern_groups[gi].subgroups.remove(si)
            } else {
                let i = s.presets().pattern_groups.iter().position(|x| x.name == g).ok_or_else(|| bad(CMD, format!("no group \"{g}\"")))?;
                s.presets_mut().pattern_groups.remove(i)
            };
            let gone_ids: HashSet<String> = gone.all_items().into_iter().cloned().collect();
            let still_used: HashSet<String> = s.presets().pattern_groups.iter().flat_map(|gr| gr.all_items()).cloned().collect();
            // The count is what leaves the library: a pattern another remaining group lists stays, and an id the library does not hold was never there.
            let before = s.patterns.items.len();
            s.patterns.items.retain(|q| !gone_ids.contains(&q.id) || still_used.contains(&q.id));
            let deleted = before - s.patterns.items.len();
            json!({"group": g, "deleted": deleted})
        }
        "move" => {
            let key = req_str(p, "preset", CMD)?;
            let id = crate::pattern_cmds::resolve_id(s, key).ok_or_else(|| bad(CMD, format!("no pattern \"{key}\"")))?;
            let mut q = p.clone();
            q["preset"] = json!(id);
            edit_groups(&mut s.presets_mut().pattern_groups, "move", &q, CMD)?
        }
        a => edit_groups(&mut s.presets_mut().pattern_groups, a, p, CMD)?,
    };
    sync(s);
    presets_changed(s);
    Ok(r)
}

// ------------------------------------------------------------------ extra pattern set (#31583)

fn hash01(x: u32, y: u32, seed: u32) -> f32 {
    let mut h = x.wrapping_mul(0x8da6_b343) ^ y.wrapping_mul(0xd816_3841) ^ seed.wrapping_mul(0xcb1a_b31f);
    h ^= h >> 13;
    h = h.wrapping_mul(0x5bd1_e995);
    h ^= h >> 15;
    (h & 0xffff) as f32 / 65535.0
}

fn periodic_noise(x: u32, y: u32, w: u32, h: u32, cell: u32, seed: u32) -> f32 {
    let (cx, cy) = (x / cell, y / cell);
    let (fx, fy) = ((x % cell) as f32 / cell as f32, (y % cell) as f32 / cell as f32);
    let (nx, ny) = ((w / cell).max(1), (h / cell).max(1));
    let v = |i: u32, j: u32| hash01(i % nx, j % ny, seed);
    let smooth = |t: f32| t * t * (3.0 - 2.0 * t);
    let (sx, sy) = (smooth(fx), smooth(fy));
    let a = v(cx, cy) + (v(cx + 1, cy) - v(cx, cy)) * sx;
    let b = v(cx, cy + 1) + (v(cx + 1, cy + 1) - v(cx, cy + 1)) * sx;
    a + (b - a) * sy
}

fn procedural(name: &str, w: u32, h: u32, f: impl Fn(u32, u32) -> [f32; 3]) -> Pattern {
    let fmt = PixelFormat::new(ColorMode::Rgb, SampleType::U8, false);
    let mut surface = Surface::new(fmt);
    let mut px = Vec::with_capacity((w * h * 3) as usize);
    for y in 0..h {
        for x in 0..w {
            let [r, g, b] = f(x, y);
            px.extend_from_slice(&[r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0)]);
        }
    }
    surface.write_region(Rect::new(0, 0, w as i32, h as i32), &px);
    Pattern::new(name, surface, w, h)
}

fn fnv64(h: u64, bytes: &[u8]) -> u64 {
    bytes.iter().fold(h, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3))
}

fn derived_id(base_id: &str, copy: u32) -> String {
    let tag = copy.to_le_bytes();
    let h1 = fnv64(fnv64(0xcbf2_9ce4_8422_2325, base_id.as_bytes()), &tag);
    let h2 = fnv64(fnv64(0x8422_2325_cbf2_9ce4, &tag), base_id.as_bytes());
    format!("{:08x}-{:04x}-{:04x}-{:04x}-{:012x}", (h1 >> 32) as u32, (h1 >> 16) as u16, h1 as u16, (h2 >> 48) as u16, h2 & 0xffff_ffff_ffff)
}

fn build_legacy_set() -> Vec<(&'static str, Vec<Pattern>)> {
    use std::f32::consts::TAU;
    let gray = |v: f32| [v, v, v];

    let geometric = vec![
        procedural("Diamond Lattice", 16, 16, |x, y| {
            let on = (x + y) % 16 == 0 || (x + 16 - y) % 16 == 0;
            if on { [0.22, 0.24, 0.28] } else { [0.95, 0.94, 0.91] }
        }),
        procedural("Hexagons", 24, 24, |x, y| {
            // Seamless Voronoi hex lattice on a 24×24 torus.
            let centers = [(0.0_f32, 0.0_f32), (12.0, 0.0), (6.0, 12.0), (18.0, 12.0)];
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let mut d1 = f32::MAX;
            let mut d2 = f32::MAX;
            for &(cx, cy) in &centers {
                let mut dx = (px - cx).abs();
                let mut dy = (py - cy).abs();
                if dx > 12.0 {
                    dx = 24.0 - dx;
                }
                if dy > 12.0 {
                    dy = 24.0 - dy;
                }
                let d = (dx * dx + dy * dy).sqrt();
                if d < d1 {
                    d2 = d1;
                    d1 = d;
                } else if d < d2 {
                    d2 = d;
                }
            }
            let edge = ((d2 - d1) / 1.4).clamp(0.0, 1.0);
            [0.24 + 0.70 * edge, 0.28 + 0.67 * edge, 0.34 + 0.62 * edge]
        }),
        procedural("Herringbone", 16, 16, |x, y| {
            let half = x / 8;
            let lx = x % 8;
            let band = if half == 0 { (lx + y) % 8 } else { (8 - lx + y) % 8 };
            if band < 2 { [0.25, 0.28, 0.32] } else { [0.89, 0.87, 0.83] }
        }),
        procedural("Crosshatch", 16, 16, |x, y| {
            let a = (x + y) % 8 == 0;
            let b = (x + 16 - y) % 8 == 0;
            gray(if a && b {
                0.25
            } else if a || b {
                0.52
            } else {
                0.96
            })
        }),
        procedural("Concentric Rings", 32, 32, |x, y| {
            let (dx, dy) = (x as f32 + 0.5 - 16.0, y as f32 + 0.5 - 16.0);
            let r = (dx * dx + dy * dy).sqrt();
            let ring = (r * TAU / 8.0).cos() * 0.5 + 0.5;
            [0.26 + 0.66 * ring, 0.34 + 0.60 * ring, 0.44 + 0.52 * ring]
        }),
        procedural("Chevron Waves", 16, 16, |x, y| {
            let tri = if x < 8 { x } else { 15 - x };
            let phase = (y + tri) % 8;
            if phase < 3 { [0.18, 0.36, 0.52] } else { [0.92, 0.94, 0.96] }
        }),
        procedural("Pin Stripes", 8, 8, |x, _| if x == 0 { [0.22, 0.24, 0.28] } else { [0.95, 0.95, 0.96] }),
        procedural("Polka Grid", 16, 16, |x, y| {
            let centres = [(4.0_f32, 4.0_f32), (12.0, 12.0)];
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let d = centres
                .iter()
                .map(|&(cx, cy)| {
                    let dx = (px - cx).abs().min(16.0 - (px - cx).abs());
                    let dy = (py - cy).abs().min(16.0 - (py - cy).abs());
                    (dx * dx + dy * dy).sqrt()
                })
                .fold(f32::MAX, f32::min);
            let t = (d - 2.4).clamp(0.0, 1.0);
            [0.22 + 0.74 * t, 0.32 + 0.64 * t, 0.54 + 0.43 * t]
        }),
    ];

    let weaves = vec![
        procedural("Twill", 16, 16, |x, y| {
            let p = (x + y) % 8;
            let shade = if p < 4 { 0.42 + 0.14 * (p as f32 / 3.0) } else { 0.74 - 0.10 * ((p - 4) as f32 / 3.0) };
            [shade * 0.92, shade * 0.96, shade]
        }),
        procedural("Basket Weave", 16, 16, |x, y| {
            let (bx, by) = (x / 8, y / 8);
            let horiz = (bx + by) % 2 == 0;
            let (u, v) = if horiz { (x % 8, y % 8) } else { (y % 8, x % 8) };
            let seam = v % 4 == 0 || u == 0;
            let arch = 1.0 - ((u as f32 - 3.5) / 4.0).abs() * 0.35;
            let base = if seam { 0.46 } else { 0.78 * arch };
            [base, base * 0.88, base * 0.70]
        }),
        procedural("Linen", 32, 32, |x, y| {
            let warp = 0.06 * ((x % 2) as f32 - 0.5) + 0.05 * hash01(x, 0, 11);
            let weft = 0.06 * ((y % 2) as f32 - 0.5) + 0.05 * hash01(0, y, 17);
            let grain = (hash01(x, y, 23) - 0.5) * 0.05;
            let v = 0.84 + warp + weft + grain;
            [v, v * 0.96, v * 0.89]
        }),
        procedural("Burlap", 32, 32, |x, y| {
            let over = ((x / 4) + (y / 4)) % 2 == 0;
            let edge = x % 4 == 0 || y % 4 == 0;
            let n = (hash01(x, y, 31) - 0.5) * 0.14;
            let base = if edge {
                0.42
            } else if over {
                0.68
            } else {
                0.60
            };
            [base + n, (base + n) * 0.84, (base + n) * 0.62]
        }),
        procedural("Tartan", 32, 32, |x, y| {
            let stripe = |t: u32| -> [f32; 3] {
                if t < 6 {
                    [0.58, 0.16, 0.18]
                } else if t < 8 {
                    [0.86, 0.74, 0.24]
                } else if t < 20 {
                    [0.14, 0.32, 0.24]
                } else if t < 22 {
                    [0.12, 0.16, 0.26]
                } else {
                    [0.20, 0.38, 0.30]
                }
            };
            let a = stripe(x);
            let b = stripe(y);
            let mix = if (x + y) % 2 == 0 { 0.65 } else { 0.35 };
            [a[0] * mix + b[0] * (1.0 - mix), a[1] * mix + b[1] * (1.0 - mix), a[2] * mix + b[2] * (1.0 - mix)]
        }),
        procedural("Canvas", 24, 24, |x, y| {
            let thread_x = ((x as f32 / 3.0) * TAU).sin() * 0.06;
            let thread_y = ((y as f32 / 3.0) * TAU).sin() * 0.06;
            let fine = (periodic_noise(x, y, 24, 24, 4, 41) - 0.5) * 0.10;
            let v = 0.82 + thread_x + thread_y + fine;
            [v, v * 0.95, v * 0.86]
        }),
    ];

    let surfaces = vec![
        procedural("Stone Grain", 64, 64, |x, y| {
            let n1 = periodic_noise(x, y, 64, 64, 16, 51);
            let n2 = periodic_noise(x, y, 64, 64, 4, 53);
            let speck = hash01(x, y, 59);
            let v = 0.48
                + 0.22 * n1
                + 0.14 * n2
                + if speck > 0.92 {
                    0.12
                } else if speck < 0.08 {
                    -0.14
                } else {
                    0.0
                };
            [v * 0.98, v * 0.97, v * 0.94]
        }),
        procedural("Wood Planks", 64, 32, |x, y| {
            let plank = y / 16;
            let seam = y % 16 == 0 || (x + plank * 32) % 64 == 0;
            let wobble = periodic_noise(x, y, 64, 32, 8, 61) * 2.5;
            let rings = (((y as f32 + wobble) / 16.0) * TAU * 2.0).sin() * 0.5 + 0.5;
            let fine = (hash01(x, y / 2, 67) - 0.5) * 0.06;
            if seam {
                [0.24, 0.16, 0.10]
            } else {
                let t = 0.46 + 0.20 * rings + fine;
                [t * 1.12, t * 0.78, t * 0.48]
            }
        }),
        procedural("Brushed Metal", 64, 32, |x, y| {
            let streak = periodic_noise(x, y, 64, 32, 16, 71) * 0.14;
            let row = (hash01(0, y, 73) - 0.5) * 0.16;
            let fine = (hash01(x / 4, y, 79) - 0.5) * 0.08;
            let v = 0.70 + streak + row + fine;
            [v * 0.96, v * 0.98, v]
        }),
        procedural("Stucco", 64, 64, |x, y| {
            let coarse = periodic_noise(x, y, 64, 64, 16, 83);
            let mid = periodic_noise(x, y, 64, 64, 8, 89);
            let fine = periodic_noise(x, y, 64, 64, 2, 97);
            let v = 0.72 + 0.14 * coarse + 0.10 * mid + 0.06 * fine;
            [v, v * 0.96, v * 0.90]
        }),
        procedural("Slate Tiles", 32, 32, |x, y| {
            let row = y / 16;
            let tx = (x + if row % 2 == 1 { 16 } else { 0 }) % 32;
            let grout = y % 16 == 0 || tx == 0;
            let tile_tone = (hash01(tx / 16, row, 101) - 0.5) * 0.10;
            let grain = (periodic_noise(x, y, 32, 32, 4, 103) - 0.5) * 0.08;
            if grout {
                [0.20, 0.22, 0.24]
            } else {
                let v = 0.38 + tile_tone + grain;
                [v * 0.92, v * 0.96, v * 1.04]
            }
        }),
        procedural("Sandstone", 64, 64, |x, y| {
            let warp = (periodic_noise(x, y, 64, 64, 16, 107) - 0.5) * 8.0;
            let strata = (((y as f32 + warp) / 64.0) * TAU * 3.0).sin() * 0.08;
            let grit = (periodic_noise(x, y, 64, 64, 4, 109) - 0.5) * 0.10;
            let v = 0.78 + strata + grit;
            [v, v * 0.87, v * 0.70]
        }),
    ];

    let halftones = vec![
        procedural("Coarse Halftone", 16, 16, |x, y| {
            let centers = [(4.0_f32, 4.0_f32), (12.0, 12.0)];
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let d = centers
                .iter()
                .map(|&(cx, cy)| {
                    let dx = (px - cx).abs().min(16.0 - (px - cx).abs());
                    let dy = (py - cy).abs().min(16.0 - (py - cy).abs());
                    (dx * dx + dy * dy).sqrt()
                })
                .fold(f32::MAX, f32::min);
            gray((d - 3.6).clamp(0.0, 1.0))
        }),
        procedural("Fine Halftone", 8, 8, |x, y| {
            let centers = [(2.0_f32, 2.0_f32), (6.0, 6.0)];
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let d = centers
                .iter()
                .map(|&(cx, cy)| {
                    let dx = (px - cx).abs().min(8.0 - (px - cx).abs());
                    let dy = (py - cy).abs().min(8.0 - (py - cy).abs());
                    (dx * dx + dy * dy).sqrt()
                })
                .fold(f32::MAX, f32::min);
            gray((d - 1.6).clamp(0.0, 1.0))
        }),
        procedural("Line Screen", 8, 8, |_, y| {
            let d = ((y as f32 + 0.5) - 4.0).abs();
            gray((d - 1.2).clamp(0.0, 1.0))
        }),
        procedural("Cross Screen", 12, 12, |x, y| {
            let a = ((x + y) % 12) as f32;
            let b = ((x + 12 - y) % 12) as f32;
            let da = a.min(12.0 - a);
            let db = b.min(12.0 - b);
            gray((da.min(db) - 0.9).clamp(0.0, 1.0))
        }),
        procedural("Stipple", 32, 32, |x, y| {
            let v = hash01(x, y, 127);
            gray(if v < 0.22 {
                0.15
            } else if v < 0.34 {
                0.55
            } else {
                0.96
            })
        }),
        procedural("Micro Grid", 8, 8, |x, y| gray(if x % 4 == 0 && y % 4 == 0 { 0.20 } else { 0.95 })),
    ];

    vec![("Geometric", geometric), ("Weaves", weaves), ("Surfaces", surfaces), ("Halftones", halftones)]
}

/// The most copies of the set `append_legacy` derives ids for, which [`is_legacy_pattern`] recognises: a further append is refused.
const LEGACY_COPIES_RECOGNISED: u32 = 256;

/// Whether `pattern` is one of the patterns `pattern.presets.appendLegacy` adds: a template's name and its id, or the id
/// a later append derived for it. A pattern the user named alike is not (its id differs), and a panel shows it as typed.
pub fn is_legacy_pattern(pattern: &Pattern) -> bool {
    legacy_templates()
        .iter()
        .flat_map(|(_, list)| list)
        .any(|t| t.name == pattern.name && (t.id == pattern.id || (2..=LEGACY_COPIES_RECOGNISED).any(|copy| derived_id(&t.id, copy) == pattern.id)))
}

/// The patterns `pattern.presets.appendLegacy` adds, as its first append names them.
pub fn legacy_patterns() -> Vec<Pattern> {
    legacy_templates().iter().flat_map(|(_, list)| list.iter().cloned()).collect()
}

fn legacy_templates() -> &'static Vec<(&'static str, Vec<Pattern>)> {
    static LEGACY: OnceLock<Vec<(&'static str, Vec<Pattern>)>> = OnceLock::new();
    LEGACY.get_or_init(build_legacy_set)
}

fn append_legacy(s: &mut Session, _: &Value) -> Result<Value> {
    // No `sync` here: while the preset store loads, the saved folders name patterns the library does not hold yet, and a
    // sync would drop them. The store attach and the panel sync when the library is whole.
    let mut taken: HashSet<String> = s.patterns.items.iter().map(|p| p.id.clone()).collect();
    for g in &s.presets().pattern_groups {
        for id in g.all_items() {
            taken.insert(id.clone());
        }
    }
    let mut subgroups = Vec::new();
    // The patterns are added once every id is found, so a refusal part-way leaves the library as it was.
    let mut added = Vec::new();
    for (sub_name, patterns) in legacy_templates() {
        let mut ids = Vec::with_capacity(patterns.len());
        for template in patterns {
            let mut pat = template.clone();
            if taken.contains(&pat.id) {
                let mut copy = 2u32;
                let fresh = loop {
                    // `is_legacy_pattern` recognises the copies up to this many; a later one would show untranslated.
                    if copy > LEGACY_COPIES_RECOGNISED {
                        return Err(bad(
                            "pattern.presets.appendLegacy",
                            format!("the library already holds {LEGACY_COPIES_RECOGNISED} copies of the legacy set"),
                        ));
                    }
                    let candidate = derived_id(&template.id, copy);
                    if !taken.contains(&candidate) {
                        break candidate;
                    }
                    copy += 1;
                };
                pat.id = fresh;
            }
            taken.insert(pat.id.clone());
            ids.push(pat.id.clone());
            added.push(pat);
        }
        subgroups.push(Group::new(sub_name, ids));
    }
    for pat in added {
        // A saved pattern that once held this id may still be listed as a stored preview, which `full` would read instead.
        s.patterns.stored.remove(&pat.id);
        s.patterns.items.push(pat);
    }
    // A repeat append takes a name of its own ("Legacy Patterns 2", ...), so the panel and the group commands, which
    // address a folder by its name, reach each copy and never the first one of the same name.
    let name = super::unique_name_by(LEGACY_GROUP, |n| s.presets().pattern_groups.iter().any(|g| g.name == n));
    let mut group = Group::new(name.as_str(), Vec::new());
    group.subgroups = subgroups;
    s.presets_mut().pattern_groups.push(group);
    presets_changed(s);
    let total: usize = s.presets().pattern_groups.iter().map(Group::item_count).sum();
    Ok(json!({"group": name, "groups": s.presets().pattern_groups.len(), "patterns": total}))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "pattern.presets.list",
            label: "Pattern Presets",
            menu: &[],
            shortcut: None,
            params: "{} → {groups:[{name,patterns:[{id,name,width,height}],subgroups:[{name,patterns:[...]}]}],current}",
            enabled: always,
            run: list,
            journal: false,
        },
        CommandSpec {
            id: "pattern.presets.select",
            label: "Select Pattern",
            menu: &[],
            shortcut: None,
            params: r##"{"pattern":id|name,"applyToLayer":bool=true (also changes a selected Pattern Fill layer)} (Fill and new Pattern Fill layers default to it)"##,
            enabled: always,
            run: select,
            journal: true,
        },
        CommandSpec {
            id: "pattern.presets.apply",
            label: "New Pattern Fill Layer from Preset",
            menu: &[],
            shortcut: None,
            params: r##"{"pattern":id|name?=selected,"scale":1..1000=100,"angle":deg=0,"at":[x,y]? (a drop on the canvas, in document pixels: the topmost visible layer with content there takes the pattern: a pixel layer a new fill layer above it, a shape its fill, a Pattern Fill layer or a shape already filled with a pattern the pattern alone, a type layer a Pattern Overlay; outside the canvas nothing changes. A new fill layer above the active layer without `at`, and also with it where nothing visible or another kind of layer is there, or a locked shape, type or fill layer)} → {layer}"##,
            // The gate of the command it runs, so a refusal comes before a floating selection drops.
            enabled: crate::pattern_cmds::new_fill_layer_enabled,
            run: apply,
            journal: true,
        },
        CommandSpec {
            id: "pattern.presets.new",
            label: "New Pattern Preset",
            menu: &[],
            shortcut: None,
            params: r##"{"name":str?,"group":name?,"after":id|name?,"rect":[x0,y0,x1,y1]?} (Define Pattern from the selection/canvas into a group; after: a new pattern goes right after that library pattern in its group (the Patterns panel passes its selection) and one the library already has stays where it is, both whatever group says; one naming no library pattern is ignored)"##,
            enabled: super::has_doc,
            run: new_preset,
            journal: true,
        },
        CommandSpec {
            id: "pattern.presets.edit",
            label: "Edit Pattern Presets",
            menu: &[],
            shortcut: None,
            params: super::GROUP_EDIT_PARAMS,
            enabled: always,
            run: edit,
            journal: true,
        },
        CommandSpec {
            id: "pattern.presets.appendLegacy",
            label: "Append Legacy Patterns",
            menu: &[],
            shortcut: None,
            params: r##"{} → {"group" (the appended group's name: "Legacy Patterns", then "Legacy Patterns 2"... when that name is taken),"groups","patterns"}"##,
            enabled: always,
            run: append_legacy,
            journal: true,
        },
    ]
}

#[cfg(test)]
#[path = "pattern_insert_position_tests.rs"]
mod pattern_insert_position_tests;

#[cfg(test)]
#[path = "pattern_extra_set_tests.rs"]
mod pattern_extra_set_tests;
