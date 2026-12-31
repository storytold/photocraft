//! The save-format catalogue and its persistent enabled and disabled orders.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::cmds::bad;
use super::{Result, Session, Value, json};

pub const COMMAND: &str = "edit.customizeSaveFormats";

/// File › Save As formats: (filter name, extensions). PSD, PSB and PhotoCraft's own format, which
/// keep the most of a document, then the rest by name, so a long list stays easy to search. The
/// filter matching the suggested name's extension comes first, so a .pcraft document saves as
/// .pcraft by default and everything else keeps defaulting to PSD. The PSD type takes `.psb` too:
/// Windows adds the selected type's extension to a name whose extension isn't one of the type's,
/// so `art.psb` typed under the PSD type would come back as `art.psb.psd`.
pub const SAVE_FILTERS: &[(&str, &[&str])] = &[
    ("PSD Document", &["psd", "psb"]),
    ("PSB Large Document", &["psb"]),
    ("PhotoCraft", &["pcraft"]),
    ("Amiga IFF", &["iff"]),
    ("BMP", &["bmp", "dib"]),
    ("Cineon", &["cin"]),
    // Game and 3D textures; DDS Options asks for the compression and mipmaps (#1327).
    ("DDS", &["dds"]),
    ("DPX", &["dpx"]),
    ("FITS", &["fits", "fit"]),
    ("GIF", &["gif"]),
    // BMP and GIF are also in Photoshop's Save As list; ICO is PhotoCraft's own (#4357): up to
    // 256×256, with alpha.
    ("ICO", &["ico"]),
    ("JPEG", &["jpg", "jpeg"]),
    ("JPEG XL", &["jxl"]),
    // The encoder picks P5, P6, P7 or PFM from the image, not from the name, so only the neutral
    // .pnm is offered: a .pbm or .pgm name would hold pixmap data (CodeRabbit on #9775).
    ("Netpbm", &["pnm"]),
    ("OpenEXR", &["exr"]),
    ("OpenRaster", &["ora"]),
    ("PDF", &["pdf"]),
    // Headerless raw pixels: only Save a Copy offers and writes it (#31049).
    ("Photoshop Raw", &["raw"]),
    ("PNG", &["png"]),
    ("Radiance HDR", &["hdr"]),
    ("Targa", &["tga"]),
    ("TIFF", &["tif", "tiff"]),
    ("WebP", &["webp"]),
];

/// The first extension of each filter is its stable ID. The remaining extensions are native chooser aliases.
pub fn name(id: &str) -> Option<&'static str> {
    SAVE_FILTERS.iter().find(|(_, extensions)| extensions[0] == id).map(|(name, _)| *name)
}

pub fn required(id: &str) -> bool {
    matches!(id, "psd" | "psb")
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "StoredOrders")]
pub struct SaveFormats {
    pub enabled: Vec<String>,
    pub disabled: Vec<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct StoredOrders {
    enabled: Vec<String>,
    disabled: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Orders {
    enabled: Vec<String>,
    disabled: Vec<String>,
}

pub(super) fn validate_input_shape(value: &Value) -> std::result::Result<(), String> {
    serde_json::from_value::<Orders>(value.clone()).map(|_| ()).map_err(|error| error.to_string())
}

impl From<StoredOrders> for SaveFormats {
    fn from(StoredOrders { enabled, disabled }: StoredOrders) -> Self {
        Orders { enabled, disabled }.into()
    }
}

impl Orders {
    fn validate(self) -> std::result::Result<SaveFormats, String> {
        let Self { enabled, disabled } = self;
        if disabled.iter().any(|id| required(id)) {
            return Err("PSD and PSB cannot be disabled".into());
        }
        let mut seen = HashSet::new();
        for id in enabled.iter().chain(&disabled) {
            if name(id).is_none() {
                return Err(format!("Unknown save format: {id}"));
            }
            if !seen.insert(id) {
                return Err(format!("Save format appears more than once: {id}"));
            }
        }
        if seen.len() != SAVE_FILTERS.len() {
            return Err("Both lists together must include every save format".into());
        }
        Ok(SaveFormats { enabled, disabled })
    }
}

impl From<Orders> for SaveFormats {
    fn from(Orders { mut enabled, mut disabled }: Orders) -> Self {
        // Old or newer preferences can name a different catalogue. Keep each known format at most once
        // and offer formats added since the file was saved without disturbing the saved relative orders.
        let mut seen = HashSet::new();
        enabled.retain(|id| name(id).is_some() && seen.insert(id.clone()));
        disabled.retain(|id| !required(id) && name(id).is_some() && seen.insert(id.clone()));
        enabled.extend(Self::default().enabled.into_iter().filter(|id| seen.insert(id.clone())));
        Self { enabled, disabled }
    }
}

impl Default for SaveFormats {
    fn default() -> Self {
        Self { enabled: SAVE_FILTERS.iter().map(|(_, extensions)| extensions[0].to_string()).collect(), disabled: Vec::new() }
    }
}

pub(super) fn command(session: &mut Session, params: &Value) -> Result<Value> {
    if params.as_object().is_some_and(|params| params.is_empty() || (params.len() == 1 && params.get("list") == Some(&Value::Bool(true)))) {
        return Ok(json!(session.prefs().save_formats));
    }
    let orders: Orders = serde_json::from_value(params.clone()).map_err(|err| bad(COMMAND, err.to_string()))?;
    let formats = orders.validate().map_err(|err| bad(COMMAND, err))?;
    let reply = json!(&formats);
    session.prefs.edit(|prefs| prefs.save_formats = formats);
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prefs::{Preferences, SavedPrefs};

    #[test]
    fn stored_orders_preserve_known_formats_when_new_fields_are_present() {
        let saved = json!({"saveFormats": {"enabled": ["gif", "psd"], "disabled": ["jpg"], "futureField": true}});
        let loaded: SavedPrefs = serde_json::from_value(saved).unwrap();
        let loaded = loaded.prefs.save_formats;
        assert_eq!(&loaded.enabled[..2], ["gif", "psd"]);
        assert_eq!(loaded.disabled, ["jpg"]);
        assert!(loaded.enabled.iter().any(|id| id == "psb"));
    }

    #[test]
    fn stored_orders_accept_missing_lists_and_keep_the_list_that_exists() {
        let saved: SavedPrefs = serde_json::from_value(json!({"saveFormats": {"enabled": ["gif", "psd"]}})).unwrap();
        let enabled_only = saved.prefs.save_formats;
        assert_eq!(&enabled_only.enabled[..2], ["gif", "psd"]);
        assert!(enabled_only.disabled.is_empty());

        let saved: SavedPrefs = serde_json::from_value(json!({"saveFormats": {"disabled": ["jpg", "gif"]}})).unwrap();
        let disabled_only = saved.prefs.save_formats;
        assert_eq!(disabled_only.disabled, ["jpg", "gif"]);
        assert!(!disabled_only.enabled.iter().any(|id| id == "jpg" || id == "gif"));
        assert!(disabled_only.enabled.iter().any(|id| id == "psd"));
    }

    #[test]
    fn setting_save_formats_rejects_missing_or_unknown_fields() {
        let mut prefs = Preferences::default();
        let original = prefs.save_formats.clone();
        assert!(prefs.set("saveFormats", json!({"enabled": ["psd"]})).is_err());
        assert!(prefs.set("saveFormats", json!({"enabled": [], "disabled": [], "futureField": true})).is_err());
        assert_eq!(prefs.save_formats, original);
    }
}
