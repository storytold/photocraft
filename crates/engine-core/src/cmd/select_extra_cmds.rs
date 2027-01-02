//! Select › Sky, Select › Isolate Layers and Select › Transform Selection.
//!
//! * `select.sky` runs the classical sky segmentation of `photocraft_algo::segment::sky` on the
//!   composite (or the active layer) and combines it with the selection.
//! * `select.isolateLayers` toggles the Layers panel filter's Selected type (#10882): it takes the
//!   selected layers as the set that type lists ([`crate::DocState::isolated_layers`], view state).
//! * `view.showActiveLayerOnly` toggles the canvas counterpart (#9705): the canvas draws only the
//!   active layer ([`active_layer_only`]) while the Layers panel keeps every row
//!   ([`crate::DocState::active_layer_only`], view state).
//! * `select.transformSelection` transforms the selection outline/mask only (not pixels): a
//!   quad (distort / perspective), an affine matrix, scale / rotate / skew / move about a
//!   reference point, or a warp (same params as `edit.transform.warp`).

use std::collections::HashSet;

use photocraft_algo::segment::sky::{self, SkyParams};
use photocraft_algo::segment::{Sampler, SurfaceSampler};
use photocraft_algo::selection::{SelectionMode, combine_region};
use photocraft_algo::transform::{Homography, Interp};
use photocraft_algo::warp::{Fold, warp_mesh_gray_checked};
use photocraft_doc::{Document, Layer, LayerId};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{DocState, EngineError, Result, Session};

pub(crate) fn subject_or_sky_enabled(s: &Session) -> std::result::Result<(), String> {
    match s.active().ok_or("no document open")?.doc.mode {
        photocraft_doc::ColorMode::Indexed => Err("not available in Indexed Color mode".into()),
        photocraft_doc::ColorMode::Bitmap => Err("not available in Bitmap mode".into()),
        _ => Ok(()),
    }
}
fn has_selection(s: &Session) -> std::result::Result<(), String> {
    s.active().filter(|d| d.doc.selection.is_some()).map(|_| ()).ok_or_else(|| "no selection".into())
}
fn can_isolate(s: &Session) -> std::result::Result<(), String> {
    let Some(st) = s.active() else { return Err("no document open".into()) };
    if st.active_layer.is_some() || st.doc.selection.is_none() { Ok(()) } else { Err("no active layer".into()) }
}
fn f(p: &Value, k: &str, d: f64) -> f64 {
    p.get(k).and_then(Value::as_f64).unwrap_or(d)
}
fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

struct CompositeSampler<'a>(&'a Document);

impl Sampler for CompositeSampler<'_> {
    fn rgba(&self, r: Rect) -> Vec<[f32; 4]> {
        photocraft_compose::render(self.0, r).into_px()
    }
}

// ---------------------------------------------------------------- Sky

fn select_sky(s: &mut Session, p: &Value) -> Result<Value> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let doc = d.doc.clone();
    let canvas = doc.bounds();
    let params = SkyParams { threshold: f(p, "threshold", 50.0) as f32, softness: f(p, "softness", 50.0) as f32 };
    let all = p.get("sampleAllLayers").and_then(Value::as_bool).unwrap_or(true);
    let layer = d.active_layer.and_then(|id| doc.layer(id)).and_then(|l| l.surface());
    let region = match (all, layer) {
        (false, Some(surf)) => sky::select_sky(&SurfaceSampler(surf), canvas, params),
        _ => sky::select_sky(&CompositeSampler(&doc), canvas, params),
    };
    let m = p.get("mode").and_then(Value::as_str).unwrap_or("replace");
    let m = SelectionMode::parse(if m == "new" { "replace" } else { m });
    let Some(region) = region else {
        // Photoshop reports "No sky was detected" and leaves the selection alone.
        return Ok(json!({ "selected": doc.selection.is_some(), "changed": false, "coverage": 0.0, "message": "No sky was detected" }));
    };
    let total: f64 = region.mask.iter().map(|v| f64::from(*v) / 255.0).sum();
    let coverage = total / (canvas.width() as f64 * canvas.height() as f64).max(1.0);
    let b = region.bbox;
    let selected = s.edit("Select Sky", |doc, _| {
        doc.selection = combine_region(doc.selection.as_ref(), Some(&region), m);
        Ok(doc.selection.is_some())
    })?;
    Ok(json!({ "selected": selected, "changed": true, "coverage": coverage, "bounds": [b.x0, b.y0, b.width() as i32, b.height() as i32] }))
}

// ---------------------------------------------------------------- Isolate Layers

fn isolate_layers(s: &mut Session, p: &Value) -> Result<Value> {
    let st = s.active_mut().ok_or(EngineError::NoDocument)?;
    let on = p.get("on").and_then(Value::as_bool).unwrap_or(st.isolated_layers.is_empty());
    st.isolated_layers = if on { st.selected_layers().to_vec() } else { Vec::new() };
    st.isolated_removed.clear();
    // A filter of the Layers panel's rows, but turning it on or off marks the document modified.
    st.bump_view_revision(false);
    Ok(json!({ "isolated": !st.isolated_layers.is_empty(), "layers": st.isolated_layers.iter().map(|l| l.0).collect::<Vec<_>>() }))
}

/// Whether a Layers panel row for `id` is listed under isolation (ancestors of an isolated layer
/// stay visible so it can be shown in place).
pub fn isolation_shows(doc: &Document, isolated: &[LayerId], id: LayerId) -> bool {
    if isolated.is_empty() || isolated.contains(&id) {
        return true;
    }
    // `id` is an ancestor of an isolated layer: walk each one's parents in the layer index.
    let index = doc.layers.index();
    isolated.iter().any(|&iso| std::iter::successors(index.parent(iso), |&p| index.parent(p)).any(|p| p == id))
}

/// Add the layers the document holds and `before` did not to the isolation list (#27799): a layer an edit makes
/// is listed with the isolated ones. Runs before [`prune_isolation`], so an edit that replaces the
/// last isolated layer (Convert to Smart Object) keeps the isolation. Does nothing while the list is empty (off).
pub(crate) fn isolate_new_layers(st: &mut DocState, before: &Document) {
    if st.isolated_layers.is_empty() {
        return;
    }
    let doc = st.doc.clone();
    st.isolated_layers.extend(doc.walk().into_iter().map(|(_, _, l)| l.id).filter(|id| before.layer(*id).is_none()));
}

/// Drop the ids of layers the document no longer holds from the isolation list (#23516): removing
/// an isolated layer drops it from the isolation, and the isolation ends when its last one went,
/// so the Layers panel never filters to rows that are gone. Isolation is view state keyed on layer
/// ids, like the Layers panel's selection, which [`crate::fix_selection`] keeps valid; it runs
/// there after the document or a history state replaced it. A dropped layer that is back (undo of
/// its delete, redo of its creation) is listed again (#27800): ids are never reused, so it is the
/// same layer.
pub(crate) fn prune_isolation(st: &mut DocState) {
    if st.isolated_layers.is_empty() && st.isolated_removed.is_empty() {
        return;
    }
    let mut seen = std::collections::HashSet::new();
    let listed = std::mem::take(&mut st.isolated_layers).into_iter().chain(std::mem::take(&mut st.isolated_removed)).filter(|id| seen.insert(*id));
    (st.isolated_layers, st.isolated_removed) = listed.partition(|id| st.doc.layer(*id).is_some());
}

// ---------------------------------------------------------------- Show Active Layer Only

/// View › Show Active Layer Only (#9705): the canvas draws only the active layer, and follows it
/// when another layer becomes active. The layers keep their own visibility, so nothing is added to
/// the history, the document is not marked modified, and a save is unchanged; the Layers panel
/// keeps listing every layer (Select › Isolate Layers is the one that filters its rows).
fn show_active_layer_only(s: &mut Session, p: &Value) -> Result<Value> {
    let st = s.active_mut().ok_or(EngineError::NoDocument)?;
    let on = match p.get("on") {
        None | Some(Value::Null) => !st.active_layer_only,
        Some(v) => v.as_bool().ok_or_else(|| bad("view.showActiveLayerOnly", "`on` must be true or false"))?,
    };
    st.active_layer_only = on;
    Ok(json!({ "on": on, "layer": st.active_layer.map(|l| l.0) }))
}

/// `doc` as the canvas draws it under View › Show Active Layer Only: every layer hidden but
/// `active`, the groups that hold it and the base of each of their clipping groups, so the active
/// layer draws in place, through its groups and onto its clipping base. Layers inside `active` (a
/// group) keep their own visibility, and no hidden layer is shown. `doc` is the session document
/// `session_doc` or a preview of it: a layer only the preview has (an adjustment preview's
/// temporary layer, a gradient's new layer, the inks of a Duotone document) is not one of the
/// document's layers and stays as the preview has it. `None` when `doc` has no layer `active`.
pub fn active_layer_only(doc: &Document, session_doc: &Document, active: LayerId) -> Option<Document> {
    let path = doc.path_of(active)?;
    let known: HashSet<LayerId> = session_doc.walk().into_iter().map(|(_, _, l)| l.id).collect();
    let mut shown = doc.clone();
    hide_beside(shown.layers.as_mut_slice(), &path, &known);
    Some(shown)
}

/// Hide every layer of `level` (one stack, bottom to top) that is one of the `known` layers but
/// the one at `path`'s first index and its clipping base, then do the same inside it along the
/// rest of `path`.
fn hide_beside(level: &mut [Layer], path: &[usize], known: &HashSet<LayerId>) {
    let Some((&at, rest)) = path.split_first() else { return };
    let base = clip_base(level, at);
    for (i, layer) in level.iter_mut().enumerate() {
        if i != at && Some(i) != base && known.contains(&layer.id) {
            layer.visible = false;
        }
    }
    if let Some(children) = level.get_mut(at).and_then(Layer::children_mut) {
        hide_beside(children, rest, known);
    }
}

/// The base of the clipping group the layer at `at` of `level` (bottom to top) belongs to: the
/// nearest unclipped layer below it. `None` when that layer is not clipped.
fn clip_base(level: &[Layer], at: usize) -> Option<usize> {
    if !level.get(at)?.clipped {
        return None;
    }
    level.get(..at)?.iter().rposition(|l| !l.clipped)
}

// ---------------------------------------------------------------- Transform Selection

/// The point the scale / rotate / skew params pivot about: a named point of the frame `r` or
/// `[x, y]`; missing (or null) is the centre. Anything else is an error, not a silent centre.
pub(crate) fn reference_point(cmd: &str, p: &Value, r: [f64; 4]) -> Result<[f64; 2]> {
    let (x0, y0, x1, y1) = (r[0], r[1], r[2], r[3]);
    let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    let unknown = || bad(cmd, "`reference` must be one of center|topLeft|top|topRight|left|right|bottomLeft|bottom|bottomRight or [x, y]");
    Ok(match p.get("reference") {
        None | Some(Value::Null) => [cx, cy],
        Some(Value::Array(a)) => match a.as_slice() {
            [x, y] => match (x.as_f64(), y.as_f64()) {
                (Some(x), Some(y)) if x.is_finite() && y.is_finite() => [x, y],
                _ => return Err(unknown()),
            },
            _ => return Err(unknown()),
        },
        Some(Value::String(k)) => match k.as_str() {
            "center" => [cx, cy],
            "topLeft" => [x0, y0],
            "top" => [cx, y0],
            "topRight" => [x1, y0],
            "left" => [x0, cy],
            "right" => [x1, cy],
            "bottomLeft" => [x0, y1],
            "bottom" => [cx, y1],
            "bottomRight" => [x1, y1],
            _ => return Err(unknown()),
        },
        Some(_) => return Err(unknown()),
    })
}

fn quad(p: &Value) -> Option<[[f64; 2]; 4]> {
    let a = p.get("quad").or_else(|| p.get("corners"))?.as_array()?;
    if a.len() != 4 {
        return None;
    }
    let mut q = [[0.0; 2]; 4];
    for (i, v) in a.iter().enumerate() {
        let c = v.as_array()?;
        q[i] = [c.first()?.as_f64()?, c.get(1)?.as_f64()?];
    }
    Some(q)
}

/// The homography of the scale / rotate / skew / move params about the reference point.
fn affine_params(cmd: &str, p: &Value, r: [f64; 4]) -> Result<Homography> {
    let [px, py] = reference_point(cmd, p, r)?;
    let (sx, sy) = (f(p, "scaleX", 100.0) / 100.0, f(p, "scaleY", 100.0) / 100.0);
    let a = f(p, "rotate", 0.0).to_radians();
    let (kx, ky) = (f(p, "skewX", 0.0).to_radians().tan(), f(p, "skewY", 0.0).to_radians().tan());
    let (dx, dy) = (f(p, "dx", f(p, "x", 0.0)), f(p, "dy", f(p, "y", 0.0)));
    let t = |x: f64, y: f64| Homography([1.0, 0.0, x, 0.0, 1.0, y, 0.0, 0.0, 1.0]);
    let (sa, ca) = a.sin_cos();
    let rot = Homography([ca, -sa, 0.0, sa, ca, 0.0, 0.0, 0.0, 1.0]);
    let skew = Homography([1.0, kx, 0.0, ky, 1.0, 0.0, 0.0, 0.0, 1.0]);
    let scale = Homography([sx, 0.0, 0.0, 0.0, sy, 0.0, 0.0, 0.0, 1.0]);
    Ok(t(px + dx, py + dy).mul(&rot).mul(&skew).mul(&scale).mul(&t(-px, -py)))
}

/// Select › Transform Selection: warps the selection outline by the params' matrix, quad or
/// scale/rotate/move, refused when the result would not fit the transform budget.
/// The History step of Select > Transform Selection: a committed box, a warp, the box's Rotate and Flip, and an
/// arrow-key nudge of the outline, as the reference names a committed box (#31859). A drag of the outline sends
/// "Move Selection".
const TRANSFORM_SELECTION_STEP: &str = "Free Transform Selection";

fn transform_selection(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "select.transformSelection";
    let step_name = match p.get("stepName") {
        None | Some(Value::Null) => TRANSFORM_SELECTION_STEP,
        Some(Value::String(n)) if n == "Move Selection" => "Move Selection",
        Some(_) => return Err(bad(CMD, "`stepName` must be \"Move Selection\"")),
    };
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let sel = d.doc.selection.as_ref().ok_or_else(|| EngineError::Other("no selection".into()))?;
    let b = sel.content_bounds();
    let rect = match p.get("rect").and_then(Value::as_array) {
        Some(a) if a.len() == 4 => {
            let v: Vec<f64> = a.iter().map(|x| x.as_f64().unwrap_or(0.0)).collect();
            [v[0], v[1], v[2], v[3]]
        }
        _ => [b.x0 as f64, b.y0 as f64, b.x1 as f64, b.y1 as f64],
    };
    let interp = Interp::parse(p.get("interpolation").and_then(Value::as_str).unwrap_or("bilinear"));
    let is_warp = ["warp", "style", "mesh", "grid"].iter().any(|k| p.get(*k).is_some());
    if is_warp {
        let r = Rect::new(rect[0].floor() as i32, rect[1].floor() as i32, rect[2].ceil() as i32, rect[3].ceil() as i32);
        let w = crate::warp_cmds::warp_from_params(CMD, p, [r.x0 as f64, r.y0 as f64, r.x1 as f64, r.y1 as f64])?;
        if w.is_identity() {
            return Ok(json!({"changed": false}));
        }
        let selected = s.edit(TRANSFORM_SELECTION_STEP, |doc, _| {
            if let Some(sel) = &doc.selection {
                doc.selection = Some(
                    warp_mesh_gray_checked(sel, &|x, y| w.map(x, y), Fold::Rows, interp, &photocraft_raster::Interrupt::NONE)?.ok_or(EngineError::Cancelled)?,
                )
                .filter(|s| !s.content_bounds().is_empty());
            }
            Ok(doc.selection.is_some())
        })?;
        return Ok(json!({"changed": true, "selected": selected, "bounds": bounds_json(s)}));
    }
    let h = if let Some(q) = quad(p) {
        Homography::rect_to_quad(rect, q).ok_or_else(|| bad(CMD, "degenerate quad"))?
    } else if let Some(m) = p.get("matrix").and_then(Value::as_array) {
        let v: Vec<f64> = m.iter().filter_map(Value::as_f64).collect();
        if v.len() != 6 {
            return Err(bad(CMD, "matrix must be [a, b, c, d, e, f]"));
        }
        Homography([v[0], v[2], v[4], v[1], v[3], v[5], 0.0, 0.0, 1.0])
    } else {
        affine_params(CMD, p, rect)?
    };
    if h.inverse().is_none() {
        return Err(bad(CMD, "the transform collapses the selection"));
    }
    if h.0.iter().zip(Homography::IDENTITY.0).all(|(a, b)| (a - b).abs() < 1e-12) {
        return Ok(json!({"changed": false, "selected": true}));
    }
    let selected = s.edit(step_name, |doc, _| {
        if let Some(sel) = &doc.selection {
            crate::transform_cmds::check_budget(sel.content_bounds(), &h, "selection", sel.format())?;
            doc.selection = Some(crate::transform_cmds::warp_gray(sel, &h, interp)?).filter(|s| !s.content_bounds().is_empty());
        }
        Ok(doc.selection.is_some())
    })?;
    Ok(json!({"changed": true, "selected": selected, "bounds": bounds_json(s)}))
}

fn bounds_json(s: &Session) -> Value {
    match s.active().and_then(|d| d.doc.selection.as_ref()).map(|s| s.content_bounds()) {
        Some(r) => json!([r.x0, r.y0, r.width() as i32, r.height() as i32]),
        None => Value::Null,
    }
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec {
            id: "select.sky",
            label: "Sky",
            menu: &["Select"],
            shortcut: None,
            params: r##"{"mode":"replace|add|subtract|intersect"="replace","sampleAllLayers":bool=true,"threshold":0..100=50 (higher = stricter),"softness":0..100=50 (edge softness)} → {selected, changed, coverage (0–1 of the canvas), bounds [x,y,w,h]}"##,
            enabled: subject_or_sky_enabled,
            run: select_sky,
            journal: true,
        },
        CommandSpec {
            id: "select.isolateLayers",
            label: "Isolate Layers",
            menu: &["Select"],
            shortcut: None,
            params: r##"{"on":bool? (default: toggle)} — Layers panel lists only the selected layers → {isolated, layers}"##,
            enabled: can_isolate,
            run: isolate_layers,
            journal: false,
        },
        CommandSpec {
            id: "view.showActiveLayerOnly",
            label: "Show Active Layer Only",
            menu: &["View"],
            shortcut: None,
            params: r##"{"on":bool? (default: toggle)} — the canvas draws only the active layer (view state; the Layers panel lists every layer) → {on, layer}"##,
            enabled: super::enabled::has_doc,
            run: show_active_layer_only,
            journal: false,
        },
        CommandSpec {
            id: "select.transformSelection",
            label: "Transform Selection",
            menu: &["Select"],
            shortcut: None,
            params: r##"{"rect":[x0,y0,x1,y1]? (frame; default = selection bounds),"quad"|"corners":[[x,y]×4]? (where the frame's corners go: distort/perspective),"matrix":[a,b,c,d,e,f]?,"scaleX":%=100,"scaleY":%=100,"rotate":deg=0,"skewX":deg=0,"skewY":deg=0,"dx":px=0,"dy":px=0,"x":px? (move when dx is omitted),"y":px? (move when dy is omitted),"stepName":"Move Selection"? (History step name for a plain move; the UI sends it for a drag of the outline; default "Free Transform Selection"; any other value is refused),"reference":"center|topLeft|top|topRight|left|right|bottomLeft|bottom|bottomRight"|[x,y]="center","warp":json? (serialized warp),"style":str? (warp style),"mesh":json?,"grid":[cols,rows]?,"bend":num=50,"hDistort":num=0,"vDistort":num=0,"vertical":bool=false,"values":[num;7]? (cylinder, as edit.transform.warp),"interpolation":"bilinear|bicubic|nearest|bicubicSharper|bicubicSmoother|bicubicAutomatic"="bilinear" (Photoshop's bicubic variants render as Bicubic)}"##,
            enabled: has_selection,
            run: transform_selection,
            journal: true,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sel_bounds(s: &Session) -> Option<Rect> {
        s.active().unwrap().doc.selection.as_ref().map(|s| s.content_bounds())
    }

    fn landscape(depth: u64) -> Session {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 160, "height": 100, "depth": depth})).unwrap();
        s.edit("paint", |doc, active| {
            let l = doc.layer_mut(active.unwrap()).unwrap();
            let surf = l.surface_mut().unwrap();
            let n = surf.channels();
            for y in 0..100 {
                for x in 0..160 {
                    let (cx, cy) = (112.0f32, 35.0f32);
                    let crown = ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt() < 18.0;
                    let nz = (((x * 7919 + y * 104_729) % 97) as f32 / 97.0 - 0.5) * 0.25;
                    let c = if crown {
                        [0.1 + nz * 0.5, 0.35 + nz, 0.1]
                    } else if y < 60 {
                        let t = y as f32 / 60.0;
                        [0.25 + 0.4 * t, 0.5 + 0.3 * t, 0.9 + 0.05 * t]
                    } else {
                        [0.35 + nz, 0.3 + nz, 0.15]
                    };
                    let mut px = vec![1.0f32; n];
                    px[..3].copy_from_slice(&c);
                    surf.write_pixel(x, y, &px);
                }
            }
            Ok(())
        })
        .unwrap();
        s
    }

    /// #8697: Photoshop's bicubic variants are accepted and render as Bicubic, for a selection
    /// and for a layer (an imported action keeps them).
    #[test]
    fn transform_selection_draws_the_bicubic_variants_as_bicubic_and_free_transform_with_their_filters() {
        let run = |id: &str, interpolation: &str| {
            let mut s = landscape(8);
            s.execute("select.rect", json!({"x": 20, "y": 10, "width": 60, "height": 40, "feather": 3})).unwrap();
            s.execute(id, json!({"scaleX": 137, "scaleY": 81, "rotate": 7, "interpolation": interpolation})).unwrap();
            let st = s.active().unwrap();
            (st.doc.selection.clone(), st.doc.layers.iter().map(|l| l.surface().cloned()).collect::<Vec<_>>())
        };
        for id in ["select.transformSelection", "edit.transform"] {
            let bicubic = run(id, "bicubic");
            assert_ne!(bicubic, run(id, "bilinear"), "{id}: the interpolation matters here");
            // A rotated box: Automatic is Bicubic for both; Transform Selection draws Smoother and
            // Sharper as Bicubic too, Free Transform with their own filters.
            assert_eq!(run(id, "bicubicAutomatic"), bicubic, "{id} bicubicAutomatic");
            for variant in ["bicubicSharper", "bicubicSmoother"] {
                if id == "edit.transform" {
                    assert_ne!(run(id, variant), bicubic, "{id} {variant}");
                } else {
                    assert_eq!(run(id, variant), bicubic, "{id} {variant}");
                }
            }
        }
    }

    #[test]
    fn sky_selects_the_sky_at_every_depth() {
        for depth in [8, 16, 32] {
            let mut s = landscape(depth);
            let r = s.execute("select.sky", json!({})).unwrap();
            assert_eq!(r["changed"], json!(true), "{depth}");
            let cov = r["coverage"].as_f64().unwrap();
            assert!(cov > 0.45 && cov < 0.62, "depth {depth}: coverage {cov}");
            let sel = s.active().unwrap().doc.selection.clone().unwrap();
            assert!(sel.sample_channel(10, 10, 0) > 0.9, "{depth}");
            assert!(sel.sample_channel(10, 90, 0) < 0.1, "{depth}");
            assert!(sel.sample_channel(112, 35, 0) < 0.1, "{depth}: tree");
            s.undo();
            assert!(s.active().unwrap().doc.selection.is_none());
        }
    }

    #[test]
    fn sky_without_sky_changes_nothing() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 40, "height": 40})).unwrap();
        s.execute("edit.fill", json!({"color": "#504020"})).ok();
        let r = s.execute("select.sky", json!({})).unwrap();
        assert_eq!(r["changed"], json!(false));
        assert!(s.active().unwrap().doc.selection.is_none());
    }

    #[test]
    fn isolate_layers_toggles() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 20, "height": 20})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        let active = s.active().unwrap().active_layer.unwrap();
        let r = s.execute("select.isolateLayers", json!({})).unwrap();
        assert_eq!(r["isolated"], json!(true));
        assert_eq!(r["layers"], json!([active.0]));
        let d = s.active().unwrap();
        assert_eq!(d.isolated_layers, [active]);
        assert_eq!(crate::inspect::document(d)["isolatedLayers"], json!([active.0]));
        let r = s.execute("select.isolateLayers", json!({})).unwrap();
        assert_eq!(r["isolated"], json!(false));
        assert!(s.active().unwrap().isolated_layers.is_empty());
    }

    /// #10882: dropping the set (`{"on": false}`) runs with no active layer; taking one still needs it.
    #[test]
    fn isolate_layers_drops_its_set_without_an_active_layer() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 20, "height": 20})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        s.execute("select.isolateLayers", json!({})).unwrap();
        s.execute("select.deselectLayers", json!({})).unwrap();
        assert!(s.active().unwrap().active_layer.is_none());
        assert!(s.is_enabled("select.isolateLayers"));
        let empty = s.execute("select.isolateLayers", json!({"on": true})).unwrap();
        assert_eq!(empty["isolated"], json!(false));
        let r = s.execute("select.isolateLayers", json!({"on": false})).unwrap();
        assert_eq!(r["isolated"], json!(false));
        assert!(s.active().unwrap().isolated_layers.is_empty());
    }

    /// #23516: removing an isolated layer drops it from the isolation, and the isolation ends when
    /// its last layer went, so the Layers panel lists the remaining rows again.
    #[test]
    fn deleting_an_isolated_layer_drops_it_from_the_isolation() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 20, "height": 20})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        let isolated = s.active().unwrap().active_layer.unwrap();
        s.execute("select.isolateLayers", json!({})).unwrap();
        s.execute("layer.delete", json!({"layer": isolated.0})).unwrap();
        let d = s.active().unwrap();
        assert!(d.doc.layer(isolated).is_none(), "the layer is gone");
        assert!(d.isolated_layers.is_empty(), "isolation ends with its last isolated layer removed");
        assert_eq!(crate::inspect::document(d)["isolatedLayers"], json!([]));
        let bg = d.doc.layers[0].id;
        assert!(isolation_shows(&d.doc, &d.isolated_layers, bg), "the panel lists the remaining rows again");
    }

    /// #23516: undoing past the step that made an isolated layer takes it out of the document, and
    /// the isolation drops it as a delete does.
    #[test]
    fn undoing_past_an_isolated_layer_s_creation_drops_it_from_the_isolation() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 20, "height": 20})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        let isolated = s.active().unwrap().active_layer.unwrap();
        s.execute("select.isolateLayers", json!({})).unwrap();
        assert!(s.undo(), "the New Layer step undoes");
        let d = s.active().unwrap();
        assert!(d.doc.layer(isolated).is_none(), "the undo took the layer back out");
        assert!(d.isolated_layers.is_empty(), "isolation ends when the undo removed its last layer");
    }

    /// #23516: removing one of several isolated layers keeps the isolation for the ones that stay.
    #[test]
    fn deleting_one_of_several_isolated_layers_keeps_the_rest_isolated() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 20, "height": 20})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        let first = s.active().unwrap().active_layer.unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        let second = s.active().unwrap().active_layer.unwrap();
        s.execute("layer.select", json!({"layers": [first.0, second.0]})).unwrap();
        s.execute("select.isolateLayers", json!({})).unwrap();
        assert_eq!(s.active().unwrap().isolated_layers, vec![first, second]);
        s.execute("layer.delete", json!({"layer": first.0})).unwrap();
        let d = s.active().unwrap();
        assert_eq!(d.isolated_layers, vec![second], "the surviving isolated layer stays isolated");
        assert!(isolation_shows(&d.doc, &d.isolated_layers, second));
    }

    /// View › Show Active Layer Only (#9705): the canvas draws only the active layer and follows it
    /// to another layer, while the document keeps every layer shown, gets no history step and is
    /// not modified by it, and the Layers panel stays unfiltered.
    #[test]
    fn show_active_layer_only_draws_the_active_layer_alone() {
        fn at(doc: &Document, x: i32) -> [f32; 4] {
            photocraft_compose::render(doc, Rect::new(x, 10, x + 1, 11)).into_px()[0]
        }
        fn shown(s: &Session) -> Document {
            let d = s.active().unwrap();
            active_layer_only(&d.doc, &d.doc, d.active_layer.unwrap()).unwrap()
        }
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 20, "height": 20, "background": "white"})).unwrap();
        let bg = s.active().unwrap().doc.layers[0].id;
        s.execute("layer.new.layer", json!({})).unwrap();
        let top = s.active().unwrap().active_layer.unwrap();
        s.edit("paint", |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            surf.fill_rect(Rect::new(0, 0, 10, 20), &[1.0, 0.0, 0.0, 1.0]);
            Ok(())
        })
        .unwrap();
        let (steps, dirty) = {
            let d = s.active().unwrap();
            (d.history.past_len(), d.is_dirty())
        };
        let doc = s.active().unwrap().doc.clone();
        assert!(at(&doc, 15)[3] > 0.99 && at(&doc, 5)[1] < 0.01, "red on the left over a white Background");

        let r = s.execute("view.showActiveLayerOnly", json!({})).unwrap();
        assert_eq!(r["on"], json!(true));
        let d = s.active().unwrap();
        assert!(d.active_layer_only);
        assert_eq!(crate::inspect::document(d)["activeLayerOnly"], json!(true));
        assert_eq!(d.history.past_len(), steps, "a view adds no history step");
        assert_eq!(d.is_dirty(), dirty, "a view does not modify the document");
        assert!(d.doc.walk().iter().all(|(_, _, l)| l.visible), "every layer keeps its eye");
        assert!(isolation_shows(&d.doc, &d.isolated_layers, bg), "the Layers panel still lists the Background");
        let only_top = shown(&s);
        assert!(at(&only_top, 15)[3] < 0.01, "the Background is not drawn beside the active layer");
        assert!(at(&only_top, 5)[0] > 0.99 && at(&only_top, 5)[1] < 0.01, "the active layer is drawn");

        s.execute("layer.select", json!({"layer": bg.0})).unwrap();
        let only_bg = shown(&s);
        assert!(at(&only_bg, 5)[1] > 0.99, "with the Background active, the layer above it is not drawn");
        assert!(only_bg.layer(top).is_some_and(|l| !l.visible));
        assert!(s.active().unwrap().doc.layer(top).is_some_and(|l| l.visible), "only the canvas copy hides it");

        assert_eq!(s.execute("view.showActiveLayerOnly", json!({"on": false})).unwrap()["on"], json!(false));
        assert!(!s.active().unwrap().active_layer_only);
        assert!(s.execute("view.showActiveLayerOnly", json!({"on": "yes"})).is_err());
    }

    /// Show Active Layer Only keeps what the active layer needs to draw in place and hides the
    /// rest: the groups that hold it (not their other layers), the base of its clipping group, and
    /// inside an active group every layer as it was (a hidden one stays hidden).
    #[test]
    fn show_active_layer_only_keeps_the_groups_and_clipping_base_of_the_active_layer() {
        use photocraft_doc::PixelFormat;
        let px = || Layer::raster("px", PixelFormat::RGBA8);
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 20, "height": 20})).unwrap();
        let base = px();
        let mut between = px();
        between.clipped = true;
        let mut clipped = px();
        clipped.clipped = true;
        let sibling = px();
        let mut hidden = px();
        hidden.visible = false;
        let inner = px();
        let above = px();
        let [base_id, between_id, clipped_id, sibling_id, hidden_id, inner_id, above_id] =
            [base.id, between.id, clipped.id, sibling.id, hidden.id, inner.id, above.id];
        let outer = Layer::group("outer", vec![base, between, clipped, sibling]);
        let group = Layer::group("group", vec![hidden, inner]);
        let (outer_id, group_id) = (outer.id, group.id);
        s.edit("stack", |doc, _| {
            doc.layers.push(outer);
            doc.layers.push(group);
            doc.layers.push(above);
            Ok(())
        })
        .unwrap();
        let d = s.active().unwrap();
        let bg = d.doc.layers[0].id;
        let all = [bg, outer_id, base_id, between_id, clipped_id, sibling_id, group_id, hidden_id, inner_id, above_id];
        let drawn = |active: LayerId| -> Vec<LayerId> {
            let shown = active_layer_only(&d.doc, &d.doc, active).unwrap();
            shown.walk().into_iter().filter(|(p, _, _)| shown.shown_at(p)).map(|(_, _, l)| l.id).collect()
        };
        let check = |active: LayerId, want: &[LayerId]| {
            let got = drawn(active);
            for id in all {
                assert_eq!(got.contains(&id), want.contains(&id), "{id:?} drawn with {active:?} active");
            }
        };
        check(clipped_id, &[outer_id, base_id, clipped_id]);
        check(group_id, &[group_id, inner_id]);
        check(above_id, &[above_id]);
        check(bg, &[bg]);
        assert!(active_layer_only(&d.doc, &d.doc, LayerId(u64::MAX)).is_none());
    }

    /// A preview of the document adds layers the document does not have (an adjustment preview's
    /// clipped layer, a gradient's new layer): they stay as the preview has them, while the
    /// document's own layers are hidden but the active one.
    #[test]
    fn show_active_layer_only_keeps_the_layers_only_a_preview_has() {
        use photocraft_doc::PixelFormat;
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 20, "height": 20})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        let d = s.active().unwrap();
        let (bg, top) = (d.doc.layers[0].id, d.active_layer.unwrap());
        let mut preview = (*d.doc).clone();
        let mut temp = Layer::raster("temp", PixelFormat::RGBA8);
        temp.clipped = true;
        let temp_id = temp.id;
        preview.insert_above(Some(top), temp);
        let shown = active_layer_only(&preview, &d.doc, top).unwrap();
        assert!(shown.layer(temp_id).is_some_and(|l| l.visible), "the preview's own layer is drawn");
        assert!(shown.layer(top).is_some_and(|l| l.visible), "the active layer is drawn");
        assert!(shown.layer(bg).is_some_and(|l| !l.visible), "the document's other layer is not");
    }

    /// #27799: a layer made while layers are isolated joins them and Undo takes it out. Undoing the deletion of a
    /// layer that was not isolated does not add that one.
    #[test]
    fn a_layer_made_while_isolated_joins_the_isolation() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 20, "height": 20})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        let other = s.active().unwrap().active_layer.unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        let first = s.active().unwrap().active_layer.unwrap();
        s.execute("select.isolateLayers", json!({"on": true})).unwrap();
        for command in ["layer.new.layer", "layer.duplicate"] {
            s.execute(command, json!({})).unwrap();
            let made = s.active().unwrap().active_layer.unwrap();
            assert_eq!(s.active().unwrap().isolated_layers, [first, made], "{command}");
            assert!(s.undo());
            assert_eq!(s.active().unwrap().isolated_layers, [first], "{command}, undone");
        }
        s.execute("layer.delete", json!({"layer": other.0})).unwrap();
        assert!(s.undo());
        assert!(s.active().unwrap().doc.layer(other).is_some());
        assert_eq!(s.active().unwrap().isolated_layers, [first]);
    }

    /// #27799: an edit that puts a new layer in the place of the only isolated one keeps the isolation, on the new one.
    #[test]
    fn replacing_the_only_isolated_layer_keeps_the_isolation() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 20, "height": 20})).unwrap();
        let background = s.active().unwrap().active_layer.unwrap();
        s.execute("select.isolateLayers", json!({"on": true})).unwrap();
        s.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        let smart = s.active().unwrap().active_layer.unwrap();
        assert_ne!(smart, background, "the smart object is a new layer");
        assert_eq!(s.active().unwrap().isolated_layers, [smart]);
    }

    /// #10882: the set is a snapshot of the selection taken each time Isolate Layers (the Layers panel's Selected
    /// type) is turned on: a later selection change keeps it, `{"on": true}` again takes the new selection, and
    /// `{"on": false}` drops it.
    #[test]
    fn isolate_layers_takes_a_new_snapshot_each_time_it_is_turned_on() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 20, "height": 20})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        let first = s.active().unwrap().active_layer.unwrap();
        s.execute("select.isolateLayers", json!({"on": true})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        let second = s.active().unwrap().active_layer.unwrap();
        assert_ne!(first, second);
        let bg = s.active().unwrap().doc.layers[0].id;
        s.execute("layer.select", json!({"layer": bg.0})).unwrap();
        assert_eq!(s.active().unwrap().isolated_layers, [first, second], "a new selection keeps the set");
        s.execute("layer.select", json!({"layer": second.0})).unwrap();
        let r = s.execute("select.isolateLayers", json!({"on": true})).unwrap();
        assert_eq!((r["isolated"].clone(), r["layers"].clone()), (json!(true), json!([second.0])));
        assert_eq!(s.active().unwrap().isolated_layers, [second], "turned on again: the selection now");
        let r = s.execute("select.isolateLayers", json!({"on": false})).unwrap();
        assert_eq!(r["isolated"], json!(false));
        assert!(s.active().unwrap().isolated_layers.is_empty());
    }

    /// #27800: undoing the delete of an isolated layer lists it again and redo drops it again, also when
    /// it was the last one and with other steps in between; turning the isolation off forgets it.
    #[test]
    fn undoing_the_delete_of_an_isolated_layer_lists_it_again() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 20, "height": 20})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        let first = s.active().unwrap().active_layer.unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        let second = s.active().unwrap().active_layer.unwrap();
        s.execute("layer.select", json!({"layers": [first.0, second.0]})).unwrap();
        s.execute("select.isolateLayers", json!({})).unwrap();
        let listed = |s: &Session| {
            let mut ids = s.active().unwrap().isolated_layers.clone();
            ids.sort();
            ids
        };
        s.execute("layer.delete", json!({"layer": first.0})).unwrap();
        s.execute("layer.delete", json!({"layer": second.0})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        assert!(listed(&s).is_empty());
        assert!(s.undo(), "the New Layer step undoes");
        assert!(listed(&s).is_empty(), "neither layer is back yet");
        assert!(s.undo(), "the second delete undoes");
        assert_eq!(listed(&s), [second]);
        assert!(s.undo(), "the first delete undoes");
        assert_eq!(listed(&s), [first, second]);
        assert!(s.redo(), "the first delete redoes");
        assert_eq!(listed(&s), [second]);

        s.execute("select.isolateLayers", json!({"on": false})).unwrap();
        assert!(s.undo(), "the first delete undoes again");
        assert!(listed(&s).is_empty(), "the isolation was turned off, so nothing comes back into it");
    }

    fn rect_sel() -> Session {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 100, "height": 100})).unwrap();
        s.execute("select.rect", json!({"x": 20, "y": 30, "width": 20, "height": 10})).unwrap();
        s
    }

    #[test]
    fn transform_selection_scales_rotates_and_moves() {
        let mut s = rect_sel();
        assert_eq!(sel_bounds(&s), Some(Rect::new(20, 30, 40, 40)));
        let px0 = s.active().unwrap().doc.layers[0].surface().unwrap().read_region(Rect::new(0, 0, 100, 100));
        s.execute("select.transformSelection", json!({"scaleX": 200, "scaleY": 200})).unwrap();
        let b = sel_bounds(&s).unwrap();
        assert!((b.x0 - 10).abs() <= 1 && (b.x1 - 50).abs() <= 1 && (b.y0 - 25).abs() <= 1 && (b.y1 - 45).abs() <= 1, "{b:?}");
        // Pixels untouched.
        assert_eq!(s.active().unwrap().doc.layers[0].surface().unwrap().read_region(Rect::new(0, 0, 100, 100)), px0);
        s.undo();
        assert_eq!(sel_bounds(&s), Some(Rect::new(20, 30, 40, 40)));
        s.execute("select.transformSelection", json!({"rotate": 90})).unwrap();
        let b = sel_bounds(&s).unwrap();
        assert!(b.width().abs_diff(10) <= 2 && b.height().abs_diff(20) <= 2, "{b:?}");
        s.undo();
        s.execute("select.transformSelection", json!({"dx": 30, "dy": -10, "reference": "topLeft"})).unwrap();
        assert_eq!(sel_bounds(&s), Some(Rect::new(50, 20, 70, 30)));
    }

    /// A plain outline move should retain the proof needed for the next immediate marquee press.
    #[test]
    fn moving_a_solid_selection_preserves_its_rectangle_proof() {
        let mut s = rect_sel();
        let before = Rect::new(20, 30, 40, 40);
        assert_eq!(s.active().unwrap().doc.selection.as_ref().unwrap().known_solid_selection(), Some(before));
        s.execute("select.transformSelection", json!({"dx": 30, "dy": -10, "stepName": "Move Selection"})).unwrap();
        let after = Rect::new(50, 20, 70, 30);
        let selection = s.active().unwrap().doc.selection.as_ref().unwrap();
        assert_eq!(selection.content_bounds(), after);
        assert_eq!(selection.known_solid_selection(), Some(after), "an immediate second press has an exact proof");
        s.undo();
        assert_eq!(s.active().unwrap().doc.selection.as_ref().unwrap().known_solid_selection(), Some(before));
    }

    #[test]
    fn proven_translation_matches_the_existing_warp_and_does_not_certify_irregular_masks() {
        let session = rect_sel();
        let selection = session.active().unwrap().doc.selection.as_ref().unwrap();
        let bounds = selection.content_bounds();
        let mut unproven = photocraft_raster::Surface::new(photocraft_color::PixelFormat::GRAY8);
        unproven.try_write_region(bounds, &selection.read_region(bounds)).unwrap();
        let h = Homography([1.0, 0.0, 30.0, 0.0, 1.0, -10.0, 0.0, 0.0, 1.0]);
        let fast = crate::transform_cmds::warp_gray(selection, &h, Interp::Bilinear).unwrap();
        let ordinary = crate::transform_cmds::warp_gray(&unproven, &h, Interp::Bilinear).unwrap();
        let area = Rect::new(0, 0, 100, 100);
        assert_eq!(fast.read_region(area), ordinary.read_region(area));
        assert_eq!(fast.known_solid_selection(), Some(Rect::new(50, 20, 70, 30)));
        assert_eq!(ordinary.known_solid_selection(), None);
        let mut holed = selection.clone();
        holed.write_pixel(25, 35, &[0.0]);
        assert_eq!(crate::transform_cmds::warp_gray(&holed, &h, Interp::Bilinear).unwrap().known_solid_selection(), None);
        assert_eq!(crate::transform_cmds::warp_gray(selection, &h, Interp::Nearest).unwrap().known_solid_selection(), None);
    }

    /// A misspelt or malformed `reference` is an error, not a silent scale about the centre.
    #[test]
    fn transform_selection_rejects_an_unknown_reference() {
        let mut s = rect_sel();
        for r in [json!("topleft"), json!("top-left"), json!(["a", 0]), json!([1]), json!([1, 2, 3]), json!(7)] {
            assert!(s.execute("select.transformSelection", json!({"scaleX": 50, "reference": r})).is_err(), "{r}");
            assert_eq!(sel_bounds(&s), Some(Rect::new(20, 30, 40, 40)), "{r}");
        }
        s.execute("select.transformSelection", json!({"scaleX": 50, "reference": "center"})).unwrap();
        let centre = sel_bounds(&s);
        s.undo();
        s.execute("select.transformSelection", json!({"scaleX": 50})).unwrap();
        assert_eq!(sel_bounds(&s), centre);
        s.undo();
        s.execute("select.transformSelection", json!({"scaleX": 50, "reference": [20, 30]})).unwrap();
        let b = sel_bounds(&s).unwrap();
        assert!(b.x0.abs_diff(20) <= 1 && b.x1.abs_diff(30) <= 1, "{b:?}");
    }

    #[test]
    fn transform_selection_perspective_and_warp() {
        let mut s = rect_sel();
        s.execute("select.transformSelection", json!({"corners": [[25, 30], [35, 30], [45, 40], [15, 40]]})).unwrap();
        let sel = s.active().unwrap().doc.selection.clone().unwrap();
        assert!(sel.sample_channel(17, 39, 0) > 0.5 && sel.sample_channel(21, 31, 0) < 0.5);
        s.undo();
        let r = s.execute("select.transformSelection", json!({"style": "arc", "bend": 50})).unwrap();
        assert_eq!(r["changed"], json!(true));
        assert_ne!(sel_bounds(&s), Some(Rect::new(20, 30, 40, 40)));
        assert!(s.execute("select.transformSelection", json!({"scaleX": 0})).is_err());
    }

    #[test]
    fn transform_selection_step_name_is_restricted() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 60, "height": 40})).unwrap();
        s.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
        let last = |s: &Session| s.active().unwrap().history.entries().last().cloned().unwrap();
        s.execute("select.transformSelection", json!({"dx": 5, "dy": 0})).unwrap();
        assert_eq!(last(&s), "Free Transform Selection");
        s.execute("select.transformSelection", json!({"dx": 5, "dy": 0, "stepName": "Move Selection"})).unwrap();
        assert_eq!(last(&s), "Move Selection");
        let n = s.active().unwrap().history.past_len();
        for bad_name in [json!("Crop"), json!(""), json!(7)] {
            assert!(s.execute("select.transformSelection", json!({"dx": 5, "dy": 0, "stepName": bad_name})).is_err());
        }
        assert_eq!(s.active().unwrap().history.past_len(), n);
    }

    #[test]
    fn transform_selection_rejects_misspelled_keys_before_editing() {
        let mut s = rect_sel();
        let before = s.active().unwrap().doc.clone();
        let history = s.active().unwrap().history.past_len();
        let cmd = "select.transformSelection";
        for (params, typo) in [(json!({"dx": 7, "scalex": 200}), "scalex"), (json!({"style": "arc", "bend": 50, "hDistrt": 30}), "hDistrt")] {
            let error = s.execute(cmd, params).unwrap_err().to_string();
            assert!(error.contains(&format!("unknown parameter `{typo}`")), "{error}");
            assert!(std::sync::Arc::ptr_eq(&before, &s.active().unwrap().doc));
            assert_eq!(s.active().unwrap().history.past_len(), history);
        }

        let moved = s.execute(cmd, json!({"x": 7, "y": -3, "stepName": "Move Selection"})).unwrap();
        assert_eq!(moved["changed"], true);
        assert_eq!(sel_bounds(&s), Some(Rect::new(27, 27, 47, 37)));
        assert_eq!(s.active().unwrap().history.entries().last().map(String::as_str), Some("Move Selection"));
    }

    #[test]
    fn transform_selection_needs_a_selection() {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 10, "height": 10})).unwrap();
        assert!(!s.is_enabled("select.transformSelection"));
    }
}

#[cfg(test)]
mod hang_tests {
    use super::*;

    #[test]
    fn transform_selection_with_extreme_params_terminates() {
        // Regression (panic_hunt): a huge off-canvas transform used to allocate a buffer spanning
        // the old + new bounds and hang. It must return quickly without crashing.
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 24, "height": 16})).unwrap();
        s.execute("select.rect", json!({"x": 1, "y": 1, "width": 6, "height": 5})).unwrap();
        // dx/dy move the selection far off-canvas; scaleX enlarges it — the old code allocated a
        // buffer spanning the original + moved bounds (~1e5 × 1e5) and hung.
        let r = s.execute("select.transformSelection", json!({"dx": 1e5, "dy": -1e5, "scaleX": 300.0}));
        assert!(r.is_ok(), "far transform returns without hanging: {r:?}");
        // The document is still usable.
        assert!(s.execute("select.all", json!({})).is_ok());
    }
}
