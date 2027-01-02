//! The picture the filter dialogs' preview pane shows (#3769).
//!
//! Photoshop shows a preview of the filtered result *inside* its filter dialogs. The pane, its zoom, pan and
//! press-and-hold compare belong to the framework's `ParamDialog`; this module gives each open dialog the
//! picture: the canvas's filtered proxy (`filter_dialog::preview_document`) while its Preview box is on, else the
//! unfiltered proxy ([`feed`]). The Preview checkbox also keeps toggling the on-canvas live result
//! (`canvas::ensure_filter_preview`). While such a dialog is on top, the image under it is the preview's locator:
//! the pointer is a small square there, and a press centres the pane on that document point ([`centre_on`], #9648).
//! In Lighting Effects a click on the pane places the light instead ([`take_light_click`], #15373).

use craft::ui::dialog::{DialogId, StackDialog as _};
use craft::ui::patterns::form_dialogs::{DialogFields, FieldValue, HostedParamDialog, PreviewState};
use egui::load::SizedTexture;
use egui::{Pos2, pos2};
use photocraft_doc::Document;
use serde_json::Value;

use crate::PhotocraftApp;
use crate::filter_dialog::FilterPreviewKey;

/// What a dialog's preview shows: the command it edits, that command's params as the dialog holds them now,
/// and the command the canvas previews for it (an edited smart filter previews as `layer.smartFilter.setParams`,
/// #6324).
struct Subject {
    command: String,
    params: Value,
    previewed: String,
}

/// What `dialog` previews, or `None` when it has no preview picture: a filter dialog, or the Blending Options
/// dialog of a smart filter.
fn subject(app: &PhotocraftApp, dialog: &HostedParamDialog) -> Option<Subject> {
    let key = dialog.key()?;
    // The smart filter an open edits: the open's captured value, not a dialog field.
    let captured = crate::dialogs::params::captured(app, key);
    if crate::smart_filter_dialog::owns(key) {
        let (command, params) = crate::smart_filter_dialog::blend_command(app, &captured, dialog.fields()).ok()?;
        return Some(Subject { previewed: command.clone(), command, params });
    }
    if !shows(key) {
        return None;
    }
    let params = app.with_mask_target(key, crate::filter_dialog::command_params(key, dialog.fields()));
    Some(Subject { command: key.to_owned(), params, previewed: crate::smart_ui::preview_command(key, key, &captured).to_owned() })
}

/// The filtered proxy the canvas already computed for `id`, when there is one. Matching the dialog keeps a
/// stacked dialog from showing another's preview; the Preview checkbox decides whether the filtered result
/// (rather than the original) is shown.
fn filtered_preview(
    app: &PhotocraftApp,
    id: DialogId,
    doc: photocraft_doc::DocId,
    previewed: &str,
    previewing: bool,
) -> Option<(FilterPreviewKey, std::sync::Arc<Document>, bool)> {
    let preview = app.filter_preview.as_ref()?;
    let key = &preview.key;
    (previewing && key.dialog == id && key.doc == doc && key.command == previewed)
        .then(|| preview.result.clone().map(|result| (key.clone(), result, preview.fast)))
        .flatten()
}

/// The proxy factor of the picture the dialog shows: the filtered key's when it exists, else the request's.
/// The fallback must be the factor the canvas will ask for, not the document's own: since #6326 the canvas caps it
/// with the view's zoom, and a pane that sized its textures from the uncapped factor built a proxy the canvas never
/// asked for, then rebuilt it the moment the first result arrived, shifting the pane's mapping for a frame.
fn picture_factor(app: &PhotocraftApp, id: DialogId, dialog: &HostedParamDialog, doc: &Document, subject: &Subject) -> u32 {
    filtered_preview(app, id, doc.id, &subject.previewed, dialog.is_previewing()).map(|(key, _, _)| key.k).unwrap_or_else(|| {
        if subject.command == subject.previewed {
            crate::canvas::filter_preview::direct_filter_preview_factor(app, doc, &subject.command, &subject.params)
        } else {
            crate::canvas::filter_preview_factor(app, doc, &subject.command, &subject.params)
        }
    })
}

/// Gives every open dialog that has a preview pane its picture: [`HostedParamDialog::set_preview`] each pass.
///
/// A second pass in one frame hands the same picture: the first pass takes the one-shot pane composite, but the
/// texture cache keeps the texture it uploaded and uploads nothing for a picture whose key did not change.
pub(crate) fn feed(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let composite = app.filter_preview.as_mut().and_then(|p| p.pane_composite.take());
    let ids: Vec<DialogId> = app.framework.dialogs.stack().ids().collect();
    for id in ids {
        let Some(picture) = picture(app, ctx, id, composite.as_ref()) else { continue };
        if let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id) {
            dialog.set_preview(picture.map(PreviewState::Ready));
        }
    }
}

/// The picture of dialog `id`: `None` when the dialog has no preview pane, `Some(None)` when it has one and there
/// is nothing to show.
fn picture(app: &PhotocraftApp, ctx: &egui::Context, id: DialogId, composite: Option<&photocraft_compose::Buffer>) -> Option<Option<SizedTexture>> {
    let dialog = app.framework.dialogs.get_by_id::<HostedParamDialog>(id)?;
    let subject = subject(app, dialog)?;
    let Some(st) = app.session.active() else { return Some(None) };
    let (doc_id, revision) = (st.doc.id, st.revision);
    let filtered = filtered_preview(app, id, doc_id, &subject.previewed, dialog.is_previewing());
    let base_k = picture_factor(app, id, dialog, &st.doc, &subject);

    let cache_id = egui::Id::unique(("filter-preview-ui", id.value()));
    let mut cache: Cache = ctx.data_mut(|d| std::mem::take(d.get_temp_mut_or_default::<Cache>(cache_id)));
    // Channel visibility and the active mask can change without a document revision, and so can a tile that fails
    // to read and recovers (`crate::scratch_reads`). Both the original (press-and-hold) and filtered textures must
    // follow the canvas's current view.
    let view = (st.channel_view.clone(), app.session.prefs().interface.show_channels_in_color, st.active_layer, crate::scratch_reads::generation());
    let gray = crate::channel_view::preview_gray_profiles(app, st);
    if cache.view.as_ref() != Some(&view) || cache.gray != gray {
        cache = Cache { view: Some(view), gray, ..Default::default() };
    }

    // Unfiltered proxy: built once per document revision and factor (cheap at the proxy factor).
    let orig_key = TexKey::Original(doc_id, revision, base_k);
    if cache.original.as_ref().map(|c| &c.key) != Some(&orig_key) {
        let proxy = crate::proxy::proxy_document(&st.doc, base_k);
        let tex = upload(ctx, app, "filter-preview-original", &proxy, None);
        cache.original = Some(CachedTex { key: orig_key, tex, size: [proxy.size.width, proxy.size.height] });
    }
    // Filtered proxy: rebuilt whenever the worker publishes a new result.
    match &filtered {
        Some((key, filtered_doc, fast)) => {
            let fkey = TexKey::Filtered(key.clone(), *fast);
            if cache.filtered.as_ref().map(|c| &c.key) != Some(&fkey) {
                let tex = upload(ctx, app, "filter-preview-filtered", filtered_doc, composite);
                cache.filtered = Some(CachedTex { key: fkey, tex, size: [filtered_doc.size.width, filtered_doc.size.height] });
            }
        }
        None => cache.filtered = None,
    }
    // Press-and-hold shows the unfiltered image, as Photoshop's preview does.
    let shown = if dialog.is_comparing() { cache.original.as_ref() } else { cache.filtered.as_ref().or(cache.original.as_ref()) };
    let picture = shown.filter(|c| c.size[0] > 0 && c.size[1] > 0).map(|c| SizedTexture::from_handle(&c.tex));
    ctx.data_mut(|d| d.insert_temp(cache_id, cache));
    Some(picture)
}

const LIGHTING_EFFECTS: &str = "filter.render.lightingEffects";

/// Whether a click on the preview pane of `command` places a light instead of centring the pane: Lighting Effects
/// with a spot or a point light. An infinite light has no position, and the dialog's rows do not edit a `lights` list.
pub(crate) fn click_places_light(command: &str, fields: &DialogFields) -> bool {
    command == LIGHTING_EFFECTS && placed_light(&crate::filter_dialog::command_params(command, fields), [0.5, 0.5]).is_some()
}

/// Applies the last pass's click on a Lighting Effects preview pane: its light moves there, as in the reference
/// application (#15373). Runs after the dialogs' pass, which reports the click.
pub(crate) fn take_light_click(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let Some(id) = app.framework.dialogs.stack().top() else { return };
    let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id) else { return };
    if dialog.key() != Some(LIGHTING_EFFECTS) {
        return;
    }
    let Some(click) = dialog.take_preview_click() else { return };
    let Some(dialog) = app.framework.dialogs.get_by_id::<HostedParamDialog>(id) else { return };
    let (Some(st), Some(subject)) = (app.session.active(), subject(app, dialog)) else { return };
    let point = document_point(click, picture_scale(app, ctx, id, dialog, &st.doc, &subject));
    // The route only matters with a selection: without one both measure the canvas, so a linked source is not read then.
    let selected = st.doc.selection.as_ref().is_some_and(|selection| !selection.content_bounds().is_empty());
    let by_canvas = selected && measured_by_canvas(app, &st.doc, &subject);
    let Some(moved) = placed_light(&subject.params, light_coordinates(&st.doc, by_canvas, point)) else { return };
    if let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id) {
        for (key, value) in moved {
            dialog.set_field(key, FieldValue::Number(value));
        }
        ctx.request_repaint();
    }
}

/// Whether the preview of `subject` renders Lighting Effects against the canvas rather than the selection: through the
/// smart-filter stack (an edited smart filter, a filter layer, or a new filter on the pixels of a Smart Object whose
/// source can be read), which takes the canvas as its bounds and uses a selection only as a mask. Direct pixel
/// filtering, of a layer or of a mask or channel, measures positions in the selection, and so does the fallback on a
/// Smart Object whose source cannot be read (a linked file that is missing): the filter runs on its cached pixels.
fn measured_by_canvas(app: &PhotocraftApp, doc: &Document, subject: &Subject) -> bool {
    subject.previewed != subject.command
        || (photocraft_engine::channel_cmds::target_of(&subject.params) == photocraft_engine::channel_cmds::Target::Pixels
            && photocraft_engine::commands::layer_param(&app.session, &subject.params).ok().and_then(|layer| doc.layer(layer)).is_some_and(|layer| {
                matches!(&layer.content, photocraft_doc::LayerContent::Smart(sm) if photocraft_engine::smart_cmds::source_bytes(&doc.metadata, &sm.source).is_some())
            }))
}

/// `point` of the document as a fraction of what Lighting Effects measures its positions in: the canvas when
/// `by_canvas` ([`measured_by_canvas`]), else the selection when there is one, else the document.
fn light_coordinates(doc: &Document, by_canvas: bool, point: [f64; 2]) -> [f64; 2] {
    let selected = doc.selection.as_ref().map(|selection| selection.content_bounds()).filter(|bounds| !bounds.is_empty());
    let bounds = selected.filter(|_| !by_canvas).unwrap_or_else(|| doc.bounds());
    [(point[0] - f64::from(bounds.x0)) / f64::from(bounds.width()), (point[1] - f64::from(bounds.y0)) / f64::from(bounds.height())]
}

/// The fields of Lighting Effects' `params` that put its light at `at`: a spot light shifts as a whole, so that it
/// aims at the point with its direction kept, as far as the light and its aim both stay within 0–1 (a point the aim
/// cannot reach stops short, the light with it), and a point light moves onto it. `None` when a click places no light.
fn placed_light(params: &Value, at: [f64; 2]) -> Option<Vec<(&'static str, f64)>> {
    if params["lights"].as_array().is_some_and(|lights| !lights.is_empty()) || !at.iter().all(|v| v.is_finite()) {
        return None;
    }
    let number = |key: &str, default: f64| params[key].as_f64().unwrap_or(default);
    let fraction = |v: f64| (v.clamp(0.0, 1.0) * 100.0).round() / 100.0;
    match params["lightType"].as_str().unwrap_or("spot") {
        "spot" => {
            // One offset moves both, limited so that neither leaves 0–1: the direction from the light to its aim stays.
            let axis = |light: (&str, f64), target: (&str, f64), at: f64| {
                let (light, target) = (number(light.0, light.1), number(target.0, target.1));
                let by = (at - target).max(-light.min(target)).min(1.0 - light.max(target));
                (fraction(target + by), fraction(light + by))
            };
            let (x, y) = (axis(("lightX", 0.25), ("targetX", 0.5), at[0]), axis(("lightY", 0.2), ("targetY", 0.55), at[1]));
            Some(vec![("targetX", x.0), ("targetY", y.0), ("lightX", x.1), ("lightY", y.1)])
        }
        "point" => Some(vec![("lightX", fraction(at[0])), ("lightY", fraction(at[1]))]),
        _ => None,
    }
}

/// The top dialog, when it has the preview pane: the image under it is then the preview's locator (another dialog
/// opened over it takes the input). Not while the image is something else of the dialog's: the Blur Gallery's pins
/// (`blur_pins`) or a dropper armed on the canvas. Nor while a click on the pane places a light, since the dialog then
/// lets no press through to the image.
pub(crate) fn locator(app: &PhotocraftApp) -> Option<DialogId> {
    if app.dialog_dropper.is_some() {
        return None;
    }
    let id = app.framework.dialogs.stack().top()?;
    let dialog = app.framework.dialogs.get_by_id::<HostedParamDialog>(id)?;
    let key = dialog.key()?;
    (shows(key) && !crate::blur_pins::handles(key) && !click_places_light(key, dialog.fields())).then_some(id)
}

/// Centre the top dialog's preview pane on document point `point`, clamped to the image, as a click on the image
/// does in Photoshop's filter dialogs (#9648). Only the pane's view moves: no command runs, the document and its
/// history are untouched. `false` when no dialog with a preview pane is on top or the point is not finite.
pub(crate) fn centre_on(app: &mut PhotocraftApp, point: [f64; 2]) -> bool {
    let Some(id) = locator(app) else { return false };
    if !point.iter().all(|v| v.is_finite()) {
        return false;
    }
    let Some(doc) = app.session.active().map(|st| st.doc.clone()) else { return false };
    let Some(dialog) = app.framework.dialogs.get_by_id::<HostedParamDialog>(id) else { return false };
    let Some(subject) = subject(app, dialog) else { return false };
    let k = picture_scale(app, &app.ctx().clone(), id, dialog, &doc, &subject);
    // Clamped before narrowing: a huge finite point (1e40 from `ui.pointer`) would overflow `f32` to infinity.
    let clamped = [point[0].clamp(0.0, f64::from(doc.size.width)), point[1].clamp(0.0, f64::from(doc.size.height))];
    let Some(dialog) = app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id) else { return false };
    dialog.centre_preview(picture_point(clamped, k));
    true
}

/// How many document pixels one pixel of the pane's picture spans: the proxy factor ([`picture_factor`]) times the
/// reduction [`upload`] applied to the texture the pane shows, when the proxy still exceeds the device's texture limit.
/// The pane reports clicks and takes its centre in that texture's pixels.
fn picture_scale(app: &PhotocraftApp, ctx: &egui::Context, id: DialogId, dialog: &HostedParamDialog, doc: &Document, subject: &Subject) -> u32 {
    let k = picture_factor(app, id, dialog, doc, subject);
    let cache: Option<Cache> = ctx.data(|d| d.get_temp(egui::Id::unique(("filter-preview-ui", id.value()))));
    let shown = cache.and_then(|cache| if dialog.is_comparing() { cache.original } else { cache.filtered.or(cache.original) });
    let reduction = shown.map_or(1, |shown| texture_factor(shown.size[0], shown.size[1], ctx.input(|i| i.max_texture_side)));
    k.max(1).saturating_mul(reduction)
}

/// The point of a picture reduced `k` times that shows document point `document`.
fn picture_point(document: [f64; 2], k: u32) -> Pos2 {
    let k = f64::from(k.max(1));
    pos2((document[0] / k) as f32, (document[1] / k) as f32)
}

/// The document point under `picture`, a point of a picture reduced `k` times: the inverse of [`picture_point`].
fn document_point(picture: Pos2, k: u32) -> [f64; 2] {
    let k = f64::from(k.max(1));
    [f64::from(picture.x) * k, f64::from(picture.y) * k]
}

/// Whether the dialog of `command` gets the preview pane: Filter menu dialogs, as in Photoshop. Image › Rotation ›
/// Arbitrary and the adjustment dialogs keep only the on-canvas preview, and Select and Mask is a workspace.
pub(crate) fn shows(command: &str) -> bool {
    command.starts_with("filter.") || command == "plugin.run"
}

/// A composite as monitor pixels, matching the canvas (`canvas::display_image`).
fn upload(ctx: &egui::Context, app: &PhotocraftApp, name: &str, doc: &Document, composite: Option<&photocraft_compose::Buffer>) -> egui::TextureHandle {
    // Reduce only the display texture when a full-resolution result exceeds the device limit.
    // The cached document stays at full size; the pane's coordinates are this texture's pixels ([`picture_scale`]).
    let factor = texture_factor(doc.size.width, doc.size.height, ctx.input(|i| i.max_texture_side));
    let (width, height) = (doc.size.width.div_ceil(factor), doc.size.height.div_ceil(factor));
    // The picture of the plain composite as monitor pixels, matching the canvas.
    let composite_image = || {
        let rendered;
        let buf = match (factor, composite) {
            (1, Some(buffer)) => buffer,
            _ => {
                rendered = if factor == 1 { photocraft_compose::flatten(doc) } else { photocraft_compose::render_reduced(doc, width, height) };
                &rendered
            }
        };
        let (display, _) = crate::canvas::canvas_display(app, doc, None);
        crate::canvas::display_image(display.as_deref(), buf)
    };
    if let Some(st) = app.session.active()
        && let Some(mut pixels) = crate::channel_view::preview(app, st, doc, factor)
    {
        // A tint the canvas draws over the composite goes over it here too: the pane is the whole picture.
        if crate::channel_view::is_tint_over_composite(doc, &st.channel_view) {
            let base = composite_image();
            if base.pixels.len() == pixels.len() {
                for (tint, under) in pixels.iter_mut().zip(&base.pixels) {
                    let keep = 255 - u16::from(tint.a());
                    let mix = |t: u8, u: u8| (u16::from(t) + (u16::from(u) * keep + 127) / 255).min(255) as u8;
                    *tint = egui::Color32::from_rgba_premultiplied(mix(tint.r(), under.r()), mix(tint.g(), under.g()), mix(tint.b(), under.b()), 255);
                }
            }
        }
        let image = egui::ColorImage::new([width as usize, height as usize], pixels);
        return ctx.load_texture(name, image, egui::TextureOptions::LINEAR);
    }
    ctx.load_texture(name, composite_image(), egui::TextureOptions::LINEAR)
}

/// The reduction that fits a `w`×`h` image inside a `max_side` texture (1: it already fits).
pub(crate) fn texture_factor(w: u32, h: u32, max_side: usize) -> u32 {
    let max_side = u32::try_from(max_side).unwrap_or(u32::MAX).max(1);
    w.max(h).div_ceil(max_side).max(1)
}

/// What a cached texture was built from, so it is rebuilt only when its source changes.
#[derive(Clone, PartialEq)]
enum TexKey {
    Filtered(FilterPreviewKey, bool),
    Original(photocraft_doc::DocId, u64, u32),
}

#[derive(Clone)]
struct CachedTex {
    key: TexKey,
    tex: egui::TextureHandle,
    /// The image's size in pixels.
    size: [u32; 2],
}

/// The dialog's live textures: the filtered proxy and the unfiltered proxy.
#[derive(Clone, Default)]
struct Cache {
    gray: Option<(u64, u64)>,
    filtered: Option<CachedTex>,
    original: Option<CachedTex>,
    view: Option<(photocraft_engine::channel_cmds::ChannelView, bool, Option<photocraft_doc::LayerId>, u64)>,
}

#[cfg(test)]
mod tests {
    use egui::Color32;
    use serde_json::json;

    use super::*;

    /// The id of the dialog on top of the host's stack: the one a test just opened.
    fn top_dialog(app: &PhotocraftApp) -> DialogId {
        app.framework.dialogs.stack().top().expect("a dialog is open")
    }

    /// Cancels the dialog on top.
    fn close_top(app: &mut PhotocraftApp) {
        let (ctx, id) = (app.ctx().clone(), top_dialog(app));
        assert!(app.framework.dialogs.cancel_by_id(&ctx, id));
    }

    /// One frame of the dialogs: the picture fed first, as `dialogs::run` does, then the host's pass.
    fn frame(app: &mut PhotocraftApp) -> egui::FullOutput {
        let ctx = app.ctx().clone();
        ctx.run_ui(Default::default(), |ui| {
            feed(app, ui.ctx());
            app.framework.dialogs.run(ui);
        })
    }

    #[test]
    fn full_resolution_preview_textures_respect_the_device_limit() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let ctx = app.ctx().clone();
        let limit = ctx.input(|i| i.max_texture_side) as u32;
        let width = limit + 2;
        app.run("file.new", json!({"width": width, "height": 2})).unwrap();
        for alpha in [false, true] {
            if alpha {
                app.run("channel.new", json!({"name": "Alpha", "fill": "black"})).unwrap();
                app.session
                    .edit("Fixture", |doc, _| {
                        doc.channels[0].surface.fill_rect(photocraft_geom::Rect::new(0, 0, (width / 2) as i32, 2), &[1.0]);
                        Ok(())
                    })
                    .unwrap();
            }
            let doc = &app.session.active().unwrap().doc;
            let texture = upload(&ctx, &app, "full-resolution-preview", doc, None);
            let mut delta = ctx.tex_manager().write().take_delta();
            let egui::ImageData::Color(image) = &delta.set.get(&texture.id()).unwrap()[0].image;
            let pixels = image.pixels.clone();
            delta.clear();
            assert_eq!(texture.size(), [width.div_ceil(2) as usize, 1]);
            assert!(texture.size().into_iter().all(|side| side <= limit as usize));
            assert_eq!(doc.size.width, width, "display reduction must not resize the filter result");
            assert_eq!(pixels[0], Color32::WHITE);
            assert_eq!(*pixels.last().unwrap(), if alpha { Color32::BLACK } else { Color32::WHITE });
        }
    }

    /// The lone ink under the Quick Mask is the composite's own picture with the tint over it: the pane has no
    /// transparent texels where the canvas shows the ink.
    #[test]
    fn uploaded_preview_draws_the_lone_ink_under_the_quick_mask_tint() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 8, "height": 4})).unwrap();
        app.run("edit.fill", json!({"color": "#0000ff"})).unwrap();
        app.run("select.rect", json!({"x": 0, "y": 0, "width": 4, "height": 4})).unwrap();
        app.run("edit.fill", json!({"color": "#ff0000"})).unwrap();
        app.run("image.mode.multichannel", json!({})).unwrap();
        for i in [2, 1] {
            app.run("channel.delete", json!({"channel": i})).unwrap();
        }
        app.run("select.editInQuickMaskMode", json!({"on": true})).unwrap();
        let ctx = app.ctx().clone();
        let doc = &app.session.active().unwrap().doc;
        let texture = upload(&ctx, &app, "lone-ink-preview", doc, None);
        let mut delta = ctx.tex_manager().write().take_delta();
        let egui::ImageData::Color(image) = &delta.set.get(&texture.id()).unwrap()[0].image;
        let pixels = image.pixels.clone();
        delta.clear();
        assert!(pixels.iter().all(|p| p.a() == 255), "the pane is opaque: the ink shows under the tint");
        let composite = crate::canvas::display_image(None, &photocraft_compose::flatten(doc));
        assert_eq!(pixels[0], composite.pixels[0], "inside the selection the composite shows as it is");
    }

    #[test]
    fn uploaded_preview_shows_the_filtered_alpha_at_every_depth_and_proxy_scale() {
        use photocraft_engine::channel_cmds::ChannelTarget;
        for depth in [8, 16, 32] {
            let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
            app.run("file.new", json!({"width": 16, "height": 16, "depth": depth})).unwrap();
            app.run("channel.new", json!({"name": "Alpha", "fill": "black"})).unwrap();
            app.session
                .edit("Fixture", |doc, _| {
                    doc.channels[0].surface.fill_rect(photocraft_geom::Rect::new(0, 0, 8, 16), &[1.0]);
                    Ok(())
                })
                .unwrap();
            let st = app.session.active().unwrap();
            for k in [1, 2, 4] {
                let preview = crate::filter_dialog::preview_document_for_target(
                    &st.doc,
                    st.active_layer,
                    "filter.blur.gaussianBlur",
                    &json!({"radius": 2.0}),
                    k,
                    None,
                    ChannelTarget::Alpha(0),
                    &[],
                    &Default::default(),
                    Some((app.session.tools.foreground, app.session.tools.background)),
                )
                .unwrap();
                let ctx = app.ctx().clone();
                let texture = upload(&ctx, &app, "alpha-preview", &preview, Some(&photocraft_compose::flatten(&preview)));
                let mut delta = ctx.tex_manager().write().take_delta();
                let egui::ImageData::Color(image) = &delta.set.get(&texture.id()).unwrap()[0].image;
                let pixels = image.pixels.clone();
                delta.clear();
                let expected =
                    crate::channel_view::render(&preview, &st.channel_view, preview.bounds(), 1, crate::channel_view::Look::default(), st.active_layer)
                        .unwrap();
                assert_eq!(pixels, expected, "depth {depth}, factor {k}");
                assert_ne!(pixels[0], pixels[pixels.len() - 1], "the alpha edge is visible, not the white RGB layer");
                assert!(pixels.iter().any(|p| p.r() > 0 && p.r() < 255), "the blurred edge is visible");
            }
        }
    }

    #[test]
    fn original_texture_refreshes_when_the_channel_view_changes_without_an_edit() {
        use photocraft_engine::channel_cmds::ChannelTarget;
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
        app.run("channel.new", json!({"name": "White", "fill": "white"})).unwrap();
        app.run("channel.new", json!({"name": "Black", "fill": "black"})).unwrap();
        app.session.active_mut().unwrap().channel_view.target = ChannelTarget::Alpha(0);
        let revision = app.session.active().unwrap().revision;
        crate::filter_dialog::open(&mut app, "filter.blur.gaussianBlur").unwrap();
        let id = top_dialog(&app);
        let ctx = app.ctx().clone();
        let cache_id = egui::Id::unique(("filter-preview-ui", id.value()));
        let original = |ctx: &egui::Context| ctx.data(|d| d.get_temp::<Cache>(cache_id).unwrap().original.unwrap().tex.id());
        ctx.run_ui(Default::default(), |ui| feed(&mut app, ui.ctx())).textures_delta.clear();
        let before = original(&ctx);
        // Fed again with nothing changed: the same texture, nothing uploaded.
        ctx.run_ui(Default::default(), |ui| feed(&mut app, ui.ctx())).textures_delta.clear();
        assert_eq!(original(&ctx), before, "an unchanged picture is not uploaded again");
        app.session.active_mut().unwrap().channel_view.target = ChannelTarget::Alpha(1);
        assert_eq!(app.session.active().unwrap().revision, revision);
        let mut output = ctx.run_ui(Default::default(), |ui| feed(&mut app, ui.ctx()));
        let after = original(&ctx);
        let pixels = output.textures_delta.set.get(&after).map(|delta| {
            let egui::ImageData::Color(image) = &delta[0].image;
            image.pixels.clone()
        });
        output.textures_delta.clear();
        assert_ne!(before, after, "press-and-hold must not reuse the old channel");
        assert!(pixels.unwrap().iter().all(|p| *p == Color32::BLACK));
    }

    /// A tile that fails to read and recovers moves no revision; the unfiltered texture still draws again then, so it
    /// does not keep the zeros it read during the error.
    #[test]
    fn original_texture_refreshes_after_a_scratch_read_error_transition() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
        crate::filter_dialog::open(&mut app, "filter.blur.gaussianBlur").unwrap();
        let id = top_dialog(&app);
        let ctx = app.ctx().clone();
        let cache_id = egui::Id::unique(("filter-preview-ui", id.value()));
        let original = |ctx: &egui::Context| ctx.data(|d| d.get_temp::<Cache>(cache_id).unwrap().original.unwrap().tex.id());
        ctx.run_ui(Default::default(), |ui| feed(&mut app, ui.ctx())).textures_delta.clear();
        let before = original(&ctx);
        ctx.run_ui(Default::default(), |ui| feed(&mut app, ui.ctx())).textures_delta.clear();
        assert_eq!(original(&ctx), before, "an unchanged picture is not uploaded again");
        crate::scratch_reads::tests::simulate_read_error_transition();
        ctx.run_ui(Default::default(), |ui| feed(&mut app, ui.ctx())).textures_delta.clear();
        assert_ne!(original(&ctx), before, "the picture draws again after the transition");
    }

    #[test]
    fn only_filter_dialogs_get_the_preview_pane() {
        for (command, pane) in [
            ("filter.blur.gaussianBlur", true),
            ("filter.sharpen.smartSharpen", true),
            // WASM plugin filters also get the preview pane (#21886).
            ("plugin.run", true),
            // Photoshop's Rotate Canvas and the adjustment dialogs have no preview pane; Select and Mask is a workspace.
            ("image.rotation.arbitrary", false),
            ("image.adjustments.brightnessContrast", false),
            ("image.adjustments.replaceColor", false),
            (crate::select_mask_view::COMMAND, false),
            ("", false),
        ] {
            assert_eq!(shows(command), pane, "{command}");
        }
    }

    #[test]
    fn textures_are_reduced_to_fit_the_gpu() {
        assert_eq!(texture_factor(3000, 2000, 2048), 2);
        assert_eq!(texture_factor(2048, 100, 2048), 1);
        assert_eq!(texture_factor(9000, 9000, 2048), 5);
        // A zero or absurd limit never divides by zero.
        assert_eq!(texture_factor(3000, 2000, 0), 3000);
        assert_eq!(texture_factor(0, 0, 2048), 1);
    }

    #[test]
    fn a_click_maps_to_the_document_point_under_it() {
        // The pane reports a click as a point of the picture; the picture is the document reduced `k` times.
        for (picture, k, document) in
            [(pos2(10.5, 40.0), 1, [10.5, 40.0]), (pos2(10.5, 40.0), 4, [42.0, 160.0]), (pos2(0.0, 0.0), 4, [0.0, 0.0]), (pos2(7.0, 3.0), 0, [7.0, 3.0])]
        {
            assert_eq!(document_point(picture, k), document, "k {k}");
            assert_eq!(picture_point(document, k), picture, "k {k}: centring is the inverse");
        }
    }

    #[test]
    fn a_point_on_the_image_centres_the_top_preview_pane() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 4000, "height": 3000})).unwrap();
        // No dialog: nothing to centre.
        assert!(!centre_on(&mut app, [10.0, 10.0]));
        // A dialog without a preview pane takes no centring.
        crate::filter_dialog::open(&mut app, "image.rotation.arbitrary").unwrap();
        assert_eq!(locator(&app), None, "Rotate Canvas has no preview pane");
        close_top(&mut app);
        // Every filter dialog with the pane shares the locator, Unsharp Mask and Reduce Noise too.
        for command in ["filter.sharpen.unsharpMask", "filter.noise.reduceNoise", "filter.sharpen.smartSharpen"] {
            crate::filter_dialog::open(&mut app, command).unwrap();
            assert_eq!(locator(&app), Some(top_dialog(&app)), "{command}");
            close_top(&mut app);
        }
        crate::filter_dialog::open(&mut app, "filter.sharpen.unsharpMask").unwrap();
        let id = top_dialog(&app);
        let (revision, history) = (app.session.active().unwrap().revision, app.session.active().unwrap().history.past_len());
        let params =
            crate::filter_dialog::command_params("filter.sharpen.unsharpMask", app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields());
        // The pane shows its picture from the second pass on.
        frame(&mut app).textures_delta.clear();
        // The pane's picture is the proxy, reduced again to fit the device's texture limit (4000 wide here).
        let k = {
            let (ctx, doc) = (app.ctx().clone(), app.session.active().unwrap().doc.clone());
            let dialog = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap();
            picture_scale(&app, &ctx, id, dialog, &doc, &subject(&app, dialog).unwrap())
        };
        let proxy = crate::canvas::filter_preview_factor(&app, &app.session.active().unwrap().doc, "filter.sharpen.unsharpMask", &params);
        assert!(k > proxy, "the texture is reduced below the proxy: {k} against {proxy}");
        let centre = |app: &PhotocraftApp| app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().preview_centre();
        let near = |at: Option<Pos2>, document: [f64; 2]| {
            let want = picture_point(document, k);
            at.is_some_and(|at| (at.x - want.x).abs() < 1.0 && (at.y - want.y).abs() < 1.0)
        };
        assert!(centre_on(&mut app, [1200.0, 900.0]));
        frame(&mut app).textures_delta.clear();
        assert!(near(centre(&app), [1200.0, 900.0]), "{:?}", centre(&app));
        // Off the image it clamps to the nearest edge, and the pane then holds a point of the picture.
        assert!(centre_on(&mut app, [1e300, -1e300]));
        frame(&mut app).textures_delta.clear();
        let at = centre(&app).expect("the pane has a centre");
        assert!(at.x > 0.0 && at.y >= 0.0, "a huge point clamps to the far edge, not to 0: {at:?}");
        // A non-finite point changes nothing.
        let held = centre(&app);
        assert!(!centre_on(&mut app, [f64::NAN, 5.0]));
        assert!(!centre_on(&mut app, [5.0, f64::INFINITY]));
        frame(&mut app).textures_delta.clear();
        assert_eq!(centre(&app), held);
        let st = app.session.active().unwrap();
        assert_eq!((st.revision, st.history.past_len()), (revision, history), "the document and its history are untouched");
        // A dialog opened over it takes the press.
        crate::filter_dialog::open(&mut app, "image.rotation.arbitrary").unwrap();
        assert_eq!(locator(&app), None);
        assert!(!centre_on(&mut app, [20.0, 20.0]));
    }

    /// Tall enough for all of Lighting Effects: on a shorter screen its pane is scrolled out of view.
    const SCREEN: egui::Rect = egui::Rect { min: Pos2::ZERO, max: Pos2::new(1000.0, 2000.0) };

    /// Lighting Effects open over a white 400 x 300 document, its pane shown: larger than the pane, so the pane can pan.
    fn lighting_effects() -> (Box<PhotocraftApp>, DialogId) {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
        crate::filter_dialog::open(&mut app, LIGHTING_EFFECTS).expect("Lighting Effects opens a dialog");
        let id = top_dialog(&app);
        for _ in 0..3 {
            pass(&mut app, Vec::new());
        }
        (app, id)
    }

    /// One pass of `dialogs::run` with `events`, long enough after the last that two clicks are no double click.
    fn pass(app: &mut PhotocraftApp, events: Vec<egui::Event>) {
        let ctx = app.ctx().clone();
        let (screen_rect, time) = (Some(SCREEN), Some(ctx.input(|i| i.time) + 0.2));
        ctx.run_ui(egui::RawInput { events, screen_rect, time, ..Default::default() }, |ui| crate::dialogs::run(app, ui)).textures_delta.clear();
    }

    /// A click at `at` on the screen.
    fn click(app: &mut PhotocraftApp, at: Pos2) {
        let press = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        for events in [vec![egui::Event::PointerMoved(at)], vec![press(true)], vec![press(false)], vec![]] {
            pass(app, events);
        }
    }

    fn values(app: &PhotocraftApp, id: DialogId) -> Value {
        crate::filter_dialog::command_params(LIGHTING_EFFECTS, app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().fields())
    }

    /// Where the whole picture lies on the screen at 100 %, around the middle of the part the pane paints of it. Only
    /// while the pane is centred on it.
    fn picture_rect(app: &mut PhotocraftApp, id: DialogId) -> egui::Rect {
        let ctx = app.ctx().clone();
        let cache: Cache = ctx.data_mut(|d| d.get_temp(egui::Id::unique(("filter-preview-ui", id.value())))).expect("the pane has a picture");
        let shown: Vec<egui::TextureId> = [&cache.filtered, &cache.original].into_iter().flatten().map(|c| c.tex.id()).collect();
        let screen_rect = Some(SCREEN);
        let mut out = ctx.run_ui(egui::RawInput { screen_rect, ..Default::default() }, |ui| crate::dialogs::run(app, ui));
        out.textures_delta.clear();
        let painted = |shape: &egui::Shape| shown.contains(&shape.texture_id()).then(|| shape.visual_bounding_rect());
        let visible = out.shapes.iter().find_map(|s| painted(&s.shape)).expect("the pane paints its picture");
        assert!(visible.width() < 400.0 && visible.height() < 300.0, "the picture is larger than the pane: {visible:?}");
        egui::Rect::from_center_size(visible.center(), egui::vec2(400.0, 300.0))
    }

    #[test]
    fn a_click_in_the_lighting_effects_preview_moves_the_light() {
        let (mut app, id) = lighting_effects();
        let rect = picture_rect(&mut app, id);
        let centre = |app: &PhotocraftApp| app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap().preview_centre();
        let (before, view) = (values(&app, id), centre(&app));
        // The default spot keeps its direction: its aim and its source move by the same offset.
        click(&mut app, rect.lerp_inside(egui::vec2(0.75, 0.5)));
        let after = values(&app, id);
        let number = |v: &Value, key: &str| v[key].as_f64().unwrap();
        assert!((number(&after, "targetX") - 0.75).abs() < 0.02 && (number(&after, "targetY") - 0.5).abs() < 0.02, "{after}");
        for (light, target) in [("lightX", "targetX"), ("lightY", "targetY")] {
            let moved = |key: &str| number(&after, key) - number(&before, key);
            assert!((moved(light) - moved(target)).abs() < 0.011, "{light} moves with {target}: {before} {after}");
        }
        assert_eq!(centre(&app), view, "the pane does not pan");
        assert_eq!(locator(&app), None, "the image under it is no locator then");
        // An infinite light has no position: the click centres the pane, as in the other filters.
        app.framework.dialogs.get_mut_by_id::<HostedParamDialog>(id).unwrap().set_field("lightType", FieldValue::from("infinite"));
        pass(&mut app, Vec::new());
        let before = values(&app, id);
        let rect = picture_rect(&mut app, id);
        click(&mut app, rect.lerp_inside(egui::vec2(0.6, 0.4)));
        assert_eq!(values(&app, id), before);
        let centred = centre(&app).expect("the pane has a picture");
        assert!(centred.distance(Pos2::new(240.0, 120.0)) < 1.0, "the pane centres on the click: {centred:?}");
        assert_eq!(locator(&app), Some(id));
    }

    #[test]
    fn a_placed_light_is_relative_to_the_selection() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 1000, "height": 1000})).unwrap();
        let at = |app: &PhotocraftApp| light_coordinates(&app.session.active().unwrap().doc, false, [500.0, 600.0]);
        assert_eq!(at(&app), [0.5, 0.6]);
        app.run("select.rect", json!({"x": 400, "y": 400, "width": 400, "height": 400})).unwrap();
        assert_eq!(at(&app), [0.25, 0.5]);
        // A render through the smart-filter stack measures the canvas, selection or not.
        assert_eq!(light_coordinates(&app.session.active().unwrap().doc, true, [500.0, 600.0]), [0.5, 0.6]);
        assert_eq!(placed_light(&json!({"lightType": "point"}), at(&app)), Some(vec![("lightX", 0.25), ("lightY", 0.5)]));
        // Off the bounds the light stops at the edge.
        assert_eq!(placed_light(&json!({"lightType": "point"}), [-0.5, 1.5]), Some(vec![("lightX", 0.0), ("lightY", 1.0)]));
        // An infinite light and a `lights` list have nothing the click moves.
        assert_eq!(placed_light(&json!({"lightType": "infinite"}), [0.4, 0.6]), None);
        assert_eq!(placed_light(&json!({"lights": [{"kind": "point"}]}), [0.4, 0.6]), None);
    }

    #[test]
    fn a_spot_light_keeps_its_direction_where_the_move_is_limited() {
        let offset = |light: &Vec<(&str, f64)>, a: &str, b: &str| {
            let value = |key: &str| light.iter().find(|(k, _)| *k == key).unwrap().1;
            ((value(a) - value(b)) * 100.0).round() / 100.0
        };
        let defaults = json!({});
        // Aimed above what the light can follow: the light stops at the edge and the aim stops short with it.
        let up = placed_light(&defaults, [0.5, 0.2]).unwrap();
        assert_eq!(up, vec![("targetX", 0.5), ("targetY", 0.35), ("lightX", 0.25), ("lightY", 0.0)]);
        assert_eq!(offset(&up, "targetY", "lightY"), 0.35);
        // Back to where it was: the direction is the one it started with, not the clamped one.
        let params = json!({"targetX": 0.5, "targetY": 0.35, "lightX": 0.25, "lightY": 0.0});
        let back = placed_light(&params, [0.5, 0.55]).unwrap();
        assert_eq!(back, vec![("targetX", 0.5), ("targetY", 0.55), ("lightX", 0.25), ("lightY", 0.2)]);
        // The far corner: the aim reaches 1, the light keeps its offset from it.
        let corner = placed_light(&defaults, [2.0, 2.0]).unwrap();
        assert_eq!(corner, vec![("targetX", 1.0), ("targetY", 1.0), ("lightX", 0.75), ("lightY", 0.65)]);
    }

    #[test]
    fn a_smart_object_renders_lighting_effects_against_the_canvas() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 100, "height": 100})).unwrap();
        crate::filter_dialog::open(&mut app, LIGHTING_EFFECTS).unwrap();
        let by_canvas = |app: &PhotocraftApp| {
            let dialog = app.framework.dialogs.get_by_id::<HostedParamDialog>(top_dialog(app)).unwrap();
            measured_by_canvas(app, &app.session.active().unwrap().doc, &subject(app, dialog).unwrap())
        };
        assert!(!by_canvas(&app), "a pixel layer is filtered directly");
        close_top(&mut app);
        app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
        crate::filter_dialog::open(&mut app, LIGHTING_EFFECTS).unwrap();
        assert!(by_canvas(&app), "a Smart Object takes the filter as a smart filter");
        close_top(&mut app);
        // Its source gone (a linked file that is missing), the filter runs on the cached pixels, in the selection.
        let layer = app.session.active().unwrap().active_layer.unwrap();
        app.session
            .edit("Fixture", |doc, _| {
                if let Some(photocraft_doc::LayerContent::Smart(sm)) = doc.layer_mut(layer).map(|l| &mut l.content) {
                    sm.source = photocraft_doc::SmartSource::Linked { path: "/nonexistent/photocraft-missing-source.psd".into() };
                }
                Ok(())
            })
            .unwrap();
        crate::filter_dialog::open(&mut app, LIGHTING_EFFECTS).unwrap();
        assert!(!by_canvas(&app), "a Smart Object without a readable source is filtered in its cached pixels");
    }

    #[test]
    fn a_click_maps_through_the_reduced_texture() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        let ctx = app.ctx().clone();
        let limit = ctx.input(|i| i.max_texture_side) as u32;
        // Twice the device's limit wide: the pane's texture is half the proxy, and a click in it spans two pixels each.
        app.run("file.new", json!({"width": limit * 2, "height": 4})).unwrap();
        crate::filter_dialog::open(&mut app, LIGHTING_EFFECTS).unwrap();
        let id = top_dialog(&app);
        for _ in 0..3 {
            pass(&mut app, Vec::new());
        }
        let dialog = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).unwrap();
        let doc = app.session.active().unwrap().doc.clone();
        let subject = subject(&app, dialog).unwrap();
        let (k, scale) = (picture_factor(&app, id, dialog, &doc, &subject), picture_scale(&app, &ctx, id, dialog, &doc, &subject));
        assert_eq!(scale, k * texture_factor(doc.size.width.div_ceil(k), doc.size.height.div_ceil(k), limit as usize));
        assert!(scale > k, "the texture is reduced: {scale} against {k}");
    }
}
