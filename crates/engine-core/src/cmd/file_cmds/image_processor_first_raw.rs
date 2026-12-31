//! Run-local first-image RAW settings and a non-mutating UI handshake.
use super::{BatchInput, Result, Session, Value, image_processor_param, json, processor_bool, read_file};
use photocraft_algo::camera_raw::CameraRaw;
use serde::{Deserialize, Serialize};

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Settings {
    first_path: String,
    settings: CameraRaw,
    defaults: crate::prefs::RawDefaults,
    #[serde(default)]
    crop: Option<RunCrop>,
}

/// The supported first-image crop, captured once rather than reread from each file's sidecar.
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RunCrop {
    top: f32,
    left: f32,
    bottom: f32,
    right: f32,
}

impl RunCrop {
    fn value(&self) -> photocraft_io::camera_raw_xmp::Crop {
        photocraft_io::camera_raw_xmp::Crop { top: self.top, left: self.left, bottom: self.bottom, right: self.right }
    }

    fn valid(&self) -> bool {
        [self.top, self.left, self.bottom, self.right].iter().all(|n| n.is_finite())
            && 0.0 <= self.top
            && self.top < self.bottom
            && self.bottom <= 1.0
            && 0.0 <= self.left
            && self.left < self.right
            && self.right <= 1.0
    }
}

pub(super) struct Options {
    enabled: bool,
    pub(super) selected: Option<Settings>,
}

pub(super) fn options(p: &Value) -> Result<Options> {
    let enabled = processor_bool(p, "openFirstImage", false)?;
    // A null key is an omitted one, as for the other optional Image Processor keys.
    let selected = p
        .get("rawSettings")
        .filter(|value| !value.is_null())
        .map(|value| {
            let selected: Settings = serde_json::from_value(value.clone()).map_err(|error| image_processor_param(format!("invalid rawSettings: {error}")))?;
            if selected.first_path.is_empty() {
                return Err(image_processor_param("rawSettings.firstPath must be a path"));
            }
            selected.settings.validate().map_err(image_processor_param)?;
            if selected.crop.as_ref().is_some_and(|crop| !crop.valid()) {
                return Err(image_processor_param("rawSettings.crop must be a nonempty rectangle within 0..1"));
            }
            Ok(selected)
        })
        .transpose()?;
    if selected.is_some() && !enabled {
        return Err(image_processor_param("rawSettings requires openFirstImage"));
    }
    Ok(Options { enabled, selected })
}

/// Resolve the canonical first input before writing anything. A caller without a UI receives the
/// request, then can resubmit with explicit settings; no temporary document is created in the engine.
pub(super) fn request(options: &Options, inputs: &[BatchInput]) -> Result<Option<Value>> {
    if !options.enabled {
        return Ok(None);
    }
    let Some(first) = inputs.first() else { return Ok(None) };
    if let Some(selected) = &options.selected {
        if selected.first_path != first.path {
            return Err(image_processor_param("the first Image Processor input changed; choose its RAW settings again"));
        }
        // The settings are for a RAW first input. Applying them to every later RAW of a folder that
        // starts with another file would change how that folder develops without being asked.
        if !photocraft_io::raw::is_raw(&read_file(&first.path)?) {
            return Err(image_processor_param("rawSettings need a RAW first input; the first Image Processor input is not a RAW"));
        }
        return Ok(None);
    }
    let bytes = read_file(&first.path)?;
    if photocraft_io::raw::is_raw(&bytes) { Ok(Some(json!({"pending":true,"rawSettingsRequired":{"path":first.path}}))) } else { Ok(None) }
}

pub(super) fn prepare(scratch: &mut Session, parent: &Session, selected: &Settings, path: &str) -> Result<()> {
    let bytes = read_file(path)?;
    if !photocraft_io::raw::is_raw(&bytes) {
        let document = super::super::open::import_at_raw_ppi(f64::from(parent.prefs().raw_defaults.resolution), &super::super::paths::file_name(path), &bytes)?;
        scratch.add_document(document, Some(path.into()));
        return Ok(());
    }
    scratch.authorize = parent.authorize;
    scratch.prefs.edit(|prefs| {
        *prefs = parent.prefs().clone();
        prefs.raw_defaults = selected.defaults.clone();
    });
    scratch.batch_raw_open = Some(selected.defaults.clone());
    let name = super::super::paths::file_name(path);
    let (mut imported, settings, _) = super::super::raw_open::prepare_with_settings(
        scratch,
        &name,
        &name,
        None,
        Some(path),
        &bytes,
        Some((&selected.settings, selected.crop.as_ref().map(RunCrop::value))),
    )?
    .ok_or_else(|| image_processor_param("complete RAW development is required"))?;
    super::super::open::raw_defaults(scratch, &imported.warnings, &mut imported.document);
    scratch.add_document(imported.document, Some(path.into()));
    if let Some(warning) = super::super::raw_open::finish(scratch, settings)? {
        scratch.batch_open_notices.get_or_insert_with(Vec::new).push(json!({"file":path,"warnings":[warning]}));
    }
    Ok(())
}
