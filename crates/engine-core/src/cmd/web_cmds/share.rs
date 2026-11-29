use super::optimizer::{optimize, web_document, web_exif, web_warnings, web_xmp};
use super::settings::WebSettings;
use super::{EngineError, Result, Session, Value, bad, json, write_file};

/// File › Export › Share: Quick Export's JPEG path with the format and quality fixed
/// (JPEG, quality 90, progressive). Metadata and sRGB follow Export Preferences.
/// Writes to the `path` given, which must end in .jpg or .jpeg.
pub(super) fn share_export(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "file.export.share";
    let prefs = s.prefs().export.clone();
    let path = p
        .get("path")
        .and_then(Value::as_str)
        .filter(|v| !v.is_empty())
        .ok_or_else(|| bad(cmd, "missing `path`"))?
        .to_string();
    if !matches!(crate::file_cmds::extension(&path).as_deref(), Some("jpg" | "jpeg")) {
        return Err(bad(cmd, "Share writes .jpg files"));
    }
    let doc = s.active().ok_or(EngineError::NoDocument)?.doc.clone();
    let metadata = serde_json::to_value(prefs.metadata).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    let mut o = serde_json::Map::new();
    o.insert("metadata".into(), json!(if metadata == "all" { "all" } else if metadata == "none" { "none" } else { "copyright" }));
    o.insert("convertToSrgb".into(), json!(prefs.convert_to_srgb));
    o.insert("transparency".into(), json!(true));
    o.insert("matte".into(), json!("#ffffff"));
    o.insert("format".into(), json!("jpeg"));
    o.insert("quality".into(), json!(90));
    o.insert("progressive".into(), json!(true));
    let st = WebSettings::from_params(&Value::Object(o), cmd)?;
    let (wdoc, _, _) = web_document(&doc, &json!({}), &st)?;
    let buf = photocraft_compose::flatten(&wdoc);
    let xmp = web_xmp(&doc, st.metadata);
    let exif = web_exif(&doc, st.metadata);
    let opt = optimize(
        &buf.px,
        wdoc.size.width as usize,
        wdoc.bounds(),
        &st,
        wdoc.icc_profile.as_deref().map(|v| v.as_slice()),
        exif,
        xmp.as_deref(),
        wdoc.resolution_dpi,
        false,
    )?;
    write_file(&path, &opt.bytes)?;
    Ok(json!({"path": path, "format": "jpg", "bytes": opt.bytes.len(), "warnings": web_warnings(&st, exif, wdoc.resolution_dpi)}))
}