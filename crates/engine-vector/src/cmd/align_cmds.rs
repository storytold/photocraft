//! Edit › Auto-Align Layers and Auto-Blend Layers, on the selected pixel layers; Auto-Blend also
//! takes the pixels a selected group lends it (#14206).
//!
//! Both share Photomerge's registration and blending ([`photocraft_algo::panorama`] via
//! `photo_cmds`). Auto-Align matches Harris / steered-BRIEF features between every pair of
//! layers, chains the verified pairs from the reference layer (maximum spanning tree) and
//! bundle-adjusts all of them, then warps each layer. Layers that nearly coincide (a focus or
//! exposure bracket) have nothing to match and register by intensity instead
//! ([`photocraft_algo::direct`], `registration`: auto falls back to it, or ask for it). Projections: Auto, Perspective
//! (homography), Cylindrical and Spherical (rigid motion on the cylinder / sphere, focal length
//! from the homographies or EXIF), Collage (similarity) and Reposition (translation). The
//! reference stays put in the planar projections. Vignette Removal estimates one radial falloff
//! from the layers' overlaps, as Photomerge does, and divides it out of every aligned layer.
//!
//! Auto-Blend gives each selected layer a mask so the composite shows, per pixel, the sharpest
//! layer (Stack Images, for focus stacking) or one layer per region with seams routed where the
//! layers agree (Panorama). With Seamless Tones and Colors the layers' own pixels take the
//! tones of a merged picture (no layer is added): the panorama blended with Laplacian
//! pyramids, the stack fused on the Laplacian pyramid, each coefficient from the layer sharpest
//! at that scale ([`pyramid::fuse_stack`]; `haloControl` keeps a bright object's defocused glow
//! out of the coarse levels). Each layer is shifted as a whole, part of the way
//! (`BLEND_PULL_SHARE`): a difference in exposure gets smaller at the seam, not invisible.
//! Stack Images can also add a hidden Depth layer, the layer each pixel is sharpest in by depth
//! from focus ([`photocraft_algo::dff`]): black = the bottom layer, white = the top, so that once
//! on a layer mask it drives Lens Blur's depth map.

use photocraft_algo::panorama::{Layout, Placement};
use photocraft_algo::pyramid;
use photocraft_algo::resample::{crop_surface, translate_surface};
use photocraft_algo::transform::Interp;
use photocraft_algo::warp::{Fold, warp_mesh_gray_checked};
use photocraft_doc::{Document, Layer, LayerContent, LayerId, LayerMask};
use photocraft_geom::Rect;
use photocraft_raster::{Surface, to_rgba};
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::photo_cmds::{
    BlendOptions, NO_DETAIL, estimate_vignette, plane_matrix, register, register_direct, remove_vignette, seam_blend, seam_order, warp_placed,
};
use crate::{EngineError, Result, Session};

fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.into(), msg: msg.into() }
}

/// The selected raster layers, bottom to top.
fn selected_pixel_layers(s: &Session) -> Vec<LayerId> {
    let Some(st) = s.active() else { return Vec::new() };
    st.selected_layers().iter().copied().filter(|id| st.doc.layer(*id).is_some_and(|l| matches!(l.content, LayerContent::Raster(_)))).collect()
}

/// Whether a lock keeps the layer `id` from being moved or warped: lock all, position or pixels.
/// The Background's own position lock doesn't count: like Free Transform, Auto-Align turns the
/// Background into a normal layer when it has to move it (Photoshop).
fn pinned(doc: &Document, id: LayerId) -> bool {
    let l = doc.effective_locks(id);
    l.all || l.pixels || (l.position && !doc.is_background(id))
}

/// Whether only the position lock keeps layer `id` from moving (no lock all, no pixel lock).
fn position_locked_only(doc: &Document, id: LayerId) -> bool {
    let l = doc.effective_locks(id);
    l.position && !l.all && !l.pixels
}

/// The reference when the selection holds the Background (#14199): it stays put and the other layers align to it,
/// a position-locked layer among them included. A layer with lock all or a pixel lock still wins (not measured).
fn background_reference(doc: &Document, ids: &[LayerId]) -> Option<LayerId> {
    let bg = ids.iter().copied().find(|id| doc.is_background(*id))?;
    ids.iter().filter(|id| pinned(doc, **id)).all(|id| position_locked_only(doc, *id)).then_some(bg)
}

fn two_layers(s: &Session) -> std::result::Result<(), String> {
    s.active().ok_or("no document open")?;
    if selected_pixel_layers(s).len() < 2 { Err("select two or more pixel layers in the Layers panel".into()) } else { Ok(()) }
}

/// Auto-Blend's message when a type layer or a smart object is among the selected layers (#14204).
const BLEND_UNAVAILABLE: &str = "The command \"Auto-Blend Layers\" is not currently available.";

/// Whether a type layer or a smart object is among the selected layers. Auto-Blend is unavailable
/// then, instead of quietly blending only the pixel layers; shape, adjustment and group layers in
/// the selection were not measured and keep today's behaviour.
fn has_type_or_smart_object(s: &Session) -> bool {
    let Some(st) = s.active() else { return false };
    st.selected_layers().iter().any(|id| st.doc.layer(*id).is_some_and(|l| matches!(l.content, LayerContent::Text(_) | LayerContent::Smart(_))))
}

fn blend_enabled(s: &Session) -> std::result::Result<(), String> {
    if has_type_or_smart_object(s) {
        return Err(BLEND_UNAVAILABLE.into());
    }
    s.active().ok_or("no document open")?;
    // Auto-Blend counts what [`blend_layers`] collects, which is more than `two_layers` sees when a
    // group is selected (#14206).
    if blend_layers(s).0.len() < 2 { Err("select two or more pixel layers in the Layers panel".into()) } else { Ok(()) }
}

/// The layers Auto-Blend works on, and the selected entries they came from, in stack order.
///
/// The selected pixel layers, plus the pixels of a selected group (#14206): with a group and a
/// pixel layer selected, the reference application blends the group's pixels in and masks them to
/// their side of the seam, while the group itself takes no mask. A group lends its pixels only
/// when [`blend_donor`] accepts it. A group whose own pixel layer is selected next to it lends that
/// layer once: `selected_layers` puts the group before its child, and the child is then skipped
/// where it appears, so the group stays the entry the added layers sit above.
/// The entries are the selected pixel layers and a lending group in place of its layer. The top
/// entry is the anchor of the layers the blend adds, and the entries are what Fill Transparent
/// Areas stamps, so a selected group keeps the merged layers beside it instead of gaining one
/// inside; for a selection of pixel layers the entries are the blended layers.
fn blend_layers(s: &Session) -> (Vec<LayerId>, Vec<LayerId>) {
    let Some(st) = s.active() else { return (Vec::new(), Vec::new()) };
    let selected = st.selected_layers();
    let donor = blend_donor(&st.doc, selected);
    let mut ids: Vec<LayerId> = Vec::with_capacity(selected.len());
    let mut entries: Vec<LayerId> = Vec::with_capacity(selected.len());
    for id in selected {
        let Some(l) = st.doc.layer(*id) else { continue };
        match &l.content {
            LayerContent::Raster(_) if Some(*id) == donor.map(|(_, child)| child) => {}
            LayerContent::Raster(_) => {
                ids.push(*id);
                entries.push(*id);
            }
            LayerContent::Group(_) if donor.is_some_and(|(group, _)| group == *id) => {
                if let Some((_, child)) = donor {
                    ids.push(child);
                }
                entries.push(*id);
            }
            _ => {}
        }
    }
    (ids, entries)
}

/// The group whose pixels join the blend and the layer it lends, or `None` when no selected group
/// does. The measured case of #14206: the selection holds exactly one group, that group sits at the
/// top level of the stack, it holds exactly one pixel layer, and it is a plain group - shown, with
/// no mask of its own, not clipped to the layer below, and not an artboard or a frame; its pixel
/// layer is shown too.
///
/// The refusals keep today's behaviour for the shapes the issue did not measure. A group holding
/// several layers or none that is a pixel layer, a group inside another group and a second selected
/// group lend nothing. A hidden group shows no pixels, and neither does a group whose only pixel
/// layer is hidden, so blending either one's pixels would leave its part of the overlap uncovered.
/// A masked group multiplies
/// Auto-Blend's mask, which lands on the layer
/// inside it, with its own, so the two sides would no longer cover the seam once. A group clipped to
/// the layer below it shows only where that layer does, while the blend reads its raw pixels, so the
/// two sides would cover a part of the seam the composite never draws. An artboard clips
/// its children to its rect and a frame draws over them, so a mask inside either one gives a result
/// the reference application was never measured against. Group opacity, Fill and a non-Pass-Through
/// blend mode are not measured either and are left alone: such a group still lends its layer.
fn blend_donor(doc: &Document, selected: &[LayerId]) -> Option<(LayerId, LayerId)> {
    let groups: Vec<LayerId> = selected.iter().copied().filter(|id| doc.layer(*id).is_some_and(Layer::is_group)).collect();
    let [g] = groups.as_slice() else { return None };
    if doc.layers.index().depth(*g) != Some(0) {
        return None;
    }
    let l = doc.layer(*g)?;
    if !l.visible || l.clipped || l.frame.is_some() || l.mask.is_some() || l.vector_mask.is_some() {
        return None;
    }
    let LayerContent::Group(group) = &l.content else { return None };
    if group.artboard.is_some() {
        return None;
    }
    let [child] = group.children.as_slice() else { return None };
    if !child.visible || !matches!(child.content, LayerContent::Raster(_)) {
        return None;
    }
    Some((*g, child.id))
}

fn auto_align(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "edit.autoAlignLayers";
    let ids = selected_pixel_layers(s);
    if ids.len() < 2 {
        return Err(bad(cmd, "select two or more pixel layers"));
    }
    let projection = p.get("projection").and_then(Value::as_str).unwrap_or("auto");
    let layout = Layout::parse(projection)
        .ok_or_else(|| bad(cmd, format!("unknown projection `{projection}` (auto|perspective|cylindrical|spherical|collage|reposition)")))?;
    let vignette = match p.get("vignetteRemoval") {
        None | Some(Value::Null) => false,
        Some(v) => v.as_bool().ok_or_else(|| bad(cmd, "`vignetteRemoval` must be true or false"))?,
    };
    // The dialog greys and clears Vignette Removal under Collage and Reposition; a script's request is ignored there too.
    let vignette = vignette && !matches!(layout, Layout::Collage | Layout::Reposition);
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let doc = st.doc.clone();
    let reference = match p.get("reference").and_then(Value::as_u64) {
        Some(r) if ids.contains(&LayerId(r)) => LayerId(r),
        Some(r) => return Err(bad(cmd, format!("reference {r} is not a selected pixel layer"))),
        // As in Photoshop, a selected Background is the reference (#14199); else a locked layer stays put and becomes
        // the reference (#7080).
        None => background_reference(&doc, &ids).or_else(|| ids.iter().copied().find(|id| pinned(&doc, *id))).unwrap_or(ids[0]),
    };
    // Whether `background_reference` chose it: a Background that is the reference some other way (named by the caller,
    // or taken as the first locked layer because it is locked all) keeps today's refusal to move a locked layer.
    let auto_background = p.get("reference").and_then(Value::as_u64).is_none() && background_reference(&doc, &ids) == Some(reference);
    let ref_idx = ids.iter().position(|i| *i == reference).unwrap_or(0);
    let area = doc.bounds();
    let surfs: Vec<&Surface> = ids.iter().map(|id| doc.layer(*id).and_then(|l| l.surface()).ok_or(EngineError::NoLayer(*id))).collect::<Result<_>>()?;
    let images: Vec<(&Surface, Rect)> = surfs.iter().map(|s| (*s, area)).collect();
    let focal35 = doc.metadata.exif.as_ref().and_then(|e| photocraft_algo::exif::read(e).focal_length_35mm);
    let geometric = p.get("geometricCorrection").and_then(Value::as_bool).unwrap_or(false);
    let registration = p.get("registration").and_then(Value::as_str).unwrap_or("auto");
    if !matches!(registration, "auto" | "features" | "intensity") {
        return Err(bad(cmd, "`registration` must be auto|features|intensity"));
    }
    let no_detail = || EngineError::Other(NO_DETAIL.into());
    // Features first (a panorama); layers that nearly coincide (a focus or exposure bracket) have
    // nothing to match, and register by intensity instead.
    let by_features = (registration != "intensity").then(|| register(&images, layout, Some(ref_idx), geometric, focal35)).flatten();
    let (al, used) = match (by_features, registration) {
        (Some(al), _) => (al, "features"),
        (None, "features") => return Err(no_detail()),
        (None, _) => (
            register_direct(&images, layout, ref_idx).map_err(|m| if registration == "intensity" && m != NO_DETAIL { bad(cmd, m) } else { no_detail() })?,
            "intensity",
        ),
    };
    let interp = Interp::parse(p.get("interpolation").and_then(Value::as_str).unwrap_or("bicubic"));
    let planar = matches!(al.layout, Layout::Perspective | Layout::Collage | Layout::Reposition);
    let mut inliers = vec![0usize; ids.len()];
    for &(a, b, n) in &al.pairs {
        inliers[a] += n;
        inliers[b] += n;
    }
    // Everything but the reference moves in planar layouts; every layer is reprojected otherwise.
    let moves: Vec<usize> = (0..ids.len()).filter(|&i| al.placements[i].is_some() && (i != ref_idx || !planar)).collect();
    let failed: Vec<u64> = (0..ids.len()).filter(|&i| al.placements[i].is_none()).map(|i| ids[i].0).collect();
    if moves.is_empty() {
        return Err(EngineError::Other("Auto-Align couldn't find enough matching detail between the layers".into()));
    }
    // Onto a Background chosen automatically, a layer held only by its position lock moves too (#14199); an explicit
    // `reference` that would move a locked layer is still refused (CodeRabbit on #16073).
    let movable = |id: LayerId| !pinned(&doc, id) || (auto_background && position_locked_only(&doc, id));
    if let Some(l) = moves.iter().find(|&&i| !movable(ids[i])).and_then(|&i| doc.layer(ids[i])) {
        return Err(EngineError::Other(format!("Auto-Align can't move the locked layer \"{}\"", l.name)));
    }
    let mut warped: Vec<Warped> = moves
        .iter()
        .map(|&i| {
            let pl = al.placements[i].as_ref().ok_or_else(|| EngineError::Other("Auto-Align lost a layer's placement".into()))?;
            let l = doc.layer(ids[i]).ok_or(EngineError::NoLayer(ids[i]))?;
            let surf = l.surface().ok_or(EngineError::NoLayer(ids[i]))?;
            let warp = |surf: &Surface| {
                let b = surf.content_bounds();
                if b.is_empty() { Ok(surf.clone()) } else { warp_placed(surf, b, (0.0, 0.0), pl, (0.0, 0.0), interp) }
            };
            let px = warp(surf)?;
            // A generative layer's variations are registered as the pixels it shows, so showing
            // another one keeps the alignment (#17243).
            let variations = l.generative.as_ref().map(|g| g.variations.iter().map(&warp).collect::<Result<Vec<_>>>()).transpose()?;
            // Masks warp as masks: one grey channel whose outside keeps its default (reveal-all
            // stays revealed), not as colour, which would come back grey + alpha reading 0 outside.
            let mask = match l.mask.as_ref() {
                Some(m) => Some(match plane_matrix(pl, (0.0, 0.0)) {
                    Some(h) => crate::transform_cmds::warp_gray(&m.surface, &h, Interp::Bilinear)?,
                    None => warp_mesh_gray_checked(&m.surface, &|x, y| pl.forward(x, y), Fold::Rows, Interp::Bilinear, &photocraft_raster::Interrupt::NONE)?
                        .ok_or(EngineError::Cancelled)?,
                }),
                None => None,
            };
            Ok((ids[i], px, mask, variations))
        })
        .collect::<Result<_>>()?;
    // Vignette Removal (#14197): one falloff for all the aligned layers, from their overlaps, divided out of each. The
    // reference of a planar layout stays put but is brightened too, unless a lock keeps its pixels.
    let size = (area.width() as usize, area.height() as usize);
    let still = (!moves.contains(&ref_idx)).then_some(ref_idx).and_then(|i| Some((i, al.placements[i].as_ref()?)));
    let mut falloff = None;
    let mut reference_px = None;
    let mut warnings: Vec<String> = Vec::new();
    if vignette {
        // The reference keeps its own pixels, but its placement carries the lens distortion `k1` that Geometric
        // Distortion may fit: the estimate reads it warped by that placement, as it reads the layers that moved, and its
        // correction measures radii in its own pixels, with no distortion.
        let still_warped = match still {
            Some((i, pl)) if pl.k1 != 0.0 => {
                let b = surfs[i].content_bounds();
                Some(if b.is_empty() { surfs[i].clone() } else { warp_placed(surfs[i], b, (0.0, 0.0), pl, (0.0, 0.0), interp)? })
            }
            _ => None,
        };
        let mut layers: Vec<(&Surface, &Placement)> =
            warped.iter().zip(&moves).filter_map(|((_, px, _, _), &i)| Some((px, al.placements[i].as_ref()?))).collect();
        layers.extend(still.map(|(i, pl)| (still_warped.as_ref().unwrap_or(surfs[i]), pl)));
        let v = estimate_vignette(&layers, size)?;
        if negligible(v) {
            warnings.push(NO_VIGNETTE.to_owned());
        } else {
            for ((_, px, _, variations), &i) in warped.iter_mut().zip(&moves) {
                if let Some(pl) = al.placements[i].as_ref() {
                    *px = remove_vignette(px, pl, size, v);
                    remove_vignette_from_variations(variations, pl, size, v);
                }
            }
            if let Some((i, pl)) = still {
                let locks = doc.effective_locks(ids[i]);
                if locks.all || locks.pixels {
                    warnings
                        .push(format!("Vignette Removal left the locked reference layer \"{}\" as it was", doc.layer(ids[i]).map_or("", |l| l.name.as_str())));
                } else {
                    let flat = Placement { k1: 0.0, ..pl.clone() };
                    let variations = doc
                        .layer(ids[i])
                        .and_then(|l| l.generative.as_ref())
                        .map(|g| g.variations.iter().map(|variation| remove_vignette(variation, &flat, size, v)).collect::<Vec<_>>());
                    reference_px = Some((ids[i], remove_vignette(surfs[i], &flat, size, v), variations));
                }
            }
        }
        falloff = Some(v);
    }
    // The box the aligned layers end in: the warped ones as warped, the reference as it is. A
    // planar warp's pixels are trimmed to where its content's corners map, so a resampling fringe
    // (or a near-identity warp of identical layers) doesn't grow the canvas by a pixel.
    let aligned_box = ids.iter().enumerate().fold(Rect::EMPTY, |u, (i, id)| {
        let Some(pl) = al.placements[i].as_ref() else { return u };
        let own = surfs.get(i).map_or(Rect::EMPTY, |s| s.content_bounds());
        let b = match warped.iter().find(|(w, _, _, _)| w == id) {
            Some((_, px, _, _)) => {
                let warped = px.content_bounds();
                let mapped =
                    plane_matrix(pl, (0.0, 0.0)).and_then(|h| mapped_bounds(own, |x, y| if h.w(x, y) > 1e-9 { h.apply(x, y) } else { (f64::NAN, f64::NAN) }));
                mapped.map(|m| warped.intersect(&m)).filter(|r| !r.is_empty()).unwrap_or(warped)
            }
            None => own,
        };
        u.union(&b)
    });
    let canvas = doc.bounds();
    // The layers the aligned box holds: only these move with it.
    let placed: Vec<LayerId> = ids.iter().zip(&al.placements).filter(|(_, pl)| pl.is_some()).map(|(id, _)| *id).collect();
    let place = placement(canvas, aligned_box, pinned(&doc, reference))?;
    // What the aligned layers move by on top of the canvas origin, which moves everything.
    let extra = match place {
        Some(p) => (p.shift.0.checked_sub(p.origin.0), p.shift.1.checked_sub(p.origin.1)),
        None => (Some(0), Some(0)),
    };
    let (Some(ex), Some(ey)) = extra else { return Err(EngineError::Other("Auto-Align's placement is out of range".into())) };
    if let Some(p) = place {
        s.set_sampler_map(photocraft_geom::Affine::translate(f64::from(p.origin.0), f64::from(p.origin.1)));
    }
    s.edit("Auto-Align Layers", |doc, _| {
        for (id, px, mask, variations) in &warped {
            // Photoshop turns the Background into a normal layer before moving it.
            crate::extra_cmds::background_to_layer(doc, *id);
            let l = doc.layer_mut(*id).ok_or(EngineError::NoLayer(*id))?;
            if let Some(surf) = l.surface_mut() {
                *surf = px.clone();
            }
            if let (Some(m), Some(ms)) = (&mut l.mask, mask) {
                m.surface = ms.clone();
            }
            set_variations(l, variations.as_deref());
        }
        // The reference's own pixels stay where they are here; the placement below may still move the aligned box.
        if let Some((id, px, variations)) = &reference_px {
            let l = doc.layer_mut(*id).ok_or(EngineError::NoLayer(*id))?;
            if let Some(surf) = l.surface_mut() {
                *surf = px.clone();
            }
            set_variations(l, variations.as_deref());
        }
        // The clip belongs to a placement that moves or grows the canvas (the case measured);
        // with nothing moving, the unselected layers keep their off-canvas pixels.
        if let Some(p) = place {
            place_aligned(doc, cmd, &ids, &placed, p, (ex, ey))?;
            clip_unselected(doc, &ids)?;
        }
        Ok(())
    })?;
    let model = match al.layout {
        Layout::Reposition => "reposition",
        Layout::Collage => "collage",
        Layout::Perspective | Layout::Auto => "perspective",
        Layout::Cylindrical => "cylindrical",
        Layout::Spherical => "spherical",
    };
    let aligned: Vec<Value> = moves
        .iter()
        .filter_map(|&i| {
            let pl = al.placements[i].as_ref()?;
            Some(json!({"layer": ids[i].0, "model": model, "matches": inliers[i], "matrix": plane_matrix(pl, (0.0, 0.0)).map(|h| h.0.to_vec())}))
        })
        .collect();
    Ok(
        json!({"reference": reference.0, "layout": al.layout.name(), "registration": used, "focal": al.focal, "rms": al.rms, "aligned": aligned, "failed": failed, "vignette": falloff, "warnings": warnings}),
    )
}

/// A layer Auto-Align moves: its id, its pixels, its mask and a generative layer's variations,
/// each warped onto the reference (#17243).
type Warped = (LayerId, Surface, Option<Surface>, Option<Vec<Surface>>);

/// Vignette Removal of a generative layer's other `variations`, as of the pixels it shows (#17243).
fn remove_vignette_from_variations(variations: &mut Option<Vec<Surface>>, pl: &Placement, size: (usize, usize), v: [f64; 2]) {
    for variation in variations.iter_mut().flatten() {
        *variation = remove_vignette(variation, pl, size, v);
    }
}

/// Puts a generative layer's aligned `variations` in place of the ones it had (#17243).
fn set_variations(l: &mut Layer, variations: Option<&[Surface]>) {
    if let (Some(g), Some(variations)) = (&mut l.generative, variations) {
        std::sync::Arc::make_mut(g).variations = variations.to_vec();
    }
}

/// The pixel box that `r`'s corners cover once mapped by `f`, within 0.05 px; `None` when `r` is
/// empty or a corner maps to a non-finite or out-of-range point (past a homography's horizon).
fn mapped_bounds(r: Rect, f: impl Fn(f64, f64) -> (f64, f64)) -> Option<Rect> {
    if r.is_empty() {
        return None;
    }
    let (x0, y0, x1, y1) = (f64::from(r.x0), f64::from(r.y0), f64::from(r.x1), f64::from(r.y1));
    let pts = [f(x0, y0), f(x1, y0), f(x0, y1), f(x1, y1)];
    let (mut lo, mut hi) = ((f64::INFINITY, f64::INFINITY), (f64::NEG_INFINITY, f64::NEG_INFINITY));
    for (x, y) in pts {
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        lo = (lo.0.min(x), lo.1.min(y));
        hi = (hi.0.max(x), hi.1.max(y));
    }
    let limit = f64::from(i32::MAX / 2);
    let int = |v: f64| (v.is_finite() && v.abs() < limit).then_some(v as i32);
    Some(Rect::new(int((lo.0 + 0.05).floor())?, int((lo.1 + 0.05).floor())?, int((hi.0 - 0.05).ceil())?, int((hi.1 - 0.05).ceil())?))
}

/// Where Auto-Align puts its result (#14195), as the reference application does: the box of the
/// aligned layers moves so its top-left is at 0,0 (`shift`), the canvas grows to the box when the
/// box is larger (`size`), and the other layers move with the canvas origin (`origin`: what the
/// canvas grew by on the left and top). A fully locked reference isn't moved: nothing shifts and
/// the canvas grows right and down only.
#[derive(Debug, Clone, Copy, PartialEq)]
struct CanvasPlacement {
    shift: (i32, i32),
    origin: (i32, i32),
    size: (u32, u32),
}

/// The placement of the `aligned` box on `canvas`; `None` when nothing moves and the canvas keeps
/// its size (or the box is empty). A canvas past the largest a document may have is refused.
fn placement(canvas: Rect, aligned: Rect, locked: bool) -> Result<Option<CanvasPlacement>> {
    if aligned.is_empty() {
        return Ok(None);
    }
    let (cw, ch) = (i64::from(canvas.width()), i64::from(canvas.height()));
    let (x0, y0, x1, y1) = (i64::from(aligned.x0), i64::from(aligned.y0), i64::from(aligned.x1), i64::from(aligned.y1));
    let (w, h, shift, origin) = if locked {
        (cw.max(x1), ch.max(y1), (0, 0), (0, 0))
    } else {
        let (w, h) = (cw.max(x1 - x0), ch.max(y1 - y0));
        (w, h, (-x0, -y0), ((-x0).clamp(0, w - cw), (-y0).clamp(0, h - ch)))
    };
    let max = i64::from(crate::document_preset_cmds::MAX_DIMENSION);
    if w > max || h > max {
        return Err(EngineError::Other(format!(
            "Auto-Align would make the canvas {w} x {h} px, past the largest of {max} x {max} px; the document was not changed"
        )));
    }
    let range = || EngineError::Other("Auto-Align's placement is out of range".into());
    let int = |v: i64| i32::try_from(v).map_err(|_| range());
    let size = (u32::try_from(w).map_err(|_| range())?, u32::try_from(h).map_err(|_| range())?);
    let p = CanvasPlacement { shift: (int(shift.0)?, int(shift.1)?), origin: (int(origin.0)?, int(origin.1)?), size };
    Ok((p.shift != (0, 0) || size != (canvas.width(), canvas.height())).then_some(p))
}

/// Applies `p` inside Auto-Align's edit: everything moves with the canvas origin (as Canvas Size
/// moves it), the `placed` layers (the selected ones Auto-Align aligned, reference included) by
/// `extra` more, the canvas takes its new size, a selected (`ids`) Background that moved or no
/// longer fills the canvas becomes "Layer 0", and an unselected Background grows with white,
/// whatever its own colour. A selected layer that wasn't placed only follows the canvas origin.
fn place_aligned(doc: &mut Document, cmd: &str, ids: &[LayerId], placed: &[LayerId], p: CanvasPlacement, extra: (i32, i32)) -> Result<()> {
    let old = doc.bounds();
    let grew = p.size != (old.width(), old.height());
    if grew {
        // The white border is dense in the Background; refuse before it is allocated.
        crate::allocation::check_dense(Rect::from_xywh(0, 0, p.size.0, p.size.1), border_bytes_per_px(doc, ids), "Auto-Align Layers")?;
    }
    let (ox, oy) = p.origin;
    crate::canvas_geom::keeping_count_points(doc, |doc| crate::image_cmds::translate_doc(doc, cmd, ox, oy))?;
    if extra != (0, 0) {
        for id in placed {
            let Some(l) = doc.layer_mut(*id) else { continue };
            if let Some(surf) = l.surface_mut() {
                *surf = translate_checked(surf, extra)?;
            }
            if let Some(m) = &mut l.mask {
                m.surface = translate_checked(&m.surface, extra)?;
            }
            // The rest of the layer moves with its pixels, as `translate_doc` moves it for the
            // canvas origin: a vector mask, and a video layer's stored frames (the displayed
            // raster is only the frame at the playhead).
            if let Some(vm) = &mut l.vector_mask {
                vm.path = vm.path.transform(&photocraft_geom::Affine::translate(f64::from(extra.0), f64::from(extra.1)));
            }
            if let Some(v) = &mut l.video {
                for frame in v.frames.iter_mut().chain(v.original_frames.iter_mut().flatten()) {
                    *frame = translate_checked(frame, extra)?;
                }
            }
            // A generative layer's variations move with the pixels it shows (#17243).
            if let Some(g) = &mut l.generative {
                for v in &mut std::sync::Arc::make_mut(g).variations {
                    *v = translate_checked(v, extra)?;
                }
            }
        }
    }
    // The Background's own move: the full shift when it was placed, else only the canvas origin.
    if let Some(bg) = doc.background().map(|l| l.id).filter(|id| ids.contains(id))
        && ((if placed.contains(&bg) { p.shift } else { p.origin }) != (0, 0) || grew)
    {
        crate::extra_cmds::background_to_layer(doc, bg);
    }
    doc.size = photocraft_doc::Size::new(p.size.0, p.size.1);
    if grew {
        crate::image_cmds::for_each_layer(&mut doc.layers, &mut |l| l.fill_cache = None);
        crate::canvas_geom::refresh(doc, crate::canvas_geom::Refresh::Shapes);
        let canvas = doc.bounds();
        let was = Rect::from_xywh(ox, oy, old.width(), old.height());
        if let Some(bg) = doc.background_mut() {
            // A generative Background's variations get it too, or picking another shows a clear border.
            for surf in crate::image_cmds::background_surfaces(bg) {
                let white = photocraft_raster::from_rgba(&surf.format(), [1.0; 4]);
                crate::image_cmds::fill_background_extension(surf, canvas, was, &white);
            }
        }
    }
    Ok(())
}

/// `surf` moved by `by`, refused when its pixels would leave the i32 plane (a mask or stored video
/// frame can hold pixels anywhere); the margin of a tile keeps the tile arithmetic inside it too.
fn translate_checked(surf: &Surface, by: (i32, i32)) -> Result<Surface> {
    let b = surf.content_bounds();
    if !b.is_empty() {
        let m = photocraft_geom::TILE_SIZE;
        let fits =
            |lo: i32, hi: i32, d: i32| lo.checked_add(d).and_then(|v| v.checked_sub(m)).is_some() && hi.checked_add(d).and_then(|v| v.checked_add(m)).is_some();
        if !fits(b.x0, b.x1, by.0) || !fits(b.y0, b.y1, by.1) {
            return Err(EngineError::Other("Auto-Align's placement would move pixels out of range; the document was not changed".into()));
        }
    }
    Ok(translate_surface(surf, by.0, by.1))
}

/// The bytes per pixel of the white border a growing canvas gives the Background and, when it is a
/// generative layer, each of its variations: nothing for a selected Background, which becomes
/// "Layer 0" when the canvas grows and so gets no border.
fn border_bytes_per_px(doc: &Document, ids: &[LayerId]) -> u64 {
    doc.background().filter(|l| !ids.contains(&l.id)).map_or(0, |l| {
        let variations = l.generative.iter().flat_map(|g| &g.variations);
        l.surface().into_iter().chain(variations).map(|s| 4 * s.channels() as u64).fold(0, u64::saturating_add)
    })
}

/// Crops `surf` to `canvas` unless it is empty or already inside it.
fn clip_surface(surf: &mut Surface, canvas: Rect) -> Result<()> {
    let b = surf.content_bounds();
    if b.is_empty() || b.intersect(&canvas) == b {
        return Ok(());
    }
    crate::allocation::check_dense(b.intersect(&canvas), 4 * surf.channels() as u64, "Auto-Align Layers")?;
    *surf = crop_surface(surf, canvas);
    Ok(())
}

/// The unselected pixel layers are clipped to the canvas after aligning, as measured: the
/// displayed raster and, for a video layer, every stored frame (they come back when the playhead
/// moves).
fn clip_unselected(doc: &mut Document, ids: &[LayerId]) -> Result<()> {
    let canvas = doc.bounds();
    let mut result = Ok(());
    crate::image_cmds::for_each_layer(&mut doc.layers, &mut |l| {
        if result.is_err() || ids.contains(&l.id) {
            return;
        }
        if let LayerContent::Raster(surf) = &mut l.content {
            result = clip_surface(surf, canvas);
        }
        if let Some(v) = &mut l.video {
            for frame in v.frames.iter_mut().chain(v.original_frames.iter_mut().flatten()) {
                if result.is_err() {
                    break;
                }
                result = clip_surface(frame, canvas);
            }
        }
        if let Some(g) = &mut l.generative {
            for v in &mut std::sync::Arc::make_mut(g).variations {
                if result.is_err() {
                    break;
                }
                result = clip_surface(v, canvas);
            }
        }
    });
    result
}

/// Auto-Align's warning when Vignette Removal was asked for but the layers' overlaps show no falloff to remove.
const NO_VIGNETTE: &str = "Vignette Removal found no vignetting to remove: the layers' overlaps don't show any (layers that nearly coincide, as in a focus or exposure bracket, can't show it)";

/// Whether the falloff `log V = a·r² + b·r⁴` changes no pixel by as much as 1% out to the corners (r² = 1): what the
/// overlaps of layers that nearly coincide leave, where the estimate stays at its prior.
fn negligible([a, b]: [f64; 2]) -> bool {
    (0..=10).map(|i| f64::from(i) / 10.0).all(|r2| (a * r2 + b * r2 * r2).abs() < 0.01)
}

/// The most memory Auto-Blend's working buffers may take past the canvas: a bound independent
/// of the layers' own bounding boxes, which a sparse layer (a dot at each far corner) can make
/// arbitrarily large, and of how many layers are blended.
const MAX_BLEND_BYTES: u64 = 4 << 30;

/// What Auto-Blend's buffers hold per work-area pixel, as f32: each layer's pixels, luminance,
/// alpha and mask weight, plus the merged picture and the depth map. A `stack` blend also holds
/// `fuse_stack`'s pyramids when `fuse` (a `stack` blend with Seamless Tones; 4/3 of a level 0
/// each): the accumulated and the current image's (`channels` each), and about seven single-channel ones (luma, alpha, energies, winners, halo).
fn blend_bytes_per_pixel(layers: u64, channels: u64, fuse: bool) -> u64 {
    let pyramids = if fuse { channels.saturating_mul(2).saturating_add(7).saturating_mul(4).div_ceil(3) } else { 0 };
    layers.saturating_mul(channels.saturating_add(3)).saturating_add(channels.saturating_mul(2)).saturating_add(pyramids).saturating_mul(4)
}

/// The share of the shift toward the merged picture's mean that `pull_toward_blend` applies: each
/// layer moves half of the way. Two exposures are meant to be pulled toward each other, not made
/// equal: a layer's own mean is also the true brightness of its part of the scene (a sky is
/// brighter than a shaded floor), so closing the whole gap would flatten that tonal difference.
/// Half narrows the gap visibly and keeps a gap that the two layers' different content can
/// justify; the masks are hard at the seam, so what is left of it shows there too.
const BLEND_PULL_SHARE: f64 = 0.5;

/// Moves a layer's own pixels toward the merged picture (#14210): each colour channel is shifted
/// by a share (`BLEND_PULL_SHARE`) of the difference
/// between the merged picture's mean and the layer's mean, over the pixels where the layer is the
/// one shown (mask weight over a half). That is the exposure and colour correction the merged
/// picture already carries, kept on the layer itself and applied in part, so that two layers end
/// closer to each other and not equal. It is an offset, not a gain: a gain would scale the
/// layer's noise (its standard deviation) with its mean, while a shift moves the levels and leaves
/// the spread as it was. Pixels the layer does not cover keep their samples, and so does every
/// alpha. Returns whether anything changed.
///
/// It works in the document's own channels: through RGB and back, CMYK black would be separated into
/// four inks and a Lab colour outside sRGB lost. `clipped` says the merged picture was held to 0..=1
/// (`fuse_stack`): the layer's mean is then taken over the same clipped samples, or a 32-bit
/// highlight would read as an exposure difference. Samples that are not finite count in no mean.
fn pull_toward_blend(fmt: &photocraft_color::PixelFormat, layer: &mut [f32], alpha: &[f32], weight: &[f32], blended: &[f32], clipped: bool) -> bool {
    let n = fmt.channels();
    let k = fmt.mode.color_channels();
    let (mut own, mut merged, mut shown) = (vec![0.0f64; k], vec![0.0f64; k], 0u64);
    for (i, (a, w)) in alpha.iter().zip(weight).enumerate() {
        let (l, b) = (&layer[i * n..i * n + k], &blended[i * n..i * n + k]);
        if *a > 0.5 && *w >= 0.5 && l.iter().chain(b).all(|v| v.is_finite()) {
            for c in 0..k {
                own[c] += f64::from(if clipped { l[c].clamp(0.0, 1.0) } else { l[c] });
                merged[c] += f64::from(b[c]);
            }
            shown += 1;
        }
    }
    if shown == 0 {
        return false;
    }
    // The shift of each channel's mean, held to half the range so one odd region cannot throw a layer.
    let shift: Vec<f32> = own.iter().zip(&merged).map(|(own, merged)| (BLEND_PULL_SHARE * (merged - own) / shown as f64).clamp(-0.5, 0.5) as f32).collect();
    if shift.iter().all(|d| d.abs() < 1e-4) {
        return false;
    }
    let float = fmt.sample == photocraft_color::SampleType::F32;
    for (px, a) in layer.chunks_exact_mut(n).zip(alpha) {
        if *a > 0.0 {
            for (v, d) in px.iter_mut().zip(&shift) {
                // Integer samples stay in 0..=1; a 32-bit sample outside it is scene data the layer keeps.
                *v = if float { *v + d } else { (*v + d).clamp(0.0, 1.0) };
            }
        }
    }
    true
}

/// Auto-Blend's buffers, for allocation errors.
const BLEND_BUFFERS: &str = "Auto-Blend Layers";

/// Auto-Blend Layers. The blend and Fill Transparent Areas are separate History states, but the
/// command is one: when the fill fails, the blend goes too, and the document, its History and
/// the journal are as they were before the call (#21279).
fn auto_blend(s: &mut Session, p: &Value) -> Result<Value> {
    let checkpoint = if p.get("contentAwareFill").and_then(Value::as_bool) == Some(true) { Some(crate::analysis_cmds::Checkpoint::of(s)?) } else { None };
    let revision = s.active().map(|st| st.revision);
    match auto_blend_steps(s, p) {
        Err(e) => {
            // A refusal before any edit changed nothing: restoring would still move the revision,
            // which ends what Fade can fade.
            if let Some(checkpoint) = checkpoint
                && s.active().map(|st| st.revision) != revision
            {
                checkpoint.restore(s)?;
            }
            Err(e)
        }
        ok => ok,
    }
}

fn auto_blend_steps(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "edit.autoBlendLayers";
    if has_type_or_smart_object(s) {
        return Err(EngineError::Other(BLEND_UNAVAILABLE.into()));
    }
    let (ids, entries) = blend_layers(s);
    if ids.len() < 2 {
        return Err(bad(cmd, "select two or more pixel layers"));
    }
    let method = p.get("method").and_then(Value::as_str).unwrap_or("panorama");
    if !matches!(method, "panorama" | "stack") {
        return Err(bad(cmd, "`method` must be panorama|stack"));
    }
    let seamless = p.get("seamlessTones").and_then(Value::as_bool).unwrap_or(true);
    let halo = match p.get("haloControl") {
        None | Some(Value::Null) => pyramid::StackFusion::default().halo,
        Some(v) => match v.as_f64() {
            Some(h) if (0.0..=f64::from(pyramid::HALO_MAX)).contains(&h) => h as f32,
            _ => return Err(bad(cmd, format!("`haloControl` must be a number from 0 to {}", pyramid::HALO_MAX))),
        },
    };
    let want_depth = p.get("depthMap").and_then(Value::as_bool).unwrap_or(false);
    if want_depth && method != "stack" {
        return Err(bad(cmd, "`depthMap` needs `method`: stack"));
    }
    // Fill Transparent Areas (#14211): a wrong type is an error, not "off".
    let fill_transparent = match p.get("contentAwareFill") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(on)) => *on,
        Some(_) => return Err(bad(cmd, "`contentAwareFill` must be a boolean")),
    };
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let doc: std::sync::Arc<Document> = st.doc.clone();
    // Its merged layer stamps the visible selected layers: refuse before the blend changes anything.
    if fill_transparent && !ids.iter().any(|id| doc.layer(*id).is_some_and(|l| l.visible)) {
        return Err(EngineError::Other("the selected layers are all hidden".into()));
    }
    let mut union = Rect::EMPTY;
    let mut content_px = 0u64;
    let px_of = |r: &Rect| u64::from(r.width()) * u64::from(r.height());
    for id in &ids {
        if let Some(b) = doc.layer(*id).and_then(|l| l.surface()).map(|s| s.content_bounds()) {
            union = union.union(&b);
            content_px = content_px.saturating_add(px_of(&b));
        }
    }
    // The whole layers, past the canvas too (#5745): Auto-Align leaves a panorama's layers
    // partly off the canvas, and Photoshop masks and blends all of each layer, so Reveal All
    // shows the whole panorama. Layers so far apart that their bounds are mostly empty, or
    // whose buffers would exceed `MAX_BLEND_BYTES`, keep to the canvas.
    let canvas = doc.bounds();
    let channels = ids.iter().filter_map(|id| doc.layer(*id).and_then(|l| l.surface()).map(|s| s.channels() as u64)).max().unwrap_or(4);
    let per_px = blend_bytes_per_pixel(ids.len() as u64, channels, method == "stack" && seamless);
    let fits = px_of(&union).saturating_mul(per_px) <= MAX_BLEND_BYTES && px_of(&union) <= content_px.max(px_of(&canvas)).saturating_mul(2);
    let area = if fits { union } else { union.intersect(&canvas) };
    if area.is_empty() {
        return Err(EngineError::Other("the selected layers are empty".into()));
    }
    // The fallback (the canvas) can still be past the budget: a huge canvas, or sparse layers
    // whose content bounds fill it. Refuse before any layer is expanded into dense buffers.
    if px_of(&area).saturating_mul(per_px) > MAX_BLEND_BYTES {
        return Err(EngineError::Other(format!(
            "Auto-Blend would need more than {} MB for {} layers over {} x {} px; blend fewer or smaller layers",
            MAX_BLEND_BYTES >> 20,
            ids.len(),
            area.width(),
            area.height()
        )));
    }
    // Fill Transparent Areas loads the merged layer's transparency over the whole canvas (an RGBA f32 read and its alpha
    // plane, 20 bytes a pixel) after the blend has changed the document: refuse a canvas that cannot hold it up front.
    if fill_transparent {
        crate::allocation::check_dense(canvas, 20, "Auto-Blend's Fill Transparent Areas")?;
    }
    let (w, h) = (area.width() as usize, area.height() as usize);
    let mut imgs: Vec<Vec<f32>> = Vec::new();
    let mut luma: Vec<Vec<f32>> = Vec::new();
    let mut alpha: Vec<Vec<f32>> = Vec::new();
    let mut fmt = None;
    for id in &ids {
        let l = doc.layer(*id).ok_or(EngineError::NoLayer(*id))?;
        let surf = l.surface().ok_or(EngineError::NoLayer(*id))?;
        let (px, f) = (crate::allocation::read_region(surf, area, BLEND_BUFFERS)?, surf.format());
        let n = f.channels();
        let (mut lv, mut av) = (crate::allocation::filled(w * h, 0.0f32, BLEND_BUFFERS)?, crate::allocation::filled(w * h, 0.0f32, BLEND_BUFFERS)?);
        for i in 0..w * h {
            let c = to_rgba(&f, &px[i * n..(i + 1) * n]);
            lv[i] = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
            av[i] = c[3];
        }
        if fmt.is_some_and(|g: photocraft_color::PixelFormat| g != f) {
            return Err(EngineError::Other("the layers have different pixel formats".into()));
        }
        fmt = Some(f);
        imgs.push(px);
        luma.push(lv);
        alpha.push(av);
    }
    let fmt = fmt.ok_or(EngineError::NoDocument)?;
    let (weights, blended) = if method == "stack" {
        let weights = pyramid::stack_weights(w, h, &luma, &alpha);
        let blended = seamless.then(|| {
            let refs: Vec<&[f32]> = imgs.iter().map(Vec::as_slice).collect();
            let p = pyramid::StackFusion { halo, ..Default::default() };
            pyramid::fuse_stack(w, h, fmt.channels(), &refs, &luma, &alpha, p)
        });
        (weights, blended)
    } else {
        // Panorama: seams routed through agreement, multi-band blended (photo_cmds).
        let surfs: Vec<Surface> =
            ids.iter().map(|id| doc.layer(*id).and_then(|l| l.surface()).cloned().ok_or(EngineError::NoLayer(*id))).collect::<Result<_>>()?;
        let order = seam_order(&surfs, 0);
        // Seamless Tones and Colors also evens out exposure and colour between the layers (gain
        // compensation over their overlaps), as in Photomerge.
        let opt = BlendOptions { seamless, gains: seamless, geometry: None, budget: None };
        let b = seam_blend(surfs, area, &order, opt, None)?;
        let weights: Vec<Vec<f32>> = b.layers.iter().map(|(_, m)| m.read_region(area)).collect();
        let blended = seamless.then(|| b.composite.read_region(area));
        (weights, blended)
    };
    // The Background can't have a mask. In a two-layer panorama Photoshop leaves it the
    // Background, unmasked under the other layer (#14214); otherwise (not measured yet) it
    // becomes a normal layer first, as when adding a mask to it (#5745).
    let keep_background = method == "panorama" && ids.len() == 2;
    // The kept Background shows wherever it has pixels, so the other layer shows only where it
    // doesn't: hidden over the canvas the Background fills, as measured; past the canvas its
    // seam weights stay as they were. Done before the tones are
    // pulled, so a layer the Background hides is not toned from pixels that are not shown.
    let mut weights = weights;
    let bg_alpha = ids.iter().zip(&alpha).find(|(id, _)| keep_background && doc.is_background(**id)).map(|(_, a)| a);
    if let Some(bg_alpha) = bg_alpha {
        for (id, wt) in ids.iter().zip(weights.iter_mut()) {
            if !doc.is_background(*id) {
                for (v, a) in wt.iter_mut().zip(bg_alpha) {
                    *v *= 1.0 - a;
                }
            }
        }
    }
    // Seamless Tones and Colors changes the layers' own pixels (#14210), toward the merged picture.
    // A pixel-locked layer keeps its pixels: it still takes part in the blend and gets its mask, but
    // its tones are left as they were, and the reply says so.
    let locked: Vec<bool> = ids.iter().map(|id| doc.effective_locks(*id)).map(|l| l.all || l.pixels).collect();
    let toned: Vec<bool> = match &blended {
        Some(merged) => imgs
            .iter_mut()
            .zip(&alpha)
            .zip(&weights)
            .zip(&locked)
            .map(|(((img, a), w), locked)| !locked && pull_toward_blend(&fmt, img, a, w, merged, method == "stack"))
            .collect(),
        None => vec![false; ids.len()],
    };
    let warnings: Vec<String> = ids
        .iter()
        .zip(&locked)
        .filter(|(_, locked)| **locked && blended.is_some())
        .map(|(id, _)| format!("Seamless Tones left the pixel-locked layer \"{}\" as it was", doc.layer(*id).map_or("", |l| l.name.as_str())))
        .collect();
    // The depth map: the layer each pixel is sharpest in, from the focus volume guided by the
    // merged picture (or, without one, by the per-pixel pick), as a hidden gray layer, black =
    // the bottom layer, white = the top, ready for Lens Blur's depth map once on a mask.
    let depth_px = want_depth.then(|| {
        let n = fmt.channels();
        let guide: Vec<f32> = match &blended {
            Some(px) => (0..w * h)
                .map(|i| {
                    let c = to_rgba(&fmt, &px[i * n..(i + 1) * n]);
                    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
                })
                .collect(),
            None => (0..w * h).map(|i| luma.iter().zip(&weights).map(|(l, wt)| l[i] * wt[i]).sum()).collect(),
        };
        let refs: Vec<&[f32]> = luma.iter().map(Vec::as_slice).collect();
        let dm = photocraft_algo::dff::depth_from_focus(&refs, &guide, w, h, &photocraft_algo::dff::DepthParams::default());
        let scale = 1.0 / (ids.len() - 1).max(1) as f32;
        let mut out = vec![0.0f32; w * h * n];
        for (i, d) in dm.depth.iter().enumerate() {
            let g = (d * scale).clamp(0.0, 1.0);
            photocraft_raster::from_rgba_into(&fmt, [g, g, g, 1.0], &mut out[i * n..(i + 1) * n]);
        }
        out
    });
    // The merged and Depth layers go above the top entry that took part: above a selected group
    // rather than inside it (#14206); with pixel layers only, that entry is the top blended layer.
    let top = entries.last().copied().ok_or_else(|| EngineError::Other("Auto-Blend needs two or more layers".into()))?;
    let label = "Auto-Blend Layers";
    // Stack Images leaves the bottom layer showing everywhere, under the sharp parts of the
    // layers above (#14212). Measured with two layers, Seamless Tones off and no masks before;
    // the other runs keep complementary masks. Within that case the mask is white whatever the
    // layers hold (#16725): a soft or styled top, a group, effects or Advanced Blending on the
    // bottom, or bottom pixels past the blended area, even where that changes the composite.
    let reveal_bottom = method == "stack" && !seamless && ids.len() == 2 && ids.iter().all(|id| doc.layer(*id).is_some_and(|l| l.mask.is_none()));
    // Where the history stood, so a Fill Transparent Areas that fails takes the blend back with it.
    let current = |s: &Session| s.active().and_then(|st| st.history.row_id(st.history.past_len()));
    let state_before = current(s);
    let depth_layer = s.edit(label, |doc, active| {
        for (i, (id, wt)) in ids.iter().zip(&weights).enumerate() {
            if toned[i]
                && let Some(surf) = doc.layer_mut(*id).and_then(Layer::surface_mut)
            {
                surf.write_region(area, &imgs[i]);
                surf.prune();
            }
            if doc.is_background(*id) {
                if keep_background {
                    continue;
                }
                crate::extra_cmds::background_to_layer_for_mask(doc, *id);
            }
            let l = doc.layer_mut(*id).ok_or(EngineError::NoLayer(*id))?;
            let mask = if reveal_bottom && i == 0 {
                LayerMask::reveal_all()
            } else {
                let mut mask = LayerMask::hide_all();
                mask.surface.write_region(area, wt);
                mask.surface.prune();
                mask
            };
            l.mask = Some(mask);
        }
        let depth_id = depth_px.as_ref().map(|px| {
            let mut l = Layer::raster(doc.next_layer_name("Depth"), fmt);
            l.visible = false;
            if let Some(surf) = l.surface_mut() {
                surf.write_region(area, px);
                surf.prune();
            }
            crate::layer_place::insert_new(doc, Some(top), l, crate::layer_place::Place::Above)
        });
        if depth_id.is_some() {
            *active = depth_id;
        }
        Ok(depth_id)
    })?;
    let merged = if fill_transparent {
        match fill_transparent_areas(s, &entries) {
            Ok(merged) => Some(merged),
            Err(e) => {
                // The blend, the stamp and the selection are already recorded: the command fails as a whole.
                let mut guard = 0;
                while current(s) != state_before && guard < 16 && s.rollback() {
                    guard += 1;
                }
                return Err(e);
            }
        }
    } else {
        None
    };
    Ok(json!({
        "method": method,
        "layers": ids.iter().map(|i| i.0).collect::<Vec<_>>(),
        "depth": depth_layer.map(|l| l.0),
        "merged": merged.map(|l| l.0),
        "warnings": warnings,
    }))
}

/// Auto-Blend's Fill Transparent Areas (#14211), after the blend: a stamp of the entries that took
/// part, a lending group as itself (#14206) (`<top entry> (merged)`, selected alone, history state
/// "Stamp Layers"), a "Trim" state (the canvas never changes, so it changes nothing) and, where
/// the merged layer has transparent pixels, "Load Selection" of them and a Content-Aware Fill
/// with its defaults (state "Fill"), each its own undo step. These are the registered commands, so
/// the fill is the one `edit.contentAwareFill` makes.
fn fill_transparent_areas(s: &mut Session, ids: &[LayerId]) -> Result<LayerId> {
    let layers: Vec<u64> = ids.iter().map(|id| id.0).collect();
    s.execute("layer.select", json!({"layers": layers}))?;
    let stamped = s.execute("layer.stampDown", json!({}))?;
    let merged = stamped.get("layer").and_then(Value::as_u64).map(LayerId).ok_or_else(|| EngineError::Other("Stamp Layers made no layer".into()))?;
    s.edit("Trim", |_, _| Ok(()))?;
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let bounds = st.doc.bounds();
    let transparent = st.doc.layer(merged).and_then(Layer::surface).is_some_and(|surf| {
        let fmt = surf.format();
        // A pixel the layer does not hold is transparent, so a layer short of the canvas counts too.
        let held = surf.content_bounds();
        // Load Selection stores the coverage as 8 bits, so an alpha that rounds to 255 selects
        // nothing; count only what the selection will hold, or the fill finds it empty.
        held.intersect(&bounds) != bounds || surf.read_region(bounds).chunks(fmt.channels()).any(|px| to_rgba(&fmt, px)[3] < 1.0 - 0.5 / 255.0)
    });
    if transparent {
        s.execute("select.loadSelection", json!({"channel": "transparency", "layer": merged.0, "invert": true}))?;
        let st = s.active().ok_or(EngineError::NoDocument)?;
        if st.doc.selection.as_ref().is_none_or(|m| m.content_bounds().is_empty()) {
            return Ok(merged);
        }
        // The current state's id changes when the fill adds a state, even at `max_states`,
        // where the oldest state drops out and the count of past states stays the same.
        let current = |s: &Session| s.active().and_then(|st| st.history.row_id(st.history.past_len()));
        let before = current(s);
        s.execute("edit.contentAwareFill", json!({"layer": merged.0}))?;
        if current(s) != before
            && let Some(st) = s.active_mut()
        {
            st.history.set_current_label("Fill");
        }
    }
    Ok(merged)
}

macro_rules! spec {
    ($id:literal, $label:literal, $params:literal, $enabled:expr, $run:expr) => {
        CommandSpec { id: $id, label: $label, menu: &["Edit"], shortcut: None, params: $params, enabled: $enabled, run: $run, journal: true }
    };
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "edit.autoAlignLayers",
            "Auto-Align Layers…",
            r##"{"projection":"auto|perspective|cylindrical|spherical|collage|reposition","reference":layer id?=the locked selected layer, else the bottom selected layer,"geometricCorrection":bool=false,"vignetteRemoval":bool=false (ignored with collage and reposition),"interpolation":"bicubic|bilinear|nearest","registration":"auto|features|intensity"}"##,
            two_layers,
            auto_align
        ),
        spec!(
            "edit.autoBlendLayers",
            "Auto-Blend Layers…",
            r##"{"method":"panorama|stack","seamlessTones":bool=true,"haloControl":0..8=2,"depthMap":bool=false,"contentAwareFill":bool=false (Fill Transparent Areas: adds a "<top layer> (merged)" stamp of the blended layers, selected alone, and fills its transparent pixels as edit.contentAwareFill does)}"##,
            blend_enabled,
            auto_blend
        ),
    ]
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod auto_blend_background_tests;

#[cfg(test)]
mod auto_align_canvas_tests;

#[cfg(test)]
mod auto_blend_stack_bottom_mask_tests;

#[cfg(test)]
mod auto_blend_group_tests;

#[cfg(test)]
mod auto_align_vignette_tests;

#[cfg(test)]
mod auto_align_reference_tests;
#[cfg(test)]
mod auto_blend_seamless_tones_tests;
