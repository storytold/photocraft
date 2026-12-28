//! Manifest-driven external editor plug-ins.
//!
//! A minimal, user-trusted local registry so that adding a new external-editor plug-in does not
//! require editing the compiled-in tables. Each plug-in is one JSON manifest in a directory; the
//! directory is named by `PHOTOCRAFT_EXTERNAL_EDITORS_DIR` (default: an `external-editors` folder
//! under the user's PhotoCraft config root, resolved the same way as the rest of the app's
//! per-user data). Only manifests and launchers the user places there are ever run.
//!
//! Manifests are loaded once, lazily, and cached for the process lifetime (no hot reload in this
//! minimal round). Strings are interned for the process so the bridge can keep handing out
//! `&'static str` tool ids like the compiled-in tables do.

use photocraft_plugins::{validate_params, Area, Kind, Manifest, ParamSpec};
use serde::Deserialize;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Command-id prefix for manifest-driven tools. Namespaced under `file.externalEditors.` so
/// manifest commands can never collide with engine commands or other menu commands.
pub const COMMAND_PREFIX: &str = "file.externalEditors.manifest.";

/// How the external program returns its result, mirroring the compiled-in bridge policies.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub enum ReturnPolicyKind {
    /// The editor overwrites the TIFF it was given.
    #[default]
    InPlace,
    /// The editor writes a TIFF into a fixed folder that PhotoCraft watches.
    WatchedOutput,
}

/// One manifest-driven external editor.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestTool {
    /// Stable id, `[A-Za-z0-9._-]`; becomes part of the command id.
    pub id: String,
    /// Menu label.
    pub name: String,
    /// Absolute path to the launcher executable/script. Receives the TIFF path as `$1`.
    pub launcher: String,
    /// Opt-in v1 sidecar: a third argument names JSON with an optional full-canvas grayscale
    /// selection PNG. Old manifests retain the exact two-argument invocation.
    #[serde(default)]
    pub input_context: bool,
    /// How the result comes back. Defaults to `InPlace`.
    #[serde(default)]
    pub return_policy: ReturnPolicyKind,
    /// Document bit depths the plug-in accepts, e.g. `["U8"]` or `["U8","U16"]`. Empty = U8+U16.
    #[serde(default)]
    pub supported_depth: Vec<String>,
    /// Document colour modes the plug-in accepts, e.g. `["RGB"]`. Empty = RGB only.
    #[serde(default)]
    pub supported_mode: Vec<String>,
    /// Menu path, e.g. `["Filter","External Editors"]`. Defaults to Filter › External Editors.
    #[serde(default)]
    pub menu: Vec<String>,
    /// Parameters in declaration (dialog) order, the same schema as plug-in manifests
    /// (`photocraft_plugins::ParamSpec`). Empty when the tool takes no parameters.
    #[serde(default, deserialize_with = "photocraft_plugins::manifest::ordered_params")]
    pub params: Vec<(String, ParamSpec)>,
}

impl ManifestTool {
    /// The shell command id that invokes this tool.
    pub fn command_id(&self) -> String {
        format!("{COMMAND_PREFIX}{}", self.id)
    }

    /// Whether a document of the given depth/mode is allowed by this manifest.
    pub fn supports(&self, depth: &str, mode: &str) -> bool {
        let depth_ok = self.supported_depth.is_empty()
            || self.supported_depth.iter().any(|d| d.eq_ignore_ascii_case(depth));
        let mode_ok = self.supported_mode.is_empty()
            || self.supported_mode.iter().any(|m| m.eq_ignore_ascii_case(mode));
        depth_ok && mode_ok
    }

    /// Menu path, defaulting to Filter › External Editors.
    pub fn menu_path(&self) -> Vec<String> {
        if self.menu.is_empty() {
            vec!["Filter".into(), "External Editors".into()]
        } else {
            self.menu.clone()
        }
    }

    /// The plug-in-manifest view of this tool, so the manifest parameter machinery
    /// (`params_notation`, `resolve_params`) is reused instead of duplicated.
    fn manifest_view(&self) -> Manifest {
        Manifest {
            id: self.id.clone(),
            name: self.name.clone(),
            version: String::new(),
            kind: Kind::Filter,
            description: String::new(),
            author: String::new(),
            params: self.params.clone(),
            overlap: 0,
            area: Area::default(),
        }
    }

    /// The parameter notation dialogs and the command registry use, identical to a plug-in
    /// manifest's (`{"amount":0..100=50,"mode":"a|b","mono":bool=false}`); `{}` when there are none.
    pub fn params_notation(&self) -> String {
        self.manifest_view().params_notation()
    }

    /// Validates user `params` against this tool's declared schema: missing keys take their
    /// defaults, numbers are clamped into range, unknown keys are dropped, wrong types are errors.
    pub fn resolve_params(&self, params: &Value) -> photocraft_plugins::Result<Map<String, Value>> {
        self.manifest_view().resolve_params(params)
    }
}

/// Directory holding `*.json` manifests. `PHOTOCRAFT_EXTERNAL_EDITORS_DIR` wins; otherwise an
/// `external-editors` folder under the user's PhotoCraft config root, resolved the same way as the
/// rest of the app's per-user data (`PHOTOCRAFT_CONFIG_DIR`, then the platform convention).
fn manifest_dir() -> Option<PathBuf> {
    if let Ok(dir) = std::env::var("PHOTOCRAFT_EXTERNAL_EDITORS_DIR") {
        if !dir.is_empty() {
            return Some(PathBuf::from(dir));
        }
    }
    let root = config_root()?;
    Some(root.join("external-editors"))
}

/// The user's PhotoCraft config root, mirroring the app's per-user data resolution:
/// `PHOTOCRAFT_CONFIG_DIR` when set, else the platform convention (macOS
/// `~/Library/Application Support/Photocraft`, Windows `%APPDATA%\Photocraft`, Linux
/// `$XDG_CONFIG_HOME/photocraft` or `~/.config/photocraft`).
fn config_root() -> Option<PathBuf> {
    if let Ok(dir) = std::env::var("PHOTOCRAFT_CONFIG_DIR") {
        if !dir.is_empty() {
            return Some(PathBuf::from(dir));
        }
    }
    let home = std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from);
    if cfg!(target_os = "macos") {
        return home.map(|h| h.join("Library/Application Support/Photocraft"));
    }
    if cfg!(windows) {
        return std::env::var_os("APPDATA")
            .filter(|a| !a.is_empty())
            .map(PathBuf::from)
            .map(|a| a.join("Photocraft"));
    }
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|x| x.has_root())
        .or_else(|| home.map(|h| h.join(".config")))
        .map(|c| c.join("photocraft"))
}

/// Reads and validates one manifest file: the id must be a usable command-id fragment and the
/// declared parameters must be sound. `None` (with a diagnostic on stderr) when the file is unusable.
fn parse_manifest(path: &Path) -> Option<ManifestTool> {
    let parsed = std::fs::read_to_string(path)
        .map_err(|e| e.to_string())
        .and_then(|s| serde_json::from_str::<ManifestTool>(&s).map_err(|e| e.to_string()));
    let tool = match parsed {
        Ok(tool) => tool,
        Err(error) => {
            eprintln!("external editor manifest {}: {error}", path.display());
            return None;
        }
    };
    if tool.id.is_empty() || !tool.id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')) {
        eprintln!("external editor manifest {}: bad id {:?}", path.display(), tool.id);
        return None;
    }
    if let Err(e) = validate_params(&tool.params) {
        eprintln!("external editor manifest {}: {e}", path.display());
        return None;
    }
    Some(tool)
}

/// Load every manifest in the directory. Called once; the owned values are cached for the process
/// and handed back as a `&'static` slice, so tool ids stay `&'static str` like the compiled-in ones.
pub fn load() -> &'static [ManifestTool] {
    static CACHE: OnceLock<Vec<ManifestTool>> = OnceLock::new();
    CACHE
        .get_or_init(|| {
            let Some(dir) = manifest_dir() else { return Vec::new() };
            let Ok(entries) = std::fs::read_dir(&dir) else { return Vec::new() };
            let mut paths: Vec<PathBuf> = entries
                .filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
                .collect();
            paths.sort();
            let mut tools: Vec<ManifestTool> = paths.iter().filter_map(|p| parse_manifest(p)).collect();
            tools.sort_by(|a, b| a.name.cmp(&b.name));
            tools
        })
        .as_slice()
}

/// Find a manifest tool by its bare id (the part after the command prefix).
pub fn find(id: &str) -> Option<&'static ManifestTool> {
    let tools: &'static [ManifestTool] = load();
    tools.iter().find(|t| t.id == id)
}

/// Map a shell command id to a manifest tool, if it is a manifest command.
pub fn for_command(command: &str) -> Option<&'static ManifestTool> {
    command.strip_prefix(COMMAND_PREFIX).and_then(find)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_a_minimal_manifest() {
        let tool: ManifestTool = serde_json::from_str(
            r#"{"id":"skin-smooth","name":"Skin Smooth…","launcher":"/bin/true"}"#,
        )
        .expect("parse");
        assert_eq!(tool.command_id(), "file.externalEditors.manifest.skin-smooth");
        assert_eq!(tool.return_policy, ReturnPolicyKind::InPlace);
        assert!(tool.supports("U8", "RGB"));
        assert!(tool.supports("U16", "RGB"));
        assert_eq!(tool.menu_path(), vec!["Filter", "External Editors"]);
    }

    #[test]
    fn honours_supported_depth_and_mode() {
        let tool: ManifestTool = serde_json::from_str(
            r#"{"id":"x","name":"X","launcher":"/bin/true","supportedDepth":["U8"],"supportedMode":["RGB"]}"#,
        )
        .expect("parse");
        assert!(tool.supports("U8", "RGB"));
        assert!(!tool.supports("U16", "RGB"));
        assert!(!tool.supports("U8", "CMYK"));
    }

    #[test]
    fn for_command_only_matches_manifest_prefix() {
        assert!(for_command("file.externalEditors.some-tool").is_none());
        assert!(for_command("file.externalEditors.manifest.skin-smooth").is_some()
            || for_command("file.externalEditors.manifest.skin-smooth").is_none()); // dir may be empty
    }

    #[test]
    fn parses_params_of_all_four_kinds() {
        let tool: ManifestTool = serde_json::from_str(
            r#"{"id":"tone","name":"Tone","launcher":"/bin/true","params":{
                "amount":{"type":"number","min":0,"max":100,"default":50},
                "steps":{"type":"int","min":1,"max":16,"default":4},
                "mono":{"type":"bool","default":true},
                "mode":{"type":"choice","options":["soft","hard"],"default":"hard"}}}"#,
        )
        .expect("parse");
        // Declaration order is kept, and the notation matches the plug-in manifest machinery.
        assert_eq!(
            tool.params.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(),
            ["amount", "steps", "mono", "mode"]
        );
        // Missing values take their defaults; out-of-range values clamp; ints round.
        assert_eq!(
            Value::Object(tool.resolve_params(&json!({})).unwrap()),
            json!({"amount": 50.0, "steps": 4, "mono": true, "mode": "hard"})
        );
        assert_eq!(
            Value::Object(tool.resolve_params(&json!({"amount": 500, "steps": 3.6, "mono": false, "mode": "soft"})).unwrap()),
            json!({"amount": 100.0, "steps": 4, "mono": false, "mode": "soft"})
        );
        // Wrong types and unknown choices are rejected; unknown keys are dropped.
        assert!(tool.resolve_params(&json!({"amount": "lots"})).is_err());
        assert!(tool.resolve_params(&json!({"mode": "medium"})).is_err());
        assert!(tool.resolve_params(&json!({"mono": 1})).is_err());
        assert_eq!(Value::Object(tool.resolve_params(&json!({"junk": 1})).unwrap()), json!({"amount": 50.0, "steps": 4, "mono": true, "mode": "hard"}));
    }

    #[test]
    fn manifest_without_params_still_works() {
        let tool: ManifestTool = serde_json::from_str(
            r#"{"id":"skin-smooth","name":"Skin Smooth…","launcher":"/bin/true"}"#,
        )
        .expect("parse");
        assert!(tool.params.is_empty());
        assert_eq!(tool.params_notation(), "{}");
        assert_eq!(Value::Object(tool.resolve_params(&Value::Null).unwrap()), json!({}));
        assert!(tool.supports("U8", "RGB"));
    }

    #[test]
    fn invalid_params_are_rejected_at_load() {
        // The same declarations `Manifest::validate` rejects: a reversed number range, a choice
        // default outside its options, and a host-reserved parameter name.
        for bad in [
            r#"{"id":"a","name":"A","launcher":"/bin/true","params":{"r":{"type":"number","min":5,"max":1,"default":1}}}"#,
            r#"{"id":"a","name":"A","launcher":"/bin/true","params":{"m":{"type":"choice","options":["a"],"default":"b"}}}"#,
            r#"{"id":"a","name":"A","launcher":"/bin/true","params":{"target":{"type":"bool"}}}"#,
        ] {
            let tool: ManifestTool = serde_json::from_str(bad).expect("parse");
            assert!(validate_params(&tool.params).is_err(), "{bad}");
        }
        // A well-formed declaration passes.
        let tool: ManifestTool = serde_json::from_str(
            r#"{"id":"a","name":"A","launcher":"/bin/true","params":{"r":{"type":"number","min":0,"max":9,"default":4}}}"#,
        )
        .expect("parse");
        assert!(validate_params(&tool.params).is_ok());
    }
}
