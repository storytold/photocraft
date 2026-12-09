use super::{OsClipSignature, PhotocraftApp};

/// `surface`'s pixels in `b` as straight RGBA8 bytes, row by row (read in parallel bands).
fn rgba8(surface: &photocraft_raster::Surface, b: photocraft_geom::Rect) -> Vec<u8> {
    photocraft_algo::selection::rgba8_image(surface, b).into_flattened()
}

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
        // A Copy job is still replacing the session clip: the one there is older, and the OS
        // clipboard doesn't hold the new one yet. Reading it now would install that older
        // content over the copy that is on its way.
        if let Err(why) = self.clipboard_not_busy() {
            return SvgImport { imported: false, error: Some(why), read: None, svg: None };
        }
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
        self.drop_os_clipboard_export();
        SvgImport { imported: true, error: None, read: Some(read), svg: verified }
    }

    /// Refuses reading the clipboard while a Copy job is still replacing the session clip: the
    /// one there is older, and the OS clipboard doesn't hold the new one yet.
    fn clipboard_not_busy(&mut self) -> Result<(), String> {
        match self.session.clipboard_busy() {
            Some(why) => {
                self.ui.status = why.clone();
                self.ui.status_error = true;
                Err(why)
            }
            None => Ok(()),
        }
    }

    /// The OS clipboard holds something newer than the copy being converted for it (an image
    /// copied in another app meanwhile, now imported): the conversion must not overwrite it.
    fn drop_os_clipboard_export(&mut self) {
        self.os_clip_export = None;
        self.os_clip_export_again = false;
    }

    /// The SVG bytes on the OS clipboard right now, read on an explicit paste without importing
    /// them; `None` when there is no SVG service or the read fails (nothing is known then).
    fn os_svg_now(&mut self) -> Option<Option<std::sync::Arc<Vec<u8>>>> {
        let get = self.services.clipboard_get_svg.as_mut()?;
        get().ok().map(|source| source.map(std::sync::Arc::new))
    }

    /// Mirror the session clipboard onto the OS clipboard (RGBA8).
    ///
    /// Converting the clip to RGBA8 reads every pixel: hundreds of megabytes and seconds of work
    /// for a large canvas, which on the UI thread froze the window until the Wayland compositor
    /// dropped it. With background jobs on (the desktop app) the conversion runs on a worker and
    /// [`Self::poll_os_clipboard_export`] hands the pixels to the OS clipboard when they are ready.
    pub(crate) fn export_os_clipboard(&mut self) {
        self.clip_unmirrored = true;
        // Every copy goes to the OS clipboard while Export Clipboard is on, however large.
        // One conversion at a time: a newer copy waits for the running one, which is then
        // dropped (see `poll_os_clipboard_export`), so superseded copies can't pile up workers.
        let exporting = self.session.prefs().general.export_clipboard && self.services.clipboard_set_image.is_some();
        if self.os_clip_export.is_some() {
            self.os_clip_export_again = true;
            return;
        }
        if !exporting {
            return;
        }
        let Some(clip) = self.session.clipboard.as_ref() else { return };
        let b = clip.bounds;
        if b.is_empty() {
            return;
        }
        if self.background_jobs {
            let surface = clip.surface.clone();
            let (tx, rx) = std::sync::mpsc::channel();
            let spawned = std::thread::Builder::new().name("photocraft-clipboard-export".into()).spawn(move || {
                let _ = tx.send((b.width(), b.height(), rgba8(&surface, b)));
            });
            if spawned.is_ok() {
                self.os_clip_export = Some(rx);
                return;
            }
        }
        let bytes = rgba8(&clip.surface, b);
        self.set_os_clipboard_image(b.width(), b.height(), &bytes);
    }

    /// Hand a finished background conversion (see [`Self::export_os_clipboard`]) to the OS
    /// clipboard. Called every frame; keeps frames coming while a conversion runs.
    pub(crate) fn poll_os_clipboard_export(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.os_clip_export else { return };
        match rx.try_recv() {
            Ok((w, h, bytes)) => {
                self.os_clip_export = None;
                if std::mem::take(&mut self.os_clip_export_again) {
                    self.export_os_clipboard();
                } else {
                    self.set_os_clipboard_image(w, h, &bytes);
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(50)),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.os_clip_export = None;
                if std::mem::take(&mut self.os_clip_export_again) {
                    self.export_os_clipboard();
                }
            }
        }
    }

    fn set_os_clipboard_image(&mut self, w: u32, h: u32, bytes: &[u8]) {
        let Some(set) = self.services.clipboard_set_image.as_mut() else { return };
        if set(w, h, bytes).is_ok() {
            self.os_clip_svg = None;
            self.os_clip_sig = Some(OsClipSignature::Bitmap(clip_signature(w, h, bytes)));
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
    ///
    /// While our copy is still being converted for the OS clipboard it counts as unmirrored, as
    /// with Export Clipboard off: an OS image other than the one we last mirrored or imported was
    /// copied since, so it is imported, and the conversion is dropped instead of overwriting it.
    pub(crate) fn import_os_clipboard(&mut self, read: Option<BitmapRead>, svg: Option<std::sync::Arc<Vec<u8>>>) -> Result<bool, String> {
        // A Copy job is still replacing the session clip: reading the OS clipboard now would
        // install the older content over the copy that is on its way.
        self.clipboard_not_busy()?;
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
            // Our copy is still converting, but the image the OS clipboard held when it started
            // is gone: text or a file was copied since. That is newer, as if our copy had reached
            // the OS clipboard first; the conversion must not overwrite it.
            if self.os_clip_export.is_some() && self.os_clip_sig.is_some() {
                self.drop_os_clipboard_export();
                self.clip_unmirrored = false;
            }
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
        self.drop_os_clipboard_export();
        Ok(true)
    }

    /// The size of the image on the clipboard, read without changing what the app holds.
    ///
    /// The dialog that offers a new document in the clipboard's size asks for it, and asking
    /// must not have side effects: the image on the OS clipboard is read, not installed, so a
    /// path clip survives the question and Paste's freshness baseline stays where it was. The
    /// app's own copy answers when the OS clipboard holds no image.
    pub(crate) fn clipboard_image_size(&mut self) -> Option<craft::behavior::PixelSize> {
        // A Copy job is still replacing the session clip: its size is not known yet, and the OS
        // clipboard doesn't hold the new one yet either. The question waits for it.
        self.clipboard_not_busy().ok()?;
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
