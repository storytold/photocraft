//! PhotoCraft-owned Print metadata in the public PSD XMP resource (1060).
//!
//! This original namespace is an interchange extension, not Photoshop's private Print schema.
//! Only its versioned property is edited. The established metadata merger keeps unrelated
//! properties, namespace bindings, comments and packet wrappers unchanged.

use craft_metadata::{MergeRules, Metadata, XmpNamespace, XmpWrite, merge_xmp, parse_xmp_with, write_xmp_with};
use photocraft_doc::PrintSettings;
use std::borrow::Cow;

const NS: XmpNamespace<'static> = XmpNamespace { prefix: "pcprint", uri: "urn:photocraft:print:1" };
const KEY: &str = "pcprint:SettingsV1";
// Twelve scalars need far less than 4 KiB. Reject hostile metadata before JSON allocation.
const MAX_SETTINGS_BYTES: usize = 4096;

pub(crate) fn read(packet: &str) -> Option<PrintSettings> {
    if packet.len() > craft_crs::MAX_XMP_BYTES {
        return None;
    }
    let parsed = parse_xmp_with(packet, &[NS]).ok()?;
    let text = parsed.values.get(KEY)?.text()?;
    if text.len() > MAX_SETTINGS_BYTES {
        return None;
    }
    let record: serde_json::Value = serde_json::from_str(text).ok()?;
    if record.get("version")?.as_u64()? != 1 {
        return None;
    }
    let settings: PrintSettings = serde_json::from_value(record.get("settings")?.clone()).ok()?;
    settings.is_valid().then_some(settings)
}

pub(crate) fn write<'a>(packet: Option<&'a str>, settings: Option<PrintSettings>) -> Result<Option<Cow<'a, str>>, crate::IoError> {
    let unsupported = |message: String| crate::IoError::Unsupported(format!("Print settings metadata: {message}"));
    // An unrecognized future record stays opaque. Removing a known record deliberately
    // clears it, so a reset cannot revive a previous value when the PSD opens again.
    if settings.is_none() && packet.is_none_or(|packet| read(packet).is_none()) {
        return Ok(packet.map(Cow::Borrowed));
    }
    if settings.is_some_and(|settings| !settings.is_valid()) {
        return Err(unsupported("position, scale or bleed is invalid".into()));
    }
    // Print metadata is optional. If the existing packet cannot be safely edited,
    // keep it unchanged rather than refusing to save the document.
    if let Some(packet) = packet.filter(|packet| packet.len() > craft_crs::MAX_XMP_BYTES) {
        return Ok(Some(Cow::Borrowed(packet)));
    }
    let record = settings
        .map(|settings| serde_json::to_string(&serde_json::json!({"version": 1, "settings": settings})))
        .transpose()
        .map_err(|error| unsupported(error.to_string()))?;
    if record.as_ref().is_some_and(|record| record.len() > MAX_SETTINGS_BYTES) {
        return Err(unsupported("the settings record is too large".into()));
    }
    let properties: Vec<(&str, &str)> = record.as_deref().map(|text| vec![("SettingsV1", text)]).unwrap_or_default();
    let fresh = write_xmp_with(&Metadata::default(), &XmpWrite { toolkit: "PhotoCraft", namespace: Some(NS), properties: &properties });
    let merged = match packet {
        None => fresh,
        Some(packet) => match merge_xmp(packet, &fresh, MergeRules { owned: &[KEY], namespaces: &[NS], ..Default::default() }) {
            Ok(merged) if merged.len() <= craft_crs::MAX_XMP_BYTES => merged,
            _ => return Ok(Some(Cow::Borrowed(packet))),
        },
    };
    if merged.len() > craft_crs::MAX_XMP_BYTES {
        return Err(unsupported("the merged XMP packet is too large".into()));
    }
    Ok(Some(Cow::Owned(merged)))
}

#[cfg(test)]
#[path = "print_settings_xmp/tests.rs"]
mod tests;
