//! Image › Adjustments › Replace Color's Selection / Image thumbnail (#6281), as in Photoshop:
//! Selection shows the pixels the dialog's settings change (white = fully, grey = partly, black =
//! not at all), Image shows the picture to sample from. Clicking the thumbnail samples like a click
//! on the canvas (Shift adds, Alt subtracts), also while it shows an error. The mask comes from the
//! command's own matcher (`ReplaceColorMatch`) on a reduced copy of the document, so it shows what OK
//! would change.
//!
//! The row ([`row`]) only draws: [`feed`] runs each pass with the app, builds the pictures for the
//! open dialog's values, and answers a click the row left for it.

use std::hash::{Hash, Hasher};
use std::sync::Arc;

use craft::keymap::Mods;
use craft::ui::choice::{Radio, RadioGroup};
use craft::ui::contract::{Bind, Props as _, Show as _, ShowContainer as _};
use craft::ui::dialog::{DialogId, StackDialog as _};
use craft::ui::display::Text;
use craft::ui::layout_components::{Row, Stack};
use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog, Param, PreviewPane, PreviewState, PreviewView};
use craft::ui::primitives::TextureCache;
use craft::ui::runtime::env::Label;
use craft::ui::runtime::pointer;
use egui::Color32;
use egui::load::SizedTexture;
use photocraft_doc::{DocId, Document};
use photocraft_engine::adjust_cmds::ReplaceColorMatch;
use photocraft_engine::color_cmds::ColorExt as _;
use serde_json::Value;

use crate::PhotocraftApp;
use crate::filter_dialog::{REPLACE_COLOR, SAMPLE_TOOL};

/// Longest side of the reduced document the mask is judged on, in pixels.
const PREVIEW: u32 = 400;
/// Which of the two views the dialog shows: `selection` or `image` (the row's own key, never a
/// command param).
pub(crate) const VIEW: &str = "replaceColorView";

/// The pictures for the open dialog: the reduced document (per document revision) and what each
/// view shows of it.
#[derive(Clone)]
struct Pictures {
    doc: DocId,
    revision: u64,
    /// One proxy pixel stands for `k` document pixels.
    k: u32,
    /// The document's size, in its pixels.
    size: [u32; 2],
    proxy: Arc<Document>,
    image: Result<Arc<egui::ColorImage>, String>,
    /// What the mask was drawn for, and the mask (`None` until the first draw).
    mask_key: u64,
    mask: Option<Result<Arc<egui::ColorImage>, String>>,
}

/// A press on the thumbnail the row leaves for [`feed`]: a document point and the modifiers.
#[derive(Clone, Copy, Default)]
struct Click {
    at: [f64; 2],
    mods: Mods,
}

fn pictures_id() -> egui::Id {
    egui::Id::unique("replace-color-thumbnail")
}

fn click_id() -> egui::Id {
    egui::Id::unique("replace-color-thumbnail-click")
}

/// The pixels Replace Color edits, on the proxy: those of the surface `params` target (a layer
/// mask, filter mask, alpha channel or Quick Mask), else the active layer's own, or the composite
/// when the active layer has no pixels of its own.
fn target_pixels(app: &PhotocraftApp, proxy: &Document, params: &Value) -> Result<Vec<[f32; 4]>, String> {
    let area = proxy.bounds();
    let read = |surf: &photocraft_raster::Surface| {
        let mut px = vec![[0.0f32; 4]; area.width() as usize * area.height() as usize];
        surf.read_rgba_into(area, &mut px);
        px
    };
    let active = app.session.active().and_then(|d| d.active_layer);
    if photocraft_engine::channel_cmds::gray_target(params).is_some() {
        let surf = photocraft_engine::channel_cmds::read_target_surface(proxy, active, params).map_err(|e| e.to_string())?;
        return Ok(read(surf));
    }
    match active.and_then(|id| proxy.layer(id)).and_then(|l| l.surface()) {
        Some(surf) => Ok(read(surf)),
        None => Ok(photocraft_compose::render(proxy, area).into_px()),
    }
}

/// The reduced document the thumbnail is judged on, and how many document pixels each of its
/// pixels stands for.
fn proxy_of(doc: &Document) -> (u32, Arc<Document>) {
    let k = doc.size.width.max(doc.size.height).max(1).div_ceil(PREVIEW).max(1);
    (k, Arc::new(crate::proxy::proxy_document(doc, k)))
}

/// The Selection view: how much (0..1) OK would change each proxy pixel, from the command's own
/// matcher times the document's selection (which the command blends its edit through, so it is
/// applied here and not in the matcher), or why it can't say.
fn selection_mask(app: &PhotocraftApp, proxy: &Document, k: u32, params: &Value) -> Result<Vec<f32>, String> {
    let m = ReplaceColorMatch::new(&app.session, params).map_err(|e| e.to_string())?;
    let px = target_pixels(app, proxy, params)?;
    let w = proxy.size.width as usize;
    let mut mask: Vec<f32> = m.coverage(&px, w, k as f32, [0.0, 0.0]).into_iter().map(|v| v.clamp(0.0, 1.0)).collect();
    if let Some(selection) = &proxy.selection {
        let mut row = vec![1.0f32; w];
        for (y, cover) in mask.chunks_mut(w.max(1)).enumerate() {
            selection.sample_row_strided(i32::try_from(y).unwrap_or(i32::MAX), 0, 1, 0, &mut row);
            for (v, s) in cover.iter_mut().zip(&row) {
                *v *= s.clamp(0.0, 1.0);
            }
        }
    }
    Ok(mask)
}

/// The Image view: the proxy as the canvas shows it.
fn image_of(app: &PhotocraftApp, proxy: &Document) -> Result<Arc<egui::ColorImage>, String> {
    let buf = photocraft_compose::thumbnail_buffer(proxy, proxy.size.width.max(proxy.size.height));
    let thumb = app.session.color().canvas_display(proxy).map_err(|e| e.to_string())?.to_rgba8(&buf);
    let (w, h) = (proxy.size.width as usize, proxy.size.height as usize);
    if [thumb.width as usize, thumb.height as usize] != [w, h] || thumb.pixels.len() != w * h * 4 {
        return Err(format!("the image thumbnail is {}×{}, expected {w}×{h}", thumb.width, thumb.height));
    }
    Ok(Arc::new(egui::ColorImage::from_rgba_unmultiplied([w, h], &thumb.pixels)))
}

fn key_of(app: &PhotocraftApp, params: &Value) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    params.to_string().hash(&mut h);
    app.session.tools.foreground.map(f32::to_bits).hash(&mut h);
    app.session.active().and_then(|d| d.active_layer).hash(&mut h);
    h.finish().max(1)
}

/// The open Replace Color dialog and its values.
fn open_dialog(app: &PhotocraftApp) -> Option<(DialogId, DialogFields)> {
    app.framework.dialogs.stack().ids().find_map(|id| {
        let d = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).filter(|d| d.key() == Some(REPLACE_COLOR))?;
        Some((id, d.fields().clone()))
    })
}

/// The pictures for `fields`, made current: the proxy for the document's revision, the mask for
/// the values. `None` without a document.
fn refresh(app: &PhotocraftApp, ctx: &egui::Context, fields: &DialogFields) -> Option<Pictures> {
    let st = app.session.active()?;
    let (doc, revision) = (st.doc.id, st.revision);
    let mut p = ctx.data(|d| d.get_temp::<Pictures>(pictures_id())).filter(|p| p.doc == doc && p.revision == revision).unwrap_or_else(|| {
        let (k, proxy) = proxy_of(&st.doc);
        let image = image_of(app, &proxy);
        Pictures { doc, revision, k, size: [st.doc.size.width, st.doc.size.height], proxy, image, mask_key: 0, mask: None }
    });
    // The params as OK runs them: the app adds the Layers panel's mask target, the engine the Channels
    // panel's (an alpha channel or Quick Mask).
    let params = app.with_mask_target(REPLACE_COLOR, crate::filter_dialog::command_params(REPLACE_COLOR, fields));
    let params = photocraft_engine::channel_cmds::inject_target(&app.session, REPLACE_COLOR, params);
    let key = key_of(app, &params);
    if p.mask.is_none() || p.mask_key != key {
        let size = [p.proxy.size.width as usize, p.proxy.size.height as usize];
        let mask = selection_mask(app, &p.proxy, p.k, &params).map(|m| {
            let px = m.into_iter().map(|v| Color32::from_gray((v * 255.0 + 0.5) as u8)).collect();
            Arc::new(egui::ColorImage::new(size, px))
        });
        if let Err(e) = &mask {
            log::warn!("Replace Color preview: {e}");
        }
        p.mask = Some(mask);
        p.mask_key = key;
    }
    ctx.data_mut(|d| d.insert_temp(pictures_id(), p.clone()));
    Some(p)
}

/// The dialogs' turn each pass: answers a click the thumbnail left, then keeps the open Replace
/// Color dialog's pictures current. Rebuilds nothing while the values and the document are unchanged.
pub(crate) fn feed(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let pending = ctx.data_mut(|d| d.remove_temp::<Click>(click_id()));
    let Some((id, _)) = open_dialog(app) else {
        ctx.data_mut(|d| d.remove::<Pictures>(pictures_id()));
        return;
    };
    if let Some(c) = pending
        && click(app, id, c.at, c.mods)
    {
        ctx.request_repaint();
    }
    if let Some((_, fields)) = open_dialog(app) {
        refresh(app, ctx, &fields);
    }
}

/// A click on the thumbnail at document point `at`. The Add / Subtract eyedropper it uses is the
/// armed one; with none armed a plain click samples, as the Eyedropper does. A click with nothing
/// to sample (off the image, or over transparency) changes nothing, the armed tool included.
/// Returns whether the dialog's values changed.
pub(crate) fn click(app: &mut PhotocraftApp, id: DialogId, at: [f64; 2], mods: Mods) -> bool {
    if crate::canvas::composite_color(app, at[0], at[1]).is_none() {
        return false;
    }
    let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id).filter(|d| d.key() == Some(REPLACE_COLOR)) else { return false };
    if dialog.fields().text(SAMPLE_TOOL).is_none_or(str::is_empty) {
        dialog.set_field(SAMPLE_TOOL, "sample".into());
    }
    crate::filter_dialog::replace_color_sample(app, id, at, mods)
}

/// The texture of `image`, kept by the texture cache under `key`: the view, the document and its
/// revision, and what the mask was drawn for (0 for the image). The cache keeps the first picture
/// made for a key, so the key must name everything the picture depends on.
fn texture(ctx: &egui::Context, image: &Arc<egui::ColorImage>, key: (&'static str, DocId, u64, u64)) -> SizedTexture {
    let [w, h] = image.size;
    let id = TextureCache::texture(ctx, key, || (**image).clone());
    SizedTexture::new(id, egui::vec2(w as f32, h as f32))
}

/// A transparent picture of the proxy's size, for a view that can't be drawn: the pane reports
/// clicks only while it shows a picture, and the thumbnail samples with an error on it too.
fn blank(ctx: &egui::Context, proxy: &Document) -> SizedTexture {
    let id = TextureCache::texture(ctx, "replace-color-thumbnail-blank", || egui::ColorImage::new([1, 1], vec![Color32::TRANSPARENT]));
    SizedTexture::new(id, egui::vec2(proxy.size.width as f32, proxy.size.height as f32))
}

/// The thumbnail and its Selection / Image choice: the row drawn where Replace Color's Hue,
/// Saturation and Lightness begin.
pub(crate) fn row() -> Param {
    Param::custom(VIEW, Label::from(tl!("Thumbnail")), |ui, fields, _cx| {
        let image = fields.text(VIEW) == Some("image");
        let pictures = ui.ctx().data(|d| d.get_temp::<Pictures>(pictures_id()));
        let mut error = None;
        let state = match &pictures {
            None => PreviewState::Pending(None),
            Some(p) => {
                let (picture, key) =
                    if image { (Some(&p.image), ("image", p.doc, p.revision, 0)) } else { (p.mask.as_ref(), ("mask", p.doc, p.revision, p.mask_key)) };
                match picture {
                    None => PreviewState::Pending(None),
                    Some(Ok(img)) => PreviewState::Ready(texture(ui.ctx(), img, key)),
                    Some(Err(e)) => {
                        error = Some(e.clone());
                        PreviewState::Ready(blank(ui.ctx(), &p.proxy))
                    }
                }
            }
        };
        Stack::new()
            .show(ui, |ui, _| {
                let pane = PreviewPane::state(Label::from(tl!("Thumbnail")), state.clone(), &PreviewView::fixed())
                    .aspect(1.0)
                    .click_centres(false)
                    .opaque(error.is_some())
                    .show(ui);
                if let Some(message) = &error {
                    let well = pane.response.rect.shrink(ui.spacing().item_spacing.x);
                    Text::new(Label::from(message.clone())).show(&mut ui.new_child(egui::UiBuilder::new().max_rect(well)));
                }
                if let (Some(at), Some(p)) = (pane.clicked, &pictures) {
                    // The picture is the proxy, reduced `k` times: the sample is the centre of its pixel in document pixels.
                    let k = f64::from(p.k);
                    let doc = |v: f32, side: u32| (f64::from(v.floor().max(0.0)) * k + (k / 2.0).floor()).min(f64::from(side.max(1) - 1));
                    let click = Click { at: [doc(at.x, p.size[0]), doc(at.y, p.size[1])], mods: pointer::mods(ui.ctx()) };
                    ui.ctx().data_mut(|d| d.insert_temp(click_id(), click));
                    ui.ctx().request_repaint();
                }
                let group = RadioGroup::new(Label::from(tl!("Show")), Bind::given(image)).show(ui, |ui, _| {
                    Row::new().show(ui, |ui, _| {
                        Radio::new(false).label(Label::from(tl!("Selection"))).show(ui);
                        Radio::new(true).label(Label::from(tl!("Image"))).show(ui);
                    });
                });
                if let Some(&show_image) = group.output.value() {
                    fields.set(VIEW, if show_image { "image" } else { "selection" });
                }
            })
            .output
    })
    .opens_with("selection")
}

#[cfg(test)]
mod tests;
