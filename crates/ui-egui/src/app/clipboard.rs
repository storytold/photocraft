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

impl OsBitmap {
    /// The size of the image the read found.
    pub(crate) fn size(&self) -> craft::behavior::PixelSize {
        craft::behavior::PixelSize::new(self.width, self.height)
    }
}

/// The OS clipboard bitmap one paste read: the pixels, the absence of them, or the failure of
/// the read. The steps of a paste that share the read hand it on, so one paste reads the
/// clipboard image once — a 36 MP clipboard is one read and one hash, not two.
///
/// An empty read is not a failed one: the clipboard may hold no image. The two are told apart,
/// because a step that may follow an empty read must not read the clipboard a second time.
#[derive(Clone)]
pub(crate) enum BitmapRead {
    /// The read found the bitmap.
    Found(std::sync::Arc<OsBitmap>),
    /// The clipboard holds no image or a malformed one.
    Empty,
    /// The read could not be performed at all; the error says why.
    Failed(String),
}

/// What an SVG import read: whether it installed a clip, the error that stopped it, the
/// OS bitmap read of the paste in flight — the pixel import that may follow reuses it — and
/// the SVG bytes this paste verified.
pub(crate) struct SvgImport {
    /// Whether the SVG bytes replaced the session clipboard.
    pub(crate) imported: bool,
    /// Why the SVG could not be read, if it could not.
    pub(crate) error: Option<String>,
    /// The OS bitmap the import read before the SVG.
    pub(crate) read: Option<BitmapRead>,
    /// The SVG bytes this paste read and validated, whether or not they replaced the clip: the
    /// pixel fallback reuses them, so the clipboard is not read a second time.
    pub(crate) svg: Option<std::sync::Arc<Vec<u8>>>,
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
    /// The OS clipboard bitmap, read now: the pixels, their absence, or the failure of the
    /// read. The steps of a paste that share the read hand it on instead of reading again.
    pub(crate) fn read_os_bitmap_now(&mut self) -> BitmapRead {
        match self.read_os_bitmap() {
            Ok(Some(bitmap)) => BitmapRead::Found(std::sync::Arc::new(bitmap)),
            Ok(None) => BitmapRead::Empty,
            Err(error) => BitmapRead::Failed(error),
        }
    }

    /// The OS clipboard bitmap the path clipboard's refresh read for the paste in flight: the
    /// explicit paste modes take it, so they do not read the clipboard image a second time.
    pub(crate) fn take_paste_bitmap_read(&mut self) -> Option<BitmapRead> {
        self.paste_bitmap_read.take()
    }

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
    /// The OS bitmap read before the SVG belongs to the paste in flight: a paste that continues
    /// with the pixels reuses that read instead of reading the clipboard a second time.
    ///
    /// `pixels` says what the paste asks for. The pixels decide in that mode: the raster clip
    /// the bitmap installed is the freshest content, and the SVG would bring its own, older
    /// mirror with it. The vector modes need the SVG itself — it is their source.
    pub(super) fn import_os_svg_clipboard(&mut self, pixels: bool) -> SvgImport {
        // One bitmap read and hash before the SVG: a bitmap changed afterwards keeps a different
        // signature for the next paste, without a second pair of OS reads. The path clipboard's
        // refresh may have read it already for this paste: that read is taken, not repeated.
        let read = match self.take_paste_bitmap_read() {
            Some(read) => read,
            None => self.read_os_bitmap_now(),
        };
        let Some(get) = self.services.clipboard_get_svg.as_mut() else {
            return SvgImport { imported: false, error: None, read: Some(read), svg: None };
        };
        let source = match get() {
            Ok(source) => source,
            Err(_) if self.clip_unmirrored && !self.clip_external && self.session.clipboard.is_some() => {
                return SvgImport { imported: false, error: None, read: Some(read), svg: None };
            }
            Err(error) => {
                self.ui.status = error.clone();
                self.ui.status_error = true;
                return SvgImport { imported: false, error: Some(error), read: Some(read), svg: None };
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
            return SvgImport { imported: false, error: None, read: Some(read), svg: None };
        };
        // The raster clip the bitmap installed is the freshest content in the pixels mode: the
        // SVG would bring its own, older mirror with it.
        let holds_raster = pixels && self.clip_external && self.session.clipboard.as_ref().is_some_and(|clip| clip.svg.is_none());
        // Already imported, or a newer internal copy (pixels or a path component): either
        // stays until the external bytes change. A raster mirror an ordinary paste took of
        // these bytes is not their vectors. `false` (nothing imported) lets Paste As pixels
        // fall through to the bitmap import: the OS clipboard can hold both, and the bitmap
        // may have changed even while these bytes did not.
        let holds_vectors_or_newer =
            self.session.clipboard.as_ref().is_some_and(|clip| clip.svg.is_some() || !self.clip_external) || self.session.path_clipboard.is_some();
        let unchanged = self.os_clip_svg.as_deref().is_some_and(|old| old == &source);
        if holds_raster || (unchanged && holds_vectors_or_newer) {
            return SvgImport { imported: false, error: None, read: Some(read), svg: Some(std::sync::Arc::new(source)) };
        }
        let clip = match photocraft_engine::edit_cmds::clip_from_svg(&source) {
            Ok(clip) => clip,
            Err(error) => {
                let error = error.to_string();
                self.ui.status = error.clone();
                self.ui.status_error = true;
                // The bytes are not valid vectors: there is nothing verified to hand on.
                return SvgImport { imported: false, error: Some(error), read: Some(read), svg: None };
            }
        };
        // The verified vectors: the clip carries the original bytes, no second copy of them.
        let verified = clip.svg.clone();
        // The freshness guard orders OS bitmaps by `os_clip_sig`: record the bitmap read before
        // the SVG so a later Paste As pixels recognizes an unchanged clipboard bitmap instead of
        // importing it over a newer path clip. A read that failed observed nothing — the
        // previous baseline stays. An observed absence is a baseline of its own: an image
        // copied after it is newer than what the app has.
        match &read {
            BitmapRead::Found(bitmap) => self.os_clip_sig = Some(OsClipSignature::Bitmap(bitmap.signature)),
            BitmapRead::Empty => self.os_clip_sig = Some(OsClipSignature::Empty),
            BitmapRead::Failed(_) => {}
        }
        self.os_clip_svg = verified.clone();
        // One clipboard: an imported SVG replaces a path clip, like any installed clip.
        self.session.path_clipboard = None;
        *self.session.clipboard = Some(clip);
        self.clip_external = true;
        self.clip_unmirrored = false;
        SvgImport { imported: true, error: None, read: Some(read), svg: verified }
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
    /// The bitmap read is the one of the paste in flight when the caller hands it on — the SVG
    /// import reads it before the SVG, because the freshness guard needs that order, and this
    /// import reuses it. Without one the clipboard is read now: a call on its own always sees
    /// the clipboard as it is then.
    ///
    /// `svg` are the SVG bytes the paste verified. They are what the clipboard holds in the
    /// vector directions: a read that failed or found no pixels says nothing about them, so
    /// they stay usable — a changed bitmap may still replace them.
    pub(crate) fn import_os_clipboard(&mut self, read: Option<BitmapRead>, svg: Option<std::sync::Arc<Vec<u8>>>) -> Result<bool, String> {
        // Without a clipboard image service there is nothing to import: the internal copy stands.
        if read.is_none() && self.services.clipboard_get_image.is_none() {
            return Ok(false);
        }
        let baseline_existed = self.os_clip_sig.is_some();
        // A read failure says nothing about the clipboard contents. Keep our editable copy and
        // its signature rather than treating the failure as an empty image.
        let read = match read {
            Some(read) => read,
            None => self.read_os_bitmap_now(),
        };
        let bitmap = match read {
            BitmapRead::Found(bitmap) => Some(bitmap),
            BitmapRead::Empty => None,
            BitmapRead::Failed(error) => {
                // The vectors this paste verified stand: a failed read says nothing about the
                // contents of the clipboard.
                if svg.is_some() {
                    return Ok(false);
                }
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
        let Some(bitmap) = bitmap else {
            // Our own copy, never exported: it stands, and the OS image it replaced is
            // forgotten — a later OS image is new again. The signature goes with it: the copy
            // in the app is the truth, not the OS clipboard's older observation of it.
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
            // No pixels: the OS clipboard may still hold the SVG that is on it. The SVG this
            // paste verified — or the one the OS clipboard holds now — stays usable: the vector
            // clip is not dropped because no pixels came with it. A bitmap that is present
            // still replaces it (the branch below).
            //
            // An observed absence is a baseline: an image copied after it is newer than what the
            // app has, so it may replace the path clip.
            let os_svg = match svg {
                Some(verified) => Some(Some(verified)),
                None => self.os_svg_now(),
            };
            if let Some(Some(current)) = os_svg
                && self.os_clip_svg.as_deref() == Some(current.as_ref())
            {
                self.os_clip_sig = Some(OsClipSignature::Empty);
                return Ok(false);
            }
            self.os_clip_svg = None;
            let had_baseline = self.os_clip_sig.take().is_some();
            self.os_clip_sig = Some(OsClipSignature::Empty);
            if (had_baseline || self.clip_external) && !self.clip_unmirrored {
                *self.session.clipboard = None;
                self.clip_external = false;
                self.clip_unmirrored = true;
            }
            return Ok(false);
        };
        let OsBitmap { width: w, height: h, bytes, signature: sig } = &*bitmap;
        let internal = self.session.clipboard.is_some() || self.session.path_clipboard.is_some();
        // The unchanged OS image is stale when an internal clip has replaced it since (our
        // unexported pixel copy or a path component): importing would paste superseded content.
        if self.os_clip_sig == Some(OsClipSignature::Bitmap(*sig)) && internal {
            return Ok(false);
        }
        // First observation with a path clip: learn the baseline, but never displace known-fresh
        // path content with an image of unknown age. (Pixel clips keep the long-standing rule:
        // a different OS image supersedes them.)
        if !baseline_existed && self.session.path_clipboard.is_some() {
            self.os_clip_sig = Some(OsClipSignature::Bitmap(*sig));
            return Ok(false);
        }
        let r = photocraft_geom::Rect::new(0, 0, *w as i32, *h as i32);
        let mut surface = photocraft_raster::Surface::from_interleaved(photocraft_color::PixelFormat::RGBA8, r, &bytes[..]);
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
        self.os_clip_sig = Some(OsClipSignature::Bitmap(*sig));
        self.clip_external = true;
        self.clip_unmirrored = false;
        Ok(true)
    }

    /// The size of the image on the clipboard, read without changing what the app holds.
    ///
    /// The dialog that offers a new document in the clipboard's size asks for it, and asking
    /// must not have side effects: the image on the OS clipboard is read, not installed, so a
    /// path clip survives the question and Paste's freshness baseline stays where it was. The
    /// app's own copy answers when the OS clipboard holds no image.
    pub(crate) fn clipboard_image_size(&mut self) -> Option<craft::behavior::PixelSize> {
        // The OS clipboard first: it is what the user sees in the other app. The read is a
        // plain look — no import, no signature, no change to the session clipboard.
        if let BitmapRead::Found(bitmap) = self.read_os_bitmap_now() {
            return Some(bitmap.size());
        }
        // Otherwise the app's own copy: its bounds are the image's size.
        self.session
            .clipboard
            .as_ref()
            .filter(|clip| !clip.bounds.is_empty())
            .map(|clip| craft::behavior::PixelSize::new(clip.bounds.width(), clip.bounds.height()))
    }
}
