//! The Adjustments panel's preset library (`adjustment-presets.json`, #27438): the built-in presets with the user's
//! own presets, groups, renames and deletions. A missing file is the built-ins alone. A file that can't be read
//! whole is left on disk as it is, the built-ins are shown, and it is never written that session.

use super::{PresetBackend, PresetStore, PresetStoreExt, missing_file};
use crate::Session;
use crate::cmd::adjustment_presets_cmds::{AdjustmentLibrary, decode_file, encode_file};

/// The Adjustments panel's preset library.
pub const ADJUSTMENT_PRESETS_FILE: &str = "adjustment-presets.json";
/// How a failed write of the library is warned.
const WRITE_FAILED: &str = "Couldn't save adjustment presets: ";
/// Largest library written or read (pictures included).
pub const MAX_ADJUSTMENT_PRESETS_BYTES: u64 = 16 << 20;

/// The stored library, `Ok(None)` when there is none; `Err` is the warning for a file that could not be read.
pub(super) fn load(backend: &dyn PresetBackend) -> Result<Option<AdjustmentLibrary>, String> {
    let bytes = match backend.read(ADJUSTMENT_PRESETS_FILE, MAX_ADJUSTMENT_PRESETS_BYTES) {
        Ok(bytes) => bytes,
        Err(e) if missing_file(&e) => return Ok(None),
        Err(e) => return Err(format!("adjustment presets: {ADJUSTMENT_PRESETS_FILE} skipped: {e}")),
    };
    decode_file(&bytes).map(Some).map_err(|e| format!("adjustment presets: {ADJUSTMENT_PRESETS_FILE} skipped, your own adjustment presets are not shown: {e}"))
}

/// Puts the stored library in the session, with the changes made before the store was attached made again on it.
/// Only those make the next sync write the file. Returns the warning for changes that could not be made again.
pub(super) fn attach(s: &mut Session, stored: Option<AdjustmentLibrary>) -> Option<String> {
    let library = crate::cmd::adjustment_presets_cmds::library_mut(s);
    let (changed, lost) = library.attach(stored);
    let rev = library.revision();
    if let Some(st) = s.preset_store_mut()
        && !changed
    {
        st.adjustment_rev = rev;
    }
    (lost > 0).then(|| {
        format!("adjustment presets: {lost} of the changes made while the presets were loading could not be kept: the stored presets are full, or what they changed is gone")
    })
}

impl PresetStore {
    /// Writes the library when it changed since the last load or write. A file that failed to load is never written:
    /// the change is warned once and kept for this session only. A library too large or not readable back is warned
    /// and not tried again until it changes; an I/O error is warned and tried again at the next command.
    pub fn sync_adjustment_presets(&mut self, library: &AdjustmentLibrary) {
        let rev = library.revision();
        if self.adjustment_rev == rev {
            return;
        }
        if self.adjustment_skipped {
            self.adjustment_rev = rev;
            if !std::mem::replace(&mut self.adjustment_warned, true) {
                self.warnings.push(format!(
                    "Couldn't save adjustment presets: {ADJUSTMENT_PRESETS_FILE} could not be read, so it was left unchanged; changes last until PhotoCraft quits"
                ));
            }
            return;
        }
        // A write that failed is tried again with the bytes it had, not with the library encoded and checked again.
        let retry = self.adjustment_failed.take().filter(|(failed, _)| *failed == rev);
        let bytes = match retry {
            Some((_, bytes)) => Ok(bytes),
            None => encode_file(library).and_then(|bytes| {
                if bytes.len() as u64 > MAX_ADJUSTMENT_PRESETS_BYTES {
                    return Err(format!("the presets take more than {} MB", MAX_ADJUSTMENT_PRESETS_BYTES >> 20));
                }
                // A library a later load would refuse must not replace one it takes.
                decode_file(&bytes)?;
                Ok(bytes)
            }),
        };
        let bytes = match bytes {
            Ok(bytes) => bytes,
            Err(e) => {
                self.adjustment_rev = rev;
                self.warnings.push(format!("Couldn't save adjustment presets: {e}"));
                return;
            }
        };
        // A failed write is tried again at each command, and warned once until a write succeeds.
        match self.backend.write(ADJUSTMENT_PRESETS_FILE, &bytes) {
            Ok(()) => {
                self.adjustment_rev = rev;
                self.sync_warned.retain(|warned| !warned.starts_with(WRITE_FAILED));
            }
            Err(e) => {
                self.adjustment_failed = Some((rev, bytes));
                let message = format!("{WRITE_FAILED}{e}");
                if self.sync_warned.insert(message.clone()) {
                    self.warnings.push(message);
                }
            }
        }
    }

    /// `adjustment-presets.json` exists but could not be read: it is left as it is and never written.
    pub fn adjustment_presets_load_failed(&self) -> bool {
        self.adjustment_skipped
    }
}
