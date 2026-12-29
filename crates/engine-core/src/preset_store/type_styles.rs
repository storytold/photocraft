//! The set Type › Save Default Type Styles keeps (`type-styles.json`, #28284). Unlike the presets it is
//! not held in the session: Save writes it at once and Load reads the file as it is at that moment.

use photocraft_doc::TextStyles;
use photocraft_doc::text_styles::{CharacterStyleDef, ParagraphStyleDef};
use serde::{Deserialize, Serialize};

use super::{PresetStore, PresetStoreExt};
use crate::Session;

/// The saved default type styles.
pub const TYPE_STYLES_FILE: &str = "type-styles.json";
/// Largest saved set written or read.
pub const MAX_TYPE_STYLES_BYTES: u64 = 16 << 20;
/// Most styles of one kind in the saved set. Adding styles to a document takes time quadratic in their number.
pub const MAX_TYPE_STYLES: usize = 10_000;

pub(super) const FORMAT: &str = "photocraft-default-type-styles";

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct StylesFile {
    pub format: String,
    pub version: u32,
    pub character: Vec<CharacterStyleDef>,
    pub paragraph: Vec<ParagraphStyleDef>,
}

pub(super) fn parse_file(bytes: &[u8]) -> Result<StylesFile, String> {
    let file: StylesFile = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if file.format != FORMAT {
        return Err("not a file of default type styles".into());
    }
    if file.version != 1 {
        return Err(format!("unsupported version {}", file.version));
    }
    let most = file.character.len().max(file.paragraph.len());
    if most > MAX_TYPE_STYLES {
        return Err(format!("{most} styles of one kind (limit {MAX_TYPE_STYLES})"));
    }
    Ok(file)
}

pub(super) fn encode_file(file: &StylesFile) -> Result<Vec<u8>, String> {
    let bytes = serde_json::to_vec(file).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_TYPE_STYLES_BYTES {
        return Err(format!("the styles take more than {} MB", MAX_TYPE_STYLES_BYTES >> 20));
    }
    // A set that Load would refuse must not replace one it takes.
    parse_file(&bytes)?;
    Ok(bytes)
}

fn decode(bytes: &[u8]) -> Result<TextStyles, String> {
    let file = parse_file(bytes)?;
    Ok(TextStyles { character: file.character, paragraph: file.paragraph, ..Default::default() })
}

/// Default type styles saved before the store finished loading replace the file. A failed write is the warning
/// returned, and the session keeps the set.
pub(super) fn write_kept_in_memory(s: &mut Session) -> Option<String> {
    let written = s.preset_store()?.write_type_styles(s.default_type_styles.as_ref()?);
    if written.is_ok() {
        s.default_type_styles = None;
    }
    written.err().map(|e| format!("Couldn't save the default type styles: {e}"))
}

impl PresetStore {
    /// Replaces the saved set. On an error the set saved before is still there.
    pub fn write_type_styles(&self, styles: &TextStyles) -> Result<(), String> {
        let file = StylesFile { format: FORMAT.into(), version: 1, character: styles.character.clone(), paragraph: styles.paragraph.clone() };
        let bytes = encode_file(&file)?;
        self.backend.write(TYPE_STYLES_FILE, &bytes)
    }

    /// The saved set as it is on disk now; a missing file is an empty set.
    pub fn read_type_styles(&self) -> Result<TextStyles, String> {
        match self.backend.read(TYPE_STYLES_FILE, MAX_TYPE_STYLES_BYTES) {
            Ok(bytes) => decode(&bytes).map_err(|e| format!("{TYPE_STYLES_FILE}: {e}")),
            // The wording every backend has for a missing file. `missing_file` also takes other system errors for one.
            Err(e) if e == format!("{TYPE_STYLES_FILE}: not found") => Ok(TextStyles::default()),
            Err(e) => Err(e),
        }
    }
}
