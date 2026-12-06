//! Edit › Auto-Align Layers and Auto-Blend Layers, on the selected pixel layers.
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
//! pyramids so transitions are invisible, the stack fused on the Laplacian pyramid, each
//! coefficient from the layer sharpest at that scale ([`pyramid::fuse_stack`]; `haloControl`
//! keeps a bright object's defocused glow out of the coarse levels).
//! Stack Images can also add a hidden Depth layer, the layer each pixel is sharpest in by depth
//! from focus ([`photocraft_algo::dff`]): black = the bottom layer, white = the top, so that once
//! on a layer mask it drives Lens Blur's depth map.

use photocraft_algo::panorama::{Layout, Placement};
use photocraft_algo::pyramid;
use photocraft_algo::transform::Interp;
use photocraft_algo::warp::warp_mesh_gray;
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
    two_layers(s)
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
        // As in Photoshop, a locked layer stays put: it becomes the reference (#7080).
        None => ids.iter().copied().find(|id| pinned(&doc, *id)).unwrap_or(ids[0]),
    };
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
    if let Some(l) = moves.iter().find(|&&i| pinned(&doc, ids[i])).and_then(|&i| doc.layer(ids[i])) {
        return Err(EngineError::Other(format!("Auto-Align can't move the locked layer \"{}\"", l.name)));
    }
    let mut warped: Vec<(LayerId, Surface, Option<Surface>)> = moves
        .iter()
        .map(|&i| {
            let pl = al.placements[i].as_ref().ok_or_else(|| EngineError::Other("Auto-Align lost a layer's placement".into()))?;
            let l = doc.layer(ids[i]).ok_or(EngineError::NoLayer(ids[i]))?;
            let surf = l.surface().ok_or(EngineError::NoLayer(ids[i]))?;
            let b = surf.content_bounds();
            let px = if b.is_empty() { surf.clone() } else { warp_placed(surf, b, (0.0, 0.0), pl, (0.0, 0.0), interp)? };
            // Masks warp as masks: one grey channel whose outside keeps its default (reveal-all
            // stays revealed), not as colour, which would come back grey + alpha reading 0 outside.
            let mask = match l.mask.as_ref() {
                Some(m) => Some(match plane_matrix(pl, (0.0, 0.0)) {
                    Some(h) => crate::transform_cmds::warp_gray(&m.surface, &h, Interp::Bilinear)?,
                    None => warp_mesh_gray(&m.surface, &|x, y| pl.forward(x, y), Interp::Bilinear),
                }),
                None => None,
            };
            Ok((ids[i], px, mask))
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
        let mut layers: Vec<(&Surface, &Placement)> = warped.iter().zip(&moves).filter_map(|((_, px, _), &i)| Some((px, al.placements[i].as_ref()?))).collect();
        layers.extend(still.map(|(i, pl)| (still_warped.as_ref().unwrap_or(surfs[i]), pl)));
        let v = estimate_vignette(&layers, size)?;
        if negligible(v) {
            warnings.push(NO_VIGNETTE.to_owned());
        } else {
            for ((_, px, _), &i) in warped.iter_mut().zip(&moves) {
                if let Some(pl) = al.placements[i].as_ref() {
                    *px = remove_vignette(px, pl, size, v);
                }
            }
            if let Some((i, pl)) = still {
                let locks = doc.effective_locks(ids[i]);
                if locks.all || locks.pixels {
                    warnings
                        .push(format!("Vignette Removal left the locked reference layer \"{}\" as it was", doc.layer(ids[i]).map_or("", |l| l.name.as_str())));
                } else {
                    reference_px = Some((ids[i], remove_vignette(surfs[i], &Placement { k1: 0.0, ..pl.clone() }, size, v)));
                }
            }
        }
        falloff = Some(v);
    }
    s.edit("Auto-Align Layers", |doc, _| {
        for (id, px, mask) in &warped {
            // Photoshop turns the Background into a normal layer before moving it.
            crate::extra_cmds::background_to_layer(doc, *id);
            let l = doc.layer_mut(*id).ok_or(EngineError::NoLayer(*id))?;
            if let Some(surf) = l.surface_mut() {
                *surf = px.clone();
            }
            if let (Some(m), Some(ms)) = (&mut l.mask, mask) {
                m.surface = ms.clone();
            }
        }
        // The reference doesn't move, so a Background stays the Background.
        if let Some((id, px)) = &reference_px
            && let Some(surf) = doc.layer_mut(*id).ok_or(EngineError::NoLayer(*id))?.surface_mut()
        {
            *surf = px.clone();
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

/// Gives `layer` the tones of the merged picture `blended` (the same work area, `fmt` samples)
/// (#14210): each colour channel is scaled by `g`, the ratio of the merged picture's channel to the
/// layer's over the pixels where the layer is the one shown (mask weight over a half). That is
/// the exposure and colour correction the merged picture already carries, kept on the layer
/// itself; it is applied in full, as the merged layer showed it before. Pixels the layer does not
/// cover keep their samples, and so does every alpha. Returns whether anything changed.
fn pull_toward_blend(fmt: &photocraft_color::PixelFormat, layer: &mut [f32], alpha: &[f32], weight: &[f32], blended: &[f32]) -> bool {
    let n = fmt.channels();
    let (mut own, mut merged) = ([0.0f64; 3], [0.0f64; 3]);
    for (i, (a, w)) in alpha.iter().zip(weight).enumerate() {
        if *a > 0.5 && *w >= 0.5 {
            let (l, b) = (to_rgba(fmt, &layer[i * n..(i + 1) * n]), to_rgba(fmt, &blended[i * n..(i + 1) * n]));
            for c in 0..3 {
                own[c] += f64::from(l[c]);
                merged[c] += f64::from(b[c]);
            }
        }
    }
    let factor: [f32; 3] = std::array::from_fn(|c| if own[c] > 1e-6 { (merged[c] / own[c]).clamp(0.5, 2.0) as f32 } else { 1.0 });
    if factor.iter().all(|f| (f - 1.0).abs() < 1e-4) {
        return false;
    }
    let top = if fmt.sample == photocraft_color::SampleType::F32 { f32::MAX } else { 1.0 };
    for (i, a) in alpha.iter().enumerate() {
        if *a > 0.0 {
            let c = to_rgba(fmt, &layer[i * n..(i + 1) * n]);
            // Integer samples end at 1; a 32-bit sample above 1 is a highlight the layer holds and keeps.
            let scale = |k: usize| (c[k] * factor[k]).clamp(0.0, top);
            let scaled = [scale(0), scale(1), scale(2), c[3]];
            photocraft_raster::from_rgba_into(fmt, scaled, &mut layer[i * n..(i + 1) * n]);
        }
    }
    true
}

/// Auto-Blend's buffers, for allocation errors.
const BLEND_BUFFERS: &str = "Auto-Blend Layers";

fn auto_blend(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "edit.autoBlendLayers";
    if has_type_or_smart_object(s) {
        return Err(EngineError::Other(BLEND_UNAVAILABLE.into()));
    }
    let ids = selected_pixel_layers(s);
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
            .map(|(((img, a), w), locked)| !locked && pull_toward_blend(&fmt, img, a, w, merged))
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
    let top = *ids.last().ok_or_else(|| EngineError::Other("Auto-Blend needs two or more layers".into()))?;
    let label = "Auto-Blend Layers";
    // The Background can't have a mask. In a two-layer panorama Photoshop leaves it the
    // Background, unmasked under the other layer (#14214); otherwise (not measured yet) it
    // becomes a normal layer first, as when adding a mask to it (#5745).
    let keep_background = method == "panorama" && ids.len() == 2;
    // The kept Background shows wherever it has pixels, so the other layer shows only where it
    // doesn't: hidden over the canvas the Background fills, as measured; past the canvas its
    // seam weights stay as they were.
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
    // Stack Images leaves the bottom layer showing everywhere, under the sharp parts of the
    // layers above (#14212). Measured with two layers, Seamless Tones off and no masks before;
    // the cases not measured keep complementary masks. The reveal must leave the composite as it
    // was, so it is kept only where the layer above hides every bottom pixel it uncovers.
    let reveal_bottom = method == "stack"
        && !seamless
        && ids.len() == 2
        && ids.iter().all(|id| doc.layer(*id).is_some_and(|l| l.mask.is_none()))
        && revealing_the_bottom_keeps_the_composite(&doc, &ids, area, &alpha, &weights);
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
    let merged = if fill_transparent { Some(fill_transparent_areas(s, &ids)?) } else { None };
    Ok(json!({
        "method": method,
        "layers": ids.iter().map(|i| i.0).collect::<Vec<_>>(),
        "depth": depth_layer.map(|l| l.0),
        "merged": merged.map(|l| l.0),
        "warnings": warnings,
    }))
}

/// Auto-Blend's Fill Transparent Areas (#14211), after the blend: a stamp of the blended layers
/// (`<top layer> (merged)`, selected alone, history state "Stamp Layers"), a "Trim" state (the
/// canvas never changes, so it changes nothing) and, where the merged layer has transparent
/// pixels, "Load Selection" of them and a Content-Aware Fill with its defaults (state "Fill"),
/// each its own undo step. These are the registered commands, so the fill is the one
/// `edit.contentAwareFill` makes.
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

/// Whether a reveal-all mask on the bottom of two stacked layers draws the same composite as its
/// focus-weight mask (#14212). The reveal uncovers bottom pixels wherever that weight is below 1;
/// each one must sit under an opaque, fully weighted pixel of the top layer, drawn normally at
/// full opacity and not clipped, since a clipped top takes its coverage from the bottom's mask.
/// Both must sit in the same group: a group holding only the top (its opacity, fill, blend or
/// mask) would thin the top's coverage over the bottom, and so would Blend If on the top. The
/// bottom must have no effects, which would trace the wider mask, no Advanced Blending that acts
/// (a knockout or blend that ignores its transparency covers all the mask reveals), and no pixels
/// outside `area`, which its old mask hid: neither content nor an opaque default pixel, which
/// `content_bounds` leaves out.
fn revealing_the_bottom_keeps_the_composite(doc: &Document, ids: &[LayerId], area: Rect, alpha: &[Vec<f32>], weights: &[Vec<f32>]) -> bool {
    let (Some(bottom), Some(top)) = (doc.layer(ids[0]), doc.layer(ids[1])) else { return false };
    let index = doc.layers.index();
    if index.parent(ids[0]) != index.parent(ids[1]) {
        return false;
    }
    let bottom_inside = bottom.surface().is_some_and(|s| {
        let b = s.content_bounds();
        to_rgba(&s.format(), &s.default_pixel())[3] <= 0.0 && (b.is_empty() || b.intersect(&area) == b)
    });
    let no_effects = |l: &Layer| !l.effects.enabled || l.effects.items.iter().all(|e| !e.enabled());
    let top_plain = top.visible
        && top.blend == photocraft_color::BlendMode::Normal
        && top.opacity >= 1.0
        && top.fill_opacity >= 1.0
        && !top.clipped
        && top.vector_mask.is_none()
        && top.excluded_channels == 0
        && !photocraft_compose::blend_if_active(top, doc.mode)
        && no_effects(top);
    if !bottom_inside || !no_effects(bottom) || photocraft_compose::advanced_active(bottom, &[]) || !top_plain {
        return false;
    }
    // Masks are 8-bit: a weight that rounds to 255 shows the pixel in full. Pixel alpha keeps the
    // document's depth, so the top must be exactly opaque.
    let full = |v: f32| v >= 1.0 - 0.5 / 255.0;
    (0..alpha[0].len()).all(|i| alpha[0][i] <= 0.0 || full(weights[0][i]) || (alpha[1][i] >= 1.0 && full(weights[1][i])))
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
mod auto_blend_stack_bottom_mask_tests;

#[cfg(test)]
mod auto_align_vignette_tests;

#[cfg(test)]
mod auto_blend_seamless_tones_tests;
