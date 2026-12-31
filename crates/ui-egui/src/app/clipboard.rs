use super::PhotocraftApp;

/// `surface`'s pixels in `b` as straight RGBA8 bytes, row by row (read in parallel bands).
fn rgba8(surface: &photocraft_raster::Surface, b: photocraft_geom::Rect) -> Vec<u8> {
    photocraft_algo::selection::rgba8_image(surface, b).into_flattened()
}

/// Whether an image read from the OS clipboard has pixels, and as many bytes as its size says.
fn holds_pixels(w: u32, h: u32, bytes: &[u8]) -> bool {
    w > 0 && h > 0 && bytes.len() == w as usize * h as usize * 4
}

/// A hash of every pixel: a purged copy must not be taken for another image that differs only
/// between the bytes [`clip_signature`] samples. Colours count premultiplied, as an OS clipboard
/// that premultiplies alpha changes the straight ones.
fn full_hash(w: u32, h: u32, px: &[u8]) -> u64 {
    let size = (u64::from(w) << 32) | u64::from(h);
    px.as_chunks::<4>().0.iter().fold(size, |hash, &[r, g, b, a]| {
        let premultiplied = |c: u8| ((u32::from(c) * u32::from(a) + 127) / 255) as u8;
        let pixel = u32::from_le_bytes([premultiplied(r), premultiplied(g), premultiplied(b), a]);
        (hash.rotate_left(5) ^ u64::from(pixel)).wrapping_mul(0x9e37_79b9_7f4a_7c15)
    })
}

fn clip_signature(w: u32, h: u32, px: &[u8]) -> u64 {
    let mut sig = (w as u64) << 32 | h as u64;
    for b in px.iter().step_by(997) {
        sig = sig.rotate_left(5) ^ *b as u64;
    }
    sig
}

/// Match the bitmap signature by sampling the bounded SVG mirror, without another full pixel buffer.
fn svg_clip_signature(clip: &photocraft_engine::edit_cmds::Clip) -> u64 {
    let b = clip.bounds;
    let (w, h) = (b.width(), b.height());
    let mut sig = (u64::from(w) << 32) | u64::from(h);
    if w == 0 || h == 0 {
        return sig;
    }
    for i in (0..b.size().area().saturating_mul(4)).step_by(997) {
        let x = b.x0.saturating_add((i / 4 % u64::from(w)) as i32);
        let y = b.y0.saturating_add((i / 4 / u64::from(w)) as i32);
        let mut pixel = [[0; 4]];
        clip.surface.read_rgba8_into(photocraft_geom::Rect::from_xywh(x, y, 1, 1), &mut pixel);
        let value = pixel[0].get((i % 4) as usize).copied().unwrap_or_default();
        sig = sig.rotate_left(5) ^ u64::from(value);
    }
    sig
}

impl PhotocraftApp {
    /// Capture SVG and its raster mirror together; failures leave the previous copy intact.
    pub(super) fn import_os_svg_clipboard(&mut self) -> Result<bool, String> {
        self.clipboard_not_busy()?;
        let Some(get) = self.services.clipboard_get_svg.as_mut() else { return Ok(false) };
        let source = match get() {
            Ok(source) => source,
            Err(_) if self.clip_unmirrored && !self.clip_external && self.session.clipboard.is_some() => return Ok(false),
            Err(error) => {
                self.ui.status = error.clone();
                self.ui.status_error = true;
                return Err(error);
            }
        };
        let Some(source) = source else {
            self.saw_no_os_svg();
            // Bitmap equality cannot prove that an earlier external vector source is current.
            if self.clip_external && self.session.clipboard.as_ref().is_some_and(|clip| clip.svg.is_some()) {
                photocraft_engine::path_edit_cmds::pixels_clipboard_clearing(&mut self.session);
                *self.session.clipboard = None;
                self.os_clip_sig = None;
                self.clip_external = false;
                self.clip_unmirrored = true;
            }
            return Ok(false);
        };
        // Already imported, or a newer internal copy: either stays until the external bytes
        // change. A raster mirror an ordinary paste took of these bytes is not their vectors.
        let holds_vectors_or_newer = self.session.clipboard.as_ref().is_some_and(|clip| clip.svg.is_some() || !self.clip_external);
        if self.os_clip_svg.as_deref().is_some_and(|old| old == &source) && holds_vectors_or_newer {
            return Ok(true);
        }
        let clip = photocraft_engine::edit_cmds::clip_from_svg(&source).map_err(|error| {
            let error = error.to_string();
            self.ui.status = error.clone();
            self.ui.status_error = true;
            error
        })?;
        self.os_clip_sig = Some(svg_clip_signature(&clip));
        self.os_clip_ours = None;
        // Our purged copy is no longer on the OS clipboard: the same pixels seen later were put there by someone else.
        self.os_clip_purged = None;
        self.os_clip_svg = clip.svg.clone();
        *self.session.clipboard = Some(clip);
        self.clip_external = true;
        self.clip_unmirrored = false;
        self.drop_os_clipboard_export();
        Ok(true)
    }

    /// Whether the OS clipboard holds vector art another app copied (#11158): SVG read now, with no
    /// newer copy made in PhotoCraft on the session clipboard. Edit › Paste then asks how to paste
    /// it. Called after [`Self::import_os_clipboard`], which imports a bitmap that came with the SVG
    /// but leaves an SVG-only clipboard (and an unchanged bitmap's newer SVG) unread, so the SVG is
    /// read here rather than taken from what the bitmap import remembered. A failed read asks
    /// nothing, and Paste takes the bitmap as before.
    ///
    /// A copy made in PhotoCraft is newer than the SVG last seen on the OS clipboard (`os_clip_svg`),
    /// so any other SVG there was copied since, and that asks. A copy that reached the OS clipboard
    /// replaced its SVG (`os_clip_svg` is then none), so SVG there now came later, even beside a
    /// bitmap with the same pixels as ours. One that didn't (Export Clipboard off, or still
    /// converting) can't tell the age of the SVG there, and Copy doesn't read the OS clipboard to
    /// learn it: the first read here after such a copy remembers that SVG as older than the copy and
    /// asks nothing, so Paste keeps the copy, as it did before it asked. Only SVG that differs from
    /// the remembered one, copied after that read, asks; the bitmap import forgets it once the SVG
    /// changed.
    pub(crate) fn external_svg_on_clipboard(&mut self) -> bool {
        let internal = self.session.clipboard.is_some() && !self.clip_external;
        match self.os_svg_now() {
            Some(Some(now)) if internal && self.os_clip_svg_unknown => {
                self.os_clip_svg = Some(now);
                self.os_clip_svg_unknown = false;
                false
            }
            Some(Some(now)) => !internal || self.os_clip_svg.as_deref() != Some(&*now),
            Some(None) => {
                self.saw_no_os_svg();
                false
            }
            None => false,
        }
    }

    /// A digest of the SVG on the OS clipboard right now: `None` when it can't be read (nothing is
    /// known then), `Some(None)` when the read found no SVG. The Paste dialog keeps the one it was
    /// opened for and refuses OK when a read that succeeded differs (#11158).
    pub(crate) fn os_svg_digest(&mut self) -> Option<Option<u64>> {
        use std::hash::{Hash, Hasher};
        let svg = self.os_svg_now()?;
        Some(svg.map(|svg| {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            svg.hash(&mut hasher);
            hasher.finish()
        }))
    }

    /// A read found no SVG on the OS clipboard: any SVG there later was copied after every copy
    /// made so far, so the order an unmirrored copy left unknown is known again.
    fn saw_no_os_svg(&mut self) {
        self.os_clip_svg = None;
        self.os_clip_svg_unknown = false;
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
        self.os_clip_export_source = None;
        self.os_clip_export_again = false;
    }

    /// Which session clipboard this is: every write to it moves the revision.
    fn clip_revision(&self) -> (u64, u64) {
        let revision = self.session.clipboard.revision();
        (revision.source, revision.count)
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
        self.start_os_clipboard_export();
        // A copy that didn't replace the OS clipboard at once (Export Clipboard off, still
        // converting, or a mirror that failed or had nothing to mirror) is newer than any SVG
        // there, but nothing tells that SVG's age: the OS clipboard is not read for it at Copy
        // (it is read only on an explicit paste). The next Paste that reads an SVG remembers it
        // as the copy's baseline, so only SVG copied after that asks (#11158).
        if self.clip_unmirrored {
            self.os_clip_svg_unknown = true;
        }
    }

    /// The conversion and mirroring of [`Self::export_os_clipboard`].
    fn start_os_clipboard_export(&mut self) {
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
            let source = self.clip_revision();
            let (tx, rx) = std::sync::mpsc::channel();
            let spawned = std::thread::Builder::new().name("photocraft-clipboard-export".into()).spawn(move || {
                let bytes = rgba8(&surface, b);
                let hash = full_hash(b.width(), b.height(), &bytes);
                let _ = tx.send((b.width(), b.height(), bytes, hash));
            });
            if spawned.is_ok() {
                self.os_clip_export = Some(rx);
                self.os_clip_export_source = Some(source);
                return;
            }
        }
        let bytes = rgba8(&clip.surface, b);
        let hash = full_hash(b.width(), b.height(), &bytes);
        self.set_os_clipboard_image(b.width(), b.height(), &bytes, hash);
    }

    /// Hand a finished background conversion (see [`Self::export_os_clipboard`]) to the OS
    /// clipboard. Called every frame; keeps frames coming while a conversion runs.
    pub(crate) fn poll_os_clipboard_export(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.os_clip_export else { return };
        match rx.try_recv() {
            Ok((w, h, bytes, hash)) => {
                self.os_clip_export = None;
                let source = self.os_clip_export_source.take();
                if std::mem::take(&mut self.os_clip_export_again) {
                    self.start_os_clipboard_export();
                } else if self.session.clipboard.is_some() {
                    // A script file's purge, and a copy after it, replace the clip without the app
                    // noticing (#29695): the purged pixels stay off the OS clipboard, and the clip
                    // there now is exported instead.
                    if source == Some(self.clip_revision()) {
                        self.set_os_clipboard_image(w, h, &bytes, hash);
                    } else {
                        self.export_os_clipboard();
                    }
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(50)),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.os_clip_export = None;
                self.os_clip_export_source = None;
                if std::mem::take(&mut self.os_clip_export_again) {
                    self.start_os_clipboard_export();
                }
            }
        }
    }

    /// `hash` is the image's [`full_hash`].
    fn set_os_clipboard_image(&mut self, w: u32, h: u32, bytes: &[u8], hash: u64) {
        let Some(set) = self.services.clipboard_set_image.as_mut() else { return };
        if set(w, h, bytes).is_ok() {
            self.os_clip_svg = None;
            self.os_clip_svg_unknown = false;
            self.os_clip_sig = Some(clip_signature(w, h, bytes));
            self.os_clip_ours = Some(hash);
            self.os_clip_purged = None;
            self.clip_unmirrored = false;
            // The kinds the menu probed before no longer describe the OS clipboard (#18253).
            crate::menus::note_clipboard_exported(self);
        }
    }

    /// Whether this OS image is our own copy, purged since (#29695). A purge inside a script is
    /// known only by the session clipboard it emptied.
    fn is_purged_copy(&self, w: u32, h: u32, bytes: &[u8]) -> bool {
        let ours = self.os_clip_ours.filter(|_| self.session.clipboard.is_none());
        (self.os_clip_purged.is_some() || ours.is_some()) && {
            let hash = Some(full_hash(w, h, bytes));
            self.os_clip_purged == hash || ours == hash
        }
    }

    /// Command `id` succeeded. When it was Edit › Purge › Clipboard or All (#29695), a copy still
    /// being converted no longer goes to the OS clipboard, and Paste greys unless another
    /// application's image is there. Where nothing can have followed our copy on the OS clipboard,
    /// it is not read back: that image can be large, and reading and hashing it on the UI thread
    /// would stall the window. Where the window was away since, or none of our copies was exported,
    /// the OS clipboard is read here, as for a paste, to see whether another application's image is there.
    pub(crate) fn after_clipboard_purge(&mut self, id: &str) {
        if !matches!(id, "edit.purge.clipboard" | "edit.purge.all") {
            return;
        }
        self.drop_os_clipboard_export();
        self.os_clip_purged = self.os_clip_ours.take().or(self.os_clip_purged);
        if self.os_clip_purged.is_some() && !crate::menus::os_clipboard_may_be_newer(self) {
            crate::menus::note_clipboard_purged(self);
            return;
        }
        let Some(get) = self.services.clipboard_get_image.as_mut() else { return };
        match get() {
            Ok(Some((w, h, bytes))) if holds_pixels(w, h, &bytes) && !self.is_purged_copy(w, h, &bytes) => {
                // An earlier purge may have greyed Paste.
                crate::menus::forget_clipboard_kinds(self.ctx());
                return;
            }
            Ok(_) => {}
            // A failed read says nothing about the contents: the next paste reads again. Not so
            // where the OS clipboard can never be read.
            Err(_) if !self.services.clipboard_unreadable.as_ref().is_some_and(|unreadable| unreadable()) => return,
            Err(_) => {}
        }
        crate::menus::note_clipboard_purged(self);
    }

    /// If the OS clipboard holds an image that isn't the one we put there, make it the session
    /// clipboard (so ⌘V pastes screenshots and images copied in other apps, like Photoshop).
    /// Returns `Ok(true)` when a new external image was imported. Once the OS clipboard no longer holds
    /// the image we mirrored or imported (text or a file was copied since), that image is stale:
    /// it is dropped rather than pasted. Unexported internal copies survive unavailable or empty
    /// system clipboards.
    ///
    /// While our copy is still being converted for the OS clipboard it counts as unmirrored, as
    /// with Export Clipboard off: an OS image other than the one we last mirrored or imported was
    /// copied since, so it is imported, and the conversion is dropped instead of overwriting it.
    pub(crate) fn import_os_clipboard(&mut self) -> Result<bool, String> {
        self.import_os_clipboard_state(false).map(|(changed, _)| changed)
    }

    /// As [`Self::import_os_clipboard`], but a read that fails for now is an error also while an unmirrored
    /// internal copy could still be pasted: for a caller that cuts something away and orders its copy against
    /// what other apps copied before it. Without a clipboard to read at all there is nothing to order against.
    pub(crate) fn import_os_clipboard_before_copy(&mut self) -> Result<bool, String> {
        self.import_os_clipboard_state(true).map(|(changed, _)| changed)
    }

    /// Imports the OS image once and reports its presence from that read; unchanged images count as present.
    pub(crate) fn import_os_clipboard_with_presence(&mut self) -> Result<bool, String> {
        self.import_os_clipboard_state(false).map(|(_, present)| present)
    }

    fn import_os_clipboard_state(&mut self, must_read: bool) -> Result<(bool, bool), String> {
        self.clipboard_not_busy()?;
        let Some(get) = self.services.clipboard_get_image.as_mut() else { return Ok((false, false)) };
        // A read failure says nothing about the clipboard contents. Keep our editable copy and
        // its signature rather than treating the failure as an empty image.
        let image = match get() {
            Ok(image) => image,
            Err(error) => {
                // An unexported copy remains usable without an OS clipboard (for example, in
                // a Wayland sandbox). Mirrored/imported copies still require a successful read
                // before pasting, because their system contents may have changed.
                if !must_read && self.clip_unmirrored && !self.clip_external && self.session.clipboard.is_some() {
                    return Ok((false, false));
                }
                if (must_read || self.session.clipboard.is_none()) && self.services.clipboard_unreadable.as_ref().is_some_and(|unreadable| unreadable()) {
                    // Let paste explain the unavailable backend without treating a saved copy as empty.
                    return Ok((false, false));
                }
                self.ui.status = error.clone();
                self.ui.status_error = true;
                return Err(error);
            }
        };
        let image = image.filter(|(w, h, bytes)| holds_pixels(*w, *h, bytes));
        let Some((w, h, bytes)) = image else {
            // Our copy is still converting, but the image the OS clipboard held when it started
            // is gone: text or a file was copied since. That is newer, as if our copy had reached
            // the OS clipboard first; the conversion must not overwrite it.
            if self.os_clip_export.is_some() && self.os_clip_sig.is_some() {
                self.drop_os_clipboard_export();
                self.clip_unmirrored = false;
            }
            if self.clip_unmirrored && !self.clip_external && self.session.clipboard.is_some() {
                self.os_clip_sig = None;
                // Keep remembering an SVG only while it is still there (an SVG-only clipboard),
                // so a later copy of the same bytes in another app is imported again.
                match self.os_svg_now() {
                    Some(None) => self.saw_no_os_svg(),
                    Some(now) if now != self.os_clip_svg => self.os_clip_svg = None,
                    _ => {}
                }
                return Ok((false, false));
            }
            self.os_clip_svg = None;
            if (self.os_clip_sig.take().is_some() || self.clip_external) && !self.clip_unmirrored {
                // Already empty after a purge: nothing goes, and the purge's mark stays (#29695).
                if self.session.clipboard.is_some() {
                    photocraft_engine::path_edit_cmds::pixels_clipboard_clearing(&mut self.session);
                    *self.session.clipboard = None;
                    self.os_clip_ours = None;
                }
                self.clip_external = false;
                self.clip_unmirrored = true;
            }
            return Ok((false, false));
        };
        let sig = clip_signature(w, h, &bytes);
        if self.os_clip_sig == Some(sig) && self.session.clipboard.is_some() {
            return Ok((false, true));
        }
        // An OS clipboard that premultiplies alpha changes the straight bytes the signature samples:
        // our own copy is then recognised by its full hash (#29695).
        if self.session.clipboard.is_some() && self.os_clip_ours.is_some_and(|ours| ours == full_hash(w, h, &bytes)) {
            // Remember what the OS clipboard shows of it, so the next read stops at the signature.
            self.os_clip_sig = Some(sig);
            return Ok((false, true));
        }
        if self.is_purged_copy(w, h, &bytes) {
            // The window was away since the purge, but nothing newer was copied: grey Paste again.
            crate::menus::note_clipboard_purged(self);
            return Ok((false, self.session.clipboard.is_some()));
        }
        let r = photocraft_geom::Rect::new(0, 0, w as i32, h as i32);
        let mut surface = photocraft_raster::Surface::from_interleaved(photocraft_color::PixelFormat::RGBA8, r, &bytes);
        surface.prune();
        *self.session.clipboard = Some(photocraft_engine::edit_cmds::Clip {
            components: None,
            surface,
            bounds: r,
            layers: None,
            resolution: None,
            source: None,
            svg: None,
            board: None,
            canvas: None,
        });
        // The SVG that came with this image (a vector app puts both): a later internal copy is
        // newer than it, so Paste As must not bring it back while it is unchanged.
        self.os_clip_svg = self.os_svg_now().flatten();
        self.os_clip_sig = Some(sig);
        self.os_clip_ours = None;
        // Our purged copy is no longer on the OS clipboard: the same pixels seen later were put there by someone else.
        self.os_clip_purged = None;
        self.clip_external = true;
        self.clip_unmirrored = false;
        self.drop_os_clipboard_export();
        Ok((true, true))
    }
}

#[cfg(test)]
#[path = "../edit_purge_clipboard_tests.rs"]
mod edit_purge_clipboard_tests;
