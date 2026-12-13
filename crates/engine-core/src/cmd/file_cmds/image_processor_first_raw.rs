//! Run-local first-image RAW settings and a non-mutating UI handshake.
use super::*;
use photocraft_algo::camera_raw::CameraRaw;
use serde::{Deserialize, Serialize};

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Settings {
    first_path: String,
    settings: CameraRaw,
    defaults: crate::prefs::RawDefaults,
}

pub(super) struct Options {
    enabled: bool,
    pub(super) selected: Option<Settings>,
}

pub(super) fn options(p: &Value) -> Result<Options> {
    let enabled = processor_bool(p, "openFirstImage", false)?;
    let selected = p
        .get("rawSettings")
        .map(|value| {
            let selected: Settings = serde_json::from_value(value.clone()).map_err(|error| image_processor_param(format!("invalid rawSettings: {error}")))?;
            if selected.first_path.is_empty() {
                return Err(image_processor_param("rawSettings.firstPath must be a path"));
            }
            selected.settings.validate().map_err(image_processor_param)?;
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
        return Ok(None);
    }
    let Ok(bytes) = read_file(&first.path) else { return Ok(None) };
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
    let (mut imported, settings) = super::super::raw_open::prepare_with_settings(scratch, &name, &name, None, Some(path), &bytes, Some(&selected.settings))?
        .ok_or_else(|| image_processor_param("complete RAW development is required"))?;
    super::super::open::raw_defaults(scratch, &imported.warnings, &mut imported.document);
    scratch.add_document(imported.document, Some(path.into()));
    if let Some(warning) = super::super::raw_open::finish(scratch, settings)? {
        return Err(EngineError::Other(warning.into()));
    }
    Ok(())
}
