use super::{OsClipSignature, PhotocraftApp};

/// The OS clipboard bitmap one paste read: its pixels and the signature of that read.
pub(crate) struct OsBitmap {
    /// The width in pixels.
    width: u32,
    /// The height in pixels.
    height: u32,
    /// The RGBA8 pixels, row major.
    bytes: Vec<u8>,
    /// The signature of these pixels.
    signature: u64,
}

/// What an SVG import read: whether it installed a clip, the error that stopped it, and the
/// OS bitmap it read on the way.
pub(crate) struct SvgImport {
    /// Whether the SVG bytes replaced the session clipboard.
    pub(crate) imported: bool,
    /// Why the SVG could not be read, if it could not.
    pub(crate) error: Option<String>,
    /// The OS bitmap read before the SVG: the pixel import that may follow reuses it, so one
    /// paste reads the OS clipboard once.
    pub(crate) bitmap: Option<OsBitmap>,
}

pub(crate) fn clip_signature(w: u32, h: u32, px: &[u8]) -> u64 {
    // Every byte counts: the old step_by(997) sampling could miss a change entirely in a small
    // image (a 3×2 clip samples one byte), and the freshness guard would then call a genuinely
    // newer OS clipboard image unchanged.
    let mut sig = (w as u64) << 32 | h as u64;
    for &b in px {
        sig = (sig ^ u64::from(b)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
    sig
}

impl PhotocraftApp {
    /// Read the OS clipboard bitmap once: its pixels and the signature of that read. `Ok(None)`
    /// when the clipboard holds no image or a malformed one; `Err` when it could not be read at
    /// all — a failed read says nothing about the contents.
    fn read_os_bitmap(&mut self) -> Result<Option<OsBitmap>, String> {
        let Some(get) = self.services.clipboard_get_image.as_mut() else { return Ok(None) };
        let image = get()?;
        let Some((w, h, bytes)) = image else { return Ok(None) };
        // Malformed dimensions are rejected with checked arithmetic, never an overflowing
        // multiply on input-derived numbers; beyond-i32 sizes would wrap the cast to Rect.
        let rgba = u64::from(w).checked_mul(u64::from(h)).and_then(|n| n.checked_mul(4));
        if !(w > 0 && h > 0 && w <= i32::MAX as u32 && h <= i32::MAX as u32 && rgba == Some(bytes.len() as u64)) {
            return Ok(None);
        }
        Ok(Some(OsBitmap { width: w, height: h, signature: clip_signature(w, h, &bytes), bytes }))
    }

    /// Capture SVG and its raster mirror together; failures leave the previous copy intact.
    /// The OS bitmap read before the SVG comes back with the result: a paste that continues
    /// with the pixels reuses that read instead of reading the clipboard a second time.
    pub(super) fn import_os_svg_clipboard(&mut self) -> SvgImport {
        // One bitmap read and hash before the SVG: a bitmap changed afterwards keeps a different
        // signature for the next paste, without a second pair of OS reads.
        let bitmap = self.read_os_bitmap().ok().flatten();
        let signature = bitmap.as_ref().map(|bitmap| bitmap.signature);
        let Some(get) = self.services.clipboard_get_svg.as_mut() else {
            return SvgImport { imported: false, error: None, bitmap };
        };
        let source = match get() {
            Ok(source) => source,
            Err(_) if self.clip_unmirrored && !self.clip_external && self.session.clipboard.is_some() => {
                return SvgImport { imported: false, error: None, bitmap };
            }
            Err(error) => {
                self.ui.status = error.clone();
                self.ui.status_error = true;
                return SvgImport { imported: false, error: Some(error), bitmap };
            }
        };
        let Some(source) = source else {
            self.os_clip_svg = None;
            // Bitmap equality cannot prove that an earlier external vector source is current.
            if self.clip_external && self.session.clipboard.as_ref().is_some_and(|clip| clip.svg.is_some()) {
                *self.session.clipboard = None;
                self.os_clip_sig = None;
                self.clip_external = false;
                self.clip_unmirrored = true;
            }
            return SvgImport { imported: false, error: None, bitmap };
        };
        // Already imported, or a newer internal copy (pixels or a path component): either
        // stays until the external bytes change. A raster mirror an ordinary paste took of
        // these bytes is not their vectors. `false` (nothing imported) lets Paste As pixels
        // fall through to the bitmap import: the OS clipboard can hold both, and the bitmap
        // may have changed even while these bytes did not.
        let holds_vectors_or_newer =
            self.session.clipboard.as_ref().is_some_and(|clip| clip.svg.is_some() || !self.clip_external) || self.session.path_clipboard.is_some();
        if self.os_clip_svg.as_deref().is_some_and(|old| old == &source) && holds_vectors_or_newer {
            return SvgImport { imported: false, error: None, bitmap };
        }
        let clip = match photocraft_engine::edit_cmds::clip_from_svg(&source) {
            Ok(clip) => clip,
            Err(error) => {
                let error = error.to_string();
                self.ui.status = error.clone();
                self.ui.status_error = true;
                return SvgImport { imported: false, error: Some(error), bitmap };
            }
        };
        // The freshness guard orders OS bitmaps by `os_clip_sig`: record the bitmap read before
        // the SVG so a later Paste As pixels recognizes an unchanged clipboard bitmap instead of
        // importing it over a newer path clip. Unknown cannot collide with a valid OS bitmap and
        // still counts as a baseline beside a path clip.
        self.os_clip_sig = Some(signature.map_or(OsClipSignature::Unknown, OsClipSignature::Bitmap));
        self.os_clip_svg = clip.svg.clone();
        // One clipboard: an imported SVG replaces a path clip, like any installed clip.
        self.session.path_clipboard = None;
        *self.session.clipboard = Some(clip);
        self.clip_external = true;
        self.clip_unmirrored = false;
        SvgImport { imported: true, error: None, bitmap }
    }

    /// The SVG bytes on the OS clipboard right now, read on an explicit paste without importing
    /// them; `None` when there is no SVG service or the read fails (nothing is known then).
    fn os_svg_now(&mut self) -> Option<Option<std::sync::Arc<Vec<u8>>>> {
        let get = self.services.clipboard_get_svg.as_mut()?;
        get().ok().map(|source| source.map(std::sync::Arc::new))
    }

    /// Mirror the session clipboard onto the OS clipboard (RGBA8).
    pub(super) fn export_os_clipboard(&mut self) {
        self.clip_unmirrored = true;
        if !self.session.prefs().general.export_clipboard {
            return;
        }
        let (Some(set), Some(clip)) = (self.services.clipboard_set_image.as_mut(), self.session.clipboard.as_ref()) else { return };
        let b = clip.bounds;
        if b.is_empty() {
            return;
        }
        let mut px = vec![[0u8; 4]; b.width() as usize * b.height() as usize];
        clip.surface.read_rgba8_into(b, &mut px);
        let bytes: Vec<u8> = px.into_iter().flatten().collect();
        if set(b.width(), b.height(), &bytes).is_ok() {
            self.os_clip_svg = None;
            self.os_clip_sig = Some(OsClipSignature::Bitmap(clip_signature(b.width(), b.height(), &bytes)));
            self.clip_unmirrored = false;
        }
    }

    /// If the OS clipboard holds an image that isn't the one we put there, make it the session
    /// clipboard (so ⌘V pastes screenshots and images copied in other apps, like Photoshop).
    /// Returns `Ok(true)` when a new external image was imported. Once the OS clipboard no longer holds
    /// the image we mirrored or imported (text or a file was copied since), that image is stale:
    /// it is dropped rather than pasted. Unexported internal copies survive unavailable or empty
    /// system clipboards.
    ///
    /// Freshness rule (one clipboard): an OS image displaces a path clip only when the app
    /// observed the OS clipboard before (a signature baseline exists) and the image changed
    /// since. On the first observation with a path clip, the baseline is learned but the image
    /// is not installed — known-fresh path content never loses to an image of unknown age (the
    /// OS clipboard may have held it since before the app started). The accepted tradeoff: an
    /// image copied in another app before that first observation waits for a later change;
    /// ordering the two without an OS change token is impossible, and known-fresh beats
    /// unknown. Pixel clips keep the older rule: a different OS image supersedes them.
    ///
    /// `bitmap` is the OS bitmap this paste already read — the SVG import reads it before the
    /// SVG, because the freshness guard needs that order. It is used as it is, so one paste
    /// reads (and hashes) the clipboard image once, not twice.
    pub(crate) fn import_os_clipboard(&mut self, bitmap: Option<OsBitmap>) -> Result<bool, String> {
        // Without a clipboard image service there is nothing to import: the internal copy stands.
        if bitmap.is_none() && self.services.clipboard_get_image.is_none() {
            return Ok(false);
        }
        let baseline_existed = self.os_clip_sig.is_some();
        // A read failure says nothing about the clipboard contents. Keep our editable copy and
        // its signature rather than treating the failure as an empty image.
        let read = match bitmap {
            Some(bitmap) => Ok(Some(bitmap)),
            None => self.read_os_bitmap(),
        };
        let bitmap = match read {
            Ok(bitmap) => bitmap,
            Err(error) => {
                // An unexported copy remains usable without an OS clipboard (for example, in
                // a Wayland sandbox). Mirrored/imported copies still require a successful read
                // before pasting, because their system contents may have changed.
                if self.clip_unmirrored && !self.clip_external && self.session.clipboard.is_some() {
                    return Ok(false);
                }
                if self.session.clipboard.is_none() && self.services.clipboard_unreadable.as_ref().is_some_and(|unreadable| unreadable()) {
                    // Let paste explain the unavailable backend without treating a saved copy as empty.
                    return Ok(false);
                }
                self.ui.status = error.clone();
                self.ui.status_error = true;
                return Err(error);
            }
        };
        let Some(OsBitmap { width: w, height: h, bytes, signature: sig }) = bitmap else {
            if self.clip_unmirrored && !self.clip_external && self.session.clipboard.is_some() {
                self.os_clip_sig = None;
                // Keep remembering an SVG only while it is still there (an SVG-only clipboard),
                // so a later copy of the same bytes in another app is imported again.
                if let Some(now) = self.os_svg_now()
                    && now != self.os_clip_svg
                {
                    self.os_clip_svg = None;
                }
                return Ok(false);
            }
            self.os_clip_svg = None;
            if (self.os_clip_sig.take().is_some() || self.clip_external) && !self.clip_unmirrored {
                *self.session.clipboard = None;
                self.clip_external = false;
                self.clip_unmirrored = true;
            }
            return Ok(false);
        };
        let internal = self.session.clipboard.is_some() || self.session.path_clipboard.is_some();
        // The unchanged OS image is stale when an internal clip has replaced it since (our
        // unexported pixel copy or a path component): importing would paste superseded content.
        if self.os_clip_sig == Some(OsClipSignature::Bitmap(sig)) && internal {
            return Ok(false);
        }
        // First observation with a path clip: learn the baseline, but never displace known-fresh
        // path content with an image of unknown age. (Pixel clips keep the long-standing rule:
        // a different OS image supersedes them.)
        if !baseline_existed && self.session.path_clipboard.is_some() {
            self.os_clip_sig = Some(OsClipSignature::Bitmap(sig));
            return Ok(false);
        }
        let r = photocraft_geom::Rect::new(0, 0, w as i32, h as i32);
        let mut surface = photocraft_raster::Surface::from_interleaved(photocraft_color::PixelFormat::RGBA8, r, &bytes);
        surface.prune();
        // One clipboard: imported pixels replace a path clip, like a path clip replaces them.
        self.session.path_clipboard = None;
        *self.session.clipboard = Some(photocraft_engine::edit_cmds::Clip {
            components: None,
            surface,
            bounds: r,
            layers: None,
            resolution: None,
            source: None,
            svg: None,
            board: None,
        });
        // The SVG that came with this image (a vector app puts both): a later internal copy is
        // newer than it, so Paste As must not bring it back while it is unchanged.
        self.os_clip_svg = self.os_svg_now().flatten();
        self.os_clip_sig = Some(OsClipSignature::Bitmap(sig));
        self.clip_external = true;
        self.clip_unmirrored = false;
        Ok(true)
    }
}
