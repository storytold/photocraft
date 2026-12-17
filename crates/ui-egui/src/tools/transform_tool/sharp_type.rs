//! Editable type scaled up in the Free Transform box (#5901): the preview's texels are read once,
//! when the box opens, at the document's resolution, so a box scaled up stretches them and the
//! letters look blocky until the commit sets the type again at its new size. Once the gesture that
//! scaled the box ends, the type is set again at the box's scale and its texels replace the
//! stretched ones, as the commit will show it.

use craft::imaging::ui::transform_preview::{PreviewPixels, PreviewTextures};
use photocraft_doc::{Document, Layer, LayerContent, LayerId};

use super::PhotocraftApp;
use crate::state::FreeTransform;

/// The most texels a sharpened texture holds (4096 × 4096): enough for the scales a box reaches on
/// screen, without a texture far larger than the canvas shows.
const MAX_TEXELS: f64 = 4096.0 * 4096.0;

/// Sets the moving type again at the open box's scale when the box is larger than its texels
/// (see the module docs). Only a lone editable type layer with nothing composited onto its texels
/// that would not scale with it: no mask, style, clipping group, adjustment over it or warp.
pub fn sharpen_type(app: &mut PhotocraftApp) {
    let max_side = app.ctx().input(|i| i.max_texture_side).max(app.gpu.as_ref().map_or(1, |g| g.max_texture_side()));
    let (Some(t), Some(pv), Some(st)) = (&app.ui.transform, app.transform_preview.as_mut(), app.session.active()) else { return };
    if st.doc.id != pv.doc.id
        || !pv.ready()
        || pv.styled.is_some()
        || pv.clip.as_ref().is_some_and(super::clip::ClipPreview::grouped)
        || pv.several.is_some()
        || pv.other_texels.is_some()
        || pv.content_aware.is_some()
        || pv.texture_frame.is_some()
        || pv.committing.is_some()
        || !plain_box(t)
    {
        return;
    }
    let id = LayerId(t.layer);
    // The moving content is the session's; everything else is the document as it is now.
    let (Some(live), Some(moving)) = (st.doc.layer(id), pv.doc.layer(id)) else { return };
    if !sharpens(&st.doc, live) || !sharpens(&st.doc, moving) {
        return;
    }
    let frame = t.session.rect();
    let area = pv
        .texture_rect
        .unwrap_or_else(|| photocraft_geom::Rect::new(frame.x0.floor() as i32, frame.y0.floor() as i32, frame.x1.ceil() as i32, frame.y1.ceil() as i32));
    if area.is_empty() {
        return;
    }
    let [tw, th] = pv.textures.size();
    let density = (tw as f64 / f64::from(area.width())).min(th as f64 / f64::from(area.height()));
    let Some(scale) = box_scale(t) else { return };
    // A box a little larger than the texels still looks sharp; past that, the next whole scale,
    // so the scaled area stays on whole pixels and the texels keep covering exactly `area`.
    if scale <= density * 1.1 {
        return;
    }
    let long = f64::from(area.width().max(area.height()));
    let cap = (max_side as f64 / long).min((MAX_TEXELS / (f64::from(area.width()) * f64::from(area.height()))).sqrt()).floor();
    let k = scale.ceil().min(cap);
    if k < 2.0 || k <= density {
        return;
    }
    let mut scaled = (*st.doc).clone();
    let Some(l) = scaled.layer_mut(id) else { return };
    l.content = moving.content.clone();
    let LayerContent::Text(text) = &mut l.content else { return };
    text.transform = photocraft_geom::Affine::scale(k).mul(&text.transform);
    photocraft_engine::type_cmds::refresh(&st.doc, text);
    // Hidden now, the layer or its groups may be shown again: the visibility hides the preview.
    super::clip::show_with_ancestors(&mut scaled, id);
    let ki = k as i32;
    let at = photocraft_geom::Rect::new(area.x0 * ki, area.y0 * ki, area.x1 * ki, area.y1 * ki);
    let how = super::preview::Texels { view: super::preview::view_of(st), ..super::preview::Texels::flat(super::preview::Flat::box_phase(false, false)) };
    let ((image, uv), _) = super::preview::moving_preview_image(&scaled, id, None, at, max_side, how);
    pv.textures = PreviewTextures::new(&mut app.texture_serials, format!("transform-{}", pv.session), PreviewPixels::new(image, uv));
}

/// A box over one layer's content as a whole, in the box phase, with no gesture running.
fn plain_box(t: &FreeTransform) -> bool {
    t.layers.is_empty()
        && !t.selection
        && t.target.is_none()
        && t.path.is_none()
        && t.placed.is_none()
        && t.content_aware.is_none()
        && t.session.warp().is_none()
        && !t.session.dragging()
        && !crate::frame_tool::frame_transform(t)
}

/// Editable type the commit sets again at its new size, set in its own fonts, with nothing over
/// or under its texels at the document's scale.
fn sharpens(doc: &Document, l: &Layer) -> bool {
    let LayerContent::Text(text) = &l.content else { return false };
    text.warp.is_none()
        && photocraft_engine::type_extra_cmds::missing_fonts_in_layer(text).is_empty()
        && l.mask.is_none()
        && l.vector_mask.is_none()
        && !l.clipped
        && !photocraft_compose::effects::has_effects(l)
        && plain_ancestors(&doc.layers, l.id)
        && !super::preview::adjusts(doc, l.id)
}

/// Whether every group holding `id` passes its pixels on as they are scaled: no mask, style or
/// artboard, which would stay at the document's scale.
fn plain_ancestors(layers: &[Layer], id: LayerId) -> bool {
    for l in layers {
        if l.id == id {
            return true;
        }
        if let LayerContent::Group(g) = &l.content
            && super::preview::contains(l, id)
        {
            return l.mask.is_none()
                && l.vector_mask.is_none()
                && !photocraft_compose::effects::has_effects(l)
                && g.artboard.is_none()
                && plain_ancestors(&g.children, id);
        }
    }
    false
}

/// How much the box enlarges the source frame along its longer-scaled side, from the box as the
/// last gesture left it. `None` for an empty frame.
fn box_scale(t: &FreeTransform) -> Option<f64> {
    let frame = t.session.rect();
    let [p0, p1, _, p3] = t.session.applied_state().quad;
    let (w, h) = (frame.width(), frame.height());
    if !(w > 0.0 && h > 0.0) {
        return None;
    }
    let sx = (p1 - p0).hypot() / w;
    let sy = (p3 - p0).hypot() / h;
    Some(sx.max(sy)).filter(|s| s.is_finite())
}
