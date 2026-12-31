//! Filter layers (#11408): Layer › New Filter Layer › <filter> adds a layer that applies a filter
//! to everything beneath it in its stack, non-destructively, as an adjustment layer applies an
//! adjustment. The layer holds the filter's command id and parameters
//! ([`photocraft_doc::FilterLayer`]); the compositor runs the filter through the renderer installed
//! here ([`install_renderer`]), so the pixels beneath are never rewritten and the filter can be
//! re-edited (`layer.setFilterLayer`), hidden, masked, blended and reordered like any layer.
//!
//! The filters offered are the ones whose reach is a bounded margin ([`FILTERS`]): the compositor
//! recomposites the stack beneath the layer over each tile grown by that margin. Filters that read
//! the whole canvas (distortions, Radial Blur, Average) or other files (Displace) are not offered.

use photocraft_algo::Halo;
use photocraft_color::PixelFormat;
use photocraft_compose::Buffer;
use photocraft_compose::filter_layer::FilterLayerRenderer;
use photocraft_doc::{FilterLayer, Layer, LayerContent};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

/// The id prefix of the commands that add a filter layer: the filter's own id follows without its
/// `filter.` (`layer.newFilterLayer.blur.gaussianBlur`).
pub const NEW_PREFIX: &str = "layer.newFilterLayer.";

/// The command that changes a filter layer's parameters.
pub const SET: &str = "layer.setFilterLayer";

/// The filters a filter layer can hold: those with a bounded reach that read nothing but the pixels.
pub const FILTERS: &[&str] = &[
    "filter.blur.blur",
    "filter.blur.blurMore",
    "filter.blur.gaussianBlur",
    "filter.blur.boxBlur",
    "filter.blur.motionBlur",
    "filter.blur.surfaceBlur",
    "filter.sharpen.sharpen",
    "filter.sharpen.sharpenMore",
    "filter.sharpen.sharpenEdges",
    "filter.sharpen.unsharpMask",
    "filter.sharpen.smartSharpen",
    "filter.noise.addNoise",
    "filter.noise.despeckle",
    "filter.noise.median",
    "filter.noise.dustAndScratches",
    "filter.pixelate.mosaic",
    "filter.stylize.emboss",
    "filter.stylize.findEdges",
    "filter.stylize.solarize",
    "filter.other.highPass",
    "filter.other.minimum",
    "filter.other.maximum",
];

/// Whether a filter layer can hold `command`.
pub fn offered(command: &str) -> bool {
    FILTERS.contains(&command)
}

/// The compositor's filter layer renderer: the engine's filters, run on the composite beneath the
/// layer.
struct EngineFilters;

impl FilterLayerRenderer for EngineFilters {
    fn reach(&self, filter: &FilterLayer, canvas: Rect) -> Option<i32> {
        // A filter the layer can't run leaves the backdrop as it is: it reads nothing.
        if !offered(&filter.command) {
            return Some(0);
        }
        match crate::filters::params_for(&filter.command, &filter.params)?.halo_for(canvas) {
            Halo::Radius(r) => Some(r),
            Halo::Bounds => None,
        }
    }

    fn apply(&self, filter: &FilterLayer, input: &Buffer, canvas: Rect) -> std::result::Result<Option<Buffer>, String> {
        if !offered(&filter.command) || input.rect.is_empty() {
            return Ok(None);
        }
        let mut surface = Surface::new(PixelFormat::RGBA32F);
        surface.try_write_region(input.rect, input.px.as_flattened()).map_err(|e| e.to_string())?;
        // Repeating the canvas's edge pixels as a filter on a layer does; no selection.
        let Some(out) = crate::filters::apply_filter_to_surface(&filter.command, &filter.params, &surface, canvas, None, canvas).map_err(|e| e.to_string())?
        else {
            return Ok(None);
        };
        let mut result = Buffer::try_transparent(input.rect).map_err(|e| e.to_string())?;
        out.read_rgba_into(input.rect, &mut result.px);
        Ok(Some(result))
    }
}

static ENGINE_FILTERS: EngineFilters = EngineFilters;

/// Installs the engine's filters as the compositor's filter layer renderer (once per process).
pub(crate) fn install_renderer() {
    // A second install keeps the first: both are this one.
    let _ = photocraft_compose::filter_layer::set_renderer(&ENGINE_FILTERS);
}

/// The menu a filter family's filter layers are listed in, as the filter's own family in the
/// Filter menu.
fn menu_of(command: &str) -> &'static [&'static str] {
    match command.split('.').nth(1) {
        Some("blur") => &["Layer", "New Filter Layer", "Blur"],
        Some("sharpen") => &["Layer", "New Filter Layer", "Sharpen"],
        Some("noise") => &["Layer", "New Filter Layer", "Noise"],
        Some("pixelate") => &["Layer", "New Filter Layer", "Pixelate"],
        Some("stylize") => &["Layer", "New Filter Layer", "Stylize"],
        Some("other") => &["Layer", "New Filter Layer", "Other"],
        _ => &["Layer", "New Filter Layer"],
    }
}

fn has_doc(s: &Session) -> std::result::Result<(), String> {
    s.active().map(|_| ()).ok_or_else(|| "no document open".into())
}

fn has_filter_layer(s: &Session) -> std::result::Result<(), String> {
    let d = s.active().ok_or("no document open")?;
    let l = d.active_layer.and_then(|id| d.doc.layer(id)).ok_or("no active layer")?;
    match &l.content {
        LayerContent::Filter(_) => Ok(()),
        other => Err(format!("the active layer is {} {} layer, not a filter layer", other.article(), other.kind_name())),
    }
}

/// The command specs: one New Filter Layer command per offered filter, taking that filter's
/// parameters, and Set Filter Layer.
pub fn specs() -> Vec<CommandSpec> {
    let filters = crate::filters::specs();
    let mut v: Vec<CommandSpec> = FILTERS
        .iter()
        .filter_map(|&command| filters.iter().find(|f| f.id == command))
        .map(|f| {
            let id: &'static str = Box::leak(format!("{NEW_PREFIX}{}", f.id.trim_start_matches("filter.")).into_boxed_str());
            // A label of its own: shortcut sets name a command by its label alone, so the filter's
            // own label would leave both commands unmatched there.
            let ellipsis = if f.label.ends_with('…') { "…" } else { "" };
            let label: &'static str = Box::leak(format!("{} Layer{ellipsis}", f.label.trim_end_matches('…')).into_boxed_str());
            CommandSpec { id, label, menu: menu_of(f.id), shortcut: None, params: f.params, enabled: has_doc, run: new_filter_layer, journal: true }
        })
        .collect();
    v.push(CommandSpec {
        id: SET,
        label: "Filter Layer Properties",
        menu: &[],
        shortcut: None,
        params: r##"{"layer":id?,"params":json} (the filter's parameters, as its filter.* command takes them; they replace the layer's)"##,
        enabled: has_filter_layer,
        run: set_filter_layer,
        journal: true,
    });
    v
}

/// The name of filter `command` as its menu item reads, without the ellipsis.
pub(crate) fn filter_name(command: &str) -> String {
    crate::commands::find(command).map_or_else(|| command.to_string(), |spec| spec.label.trim_end_matches('…').to_string())
}

/// `raw` as parameters of filter `command`: the private keys dropped, checked as the filter
/// command checks its own, limited as it limits them when it runs, and holding Minimum's radius as it runs. `old` is
/// the parameters they replace, if any.
fn filter_params(cmd: &str, command: &str, raw: &Value, old: Option<&Value>) -> Result<Value> {
    let mut params = Value::Object(crate::adjust_params::user_keys(raw));
    let spec = crate::commands::find(command).ok_or_else(|| EngineError::BadParams { cmd: cmd.into(), msg: format!("unknown filter {command}") })?;
    crate::param_check::check(spec, &params)?;
    crate::filters::validate_params(command, &params)?;
    crate::filters::validate_stored_params(command, &params)?;
    // The layer stores what it renders: values past the dialog's range are kept at its limits.
    if let Value::Object(m) = &mut params {
        crate::filters::clamp_to_limits(command, m);
    }
    // As a smart filter does, the layer holds the radius that runs (#30894).
    crate::filters::store_run_radius(command, &mut params);
    crate::filters::floor_new_maximum_radius(command, &mut params, old);
    Ok(params)
}

/// `layer.newFilterLayer.<filter>`: a filter layer above the active layer, masked by the selection
/// (or the path the params name), as a new adjustment layer is.
fn new_filter_layer(s: &mut Session, p: &Value) -> Result<Value> {
    let kind = p.get("__kind").and_then(Value::as_str).unwrap_or_default();
    let cmd = format!("{NEW_PREFIX}{kind}");
    let command = format!("filter.{kind}");
    if !offered(&command) {
        return Err(EngineError::BadParams { cmd, msg: format!("{command} can't be a filter layer") });
    }
    // The mask's path is the new layer's, not the filter's.
    let mut raw = p.clone();
    if let Some(o) = raw.as_object_mut() {
        o.remove("path");
    }
    let params = filter_params(&cmd, &command, &raw, None)?;
    let name = filter_name(&command);
    let label = format!("New {name} Layer");
    let id = s.edit(&label, |doc, active| {
        let mut l = Layer::new(doc.next_layer_name(&name), LayerContent::Filter(FilterLayer { command: command.clone(), params }));
        crate::commands::mask_new_layer(doc, &mut l, p, &cmd, true)?;
        let id = crate::layer_place::insert_new(doc, *active, l, crate::layer_place::Place::Auto);
        *active = Some(id);
        Ok(id)
    })?;
    Ok(json!({ "layer": id.0 }))
}

/// `layer.setFilterLayer`: replace a filter layer's parameters, one history step.
fn set_filter_layer(s: &mut Session, p: &Value) -> Result<Value> {
    let id = crate::commands::layer_param(s, p)?;
    let (command, old) = match s.active().and_then(|d| d.doc.layer(id)).map(|l| &l.content) {
        Some(LayerContent::Filter(f)) => (f.command.clone(), f.params.clone()),
        Some(_) => return Err(EngineError::Other("the layer is not a filter layer".into())),
        None => return Err(EngineError::NoLayer(id)),
    };
    // A missing `params` would reset the filter to its defaults: it must be given.
    let given = p
        .get("params")
        .filter(|v| v.is_object())
        .ok_or_else(|| EngineError::BadParams { cmd: SET.into(), msg: "`params` must be an object of the filter's parameters".into() })?;
    let params = filter_params(SET, &command, given, Some(&old))?;
    let label = format!("Modify {} Layer", filter_name(&command));
    s.edit(&label, |doc, _| {
        let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
        let LayerContent::Filter(f) = &mut l.content else { return Err(EngineError::Other("the layer is not a filter layer".into())) };
        f.params = params;
        Ok(())
    })?;
    Ok(json!({ "layer": id.0 }))
}

#[cfg(test)]
mod tests;
