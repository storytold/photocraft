//! The session's LUT library, a session slot of this crate (see `slots`). `None` in headless, test
//! and web sessions; the desktop app attaches one at start-up.

use super::LutLibrary;
use crate::Session;

/// Read and attach the session's LUT library.
pub trait LutLibraryExt {
    /// The attached library, if any.
    fn lut_library(&self) -> Option<&LutLibrary>;
    /// The attached library, to change it.
    fn lut_library_mut(&mut self) -> Option<&mut LutLibrary>;
    /// Attach `lib` (or detach with `None`). Returns false when this session has no slot for it
    /// (it was made before the engine was installed).
    fn set_lut_library(&mut self, lib: Option<LutLibrary>) -> bool;
}

impl LutLibraryExt for Session {
    fn lut_library(&self) -> Option<&LutLibrary> {
        self.slot::<Option<LutLibrary>>().ok()?.as_ref()
    }
    fn lut_library_mut(&mut self) -> Option<&mut LutLibrary> {
        self.slot_mut::<Option<LutLibrary>>().ok()?.as_mut()
    }
    fn set_lut_library(&mut self, lib: Option<LutLibrary>) -> bool {
        match self.slot_mut::<Option<LutLibrary>>() {
            Ok(slot) => {
                *slot = lib;
                true
            }
            Err(_) => false,
        }
    }
}
