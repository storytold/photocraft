use super::strokes::live_stroke;
use super::{Document, PhotocraftApp};
use eframe::wgpu;
use photocraft_doc::LayerContent;
use photocraft_engine::color_cmds::ColorExt;

/// The gradient a tool proposes this pass, shown over the document before it is committed: the layer it fills and the
/// fill (`gradient_ui::live_overlay::show`'s answer).
pub(crate) type LiveProposal<'a> = Option<&'a (photocraft_doc::LayerId, photocraft_doc::Fill)>;

fn buffer_to_image(buf: &photocraft_compose::Buffer) -> egui::ColorImage {
    // `buf.to_rgba8()` then `color_image`, fused: one parallel pass, no intermediate image.
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    let mut pixels = vec![egui::Color32::TRANSPARENT; buf.px.len()];
    let convert = |out: &mut [egui::Color32], src: &[[f32; 4]]| {
        for (o, p) in out.iter_mut().zip(src) {
            *o = egui::Color32::from_rgba_unmultiplied(q(p[0]), q(p[1]), q(p[2]), q(p[3]));
        }
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        use rayon::prelude::*;
        pixels.par_chunks_mut(16 * 1024).zip(buf.px.par_chunks(16 * 1024)).for_each(|(o, s)| convert(o, s));
    }
    #[cfg(target_arch = "wasm32")]
    convert(&mut pixels, &buf.px);
    egui::ColorImage::new([buf.rect.width() as usize, buf.rect.height() as usize], pixels)
}

/// `img` as an egui image: `ColorImage::from_rgba_unmultiplied`, in parallel off wasm. egui's own
/// conversion runs on one thread and took 37 ms of a 24 MP canvas or preview update, three times
/// the quantize before it.
fn color_image(img: &photocraft_raster::Rgba8Image) -> egui::ColorImage {
    let size = [img.width as usize, img.height as usize];
    let src = img.pixels.as_chunks::<4>().0;
    let mut pixels = vec![egui::Color32::TRANSPARENT; src.len()];
    let convert = |out: &mut [egui::Color32], src: &[[u8; 4]]| {
        for (o, &[r, g, b, a]) in out.iter_mut().zip(src) {
            *o = egui::Color32::from_rgba_unmultiplied(r, g, b, a);
        }
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        use rayon::prelude::*;
        pixels.par_chunks_mut(16 * 1024).zip(src.par_chunks(16 * 1024)).for_each(|(o, s)| convert(o, s));
    }
    #[cfg(target_arch = "wasm32")]
    convert(&mut pixels, src);
    egui::ColorImage::new(size, pixels)
}

/// A composite as monitor pixels: document profile → monitor profile (nothing to do in the
/// common sRGB-on-sRGB case).
pub(crate) fn display_image(display: Option<&photocraft_engine::display_color::CanvasDisplay>, buf: &photocraft_compose::Buffer) -> egui::ColorImage {
    match display {
        Some(d) if !d.is_identity() => color_image(&d.to_rgba8(buf)),
        _ => buffer_to_image(buf),
    }
}

/// The transparency checkerboard in document pixels, for a view whose cells fall on whole document pixels
/// ([`BakedChecker::of`]): the CPU canvas mixes it into the texels it reads, in linear light, since egui's blending
/// would mix the display-encoded values.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct BakedChecker {
    /// The side of a cell in document pixels.
    cell: i32,
    /// The document's first pixel lies in a dark cell: one axis runs against the screen's.
    dark_first: bool,
    /// The light and the dark colour.
    colors: [[u8; 3]; 2],
}

impl BakedChecker {
    /// Cells of `cell` device pixels in `colors`, as `view` shows them at `ppp`. `None` when a cell is not a whole
    /// number of document pixels (zoomed out, or most zooms between whole ones), or the view turns them off its axes.
    pub(crate) fn of(view: &craft::behavior::CanvasView, ppp: f32, cell: f32, colors: [[u8; 3]; 2]) -> Option<Self> {
        use craft::behavior::kurbo::Vec2;
        if !view.axis_aligned() {
            return None;
        }
        // The device pixels a document pixel spans along its axis, negative when it runs left or up.
        let along = |v: Vec2| {
            let v = view.map_vec(v) * ppp;
            let long = if v.x.abs() > v.y.abs() { v.x } else { v.y };
            let whole = long.round();
            // Only rounding error may be left: a baked cell that is stretched drifts from the screen's checkerboard.
            (whole != 0.0 && (long - whole).abs() <= whole.abs() * 1e-6).then_some(whole)
        };
        let (x, y) = (along(Vec2::new(1.0, 0.0))?, along(Vec2::new(0.0, 1.0))?);
        let side = cell / x.abs();
        (x.abs() == y.abs() && side >= 1.0 && side.fract() == 0.0).then_some(BakedChecker { cell: side as i32, dark_first: (x < 0.0) != (y < 0.0), colors })
    }

    /// Mixes the cells under `img`, whose first pixel is the document's pixel `at`: every pixel comes out opaque.
    pub(super) fn mix_under(&self, img: &mut egui::ColorImage, at: [i32; 2]) {
        let decode: [f32; 256] = std::array::from_fn(|v| photocraft_color::convert::srgb_to_linear(v as f32 / 255.0));
        let decoded = |v: u8| decode[usize::from(v)];
        let under = self.colors.map(|c| (egui::Color32::from_rgb(c[0], c[1], c[2]), c.map(decoded)));
        let width = img.size[0].max(1);
        for (row, pixels) in img.pixels.chunks_mut(width).enumerate() {
            let cell_y = (at[1] + row as i32).div_euclid(self.cell);
            for (col, px) in pixels.iter_mut().enumerate() {
                if px.a() == 255 {
                    continue;
                }
                let odd = ((at[0] + col as i32).div_euclid(self.cell) + cell_y).rem_euclid(2) == 1;
                let (cell, linear) = &under[usize::from(odd != self.dark_first)];
                if px.a() == 0 {
                    *px = *cell;
                    continue;
                }
                let a = f32::from(px.a()) / 255.0;
                let [r, g, b, _] = px.to_srgba_unmultiplied();
                let mix = |over: u8, under: f32| {
                    let v = photocraft_color::convert::linear_to_srgb(decoded(over) * a + under * (1.0 - a));
                    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
                };
                *px = egui::Color32::from_rgb(mix(r, linear[0]), mix(g, linear[1]), mix(b, linear[2]));
            }
        }
    }
}

/// The canvas display of `doc` on `display` (`None`: the main window's) and a key that changes
/// with it (folded into the canvas caches' preview keys, so a monitor or profile change
/// re-renders).
pub(crate) fn canvas_display(
    app: &PhotocraftApp,
    doc: &Document,
    display: Option<u32>,
) -> (Option<std::sync::Arc<photocraft_engine::display_color::CanvasDisplay>>, u64) {
    match app.session.color().canvas_display_for(doc, display.or(app.session.color().main_display)) {
        Ok(d) => {
            let k = d.key ^ ink_preview_key(doc) ^ active_only_key(app, doc);
            (Some(d), k)
        }
        Err(_) => (None, ink_preview_key(doc) ^ active_only_key(app, doc)),
    }
}

/// What View › Show Active Layer Only adds to `doc`'s display keys (#9705): 0 while it is off (or no layer is active),
/// else a key of the layer it shows. Folded into [`canvas_display`]'s key and the GPU texture's key, so turning it on or
/// off, or making another layer active, draws the whole canvas again instead of only an edit's damage. The clipping base
/// of the active layer and of each group holding it is folded in, as the view shows it: making or releasing a clipping
/// mask changes what draws beyond the damage of the clipped layer's own bounds. So are the groups holding it: moving
/// the layer into another group or artboard draws that one (an artboard's background) instead.
pub(crate) fn active_only_key(app: &PhotocraftApp, doc: &Document) -> u64 {
    const MIX: u64 = 0x9e37_79b9_7f4a_7c15;
    let Some((st, layer)) =
        app.session.documents().iter().find(|st| st.doc.id == doc.id).filter(|st| st.active_layer_only).and_then(|st| st.active_layer.map(|l| (st, l)))
    else {
        return 0;
    };
    let mut key = layer.0.wrapping_add(1).wrapping_mul(MIX);
    let mut level: &[photocraft_doc::Layer] = &st.doc.layers;
    for &at in st.doc.path_of(layer).iter().flatten() {
        // The groups holding the layer are drawn too: moving it into another group or artboard draws that one instead.
        if let Some(here) = level.get(at) {
            key = (key ^ here.id.0.wrapping_add(1)).wrapping_mul(MIX).rotate_left(23);
        }
        let clipped = level.get(at).is_some_and(|l| l.clipped);
        let base = level.get(..at).filter(|_| clipped).and_then(|below| below.iter().rev().find(|l| !l.clipped));
        if let Some(base) = base {
            key = (key ^ base.id.0.wrapping_add(1)).wrapping_mul(MIX).rotate_left(23);
        }
        let Some(children) = level.get(at).and_then(photocraft_doc::Layer::children) else { break };
        level = children;
    }
    key | 1 << 60
}

/// What a Multichannel document's ink preview depends on beyond its pixels: Color Settings ›
/// Spot (the dot gain the compositor adds). Folded into the display key, so changing the
/// setting redraws open Multichannel documents; other modes don't print inks.
pub(super) fn ink_preview_key(doc: &Document) -> u64 {
    if doc.mode == photocraft_color::ColorMode::Multichannel {
        u64::from(photocraft_compose::multichannel::spot_dot_gain().to_bits()).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1 << 62
    } else {
        0
    }
}

/// [`canvas_display`]'s key for the GPU canvas texture: what the texture stores, the same on
/// every display (the display LUT holds the monitor profile), with the ink preview (Multichannel
/// documents fill it from the CPU compositor, which adds the Spot dot gain).
pub(super) fn texture_key(display: Option<&photocraft_engine::display_color::CanvasDisplay>, doc: &Document) -> u64 {
    display.map_or(0, |d| d.texture_key) ^ ink_preview_key(doc)
}

/// `app.canvases` key: CPU canvas textures are per document and display (they hold monitor
/// values); the GPU canvas state uses [`GPU_OUTPUT`].
pub(crate) fn cache_key(doc: photocraft_doc::DocId, display: Option<u32>) -> (photocraft_doc::DocId, u32) {
    (doc, display.unwrap_or(0))
}

/// `app.canvases` output of the GPU canvas state (one texture per document for all displays).
pub(crate) const GPU_OUTPUT: u32 = u32::MAX;

/// The document to render: the committed one, or a clone with the live adjustment preview applied. It shows no
/// proposed gradient: only a canvas picture does ([`display_doc_live`]).
pub(crate) fn display_doc(app: &mut PhotocraftApp, idx: usize) -> (std::sync::Arc<Document>, u64) {
    display_doc_live(app, idx, None)
}

/// A preview of the open point text edit: its colour picked in a Type panel, its transform frame dragged, or a font
/// hovered. The mask preview takes only point type, so a paragraph box drag never reaches it.
fn type_edit_preview(app: &mut PhotocraftApp, idx: usize) -> Option<(std::sync::Arc<Document>, u64)> {
    crate::type_panels_ui::color_picker::display_doc(app, idx)
        .or_else(|| crate::type_transform::display_doc(app, idx))
        .or_else(|| crate::type_font_preview::display_doc(app, idx))
}

/// Set on a type edit preview's key when the Type Mask preview hides the working layer in it, so the
/// memo and textures tell it from the same preview with the layer shown. Type transform and font preview keys never
/// carry it, so clearing it gives the preview's own key back for their damage lookup.
pub(crate) const TYPE_MASK_PREVIEW: u64 = 1 << 54;

/// Key of the Type Mask preview's document with no type edit preview: the session document, working layer hidden.
pub(crate) fn type_mask_base_key(layer: photocraft_doc::LayerId) -> u64 {
    (1 << 52) | (layer.0 & ((1 << 40) - 1))
}

/// [`display_doc`] with the gradient `live` a tool proposes this pass. Nothing is kept for the next pass. Under View ›
/// Show Active Layer Only the document or preview shown has every layer of the document hidden but the active one, the
/// groups that hold it and its clipping base ([`active_only`]); the preview key stays the preview's own, and the display
/// keys carry the view ([`active_only_key`]).
pub(crate) fn display_doc_live(app: &mut PhotocraftApp, idx: usize, live: LiveProposal<'_>) -> (std::sync::Arc<Document>, u64) {
    let (doc, key) = display_doc_previews(app, idx, live);
    (active_only(app, idx, doc), key)
}

/// View › Show Active Layer Only (#9705): `doc` (document `idx` or a preview of it) with every layer of the document
/// hidden but its active layer, the groups that hold it and its clipping base, built once per shown document and layer;
/// `doc` itself while the view is off or no layer is active. Layers only the preview has (an adjustment preview's
/// temporary layer, a gradient's new layer, the inks of a Duotone document) stay as the preview has them. Only the
/// canvas picture changes: the document keeps every layer's visibility.
pub(crate) fn active_only(app: &mut PhotocraftApp, idx: usize, doc: std::sync::Arc<Document>) -> std::sync::Arc<Document> {
    prune_active_only(app);
    let Some(st) = app.session.documents().get(idx).filter(|st| st.active_layer_only) else {
        return doc;
    };
    let Some(mut layer) = st.active_layer else { return doc };
    // A gradient drawn on an empty active layer converts it in place under the preview's own id: that layer is the
    // active one in the preview.
    if doc.layer(layer).is_none() && doc.layer(crate::gradient_ui::PREVIEW_LAYER).is_some() {
        layer = crate::gradient_ui::PREVIEW_LAYER;
    }
    let session_doc = st.doc.clone();
    let slot = app.active_only_memo.entry(doc.id).or_default();
    if let Some((_, _, shown)) = slot.iter().find(|(from, shown_layer, _)| *shown_layer == layer && from.ptr_eq(&std::sync::Arc::downgrade(&doc))) {
        return shown.clone();
    }
    let Some(shown) = photocraft_engine::select_extra_cmds::active_layer_only(&doc, &session_doc, layer).map(std::sync::Arc::new) else {
        return doc;
    };
    // One copy per live document or preview the callers show (the canvas's and the Navigator's differ while a gradient
    // is proposed), a few at most.
    if slot.len() >= 4 {
        slot.remove(0);
    }
    slot.push((std::sync::Arc::downgrade(&doc), layer, shown.clone()));
    shown
}

/// Drops View › Show Active Layer Only's copies of closed documents, of documents whose view is off and of previews
/// that are gone, so they do not hold the pixels they share (each pass and after each command, and before each use).
pub(crate) fn prune_active_only(app: &mut PhotocraftApp) {
    let session = &app.session;
    app.active_only_memo.retain(|id, shown| {
        shown.retain(|(from, _, _)| from.strong_count() > 0);
        !shown.is_empty() && session.documents().iter().any(|st| st.doc.id == *id && st.active_layer_only)
    });
}

/// The document or live preview [`display_doc_live`] shows, before View › Show Active Layer Only: what the document's
/// own values (the histogram) count, whatever the view hides.
pub(crate) fn display_doc_previews(app: &mut PhotocraftApp, idx: usize, live: LiveProposal<'_>) -> (std::sync::Arc<Document>, u64) {
    // A comparison with the original holds every edit back, so its current side shows the committed document and no
    // preview of an edit still being chosen.
    if app.session.active_index() == Some(idx) && super::compare_split::on(app) {
        let snapshot = app.session.documents()[idx].doc.clone();
        return committed_display(app, snapshot);
    }
    if let Some(shown) = crate::frame_tool::display_doc(app, idx) {
        return shown;
    }
    if let Some(layer) = crate::type_tool::special_mode_mask_layer(app, idx) {
        // The Type Mask overlay reads glyph coverage from the shown document. Only the canvas
        // composite hides the working layer, so commits and the document retain its visibility.
        // A transform, font or colour preview of the edit is built first and the layer hidden
        // in it, so the tint follows the preview before it is applied (#20797).
        let (snapshot, key) = match type_edit_preview(app, idx) {
            Some((doc, preview)) => (doc, preview ^ TYPE_MASK_PREVIEW),
            None => (app.session.documents()[idx].doc.clone(), type_mask_base_key(layer)),
        };
        if let Some(doc) = memo_display(app, &snapshot, key, || {
            let mut shown = (*snapshot).clone();
            shown.layer_mut(layer)?.visible = false;
            Some(shown)
        }) {
            return (doc, key);
        }
    }
    if let Some(shown) = crate::type_panels_ui::color_picker::display_doc(app, idx) {
        return shown;
    }
    if let Some(shown) = crate::color_picker_preview::display_doc(app, idx) {
        return shown;
    }
    if let Some(shown) = crate::solid_fill_ui::display_doc(app, idx) {
        return shown;
    }
    if let Some(shown) = crate::pattern_fill_ui::display_doc(app, idx) {
        return shown;
    }
    if let Some(shown) = crate::shape_fill_ui::display_doc(app, idx) {
        return shown;
    }
    if let Some(shown) = crate::type_path_placement::display_doc(app, idx) {
        return shown;
    }
    if let Some(shown) = crate::type_transform::display_doc(app, idx) {
        return shown;
    }
    if let Some(shown) = crate::type_font_preview::display_doc(app, idx) {
        return shown;
    }
    // A paragraph-box handle drag, rendered in the background (#7032).
    if let Some(shown) = crate::type_box_preview::display_doc(app, idx) {
        return shown;
    }
    // Puppet / Perspective Warp previews hide the layer they draw on a mesh.
    if let Some(shown) = crate::distort_ui::display_doc(app, idx) {
        return shown;
    }
    // Image › Adjustments dialog: a temporary adjustment layer clipped to the target.
    if let Some(shown) = crate::adjust_preview::display_doc(app, idx) {
        return shown;
    }
    // Gradient tool (live) drag, or a stop dragged in the Properties panel.
    // PLAN: assumed `gradient_ui::display_doc(app, idx, live: LiveProposal<'_>)` (tools-w44); the tree still has the two-argument form
    if let Some(shown) = crate::gradient_ui::display_doc(app, idx, live) {
        return shown;
    }
    // Move tool drag: the moving layers at the pointer.
    if let Some(shown) = crate::move_ui::display_doc(app, idx) {
        return shown;
    }
    // Patch Tool drag: the selection healed from where the pointer is.
    if let Some(shown) = crate::patch_preview::display_doc(app, idx) {
        return shown;
    }
    // Content-Aware Move drag (the copy at the pointer) or box (the result, once computed in the
    // background). It comes before the reorder preview, which is built from the session document
    // and would drop it.
    if let Some(shown) = crate::cam_preview::display_doc(app, idx) {
        return shown;
    }
    // Live Layers-panel reorder previews the actual composite before mouse release.
    if let Some(shown) = crate::layers_panel_ui::display_reorder(app, idx) {
        return shown;
    }
    // A blend mode hovered in the Layers panel.
    if let Some(shown) = crate::blend_preview::display_doc(app, idx) {
        return shown;
    }
    // An adjustment layer's View previous state, held in the Properties panel.
    if let Some(shown) = crate::adjustment_bottom_row::display_doc(app, idx) {
        return shown;
    }
    crate::transform_tool::follow_edits(app);
    crate::transform_tool::sharpen_type(app);
    let st = &app.session.documents()[idx];
    if let Some(l) = live_stroke(app, idx) {
        return (l.doc().clone(), l.display_key());
    }
    if let (Some(t), Some(pv)) = (&app.ui.transform, &app.transform_preview)
        && app.session.active_index() == Some(idx)
        && pv.ready()
        && pv.doc.id == st.doc.id
        && st.doc.layer(photocraft_doc::LayerId(t.layer)).is_some()
    {
        // The live mask frame first: it brings the preview's document up to an edit made while the box is open, which
        // the fallback (the document under the grey values) must show too while a frame is on its way or can't be built.
        let live = crate::transform_tool::live_mask_doc(app);
        if let Some(shown) = live.or_else(|| app.transform_preview.as_ref().map(|pv| (pv.doc.clone(), pv.key()))) {
            return shown;
        }
    }
    // Layer Style dialog: show its effects live (Cancel just drops the preview). Before the steps below, which build
    // from the committed document and would hide it.
    if let Some(shown) = crate::layer_style::display_doc(app, idx) {
        return shown;
    }
    let st = &app.session.documents()[idx];
    let (revision, opening) = (st.revision, st.opening);
    let snapshot = st.doc.clone();
    // A slow drag shows what it drew last until the pointer rests (#6978).
    if let Some((layer, params)) = crate::adjust_preview::live_shown(app, &snapshot, revision)
        && let Some(l) = snapshot.layer(layer)
        && let LayerContent::Adjustment(a) = &l.content
    {
        let key = crate::adjust_preview::live_key(app, &snapshot, revision, layer, &params);
        let shown = memo_display(app, &snapshot, key, || {
            let kind = photocraft_engine::commands::adjustment_kind(a);
            let preview = photocraft_engine::adjust_params::layer_from_params(kind, &params, a, snapshot.mode, (opening, layer)).unwrap_or_else(|_| a.clone());
            let mut doc = (*snapshot).clone();
            if let Some(lm) = doc.layer_mut(layer) {
                lm.content = LayerContent::Adjustment(preview);
            }
            Some(doc)
        });
        if let Some(doc) = shown {
            return (doc, key);
        }
    }
    committed_display(app, snapshot)
}

/// The committed document `snapshot` as the canvas draws it: a Duotone one through its inks.
fn committed_display(app: &mut PhotocraftApp, snapshot: std::sync::Arc<Document>) -> (std::sync::Arc<Document>, u64) {
    if let Some(shown) = memo_display(app, &snapshot, 1 << 41, || photocraft_engine::mode_cmds::display_document(&snapshot)) {
        return (shown, 1 << 41);
    }
    (snapshot, 0)
}

/// `display_doc`'s live-adjust and Duotone documents, built once per document snapshot and key
/// rather than on each of its 3–4 calls a frame (#4527): each build clones the whole document.
fn memo_display(
    app: &mut PhotocraftApp,
    snapshot: &std::sync::Arc<Document>,
    key: u64,
    build: impl FnOnce() -> Option<Document>,
) -> Option<std::sync::Arc<Document>> {
    let id = snapshot.id;
    if let Some((doc, k, shown)) = app.display_memo.get(&id)
        && *k == key
        && doc.ptr_eq(&std::sync::Arc::downgrade(snapshot))
    {
        return Some(shown.clone());
    }
    let Some(shown) = build().map(std::sync::Arc::new) else {
        app.display_memo.remove(&id);
        return None;
    };
    // Entries of closed documents go when another is stored.
    app.display_memo.retain(|_, (doc, _, _)| doc.strong_count() > 0);
    app.display_memo.insert(id, (std::sync::Arc::downgrade(snapshot), key, shown.clone()));
    Some(shown)
}

/// Lattice size of the canvas display LUT (colour management, Proof Colors, Gamut Warning).
const DISPLAY_LUT: usize = 33;

/// Keep the GPU display LUT under `key` (the document's texture or a preview of it) in step with
/// `doc`'s colour management: document → monitor profile and View › Proof Colors / Gamut
/// Warning (the 32-bit preview is applied by the canvas shader, see [`hdr_preview`]). Returns the canvas `display` mode (0 none — the identity, e.g. sRGB on
/// an sRGB monitor —, 1 LUT, 2 LUT + gamut warning, 3 matrix/shaper, 4 as 2 mixed in linear light,
/// see [`gamut_mode`]).
pub(super) fn sync_display_lut(app: &mut PhotocraftApp, doc: &photocraft_doc::Document, key: u64, display: Option<u32>) -> u8 {
    let Some(gpu) = app.gpu.clone() else { return 0 };
    let output = display.unwrap_or(0);
    // Rebuild only when anything feeding the LUT changes.
    let sig = app.session.color().display_signature_for(doc, display);
    if let Some((s, mode)) = gpu.display_lut_signature(key, output)
        && s == sig
    {
        return gamut_mode(app, doc, display, mode);
    }
    // Keep the curve/matrix/curve stages separate: interpolating a finished display
    // transform on a 33³ lattice crushes shadows when the monitor curve is steep near zero.
    if let Ok(Some(shaper)) = app.session.color().gpu_canvas_matrix_shaper_for(doc, display) {
        gpu.set_display_matrix_shaper(key, output, &shaper);
        gpu.cache_display_lut_signature(key, output, sig, 3);
        return 3;
    }
    let gamut = app.session.color().proof(doc.id).gamut_warning;
    let mode = match app.session.color().gpu_canvas_lut_for(doc, DISPLAY_LUT, display) {
        Ok(Some(bytes)) => {
            gpu.set_display_lut(key, output, DISPLAY_LUT as u32, Some(&bytes));
            if gamut { 2 } else { 1 }
        }
        Ok(None) => {
            gpu.set_display_lut(key, output, DISPLAY_LUT as u32, None);
            0
        }
        Err(e) => {
            let template = "Color management: {error}";
            app.ui.status = crate::i18n::fmt(tl!(template), &[("error", &e.to_string())]);
            gpu.set_display_lut(key, output, DISPLAY_LUT as u32, None);
            0
        }
    };
    gpu.cache_display_lut_signature(key, output, sig, mode);
    gamut_mode(app, doc, display, mode)
}

/// The gamut warning below 100 % opacity mixes with the picture in linear light (`display` mode 4) in an 8-bit RGB
/// document on an sRGB monitor, the case measured in the reference application (#26000); other documents and monitors
/// keep the mix of the encoded values (mode 2). Asked on every call: the LUT's signature leaves out the bit depth.
fn gamut_mode(app: &PhotocraftApp, doc: &photocraft_doc::Document, display: Option<u32>, mode: u8) -> u8 {
    if mode == 2 && warns_in_linear_light(app, doc, display) { 4 } else { mode }
}

/// Whether [`gamut_mode`]'s rule mixes the gamut warning over `doc` on `display` in linear light.
fn warns_in_linear_light(app: &PhotocraftApp, doc: &photocraft_doc::Document, display: Option<u32>) -> bool {
    doc.mode == photocraft_color::ColorMode::Rgb
        && doc.depth == photocraft_doc::SampleType::U8
        && app.session.color().canvas_display_for(doc, display).is_ok_and(|d| d.monitor_is_srgb)
}

/// View › 32-bit Preview Options for the GPU canvas shader: (exposure, gamma) when active.
pub(super) fn hdr_preview(app: &PhotocraftApp, doc: &photocraft_doc::Document) -> Option<[f32; 2]> {
    app.session.color().hdr_preview(doc).map(|h| [h.exposure, h.gamma])
}

/// The 32-bit preview (exposure, gamma) as the factor for linear light and the exponent after it, as the canvas shader
/// takes them: the exponent is Gamma itself, so a larger Gamma darkens (#27360).
fn hdr_factors([exposure, gamma]: [f32; 2]) -> [f32; 2] {
    [exposure.exp2(), gamma]
}

/// What the GPU canvas's shader does to a document's texels beyond their plain conversion to the monitor: the 32-bit
/// preview, Proof Colors and Gamut Warning. A picture read on the CPU beside the GPU canvas (the opened image in a
/// comparison) goes through it, stored first as the canvas texture stores them, so both show the same view of their
/// pixels.
pub(super) struct ShaderLook {
    /// Changes with everything below.
    pub(super) key: u64,
    encode_srgb: bool,
    /// The canvas texture's format: what it rounds away is gone before the shader's steps below.
    format: wgpu::TextureFormat,
    /// The 32-bit preview's factor for linear light and the exponent after it ([`hdr_factors`]).
    hdr: Option<[f32; 2]>,
    table: LookTable,
    /// Where the colours are outside the proof gamut (red above one half), and the warning's colour and opacity.
    warning: Option<(craft::cms::Lut3d, crate::gpu_canvas::CanvasStyle)>,
    /// The warning mixes in linear light, as over the current document ([`gamut_mode`]).
    linear_warning: bool,
}

/// How the texture values become monitor values.
enum LookTable {
    None,
    Transform(std::sync::Arc<craft::cms::Transform>),
    Lut(craft::cms::Lut3d),
}

impl ShaderLook {
    /// The look of `doc` on `display` beside the document `current`, with that one's 32-bit preview `hdr`
    /// ([`hdr_preview`]), its mix of the gamut warning and its canvas texture `format`, kept from pass to pass; `None`
    /// while the canvas shows its plain conversion.
    pub(super) fn of(
        app: &PhotocraftApp,
        doc: &Document,
        current: &Document,
        display: Option<u32>,
        hdr: Option<[f32; 2]>,
        format: wgpu::TextureFormat,
    ) -> Option<std::sync::Arc<ShaderLook>> {
        let color = app.session.color();
        let warns = color.proof_ref(doc.id).is_some_and(|proof| proof.gamut_warning);
        if !warns && !color.proof_ref(doc.id).is_some_and(|proof| proof.enabled) && hdr.is_none() {
            return None;
        }
        let style = crate::prefs_ui::canvas_style(app);
        let bits = (style.gamut_color.map(f32::to_bits), style.gamut_opacity.to_bits());
        // The signature leaves out the bit depth, which picks the warning's mix.
        let linear_warning = warns && warns_in_linear_light(app, current, display);
        let looks = (hdr.map(|hdr| hdr.map(f32::to_bits)), bits, linear_warning, format);
        let key = egui::Id::unique((doc.id.0, color.display_signature_for(doc, display), looks)).value();
        let slot = egui::Id::unique("pc-shader-look");
        if let Some(kept) = app.ctx().data(|data| data.get_temp::<std::sync::Arc<ShaderLook>>(slot)).filter(|kept| kept.key == key) {
            return Some(kept);
        }
        let encode_srgb = color.canvas_display_for(doc, display).is_ok_and(|shown| shown.encode_srgb);
        let hdr = hdr.map(hdr_factors);
        let (mut table, mut warning) = (LookTable::None, None);
        // The order `sync_display_lut` asks in.
        if let Ok(Some(_)) = color.gpu_canvas_matrix_shaper_for(doc, display) {
            table = color.display_transform_for(doc, display).map_or(LookTable::None, LookTable::Transform);
        } else if let Ok(Some(bytes)) = color.gpu_canvas_lut_for(doc, DISPLAY_LUT, display) {
            let texels = bytes.as_chunks::<4>().0;
            let at = |rgb: [f32; 3]| {
                let [r, g, b] = rgb.map(|v| (v * (DISPLAY_LUT - 1) as f32).round() as usize);
                texels.get(r + (g + b * DISPLAY_LUT) * DISPLAY_LUT).map_or([0.0; 4], |texel| texel.map(|v| f32::from(v) / 255.0))
            };
            if let Ok(lut) = craft::cms::Lut3d::from_fn(DISPLAY_LUT, |rgb| at(rgb).first_chunk().copied().unwrap_or_default()) {
                table = LookTable::Lut(lut);
            }
            if warns && let Ok(outside) = craft::cms::Lut3d::from_fn(DISPLAY_LUT, |rgb| [at(rgb)[3]; 3]) {
                warning = Some((outside, style));
            }
        }
        let look = std::sync::Arc::new(ShaderLook { key, encode_srgb, format, hdr, table, warning, linear_warning });
        app.ctx().data_mut(|data| data.insert_temp(slot, look.clone()));
        Some(look)
    }

    /// One straight-alpha composite pixel as the shader shows it, but for a [`LookTable::Transform`].
    fn pixel(&self, px: &mut [f32; 4]) {
        use photocraft_color::convert::{linear_to_srgb, srgb_to_linear};
        if self.encode_srgb {
            // Capped as the canvas caps a value before encoding it (`CanvasDisplay::texture_buffer`, `ENCODE_WGSL`).
            for v in &mut px[..3] {
                *v = linear_to_srgb(v.clamp(0.0, 65504.0));
            }
        }
        *px = crate::gpu_canvas::stored_pixel(self.format, *px);
        let mut c = [px[0], px[1], px[2]];
        if let Some([factor, exponent]) = self.hdr {
            c = c.map(|v| {
                let lin = srgb_to_linear(v.max(0.0)) * factor;
                // Black stays black at every Gamma (#27360).
                if lin > 0.0 { linear_to_srgb(lin.powf(exponent).min(1.0)) } else { 0.0 }
            });
        }
        c = c.map(|v| v.clamp(0.0, 1.0));
        let mut shown = if let LookTable::Lut(lut) = &self.table { lut.sample(c) } else { c };
        if let Some((outside, style)) = &self.warning
            && outside.sample(c)[0] > 0.5
        {
            for (v, warning) in shown.iter_mut().zip(style.gamut_color) {
                *v = if self.linear_warning {
                    let under = srgb_to_linear(*v);
                    linear_to_srgb(under + (srgb_to_linear(warning) - under) * style.gamut_opacity)
                } else {
                    *v + (warning - *v) * style.gamut_opacity
                };
            }
        }
        px[..3].copy_from_slice(&shown);
    }

    /// `buf` as the GPU canvas shows it.
    pub(super) fn image(&self, mut buf: photocraft_compose::Buffer) -> egui::ColorImage {
        let convert = |part: &mut [[f32; 4]]| {
            part.iter_mut().for_each(|px| self.pixel(px));
            if let LookTable::Transform(transform) = &self.table {
                // An RGB transform; were it refused, the pixels stay unconverted.
                let _ = transform.apply(part.as_flattened_mut(), 4);
            }
        };
        #[cfg(not(target_arch = "wasm32"))]
        {
            use rayon::prelude::*;
            buf.px.par_chunks_mut(16 * 1024).for_each(convert);
        }
        #[cfg(target_arch = "wasm32")]
        convert(&mut buf.px);
        buffer_to_image(&buf)
    }
}

#[cfg(test)]
mod tests {
    use super::BakedChecker;

    /// #27360: a picture shown beside the GPU canvas (the comparison view) gets the 32-bit preview the canvas shows:
    /// Gamma is the exponent, and black stays black.
    #[test]
    fn the_comparison_view_takes_gamma_as_the_exponent_and_keeps_black() {
        use photocraft_color::convert::{linear_to_srgb, srgb_to_linear};
        let look = |exposure: f32, gamma: f32| super::ShaderLook {
            key: 0,
            encode_srgb: false,
            format: eframe::wgpu::TextureFormat::Rgba16Float,
            hdr: Some(super::hdr_factors([exposure, gamma])),
            table: super::LookTable::None,
            warning: None,
            linear_warning: false,
        };
        let shown = |look: &super::ShaderLook, level: u8| {
            let v = f32::from(level) / 255.0;
            let mut px = [v, v, v, 1.0];
            look.pixel(&mut px);
            px[0] * 255.0
        };
        // The measured stripes at Exposure +1, Gamma 2 and at Exposure +2, Gamma 0.5.
        for (level, want) in [(36, 4.0), (73, 36.0), (146, 156.0)] {
            assert!((shown(&look(1.0, 2.0), level) - want).abs() <= 3.0, "+1/2 stripe {level}");
        }
        for (level, want) in [(36, 141.0), (73, 190.0)] {
            assert!((shown(&look(2.0, 0.5), level) - want).abs() <= 3.0, "+2/0.5 stripe {level}");
        }
        for gamma in [0.01, 0.1, 9.99] {
            assert_eq!(shown(&look(0.0, gamma), 0), 0.0, "black at Gamma {gamma}");
        }
        // The same formula as the display table, also for the smallest value the float texture holds.
        let v = 2f32.powi(-24);
        let mut px = [v, v, v, 1.0];
        look(0.0, 0.1).pixel(&mut px);
        assert!((px[0] - linear_to_srgb(srgb_to_linear(v).powf(0.1))).abs() < 1e-4, "{}", px[0]);
    }

    /// #27360: the opened image is stored as the canvas texture stores it before the 32-bit preview, so a tiny value the
    /// texture rounds to zero is black on both sides of the comparison's line, also at a Gamma that lifts shadows.
    #[test]
    fn the_comparison_view_rounds_tiny_values_as_the_canvas_texture_does() {
        use eframe::wgpu::TextureFormat::{Rgba8Unorm, Rgba16Float};
        use photocraft_color::convert::{linear_to_srgb, srgb_to_linear};
        for (format, v, rounds_to_zero) in [(Rgba16Float, linear_to_srgb(1e-14), true), (Rgba8Unorm, 0.001, true), (Rgba16Float, 0.001, false)] {
            let buf = photocraft_compose::Buffer::filled(photocraft_geom::Rect::from_xywh(0, 0, 1, 1), [v, v, v, 1.0]);
            let texel = crate::gpu_canvas::display_texels(format, None, &buf);
            // The colour channels come before the alpha.
            assert_eq!(texel[..texel.len() / 4 * 3].iter().all(|byte| *byte == 0), rounds_to_zero, "{format:?} {v}");
            let look = super::ShaderLook {
                key: 0,
                encode_srgb: false,
                format,
                hdr: Some(super::hdr_factors([0.0, 0.1])),
                table: super::LookTable::None,
                warning: None,
                linear_warning: false,
            };
            let shown = f32::from(look.image(buf).pixels[0].r());
            let canvas = if rounds_to_zero { 0.0 } else { linear_to_srgb(srgb_to_linear(v).powf(0.1)) * 255.0 };
            assert!((shown - canvas).abs() <= 1.0, "{format:?} {v}: {shown} beside {canvas}");
        }
    }

    /// The baked cells never drift from the screen's checkerboard: only quarter turns and whole scales have them.
    #[test]
    fn slightly_turned_or_scaled_views_bake_no_cells() {
        let baked = |zoom: f64, rotation: f64| {
            let view = craft::behavior::CanvasView::new(egui::Rect::ZERO, Default::default(), zoom).rotation(rotation).flip_x(true);
            BakedChecker::of(&view, 1.0, 8.0, [[255; 3], [204; 3]]).is_some()
        };
        assert!(baked(1.0, 0.0) && baked(2.0, 90.0) && baked(4.0, 180.0));
        assert!(!baked(1.0, 0.05), "a free rotation");
        assert!(!baked(1.0005, 0.0), "cells of 8.004 device pixels");
    }
}
