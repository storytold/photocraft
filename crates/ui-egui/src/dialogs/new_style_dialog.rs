//! The New Style dialog, shared by the Layer Style dialog's New Style… button (#30636) and the Styles panel's New button
//! (#32115): a preview of the style, its name and what it stores, before anything is added.
//!
//! The name starts as `Style N` with the lowest number no style has. Include Layer Effects starts on; Include Layer
//! Blending Options starts on only when the blend mode, Opacity or Fill differ from Normal, 100 %, 100 %. The preview
//! shows the style as it would be saved: the "none" swatch while the effects are left out. OK is greyed while both boxes
//! are off; an empty name shows an alert and keeps the dialog open with its settings. OK runs `style.presets.new` with
//! what is ticked and adds no history state; Cancel adds nothing.
//!
//! `style.presets.new` over the control channel and MCP still adds the style at once, without a dialog.

use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::sync::Arc;

use craft::ui::contract::Bind;
use craft::ui::dialog::{Alert, DialogId, StackDialog as _};
use craft::ui::patterns::form_dialogs::{DialogFields, HostedParamDialog, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::primitives::textures::TextureCache;
use craft::ui::runtime::env::Label;
use egui::{Color32, ColorImage, pos2, vec2};
use photocraft_engine::presets::PresetsExt as _;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::{alerts, params};
use crate::theme::Tokens;

/// The key of the dialog.
pub const KEY: &str = "styles.new";

/// The preview's side in points, and the swatch's in pixels.
const PREVIEW: f32 = 72.0;
const SWATCH: u32 = 128;

/// The params of `style.presets.new` the blending options are stored under.
const BLENDING_KEYS: [&str; 3] = ["blend", "fillOpacity", "opacity"];

/// Whether the hosted dialog with `key` is this one.
pub(crate) fn owns(key: &str) -> bool {
    key == KEY
}

/// The name the dialog starts with: `Style N`, `N` the lowest number from 1 that no style in `taken` is named with.
pub(crate) fn default_name<'a>(taken: impl IntoIterator<Item = &'a str>) -> String {
    let taken: Vec<&str> = taken.into_iter().collect();
    let mut n: u64 = 1;
    loop {
        let name = format!("Style {n}");
        if !taken.contains(&name.as_str()) {
            return name;
        }
        match n.checked_add(1) {
            Some(next) => n = next,
            None => return name,
        }
    }
}

/// Whether blending options stand at the defaults a new layer has: Normal, Opacity 100 %, Fill 100 % (opacities in
/// percent). The Include Layer Blending Options box starts off for them and on for any other.
pub(crate) fn default_blending(normal: bool, opacity: f64, fill: f64) -> bool {
    // Within float noise of 100 %, not of the shown whole percent: 99.8 % is a change the style should keep.
    normal && (opacity - 100.0).abs() < 1e-3 && (fill - 100.0).abs() < 1e-3
}

/// `params` with the two boxes as `include_effects` and `include_blending`: what is left out is taken out, so the
/// command falls back on nothing instead of on the layer.
fn with_boxes(params: &Value, include_effects: bool, include_blending: bool) -> Value {
    let mut p = params.clone();
    if let Some(map) = p.as_object_mut() {
        map.insert("includeEffects".into(), json!(include_effects));
        map.insert("includeBlending".into(), json!(include_blending));
        if !include_effects {
            map.remove("effects");
        }
        if !include_blending {
            for key in BLENDING_KEYS {
                map.remove(key);
            }
        }
    }
    p
}

/// The preview's pixels for the style `params` (everything included) saves with the two boxes as given, `SWATCH`²
/// RGBA8; `None` when the command would refuse it.
pub(crate) fn preview_pixels(app: &PhotocraftApp, params: &Value, include_effects: bool, include_blending: bool) -> Option<Vec<u8>> {
    let style = photocraft_engine::presets::styles::preset_from_params(&app.session, &with_boxes(params, include_effects, include_blending)).ok()?;
    Some(photocraft_engine::presets::styles::thumbnail(&app.session, &style, SWATCH))
}

/// [`preview_pixels`] as an image.
fn swatch(app: &PhotocraftApp, params: &Value, include_effects: bool, include_blending: bool) -> Option<ColorImage> {
    let px = preview_pixels(app, params, include_effects, include_blending)?;
    Some(ColorImage::from_rgba_unmultiplied([SWATCH as usize, SWATCH as usize], &px))
}

/// A swatch with the key its texture is cached under.
type Swatch = Option<(u64, Arc<ColorImage>)>;

fn keyed(image: Option<ColorImage>) -> Swatch {
    image.map(|image| {
        let mut hasher = DefaultHasher::new();
        image.size.hash(&mut hasher);
        image.as_raw().hash(&mut hasher);
        (hasher.finish(), Arc::new(image))
    })
}

/// The open New Style dialog, if there is one.
pub(crate) fn open_id(app: &PhotocraftApp) -> Option<DialogId> {
    let dialogs = &app.framework.dialogs;
    dialogs.stack().ids().find(|id| dialogs.get_by_id::<HostedParamDialog>(*id).is_some_and(|d| d.key().is_some_and(owns)))
}

/// Opens the dialog for a style of the active document's layer `params["layer"]`. `params` are the `style.presets.new`
/// params with everything included (an `effects` list and the blending options as they are when the dialog opens, so
/// OK saves what the preview shows; only the layer, read again on OK, when its effects cannot be listed), and
/// `blending_changed` says whether the blending options differ from the defaults. A second open returns the first.
pub(crate) fn open(app: &mut PhotocraftApp, params: Value, blending_changed: bool) -> Result<DialogId, String> {
    if let Some(open) = open_id(app) {
        return Ok(open);
    }
    let Some(document) = app.session.active().map(|s| s.doc.id.0) else { return Err(tl!("Open a document first.").to_string()) };
    // Checked here so a refusal is said before a dialog opens, not after OK.
    photocraft_engine::presets::styles::preset_from_params(&app.session, &with_boxes(&params, true, true)).map_err(|e| e.to_string())?;
    // Every style, those in subgroups too: the engine numbers a name in use across them.
    let suggested = default_name(app.session.presets().styles.iter().flat_map(|g| g.all_items()).map(|st| st.name.as_str()));
    // Every swatch the boxes can ask for: with the effects left out, the "none" swatch whatever the blending options.
    let swatches: Arc<[Swatch; 3]> =
        Arc::new([keyed(swatch(app, &params, true, true)), keyed(swatch(app, &params, true, false)), keyed(swatch(app, &params, false, true))]);
    let captured = json!({"params": params, "document": document});
    Ok(params::open_param_unsaved(app, KEY, DialogFields::new(), captured, move |fields: &mut DialogFields| {
        let effects = fields.bool("includeEffects").unwrap_or(true);
        let blending = fields.bool("includeBlending").unwrap_or(blending_changed);
        let shown = swatches.clone();
        let rows = vec![
            Param::custom("preview", tl!("Preview"), move |ui, fields, _cx| {
                let effects = fields.bool("includeEffects").unwrap_or(true);
                let blending = fields.bool("includeBlending").unwrap_or(blending_changed);
                let pick = match (effects, blending) {
                    (true, true) => &shown[0],
                    (true, false) => &shown[1],
                    (false, _) => &shown[2],
                };
                preview_row(ui, pick.as_ref())
            }),
            Param::new("name", tl!("Name:"), ParamKind::text(suggested.clone())).select_on_focus(),
            Param::new("includeEffects", tl!("Include Layer Effects"), ParamKind::bool(true)),
            Param::new("includeBlending", tl!("Include Layer Blending Options"), ParamKind::bool(blending_changed)),
        ];
        let dialog = ParamDialog::command(KEY, tl!("New Style"), rows).values(Bind::bound(fields)).ok_enabled(effects || blending);
        if effects || blending { dialog } else { dialog.ok_reason(Label::from(tl!("Include layer effects, blending options or both"))) }
    }))
}

/// The preview: the swatch on the field colour, or the field alone when there is none.
fn preview_row(ui: &mut egui::Ui, swatch: Option<&(u64, Arc<ColorImage>)>) -> egui::Response {
    let t = Tokens::get(ui.ctx());
    let (r, response) = ui.allocate_exact_size(vec2(PREVIEW, PREVIEW), egui::Sense::hover());
    ui.painter().rect_filled(r, t.radius_sm, t.field);
    if let Some((key, image)) = swatch {
        let image = image.clone();
        let texture = TextureCache::texture(ui.ctx(), ("new-style-preview", *key), move || (*image).clone());
        ui.painter().image(texture, r.shrink(2.0), egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
    }
    response
}

fn name(f: &DialogFields) -> &str {
    f.text("name").unwrap_or("").trim()
}

/// Holds an OK without a name: the alert says why, and the dialog stays open with its settings.
pub(crate) fn check(app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    if name(&result.fields).is_empty() {
        let why = tl!("Enter a name for the style.");
        alerts::show(app, Alert::new(tl!("New Style"), why));
        return Err(Label::from(why));
    }
    Ok(())
}

/// The document the dialog was opened on: it closes with it.
pub(crate) fn document(captured: &Value) -> Option<photocraft_doc::DocId> {
    captured.get("document").and_then(Value::as_u64).map(photocraft_doc::DocId)
}

/// OK: adds the style with what is ticked, under the typed name (numbered when another style has it), and selects it
/// in the Styles panel.
pub(crate) fn run_ok(app: &mut PhotocraftApp, _ctx: &egui::Context, result: ParamResult) {
    let f = &result.fields;
    let typed = name(f).to_string();
    if typed.is_empty() {
        return alerts::report_error(app, tl!("Enter a name for the style."));
    }
    let (effects, blending) = (f.bool("includeEffects").unwrap_or(true), f.bool("includeBlending").unwrap_or(false));
    let captured = params::captured(app, KEY);
    let mut p = with_boxes(&captured["params"], effects, blending);
    if !p.is_object() {
        return;
    }
    p["name"] = json!(typed);
    match app.run("style.presets.new", p) {
        Ok(reply) => {
            let added = reply["name"].as_str().unwrap_or_default().to_string();
            app.ui.status = crate::i18n::fmt(tl!("Style {name} saved"), &[("name", added.as_str())]);
            app.ui.status_error = false;
            app.ui.presets_ui.selected.insert(crate::panels::preset_browser::STYLES.id.into(), added);
        }
        Err(error) => alerts::report_error(app, error),
    }
}

#[cfg(test)]
#[path = "new_style_dialog_tests.rs"]
mod tests;
